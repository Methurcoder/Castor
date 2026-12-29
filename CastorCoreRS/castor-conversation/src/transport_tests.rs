//! Foundation tests for the loopback HTTP transport (phase 5, module C-1).

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::http::{
    authority_for, http_exchange, serialize_request, HttpConfig, HttpLineExchange, HttpRequest,
    StreamEvent,
};
use crate::net::{
    connect_loopback, is_allowed_peer, parse_loopback_host, set_test_connect_delay, CancelToken,
    LoopbackHost, TransportError, TransportIo, TransportStream, MAX_AUDIO_BODY_BYTES,
    MAX_CHAT_BODY_BYTES, MAX_HEADER_BYTES, MAX_LINE_BYTES, MAX_STATUS_BODY_BYTES,
    MAX_WEBSOCKET_MESSAGE_BYTES,
};
use crate::websocket::{websocket_accept, WebSocket, WebSocketConfig, WsMessage};

struct ScriptedStream {
    input: Vec<u8>,
    pos: usize,
    chunk: usize,
    output: Vec<u8>,
    would_block_every: usize,
    reads: usize,
    wait: Duration,
}

impl ScriptedStream {
    fn new(input: Vec<u8>, chunk: usize) -> Self {
        Self {
            input,
            pos: 0,
            chunk,
            output: Vec::new(),
            would_block_every: 0,
            reads: 0,
            wait: Duration::from_millis(1),
        }
    }

    fn paced(input: Vec<u8>, chunk: usize, every: usize, wait: Duration) -> Self {
        Self {
            input,
            pos: 0,
            chunk,
            output: Vec::new(),
            would_block_every: every,
            reads: 0,
            wait,
        }
    }
}

impl Read for ScriptedStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        if self.would_block_every > 0 && self.reads % (self.would_block_every + 1) != 1 {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "wait"));
        }
        if self.pos >= self.input.len() {
            return Ok(0);
        }
        let take = self.chunk.min(buf.len()).min(self.input.len() - self.pos);
        buf[..take].copy_from_slice(&self.input[self.pos..self.pos + take]);
        self.pos += take;
        Ok(take)
    }
}

impl Write for ScriptedStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl TransportStream for ScriptedStream {
    fn configure_waits(&mut self, _read: Duration, _write: Duration) -> io::Result<()> {
        Ok(())
    }

    fn idle_wait(&mut self, _slice: Duration) {
        thread::sleep(self.wait);
    }
}

struct StalledStream {
    reads: usize,
    wait: Duration,
}

impl Read for StalledStream {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        Err(io::Error::new(io::ErrorKind::WouldBlock, "stalled"))
    }
}

impl Write for StalledStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl TransportStream for StalledStream {
    fn configure_waits(&mut self, _read: Duration, _write: Duration) -> io::Result<()> {
        Ok(())
    }

    fn idle_wait(&mut self, slice: Duration) {
        thread::sleep(slice.min(self.wait));
    }
}

struct StalledWriteStream;

impl Read for StalledWriteStream {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}

