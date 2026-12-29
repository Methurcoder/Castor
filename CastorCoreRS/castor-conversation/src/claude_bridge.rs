//! Claude Code bridge state machine and loopback HTTP transport
//! (phase 5, module C-3).
//!
//! Mirrors `ClaudeCodeBridgeSession` from the Swift core:
//! - a turn checks `/health` (4 s idle timeout) and then streams `POST /v1/turn`
//!   (24 h idle timeout) over one `Connection: close` connection per request;
//! - unreadable or blank event lines are skipped;
//! - a cancelled turn reports cancellation whether the bridge closes the
//!   stream cleanly or the connection drops;
//! - approvals are only sent for the currently awaited approval/turn pair, and
//!   only when the Swift side calls `resolve_approval` after an explicit user
//!   action;
//! - a non-2xx turn response reads the error body and reports the bridge
//!   message;
//! - fallback rules (before/after the first sent byte) are applied by the
//!   Swift wrapper from the returned `sent` flags and hard-error statuses.

use std::net::TcpStream;
use std::sync::Mutex;
use std::time::Duration;

use castor_format::json::JsonValue;

use crate::agent::{
    clone_string, compact_json, field, join_strings, object_entries, optional_string_field,
    parse_agent_json, pretty_sorted_json, push_str, string_value, AgentError, FieldRead,
};
use crate::http::{
    authority_for, connect_http, http_exchange, HttpConfig, HttpLineExchange, HttpRequest,
};
use crate::net::{
    parse_loopback_host, CancelToken, SentObserver, TransportError, CLAUDE_TURN_IDLE_TIMEOUT_SECS,
    MAX_CHAT_BODY_BYTES, MAX_REQUEST_BODY_BYTES, PROBE_IDLE_TIMEOUT_SECS,
};
use crate::text::trim_swift_whitespace_and_newlines;

/// Idle timeout for one approval POST, matching URLSession's default request
/// timeout (60 s).
pub const CLAUDE_APPROVAL_IDLE_TIMEOUT_SECS: u64 = 60;

pub const ERR_TIMED_OUT: i64 = -1001;
pub const ERR_CANNOT_CONNECT: i64 = -1004;
pub const ERR_NETWORK_CONNECTION_LOST: i64 = -1005;
pub const ERR_CANNOT_PARSE_RESPONSE: i64 = -1017;

const CONNECTING_STATUS: &str = "Connecting to Claude Code bridge...";
const WAITING_APPROVAL_STATUS: &str = "Waiting for your approval...";
const APPROVED_STATUS: &str = "Approved. Claude Code is continuing...";
const DECLINED_STATUS: &str = "Declined. Claude Code is continuing...";
const DISCONNECTED_MESSAGE: &str =
    "The Claude Code bridge connection closed before the turn completed.";
const DEFAULT_BRIDGE_ERROR: &str = "Claude Code could not complete the request.";

