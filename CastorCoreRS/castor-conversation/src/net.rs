//! Loopback-only TCP transport foundation shared by the local HTTP and
//! WebSocket clients (phase 5, module C).
//!
//! Only `std::net::TcpStream` is used: no TLS, no DNS lookups, no third-party
//! networking. Connection setup (`connect_loopback`) is separate from the
//! protocol codecs (`http`, `websocket`) so those can be tested against
//! in-memory byte sources.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Read/write wait slice. Cancellation and idle deadlines are checked after
/// every slice; no other thread closes the socket to wake a blocked read.
pub const WAIT_SLICE: Duration = Duration::from_millis(100);

/// Largest HTTP response header block (status line and headers).
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
/// Largest single HTTP line (including streamed body lines).
pub const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
/// Largest chat response body (non-streaming) or streamed chat body.
pub const MAX_CHAT_BODY_BYTES: usize = 64 * 1024 * 1024;
/// Largest WebSocket message (after reassembling fragments).
pub const MAX_WEBSOCKET_MESSAGE_BYTES: usize = 100_000_000;
/// Largest speech audio response body.
pub const MAX_AUDIO_BODY_BYTES: usize = 64 * 1024 * 1024;
/// Largest speech helper status response body.
pub const MAX_STATUS_BODY_BYTES: usize = 128 * 1024;
/// Largest request body body copied across the C ABI.
pub const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024 * 1024;

/// Default idle timeouts used by the Swift clients (seconds).
pub const CHAT_IDLE_TIMEOUT_SECS: u64 = 180;
pub const PROBE_IDLE_TIMEOUT_SECS: u64 = 4;
pub const MODELS_IDLE_TIMEOUT_SECS: u64 = 8;
pub const AUDIO_IDLE_TIMEOUT_SECS: u64 = 120;
pub const CLAUDE_TURN_IDLE_TIMEOUT_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    /// The caller passed an address, path, header or shape Rust will not use.
    InvalidArgument(&'static str),
    /// `https`/`wss` or another shape handled by Swift URLSession.
    Unsupported,
    Cancelled,
    CannotConnect,
    TimedOut,
    ConnectionLost,
    CannotParseResponse,
    Limit(&'static str),
    Allocation,
}

impl TransportError {
    /// Rust-side failures that make the Swift wrapper fall back (before any
    /// request byte was sent) or report a lost connection (after sending).
    pub fn is_rust_failure(&self) -> bool {
        matches!(self, TransportError::Limit(_) | TransportError::Allocation)
    }
}

/// Thread-safe cancellation flag shared between the Swift cancellation
/// callback and the dedicated thread blocked in the transport read loop.
#[derive(Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

/// Observer told as soon as the first request byte was written. The C ABI
/// writes straight to the caller's `out_sent` byte so a panic after sending
/// still leaves the byte set.
pub trait SentObserver {
    fn mark_sent(&mut self);
    fn was_sent(&self) -> bool;
}

impl SentObserver for bool {
    fn mark_sent(&mut self) {
        *self = true;
    }

    fn was_sent(&self) -> bool {
        *self
    }
}

/// Loopback host accepted by the transport. `localhost` never goes through
/// DNS: it tries `127.0.0.1` first and `::1` second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopbackHost {
    V4,
    V6,
    Localhost,
}

/// Parses the host field supplied by Swift. Anything other than the exact
/// loopback names is rejected before any socket or name lookup is made.
pub fn parse_loopback_host(raw: &str) -> Result<LoopbackHost, TransportError> {
    if raw == "127.0.0.1" {
        Ok(LoopbackHost::V4)
    } else if raw == "::1" || raw == "[::1]" {
        Ok(LoopbackHost::V6)
    } else if raw.eq_ignore_ascii_case("localhost") {
        Ok(LoopbackHost::Localhost)
    } else {
        Err(TransportError::InvalidArgument("host"))
    }
}

/// Checks a connected peer address again: only literal `127.0.0.1` and `::1`
/// are accepted (not `127.0.0.2`, not IPv4-mapped IPv6).
pub fn is_allowed_peer(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(ip) => ip == Ipv4Addr::new(127, 0, 0, 1),
        IpAddr::V6(ip) => ip == Ipv6Addr::LOCALHOST,
    }
}