impl Write for StalledWriteStream {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(io::ErrorKind::WouldBlock, "stalled write"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl TransportStream for StalledWriteStream {
    fn configure_waits(&mut self, _read: Duration, _write: Duration) -> io::Result<()> {
        Ok(())
    }

    fn idle_wait(&mut self, slice: Duration) {
        thread::sleep(slice.min(Duration::from_millis(2)));
    }
}

fn request(method: &str, path: &str) -> HttpRequest {
    HttpRequest {
        method: method.to_string(),
        path: path.to_string(),
        headers: vec![("Content-Type".to_string(), "application/json".to_string())],
        body: if method == "POST" {
            b"{}".to_vec()
        } else {
            Vec::new()
        },
    }
}

#[test]
fn limits_match_the_phase5_values() {
    assert_eq!(MAX_HEADER_BYTES, 64 * 1024);
    assert_eq!(MAX_LINE_BYTES, 8 * 1024 * 1024);
    assert_eq!(MAX_CHAT_BODY_BYTES, 64 * 1024 * 1024);
    assert_eq!(MAX_WEBSOCKET_MESSAGE_BYTES, 100_000_000);
    assert_eq!(MAX_AUDIO_BODY_BYTES, 64 * 1024 * 1024);
    assert_eq!(MAX_STATUS_BODY_BYTES, 128 * 1024);
}

#[test]
fn only_exact_loopback_hosts_are_accepted() {
    for good in ["127.0.0.1", "localhost", "LOCALHOST", "::1", "[::1]"] {
        assert!(parse_loopback_host(good).is_ok(), "{good}");
    }
    for bad in [
        "localhost.evil.com",
        "127.0.0.1@evil.com",
        "[::ffff:127.0.0.1]",
        "::ffff:127.0.0.1",
        "127.0.0.2",
        "127.1",
        "0.0.0.0",
        "localhost.",
        "evil.com",
        "127.0.0.1 ",
        "",
    ] {
        assert_eq!(
            parse_loopback_host(bad),
            Err(TransportError::InvalidArgument("host")),
            "{bad}"
        );
        assert_eq!(
            connect_loopback(bad, 1, Duration::from_millis(50), &CancelToken::new()).unwrap_err(),
            TransportError::InvalidArgument("host"),
            "{bad}"
        );
    }
    assert_eq!(parse_loopback_host("localhost"), Ok(LoopbackHost::Localhost));
    assert_eq!(parse_loopback_host("::1"), Ok(LoopbackHost::V6));
}

#[test]
fn connected_peer_must_be_literal_loopback() {
    assert!(is_allowed_peer("127.0.0.1".parse().unwrap()));
    assert!(is_allowed_peer("::1".parse().unwrap()));
    assert!(!is_allowed_peer("127.0.0.2".parse().unwrap()));
    assert!(!is_allowed_peer("0.0.0.0".parse().unwrap()));
    assert!(!is_allowed_peer("192.0.2.1".parse().unwrap()));
    assert!(!is_allowed_peer("::ffff:127.0.0.1".parse().unwrap()));
    assert!(!is_allowed_peer("::".parse().unwrap()));
}

#[test]
fn request_serialization_has_required_headers_and_rejects_forbidden_ones() {
    let req = HttpRequest {
        method: "POST".into(),
        path: "/v1/chat".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: b"{\"a\":1}".to_vec(),
    };
    let bytes = serialize_request(&req, "127.0.0.1:1234").unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.starts_with("POST /v1/chat HTTP/1.1\r\n"));
    assert!(text.contains("Host: 127.0.0.1:1234\r\n"));
    assert!(text.contains("Connection: close\r\n"));
    assert!(text.contains("Content-Type: application/json\r\n"));
    assert!(text.contains("Content-Length: 7\r\n"));
    assert!(!text.to_ascii_lowercase().contains("accept-encoding"));
    assert!(!text.to_ascii_lowercase().contains("cookie"));
    assert!(!text.to_ascii_lowercase().contains("authorization"));
    assert!(text.ends_with("\r\n\r\n{\"a\":1}"));

    for forbidden in [
        "Host", "Connection", "Content-Length", "Transfer-Encoding", "Accept-Encoding",
        "Cookie", "Authorization", "Proxy-Authorization", "Upgrade",
    ] {
        let mut bad = req.clone();
        bad.headers = vec![(forbidden.into(), "x".into())];
        assert_eq!(
            serialize_request(&bad, "127.0.0.1:1"),
            Err(TransportError::InvalidArgument("header")),
            "{forbidden}"
        );
    }
    let mut injected = req.clone();
    injected.headers = vec![("X-Test".into(), "a\r\nInjected: 1".into())];
    assert_eq!(
        serialize_request(&injected, "127.0.0.1:1"),
        Err(TransportError::InvalidArgument("header value"))
    );
    let mut bad_path = req.clone();
    bad_path.path = "/a\nb".into();
    assert_eq!(
        serialize_request(&bad_path, "127.0.0.1:1"),
        Err(TransportError::InvalidArgument("path"))
    );
    assert_eq!(authority_for(LoopbackHost::V6, 9), "[::1]:9");
    assert_eq!(authority_for(LoopbackHost::V4, 9), "127.0.0.1:9");
    assert_eq!(authority_for(LoopbackHost::Localhost, 9), "localhost:9");
}

fn body_response(body: &[u8]) -> Vec<u8> {
    let mut raw = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(body);
    raw
}

fn chunked_response(payloads: &[&[u8]]) -> Vec<u8> {
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
    for payload in payloads {
        raw.extend_from_slice(format!("{:x}\r\n", payload.len()).as_bytes());
        raw.extend_from_slice(payload);
        raw.extend_from_slice(b"\r\n");
    }
    raw.extend_from_slice(b"0\r\n\r\n");
    raw
}

#[test]
fn byte_by_byte_and_chunked_delivery_give_the_same_result() {
    let body = b"hello\r\nworld!\nlast line\n";
    let raw = body_response(body);
    let baseline = {
        let mut sent = false;
        let stream = ScriptedStream::new(raw.clone(), raw.len());
        http_exchange(
            stream,
            "127.0.0.1:1",
            &request("GET", "/x"),
            &HttpConfig::new(Duration::from_secs(5), 1024),
            CancelToken::new(),
            &mut sent,
        )
        .unwrap()
    };
    assert_eq!(baseline.status, 200);
    assert_eq!(baseline.body, body);
    for chunk in [1usize, 2, 3, 7, raw.len()] {
        let mut sent = false;
        let stream = ScriptedStream::new(raw.clone(), chunk);
        let response = http_exchange(
            stream,
            "127.0.0.1:1",
            &request("GET", "/x"),
            &HttpConfig::new(Duration::from_secs(5), 1024),
            CancelToken::new(),
            &mut sent,
        )
        .unwrap();
        assert_eq!(response.status, baseline.status, "chunk {chunk}");
        assert_eq!(response.body, baseline.body, "chunk {chunk}");
        assert!(sent);
    }

    // The same response cut into chunks at arbitrary bytes, including inside
    // a chunk-size line and inside a UTF-8 sequence.
    let raw_chunked = chunked_response(&["こん".as_bytes(), "にちは\n".as_bytes(), b"a\r\nb\n"]);
    let mut baseline_lines = Vec::new();
    for chunk in [1usize, 2, 5, 13, raw_chunked.len()] {
        let mut sent = false;
        let stream = ScriptedStream::new(raw_chunked.clone(), chunk);
        let mut exchange = HttpLineExchange::open(
            stream,
            "127.0.0.1:1",
            &request("GET", "/stream"),
            &HttpConfig::new(Duration::from_secs(5), 1024),
            CancelToken::new(),
            &mut sent,
        )
        .unwrap();
        let mut events = Vec::new();
        while let Some(event) = exchange.next_event().unwrap() {
            events.push(event);
        }
        if chunk == 1 {
            baseline_lines = events.clone();
        } else {
            assert_eq!(events, baseline_lines, "chunk {chunk}");
        }
    }
    assert_eq!(
        baseline_lines,
        vec![
            StreamEvent::Head { status: 200 },
            StreamEvent::Line("こんにちは".into()),
            StreamEvent::Line("a".into()),
            StreamEvent::Line("b".into()),
        ]
    );
}

#[test]
fn lf_and_crlf_headers_and_lines_are_accepted() {
    let mut raw = b"HTTP/1.1 200 Whatever\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\n\n".to_vec();
    let payload = b"one\ntwo\r\nthree\n";
    raw.extend_from_slice(format!("{:x}\r\n", payload.len()).as_bytes());
    raw.extend_from_slice(payload);
    raw.extend_from_slice(b"\r\n0\r\n\r\n");
    let mut sent = false;
    let stream = ScriptedStream::new(raw, 1);
    let mut exchange = HttpLineExchange::open(
        stream,
        "127.0.0.1:1",
        &request("GET", "/"),
        &HttpConfig::new(Duration::from_secs(5), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap();
    assert_eq!(exchange.status(), 200);
    assert_eq!(exchange.next_line().unwrap().as_deref(), Some("one"));
    assert_eq!(exchange.next_line().unwrap().as_deref(), Some("two"));
    assert_eq!(exchange.next_line().unwrap().as_deref(), Some("three"));
    assert_eq!(exchange.next_line().unwrap(), None);
}

#[test]
fn utf8_is_decoded_per_complete_line_with_replacement() {
    let raw = chunked_response(&[
        &[0xE3, 0x81], // start of "こ" split from the rest of its line
        &[0x93, 0xE3, 0x82, 0x93, 0x00 | b'\n'],
        b"ok\xff\xfe\n",
    ]);
    let mut sent = false;
    let stream = ScriptedStream::new(raw, 1);
    let mut exchange = HttpLineExchange::open(
        stream,
        "127.0.0.1:1",
        &request("GET", "/"),
        &HttpConfig::new(Duration::from_secs(5), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap();
    assert_eq!(exchange.next_line().unwrap().as_deref(), Some("こん"));
    assert_eq!(exchange.next_line().unwrap().as_deref(), Some("ok\u{FFFD}\u{FFFD}"));
    assert_eq!(exchange.next_line().unwrap(), None);
}

#[test]
fn content_length_short_fails_but_truncated_chunked_is_normal_eof() {
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc".to_vec();
    let mut sent = false;
    let stream = ScriptedStream::new(raw.clone(), 1);
    let error = http_exchange(
        stream,
        "127.0.0.1:1",
        &request("GET", "/"),
        &HttpConfig::new(Duration::from_secs(5), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap_err();
    assert_eq!(error, TransportError::ConnectionLost);
    assert!(sent);

    // Truncated at every boundary of a chunked body: normal EOF with whatever
    // complete bytes arrived.
    let complete = chunked_response(&[b"hello\n", b"world\n"]);
    for cut in [
        complete.len() - 1,
        complete.len() - 5,
        complete.len() - 9,
        complete.len() - 15,
    ] {
        let mut truncated = complete.clone();
        truncated.truncate(cut);
        let mut sent = false;
        let stream = ScriptedStream::new(truncated, 1);
        let mut exchange = HttpLineExchange::open(
            stream,
            "127.0.0.1:1",
            &request("GET", "/"),
            &HttpConfig::new(Duration::from_secs(5), 1024),
            CancelToken::new(),
            &mut sent,
        )
        .unwrap();
        let mut lines = Vec::new();
        while let Some(line) = exchange.next_line().unwrap() {
            lines.push(line);
        }
        // A truncation can end in a partial final line; everything that
        // arrived before the cut is kept and no error is reported.
        let expected = ["hello", "world"];
        assert!(lines.len() <= expected.len(), "cut {cut}: {lines:?}");
        for (line, want) in lines.iter().zip(expected) {
            assert!(want.starts_with(line), "cut {cut}: {lines:?}");
        }
    }

    // Full exchange on truncated chunked data returns the partial body.
    let truncated = {
        let mut raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\nwor".to_vec();
        raw.truncate(raw.len());
        raw
    };
    let mut sent = false;
    let stream = ScriptedStream::new(truncated, 2);
    let response = http_exchange(
        stream,
        "127.0.0.1:1",
        &request("GET", "/"),
        &HttpConfig::new(Duration::from_secs(5), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hellowor");
    let _ = &mut raw;
}

#[test]
fn malformed_http_is_cannot_parse_response() {
    for raw in [
        b"not http\r\n\r\n".to_vec(),
        b"HTTP/1.1 20 OK\r\n\r\n".to_vec(),
        b"HTTP/1.1 200 OK\r\nBadHeader\r\n\r\n".to_vec(),
        b"HTTP/1.1 200 OK\r\nContent-Length: abc\r\n\r\n".to_vec(),
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\n".to_vec(),
    ] {
        let mut sent = false;
        let stream = ScriptedStream::new(raw, 3);
        let error = http_exchange(
            stream,
            "127.0.0.1:1",
            &request("GET", "/"),
            &HttpConfig::new(Duration::from_secs(5), 1024),
            CancelToken::new(),
            &mut sent,
        )
        .unwrap_err();
        assert_eq!(error, TransportError::CannotParseResponse);
        assert!(sent);
    }
}

#[test]
fn header_line_and_body_limits_are_enforced() {
    // Header block over 64 KiB.
    let mut raw = b"HTTP/1.1 200 OK\r\nX: ".to_vec();
    raw.extend(std::iter::repeat(b'a').take(MAX_HEADER_BYTES + 16));
    raw.extend_from_slice(b"\r\n\r\n");
    let mut sent = false;
    let error = http_exchange(
        ScriptedStream::new(raw, 4096),
        "127.0.0.1:1",
        &request("GET", "/"),
        &HttpConfig::new(Duration::from_secs(5), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap_err();
    assert_eq!(error, TransportError::Limit("line"));
    assert!(sent);

    // Line over the configured limit and the real 8 MiB constant.
    let mut raw = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    raw.extend(std::iter::repeat(b'x').take(32));
    raw.push(b'\n');
    let mut sent = false;
    let mut exchange = HttpLineExchange::open(
        ScriptedStream::new(raw, 8),
        "127.0.0.1:1",
        &request("GET", "/"),
        &HttpConfig {
            timeout: Duration::from_secs(5),
            max_header: MAX_HEADER_BYTES,
            max_line: 16,
            max_body: 1024,
        },
        CancelToken::new(),
        &mut sent,
    )
    .unwrap();
    let error = exchange.next_line().unwrap_err();
    assert_eq!(error, TransportError::Limit("line"));

    let mut raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
    raw.extend_from_slice(format!("{:x}\r\n", MAX_LINE_BYTES + 1).as_bytes());
    raw.extend(std::iter::repeat(b'y').take(MAX_LINE_BYTES + 1));
    raw.extend_from_slice(b"\r\n0\r\n\r\n");
    let mut sent = false;
    let mut exchange = HttpLineExchange::open(
        ScriptedStream::new(raw, 65536),
        "127.0.0.1:1",
        &request("GET", "/"),
        &HttpConfig::new(Duration::from_secs(5), 16 * 1024 * 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap();
    assert_eq!(exchange.next_line().unwrap_err(), TransportError::Limit("line"));

    // Response body over the configured limit after the request was sent.
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n".to_vec();
    raw.extend(std::iter::repeat(b'z').take(100));
    let mut sent = false;
    let error = http_exchange(
        ScriptedStream::new(raw, 7),
        "127.0.0.1:1",
        &request("GET", "/"),
        &HttpConfig::new(Duration::from_secs(5), 10),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap_err();
    assert_eq!(error, TransportError::Limit("body"));
    assert!(sent);
    let _ = raw;
}

#[test]
fn idle_timeout_resets_on_progress_and_fires_when_stalled() {
    // A stream returning WouldBlock forever times out after ~30 ms.
    let mut sent = false;
    let stalled = StalledStream {
        reads: 0,
        wait: Duration::from_millis(2),
    };
    let started = Instant::now();
    let error = http_exchange(
        stalled,
        "127.0.0.1:1",
        &request("GET", "/"),
        &HttpConfig::new(Duration::from_millis(30), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap_err();
    assert_eq!(error, TransportError::TimedOut);
    let elapsed = started.elapsed();
    assert!(elapsed >= Duration::from_millis(25), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    assert!(sent);

    // One byte arrives every ~20 ms while the idle timeout is 300 ms: the total
    // is longer than the timeout but each gap is far shorter, even on a slow CI
    // machine, so it succeeds.
    let raw = body_response(b"0123456789");
    let mut sent = false;
    let paced = ScriptedStream::paced(raw, 1, 1, Duration::from_millis(20));
    let started = Instant::now();
    let response = http_exchange(
        paced,
        "127.0.0.1:1",
        &request("GET", "/"),
        &HttpConfig::new(Duration::from_millis(300), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap();
    assert!(started.elapsed() > Duration::from_millis(300), "{:?}", started.elapsed());
    assert_eq!(response.body, b"0123456789");
}

#[test]
fn write_idle_timeout_starts_at_each_write_not_at_creation() {
    let stream = ScriptedStream::new(Vec::new(), 64);
    let mut io = TransportIo::new(stream, CancelToken::new(), Duration::from_millis(200))
        .with_slice(Duration::from_millis(10));
    let mut sent = false;
    io.write_all(b"one", &mut sent).unwrap();
    thread::sleep(Duration::from_millis(500));
    io.write_all(b"two", &mut sent).unwrap();
    assert!(sent);
    assert_eq!(io.stream_mut().output, b"onetwo");
}

#[test]
fn read_idle_timeout_starts_at_each_read_not_at_creation() {
    let stream = ScriptedStream::new(b"ready".to_vec(), 64);
    let mut io = TransportIo::new(stream, CancelToken::new(), Duration::from_millis(200))
        .with_slice(Duration::from_millis(10));
    thread::sleep(Duration::from_millis(500));
    let mut buffer = [0u8; 8];
    assert_eq!(io.read_some(&mut buffer).unwrap(), 5);
    assert_eq!(&buffer[..5], b"ready");
}

#[test]
fn stalled_write_still_times_out() {
    let mut io = TransportIo::new(StalledWriteStream, CancelToken::new(), Duration::from_millis(120))
        .with_slice(Duration::from_millis(5));
    let mut sent = false;
    let started = Instant::now();
    let error = io.write_all(b"blocked", &mut sent).unwrap_err();
    assert_eq!(error, TransportError::TimedOut);
    assert!(!sent);
    let elapsed = started.elapsed();
    assert!(elapsed >= Duration::from_millis(100), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
}

#[test]
fn cancellation_returns_within_one_second_and_closes_the_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let closed = Arc::new(AtomicBool::new(false));
    let closed_thread = closed.clone();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 4096];
        // Read the request, then wait for the client to close.
        let mut seen = Vec::new();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        loop {
            match socket.read(&mut buffer) {
                Ok(0) => {
                    closed_thread.store(true, Ordering::SeqCst);
                    break;
                }
                Ok(read) => {
                    seen.extend_from_slice(&buffer[..read]);
                    if seen.windows(4).any(|window| window == b"\r\n\r\n") && read == 0 {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let cancel = CancelToken::new();
    let cancel_thread = cancel.clone();
    let trigger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        cancel_thread.cancel();
    });
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(5), &cancel).unwrap();
    let mut sent = false;
    let started = Instant::now();
    let error = http_exchange(
        stream,
        &format!("127.0.0.1:{port}"),
        &request("POST", "/wait"),
        &HttpConfig::new(Duration::from_secs(30), 1024),
        cancel,
        &mut sent,
    )
    .unwrap_err();
    let elapsed = started.elapsed();
    assert_eq!(error, TransportError::Cancelled);
    assert!(elapsed >= Duration::from_millis(70), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    assert!(sent);
    trigger.join().unwrap();
    server.join().unwrap();
    assert!(closed.load(Ordering::SeqCst));
}

#[test]
fn pre_cancelled_token_never_connects() {
    for host in ["127.0.0.1", "::1", "localhost"] {
        let cancel = CancelToken::new();
        cancel.cancel();
        let started = Instant::now();
        let error = connect_loopback(host, 1, Duration::from_secs(30), &cancel).unwrap_err();
        assert_eq!(error, TransportError::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}

#[test]
fn cancel_while_connect_is_waiting_returns_within_one_second() {
    set_test_connect_delay(500);
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    let trigger_thread = thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        trigger.cancel();
    });
    let started = Instant::now();
    let error = connect_loopback("127.0.0.1", 1, Duration::from_secs(30), &cancel).unwrap_err();
    let elapsed = started.elapsed();
    set_test_connect_delay(0);
    trigger_thread.join().unwrap();
    assert_eq!(error, TransportError::Cancelled);
    assert!(elapsed >= Duration::from_millis(60), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
}

#[test]
fn refused_loopback_connect_is_cannot_connect_within_five_seconds() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    for host in ["127.0.0.1", "::1", "localhost"] {
        let started = Instant::now();
        let error = connect_loopback(host, port, Duration::from_secs(30), &CancelToken::new())
            .unwrap_err();
        assert_eq!(error, TransportError::CannotConnect, "{host}");
        assert!(started.elapsed() < Duration::from_secs(5), "{host}: {:?}", started.elapsed());
    }
}

#[test]
fn timeout_on_a_silent_server_is_timed_out() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 4096];
        let _ = socket.read(&mut buffer);
        thread::sleep(Duration::from_millis(400));
    });
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(2), &CancelToken::new())
        .unwrap();
    let mut sent = false;
    let started = Instant::now();
    let error = http_exchange(
        stream,
        &format!("127.0.0.1:{port}"),
        &request("GET", "/"),
        &HttpConfig::new(Duration::from_millis(150), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap_err();
    assert_eq!(error, TransportError::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(sent);
    server.join().unwrap();
}

#[test]
fn redirects_are_not_followed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let accepted_thread = accepted.clone();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        accepted_thread.fetch_add(1, Ordering::SeqCst);
        let mut buffer = [0u8; 4096];
        let mut seen = Vec::new();
        socket
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        while !seen.windows(4).any(|window| window == b"\r\n\r\n") {
            match socket.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => seen.extend_from_slice(&buffer[..read]),
                Err(_) => break,
            }
        }
        let body = b"redirect";
        let response = format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://192.0.2.1/elsewhere\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = socket.write_all(response.as_bytes());
        let _ = socket.write_all(body);
        let _ = socket.flush();
        // Watch briefly for a second connection to the same listener.
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_millis(150);
        while Instant::now() < deadline {
            match listener.accept() {
                Ok(_) => {
                    accepted_thread.fetch_add(1, Ordering::SeqCst);
                }
                Err(_) => thread::sleep(Duration::from_millis(10)),
            }
        }
    });
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(2), &CancelToken::new())
        .unwrap();
    let mut sent = false;
    let response = http_exchange(
        stream,
        &format!("127.0.0.1:{port}"),
        &request("POST", "/chat"),
        &HttpConfig::new(Duration::from_secs(2), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap();
    assert_eq!(response.status, 307);
    assert_eq!(response.body, b"redirect");
    server.join().unwrap();
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
}

#[test]
fn loopback_connection_sends_one_close_delimited_request_without_credentials() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 8192];
        let mut seen = Vec::new();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        while !seen.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = socket.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            seen.extend_from_slice(&buffer[..read]);
        }
        let text = String::from_utf8_lossy(&seen).to_string();
        let body = b"{\"ok\":true}";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(response.as_bytes()).unwrap();
        socket.write_all(body).unwrap();
        socket.flush().unwrap();
        text
    });
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(2), &CancelToken::new())
        .unwrap();
    let mut sent = false;
    let response = http_exchange(
        stream,
        &format!("127.0.0.1:{port}"),
        &request("POST", "/api/chat"),
        &HttpConfig::new(Duration::from_secs(2), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"{\"ok\":true}");
    let request_text = server.join().unwrap();
    assert!(request_text.starts_with("POST /api/chat HTTP/1.1\r\n"));
    assert!(request_text.to_ascii_lowercase().contains("connection: close\r\n"));
    assert!(request_text.to_ascii_lowercase().contains("content-length: 2\r\n"));
    assert!(!request_text.to_ascii_lowercase().contains("accept-encoding"));
    assert!(!request_text.to_ascii_lowercase().contains("cookie"));
    assert!(!request_text.to_ascii_lowercase().contains("authorization"));
}

#[test]
fn localhost_connects_without_dns_to_ipv4_listener() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, peer) = listener.accept().unwrap();
        assert!(peer.ip().to_string() == "127.0.0.1");
        let mut buffer = [0u8; 1024];
        let _ = socket.read(&mut buffer);
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
    });
    let stream = connect_loopback("localhost", port, Duration::from_secs(2), &CancelToken::new())
        .unwrap();
    let mut sent = false;
    let response = http_exchange(
        stream,
        &format!("localhost:{port}"),
        &request("GET", "/local"),
        &HttpConfig::new(Duration::from_secs(2), 1024),
        CancelToken::new(),
        &mut sent,
    )
    .unwrap();
    assert_eq!(response.body, b"ok");
    server.join().unwrap();
}

#[test]
fn websocket_handshake_and_frames_over_in_memory_stream() {
    // Scripted server bytes: valid 101 handshake then a fragmented text frame
    // with an interleaved ping, then close.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = Vec::new();
        let mut byte = [0u8; 1];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = socket.read(&mut byte).unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&byte[..read]);
        }
        let text = String::from_utf8_lossy(&request);
        assert!(text.contains("Upgrade: websocket\r\n"));
        assert!(!text.to_ascii_lowercase().contains("sec-websocket-extensions"));
        let key = text
            .lines()
            .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
            .unwrap()
            .trim()
            .to_string();
        let accept = websocket_accept(&key);
        let response = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        socket.write_all(response.as_bytes()).unwrap();
        // Two text fragments and a ping in between.
        write_server_frame(&mut socket, 0x01, b"hel", false);
        write_server_frame(&mut socket, 0x09, b"pi", true);
        write_server_frame(&mut socket, 0x00, b"lo", true);
        // Read client's pong and close.
        let pong = read_client_frame(&mut socket);
        assert_eq!(pong.0, 0x0A);
        assert_eq!(pong.1, b"pi");
        write_server_frame(&mut socket, 0x08, &[0x03, 0xE8], true);
        let close = read_client_frame(&mut socket);
        assert_eq!(close.0, 0x08);
    });
    let cancel = CancelToken::new();
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(2), &cancel).unwrap();
    let config = WebSocketConfig::default();
    let mut ws = WebSocket::handshake(stream, &format!("127.0.0.1:{port}"), "/ws", &config, cancel)
        .unwrap();
    assert_eq!(ws.receive().unwrap(), WsMessage::Text("hello".into()));
    assert_eq!(ws.receive().unwrap(), WsMessage::Closed);
    server.join().unwrap();
}

fn write_server_frame(socket: &mut TcpStream, first: u8, payload: &[u8], fin: bool) {
    let mut frame = vec![(if fin { 0x80 } else { 0 }) | first];
    if payload.len() < 126 {
        frame.push(payload.len() as u8);
    } else if payload.len() <= 0xFFFF {
        frame.push(126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    socket.write_all(&frame).unwrap();
}

fn read_client_frame(socket: &mut TcpStream) -> (u8, Vec<u8>) {
    let mut head = [0u8; 2];
    socket.read_exact(&mut head).unwrap();
    let mut length = (head[1] & 0x7F) as usize;
    if length == 126 {
        let mut ext = [0u8; 2];
        socket.read_exact(&mut ext).unwrap();
        length = u16::from_be_bytes(ext) as usize;
    } else if length == 127 {
        let mut ext = [0u8; 8];
        socket.read_exact(&mut ext).unwrap();
        length = u64::from_be_bytes(ext) as usize;
    }
    assert_ne!(head[1] & 0x80, 0, "client frame must be masked");
    let mut mask = [0u8; 4];
    socket.read_exact(&mut mask).unwrap();
    let mut payload = vec![0u8; length];
    socket.read_exact(&mut payload).unwrap();
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[index % 4];
    }
    (head[0] & 0x0F, payload)
}

fn read_ws_request(socket: &mut TcpStream) -> String {
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut request = Vec::new();
    let mut byte = [0u8; 1];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = socket.read(&mut byte).unwrap();
        if read == 0 {
            break;
        }
        request.extend_from_slice(&byte[..read]);
    }
    String::from_utf8_lossy(&request).to_string()
}

fn ws_key_from(request: &str) -> String {
    request
        .lines()
        .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
        .unwrap()
        .trim()
        .to_string()
}

fn write_ws_handshake(socket: &mut TcpStream, accept: &str, extra: &str) {
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n{extra}\r\n"
    );
    socket.write_all(response.as_bytes()).unwrap();
}

