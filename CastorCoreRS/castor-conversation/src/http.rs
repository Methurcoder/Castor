//! HTTP/1.1 text transport foundation over a supplied byte stream.
//!
//! Rules enforced here (phase 5, module C):
//! - one connection per request, `Connection: close`, no compression request,
//!   no cookies or authentication headers;
//! - no redirects are followed (a 3xx response is returned as the final
//!   response);
//! - read waits are sliced and check cancellation and the idle deadline;
//! - `Content-Length` short bodies fail with `ConnectionLost`; truncated
//!   chunked bodies finish normally, matching the Mac URLSession behavior;
//! - lines split on LF or CRLF only, decoded as UTF-8 per complete line with
//!   U+FFFD replacement;
//! - header, line and body size limits are checked before allocating.

use std::collections::VecDeque;
use std::io;
use std::net::TcpStream;
use std::time::Duration;

use crate::net::{
    connect_loopback, CancelToken, LoopbackHost, SentObserver, TransportError, TransportIo,
    TransportStream, MAX_AUDIO_BODY_BYTES, MAX_CHAT_BODY_BYTES, MAX_HEADER_BYTES, MAX_LINE_BYTES,
    MAX_REQUEST_BODY_BYTES, MAX_STATUS_BODY_BYTES, MAX_WEBSOCKET_MESSAGE_BYTES, WAIT_SLICE,
};

/// Request handed to the transport. Headers are ordinary application headers;
/// hop-by-hop and credential headers are rejected so the transport controls
/// them.
#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
pub struct HttpConfig {
    pub timeout: Duration,
    pub max_header: usize,
    pub max_line: usize,
    pub max_body: usize,
}

impl HttpConfig {
    pub fn new(timeout: Duration, max_body: usize) -> Self {
        Self {
            timeout,
            max_header: MAX_HEADER_BYTES,
            max_line: MAX_LINE_BYTES,
            max_body,
        }
    }
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self::new(Duration::from_secs(180), MAX_CHAT_BODY_BYTES)
    }
}

/// Exposes the shared constants for callers choosing per-request limits.
pub const LIMITS: (usize, usize, usize, usize, usize, usize) = (
    MAX_HEADER_BYTES,
    MAX_LINE_BYTES,
    MAX_CHAT_BODY_BYTES,
    MAX_WEBSOCKET_MESSAGE_BYTES,
    MAX_AUDIO_BODY_BYTES,
    MAX_STATUS_BODY_BYTES,
);

/// Builds the `Host` header value for a loopback endpoint.
pub fn authority_for(host: LoopbackHost, port: u16) -> String {
    match host {
        LoopbackHost::V4 => format!("127.0.0.1:{port}"),
        LoopbackHost::V6 => format!("[::1]:{port}"),
        LoopbackHost::Localhost => format!("localhost:{port}"),
    }
}

fn is_token_char(byte: u8) -> bool {
    matches!(
        byte,
        b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
    ) || byte.is_ascii_alphanumeric()
}

fn is_forbidden_header(name: &str) -> bool {
    matches!(
        name,
        "host"
            | "connection"
            | "content-length"
            | "transfer-encoding"
            | "accept-encoding"
            | "cookie"
            | "cookie2"
            | "authorization"
            | "proxy-authorization"
            | "proxy-connection"
            | "upgrade"
            | "keep-alive"
            | "te"
            | "trailer"
    )
}