/// One UI action decided by the Rust state machine. Swift executes them in
/// order on the main actor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeAction {
    Status(String),
    /// The full response buffer after a delta or final result.
    Delta(String),
    Approval {
        approval_id: String,
        turn_id: String,
        tool_name: String,
        title: String,
        detail: String,
    },
    /// `pendingApproval = nil` followed by `approvalHandler?(nil)`.
    ClearPendingAndNotify,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeOpenOutcome {
    StreamReady,
    BridgeNotRunning,
    BridgeError(String),
    MalformedResponse,
    /// URLError code (-1001, -1004, -1005, -1017).
    Urlerror(i64),
    Disconnected(String),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeOpen {
    pub actions: Vec<ClaudeAction>,
    pub outcome: ClaudeOpenOutcome,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeNextOutcome {
    /// Actions are non-empty and the stream stays open.
    Action,
    Completed(String),
    Disconnected(String),
    BridgeError(String),
    MalformedResponse,
    Urlerror(i64),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeNext {
    pub actions: Vec<ClaudeAction>,
    pub outcome: ClaudeNextOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeApprovalOutcome {
    NoOp,
    Success,
    BridgeError(String),
    MalformedResponse,
    Urlerror(i64),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeApprovalResult {
    pub actions: Vec<ClaudeAction>,
    pub outcome: ClaudeApprovalOutcome,
}

struct Bridge {
    host: String,
    port: u16,
}

struct PendingApproval {
    approval_id: String,
    turn_id: String,
}

struct ClaudeState {
    session_id: Option<String>,
    configuration_key: Option<String>,
    pending_approval: Option<PendingApproval>,
    active_turn_id: Option<String>,
    active_bridge: Option<Bridge>,
    current_turn_id: Option<String>,
    response_buffer: String,
    received_result: bool,
    generation: u64,
}

struct StreamSlot {
    generation: u64,
    exchange: HttpLineExchange<TcpStream>,
}

pub struct ClaudeSession {
    state: Mutex<ClaudeState>,
    stream: Mutex<Option<StreamSlot>>,
}

fn transport_hard(error: TransportError) -> Result<AgentError, TransportError> {
    match error {
        TransportError::Allocation => Ok(AgentError::Allocation),
        TransportError::Limit(reason) => Ok(AgentError::Limit(reason)),
        TransportError::InvalidArgument(reason) => Ok(AgentError::InvalidArgument(reason)),
        other => Err(other),
    }
}

fn approval_title_detail(tool_name: &str, input: &JsonValue) -> Result<(String, String), AgentError> {
    let title = match tool_name {
        "Bash" => "Allow this command?".to_string(),
        "Edit" | "Write" | "NotebookEdit" => "Allow file changes?".to_string(),
        other => join_strings(&["Allow ", other, "?"])?,
    };
    let friendly = match tool_name {
        "Bash" => "Claude Code wants to run a command.".to_string(),
        "Edit" | "Write" | "NotebookEdit" => "Claude Code wants to change files.".to_string(),
        other => join_strings(&["Claude Code wants to use ", other, "."])?,
    };
    let formatted = pretty_sorted_json(input)?;
    let detail = join_strings(&[&friendly, "\n\nRequested input:\n", &formatted])?;
    Ok((title, detail))
}

fn bridge_error_message(body: &[u8]) -> Option<String> {
    let value = parse_agent_json(body).ok()??;
    let entries = object_entries(Some(&value))?;
    let text = string_value(field(entries, "error"))?;
    clone_string(text).ok()
}

fn default_bridge_error(status: u16) -> String {
    format!("Claude Code bridge returned HTTP {status}.")
}

fn json_string(text: &str) -> Result<JsonValue, AgentError> {
    Ok(JsonValue::String(clone_string(text)?))
}

fn percent_encode_segment(text: &str) -> Result<String, AgentError> {
    let mut out = String::new();
    out.try_reserve(text.len()).map_err(|_| AgentError::Allocation)?;
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(char::from_digit((byte >> 4) as u32, 16).unwrap_or('0').to_ascii_uppercase());
            out.push(char::from_digit((byte & 0x0f) as u32, 16).unwrap_or('0').to_ascii_uppercase());
        }
    }
    Ok(out)
}

fn build_request(
    method: &str,
    path: String,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> Result<HttpRequest, AgentError> {
    let mut headers = Vec::new();
    if let Some(content_type) = content_type {
        headers.try_reserve(1).map_err(|_| AgentError::Allocation)?;
        headers.push(("Content-Type".to_string(), content_type.to_string()));
    }
    Ok(HttpRequest {
        method: method.to_string(),
        path,
        headers,
        body,
    })
}

fn checked_total_lengths(parts: &[&str]) -> Result<usize, AgentError> {
    let mut total = 0usize;
    for part in parts {
        total = total.checked_add(part.len()).ok_or(AgentError::Limit("request body"))?;
    }
    if total > MAX_REQUEST_BODY_BYTES {
        return Err(AgentError::Limit("request body"));
    }
    Ok(total)
}

impl Default for ClaudeSession {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaudeSession {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(ClaudeState {
                session_id: None,
                configuration_key: None,
                pending_approval: None,
                active_turn_id: None,
                active_bridge: None,
                current_turn_id: None,
                response_buffer: String::new(),
                received_result: false,
                generation: 0,
            }),
            stream: Mutex::new(None),
        }
    }

    fn clear_failed_open(&self, generation: u64) {
        if let Ok(mut state) = self.state.lock() {
            if state.generation == generation {
                let same_active = match (&state.active_turn_id, &state.current_turn_id) {
                    (Some(active), Some(current)) => active == current,
                    _ => false,
                };
                if same_active {
                    state.active_turn_id = None;
                    state.pending_approval = None;
                }
                state.current_turn_id = None;
            }
        }
    }

    fn finish_turn_state(&self, generation: u64) {
        if let Ok(mut state) = self.state.lock() {
            if state.generation == generation {
                let same_active = match (&state.active_turn_id, &state.current_turn_id) {
                    (Some(active), Some(current)) => active == current,
                    _ => false,
                };
                if same_active {
                    state.active_turn_id = None;
                    state.pending_approval = None;
                }
                state.current_turn_id = None;
            }
        }
    }

    /// Starts one turn: resets the per-turn state, checks `/health`, sends
    /// `POST /v1/turn` and keeps the response line stream when it is 2xx.
    #[allow(clippy::too_many_arguments)]
    pub fn open_turn(
        &self,
        host: &str,
        port: u16,
        base_url: &str,
        turn_id: &str,
        prompt: &str,
        workspace: &str,
        personality: &str,
        cancel: &CancelToken,
        sent: &mut dyn SentObserver,
    ) -> Result<ClaudeOpen, AgentError> {
        parse_loopback_host(host).map_err(|_| AgentError::InvalidArgument("host"))?;
        if port == 0 {
            return Err(AgentError::InvalidArgument("port"));
        }
        checked_total_lengths(&[base_url, turn_id, prompt, workspace, personality])?;

        let key = join_strings(&[base_url, "|", workspace, "|", personality])?;
        let (generation, session_snapshot) = {
            let mut state = self.state.lock().map_err(|_| AgentError::State)?;
            state.generation = state.generation.wrapping_add(1);
            let generation = state.generation;
            state.pending_approval = None;
            state.response_buffer.clear();
            state.received_result = false;
            if state.configuration_key.as_deref() != Some(key.as_str()) {
                state.session_id = None;
                state.configuration_key = Some(key);
            }
            state.current_turn_id = Some(clone_string(turn_id)?);
            state.active_turn_id = Some(clone_string(turn_id)?);
            state.active_bridge = Some(Bridge {
                host: clone_string(host)?,
                port,
            });
            let snapshot = match state.session_id.as_deref() {
                Some(value) => Some(clone_string(value)?),
                None => None,
            };
            (generation, snapshot)
        };
        // Any previous turn stream is abandoned when a new turn starts.
        if let Ok(mut stream) = self.stream.lock() {
            *stream = None;
        }

        let mut actions = Vec::new();
        actions.try_reserve(1).map_err(|_| AgentError::Allocation)?;
        actions.push(ClaudeAction::Status(CONNECTING_STATUS.to_string()));

        let outcome = match self.run_health(host, port, cancel, sent) {
            Ok(HealthOutcome::Running) => match self.open_turn_stream(
                host, port, turn_id, prompt, workspace, personality, session_snapshot.as_deref(),
                cancel, sent,
            ) {
                Ok(TurnStreamOutcome::Ready(exchange)) => {
                    let mut stream = self.stream.lock().map_err(|_| AgentError::State)?;
                    *stream = Some(StreamSlot {
                        generation,
                        exchange,
                    });
                    ClaudeOpenOutcome::StreamReady
                }
                Ok(TurnStreamOutcome::Outcome(outcome)) => outcome,
                Err(error) => return Err(error),
            },
            Ok(HealthOutcome::NotRunning) => ClaudeOpenOutcome::BridgeNotRunning,
            Ok(HealthOutcome::Cancelled) => ClaudeOpenOutcome::Cancelled,
            Err(error) => return Err(error),
        };

        if outcome != ClaudeOpenOutcome::StreamReady {
            self.clear_failed_open(generation);
        }
        Ok(ClaudeOpen {
            actions,
            outcome,
            generation,
        })
    }

    fn run_health(
        &self,
        host: &str,
        port: u16,
        cancel: &CancelToken,
        sent: &mut dyn SentObserver,
    ) -> Result<HealthOutcome, AgentError> {
        let timeout = Duration::from_secs(PROBE_IDLE_TIMEOUT_SECS);
        let stream = match connect_http(host, port, timeout, cancel) {
            Ok(stream) => stream,
            Err(TransportError::Cancelled) => return Ok(HealthOutcome::Cancelled),
            Err(TransportError::CannotConnect | TransportError::TimedOut) => {
                return Ok(HealthOutcome::NotRunning)
            }
            Err(error) => match transport_hard(error) {
                Ok(error) => return Err(error),
                Err(TransportError::Cancelled) => return Ok(HealthOutcome::Cancelled),
                Err(_) => return Ok(HealthOutcome::NotRunning),
            },
        };
        let parsed = parse_loopback_host(host).map_err(|_| AgentError::InvalidArgument("host"))?;
        let authority = authority_for(parsed, port);
        let request = build_request("GET", "/health".to_string(), None, Vec::new())?;
        let config = HttpConfig::new(timeout, MAX_CHAT_BODY_BYTES);
        match http_exchange(stream, &authority, &request, &config, cancel.clone(), sent) {
            Ok(_) => Ok(HealthOutcome::Running),
            Err(TransportError::Cancelled) => Ok(HealthOutcome::Cancelled),
            Err(TransportError::CannotConnect | TransportError::TimedOut) => {
                Ok(HealthOutcome::NotRunning)
            }
            Err(TransportError::ConnectionLost | TransportError::CannotParseResponse) => {
                // LocalServiceProbe treats anything except a refused connection
                // or timeout as "something is listening".
                Ok(HealthOutcome::Running)
            }
            Err(error) => match transport_hard(error) {
                Ok(error) => Err(error),
                Err(TransportError::Cancelled) => Ok(HealthOutcome::Cancelled),
                Err(TransportError::CannotConnect | TransportError::TimedOut) => {
                    Ok(HealthOutcome::NotRunning)
                }
                Err(_) => Ok(HealthOutcome::Running),
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open_turn_stream(
        &self,
        host: &str,
        port: u16,
        turn_id: &str,
        prompt: &str,
        workspace: &str,
        personality: &str,
        session_id: Option<&str>,
        cancel: &CancelToken,
        sent: &mut dyn SentObserver,
    ) -> Result<TurnStreamOutcome, AgentError> {
        let mut entries: Vec<(String, JsonValue)> = Vec::new();
        entries.try_reserve(5).map_err(|_| AgentError::Allocation)?;
        entries.push(("turn_id".to_string(), json_string(turn_id)?));
        entries.push(("prompt".to_string(), json_string(prompt)?));
        entries.push(("workspace_path".to_string(), json_string(workspace)?));
        entries.push(("personality_instruction".to_string(), json_string(personality)?));
        if let Some(session_id) = session_id {
            entries.push(("session_id".to_string(), json_string(session_id)?));
        }
        let body = compact_json(&JsonValue::Object(entries))?;
        if body.len() > MAX_REQUEST_BODY_BYTES {
            return Err(AgentError::Limit("request body"));
        }
        let request = build_request(
            "POST",
            "/v1/turn".to_string(),
            Some("application/json"),
            body.into_bytes(),
        )?;

        let timeout = Duration::from_secs(CLAUDE_TURN_IDLE_TIMEOUT_SECS);
        let stream = match connect_http(host, port, timeout, cancel) {
            Ok(stream) => stream,
            Err(TransportError::Cancelled) => {
                return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::Cancelled))
            }
            Err(TransportError::CannotConnect) => {
                return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::BridgeNotRunning))
            }
            Err(TransportError::TimedOut) => {
                return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::Urlerror(
                    ERR_TIMED_OUT,
                )))
            }
            Err(error) => return Err(transport_hard(error).unwrap_or(AgentError::State)),
        };
        let parsed = parse_loopback_host(host).map_err(|_| AgentError::InvalidArgument("host"))?;
        let authority = authority_for(parsed, port);
        let config = HttpConfig::new(timeout, MAX_CHAT_BODY_BYTES);
        let mut exchange = match HttpLineExchange::open(
            stream,
            &authority,
            &request,
            &config,
            cancel.clone(),
            sent,
        ) {
            Ok(exchange) => exchange,
            Err(TransportError::Cancelled) => {
                return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::Cancelled))
            }
            Err(TransportError::CannotConnect) => {
                return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::BridgeNotRunning))
            }
            Err(TransportError::TimedOut) => {
                return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::Urlerror(
                    ERR_TIMED_OUT,
                )))
            }
            Err(TransportError::ConnectionLost) => {
                return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::Urlerror(
                    ERR_NETWORK_CONNECTION_LOST,
                )))
            }
            Err(TransportError::CannotParseResponse) => {
                return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::Urlerror(
                    ERR_CANNOT_PARSE_RESPONSE,
                )))
            }
            Err(error) => return Err(transport_hard(error).unwrap_or(AgentError::State)),
        };

        let status = exchange.status();
        if (200..=299).contains(&status) {
            return Ok(TurnStreamOutcome::Ready(exchange));
        }

        let mut body = String::new();
        loop {
            match exchange.next_line() {
                Ok(Some(line)) => push_str(&mut body, &line)?,
                Ok(None) => break,
                Err(TransportError::Cancelled) => {
                    return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::Cancelled))
                }
                Err(TransportError::TimedOut) => {
                    return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::Urlerror(
                        ERR_TIMED_OUT,
                    )))
                }
                Err(TransportError::ConnectionLost) => {
                    return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::Urlerror(
                        ERR_NETWORK_CONNECTION_LOST,
                    )))
                }
                Err(TransportError::CannotParseResponse) => {
                    return Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::Urlerror(
                        ERR_CANNOT_PARSE_RESPONSE,
                    )))
                }
                Err(error) => return Err(transport_hard(error).unwrap_or(AgentError::State)),
            }
        }
        let message = bridge_error_message(body.as_bytes()).unwrap_or_else(|| default_bridge_error(status));
        Ok(TurnStreamOutcome::Outcome(ClaudeOpenOutcome::BridgeError(message)))
    }

    /// Blocks for the next event line of the active turn and returns the UI
    /// actions for it, or the terminal outcome. Unreadable lines are skipped.
    pub fn next_action(
        &self,
        generation: u64,
        cancel: &CancelToken,
    ) -> Result<ClaudeNext, AgentError> {
        let mut stream_guard = self.stream.lock().map_err(|_| AgentError::State)?;
        let mut terminal: Option<ClaudeNext> = None;
        let mut produced: Option<ClaudeNext> = None;
        let mut drop_stream = false;
        let mut hard_error: Option<AgentError> = None;

        {
            let Some(slot) = stream_guard.as_mut() else {
                return Ok(ClaudeNext {
                    actions: Vec::new(),
                    outcome: ClaudeNextOutcome::Cancelled,
                });
            };
            if slot.generation != generation {
                return Ok(ClaudeNext {
                    actions: Vec::new(),
                    outcome: ClaudeNextOutcome::Cancelled,
                });
            }
            loop {
                if cancel.is_cancelled() {
                    terminal = Some(ClaudeNext {
                        actions: Vec::new(),
                        outcome: ClaudeNextOutcome::Cancelled,
                    });
                    drop_stream = true;
                    break;
                }
                match slot.exchange.next_line() {
                    Ok(Some(line)) => {
                        match self.handle_line(&line, generation)? {
                            LineResult::Skip => continue,
                            LineResult::Action(next) => {
                                produced = Some(next);
                                break;
                            }
                            LineResult::Terminal(next) => {
                                terminal = Some(next);
                                drop_stream = true;
                                break;
                            }
                        }
                    }
                    Ok(None) => {
                        let received = self
                            .state
                            .lock()
                            .map_err(|_| AgentError::State)?
                            .received_result;
                        let next = if received {
                            let state = self.state.lock().map_err(|_| AgentError::State)?;
                            let text = clone_string(&state.response_buffer)?;
                            drop(state);
                            ClaudeNext {
                                actions: Vec::new(),
                                outcome: ClaudeNextOutcome::Completed(text),
                            }
                        } else {
                            ClaudeNext {
                                actions: Vec::new(),
                                outcome: ClaudeNextOutcome::Disconnected(
                                    DISCONNECTED_MESSAGE.to_string(),
                                ),
                            }
                        };
                        terminal = Some(next);
                        drop_stream = true;
                        break;
                    }
                    Err(TransportError::Cancelled) => {
                        terminal = Some(ClaudeNext {
                            actions: Vec::new(),
                            outcome: ClaudeNextOutcome::Cancelled,
                        });
                        drop_stream = true;
                        break;
                    }
                    Err(TransportError::TimedOut) => {
                        terminal = Some(ClaudeNext {
                            actions: Vec::new(),
                            outcome: ClaudeNextOutcome::Urlerror(ERR_TIMED_OUT),
                        });
                        drop_stream = true;
                        break;
                    }
                    Err(TransportError::ConnectionLost) => {
                        terminal = Some(ClaudeNext {
                            actions: Vec::new(),
                            outcome: ClaudeNextOutcome::Urlerror(ERR_NETWORK_CONNECTION_LOST),
                        });
                        drop_stream = true;
                        break;
                    }
                    Err(TransportError::CannotParseResponse) => {
                        terminal = Some(ClaudeNext {
                            actions: Vec::new(),
                            outcome: ClaudeNextOutcome::Urlerror(ERR_CANNOT_PARSE_RESPONSE),
                        });
                        drop_stream = true;
                        break;
                    }
                    Err(error) => {
                        hard_error = Some(transport_hard(error).unwrap_or(AgentError::State));
                        drop_stream = true;
                        break;
                    }
                }
            }
        }
        // The stream can close or fail between two looks at the cancel flag.
        if let Some(next) = terminal.as_mut() {
            if cancel.is_cancelled()
                && matches!(
                    next.outcome,
                    ClaudeNextOutcome::Disconnected(_) | ClaudeNextOutcome::Urlerror(_)
                )
            {
                next.outcome = ClaudeNextOutcome::Cancelled;
            }
        }
        if drop_stream {
            *stream_guard = None;
        }
        drop(stream_guard);
        if let Some(error) = hard_error {
            self.finish_turn_state(generation);
            return Err(error);
        }
        if let Some(next) = terminal {
            self.finish_turn_state(generation);
            return Ok(next);
        }
        Ok(produced.unwrap_or(ClaudeNext {
            actions: Vec::new(),
            outcome: ClaudeNextOutcome::Cancelled,
        }))
    }

    fn handle_line(&self, line: &str, generation: u64) -> Result<LineResult, AgentError> {
        if trim_swift_whitespace_and_newlines(line).is_empty() {
            return Ok(LineResult::Skip);
        }
        let Some(value) = parse_agent_json(line.as_bytes())? else {
            return Ok(LineResult::Skip);
        };
        let Some(entries) = object_entries(Some(&value)) else {
            return Ok(LineResult::Skip);
        };
        let Some(JsonValue::String(kind)) = field(entries, "type") else {
            return Ok(LineResult::Skip);
        };
        let message = match optional_string_field(entries, "message")? {
            FieldRead::Value(value) => value,
            FieldRead::Unreadable => return Ok(LineResult::Skip),
        };
        let text = match optional_string_field(entries, "text")? {
            FieldRead::Value(value) => value,
            FieldRead::Unreadable => return Ok(LineResult::Skip),
        };
        let session = match optional_string_field(entries, "session_id")? {
            FieldRead::Value(value) => value,
            FieldRead::Unreadable => return Ok(LineResult::Skip),
        };
        let approval_id = match optional_string_field(entries, "approval_id")? {
            FieldRead::Value(value) => value,
            FieldRead::Unreadable => return Ok(LineResult::Skip),
        };
        let tool_name = match optional_string_field(entries, "tool_name")? {
            FieldRead::Value(value) => value,
            FieldRead::Unreadable => return Ok(LineResult::Skip),
        };
        let input: Option<JsonValue> = match field(entries, "input") {
            None | Some(JsonValue::Null) => None,
            Some(value) => Some(value.clone()),
        };

        match kind.as_str() {
            "status" => {
                if let Some(message) = message {
                    return Ok(LineResult::Action(ClaudeNext {
                        actions: vec![ClaudeAction::Status(message)],
                        outcome: ClaudeNextOutcome::Action,
                    }));
                }
                Ok(LineResult::Skip)
            }
            "session" => {
                if let Some(session) = session {
                    if !session.is_empty() {
                        let mut state = self.state.lock().map_err(|_| AgentError::State)?;
                        if state.generation == generation {
                            state.session_id = Some(session);
                        }
                    }
                }
                Ok(LineResult::Skip)
            }
            "delta" => {
                if let Some(text) = text {
                    let mut state = self.state.lock().map_err(|_| AgentError::State)?;
                    if state.generation != generation {
                        return Ok(LineResult::Terminal(ClaudeNext {
                            actions: Vec::new(),
                            outcome: ClaudeNextOutcome::Cancelled,
                        }));
                    }
                    push_str(&mut state.response_buffer, &text)?;
                    let buffer = clone_string(&state.response_buffer)?;
                    return Ok(LineResult::Action(ClaudeNext {
                        actions: vec![ClaudeAction::Delta(buffer)],
                        outcome: ClaudeNextOutcome::Action,
                    }));
                }
                Ok(LineResult::Skip)
            }
            "approval" => {
                let (Some(approval_id), Some(tool_name), Some(input)) =
                    (approval_id, tool_name, input)
                else {
                    return Ok(LineResult::Terminal(ClaudeNext {
                        actions: Vec::new(),
                        outcome: ClaudeNextOutcome::MalformedResponse,
                    }));
                };
                let (title, detail) = approval_title_detail(&tool_name, &input)?;
                let turn_id = {
                    let mut state = self.state.lock().map_err(|_| AgentError::State)?;
                    if state.generation != generation {
                        return Ok(LineResult::Terminal(ClaudeNext {
                            actions: Vec::new(),
                            outcome: ClaudeNextOutcome::Cancelled,
                        }));
                    }
                    let turn_id = match state.current_turn_id.as_deref() {
                        Some(value) => clone_string(value)?,
                        None => String::new(),
                    };
                    state.pending_approval = Some(PendingApproval {
                        approval_id: clone_string(&approval_id)?,
                        turn_id: clone_string(&turn_id)?,
                    });
                    turn_id
                };
                let mut actions = Vec::new();
                actions.try_reserve(2).map_err(|_| AgentError::Allocation)?;
                actions.push(ClaudeAction::Approval {
                    approval_id,
                    turn_id,
                    tool_name,
                    title,
                    detail,
                });
                actions.push(ClaudeAction::Status(WAITING_APPROVAL_STATUS.to_string()));
                Ok(LineResult::Action(ClaudeNext {
                    actions,
                    outcome: ClaudeNextOutcome::Action,
                }))
            }
            "result" => {
                let mut state = self.state.lock().map_err(|_| AgentError::State)?;
                if state.generation != generation {
                    return Ok(LineResult::Terminal(ClaudeNext {
                        actions: Vec::new(),
                        outcome: ClaudeNextOutcome::Cancelled,
                    }));
                }
                state.received_result = true;
                if let Some(final_text) = text {
                    if !final_text.is_empty() {
                        state.response_buffer = clone_string(&final_text)?;
                        return Ok(LineResult::Action(ClaudeNext {
                            actions: vec![ClaudeAction::Delta(final_text)],
                            outcome: ClaudeNextOutcome::Action,
                        }));
                    }
                }
                Ok(LineResult::Skip)
            }
            "error" => {
                let message = message.unwrap_or_else(|| DEFAULT_BRIDGE_ERROR.to_string());
                Ok(LineResult::Terminal(ClaudeNext {
                    actions: Vec::new(),
                    outcome: ClaudeNextOutcome::BridgeError(message),
                }))
            }
            _ => Ok(LineResult::Skip),
        }
    }

    /// Sends the approval answer for the currently awaited approval/turn pair.
    /// A mismatched approval ID or turn ID is a no-op and sends nothing.
    pub fn resolve_approval(
        &self,
        approval_id: &str,
        turn_id: &str,
        approved: bool,
        cancel: &CancelToken,
        sent: &mut dyn SentObserver,
    ) -> Result<ClaudeApprovalResult, AgentError> {
        checked_total_lengths(&[approval_id, turn_id])?;
        let (host, port) = {
            let state = self.state.lock().map_err(|_| AgentError::State)?;
            let Some(pending) = state.pending_approval.as_ref() else {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::NoOp,
                });
            };
            if pending.approval_id != approval_id || pending.turn_id != turn_id {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::NoOp,
                });
            }
            let Some(bridge) = state.active_bridge.as_ref() else {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::NoOp,
                });
            };
            (clone_string(&bridge.host)?, bridge.port)
        };

        let mut entries: Vec<(String, JsonValue)> = Vec::new();
        entries.try_reserve(2).map_err(|_| AgentError::Allocation)?;
        entries.push(("turn_id".to_string(), json_string(turn_id)?));
        entries.push(("approved".to_string(), JsonValue::Bool(approved)));
        let body = compact_json(&JsonValue::Object(entries))?;
        if body.len() > MAX_REQUEST_BODY_BYTES {
            return Err(AgentError::Limit("request body"));
        }
        let encoded = percent_encode_segment(approval_id)?;
        let path = join_strings(&["/v1/approvals/", &encoded])?;
        let request = build_request("POST", path, Some("application/json"), body.into_bytes())?;

        let timeout = Duration::from_secs(CLAUDE_APPROVAL_IDLE_TIMEOUT_SECS);
        let stream = match connect_http(&host, port, timeout, cancel) {
            Ok(stream) => stream,
            Err(TransportError::Cancelled) => {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::Cancelled,
                })
            }
            Err(TransportError::CannotConnect) => {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::Urlerror(ERR_CANNOT_CONNECT),
                })
            }
            Err(TransportError::TimedOut) => {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::Urlerror(ERR_TIMED_OUT),
                })
            }
            Err(error) => return Err(transport_hard(error).unwrap_or(AgentError::State)),
        };
        let parsed = parse_loopback_host(&host).map_err(|_| AgentError::InvalidArgument("host"))?;
        let authority = authority_for(parsed, port);
        let config = HttpConfig::new(timeout, MAX_CHAT_BODY_BYTES);
        let response = match http_exchange(stream, &authority, &request, &config, cancel.clone(), sent)
        {
            Ok(response) => response,
            Err(TransportError::Cancelled) => {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::Cancelled,
                })
            }
            Err(TransportError::CannotConnect) => {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::Urlerror(ERR_CANNOT_CONNECT),
                })
            }
            Err(TransportError::TimedOut) => {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::Urlerror(ERR_TIMED_OUT),
                })
            }
            Err(TransportError::ConnectionLost) => {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::Urlerror(ERR_NETWORK_CONNECTION_LOST),
                })
            }
            Err(TransportError::CannotParseResponse) => {
                return Ok(ClaudeApprovalResult {
                    actions: Vec::new(),
                    outcome: ClaudeApprovalOutcome::Urlerror(ERR_CANNOT_PARSE_RESPONSE),
                })
            }
            Err(error) => return Err(transport_hard(error).unwrap_or(AgentError::State)),
        };

        if !(200..=299).contains(&response.status) {
            let message = bridge_error_message(&response.body)
                .unwrap_or_else(|| default_bridge_error(response.status));
            return Ok(ClaudeApprovalResult {
                actions: Vec::new(),
                outcome: ClaudeApprovalOutcome::BridgeError(message),
            });
        }

        {
            let mut state = self.state.lock().map_err(|_| AgentError::State)?;
            state.pending_approval = None;
        }
        let mut actions = Vec::new();
        actions.try_reserve(2).map_err(|_| AgentError::Allocation)?;
        actions.push(ClaudeAction::ClearPendingAndNotify);
        actions.push(ClaudeAction::Status(
            if approved { APPROVED_STATUS } else { DECLINED_STATUS }.to_string(),
        ));
        Ok(ClaudeApprovalResult {
            actions,
            outcome: ClaudeApprovalOutcome::Success,
        })
    }

    /// Clears the awaited approval after a Swift-side fallback answer was
    /// delivered, without sending anything.
    pub fn note_resolved(&self, approval_id: &str, turn_id: &str) {
        if let Ok(mut state) = self.state.lock() {
            let matches = match state.pending_approval.as_ref() {
                Some(pending) => pending.approval_id == approval_id && pending.turn_id == turn_id,
                None => false,
            };
            if matches {
                state.pending_approval = None;
            }
        }
    }

    /// Mirrors `ClaudeCodeBridgeSession.disconnect()`: forget the session and
    /// configuration key, and clear a pending approval when a turn is active.
    /// Returns whether a pending approval was cleared.
    pub fn disconnect(&self) -> bool {
        if let Ok(mut state) = self.state.lock() {
            state.session_id = None;
            state.configuration_key = None;
            if state.active_turn_id.take().is_some() {
                state.pending_approval = None;
                return true;
            }
        }
        false
    }
}

enum HealthOutcome {
    Running,
    NotRunning,
    Cancelled,
}

enum TurnStreamOutcome {
    Ready(HttpLineExchange<TcpStream>),
    Outcome(ClaudeOpenOutcome),
}

enum LineResult {
    Skip,
    Action(ClaudeNext),
    Terminal(ClaudeNext),
}