fn read_close_code(socket: &mut TcpStream) -> (u8, Vec<u8>) {
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    read_client_frame(socket)
}

#[test]
fn websocket_rejects_bad_accept_and_server_extensions() {
    for (accept_override, extra, should_pass) in [
        (Some("wrong-accept"), "", false),
        (None, "Sec-WebSocket-Extensions: permessage-deflate\r\n", false),
        (None, "", true),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let request = read_ws_request(&mut socket);
            assert!(!request.to_ascii_lowercase().contains("sec-websocket-extensions"));
            assert!(!request.to_ascii_lowercase().contains("permessage-deflate"));
            let key = ws_key_from(&request);
            let accept = accept_override
                .map(|value| value.to_string())
                .unwrap_or_else(|| websocket_accept(&key));
            write_ws_handshake(&mut socket, &accept, extra);
            // Keep the connection alive briefly if the handshake is accepted.
            if should_accept(extra, accept_override) {
                let frame = read_close_code(&mut socket);
                assert_eq!(frame.0, 0x08);
            }
            request
        });
        let cancel = CancelToken::new();
        let stream =
            connect_loopback("127.0.0.1", port, Duration::from_secs(2), &cancel).unwrap();
        let result = WebSocket::handshake(
            stream,
            &format!("127.0.0.1:{port}"),
            "/ws",
            &WebSocketConfig::default(),
            cancel,
        );
        if should_pass {
            let mut ws = result.unwrap();
            ws.send_close(1000, "").unwrap();
            server.join().unwrap();
        } else {
            assert_eq!(result.err(), Some(TransportError::CannotParseResponse));
            server.join().unwrap();
        }
    }
}

