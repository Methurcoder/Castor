//! C ABI for the loopback HTTP transport foundation (phase 5, module C).
//!
//! Only `std::net::TcpStream` is used; there is no TLS, DNS lookup or
//! redirect handling. Every request uses one connection with
//! `Connection: close`, no compression negotiation and no cookies or
//! authentication headers. Swift validates the address and passes only the
//! host, port, scheme, method, path, headers and body; Rust re-checks the host
//! and the connected peer address before sending.

use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use castor_conversation::http::{
    authority_for, http_exchange, HttpConfig, HttpLineExchange, HttpRequest,
};
use castor_conversation::net::{
    connect_loopback, parse_loopback_host, CancelToken, SentObserver, TransportError,
    MAX_REQUEST_BODY_BYTES,
};
use crate::{
    FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_INVALID_STATE, CASTOR_OK,
};

/// Malformed input or an exceeded size limit (shared with earlier kernels).
pub const CASTOR_CONVERSATION_LIMIT: i32 = 5;
pub const CASTOR_CONVERSATION_NET_CANCELLED: i32 = 6;
pub const CASTOR_CONVERSATION_NET_CANNOT_CONNECT: i32 = 7;
pub const CASTOR_CONVERSATION_NET_TIMED_OUT: i32 = 8;
pub const CASTOR_CONVERSATION_NET_CONNECTION_LOST: i32 = 9;
pub const CASTOR_CONVERSATION_NET_CANNOT_PARSE: i32 = 10;
pub const CASTOR_CONVERSATION_NET_UNSUPPORTED: i32 = 11;
pub const CASTOR_CONVERSATION_NET_EOF: i32 = 12;

const REQUEST_RESULT_VERSION: u32 = 1;
const LINE_RESULT_VERSION: u32 = 1;

fn net_status(error: TransportError) -> i32 {
    match error {
        TransportError::InvalidArgument(_) => CASTOR_INVALID_ARGUMENT,
        TransportError::Unsupported => CASTOR_CONVERSATION_NET_UNSUPPORTED,
        TransportError::Cancelled => CASTOR_CONVERSATION_NET_CANCELLED,
        TransportError::CannotConnect => CASTOR_CONVERSATION_NET_CANNOT_CONNECT,
        TransportError::TimedOut => CASTOR_CONVERSATION_NET_TIMED_OUT,
        TransportError::ConnectionLost => CASTOR_CONVERSATION_NET_CONNECTION_LOST,
        TransportError::CannotParseResponse => CASTOR_CONVERSATION_NET_CANNOT_PARSE,
        TransportError::Limit(_) => CASTOR_CONVERSATION_LIMIT,
        TransportError::Allocation => CASTOR_INTERNAL_ERROR,
    }
}

/// Cancellation flag shared with the dedicated waiting thread. `trigger`
/// only stores a flag; it never closes a socket from another thread.
pub struct CastorConversationNetCancel {
    token: CancelToken,
}

impl CastorConversationNetCancel {
    pub(crate) fn token(&self) -> CancelToken {
        self.token.clone()
    }
}

struct RawSent(*mut u8);

impl SentObserver for RawSent {
    fn mark_sent(&mut self) {
        // SAFETY: the C caller provided a valid one-byte pointer for the call.
        unsafe {
            *self.0 = 1;
        }
    }

    fn was_sent(&self) -> bool {
        // SAFETY: same as mark_sent.
        unsafe { *self.0 != 0 }
    }
}

unsafe fn input_bytes<'a>(data: *const u8, length: usize) -> Result<&'a [u8], TransportError> {
    if length == 0 {
        return Ok(&[]);
    }
    if data.is_null() {
        return Err(TransportError::InvalidArgument("input"));
    }
    Ok(slice::from_raw_parts(data, length))
}

unsafe fn input_text<'a>(data: *const u8, length: usize) -> Result<&'a str, TransportError> {
    let bytes = input_bytes(data, length)?;
    core::str::from_utf8(bytes).map_err(|_| TransportError::InvalidArgument("utf8"))
}