fn candidates(host: LoopbackHost, port: u16) -> Vec<SocketAddr> {
    match host {
        LoopbackHost::V4 => vec![SocketAddr::from(([127, 0, 0, 1], port))],
        LoopbackHost::V6 => vec![SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], port))],
        LoopbackHost::Localhost => vec![
            SocketAddr::from(([127, 0, 0, 1], port)),
            SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], port)),
        ],
    }
}

#[cfg(test)]
thread_local! {
    static TEST_CONNECT_DELAY_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn set_test_connect_delay(milliseconds: u64) {
    TEST_CONNECT_DELAY_MS.with(|delay| delay.set(milliseconds));
}

/// Connects to a loopback host without DNS. Each candidate connection runs in
/// a small helper thread so the caller can check cancellation and deadlines
/// every 100 ms; refused connections report CannotConnect immediately.
/// Re-checks the connected peer address before returning the stream.
pub fn connect_loopback(
    host: &str,
    port: u16,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<TcpStream, TransportError> {
    let host = parse_loopback_host(host)?;
    if port == 0 {
        return Err(TransportError::InvalidArgument("port"));
    }
    let started = Instant::now();
    let mut saw_timed_out = false;
    for addr in candidates(host, port) {
        if cancel.is_cancelled() {
            return Err(TransportError::Cancelled);
        }
        let now = Instant::now();
        if now >= started + timeout {
            return Err(TransportError::TimedOut);
        }
        let candidate_deadline = if host == LoopbackHost::Localhost {
            (now + Duration::from_secs(3)).min(started + timeout)
        } else {
            started + timeout
        };
        #[cfg(test)]
        let test_delay = TEST_CONNECT_DELAY_MS.with(|delay| delay.get());
        let (sender, receiver) = mpsc::sync_channel(1);
        let spawned = std::thread::Builder::new()
            .name("castor-connect".to_string())
            .spawn(move || {
                #[cfg(test)]
                if test_delay > 0 {
                    std::thread::sleep(Duration::from_millis(test_delay));
                }
                let _ = sender.send(TcpStream::connect(addr));
            });
        if spawned.is_err() {
            if host == LoopbackHost::Localhost {
                break;
            }
            return Err(TransportError::CannotConnect);
        }
        loop {
            if cancel.is_cancelled() {
                return Err(TransportError::Cancelled);
            }
            let now = Instant::now();
            if now >= candidate_deadline {
                if host == LoopbackHost::Localhost {
                    saw_timed_out = true;
                    break;
                }
                return Err(TransportError::TimedOut);
            }
            let wait = candidate_deadline.saturating_duration_since(now).min(WAIT_SLICE);
            match receiver.recv_timeout(wait) {
                Ok(Ok(stream)) => {
                    let peer = stream
                        .peer_addr()
                        .map_err(|_| TransportError::CannotConnect)?;
                    if !is_allowed_peer(peer.ip()) {
                        // Never speak to a non-loopback peer, even if the
                        // address we asked for was loopback.
                        drop(stream);
                        return Err(TransportError::InvalidArgument("peer"));
                    }
                    let _ = stream.set_nodelay(true);
                    return Ok(stream);
                }
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                    // Refused (or another immediate OS connect error): on
                    // localhost move to the next candidate, otherwise this is
                    // the final answer instead of a timeout.
                    if host == LoopbackHost::Localhost {
                        break;
                    }
                    return Err(TransportError::CannotConnect);
                }
                Err(RecvTimeoutError::Timeout) => continue,
            }
        }
    }
    if saw_timed_out {
        Err(TransportError::TimedOut)
    } else {
        Err(TransportError::CannotConnect)
    }
}

/// Minimal stream abstraction so the HTTP/WebSocket codecs can run over an
/// in-memory test source as well as `TcpStream`.
pub trait TransportStream: Read + Write {
    /// Applies the wait slice (100 ms) to blocking reads and writes.
    fn configure_waits(&mut self, read: Duration, write: Duration) -> io::Result<()>;
    /// Called when a read/write slice ended without progress. `TcpStream`
    /// already blocked for the slice, so it does nothing; in-memory test
    /// sources can sleep so cancellation/deadline tests stay calm.
    fn idle_wait(&mut self, slice: Duration);
}

impl TransportStream for TcpStream {
    fn configure_waits(&mut self, read: Duration, write: Duration) -> io::Result<()> {
        self.set_read_timeout(Some(read))?;
        self.set_write_timeout(Some(write))
    }

    fn idle_wait(&mut self, _slice: Duration) {}
}

/// Slice-aware reader/writer over a `TransportStream`. Tracks idle time and
/// cancellation; it never wakes a blocked read from another thread.
pub struct TransportIo<S: TransportStream> {
    stream: S,
    cancel: CancelToken,
    timeout: Duration,
    slice: Duration,
    last: Instant,
    configured: bool,
}

impl<S: TransportStream> TransportIo<S> {
    pub fn new(stream: S, cancel: CancelToken, timeout: Duration) -> Self {
        Self {
            stream,
            cancel,
            timeout,
            slice: WAIT_SLICE,
            last: Instant::now(),
            configured: false,
        }
    }

    #[cfg(test)]
    pub fn with_slice(mut self, slice: Duration) -> Self {
        self.slice = slice;
        self
    }

    fn ensure_configured(&mut self) -> Result<(), TransportError> {
        if !self.configured {
            self.stream
                .configure_waits(self.slice, self.slice)
                .map_err(|_| TransportError::ConnectionLost)?;
            self.configured = true;
        }
        Ok(())
    }

    fn wait_or_retry(&mut self, error: &io::Error) -> Result<(), TransportError> {
        match error.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted => {
                if self.cancel.is_cancelled() {
                    return Err(TransportError::Cancelled);
                }
                if self.last.elapsed() >= self.timeout {
                    return Err(TransportError::TimedOut);
                }
                self.stream.idle_wait(self.slice);
                Ok(())
            }
            _ => Err(TransportError::ConnectionLost),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    fn check_cancelled(&self) -> Result<(), TransportError> {
        if self.cancel.is_cancelled() {
            Err(TransportError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Reads up to `buf.len()` bytes. Returns 0 only on EOF.
    pub fn read_some(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
        self.ensure_configured()?;
        self.last = Instant::now();
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            self.check_cancelled()?;
            if self.last.elapsed() >= self.timeout {
                return Err(TransportError::TimedOut);
            }
            match self.stream.read(buf) {
                Ok(0) => return Ok(0),
                Ok(read) => {
                    self.last = Instant::now();
                    return Ok(read);
                }
                Err(error) => {
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    self.wait_or_retry(&error)?;
                }
            }
        }
    }

    /// Writes all bytes, marking `sent` as soon as any byte reached the
    /// socket. Cancellation and idle time are checked between slice waits.
    pub fn write_all(
        &mut self,
        data: &[u8],
        sent: &mut dyn SentObserver,
    ) -> Result<(), TransportError> {
        self.ensure_configured()?;
        self.last = Instant::now();
        let mut offset = 0usize;
        while offset < data.len() {
            self.check_cancelled()?;
            if self.last.elapsed() >= self.timeout {
                return Err(TransportError::TimedOut);
            }
            match self.stream.write(&data[offset..]) {
                Ok(0) => return Err(TransportError::ConnectionLost),
                Ok(written) => {
                    offset += written;
                    sent.mark_sent();
                    self.last = Instant::now();
                }
                Err(error) => {
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) {
                        if self.cancel.is_cancelled() {
                            return Err(TransportError::Cancelled);
                        }
                        if self.last.elapsed() >= self.timeout {
                            return Err(TransportError::TimedOut);
                        }
                        self.stream.idle_wait(self.slice);
                        continue;
                    }
                    return Err(TransportError::ConnectionLost);
                }
            }
        }
        Ok(())
    }

    /// Best-effort control frame write (used for close frames after errors).
    pub fn write_all_best_effort(&mut self, data: &[u8]) {
        let mut sent = false;
        let _ = self.write_all(data, &mut sent);
    }

    pub fn stream_mut(&mut self) -> &mut S {
        &mut self.stream
    }
}

/// Generates random bytes without an external crate: `/dev/urandom` where
/// available, otherwise a per-process random `RandomState` mixed with time,
/// process id and a counter.
pub fn random_bytes(out: &mut [u8]) {
    #[cfg(unix)]
    {
        use std::fs::File;
        if let Ok(mut file) = File::open("/dev/urandom") {
            if file.read_exact(out).is_ok() {
                return;
            }
        }
    }
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos() as u64)
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    let state = RandomState::new();
    let mut filled = 0usize;
    while filled < out.len() {
        let mut hasher = state.build_hasher();
        hasher.write_u64(counter);
        hasher.write_u64(now);
        hasher.write_u64(pid);
        hasher.write_u64(filled as u64);
        let value = hasher.finish().to_le_bytes();
        let take = (out.len() - filled).min(value.len());
        out[filled..filled + take].copy_from_slice(&value[..take]);
        filled += take;
    }
}