fn should_accept(extra: &str, accept_override: Option<&str>) -> bool {
    accept_override.is_none() && extra.is_empty()
}

#[test]
fn websocket_uses_a_fresh_mask_every_frame_and_answers_ping_with_masked_pong() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = read_ws_request(&mut socket);
        let key = ws_key_from(&request);
        write_ws_handshake(&mut socket, &websocket_accept(&key), "");
        // Read two masked client text frames, recording their mask keys.
        let mut masks = Vec::new();
        for expected in ["one", "two"] {
            let (opcode, payload, mask) = read_client_frame_masked(&mut socket);
            assert_eq!(opcode, 0x01);
            assert_eq!(payload, expected.as_bytes());
            masks.push(mask);
        }
        // Ping, read the client's masked pong, then send a text message.
        write_server_frame(&mut socket, 0x09, b"ping-data", true);
        let (opcode, payload, mask) = read_client_frame_masked(&mut socket);
        assert_eq!(opcode, 0x0A);
        assert_eq!(payload, b"ping-data");
        masks.push(mask);
        write_server_frame(&mut socket, 0x01, b"ok", true);
        let (opcode, payload, mask) = read_client_frame_masked(&mut socket);
        assert_eq!(opcode, 0x08);
        assert_eq!(payload, 1000u16.to_be_bytes());
        masks.push(mask);
        masks
    });
    let cancel = CancelToken::new();
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(2), &cancel).unwrap();
    let mut ws = WebSocket::handshake(
        stream,
        &format!("127.0.0.1:{port}"),
        "/ws",
        &WebSocketConfig::default(),
        cancel,
    )
    .unwrap();
    ws.send_text("one").unwrap();
    ws.send_text("two").unwrap();
    assert_eq!(ws.receive().unwrap(), WsMessage::Text("ok".into()));
    ws.send_close(1000, "").unwrap();
    let masks = server.join().unwrap();
    assert_eq!(masks.len(), 4);
    for index in 0..masks.len() {
        for other in index + 1..masks.len() {
            assert_ne!(masks[index], masks[other], "masks {masks:?}");
        }
    }
}

