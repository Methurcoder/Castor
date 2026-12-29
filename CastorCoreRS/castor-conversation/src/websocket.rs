//! RFC 6455 WebSocket text transport foundation over a supplied byte stream.
//!
//! - handshake verifies `Sec-WebSocket-Accept`, never requests extensions and
//!   rejects any extension selected by the server;
//! - every client frame gets a fresh random mask that differs from the
//!   previous one;
//! - fragmented messages are reassembled, pings get pong replies, and
//!   malformed frames close the connection (close 1002);
//! - message size is limited to 100,000,000 bytes.

use std::net::TcpStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::http::{read_head, Conn};
use crate::net::{
    connect_loopback, parse_loopback_host, random_bytes, CancelToken, TransportError, TransportIo,
    TransportStream, MAX_HEADER_BYTES, MAX_WEBSOCKET_MESSAGE_BYTES,
};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Idle timeout of the writer half cloned from a WebSocket. Kept in one
/// atomic so a Debug test can shorten it without waiting a minute.
static WRITER_TIMEOUT_MS: AtomicU64 = AtomicU64::new(60_000);

pub fn set_writer_timeout(timeout: Duration) {
    let millis = timeout.as_millis().max(1) as u64;
    WRITER_TIMEOUT_MS.store(millis, Ordering::Relaxed);
}

pub fn writer_timeout() -> Duration {
    Duration::from_millis(WRITER_TIMEOUT_MS.load(Ordering::Relaxed))
}

#[derive(Debug, Clone, Copy)]
pub struct WebSocketConfig {
    pub timeout: Duration,
    pub max_header: usize,
    pub max_message: usize,
}

impl WebSocketConfig {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            max_header: MAX_HEADER_BYTES,
            max_message: MAX_WEBSOCKET_MESSAGE_BYTES,
        }
    }
}