fn packed_headers(data: &[u8]) -> Result<Vec<(String, String)>, TransportError> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    if data.len() < 4 {
        return Err(TransportError::InvalidArgument("headers"));
    }
    let count = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    if count > 256 {
        return Err(TransportError::InvalidArgument("headers"));
    }
    let mut headers = Vec::new();
    headers
        .try_reserve(count)
        .map_err(|_| TransportError::Allocation)?;
    let mut offset = 4usize;
    for _ in 0..count {
        let read_string = |offset: &mut usize| -> Result<String, TransportError> {
            if *offset + 4 > data.len() {
                return Err(TransportError::InvalidArgument("headers"));
            }
            let length = u32::from_le_bytes([
                data[*offset],
                data[*offset + 1],
                data[*offset + 2],
                data[*offset + 3],
            ]) as usize;
            *offset += 4;
            if *offset + length > data.len() {
                return Err(TransportError::InvalidArgument("headers"));
            }
            let text = core::str::from_utf8(&data[*offset..*offset + length])
                .map_err(|_| TransportError::InvalidArgument("headers"))?;
            *offset += length;
            let mut owned = String::new();
            owned
                .try_reserve(length)
                .map_err(|_| TransportError::Allocation)?;
            owned.push_str(text);
            Ok(owned)
        };
        let name = read_string(&mut offset)?;
        let value = read_string(&mut offset)?;
        headers.push((name, value));
    }
    if offset != data.len() {
        return Err(TransportError::InvalidArgument("headers"));
    }
    Ok(headers)
}

unsafe fn build_request(
    method: *const u8,
    method_len: usize,
    path: *const u8,
    path_len: usize,
    headers: *const u8,
    headers_len: usize,
    body: *const u8,
    body_len: usize,
) -> Result<HttpRequest, TransportError> {
    let method = input_text(method, method_len)?.to_string();
    let path = input_text(path, path_len)?.to_string();
    let header_bytes = input_bytes(headers, headers_len)?;
    let headers = packed_headers(header_bytes)?;
    if body_len > MAX_REQUEST_BODY_BYTES {
        return Err(TransportError::Limit("request body"));
    }
    let body_bytes = input_bytes(body, body_len)?;
    let mut owned_body = Vec::new();
    owned_body
        .try_reserve_exact(body_bytes.len())
        .map_err(|_| TransportError::Allocation)?;
    owned_body.extend_from_slice(body_bytes);
    Ok(HttpRequest {
        method,
        path,
        headers,
        body: owned_body,
    })
}

fn request_blob(
    status: u16,
    body: &[u8],
) -> Result<Vec<u8>, TransportError> {
    let length = 20usize
        .checked_add(body.len())
        .ok_or(TransportError::Allocation)?;
    let mut blob = Vec::new();
    blob.try_reserve_exact(length)
        .map_err(|_| TransportError::Allocation)?;
    blob.extend_from_slice(b"CHTR");
    blob.extend_from_slice(&REQUEST_RESULT_VERSION.to_le_bytes());
    blob.extend_from_slice(&(status as u32).to_le_bytes());
    blob.extend_from_slice(&(body.len() as u64).to_le_bytes());
    blob.extend_from_slice(body);
    Ok(blob)
}

fn line_blob(line: &str) -> Result<Vec<u8>, TransportError> {
    let length = 8usize
        .checked_add(line.len())
        .ok_or(TransportError::Allocation)?;
    let mut blob = Vec::new();
    blob.try_reserve_exact(length)
        .map_err(|_| TransportError::Allocation)?;
    blob.extend_from_slice(b"CHLN");
    blob.extend_from_slice(&LINE_RESULT_VERSION.to_le_bytes());
    blob.extend_from_slice(line.as_bytes());
    Ok(blob)
}