fn read_client_frame_masked(socket: &mut TcpStream) -> (u8, Vec<u8>, [u8; 4]) {
    let mut head = [0u8; 2];
    socket.read_exact(&mut head).unwrap();
    let mut length = (head[1] & 0x7F) as usize;
    if length == 126 {
        let mut ext = [0u8; 2];
        socket.read_exact(&mut ext).unwrap();
        length = u16::from_be_bytes(ext) as usize;
    } else if length == 127 {
        let mut ext = [0u8; 8];
        socket.read_exact(&mut ext).unwrap();
        length = u64::from_be_bytes(ext) as usize;
    }
    assert_ne!(head[1] & 0x80, 0, "client frame must be masked");
    let mut mask = [0u8; 4];
    socket.read_exact(&mut mask).unwrap();
    let mut payload = vec![0u8; length];
    socket.read_exact(&mut payload).unwrap();
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[index % 4];
    }
    (head[0] & 0x0F, payload, mask)
}

#[test]
fn websocket_malformed_frames_close_with_1002_or_1007() {
    // Each case: server sends bytes after handshake; client's receive() must
    // fail with ConnectionLost; server reads the client's close frame code.
    let cases: Vec<(Vec<u8>, u16)> = vec![
        // RSV1 set on a text frame.
        (vec![0xC1, 0x02, b'h', b'i'], 1002),
        // Server frame with the mask bit set (servers must not mask).
        (vec![0x81, 0x82, 0x00, 0x00, 0x00, 0x00, b'h', b'i'], 1002),
        // Continuation without a started message.
        (vec![0x80, 0x02, b'h', b'i'], 1002),
        // New text frame while a fragmented message is open.
        (
            vec![0x01, 0x01, b'a', 0x81, 0x01, b'b'],
            1002,
        ),
        // Fragmented ping control frame.
        (vec![0x09, 0x00], 1002),
        // Invalid UTF-8 in a text message.
        (vec![0x81, 0x02, 0xFF, 0xFE], 1007),
    ];
    for (bytes, expected_code) in cases {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let frame_bytes = bytes.clone();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let request = read_ws_request(&mut socket);
            let key = ws_key_from(&request);
            write_ws_handshake(&mut socket, &websocket_accept(&key), "");
            socket.write_all(&frame_bytes).unwrap();
            let (opcode, payload) = read_close_code(&mut socket);
            assert_eq!(opcode, 0x08);
            assert!(payload.len() >= 2);
            u16::from_be_bytes([payload[0], payload[1]])
        });
        let cancel = CancelToken::new();
        let stream =
            connect_loopback("127.0.0.1", port, Duration::from_secs(2), &cancel).unwrap();
        let mut ws = WebSocket::handshake(
            stream,
            &format!("127.0.0.1:{port}"),
            "/ws",
            &WebSocketConfig::default(),
            cancel,
        )
        .unwrap();
        assert_eq!(ws.receive().unwrap_err(), TransportError::ConnectionLost);
        assert_eq!(server.join().unwrap(), expected_code, "bytes {bytes:?}");
    }
}

