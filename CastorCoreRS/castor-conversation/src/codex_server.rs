//! Codex App Server WebSocket state machine and loopback transport
//! (phase 5, module C-4).
//!
//! Mirrors `CodexAppServerSession` from the Swift core while the transport is
//! the Rust loopback WebSocket foundation:
//! - request ids start at 1 and advance per request;
//! - up to 64 retired turn ids are remembered so late notifications from an
//!   older or cancelled turn never mix into the active turn;
//! - a malformed JSON message closes the connection; unknown server requests
//!   are answered with `-32601`;
//! - approvals are only sent for the currently awaited request ID, after an
//!   explicit Swift call;
//! - a cancelled turn answers an outstanding approval with the cancel result
//!   and sends `turn/interrupt`, and a turn/start that answers after the
//!   cancellation is interrupted as soon as its turn id is known;
//! - generated images are decoded from base64 (PNG/JPEG only).

use std::collections::{HashSet, VecDeque};
use std::net::TcpStream;
use std::sync::Mutex;
use std::time::Duration;

use castor_format::json::JsonValue;

use crate::agent::{
    bool_value, clone_string, compact_json, field, join_strings, object_entries, parse_agent_json,
    pretty_sorted_json, push_str, string_value, swift_string_equal, AgentError,
};
use crate::http::{authority_for, connect_http, http_exchange, HttpConfig, HttpRequest};
use crate::net::{
    parse_loopback_host, CancelToken, SentObserver, TransportError, MAX_CHAT_BODY_BYTES,
    MAX_REQUEST_BODY_BYTES, PROBE_IDLE_TIMEOUT_SECS,
};
use crate::text::trim_swift_whitespace_and_newlines;
use crate::websocket::{WebSocket, WebSocketConfig, WebSocketWriter, WsMessage};

/// Largest WebSocket message accepted (already enforced by the transport).
pub const CODEX_MAX_MESSAGE_BYTES: usize = 100_000_000;
/// Generated image payload limits, identical to `CodexGeneratedImage`.
pub const CODEX_MAX_GENERATED_IMAGE_TEXT_BYTES: usize = 90_000_000;
pub const CODEX_MAX_GENERATED_IMAGE_BYTES: usize = 64 * 1024 * 1024;
pub const CODEX_TURN_IDLE_TIMEOUT_SECS: u64 = 24 * 60 * 60;
pub const CODEX_STALE_TURN_LIMIT: usize = 64;

const CONNECTING_STATUS: &str = "Connecting to Codex App Server...";
const CONNECTED_STATUS: &str = "Connected to Codex.";
const WAITING_APPROVAL_STATUS: &str = "Waiting for your approval...";
const APPROVED_STATUS: &str = "Approved. Codex is continuing...";
const DECLINED_STATUS: &str = "Declined. Codex is continuing...";
const UNSUPPORTED_REQUEST_MESSAGE: &str = "Castor does not support this Codex request yet.";
const UNKNOWN_NOTIFICATION_ERROR: &str = "Codex encountered an error.";
const DEFAULT_TURN_FAILURE: &str = "Codex could not complete the request.";
const DEFAULT_REQUEST_FAILURE: &str = "Codex App Server request failed.";
const FILE_CHANGE_DEFAULT_DETAIL: &str =
    "Codex wants to change files in the selected workspace.";

const KIND_COMMAND: u8 = 0;
const KIND_FILE_CHANGE: u8 = 1;
const KIND_PERMISSIONS: u8 = 2;

const FINISH_SUCCESS: u8 = 0;
const FINISH_TURN_FAILED: u8 = 1;