/// Serializes one request with the transport-controlled headers.
pub fn serialize_request(
    request: &HttpRequest,
    authority: &str,
) -> Result<Vec<u8>, TransportError> {
    if request.method.is_empty()
        || request.method.len() > 16
        || !request
            .method
            .bytes()
            .all(|byte| byte.is_ascii_uppercase())
    {
        return Err(TransportError::InvalidArgument("method"));
    }
    if !request.path.starts_with('/')
        || request.path.is_empty()
        || request
            .path
            .bytes()
            .any(|byte| !(0x21..=0x7E).contains(&byte))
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
    if request.body.len() > MAX_REQUEST_BODY_BYTES {
        return Err(TransportError::Limit("request body"));
    }

    let mut out = Vec::new();
    let estimated = 64 + authority.len()
        + request.path.len()
        + request
            .headers
            .iter()
            .map(|(name, value)| name.len() + value.len() + 4)
            .sum::<usize>()
        + request.body.len();
    out.try_reserve(estimated)
        .map_err(|_| TransportError::Allocation)?;
    out.extend_from_slice(request.method.as_bytes());
    out.push(b' ');
    out.extend_from_slice(request.path.as_bytes());
    out.extend_from_slice(b" HTTP/1.1\r\nHost: ");
    out.extend_from_slice(authority.as_bytes());
    out.extend_from_slice(b"\r\nConnection: close\r\n");

    let mut header_bytes = out.len();
    for (name, value) in &request.headers {
        if name.is_empty() || name.len() > 256 || !name.bytes().all(is_token_char) {
            return Err(TransportError::InvalidArgument("header name"));
        }
        let lower = name.to_ascii_lowercase();
        if is_forbidden_header(&lower) {
            return Err(TransportError::InvalidArgument("header"));
        }
        if value
            .bytes()
            .any(|byte| byte == b'\r' || byte == b'\n' || byte == 0)
        {
            return Err(TransportError::InvalidArgument("header value"));
        }
        header_bytes += name.len() + value.len() + 4;
        if header_bytes > MAX_HEADER_BYTES {
            return Err(TransportError::Limit("request headers"));
        }
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    if !request.body.is_empty() || request.method == "POST" {
        out.extend_from_slice(format!("Content-Length: {}\r\n", request.body.len()).as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    if !request.body.is_empty() {
        out.extend_from_slice(&request.body);
    }
    Ok(out)
}

struct Line {
    bytes: Vec<u8>,
    raw_len: usize,
    eof: bool,
}

/// Buffered connection wrapper shared by HTTP and WebSocket.
pub struct Conn<S: TransportStream> {
    pub(crate) io: TransportIo<S>,
    buffer: Vec<u8>,
    start: usize,
}

impl<S: TransportStream> Conn<S> {
    pub fn new(stream: S, cancel: CancelToken, timeout: Duration) -> Self {
        Self {
            io: TransportIo::new(stream, cancel, timeout),
            buffer: Vec::new(),
            start: 0,
        }
    }

    #[cfg(test)]
    pub fn with_slice(mut self, slice: Duration) -> Self {
        self.io = self.io.with_slice(slice);
        self
    }

    #[cfg(test)]
    pub fn into_parts(self) -> (TransportIo<S>, Vec<u8>, usize) {
        (self.io, self.buffer, self.start)
    }

    #[cfg(test)]
    pub fn from_parts(io: TransportIo<S>, buffer: Vec<u8>, start: usize) -> Self {
        Self { io, buffer, start }
    }

    pub fn is_cancelled(&self) -> bool {
        self.io.is_cancelled()
    }

    fn buffered(&self) -> usize {
        self.buffer.len() - self.start
    }

    fn compact(&mut self) {
        if self.start == 0 {
            return;
        }
        if self.start == self.buffer.len() {
            self.buffer.clear();
            self.start = 0;
        } else if self.start >= 4096 && self.start * 2 >= self.buffer.len() {
            self.buffer.drain(..self.start);
            self.start = 0;
        }
    }

    /// Reads more bytes into the buffer. Returns 0 on EOF.
    fn fill(&mut self) -> Result<usize, TransportError> {
        self.compact();
        let mut chunk = [0u8; 8192];
        let read = self.io.read_some(&mut chunk)?;
        if read > 0 {
            self.buffer
                .try_reserve(read)
                .map_err(|_| TransportError::Allocation)?;
            self.buffer.extend_from_slice(&chunk[..read]);
        }
        Ok(read)
    }

    /// Reads one LF/CRLF line. Returns the partial line with `eof = true` when
    /// the connection closes before a newline. `max_len` counts content bytes
    /// without the line terminator.
    fn read_line(&mut self, max_len: usize) -> Result<Line, TransportError> {
        loop {
            if let Some(offset) = self.buffer[self.start..].iter().position(|&b| b == b'\n') {
                if offset > max_len {
                    return Err(TransportError::Limit("line"));
                }
                let end = self.start + offset + 1;
                let raw_len = end - self.start;
                let mut bytes = Vec::new();
                bytes
                    .try_reserve(offset + 1)
                    .map_err(|_| TransportError::Allocation)?;
                bytes.extend_from_slice(&self.buffer[self.start..end - 1]);
                if bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
                self.start = end;
                return Ok(Line {
                    bytes,
                    raw_len,
                    eof: false,
                });
            }
            if self.buffered() > max_len {
                return Err(TransportError::Limit("line"));
            }
            if self.fill()? == 0 {
                let remaining = self.buffered();
                let mut bytes = Vec::new();
                bytes
                    .try_reserve(remaining)
                    .map_err(|_| TransportError::Allocation)?;
                bytes.extend_from_slice(&self.buffer[self.start..]);
                self.start = self.buffer.len();
                return Ok(Line {
                    bytes,
                    raw_len: remaining,
                    eof: true,
                });
            }
        }
    }

    /// Reads raw bytes, first draining the buffer, then the stream. Returns 0
    /// on EOF.
    pub(crate) fn read_raw(&mut self, out: &mut [u8]) -> Result<usize, TransportError> {
        if out.is_empty() {
            return Ok(0);
        }
        let available = self.buffered();
        if available > 0 {
            let take = available.min(out.len());
            out[..take].copy_from_slice(&self.buffer[self.start..self.start + take]);
            self.start += take;
            return Ok(take);
        }
        self.io.read_some(out)
    }

    pub(crate) fn write_all(&mut self, data: &[u8]) -> Result<(), TransportError> {
        let mut sent = false;
        self.io.write_all(data, &mut sent)
    }

    pub(crate) fn write_all_observed(
        &mut self,
        data: &[u8],
        sent: &mut dyn SentObserver,
    ) -> Result<(), TransportError> {
        self.io.write_all(data, sent)
    }
}

impl Conn<TcpStream> {
    /// Duplicates the connected socket for a split writer (WebSocket
    /// full-duplex sends while the reader waits in the original stream).
    /// Buffered read bytes stay with this connection.
    pub fn try_clone_stream(&mut self) -> io::Result<TcpStream> {
        self.io.stream_mut().try_clone()
    }
}

/// Parses an HTTP status line and header block from `conn`.
pub fn read_head<S: TransportStream>(
    conn: &mut Conn<S>,
    max_header: usize,
) -> Result<(u16, Vec<(String, String)>), TransportError> {
    let mut total = 0usize;
    let status_line = conn.read_line(max_header)?;
    total += status_line.raw_len;
    if total > max_header {
        return Err(TransportError::Limit("headers"));
    }
    if status_line.eof && status_line.bytes.is_empty() {
        return Err(TransportError::CannotParseResponse);
    }
    let status_text = std::str::from_utf8(&status_line.bytes)
        .map_err(|_| TransportError::CannotParseResponse)?;
    let mut pieces = status_text.splitn(3, ' ');
    let version = pieces.next().ok_or(TransportError::CannotParseResponse)?;
    let code = pieces.next().ok_or(TransportError::CannotParseResponse)?;
    if !version.starts_with("HTTP/1.") || code.len() != 3 || !code.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(TransportError::CannotParseResponse);
    }
    let status: u16 = code
        .parse()
        .map_err(|_| TransportError::CannotParseResponse)?;
    if !(100..=999).contains(&status) {
        return Err(TransportError::CannotParseResponse);
    }

    let mut headers = Vec::new();
    loop {
        if total >= max_header {
            return Err(TransportError::Limit("headers"));
        }
        let line = conn.read_line(max_header - total)?;
        total += line.raw_len;
        if total > max_header {
            return Err(TransportError::Limit("headers"));
        }
        if line.eof {
            return Err(TransportError::CannotParseResponse);
        }
        if line.bytes.is_empty() {
            break;
        }
        let text = std::str::from_utf8(&line.bytes)
            .map_err(|_| TransportError::CannotParseResponse)?;
        let (name, value) = text
            .split_once(':')
            .ok_or(TransportError::CannotParseResponse)?;
        if name.is_empty() || !name.bytes().all(is_token_char) {
            return Err(TransportError::CannotParseResponse);
        }
        let value = value.trim_matches(|c| c == ' ' || c == '\t');
        if value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
            return Err(TransportError::CannotParseResponse);
        }
        headers
            .try_reserve(1)
            .map_err(|_| TransportError::Allocation)?;
        headers.push((name.to_ascii_lowercase(), value.to_string()));
    }
    Ok((status, headers))
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Response body framing chosen from the response headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyMode {
    Length(u64),
    Chunked,
    Eof,
}

fn body_mode(headers: &[(String, String)]) -> Result<BodyMode, TransportError> {
    if let Some(value) = header_value(headers, "transfer-encoding") {
        let mut last = "";
        for token in value.split(',') {
            let token = token.trim();
            if !token.is_empty() {
                last = token;
            }
        }
        if last.eq_ignore_ascii_case("chunked") {
            return Ok(BodyMode::Chunked);
        }
        return Err(TransportError::CannotParseResponse);
    }
    if let Some(value) = header_value(headers, "content-length") {
        let mut parsed: Option<u64> = None;
        for part in value.split(',') {
            let part = part.trim();
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(TransportError::CannotParseResponse);
            }
            let number: u64 = part
                .parse()
                .map_err(|_| TransportError::CannotParseResponse)?;
            if let Some(previous) = parsed {
                if previous != number {
                    return Err(TransportError::CannotParseResponse);
                }
            }
            parsed = Some(number);
        }
        return Ok(BodyMode::Length(
            parsed.ok_or(TransportError::CannotParseResponse)?,
        ));
    }
    Ok(BodyMode::Eof)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChunkState {
    Size,
    Data(u64),
    DataEnd,
    Trailers,
    Done,
}

#[derive(Debug, Clone, Copy)]
struct BodyState {
    mode: BodyMode,
    remaining: u64,
    chunk: ChunkState,
}

impl BodyState {
    fn new(mode: BodyMode) -> Self {
        Self {
            mode,
            remaining: match mode {
                BodyMode::Length(length) => length,
                _ => 0,
            },
            chunk: ChunkState::Size,
        }
    }
}

fn parse_chunk_size(bytes: &[u8]) -> Result<u64, TransportError> {
    let text = std::str::from_utf8(bytes).map_err(|_| TransportError::CannotParseResponse)?;
    let size_part = text.split(';').next().unwrap_or("").trim();
    if size_part.is_empty() || size_part.len() > 16 {
        return Err(TransportError::CannotParseResponse);
    }
    u64::from_str_radix(size_part, 16).map_err(|_| TransportError::CannotParseResponse)
}

/// Reads decoded body bytes into `out`. Returns 0 at normal end of body.
/// `Content-Length` short bodies return `ConnectionLost`; truncated chunked
/// bodies return 0 (normal EOF) per the Mac behavior.
fn body_read_some<S: TransportStream>(
    conn: &mut Conn<S>,
    state: &mut BodyState,
    out: &mut [u8],
    max_line: usize,
) -> Result<usize, TransportError> {
    if out.is_empty() {
        return Ok(0);
    }
    match state.mode {
        BodyMode::Length(_) => {
            if state.chunk == ChunkState::Done {
                return Ok(0);
            }
            if state.remaining == 0 {
                state.chunk = ChunkState::Done;
                return Ok(0);
            }
            let want = (out.len() as u64).min(state.remaining) as usize;
            let read = conn.read_raw(&mut out[..want])?;
            if read == 0 {
                return Err(TransportError::ConnectionLost);
            }
            state.remaining -= read as u64;
            if state.remaining == 0 {
                state.chunk = ChunkState::Done;
            }
            Ok(read)
        }
        BodyMode::Eof => {
            if state.chunk == ChunkState::Done {
                return Ok(0);
            }
            let read = conn.read_raw(out)?;
            if read == 0 {
                state.chunk = ChunkState::Done;
            }
            Ok(read)
        }
        BodyMode::Chunked => loop {
            match state.chunk {
                ChunkState::Done => return Ok(0),
                ChunkState::Size => {
                    let line = conn.read_line(max_line.min(MAX_HEADER_BYTES))?;
                    if line.eof {
                        // Truncated chunked stream: normal EOF.
                        state.chunk = ChunkState::Done;
                        return Ok(0);
                    }
                    if line.bytes.is_empty() {
                        return Err(TransportError::CannotParseResponse);
                    }
                    let size = parse_chunk_size(&line.bytes)?;
                    if size == 0 {
                        state.chunk = ChunkState::Trailers;
                    } else {
                        state.chunk = ChunkState::Data(size);
                    }
                }
                ChunkState::Data(remaining) => {
                    let want = (out.len() as u64).min(remaining) as usize;
                    let read = conn.read_raw(&mut out[..want])?;
                    if read == 0 {
                        // Truncated chunked stream: normal EOF, keep bytes
                        // already returned in earlier calls.
                        state.chunk = ChunkState::Done;
                        return Ok(0);
                    }
                    let left = remaining - read as u64;
                    state.chunk = if left == 0 {
                        ChunkState::DataEnd
                    } else {
                        ChunkState::Data(left)
                    };
                    return Ok(read);
                }
                ChunkState::DataEnd => {
                    let line = conn.read_line(1024)?;
                    if line.eof {
                        state.chunk = ChunkState::Done;
                        return Ok(0);
                    }
                    if !line.bytes.is_empty() {
                        return Err(TransportError::CannotParseResponse);
                    }
                    state.chunk = ChunkState::Size;
                }
                ChunkState::Trailers => {
                    let line = conn.read_line(max_line.min(MAX_HEADER_BYTES))?;
                    if line.eof || line.bytes.is_empty() {
                        state.chunk = ChunkState::Done;
                        return Ok(0);
                    }
                }
            }
        },
    }
}

/// Event emitted by the streaming line exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Head { status: u16 },
    Line(String),
}

/// Decodes complete LF/CRLF lines from arbitrary byte chunks. UTF-8 is decoded
/// per complete line with U+FFFD replacement.
pub struct LineDecoder {
    buffer: Vec<u8>,
    queue: VecDeque<String>,
    max_line: usize,
}

impl LineDecoder {
    pub fn new(max_line: usize) -> Self {
        Self {
            buffer: Vec::new(),
            queue: VecDeque::new(),
            max_line,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), TransportError> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.buffer
            .try_reserve(bytes.len())
            .map_err(|_| TransportError::Allocation)?;
        self.buffer.extend_from_slice(bytes);
        self.drain_lines()
    }

    fn drain_lines(&mut self) -> Result<(), TransportError> {
        loop {
            let Some(offset) = self.buffer.iter().position(|&b| b == b'\n') else {
                if self.buffer.len() > self.max_line {
                    return Err(TransportError::Limit("line"));
                }
                return Ok(());
            };
            if offset > self.max_line {
                return Err(TransportError::Limit("line"));
            }
            let mut line: Vec<u8> = self.buffer[..offset].to_vec();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.buffer.drain(..=offset);
            let text = String::from_utf8_lossy(&line).into_owned();
            self.queue
                .try_reserve(1)
                .map_err(|_| TransportError::Allocation)?;
            self.queue.push_back(text);
        }
    }

    pub fn pop_line(&mut self) -> Option<String> {
        self.queue.pop_front()
    }

    pub fn finish_eof(&mut self) -> Result<Option<String>, TransportError> {
        if self.buffer.is_empty() {
            return Ok(self.queue.pop_front());
        }
        if let Some(line) = self.queue.pop_front() {
            return Ok(Some(line));
        }
        if self.buffer.len() > self.max_line {
            return Err(TransportError::Limit("line"));
        }
        let line = std::mem::take(&mut self.buffer);
        let text = String::from_utf8_lossy(&line).into_owned();
        Ok(Some(text))
    }

    pub fn has_pending(&self) -> bool {
        !self.queue.is_empty() || !self.buffer.is_empty()
    }
}

/// Full non-streaming HTTP exchange over a supplied transport stream.
pub fn http_exchange<S: TransportStream>(
    stream: S,
    authority: &str,
    request: &HttpRequest,
    config: &HttpConfig,
    cancel: CancelToken,
    sent: &mut dyn SentObserver,
) -> Result<HttpResponse, TransportError> {
    let bytes = serialize_request(request, authority)?;
    let mut conn = Conn::new(stream, cancel, config.timeout);
    conn.write_all_observed(&bytes, sent)?;
    let (status, headers) = read_head(&mut conn, config.max_header)?;
    let mode = body_mode(&headers)?;
    let mut state = BodyState::new(mode);
    let mut body = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = body_read_some(&mut conn, &mut state, &mut chunk, config.max_line)?;
        if read == 0 {
            break;
        }
        if body.len() + read > config.max_body {
            return Err(TransportError::Limit("body"));
        }
        body.try_reserve(read)
            .map_err(|_| TransportError::Allocation)?;
        body.extend_from_slice(&chunk[..read]);
    }
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

/// Streaming HTTP response: sends one request, reads the response head, then
/// yields complete body lines on demand. The caller can stop between lines and
/// closes the connection by dropping this value.
pub struct HttpLineExchange<S: TransportStream> {
    conn: Conn<S>,
    status: u16,
    #[allow(dead_code)]
    headers: Vec<(String, String)>,
    state: BodyState,
    decoder: LineDecoder,
    total: usize,
    max_body: usize,
    max_line: usize,
    finished: bool,
    #[cfg(test)]
    head_events_emitted: bool,
}

impl<S: TransportStream> HttpLineExchange<S> {
    /// Sends the request and reads response headers. Cancellation is checked
    /// while writing and reading; `sent` is marked at the first written byte.
    pub fn open(
        stream: S,
        authority: &str,
        request: &HttpRequest,
        config: &HttpConfig,
        cancel: CancelToken,
        sent: &mut dyn SentObserver,
    ) -> Result<Self, TransportError> {
        let bytes = serialize_request(request, authority)?;
        let mut conn = Conn::new(stream, cancel, config.timeout);
        conn.write_all_observed(&bytes, sent)?;
        let (status, headers) = read_head(&mut conn, config.max_header)?;
        let mode = body_mode(&headers)?;
        Ok(Self {
            conn,
            status,
            headers,
            state: BodyState::new(mode),
            decoder: LineDecoder::new(config.max_line),
            total: 0,
            max_body: config.max_body,
            max_line: config.max_line,
            finished: false,
            #[cfg(test)]
            head_events_emitted: false,
        })
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    pub fn next_line(&mut self) -> Result<Option<String>, TransportError> {
        loop {
            if let Some(line) = self.decoder.pop_line() {
                return Ok(Some(line));
            }
            if self.finished {
                return Ok(None);
            }
            let mut chunk = [0u8; 8192];
            let read = body_read_some(&mut self.conn, &mut self.state, &mut chunk, self.max_line)?;
            if read == 0 {
                self.finished = true;
                if let Some(line) = self.decoder.finish_eof()? {
                    return Ok(Some(line));
                }
                return Ok(None);
            }
            if self.total + read > self.max_body {
                return Err(TransportError::Limit("body"));
            }
            self.total += read;
            self.decoder.feed(&chunk[..read])?;
        }
    }

    /// Test helper: yields the head event followed by body lines.
    #[cfg(test)]
    pub fn next_event(&mut self) -> Result<Option<StreamEvent>, TransportError> {
        if !self.head_events_emitted {
            self.head_events_emitted = true;
            return Ok(Some(StreamEvent::Head { status: self.status }));
        }
        Ok(self.next_line()?.map(StreamEvent::Line))
    }
}

/// Convenience used by the C ABI for a non-streaming exchange on a fresh
/// loopback connection. Connection setup remains a separate function.
pub fn connect_http(
    host: &str,
    port: u16,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<TcpStream, TransportError> {
    connect_loopback(host, port, timeout, cancel)
}

/// Timeout helper shared with the Swift callers' constants.
pub fn wait_slice() -> Duration {
    WAIT_SLICE
}

/// Mapped HTTP error kinds for C ABI status codes.
pub fn is_io_interrupted(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::Interrupted
}