#[test]
fn websocket_message_limit_closes_with_1009() {
    // Single oversized frame with a small configured limit.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = read_ws_request(&mut socket);
        let key = ws_key_from(&request);
        write_ws_handshake(&mut socket, &websocket_accept(&key), "");
        write_server_frame(&mut socket, 0x01, b"0123456789abcdefX", true);
        let (opcode, payload) = read_close_code(&mut socket);
        assert_eq!(opcode, 0x08);
        u16::from_be_bytes([payload[0], payload[1]])
    });
    let cancel = CancelToken::new();
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(2), &cancel).unwrap();
    let mut config = WebSocketConfig::default();
    config.max_message = 16;
    let mut ws =
        WebSocket::handshake(stream, &format!("127.0.0.1:{port}"), "/ws", &config, cancel)
            .unwrap();
    assert_eq!(
        ws.receive().unwrap_err(),
        TransportError::Limit("websocket message")
    );
    assert_eq!(server.join().unwrap(), 1009);

    // Accumulated fragments over the limit also close with 1009.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = read_ws_request(&mut socket);
        let key = ws_key_from(&request);
        write_ws_handshake(&mut socket, &websocket_accept(&key), "");
        write_server_frame(&mut socket, 0x01, b"0123456789", false);
        write_server_frame(&mut socket, 0x00, b"abcdefg", true);
        let (opcode, payload) = read_close_code(&mut socket);
        assert_eq!(opcode, 0x08);
        u16::from_be_bytes([payload[0], payload[1]])
    });
    let cancel = CancelToken::new();
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(2), &cancel).unwrap();
    let mut ws =
        WebSocket::handshake(stream, &format!("127.0.0.1:{port}"), "/ws", &config, cancel)
            .unwrap();
    assert_eq!(
        ws.receive().unwrap_err(),
        TransportError::Limit("websocket message")
    );
    assert_eq!(server.join().unwrap(), 1009);
}