fn write_blob(bytes: Vec<u8>, out_blob: *mut *mut u8, out_length: *mut usize) -> i32 {
    if bytes.is_empty() {
        return CASTOR_INTERNAL_ERROR;
    }
    let boxed = bytes.into_boxed_slice();
    let length = boxed.len();
    let pointer = Box::into_raw(boxed) as *mut u8;
    unsafe {
        *out_blob = pointer;
        *out_length = length;
    }
    CASTOR_OK
}

crate::castor_ffi! {
    /// Creates a cancellation token for one blocking transport call.
    fn castor_conversation_net_cancel_create() -> *mut CastorConversationNetCancel {
        Box::into_raw(Box::new(CastorConversationNetCancel {
            token: CancelToken::new(),
        }))
    }
}

crate::castor_ffi! {
    /// Requests cancellation. Only stores an atomic flag; safe to call from
    /// another thread while the transport thread waits in 100 ms slices.
    fn castor_conversation_net_cancel_trigger(cancel: *mut CastorConversationNetCancel) -> () {
        if cancel.is_null() {
            return;
        }
        // SAFETY: caller owns a live token from _create; Swift keeps it alive
        // until the blocking call has returned.
        unsafe {
            (*cancel).token.cancel();
        }
    }
}

crate::castor_ffi! {
    /// Frees a cancellation token after the waiting call has returned.
    fn castor_conversation_net_cancel_free(cancel: *mut CastorConversationNetCancel) -> () {
        if cancel.is_null() {
            return;
        }
        // SAFETY: caller passes a pointer returned by _create exactly once.
        unsafe {
            drop(Box::from_raw(cancel));
        }
    }
}

crate::castor_ffi! {
    /// Sends one HTTP/1.1 request on a fresh loopback connection and returns
    /// the final response as a `CHTR` blob: magic, u32 version (1), u32 status,
    /// u64 body length, body bytes. Redirects are returned as final responses
    /// (never followed). `out_sent` is set to 1 as soon as the first request
    /// byte is written, including before a later Rust failure or panic.
    #[allow(clippy::too_many_arguments)]
    fn castor_conversation_http_request(
        cancel: *mut CastorConversationNetCancel,
        host: *const u8,
        host_len: usize,
        port: u16,
        scheme: u8,
        method: *const u8,
        method_len: usize,
        path: *const u8,
        path_len: usize,
        headers: *const u8,
        headers_len: usize,
        body: *const u8,
        body_len: usize,
        timeout_ms: u32,
        max_body: usize,
        out_sent: *mut u8,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if cancel.is_null()
            || out_sent.is_null()
            || out_blob.is_null()
            || out_length.is_null()
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        // SAFETY: pointer checked non-null.
        unsafe {
            *out_sent = 0;
        }
        if scheme != 0 {
            return CASTOR_CONVERSATION_NET_UNSUPPORTED;
        }
        if timeout_ms == 0 || max_body == 0 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let host = match unsafe { input_text(host, host_len) } {
            Ok(value) => value,
            Err(error) => return net_status(error),
        };
        let request = match unsafe {
            build_request(method, method_len, path, path_len, headers, headers_len, body, body_len)
        } {
            Ok(value) => value,
            Err(error) => return net_status(error),
        };
        let loopback = match parse_loopback_host(host) {
            Ok(value) => value,
            Err(error) => return net_status(error),
        };
        let token = unsafe { (*cancel).token() };
        let timeout = Duration::from_millis(timeout_ms as u64);
        let stream = match connect_loopback(host, port, timeout, &token) {
            Ok(stream) => stream,
            Err(error) => return net_status(error),
        };
        let authority = authority_for(loopback, port);
        let config = HttpConfig::new(timeout, max_body);
        let mut sent = RawSent(out_sent);
        match http_exchange(stream, &authority, &request, &config, token, &mut sent) {
            Ok(response) => match request_blob(response.status, &response.body) {
                Ok(blob) => write_blob(blob, out_blob, out_length),
                Err(error) => net_status(error),
            },
            Err(error) => net_status(error),
        }
    }
}

/// Streaming HTTP line exchange state (response head already read).
pub struct CastorConversationHttpStream {
    poisoned: AtomicBool,
    inner: Mutex<Option<HttpLineExchange<std::net::TcpStream>>>,
}