#[derive(Debug, Clone, PartialEq)]
pub enum CodexAction {
    Status(String),
    Delta(String),
    Approval {
        request_id: JsonValue,
        kind: u8,
        title: String,
        detail: String,
        permissions: Option<JsonValue>,
    },
    /// `pendingApproval = nil` followed by `approvalHandler?(nil)`.
    ClearPendingAndNotify,
    TurnFinished {
        kind: u8,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum CodexConnectOutcome {
    Ready(u64),
    AlreadyConnected,
    ServerNotRunning,
    Server(String),
    MalformedResponse,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodexConnectResult {
    pub actions: Vec<CodexAction>,
    pub outcome: CodexConnectOutcome,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CodexReadOutcome {
    Actions(Vec<CodexAction>),
    /// Raw response envelope bytes for Swift's pending request table.
    Response(Vec<u8>),
    Closed { armed: bool, reason: String },
    Cancelled,
    Stale,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CodexSendOutcome {
    Sent,
    NotConnected,
    Disconnected(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CodexResolveOutcome {
    NoOp,
    Success,
    NotConnected,
    Disconnected(String),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodexResolveResult {
    pub actions: Vec<CodexAction>,
    pub outcome: CodexResolveOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexInterruptOutcome {
    NoOp,
    Interrupted,
}

struct PendingApproval {
    request_id: JsonValue,
    kind: u8,
    permissions: Option<JsonValue>,
}

struct CodexState {
    next_request_id: i64,
    turn_generation: i64,
    active_turn_generation: i64,
    cancelled_turn_generation: Option<i64>,
    active_turn_id: Option<String>,
    stale_turn_ids: HashSet<String>,
    stale_order: VecDeque<String>,
    turn_armed: bool,
    response_buffer: String,
    image_generation_requested: bool,
    generated_image: Option<Vec<u8>>,
    last_turn_error: Option<String>,
    pending_approval: Option<PendingApproval>,
    connected: bool,
    connected_key: Option<String>,
    connected_generation: Option<u64>,
    generation: u64,
}

struct ReaderSlot {
    generation: u64,
    ws: WebSocket<TcpStream>,
}

pub struct CodexHost {
    state: Mutex<CodexState>,
    reader: Mutex<Option<ReaderSlot>>,
    writer: Mutex<Option<WebSocketWriter>>,
    cancel: Mutex<Option<CancelToken>>,
}

enum Processed {
    Ignore,
    Response(Vec<u8>),
    Actions(Vec<CodexAction>),
    Closed(String),
}

fn mark_turn_stale(state: &mut CodexState, turn_id: &str) -> Result<(), AgentError> {
    if state.stale_turn_ids.contains(turn_id) {
        return Ok(());
    }
    let stored = clone_string(turn_id)?;
    state.stale_turn_ids.insert(stored.clone());
    state.stale_order.push_back(stored);
    while state.stale_order.len() > CODEX_STALE_TURN_LIMIT {
        if let Some(removed) = state.stale_order.pop_front() {
            state.stale_turn_ids.remove(&removed);
        }
    }
    Ok(())
}

fn notification_turn_id<'a>(params: &'a [(String, JsonValue)]) -> Option<&'a str> {
    if let Some(turn) = object_entries(field(params, "turn")) {
        if let Some(id) = string_value(field(turn, "id")) {
            if !id.is_empty() {
                return Some(id);
            }
        }
    }
    if let Some(id) = string_value(field(params, "turnId")) {
        if !id.is_empty() {
            return Some(id);
        }
    }
    if let Some(id) = string_value(field(params, "turn_id")) {
        if !id.is_empty() {
            return Some(id);
        }
    }
    if let Some(item) = object_entries(field(params, "item")) {
        if let Some(id) = string_value(field(item, "turnId")) {
            if !id.is_empty() {
                return Some(id);
            }
        }
    }
    None
}

pub fn should_deliver_notification(
    method: &str,
    params: &[(String, JsonValue)],
    active_turn_id: Option<&str>,
    stale_turn_ids: &HashSet<String>,
) -> bool {
    let Some(turn_id) = notification_turn_id(params) else {
        return true;
    };
    if stale_turn_ids.contains(turn_id) {
        return false;
    }
    if method == "turn/started" {
        return active_turn_id.is_none() || active_turn_id == Some(turn_id);
    }
    active_turn_id == Some(turn_id)
}

fn request_envelope(id: i64, method: &str, params: JsonValue) -> Result<String, AgentError> {
    let entries = vec![
        ("id".to_string(), JsonValue::Number(castor_format::json::JsonNumber::Int(id))),
        ("method".to_string(), JsonValue::String(clone_string(method)?)),
        ("params".to_string(), params),
    ];
    compact_json(&JsonValue::Object(entries))
}

fn initialize_params() -> Result<JsonValue, AgentError> {
    let capabilities = JsonValue::Object(vec![(
        "experimentalApi".to_string(),
        JsonValue::Bool(true),
    )]);
    let client_info = JsonValue::Object(vec![
        ("name".to_string(), JsonValue::String("castor".to_string())),
        ("title".to_string(), JsonValue::String("Castor".to_string())),
        ("version".to_string(), JsonValue::String("0.1.0".to_string())),
    ]);
    Ok(JsonValue::Object(vec![
        ("capabilities".to_string(), capabilities),
        ("clientInfo".to_string(), client_info),
    ]))
}

fn empty_object() -> JsonValue {
    JsonValue::Object(Vec::new())
}

fn json_string(text: &str) -> Result<JsonValue, AgentError> {
    Ok(JsonValue::String(clone_string(text)?))
}

fn json_equal(left: &JsonValue, right: &JsonValue) -> Result<bool, AgentError> {
    match (left, right) {
        (JsonValue::Null, JsonValue::Null) => Ok(true),
        (JsonValue::Bool(a), JsonValue::Bool(b)) => Ok(a == b),
        (JsonValue::Number(a), JsonValue::Number(b)) => {
            let a = a.as_f64().map_err(|_| AgentError::State)?;
            let b = b.as_f64().map_err(|_| AgentError::State)?;
            Ok(a == b)
        }
        (JsonValue::String(a), JsonValue::String(b)) => swift_string_equal(a, b),
        (JsonValue::Array(a), JsonValue::Array(b)) => {
            if a.len() != b.len() {
                return Ok(false);
            }
            for (x, y) in a.iter().zip(b.iter()) {
                if !json_equal(x, y)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        (JsonValue::Object(a), JsonValue::Object(b)) => {
            if a.len() != b.len() {
                return Ok(false);
            }
            for (key, value) in a {
                let mut found = false;
                for (other_key, other_value) in b {
                    if swift_string_equal(key, other_key)? {
                        if !json_equal(value, other_value)? {
                            return Ok(false);
                        }
                        found = true;
                        break;
                    }
                }
                if !found {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn json_id_matches_number(value: &JsonValue, id: i64) -> bool {
    match value {
        JsonValue::Number(number) => match number.as_f64() {
            Ok(number) => number == id as f64,
            Err(_) => false,
        },
        _ => false,
    }
}

fn approval_result_value(
    kind: u8,
    permissions: Option<&JsonValue>,
    approved: bool,
    cancels_turn: bool,
) -> JsonValue {
    match kind {
        KIND_PERMISSIONS => {
            let granted = if approved && !cancels_turn {
                match permissions {
                    Some(JsonValue::Object(_)) => permissions.cloned().unwrap_or_else(empty_object),
                    _ => empty_object(),
                }
            } else {
                empty_object()
            };
            JsonValue::Object(vec![
                ("permissions".to_string(), granted),
                ("scope".to_string(), JsonValue::String("turn".to_string())),
            ])
        }
        _ => {
            let decision = if cancels_turn {
                "cancel"
            } else if approved {
                "accept"
            } else {
                "decline"
            };
            JsonValue::Object(vec![(
                "decision".to_string(),
                JsonValue::String(decision.to_string()),
            )])
        }
    }
}

fn approval_envelope(
    request_id: &JsonValue,
    kind: u8,
    permissions: Option<&JsonValue>,
    approved: bool,
    cancels_turn: bool,
) -> Result<String, AgentError> {
    let result = approval_result_value(kind, permissions, approved, cancels_turn);
    compact_json(&JsonValue::Object(vec![
        ("id".to_string(), request_id.clone()),
        ("result".to_string(), result),
    ]))
}

fn decode_base64(input: &str) -> Result<Option<Vec<u8>>, AgentError> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Ok(Some(Vec::new()));
    }
    if bytes.len() % 4 != 0 {
        return Ok(None);
    }
    let value = |byte: u8| -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::new();
    out.try_reserve_exact(bytes.len() / 4 * 3)
        .map_err(|_| AgentError::Allocation)?;
    let mut index = 0usize;
    while index < bytes.len() {
        let remaining = bytes.len() - index;
        let group = &bytes[index..index + 4];
        if group[0] == b'=' || group[1] == b'=' {
            return Ok(None);
        }
        let a = match value(group[0]) {
            Some(value) => value,
            None => return Ok(None),
        };
        let b = match value(group[1]) {
            Some(value) => value,
            None => return Ok(None),
        };
        let pad2 = group[2] == b'=';
        let pad3 = group[3] == b'=';
        if (pad2 || pad3) && remaining != 4 {
            return Ok(None);
        }
        if pad2 && !pad3 {
            return Ok(None);
        }
        if pad2 {
            out.push((a << 2) | (b >> 4));
        } else {
            let c = match value(group[2]) {
                Some(value) => value,
                None => return Ok(None),
            };
            if pad3 {
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
            } else {
                let d = match value(group[3]) {
                    Some(value) => value,
                    None => return Ok(None),
                };
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
                out.push((c << 6) | d);
            }
        }
        index += 4;
    }
    Ok(Some(out))
}

/// Mirrors `CodexGeneratedImage.decode`: optional data-URL prefix, strict
/// base64, 64 MiB decoded cap, PNG or JPEG magic.
pub fn decode_generated_image(result: &str) -> Result<Option<Vec<u8>>, AgentError> {
    if result.is_empty() || result.len() > CODEX_MAX_GENERATED_IMAGE_TEXT_BYTES {
        return Ok(None);
    }
    let mut encoded = result;
    if let Some(rest) = encoded.strip_prefix("data:image/png;base64,") {
        encoded = rest;
    } else if let Some(rest) = encoded.strip_prefix("data:image/jpeg;base64,") {
        encoded = rest;
    }
    let Some(data) = decode_base64(encoded)? else {
        return Ok(None);
    };
    if data.len() > CODEX_MAX_GENERATED_IMAGE_BYTES {
        return Ok(None);
    }
    const PNG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    const JPEG: [u8; 3] = [255, 216, 255];
    if data.starts_with(&PNG) || data.starts_with(&JPEG) {
        Ok(Some(data))
    } else {
        Ok(None)
    }
}

fn permission_detail(
    permissions: &JsonValue,
    cwd: Option<&str>,
    reason: Option<&str>,
) -> Result<String, AgentError> {
    let mut sections: Vec<String> = Vec::new();
    if let Some(reason) = reason {
        if !trim_swift_whitespace_and_newlines(reason).is_empty() {
            sections.try_reserve(1).map_err(|_| AgentError::Allocation)?;
            sections.push(clone_string(reason)?);
        }
    }
    if let Some(cwd) = cwd {
        if !cwd.is_empty() {
            sections.try_reserve(1).map_err(|_| AgentError::Allocation)?;
            sections.push(join_strings(&["Working directory:\n", cwd])?);
        }
    }
    let formatted = pretty_sorted_json(permissions)?;
    sections.try_reserve(1).map_err(|_| AgentError::Allocation)?;
    sections.push(join_strings(&["Requested permissions:\n", &formatted])?);
    let mut out = String::new();
    for (index, section) in sections.iter().enumerate() {
        if index > 0 {
            push_str(&mut out, "\n\n")?;
        }
        push_str(&mut out, section)?;
    }
    Ok(out)
}

impl Default for CodexHost {
    fn default() -> Self {
        Self::new()
    }
}

impl CodexHost {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(CodexState {
                next_request_id: 1,
                turn_generation: 0,
                active_turn_generation: 0,
                cancelled_turn_generation: None,
                active_turn_id: None,
                stale_turn_ids: HashSet::new(),
                stale_order: VecDeque::new(),
                turn_armed: false,
                response_buffer: String::new(),
                image_generation_requested: false,
                generated_image: None,
                last_turn_error: None,
                pending_approval: None,
                connected: false,
                connected_key: None,
                connected_generation: None,
                generation: 0,
            }),
            reader: Mutex::new(None),
            writer: Mutex::new(None),
            cancel: Mutex::new(None),
        }
    }

    /// Reserves the next request id (1, 2, ...), matching Swift's
    /// `nextRequestID` counter, which persists for the session.
    pub fn next_request_id(&self) -> Result<i64, AgentError> {
        let mut state = self.state.lock().map_err(|_| AgentError::State)?;
        let id = state.next_request_id;
        state.next_request_id = state.next_request_id.wrapping_add(1);
        Ok(id)
    }

    fn send_frame(&self, frame: &str) -> Result<Result<(), TransportError>, AgentError> {
        let mut writer = self.writer.lock().map_err(|_| AgentError::State)?;
        let Some(writer) = writer.as_mut() else {
            return Ok(Err(TransportError::ConnectionLost));
        };
        match writer.send_text(frame) {
            Ok(()) => Ok(Ok(())),
            Err(TransportError::Allocation) => Err(AgentError::Allocation),
            Err(TransportError::Limit(_)) => Err(AgentError::Limit("websocket message")),
            Err(TransportError::InvalidArgument(_)) => Err(AgentError::InvalidArgument("frame")),
            Err(other) => Ok(Err(other)),
        }
    }

    fn send_frame_ignore(&self, frame: &str) {
        let _ = self.send_frame(frame);
    }

    /// Forces the previous connection closed without reporting a turn result
    /// (used before a fresh connect).
    fn force_close_connection(&self) -> Result<(), AgentError> {
        let previous = {
            let mut cancel = self.cancel.lock().map_err(|_| AgentError::State)?;
            cancel.take()
        };
        if let Some(token) = previous {
            token.cancel();
        }
        let writer = {
            let mut writer = self.writer.lock().map_err(|_| AgentError::State)?;
            writer.take()
        };
        if let Some(mut writer) = writer {
            let _ = writer.send_close(1001, "");
        }
        // An in-flight receive wakes within 100 ms because its token was
        // cancelled; take and drop the reader once it returns.
        let mut reader = self.reader.lock().map_err(|_| AgentError::State)?;
        *reader = None;
        Ok(())
    }

    /// Checks `/readyz`, opens the WebSocket, performs `initialize` /
    /// `initialized` and records the new connection generation.
    pub fn connect(
        &self,
        host: &str,
        port: u16,
        path: &str,
        key: &str,
        sent: &mut dyn SentObserver,
    ) -> Result<CodexConnectResult, AgentError> {
        parse_loopback_host(host).map_err(|_| AgentError::InvalidArgument("host"))?;
        if port == 0 {
            return Err(AgentError::InvalidArgument("port"));
        }
        if !path.starts_with('/')
            || path.is_empty()
            || path.bytes().any(|byte| !(0x21..=0x7E).contains(&byte))
        {
            return Err(AgentError::InvalidArgument("path"));
        }
        let total = key
            .len()
            .checked_add(host.len())
            .and_then(|value| value.checked_add(path.len()))
            .ok_or(AgentError::Limit("connect"))?;
        if total > MAX_REQUEST_BODY_BYTES {
            return Err(AgentError::Limit("connect"));
        }

        {
            let state = self.state.lock().map_err(|_| AgentError::State)?;
            if state.connected && state.connected_key.as_deref() == Some(key) {
                return Ok(CodexConnectResult {
                    actions: Vec::new(),
                    outcome: CodexConnectOutcome::AlreadyConnected,
                });
            }
        }
        self.force_close_connection()?;

        let token = CancelToken::new();
        {
            let mut cancel = self.cancel.lock().map_err(|_| AgentError::State)?;
            *cancel = Some(token.clone());
        }

        let mut actions = Vec::new();
        actions.try_reserve(1).map_err(|_| AgentError::Allocation)?;
        actions.push(CodexAction::Status(CONNECTING_STATUS.to_string()));

        // 1. /readyz probe: any HTTP answer means something is listening.
        let probe_timeout = Duration::from_secs(PROBE_IDLE_TIMEOUT_SECS);
        let stream = match connect_http(host, port, probe_timeout, &token) {
            Ok(stream) => stream,
            Err(TransportError::Cancelled) => {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::Cancelled,
                })
            }
            Err(TransportError::CannotConnect | TransportError::TimedOut) => {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::ServerNotRunning,
                })
            }
            Err(TransportError::InvalidArgument(reason)) => {
                return Err(AgentError::InvalidArgument(reason))
            }
            Err(TransportError::Limit(reason)) => return Err(AgentError::Limit(reason)),
            Err(TransportError::Allocation) => return Err(AgentError::Allocation),
            Err(_) => {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::ServerNotRunning,
                })
            }
        };
        let parsed = parse_loopback_host(host).map_err(|_| AgentError::InvalidArgument("host"))?;
        let authority = authority_for(parsed, port);
        let probe_request = HttpRequest {
            method: "GET".to_string(),
            path: "/readyz".to_string(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        let probe_config = HttpConfig::new(probe_timeout, MAX_CHAT_BODY_BYTES);
        match http_exchange(
            stream,
            &authority,
            &probe_request,
            &probe_config,
            token.clone(),
            sent,
        ) {
            Ok(_) => {}
            Err(TransportError::Cancelled) => {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::Cancelled,
                })
            }
            Err(TransportError::CannotConnect | TransportError::TimedOut) => {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::ServerNotRunning,
                })
            }
            Err(TransportError::ConnectionLost | TransportError::CannotParseResponse) => {
                // Anything that answered HTTP (even malformed) counts as running
                // for LocalServiceProbe; continue to the WebSocket handshake.
            }
            Err(TransportError::Limit(reason)) => return Err(AgentError::Limit(reason)),
            Err(TransportError::Allocation) => return Err(AgentError::Allocation),
            Err(TransportError::InvalidArgument(reason)) => {
                return Err(AgentError::InvalidArgument(reason))
            }
            Err(TransportError::Unsupported) => {}
        }

        // 2. Allocate the initialize id before the handshake, matching Swift's
        //    immediate request() allocation after resuming the socket task.
        let initialize_id = self.next_request_id()?;

        let ws_config = WebSocketConfig::new(Duration::from_secs(CODEX_TURN_IDLE_TIMEOUT_SECS));
        let mut ws = match WebSocket::connect_observed(host, port, path, &ws_config, token.clone(), sent) {
            Ok(ws) => ws,
            Err(TransportError::Cancelled) => {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::Cancelled,
                })
            }
            Err(TransportError::Allocation) => return Err(AgentError::Allocation),
            Err(TransportError::Limit(reason)) => return Err(AgentError::Limit(reason)),
            Err(TransportError::InvalidArgument(reason)) => {
                return Err(AgentError::InvalidArgument(reason))
            }
            Err(_) => {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::ServerNotRunning,
                })
            }
        };
        let mut writer = match ws.clone_writer() {
            Ok(writer) => writer,
            Err(TransportError::Allocation) => return Err(AgentError::Allocation),
            Err(_) => {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::ServerNotRunning,
                })
            }
        };

        let initialize = request_envelope(initialize_id, "initialize", initialize_params()?)?;
        match writer.send_text_observed(&initialize, sent) {
            Ok(()) => {}
            Err(TransportError::Cancelled) => {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::Cancelled,
                })
            }
            Err(TransportError::Allocation) => return Err(AgentError::Allocation),
            Err(_) => {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::ServerNotRunning,
                })
            }
        }

        // 3. Wait for the initialize response, processing notifications and
        //    server requests that arrive meanwhile.
        loop {
            if token.is_cancelled() {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::Cancelled,
                });
            }
            let message = match ws.receive() {
                Ok(message) => message,
                Err(TransportError::Cancelled) => {
                    return Ok(CodexConnectResult {
                        actions,
                        outcome: CodexConnectOutcome::Cancelled,
                    })
                }
                Err(TransportError::Allocation) => return Err(AgentError::Allocation),
                Err(_) => {
                    // Closed or malformed before isConnected: serverNotRunning.
                    return Ok(CodexConnectResult {
                        actions,
                        outcome: CodexConnectOutcome::ServerNotRunning,
                    })
                }
            };
            let bytes: Vec<u8> = match message {
                WsMessage::Text(text) => text.into_bytes(),
                WsMessage::Binary(data) => data,
                WsMessage::Closed => {
                    return Ok(CodexConnectResult {
                        actions,
                        outcome: CodexConnectOutcome::ServerNotRunning,
                    })
                }
            };
            let Some(value) = parse_agent_json(&bytes)? else {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::ServerNotRunning,
                });
            };
            let Some(entries) = object_entries(Some(&value)) else {
                continue;
            };
            if let Some(JsonValue::String(method)) = field(entries, "method") {
                if field(entries, "id").is_some() {
                    let (mut extra, outbound) =
                        self.handle_server_request(method, entries)?;
                    actions.append(&mut extra);
                    for frame in outbound {
                        let _ = writer.send_text(&frame);
                    }
                } else {
                    let mut extra = self.handle_notification(method, entries)?;
                    actions.append(&mut extra);
                }
                continue;
            }
            let Some(id_value) = field(entries, "id") else {
                continue;
            };
            if !json_id_matches_number(id_value, initialize_id) {
                continue;
            }
            if let Some(JsonValue::Object(error)) = field(entries, "error") {
                let message = string_value(field(error, "message"))
                    .unwrap_or(DEFAULT_REQUEST_FAILURE);
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::Server(clone_string(message)?),
                });
            }
            if !matches!(field(entries, "result"), Some(JsonValue::Object(_))) {
                return Ok(CodexConnectResult {
                    actions,
                    outcome: CodexConnectOutcome::MalformedResponse,
                });
            }
            let initialized = compact_json(&JsonValue::Object(vec![(
                "method".to_string(),
                JsonValue::String("initialized".to_string()),
            )]))?;
            match writer.send_text_observed(&initialized, sent) {
                Ok(()) => {}
                Err(TransportError::Allocation) => return Err(AgentError::Allocation),
                Err(_) => {
                    return Ok(CodexConnectResult {
                        actions,
                        outcome: CodexConnectOutcome::ServerNotRunning,
                    })
                }
            }
            let generation = {
                let mut state = self.state.lock().map_err(|_| AgentError::State)?;
                state.generation = state.generation.wrapping_add(1);
                let generation = state.generation;
                state.connected = true;
                state.connected_key = Some(clone_string(key)?);
                state.connected_generation = Some(generation);
                generation
            };
            {
                let mut slot = self.writer.lock().map_err(|_| AgentError::State)?;
                *slot = Some(writer);
            }
            {
                let mut slot = self.reader.lock().map_err(|_| AgentError::State)?;
                *slot = Some(ReaderSlot { generation, ws });
            }
            actions.try_reserve(1).map_err(|_| AgentError::Allocation)?;
            actions.push(CodexAction::Status(CONNECTED_STATUS.to_string()));
            return Ok(CodexConnectResult {
                actions,
                outcome: CodexConnectOutcome::Ready(generation),
            });
        }
    }

    /// Sends one request envelope built from the id, method and params JSON.
    pub fn send_request(
        &self,
        id: i64,
        method: &str,
        params_json: &[u8],
        sent: &mut dyn SentObserver,
    ) -> Result<CodexSendOutcome, AgentError> {
        if id <= 0 {
            return Err(AgentError::InvalidArgument("id"));
        }
        let total = method
            .len()
            .checked_add(params_json.len())
            .ok_or(AgentError::Limit("request"))?;
        if total > MAX_REQUEST_BODY_BYTES {
            return Err(AgentError::Limit("request"));
        }
        let Some(params) = parse_agent_json(params_json)? else {
            return Err(AgentError::InvalidArgument("params"));
        };
        if !matches!(params, JsonValue::Object(_)) {
            return Err(AgentError::InvalidArgument("params"));
        }
        let frame = request_envelope(id, method, params)?;
        let connected = {
            let state = self.state.lock().map_err(|_| AgentError::State)?;
            state.connected
        };
        if !connected {
            return Ok(CodexSendOutcome::NotConnected);
        }
        let mut writer = self.writer.lock().map_err(|_| AgentError::State)?;
        let Some(writer) = writer.as_mut() else {
            return Ok(CodexSendOutcome::NotConnected);
        };
        match writer.send_text_observed(&frame, sent) {
            Ok(()) => Ok(CodexSendOutcome::Sent),
            Err(TransportError::Allocation) => Err(AgentError::Allocation),
            Err(TransportError::Limit(_)) => Err(AgentError::Limit("websocket message")),
            Err(TransportError::InvalidArgument(reason)) => {
                Err(AgentError::InvalidArgument(reason))
            }
            Err(error) => Ok(CodexSendOutcome::Disconnected(format!(
                "Codex App Server connection closed: {error:?}"
            ))),
        }
    }

    fn mark_connection_closed(&self) -> Result<bool, AgentError> {
        let mut state = self.state.lock().map_err(|_| AgentError::State)?;
        state.connected = false;
        state.connected_key = None;
        state.connected_generation = None;
        if !state.turn_armed {
            return Ok(false);
        }
        state.turn_armed = false;
        if let Some(turn_id) = state.active_turn_id.take() {
            mark_turn_stale(&mut state, &turn_id)?;
        }
        state.pending_approval = None;
        Ok(true)
    }

    /// Reads and processes the next WebSocket message for `generation`.
    /// Ignored notifications/messages are skipped inside the call until one
    /// produces UI actions, a response envelope, a close or cancellation.
    pub fn receive_next(&self, generation: u64) -> Result<CodexReadOutcome, AgentError> {
        let mut reader_guard = self.reader.lock().map_err(|_| AgentError::State)?;
        loop {
            let Some(slot) = reader_guard.as_mut() else {
                return Ok(CodexReadOutcome::Stale);
            };
            if slot.generation != generation {
                return Ok(CodexReadOutcome::Stale);
            }
            {
                let state = self.state.lock().map_err(|_| AgentError::State)?;
                if !state.connected || state.connected_generation != Some(generation) {
                    return Ok(CodexReadOutcome::Stale);
                }
            }
            let message = slot.ws.receive();
            let bytes: Vec<u8> = match message {
                Ok(WsMessage::Text(text)) => text.into_bytes(),
                Ok(WsMessage::Binary(data)) => data,
                Ok(WsMessage::Closed) => {
                    *reader_guard = None;
                    drop(reader_guard);
                    let armed = self.mark_connection_closed()?;
                    let writer = self.writer.lock().map_err(|_| AgentError::State)?.take();
                    drop(writer);
                    return Ok(CodexReadOutcome::Closed {
                        armed,
                        reason: "connection closed".to_string(),
                    });
                }
                Err(TransportError::Cancelled) => {
                    let still_active = {
                        let state = self.state.lock().map_err(|_| AgentError::State)?;
                        state.connected && state.connected_generation == Some(generation)
                    };
                    if still_active {
                        return Ok(CodexReadOutcome::Cancelled);
                    }
                    *reader_guard = None;
                    drop(reader_guard);
                    let writer = self.writer.lock().map_err(|_| AgentError::State)?.take();
                    drop(writer);
                    return Ok(CodexReadOutcome::Stale);
                }
                Err(TransportError::Allocation) => {
                    *reader_guard = None;
                    drop(reader_guard);
                    let _ = self.mark_connection_closed();
                    let writer = self.writer.lock().map_err(|_| AgentError::State)?.take();
                    drop(writer);
                    return Err(AgentError::Allocation);
                }
                Err(error) => {
                    *reader_guard = None;
                    drop(reader_guard);
                    let armed = self.mark_connection_closed()?;
                    let writer = self.writer.lock().map_err(|_| AgentError::State)?.take();
                    drop(writer);
                    let reason = match error {
                        TransportError::Limit(_) => "message exceeds the size limit".to_string(),
                        TransportError::TimedOut => "timed out".to_string(),
                        _ => "connection closed".to_string(),
                    };
                    return Ok(CodexReadOutcome::Closed { armed, reason });
                }
            };

            match self.process_message(bytes)? {
                Processed::Ignore => continue,
                Processed::Response(raw) => return Ok(CodexReadOutcome::Response(raw)),
                Processed::Actions(actions) => return Ok(CodexReadOutcome::Actions(actions)),
                Processed::Closed(reason) => {
                    *reader_guard = None;
                    drop(reader_guard);
                    let armed = self.mark_connection_closed()?;
                    let writer = self.writer.lock().map_err(|_| AgentError::State)?.take();
                    drop(writer);
                    let _ = self.force_cancel_token();
                    return Ok(CodexReadOutcome::Closed { armed, reason });
                }
            }
        }
    }

    fn force_cancel_token(&self) -> Result<(), AgentError> {
        let token = {
            let cancel = self.cancel.lock().map_err(|_| AgentError::State)?;
            cancel.as_ref().cloned()
        };
        if let Some(token) = token {
            token.cancel();
        }
        Ok(())
    }

    fn process_message(&self, bytes: Vec<u8>) -> Result<Processed, AgentError> {
        let Some(value) = parse_agent_json(&bytes)? else {
            return Ok(Processed::Closed("unreadable message".to_string()));
        };
        let Some(entries) = object_entries(Some(&value)) else {
            return Ok(Processed::Ignore);
        };
        if let Some(JsonValue::String(method)) = field(entries, "method") {
            if field(entries, "id").is_some() {
                let (actions, outbound) = self.handle_server_request(method, entries)?;
                for frame in outbound {
                    self.send_frame_ignore(&frame);
                }
                if actions.is_empty() {
                    return Ok(Processed::Ignore);
                }
                return Ok(Processed::Actions(actions));
            }
            let actions = self.handle_notification(method, entries)?;
            if actions.is_empty() {
                return Ok(Processed::Ignore);
            }
            return Ok(Processed::Actions(actions));
        }
        Ok(Processed::Response(bytes))
    }

    fn handle_server_request(
        &self,
        method: &str,
        entries: &[(String, JsonValue)],
    ) -> Result<(Vec<CodexAction>, Vec<String>), AgentError> {
        let Some(request_id) = field(entries, "id").cloned() else {
            return Ok((Vec::new(), Vec::new()));
        };
        let params: &[(String, JsonValue)] = object_entries(field(entries, "params")).unwrap_or(&[]);
        let reason = string_value(field(params, "reason"));

        let (kind, title, detail, permissions) = match method {
            "item/commandExecution/requestApproval" => {
                let command = string_value(field(params, "command")).unwrap_or("Run a command");
                let cwd = string_value(field(params, "cwd"));
                let mut detail = String::new();
                push_str(&mut detail, command)?;
                if let Some(cwd) = cwd {
                    push_str(&mut detail, "\nin ")?;
                    push_str(&mut detail, cwd)?;
                }
                if let Some(reason) = reason {
                    push_str(&mut detail, "\n")?;
                    push_str(&mut detail, reason)?;
                }
                (KIND_COMMAND, "Allow this command?".to_string(), detail, None)
            }
            "item/fileChange/requestApproval" => {
                let detail = match reason {
                    Some(reason) => clone_string(reason)?,
                    None => FILE_CHANGE_DEFAULT_DETAIL.to_string(),
                };
                (KIND_FILE_CHANGE, "Allow file changes?".to_string(), detail, None)
            }
            "item/permissions/requestApproval" => {
                let permissions = object_entries(field(params, "permissions"))
                    .map(|_| field(params, "permissions").cloned().unwrap_or_else(empty_object))
                    .unwrap_or_else(empty_object);
                let cwd = string_value(field(params, "cwd"));
                let detail = permission_detail(&permissions, cwd, reason)?;
                (
                    KIND_PERMISSIONS,
                    "Grant additional access?".to_string(),
                    detail,
                    Some(permissions),
                )
            }
            _ => {
                let error = JsonValue::Object(vec![
                    (
                        "code".to_string(),
                        JsonValue::Number(castor_format::json::JsonNumber::Int(-32601)),
                    ),
                    (
                        "message".to_string(),
                        json_string(UNSUPPORTED_REQUEST_MESSAGE)?,
                    ),
                ]);
                let envelope = JsonValue::Object(vec![
                    ("id".to_string(), request_id),
                    ("error".to_string(), error),
                ]);
                return Ok((Vec::new(), vec![compact_json(&envelope)?]));
            }
        };

        {
            let mut state = self.state.lock().map_err(|_| AgentError::State)?;
            state.pending_approval = Some(PendingApproval {
                request_id: request_id.clone(),
                kind,
                permissions: permissions.clone(),
            });
        }
        let mut actions = Vec::new();
        actions.try_reserve(2).map_err(|_| AgentError::Allocation)?;
        actions.push(CodexAction::Approval {
            request_id,
            kind,
            title,
            detail,
            permissions,
        });
        actions.push(CodexAction::Status(WAITING_APPROVAL_STATUS.to_string()));
        Ok((actions, Vec::new()))
    }

    fn handle_notification(
        &self,
        method: &str,
        entries: &[(String, JsonValue)],
    ) -> Result<Vec<CodexAction>, AgentError> {
        let params: &[(String, JsonValue)] = object_entries(field(entries, "params")).unwrap_or(&[]);
        {
            let state = self.state.lock().map_err(|_| AgentError::State)?;
            if !should_deliver_notification(
                method,
                params,
                state.active_turn_id.as_deref(),
                &state.stale_turn_ids,
            ) {
                return Ok(Vec::new());
            }
        }

        match method {
            "turn/started" => {
                if let Some(turn_id) = notification_turn_id(params) {
                    let mut state = self.state.lock().map_err(|_| AgentError::State)?;
                    state.active_turn_id = Some(clone_string(turn_id)?);
                }
                let mut actions = Vec::new();
                actions.try_reserve(1).map_err(|_| AgentError::Allocation)?;
                actions.push(CodexAction::Status("Codex is thinking...".to_string()));
                Ok(actions)
            }
            "item/agentMessage/delta" => {
                let Some(delta) = string_value(field(params, "delta")) else {
                    return Ok(Vec::new());
                };
                let mut state = self.state.lock().map_err(|_| AgentError::State)?;
                push_str(&mut state.response_buffer, delta)?;
                let buffer = clone_string(&state.response_buffer)?;
                drop(state);
                let mut actions = Vec::new();
                actions.try_reserve(1).map_err(|_| AgentError::Allocation)?;
                actions.push(CodexAction::Delta(buffer));
                Ok(actions)
            }
            "item/completed" => {
                let mut actions = Vec::new();
                let mut state = self.state.lock().map_err(|_| AgentError::State)?;
                if state.image_generation_requested {
                    if let Some(item) = object_entries(field(params, "item")) {
                        if string_value(field(item, "type")) == Some("imageGeneration")
                            && string_value(field(item, "status")) == Some("completed")
                        {
                            if let Some(result) = string_value(field(item, "result")) {
                                if let Some(image) = decode_generated_image(result)? {
                                    state.generated_image = Some(image);
                                    actions
                                        .try_reserve(1)
                                        .map_err(|_| AgentError::Allocation)?;
                                    actions.push(CodexAction::Status(
                                        "生成画像を確認しています…".to_string(),
                                    ));
                                }
                            }
                        }
                    }
                }
                if let Some(item) = object_entries(field(params, "item")) {
                    if string_value(field(item, "type")) == Some("agentMessage")
                        && string_value(field(item, "phase")) == Some("final_answer")
                    {
                        if let Some(text) = string_value(field(item, "text")) {
                            if !text.is_empty() {
                                state.response_buffer = clone_string(text)?;
                                actions
                                    .try_reserve(1)
                                    .map_err(|_| AgentError::Allocation)?;
                                actions.push(CodexAction::Delta(clone_string(text)?));
                            }
                        }
                    }
                }
                Ok(actions)
            }
            "item/started" => {
                let Some(item) = object_entries(field(params, "item")) else {
                    return Ok(Vec::new());
                };
                let status = match string_value(field(item, "type")) {
                    Some("commandExecution") => "Codex is running a command...",
                    Some("fileChange") => "Codex is preparing file changes...",
                    Some("imageGeneration") => "姿勢を修正した画像を生成しています…",
                    Some("mcpToolCall") => "Codex is using a connected tool...",
                    _ => return Ok(Vec::new()),
                };
                let mut actions = Vec::new();
                actions.try_reserve(1).map_err(|_| AgentError::Allocation)?;
                actions.push(CodexAction::Status(status.to_string()));
                Ok(actions)
            }
            "error" => {
                let will_retry = bool_value(field(params, "willRetry")).unwrap_or(false);
                let message = object_entries(field(params, "error"))
                    .and_then(|error| string_value(field(error, "message")))
                    .unwrap_or(UNKNOWN_NOTIFICATION_ERROR);
                {
                    let mut state = self.state.lock().map_err(|_| AgentError::State)?;
                    state.last_turn_error = Some(clone_string(message)?);
                }
                let text = if will_retry {
                    "Codex is retrying...".to_string()
                } else {
                    clone_string(message)?
                };
                let mut actions = Vec::new();
                actions.try_reserve(1).map_err(|_| AgentError::Allocation)?;
                actions.push(CodexAction::Status(text));
                Ok(actions)
            }
            "turn/completed" => {
                let turn = object_entries(field(params, "turn"));
                let status = turn
                    .and_then(|turn| string_value(field(turn, "status")))
                    .unwrap_or("failed");
                let mut state = self.state.lock().map_err(|_| AgentError::State)?;
                let error_message = turn
                    .and_then(|turn| object_entries(field(turn, "error")))
                    .and_then(|error| string_value(field(error, "message")))
                    .map(clone_string)
                    .transpose()?
                    .or_else(|| state.last_turn_error.clone())
                    .unwrap_or_else(|| DEFAULT_TURN_FAILURE.to_string());
                if !state.turn_armed {
                    return Ok(Vec::new());
                }
                let (kind, message) = if status == "completed" {
                    (FINISH_SUCCESS, clone_string(&state.response_buffer)?)
                } else {
                    (FINISH_TURN_FAILED, error_message)
                };
                state.turn_armed = false;
                if let Some(turn_id) = state.active_turn_id.take() {
                    mark_turn_stale(&mut state, &turn_id)?;
                }
                state.pending_approval = None;
                let mut actions = Vec::new();
                actions.try_reserve(2).map_err(|_| AgentError::Allocation)?;
                actions.push(CodexAction::ClearPendingAndNotify);
                actions.push(CodexAction::TurnFinished { kind, message });
                Ok(actions)
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Starts a new turn generation (called at the beginning of `send`).
    pub fn begin_turn(&self, requires_image_generation: bool) -> Result<i64, AgentError> {
        let mut state = self.state.lock().map_err(|_| AgentError::State)?;
        state.turn_generation = state.turn_generation.wrapping_add(1);
        let generation = state.turn_generation;
        state.active_turn_generation = generation;
        if let Some(previous) = state.active_turn_id.take() {
            mark_turn_stale(&mut state, &previous)?;
        }
        state.response_buffer.clear();
        state.image_generation_requested = requires_image_generation;
        state.generated_image = None;
        state.last_turn_error = None;
        state.turn_armed = false;
        Ok(generation)
    }

    /// Marks that Swift installed `turnContinuation` for `generation`.
    pub fn arm_turn(&self, generation: i64) -> Result<bool, AgentError> {
        let mut state = self.state.lock().map_err(|_| AgentError::State)?;
        if state.active_turn_generation == generation {
            state.turn_armed = true;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Applies the `activateTurn` rule after a `turn/start` response. A turn
    /// that answers after its cancellation/generation is retired and
    /// interrupted immediately.
    pub fn activate_turn(
        &self,
        generation: i64,
        turn_id: Option<&str>,
        thread_id: &str,
    ) -> Result<(), AgentError> {
        let outbound: Option<String> = {
            let mut state = self.state.lock().map_err(|_| AgentError::State)?;
            if state.active_turn_generation == generation
                && state.cancelled_turn_generation != Some(generation)
            {
                state.active_turn_id = match turn_id {
                    Some(id) => Some(clone_string(id)?),
                    None => None,
                };
                None
            } else if let Some(turn_id) = turn_id {
                mark_turn_stale(&mut state, turn_id)?;
                let id = state.next_request_id;
                state.next_request_id = state.next_request_id.wrapping_add(1);
                let params = JsonValue::Object(vec![
                    ("threadId".to_string(), json_string(thread_id)?),
                    ("turnId".to_string(), json_string(turn_id)?),
                ]);
                Some(request_envelope(id, "turn/interrupt", params)?)
            } else {
                None
            }
        };
        if let Some(frame) = outbound {
            self.send_frame_ignore(&frame);
        }
        Ok(())
    }

    /// `failTurnStart`: finishes the armed turn with the caller's error unless
    /// the generation is stale/cancelled. Returns whether Swift should clear
    /// pending approval and resume the continuation with its original error.
    pub fn fail_turn_start(&self, generation: i64) -> Result<bool, AgentError> {
        let mut state = self.state.lock().map_err(|_| AgentError::State)?;
        if state.active_turn_generation != generation
            || state.cancelled_turn_generation == Some(generation)
            || !state.turn_armed
        {
            return Ok(false);
        }
        state.turn_armed = false;
        if let Some(turn_id) = state.active_turn_id.take() {
            mark_turn_stale(&mut state, &turn_id)?;
        }
        state.pending_approval = None;
        Ok(true)
    }

    /// Cancels the active turn: answers an outstanding approval with the
    /// cancel result and sends `turn/interrupt` when the turn id is known.
    pub fn interrupt(
        &self,
        generation: i64,
        thread_id: Option<&str>,
    ) -> Result<CodexInterruptOutcome, AgentError> {
        let mut outbounds: Vec<String> = Vec::new();
        {
            let mut state = self.state.lock().map_err(|_| AgentError::State)?;
            if state.active_turn_generation != generation
                || state.cancelled_turn_generation == Some(generation)
                || !state.turn_armed
            {
                return Ok(CodexInterruptOutcome::NoOp);
            }
            state.cancelled_turn_generation = Some(generation);
            let approval = state.pending_approval.take();
            let interrupted_thread = thread_id.map(clone_string).transpose()?;
            let interrupted_turn = match state.active_turn_id.as_deref() {
                Some(id) => Some(clone_string(id)?),
                None => None,
            };
            if let Some(turn_id) = interrupted_turn.as_deref() {
                mark_turn_stale(&mut state, turn_id)?;
            }
            state.turn_armed = false;
            if let Some(turn_id) = state.active_turn_id.take() {
                mark_turn_stale(&mut state, &turn_id)?;
            }
            state.pending_approval = None;
            if let Some(approval) = approval {
                outbounds
                    .try_reserve(1)
                    .map_err(|_| AgentError::Allocation)?;
                outbounds.push(approval_envelope(
                    &approval.request_id,
                    approval.kind,
                    approval.permissions.as_ref(),
                    false,
                    true,
                )?);
            }
            if let (Some(thread_id), Some(turn_id)) =
                (interrupted_thread.as_deref(), interrupted_turn.as_deref())
            {
                let id = state.next_request_id;
                state.next_request_id = state.next_request_id.wrapping_add(1);
                let params = JsonValue::Object(vec![
                    ("threadId".to_string(), json_string(thread_id)?),
                    ("turnId".to_string(), json_string(turn_id)?),
                ]);
                outbounds
                    .try_reserve(1)
                    .map_err(|_| AgentError::Allocation)?;
                outbounds.push(request_envelope(id, "turn/interrupt", params)?);
            }
        }
        for frame in outbounds {
            self.send_frame_ignore(&frame);
        }
        Ok(CodexInterruptOutcome::Interrupted)
    }

    /// Answers the currently awaited approval. The request ID must equal the
    /// pending approval's ID; mismatches send nothing and return `NoOp`.
    pub fn resolve_approval(
        &self,
        request_id_json: &[u8],
        approved: bool,
        sent: &mut dyn SentObserver,
    ) -> Result<CodexResolveResult, AgentError> {
        let Some(request_id) = parse_agent_json(request_id_json)? else {
            return Err(AgentError::InvalidArgument("request_id"));
        };
        let frame = {
            let state = self.state.lock().map_err(|_| AgentError::State)?;
            let Some(pending) = state.pending_approval.as_ref() else {
                return Ok(CodexResolveResult {
                    actions: Vec::new(),
                    outcome: CodexResolveOutcome::NoOp,
                });
            };
            if !json_equal(&pending.request_id, &request_id)? {
                return Ok(CodexResolveResult {
                    actions: Vec::new(),
                    outcome: CodexResolveOutcome::NoOp,
                });
            }
            approval_envelope(
                &pending.request_id,
                pending.kind,
                pending.permissions.as_ref(),
                approved,
                false,
            )?
        };
        if !self
            .state
            .lock()
            .map_err(|_| AgentError::State)?
            .connected
        {
            return Ok(CodexResolveResult {
                actions: Vec::new(),
                outcome: CodexResolveOutcome::NotConnected,
            });
        }
        {
            let mut writer = self.writer.lock().map_err(|_| AgentError::State)?;
            let Some(writer) = writer.as_mut() else {
                return Ok(CodexResolveResult {
                    actions: Vec::new(),
                    outcome: CodexResolveOutcome::NotConnected,
                });
            };
            match writer.send_text_observed(&frame, sent) {
                Ok(()) => {}
                Err(TransportError::Allocation) => return Err(AgentError::Allocation),
                Err(TransportError::Limit(_)) => return Err(AgentError::Limit("websocket message")),
                Err(TransportError::InvalidArgument(reason)) => {
                    return Err(AgentError::InvalidArgument(reason))
                }
                Err(error) => {
                    return Ok(CodexResolveResult {
                        actions: Vec::new(),
                        outcome: CodexResolveOutcome::Disconnected(format!(
                            "Codex App Server connection closed: {error:?}"
                        )),
                    })
                }
            }
        }
        {
            let mut state = self.state.lock().map_err(|_| AgentError::State)?;
            state.pending_approval = None;
        }
        let mut actions = Vec::new();
        actions.try_reserve(2).map_err(|_| AgentError::Allocation)?;
        actions.push(CodexAction::ClearPendingAndNotify);
        actions.push(CodexAction::Status(
            if approved { APPROVED_STATUS } else { DECLINED_STATUS }.to_string(),
        ));
        Ok(CodexResolveResult {
            actions,
            outcome: CodexResolveOutcome::Success,
        })
    }

    /// Copies the last generated image (PNG/JPEG bytes) when one was decoded.
    pub fn generated_image(&self) -> Result<Option<Vec<u8>>, AgentError> {
        let state = self.state.lock().map_err(|_| AgentError::State)?;
        let Some(image) = state.generated_image.as_ref() else {
            return Ok(None);
        };
        let mut copy = Vec::new();
        copy.try_reserve_exact(image.len())
            .map_err(|_| AgentError::Allocation)?;
        copy.extend_from_slice(image);
        Ok(Some(copy))
    }

    /// Disconnects: closes the socket, forgets the connection and, when a
    /// turn was armed, retires the active turn and clears the pending
    /// approval (mirroring `disconnect()` + `failPendingWork` + `finishTurn`).
    /// Returns whether a turn was armed (the caller must clear the approval
    /// handler and resume its turn continuation with the error).
    pub fn close(&self) -> Result<bool, AgentError> {
        if let Some(token) = self
            .cancel
            .lock()
            .map_err(|_| AgentError::State)?
            .take()
        {
            token.cancel();
        }
        let armed = {
            let mut state = self.state.lock().map_err(|_| AgentError::State)?;
            let armed = state.turn_armed;
            if armed {
                state.turn_armed = false;
                if let Some(turn_id) = state.active_turn_id.take() {
                    mark_turn_stale(&mut state, &turn_id)?;
                }
                state.pending_approval = None;
            }
            state.connected = false;
            state.connected_key = None;
            state.connected_generation = None;
            armed
        };
        let writer = {
            let mut slot = self.writer.lock().map_err(|_| AgentError::State)?;
            slot.take()
        };
        if let Some(mut writer) = writer {
            let _ = writer.send_close(1001, "");
        }
        if let Ok(mut reader) = self.reader.try_lock() {
            *reader = None;
        }
        Ok(armed)
    }

    /// Cancels the in-flight connect or receive (used by Swift task
    /// cancellation); the connection token stays cancelled.
    pub fn cancel(&self) -> Result<(), AgentError> {
        let token = {
            let cancel = self.cancel.lock().map_err(|_| AgentError::State)?;
            cancel.as_ref().cloned()
        };
        if let Some(token) = token {
            token.cancel();
        }
        Ok(())
    }
}



#[cfg(test)]
mod tests {
    use super::*;

    fn params(json: &str) -> Vec<(String, JsonValue)> {
        match crate::agent::parse_agent_json(json.as_bytes()).unwrap().unwrap() {
            JsonValue::Object(entries) => entries,
            _ => panic!("not an object"),
        }
    }

    fn notification(json: &str) -> Vec<(String, JsonValue)> {
        params(&format!("{{\"params\":{json}}}"))
    }

    fn state() -> CodexState {
        CodexState {
            next_request_id: 1,
            turn_generation: 0,
            active_turn_generation: 0,
            cancelled_turn_generation: None,
            active_turn_id: None,
            stale_turn_ids: HashSet::new(),
            stale_order: VecDeque::new(),
            turn_armed: false,
            response_buffer: String::new(),
            image_generation_requested: false,
            generated_image: None,
            last_turn_error: None,
            pending_approval: None,
            connected: false,
            connected_key: None,
            connected_generation: None,
            generation: 0,
        }
    }

    #[test]
    fn notification_turn_ids_and_delivery_match_the_swift_rules() {
        assert_eq!(
            notification_turn_id(&params(r#"{"turn":{"id":"turn-a"}}"#)),
            Some("turn-a")
        );
        assert_eq!(
            notification_turn_id(&params(r#"{"turnId":"turn-b"}"#)),
            Some("turn-b")
        );
        assert_eq!(
            notification_turn_id(&params(r#"{"turn_id":"turn-c"}"#)),
            Some("turn-c")
        );
        assert_eq!(
            notification_turn_id(&params(r#"{"item":{"turnId":"turn-d"}}"#)),
            Some("turn-d")
        );
        assert_eq!(notification_turn_id(&params(r#"{"delta":"hi"}"#)), None);
        assert_eq!(notification_turn_id(&params(r#"{"turnId":""}"#)), None);

        let mut stale = HashSet::new();
        stale.insert("old-turn".to_string());
        let delta_old = params(r#"{"turnId":"old-turn","delta":"late"}"#);
        assert!(!should_deliver_notification(
            "item/agentMessage/delta", &delta_old, Some("new-turn"), &stale));
        let completion_old = params(r#"{"turn":{"id":"old-turn","status":"completed"}}"#);
        assert!(!should_deliver_notification(
            "turn/completed", &completion_old, Some("new-turn"), &stale));
        let delta_new = params(r#"{"turnId":"new-turn","delta":"hello"}"#);
        assert!(should_deliver_notification(
            "item/agentMessage/delta", &delta_new, Some("new-turn"), &stale));
        let completion_new = params(r#"{"turn":{"id":"new-turn","status":"completed"}}"#);
        assert!(should_deliver_notification(
            "turn/completed", &completion_new, Some("new-turn"), &stale));
        let start_c = params(r#"{"turn":{"id":"turn-c"}}"#);
        assert!(should_deliver_notification("turn/started", &start_c, None, &stale));
        assert!(!should_deliver_notification(
            "turn/started", &start_c, Some("new-turn"), &stale));
        assert!(!should_deliver_notification("turn/started", &start_c, None, &{
            let mut stale_old = HashSet::new();
            stale_old.insert("turn-c".to_string());
            stale_old
        }));
        let delta_unknown = params(r#"{"turnId":"unknown-turn"}"#);
        assert!(!should_deliver_notification(
            "item/agentMessage/delta", &delta_unknown, None, &stale));
        assert!(!should_deliver_notification(
            "turn/completed", &completion_old, None, &stale));
        // Notifications without a turn id are preserved.
        let untagged = params(r#"{"delta":"hello"}"#);
        assert!(should_deliver_notification(
            "item/agentMessage/delta", &untagged, Some("new-turn"), &stale));
        let untagged_completion = params(r#"{"turn":{"status":"completed"}}"#);
        assert!(should_deliver_notification(
            "turn/completed", &untagged_completion, Some("new-turn"), &stale));
    }

    #[test]
    fn stale_turn_list_keeps_only_the_latest_64() {
        let mut state = state();
        for index in 0..80 {
            mark_turn_stale(&mut state, &format!("turn-{index}")).unwrap();
        }
        assert_eq!(state.stale_order.len(), 64);
        assert_eq!(state.stale_turn_ids.len(), 64);
        for index in 0..16 {
            assert!(!state.stale_turn_ids.contains(&format!("turn-{index}")));
        }
        for index in 16..80 {
            assert!(state.stale_turn_ids.contains(&format!("turn-{index}")));
        }
        // Re-marking an existing stale turn does not reorder or grow the list.
        let front = state.stale_order.front().cloned().unwrap();
        mark_turn_stale(&mut state, &front).unwrap();
        assert_eq!(state.stale_order.front(), Some(&front));
        assert_eq!(state.stale_order.len(), 64);
    }

    #[test]
    fn generated_image_decodes_png_and_jpeg_with_optional_data_url_prefix() {
        let png = decode_generated_image("iVBORw0KGgp4eHh4eHh4eHh4eHh4eHh4eHh4eA==")
            .unwrap().unwrap();
        assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
        let prefixed = decode_generated_image(
            "data:image/png;base64,iVBORw0KGgp4eHh4eHh4eHh4eHh4eHh4eHh4eA==")
            .unwrap().unwrap();
        assert_eq!(prefixed, png);
        let jpeg = decode_generated_image("/9j/YWJj").unwrap().unwrap();
        assert_eq!(jpeg, vec![255, 216, 255, b'a', b'b', b'c']);
        assert!(decode_generated_image("").unwrap().is_none());
        assert!(decode_generated_image("!!").unwrap().is_none());
        assert!(decode_generated_image("aGVsbG8=").unwrap().is_none());
        assert!(decode_generated_image("data:image/png;base64,!!!!").unwrap().is_none());
        assert!(decode_generated_image("YQ").unwrap().is_none());
    }

    #[test]
    fn permission_detail_and_approval_results_match_swift_formatting() {
        let permissions = match crate::agent::parse_agent_json(
            br#"{"network":{"enabled":true},"fileSystem":{"write":["/a"],"read":null}}"#,
        ).unwrap().unwrap() {
            JsonValue::Object(entries) => JsonValue::Object(entries),
            _ => unreachable!(),
        };
        let detail = permission_detail(
            &permissions, Some("/x"), Some("Run the requested build")).unwrap();
        let expected = concat!(
            "Run the requested build\n\n",
            "Working directory:\n/x\n\n",
            "Requested permissions:\n{\n",
            "  \"fileSystem\" : {\n",
            "    \"read\" : null,\n",
            "    \"write\" : [\n",
            "      \"\\/a\"\n",
            "    ]\n",
            "  },\n",
            "  \"network\" : {\n",
            "    \"enabled\" : true\n",
            "  }\n",
            "}"
        );
        assert_eq!(detail, expected);
        // A blank reason is omitted, matching the trimmed check.
        let blank = permission_detail(&permissions, None, Some(" \u{200B}\t")).unwrap();
        assert!(blank.starts_with("Requested permissions:\n{"));
        assert!(!blank.contains("Working directory"));

        let command = approval_result_value(KIND_COMMAND, None, false, true);
        assert_eq!(
            command,
            JsonValue::Object(vec![("decision".to_string(), JsonValue::String("cancel".to_string()))])
        );
        assert_eq!(
            approval_result_value(KIND_FILE_CHANGE, None, true, false),
            JsonValue::Object(vec![("decision".to_string(), JsonValue::String("accept".to_string()))])
        );
        assert_eq!(
            approval_result_value(KIND_FILE_CHANGE, None, false, false),
            JsonValue::Object(vec![("decision".to_string(), JsonValue::String("decline".to_string()))])
        );
        let granted = approval_result_value(KIND_PERMISSIONS, Some(&permissions), true, false);
        match granted {
            JsonValue::Object(entries) => {
                assert_eq!(field(&entries, "permissions").unwrap().clone(), permissions);
                assert_eq!(string_value(field(&entries, "scope")), Some("turn"));
            }
            _ => panic!("not an object"),
        }
        let cancelled = approval_result_value(KIND_PERMISSIONS, Some(&permissions), true, true);
        match cancelled {
            JsonValue::Object(entries) => {
                assert_eq!(
                    field(&entries, "permissions").unwrap(),
                    &JsonValue::Object(Vec::new())
                );
            }
            _ => panic!("not an object"),
        }
    }

    #[test]
    fn json_equality_follows_codex_json_value_rules() {
        let parse = |text: &str| crate::agent::parse_agent_json(text.as_bytes()).unwrap().unwrap();
        assert!(json_equal(&parse("1"), &parse("1.0")).unwrap());
        assert!(json_equal(&parse("0.5"), &parse("0.5")).unwrap());
        assert!(!json_equal(&parse("1"), &parse("true")).unwrap());
        assert!(json_equal(&parse("\"\\u304c\""), &parse("\"\\u304b\\u3099\"")).unwrap());
        assert!(json_equal(&parse(r#"{"a":1,"b":[true,null]}"#), &parse(r#"{"b":[true,null],"a":1.0}"#)).unwrap());
        assert!(!json_equal(&parse(r#"{"a":1,"b":2}"#), &parse(r#"{"a":2,"b":1}"#)).unwrap());
    }

    #[test]
    fn envelope_serializes_request_id_method_and_params() {
        let envelope = request_envelope(7, "turn/start", JsonValue::Object(vec![
            ("threadId".to_string(), JsonValue::String("t1".to_string())),
        ])).unwrap();
        let parsed = crate::agent::parse_agent_json(envelope.as_bytes()).unwrap().unwrap();
        let entries = object_entries(Some(&parsed)).unwrap();
        assert_eq!(field(entries, "id").unwrap().as_i64().unwrap(), 7);
        assert_eq!(string_value(field(entries, "method")), Some("turn/start"));
        let params = object_entries(field(entries, "params")).unwrap();
        assert_eq!(string_value(field(params, "threadId")), Some("t1"));
    }

    #[test]
    fn turn_state_machine_tracks_active_and_stale_turns_without_mixing() {
        let host = CodexHost::new();
        let generation = host.begin_turn(false).unwrap();
        assert!(host.arm_turn(generation).unwrap());

        let started = host
            .handle_notification("turn/started", &notification(r#"{"turn":{"id":"t1"}}"#))
            .unwrap();
        assert!(matches!(&started[0], CodexAction::Status(text) if text == "Codex is thinking..."));

        let delta = host
            .handle_notification(
                "item/agentMessage/delta",
                &notification(r#"{"turnId":"t1","delta":"Hel"}"#),
            )
            .unwrap();
        assert!(matches!(&delta[0], CodexAction::Delta(text) if text == "Hel"));
        // Late notifications from an older turn id are dropped.
        assert!(host
            .handle_notification(
                "item/agentMessage/delta",
                &notification(r#"{"turnId":"turn0","delta":"STALE"}"#),
            )
            .unwrap()
            .is_empty());
        let delta2 = host
            .handle_notification(
                "item/agentMessage/delta",
                &notification(r#"{"turnId":"t1","delta":"lo"}"#),
            )
            .unwrap();
        assert!(matches!(&delta2[0], CodexAction::Delta(text) if text == "Hello"));

        let completed = host
            .handle_notification(
                "turn/completed",
                &notification(r#"{"turn":{"id":"t1","status":"completed"}}"#),
            )
            .unwrap();
        assert_eq!(completed.len(), 2);
        assert!(matches!(completed[0], CodexAction::ClearPendingAndNotify));
        assert!(matches!(&completed[1], CodexAction::TurnFinished { kind: 0, message } if message == "Hello"));

        // The retirement is visible to the next turn: t1 late deltas stay out.
        let generation2 = host.begin_turn(false).unwrap();
        assert!(host.arm_turn(generation2).unwrap());
        assert!(host
            .handle_notification(
                "item/agentMessage/delta",
                &notification(r#"{"turnId":"t1","delta":"late"}"#),
            )
            .unwrap()
            .is_empty());
        // A turn id not yet announced is dropped unless turn/started announces it.
        assert!(host
            .handle_notification(
                "item/agentMessage/delta",
                &notification(r#"{"turnId":"t2","delta":"x"}"#),
            )
            .unwrap()
            .is_empty());
        let started2 = host
            .handle_notification("turn/started", &notification(r#"{"turn":{"id":"t2"}}"#))
            .unwrap();
        assert!(matches!(&started2[0], CodexAction::Status(_)));
        let delta3 = host
            .handle_notification(
                "item/agentMessage/delta",
                &notification(r#"{"turnId":"t2","delta":"fresh"}"#),
            )
            .unwrap();
        assert!(matches!(&delta3[0], CodexAction::Delta(text) if text == "fresh"));

        // Cancelling answers an armed turn and makes a later activate stale.
        assert_eq!(
            host.interrupt(generation2, Some("thread-1")).unwrap(),
            CodexInterruptOutcome::Interrupted
        );
        assert_eq!(
            host.interrupt(generation2, Some("thread-1")).unwrap(),
            CodexInterruptOutcome::NoOp
        );
        assert!(!host.fail_turn_start(generation2).unwrap());
        host.activate_turn(generation2, Some("t3"), "thread-1").unwrap();
        assert!(host
            .handle_notification(
                "item/agentMessage/delta",
                &notification(r#"{"turnId":"t3","delta":"stale"}"#),
            )
            .unwrap()
            .is_empty());
    }

    #[test]
    fn unknown_server_request_gets_minus_32601_and_bad_approval_id_is_noop() {
        let host = CodexHost::new();
        let entries = params(r#"{"id":"q1","method":"account/login","params":{}}"#).clone();
        let request = params(r#"{"id":"q1","method":"account/login","params":{}}"#);
        let _ = entries;
        let (actions, outbound) = host.handle_server_request("account/login", &request).unwrap();
        assert!(actions.is_empty());
        assert_eq!(outbound.len(), 1);
        let parsed = crate::agent::parse_agent_json(outbound[0].as_bytes()).unwrap().unwrap();
        let obj = object_entries(Some(&parsed)).unwrap();
        assert_eq!(string_value(field(obj, "id")), Some("q1"));
        let error = object_entries(field(obj, "error")).unwrap();
        assert_eq!(field(error, "code").unwrap().as_i64().unwrap(), -32601);
        assert_eq!(
            string_value(field(error, "message")),
            Some("Castor does not support this Codex request yet.")
        );

        // Pending approval: mismatch no-ops must not send anything.
        let approval = params(
            r#"{"id":0.5,"method":"item/commandExecution/requestApproval","params":{"command":"ls"}}"#,
        );
        let (actions, outbound) = host
            .handle_server_request("item/commandExecution/requestApproval", &approval)
            .unwrap();
        assert!(outbound.is_empty());
        assert!(matches!(&actions[0], CodexAction::Approval { .. }));
        let mut sent = false;
        let mismatch = host.resolve_approval(b"7", true, &mut sent).unwrap();
        assert_eq!(mismatch.outcome, CodexResolveOutcome::NoOp);
        assert!(!sent);
        let missing = host.resolve_approval(b"\"ask9\"", true, &mut sent).unwrap();
        assert_eq!(missing.outcome, CodexResolveOutcome::NoOp);
        assert!(!sent);
    }
}