#[test]
fn websocket_reassembles_fragmented_text_and_binary_byte_by_byte() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = read_ws_request(&mut socket);
        let key = ws_key_from(&request);
        let mut handshake = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            websocket_accept(&key)
        )
        .into_bytes();
        // Text split in the middle of a UTF-8 character, sent byte by byte.
        let payload = "こんにちは".as_bytes();
        write_frame_bytes(&mut handshake, 0x01, &payload[..2], false);
        write_frame_bytes(&mut handshake, 0x00, &payload[2..5], false);
        write_frame_bytes(&mut handshake, 0x00, &payload[5..], true);
        // Fragmented binary message.
        write_frame_bytes(&mut handshake, 0x02, &[1, 2, 3], false);
        write_frame_bytes(&mut handshake, 0x00, &[4, 5], true);
        // Close.
        write_frame_bytes(&mut handshake, 0x08, &1000u16.to_be_bytes(), true);
        for byte in handshake {
            socket.write_all(&[byte]).unwrap();
        }
        let _ = read_close_code(&mut socket);
    });
    let cancel = CancelToken::new();
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(2), &cancel).unwrap();
    let mut ws = WebSocket::handshake(
        stream,
        &format!("127.0.0.1:{port}"),
        "/ws",
        &WebSocketConfig::default(),
        cancel,
    )
    .unwrap();
    assert_eq!(ws.receive().unwrap(), WsMessage::Text("こんにちは".into()));
    assert_eq!(ws.receive().unwrap(), WsMessage::Binary(vec![1, 2, 3, 4, 5]));
    assert_eq!(ws.receive().unwrap(), WsMessage::Closed);
    server.join().unwrap();
}