impl Default for WebSocketConfig {
    fn default() -> Self {
        Self::new(Duration::from_secs(24 * 60 * 60))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMessage {
    Text(String),
    Binary(Vec<u8>),
    Closed,
}

/// Small SHA-1 implementation (RFC 3174) for the WebSocket accept check; no
/// extra crate is allowed in this crate.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = Vec::with_capacity(data.len() + 72);
    message.extend_from_slice(data);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    for block in message.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (index, chunk) in block.chunks_exact(4).enumerate() {
            w[index] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for index in 16..80 {
            w[index] = (w[index - 3] ^ w[index - 8] ^ w[index - 14] ^ w[index - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (index, &word) in w.iter().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn base64_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((triple >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((triple >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((triple >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(triple & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub(crate) fn websocket_accept(key: &str) -> String {
    let mut input = Vec::with_capacity(key.len() + WS_GUID.len());
    input.extend_from_slice(key.as_bytes());
    input.extend_from_slice(WS_GUID.as_bytes());
    base64_encode(&sha1(&input))
}

struct MaskSource {
    previous: Option<[u8; 4]>,
}

impl MaskSource {
    fn new() -> Self {
        Self { previous: None }
    }

    fn next(&mut self) -> [u8; 4] {
        let mut mask = [0u8; 4];
        random_bytes(&mut mask);
        if self.previous == Some(mask) {
            mask[3] ^= 0x01;
        }
        self.previous = Some(mask);
        mask
    }
}

struct WriteState {
    mask: MaskSource,
}

/// Builds one masked client frame. The caller holds the shared write lock so
/// frames from the reader (pong/close) and a split writer never interleave.
fn build_frame(
    mask: &mut MaskSource,
    opcode: u8,
    payload: &[u8],
    fin: bool,
    max_message: usize,
) -> Result<Vec<u8>, TransportError> {
    if payload.len() > max_message {
        return Err(TransportError::Limit("websocket frame"));
    }
    let control = opcode >= 8;
    if control && (!fin || payload.len() > 125) {
        return Err(TransportError::InvalidArgument("control frame"));
    }
    let header_len = 2 + if payload.len() < 126 {
        0
    } else if payload.len() <= 0xFFFF {
        2
    } else {
        8
    } + 4;
    let mut frame = Vec::new();
    frame
        .try_reserve(header_len + payload.len())
        .map_err(|_| TransportError::Allocation)?;
    frame.push((if fin { 0x80 } else { 0 }) | opcode);
    if payload.len() < 126 {
        frame.push(0x80 | payload.len() as u8);
    } else if payload.len() <= 0xFFFF {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    let mask = mask.next();
    frame.extend_from_slice(&mask);
    for (index, byte) in payload.iter().enumerate() {
        frame.push(byte ^ mask[index % 4]);
    }
    Ok(frame)
}

pub struct WebSocket<S: TransportStream> {
    conn: Conn<S>,
    write: Arc<Mutex<WriteState>>,
    fragments: Option<(u8, Vec<u8>)>,
    closed: bool,
    max_message: usize,
}

/// Split writer for a WebSocket over a cloned loopback socket. It shares the
/// mask generator and write lock with the reader so every client frame gets a
/// fresh mask and frames never interleave. Used by the Codex app-server client
/// where the reader blocks while Swift sends approvals and interrupts.
pub struct WebSocketWriter {
    io: TransportIo<TcpStream>,
    write: Arc<Mutex<WriteState>>,
    max_message: usize,
    closed: bool,
}

impl WebSocketWriter {
    fn write_frame(&mut self, opcode: u8, payload: &[u8], fin: bool) -> Result<(), TransportError> {
        let mut sent = false;
        self.write_frame_sent(opcode, payload, fin, &mut sent)
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), TransportError> {
        if self.closed {
            return Err(TransportError::ConnectionLost);
        }
        if text.len() > self.max_message {
            return Err(TransportError::Limit("websocket message"));
        }
        self.write_frame(1, text.as_bytes(), true)
    }

    /// Sends a text frame and reports the first written byte to `sent` (even
    /// when a later write slice fails or the caller panics afterwards).
    pub fn send_text_observed(
        &mut self,
        text: &str,
        sent: &mut dyn crate::net::SentObserver,
    ) -> Result<(), TransportError> {
        if self.closed {
            return Err(TransportError::ConnectionLost);
        }
        if text.len() > self.max_message {
            return Err(TransportError::Limit("websocket message"));
        }
        self.write_frame_sent(1, text.as_bytes(), true, sent)
    }

    fn write_frame_sent(
        &mut self,
        opcode: u8,
        payload: &[u8],
        fin: bool,
        sent: &mut dyn crate::net::SentObserver,
    ) -> Result<(), TransportError> {
        let mut state = self
            .write
            .lock()
            .map_err(|_| TransportError::ConnectionLost)?;
        let frame = build_frame(&mut state.mask, opcode, payload, fin, self.max_message)?;
        self.io.write_all(&frame, sent)
    }

    pub fn send_binary(&mut self, data: &[u8]) -> Result<(), TransportError> {
        if self.closed {
            return Err(TransportError::ConnectionLost);
        }
        if data.len() > self.max_message {
            return Err(TransportError::Limit("websocket message"));
        }
        self.write_frame(2, data, true)
    }

    pub fn send_close(&mut self, code: u16, reason: &str) -> Result<(), TransportError> {
        let mut payload = Vec::new();
        payload
            .try_reserve(2 + reason.len().min(123))
            .map_err(|_| TransportError::Allocation)?;
        payload.extend_from_slice(&code.to_be_bytes());
        payload.extend_from_slice(&reason.as_bytes()[..reason.len().min(123)]);
        let result = self.write_frame(8, &payload, true);
        self.closed = true;
        result
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }
}

impl WebSocket<std::net::TcpStream> {
    /// Connects to a loopback host and performs the WebSocket handshake.
    pub fn connect(
        host: &str,
        port: u16,
        path: &str,
        config: &WebSocketConfig,
        cancel: CancelToken,
    ) -> Result<Self, TransportError> {
        let mut sent = false;
        Self::connect_observed(host, port, path, config, cancel, &mut sent)
    }

    /// Same as `connect`, reporting the first handshake byte written to `sent`.
    pub fn connect_observed(
        host: &str,
        port: u16,
        path: &str,
        config: &WebSocketConfig,
        cancel: CancelToken,
        sent: &mut dyn crate::net::SentObserver,
    ) -> Result<Self, TransportError> {
        let parsed = parse_loopback_host(host)?;
        let authority = crate::http::authority_for(parsed, port);
        let stream = connect_loopback(host, port, config.timeout, &cancel)?;
        Self::handshake_observed(stream, &authority, path, config, cancel, sent)
    }

    /// Creates a writer on a cloned socket that shares the handshake mask
    /// generator and the frame write lock with this reader.
    pub fn clone_writer(&mut self) -> Result<WebSocketWriter, TransportError> {
        let stream = self
            .conn
            .try_clone_stream()
            .map_err(|_| TransportError::ConnectionLost)?;
        let io = TransportIo::new(stream, CancelToken::new(), writer_timeout());
        Ok(WebSocketWriter {
            io,
            write: Arc::clone(&self.write),
            max_message: self.max_message,
            closed: false,
        })
    }
}

impl<S: TransportStream> WebSocket<S> {
    /// Performs the client handshake over an already connected stream.
    pub fn handshake(
        stream: S,
        authority: &str,
        path: &str,
        config: &WebSocketConfig,
        cancel: CancelToken,
    ) -> Result<Self, TransportError> {
        let mut sent = false;
        Self::handshake_observed(stream, authority, path, config, cancel, &mut sent)
    }

    /// Same as `handshake`, reporting the first request byte written to `sent`.
    pub fn handshake_observed(
        stream: S,
        authority: &str,
        path: &str,
        config: &WebSocketConfig,
        cancel: CancelToken,
        sent: &mut dyn crate::net::SentObserver,
    ) -> Result<Self, TransportError> {
        if !path.starts_with('/')
            || path.is_empty()
            || path.bytes().any(|byte| !(0x21..=0x7E).contains(&byte))
        {
            return Err(TransportError::InvalidArgument("path"));
        }
        if authority.is_empty()
            || authority
                .bytes()
                .any(|byte| !(0x21..=0x7E).contains(&byte))
        {
            return Err(TransportError::InvalidArgument("authority"));
        }

        let mut key_bytes = [0u8; 16];
        random_bytes(&mut key_bytes);
        let key = base64_encode(&key_bytes);
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {authority}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        let mut conn = Conn::new(stream, cancel, config.timeout);
        conn.write_all_observed(request.as_bytes(), sent)?;
        let (status, headers) = read_head(&mut conn, config.max_header)?;
        if status != 101 {
            return Err(TransportError::CannotParseResponse);
        }
        let header = |name: &str| -> Option<String> {
            headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        let upgrade_ok = header("upgrade")
            .map(|value| value.eq_ignore_ascii_case("websocket"))
            .unwrap_or(false);
        let connection_ok = header("connection")
            .map(|value| {
                value
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
            })
            .unwrap_or(false);
        if !upgrade_ok || !connection_ok {
            return Err(TransportError::CannotParseResponse);
        }
        // We never request extensions; any selected extension is refused.
        if let Some(extensions) = header("sec-websocket-extensions") {
            if !extensions.trim().is_empty() {
                return Err(TransportError::CannotParseResponse);
            }
        }
        let expected = websocket_accept(&key);
        let accept = header("sec-websocket-accept").ok_or(TransportError::CannotParseResponse)?;
        if accept != expected {
            return Err(TransportError::CannotParseResponse);
        }
        Ok(Self {
            conn,
            write: Arc::new(Mutex::new(WriteState {
                mask: MaskSource::new(),
            })),
            fragments: None,
            closed: false,
            max_message: config.max_message,
        })
    }

    fn write_frame(&mut self, opcode: u8, payload: &[u8], fin: bool) -> Result<(), TransportError> {
        let mut state = self
            .write
            .lock()
            .map_err(|_| TransportError::ConnectionLost)?;
        let frame = build_frame(
            &mut state.mask,
            opcode,
            payload,
            fin,
            self.max_message,
        )?;
        self.conn.write_all(&frame)
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), TransportError> {
        if self.closed {
            return Err(TransportError::ConnectionLost);
        }
        if text.len() > self.max_message {
            return Err(TransportError::Limit("websocket message"));
        }
        self.write_frame(1, text.as_bytes(), true)
    }

    pub fn send_binary(&mut self, data: &[u8]) -> Result<(), TransportError> {
        if self.closed {
            return Err(TransportError::ConnectionLost);
        }
        if data.len() > self.max_message {
            return Err(TransportError::Limit("websocket message"));
        }
        self.write_frame(2, data, true)
    }

    pub fn send_ping(&mut self, payload: &[u8]) -> Result<(), TransportError> {
        if payload.len() > 125 {
            return Err(TransportError::InvalidArgument("ping payload"));
        }
        self.write_frame(9, payload, true)
    }

    pub fn send_pong(&mut self, payload: &[u8]) -> Result<(), TransportError> {
        if payload.len() > 125 {
            return Err(TransportError::InvalidArgument("pong payload"));
        }
        self.write_frame(10, payload, true)
    }

    pub fn send_close(&mut self, code: u16, reason: &str) -> Result<(), TransportError> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&code.to_be_bytes());
        payload.extend_from_slice(&reason.as_bytes()[..reason.len().min(123)]);
        let result = self.write_frame(8, &payload, true);
        self.closed = true;
        result
    }

    /// Sends a best-effort close frame (for protocol errors). Does not close
    /// the socket immediately; dropping the value does.
    pub fn fail(&mut self, code: u16) -> TransportError {
        let _ = self.write_frame(8, &code.to_be_bytes(), true);
        self.closed = true;
        TransportError::ConnectionLost
    }

    fn read_exact_count(&mut self, out: &mut [u8]) -> Result<usize, TransportError> {
        let mut offset = 0usize;
        while offset < out.len() {
            let read = self.conn.read_raw(&mut out[offset..])?;
            if read == 0 {
                break;
            }
            offset += read;
        }
        Ok(offset)
    }

    fn read_exact(&mut self, out: &mut [u8]) -> Result<(), TransportError> {
        if self.read_exact_count(out)? != out.len() {
            return Err(TransportError::ConnectionLost);
        }
        Ok(())
    }

    fn read_frame(&mut self) -> Result<(bool, u8, Vec<u8>), TransportError> {
        let mut head = [0u8; 2];
        if self.read_exact_count(&mut head)? < 2 {
            return Err(TransportError::ConnectionLost);
        }
        let fin = head[0] & 0x80 != 0;
        if head[0] & 0x70 != 0 {
            return Err(self.fail(1002));
        }
        let opcode = head[0] & 0x0F;
        if !matches!(opcode, 0 | 1 | 2 | 8 | 9 | 10) {
            return Err(self.fail(1002));
        }
        if head[1] & 0x80 != 0 {
            // Server frames must not be masked.
            return Err(self.fail(1002));
        }
        let short_len = head[1] & 0x7F;
        let length: u64 = match short_len {
            126 => {
                let mut extended = [0u8; 2];
                self.read_exact(&mut extended)?;
                let value = u16::from_be_bytes(extended) as u64;
                if value < 126 {
                    return Err(self.fail(1002));
                }
                value
            }
            127 => {
                let mut extended = [0u8; 8];
                self.read_exact(&mut extended)?;
                let value = u64::from_be_bytes(extended);
                if value < 65536 || value & (1u64 << 63) != 0 {
                    return Err(self.fail(1002));
                }
                value
            }
            value => value as u64,
        };
        let control = opcode >= 8;
        if control && (!fin || length > 125) {
            return Err(self.fail(1002));
        }
        if length > self.max_message as u64 {
            let _ = self.write_frame(8, &1009u16.to_be_bytes(), true);
            self.closed = true;
            return Err(TransportError::Limit("websocket message"));
        }
        let length = length as usize;
        let mut payload = Vec::new();
        payload
            .try_reserve_exact(length)
            .map_err(|_| TransportError::Allocation)?;
        payload.resize(length, 0);
        if length > 0 {
            self.read_exact(&mut payload)?;
        }
        Ok((fin, opcode, payload))
    }

    /// Reads the next complete data message. Pings are answered with masked
    /// pongs; pongs are ignored; a close frame returns `Closed`.
    pub fn receive(&mut self) -> Result<WsMessage, TransportError> {
        if self.closed {
            return Ok(WsMessage::Closed);
        }
        loop {
            let (fin, opcode, payload) = self.read_frame()?;
            match opcode {
                8 => {
                    if payload.len() == 1 {
                        return Err(self.fail(1002));
                    }
                    if payload.len() >= 2 {
                        let code = u16::from_be_bytes([payload[0], payload[1]]);
                        if !matches!(
                            code,
                            1000..=1003 | 1007..=1014 | 3000..=4999
                        ) {
                            return Err(self.fail(1002));
                        }
                        if std::str::from_utf8(&payload[2..]).is_err() {
                            let _ = self.write_frame(8, &1007u16.to_be_bytes(), true);
                            self.closed = true;
                            return Err(TransportError::ConnectionLost);
                        }
                    }
                    // Echo the close frame unless it already carries our own
                    // code; a fresh mask is used.
                    if self.write_frame(8, &payload, true).is_err() {
                        self.closed = true;
                    } else {
                        self.closed = true;
                    }
                    return Ok(WsMessage::Closed);
                }
                9 => {
                    if self.write_frame(10, &payload, true).is_err() {
                        return Err(TransportError::ConnectionLost);
                    }
                    continue;
                }
                10 => continue,
                1 | 2 => {
                    if self.fragments.is_some() {
                        return Err(self.fail(1002));
                    }
                    if fin {
                        return self.finish_message(opcode, payload);
                    }
                    self.fragments = Some((opcode, payload));
                }
                0 => {
                    let Some((message_opcode, mut buffer)) = self.fragments.take() else {
                        return Err(self.fail(1002));
                    };
                    let new_len = buffer.len().checked_add(payload.len());
                    let Some(new_len) = new_len else {
                        return Err(self.fail(1002));
                    };
                    if new_len > self.max_message {
                        let _ = self.write_frame(8, &1009u16.to_be_bytes(), true);
                        self.closed = true;
                        return Err(TransportError::Limit("websocket message"));
                    }
                    buffer
                        .try_reserve(payload.len())
                        .map_err(|_| TransportError::Allocation)?;
                    buffer.extend_from_slice(&payload);
                    if fin {
                        return self.finish_message(message_opcode, buffer);
                    }
                    self.fragments = Some((message_opcode, buffer));
                }
                _ => return Err(self.fail(1002)),
            }
        }
    }

    fn finish_message(&mut self, opcode: u8, payload: Vec<u8>) -> Result<WsMessage, TransportError> {
        match opcode {
            1 => match String::from_utf8(payload) {
                Ok(text) => Ok(WsMessage::Text(text)),
                Err(_) => {
                    let _ = self.write_frame(8, &1007u16.to_be_bytes(), true);
                    self.closed = true;
                    Err(TransportError::ConnectionLost)
                }
            },
            2 => Ok(WsMessage::Binary(payload)),
            _ => Err(self.fail(1002)),
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_and_base64_match_rfc_vectors() {
        assert_eq!(
            sha1(b"abc"),
            [
                0xa9, 0x99, 0x3e, 0x36, 0x47, 0x06, 0x81, 0x6a, 0xba, 0x3e, 0x25, 0x71, 0x78, 0x50,
                0xc2, 0x6c, 0x9c, 0xd0, 0xd8, 0x9d
            ]
        );
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(base64_encode(b"ab"), "YWI=");
        assert_eq!(base64_encode(b"a"), "YQ==");
        assert_eq!(base64_encode(b""), "");
        // RFC 6455 sample handshake key and expected accept value.
        assert_eq!(
            websocket_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }
}