impl FfiHandle for CastorConversationHttpStream {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

crate::castor_ffi! {
    /// Sends one HTTP/1.1 request on a fresh loopback connection, reads the
    /// response head, and returns a streaming handle. `out_status` receives
    /// the HTTP status code. `out_sent` behaves as in http_request. The caller
    /// reads complete body lines with `castor_conversation_http_stream_next`.
    #[allow(clippy::too_many_arguments)]
    fn castor_conversation_http_stream_open(
        cancel: *mut CastorConversationNetCancel,
        host: *const u8,
        host_len: usize,
        port: u16,
        scheme: u8,
        method: *const u8,
        method_len: usize,
        path: *const u8,
        path_len: usize,
        headers: *const u8,
        headers_len: usize,
        body: *const u8,
        body_len: usize,
        timeout_ms: u32,
        max_body: usize,
        out_sent: *mut u8,
        out_status: *mut u16,
        out_stream: *mut *mut CastorConversationHttpStream,
    ) -> i32 {
        if cancel.is_null()
            || out_sent.is_null()
            || out_status.is_null()
            || out_stream.is_null()
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        unsafe {
            *out_sent = 0;
        }
        if scheme != 0 {
            return CASTOR_CONVERSATION_NET_UNSUPPORTED;
        }
        if timeout_ms == 0 || max_body == 0 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let host = match unsafe { input_text(host, host_len) } {
            Ok(value) => value,
            Err(error) => return net_status(error),
        };
        let request = match unsafe {
            build_request(method, method_len, path, path_len, headers, headers_len, body, body_len)
        } {
            Ok(value) => value,
            Err(error) => return net_status(error),
        };
        let loopback = match parse_loopback_host(host) {
            Ok(value) => value,
            Err(error) => return net_status(error),
        };
        let token = unsafe { (*cancel).token() };
        let timeout = Duration::from_millis(timeout_ms as u64);
        let stream = match connect_loopback(host, port, timeout, &token) {
            Ok(stream) => stream,
            Err(error) => return net_status(error),
        };
        let authority = authority_for(loopback, port);
        let config = HttpConfig::new(timeout, max_body);
        let mut sent = RawSent(out_sent);
        match HttpLineExchange::open(stream, &authority, &request, &config, token, &mut sent) {
            Ok(exchange) => {
                unsafe {
                    *out_status = exchange.status();
                    *out_stream = Box::into_raw(Box::new(CastorConversationHttpStream {
                        poisoned: AtomicBool::new(false),
                        inner: Mutex::new(Some(exchange)),
                    }));
                }
                CASTOR_OK
            }
            Err(error) => net_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Blocks until the next complete line of the streaming body arrives.
    /// Returns OK with a `CHLN` blob (magic, u32 version 1, UTF-8 line bytes,
    /// empty line allowed), NET_EOF at the end of the body, or a transport
    /// status. Reads check cancellation and the idle deadline every 100 ms.
    fn castor_conversation_http_stream_next(
        handle: *mut CastorConversationHttpStream,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let stream = unsafe { &*handle };
        let mut guard = match stream.inner.lock() {
            Ok(guard) => guard,
            Err(_) => return CASTOR_INVALID_STATE,
        };
        let Some(exchange) = guard.as_mut() else {
            return CASTOR_INVALID_STATE;
        };
        match exchange.next_line() {
            Ok(Some(line)) => match line_blob(&line) {
                Ok(blob) => write_blob(blob, out_blob, out_length),
                Err(error) => net_status(error),
            },
            Ok(None) => CASTOR_CONVERSATION_NET_EOF,
            Err(error) => net_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Frees a streaming HTTP handle, including a poisoned one.
    fn castor_conversation_http_stream_free(handle: *mut CastorConversationHttpStream) -> () {
        if handle.is_null() {
            return;
        }
        // SAFETY: caller passes a pointer returned by _open exactly once.
        unsafe {
            drop(Box::from_raw(handle));
        }
    }
}