fn write_frame_bytes(out: &mut Vec<u8>, first: u8, payload: &[u8], fin: bool) {
    out.push((if fin { 0x80 } else { 0 }) | first);
    if payload.len() < 126 {
        out.push(payload.len() as u8);
    } else if payload.len() <= 0xFFFF {
        out.push(126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
}

#[test]
fn websocket_accepts_a_100_000_000_byte_fragmented_message_and_rejects_one_more() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let half = 50_000_000usize;
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = read_ws_request(&mut socket);
        let key = ws_key_from(&request);
        let handshake = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            websocket_accept(&key)
        );
        socket.write_all(handshake.as_bytes()).unwrap();
        // First fragment of exactly 50,000,000 bytes.
        let mut header = vec![0x01u8, 127];
        header.extend_from_slice(&(half as u64).to_be_bytes());
        socket.write_all(&header).unwrap();
        let chunk = vec![b'a'; 64 * 1024];
        let mut left = half;
        while left > 0 {
            let take = left.min(chunk.len());
            socket.write_all(&chunk[..take]).unwrap();
            left -= take;
        }
        // Final continuation fragment completing 100,000,000 bytes.
        let mut header = vec![0x80u8, 127];
        header.extend_from_slice(&(half as u64).to_be_bytes());
        socket.write_all(&header).unwrap();
        let mut left = half;
        while left > 0 {
            let take = left.min(chunk.len());
            socket.write_all(&chunk[..take]).unwrap();
            left -= take;
        }
        // A close frame lets the client finish cleanly.
        write_server_frame(&mut socket, 0x08, &[0x03, 0xE8], true);
        let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = read_client_frame(&mut socket);
    });
    let cancel = CancelToken::new();
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(5), &cancel).unwrap();
    let config = WebSocketConfig::default();
    assert_eq!(config.max_message, 100_000_000);
    let mut ws = WebSocket::handshake(stream, &format!("127.0.0.1:{port}"), "/ws", &config, cancel)
        .unwrap();
    match ws.receive().unwrap() {
        WsMessage::Text(text) => {
            assert_eq!(text.len(), 100_000_000);
            assert!(text.bytes().all(|byte| byte == b'a'));
        }
        other => panic!("unexpected message {other:?}"),
    }
    assert_eq!(ws.receive().unwrap(), WsMessage::Closed);
    server.join().unwrap();

    // One byte over the limit is refused with 1009 before reading payload.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = read_ws_request(&mut socket);
        let key = ws_key_from(&request);
        write_ws_handshake(&mut socket, &websocket_accept(&key), "");
        let mut header = vec![0x81u8, 127];
        header.extend_from_slice(&100_000_001u64.to_be_bytes());
        socket.write_all(&header).unwrap();
        let (opcode, payload) = read_close_code(&mut socket);
        assert_eq!(opcode, 0x08);
        u16::from_be_bytes([payload[0], payload[1]])
    });
    let cancel = CancelToken::new();
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(2), &cancel).unwrap();
    let mut ws = WebSocket::handshake(
        stream,
        &format!("127.0.0.1:{port}"),
        "/ws",
        &WebSocketConfig::default(),
        cancel,
    )
    .unwrap();
    assert_eq!(
        ws.receive().unwrap_err(),
        TransportError::Limit("websocket message")
    );
    assert_eq!(server.join().unwrap(), 1009);
}

#[test]
fn split_websocket_writer_shares_masks_and_serializes_with_the_reader() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = read_ws_request(&mut socket);
        let key = ws_key_from(&request);
        write_ws_handshake(&mut socket, &websocket_accept(&key), "");
        // Ping first, then read the writer's text frame and the reader's pong
        // (both must be masked with distinct masks), then close.
        write_server_frame(&mut socket, 0x09, b"p", true);
        let (opcode1, payload1, mask1) = read_client_frame_masked(&mut socket);
        let (opcode2, payload2, mask2) = read_client_frame_masked(&mut socket);
        assert_eq!(opcode1, 0x01);
        assert_eq!(payload1, b"hello");
        assert_eq!(opcode2, 0x0A);
        assert_eq!(payload2, b"p");
        assert_ne!(mask1, mask2);
        write_server_frame(&mut socket, 0x08, &[0x03, 0xE8], true);
        let (opcode3, payload3, mask3) = read_client_frame_masked(&mut socket);
        assert_eq!(opcode3, 0x08);
        assert_eq!(payload3, &[0x03, 0xE8]);
        assert_ne!(mask2, mask3);
    });
    let cancel = CancelToken::new();
    let stream = connect_loopback("127.0.0.1", port, Duration::from_secs(2), &cancel).unwrap();
    let mut ws = WebSocket::handshake(
        stream,
        &format!("127.0.0.1:{port}"),
        "/ws",
        &WebSocketConfig::default(),
        cancel,
    )
    .unwrap();
    let mut writer = ws.clone_writer().unwrap();
    writer.send_text("hello").unwrap();
    assert_eq!(ws.receive().unwrap(), WsMessage::Closed);
    server.join().unwrap();
}
