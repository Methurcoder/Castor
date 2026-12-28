//! C ABI for the phase 5 Claude Code bridge (C-3 `claudeBridge`).
//!
//! All protocol decisions (event parsing, session/turn/pending-approval
//! state, request serialization, approval ID/turn ID matching) happen in
//! `castor-conversation::claude_bridge`; this layer checks pointers and
//! sizes, runs each call under `castor_ffi!` (panic-safe), and encodes the
//! actions/outcomes as little-endian blobs for the Swift wrapper.
//!
//! Status codes: 0 OK, 1 invalid argument, 2 invalid state, 3 internal
//! (Rust failure), 5 limit (Rust failure). Protocol and network outcomes are
//! inside the OK blobs so the wrapper can apply the before/after-send
//! fallback rules. `out_sent` is set to 1 as soon as the first request byte
//! is written, even if a later failure or panic occurs.

use std::sync::atomic::{AtomicBool, Ordering};

use castor_conversation::agent::AgentError;
use castor_conversation::claude_bridge::{
    ClaudeAction, ClaudeApprovalOutcome, ClaudeApprovalResult, ClaudeNext, ClaudeNextOutcome,
    ClaudeOpen, ClaudeOpenOutcome, ClaudeSession,
};
use castor_conversation::limits::MAX_INPUT_BYTES;

use crate::conversation_agent::{
    agent_status, input_text, push_u32, write_blob, Blob, RawSent,
};
use crate::conversation_net::CastorConversationNetCancel;
use crate::{FfiHandle, CASTOR_INVALID_ARGUMENT, CASTOR_OK};

fn encode_claude_actions(blob: &mut Blob, actions: &[ClaudeAction]) -> Result<(), AgentError> {
    blob.u32(push_u32(actions.len())?)?;
    for action in actions {
        match action {
            ClaudeAction::Status(text) => {
                blob.u8(0)?;
                blob.text(text)?;
            }
            ClaudeAction::Delta(text) => {
                blob.u8(1)?;
                blob.text(text)?;
            }
            ClaudeAction::Approval {
                approval_id,
                turn_id,
                tool_name,
                title,
                detail,
            } => {
                blob.u8(2)?;
                blob.text(approval_id)?;
                blob.text(turn_id)?;
                blob.text(tool_name)?;
                blob.text(title)?;
                blob.text(detail)?;
            }
            ClaudeAction::ClearPendingAndNotify => blob.u8(3)?,
        }
    }
    Ok(())
}

fn encode_claude_open(open: &ClaudeOpen) -> Result<Vec<u8>, AgentError> {
    let mut blob = Blob::new(b"CLTO")?;
    let code: u32 = match &open.outcome {
        ClaudeOpenOutcome::StreamReady => 0,
        ClaudeOpenOutcome::BridgeNotRunning => 1,
        ClaudeOpenOutcome::BridgeError(_) => 2,
        ClaudeOpenOutcome::MalformedResponse => 3,
        ClaudeOpenOutcome::Urlerror(_) => 4,
        ClaudeOpenOutcome::Disconnected(_) => 5,
        ClaudeOpenOutcome::Cancelled => 6,
    };
    blob.u32(code)?;
    blob.u64(open.generation)?;
    match &open.outcome {
        ClaudeOpenOutcome::BridgeError(message) | ClaudeOpenOutcome::Disconnected(message) => {
            blob.text(message)?;
        }
        ClaudeOpenOutcome::Urlerror(code) => blob.i64(*code)?,
        _ => {}
    }
    encode_claude_actions(&mut blob, &open.actions)?;
    Ok(blob.bytes)
}

fn encode_claude_next(next: &ClaudeNext) -> Result<Vec<u8>, AgentError> {
    let mut blob = Blob::new(b"CLNX")?;
    match &next.outcome {
        ClaudeNextOutcome::Action => blob.u32(0)?,
        ClaudeNextOutcome::Completed(text) => {
            blob.u32(1)?;
            blob.text(text)?;
        }
        ClaudeNextOutcome::Disconnected(message) => {
            blob.u32(2)?;
            blob.text(message)?;
        }
        ClaudeNextOutcome::BridgeError(message) => {
            blob.u32(3)?;
            blob.text(message)?;
        }
        ClaudeNextOutcome::MalformedResponse => blob.u32(4)?,
        ClaudeNextOutcome::Urlerror(code) => {
            blob.u32(5)?;
            blob.i64(*code)?;
        }
        ClaudeNextOutcome::Cancelled => blob.u32(6)?,
    }
    encode_claude_actions(&mut blob, &next.actions)?;
    Ok(blob.bytes)
}

fn encode_claude_approval(result: &ClaudeApprovalResult) -> Result<Vec<u8>, AgentError> {
    let mut blob = Blob::new(b"CLAP")?;
    match &result.outcome {
        ClaudeApprovalOutcome::NoOp => blob.u32(0)?,
        ClaudeApprovalOutcome::Success => blob.u32(1)?,
        ClaudeApprovalOutcome::BridgeError(message) => {
            blob.u32(2)?;
            blob.text(message)?;
        }
        ClaudeApprovalOutcome::MalformedResponse => blob.u32(3)?,
        ClaudeApprovalOutcome::Urlerror(code) => {
            blob.u32(4)?;
            blob.i64(*code)?;
        }
        ClaudeApprovalOutcome::Cancelled => blob.u32(5)?,
    }
    encode_claude_actions(&mut blob, &result.actions)?;
    Ok(blob.bytes)
}

/// Reusable Claude bridge session state (session/config/pending/active turn).
pub struct CastorConversationClaude {
    poisoned: AtomicBool,
    session: ClaudeSession,
}

impl FfiHandle for CastorConversationClaude {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

crate::castor_ffi! {
    /// Creates a Claude bridge session state handle.
    fn castor_conversation_claude_create() -> *mut CastorConversationClaude {
        Box::into_raw(Box::new(CastorConversationClaude {
            poisoned: AtomicBool::new(false),
            session: ClaudeSession::new(),
        }))
    }
}

crate::castor_ffi! {
    /// Frees a Claude bridge handle, including a poisoned one.
    fn castor_conversation_claude_free(handle: *mut CastorConversationClaude) -> () {
        if handle.is_null() {
            return;
        }
        // SAFETY: caller passes a pointer from _create exactly once.
        unsafe {
            drop(Box::from_raw(handle));
        }
    }
}

crate::castor_ffi! {
    /// Starts a turn: resets per-turn state, checks `/health`, opens the
    /// `/v1/turn` line stream and returns a `CLTO` version 1 blob:
    /// u32 outcome (0 streamReady, 1 bridgeNotRunning, 2 bridgeError,
    /// 3 malformedResponse, 4 urlerror, 5 disconnected, 6 cancelled),
    /// u64 generation, outcome payload (bridgeError/disconnected: u32 len +
    /// UTF-8 message; urlerror: i64 code), u32 action_count + actions.
    #[allow(clippy::too_many_arguments)]
    fn castor_conversation_claude_turn_open(
        handle: *mut CastorConversationClaude,
        cancel: *mut CastorConversationNetCancel,
        host: *const u8,
        host_len: usize,
        port: u16,
        base_url: *const u8,
        base_url_len: usize,
        turn_id: *const u8,
        turn_id_len: usize,
        prompt: *const u8,
        prompt_len: usize,
        workspace: *const u8,
        workspace_len: usize,
        personality: *const u8,
        personality_len: usize,
        out_sent: *mut u8,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null()
            || cancel.is_null()
            || out_sent.is_null()
            || out_blob.is_null()
            || out_length.is_null()
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        // SAFETY: pointers checked non-null above.
        unsafe {
            *out_sent = 0;
        }
        let host = match unsafe { input_text(host, host_len, 256) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let base_url = match unsafe { input_text(base_url, base_url_len, 8192) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let turn_id = match unsafe { input_text(turn_id, turn_id_len, 256) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let prompt = match unsafe { input_text(prompt, prompt_len, MAX_INPUT_BYTES) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let workspace = match unsafe { input_text(workspace, workspace_len, MAX_INPUT_BYTES) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let personality =
            match unsafe { input_text(personality, personality_len, MAX_INPUT_BYTES) } {
                Ok(value) => value,
                Err(status) => return status,
            };
        // SAFETY: live handle and cancellation token supplied by the caller.
        let (session, token) = unsafe { (&(*handle).session, (*cancel).token()) };
        let mut sent = RawSent(out_sent);
        match session.open_turn(
            host,
            port,
            base_url,
            turn_id,
            prompt,
            workspace,
            personality,
            &token,
            &mut sent,
        ) {
            Ok(open) => match encode_claude_open(&open) {
                Ok(blob) => write_blob(blob, out_blob, out_length),
                Err(error) => agent_status(error),
            },
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Reads the next turn action. Returns a `CLNX` version 1 blob:
    /// u32 outcome (0 action, 1 completed, 2 disconnected, 3 bridgeError,
    /// 4 malformedResponse, 5 urlerror, 6 cancelled), outcome payload
    /// (completed/disconnected/bridgeError: u32 len + UTF-8 text; urlerror:
    /// i64 code), u32 action_count + actions. Unreadable lines are skipped.
    #[allow(clippy::too_many_arguments)]
    fn castor_conversation_claude_turn_next(
        handle: *mut CastorConversationClaude,
        generation: u64,
        cancel: *mut CastorConversationNetCancel,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null()
            || cancel.is_null()
            || out_blob.is_null()
            || out_length.is_null()
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        // SAFETY: live handle and cancellation token supplied by the caller.
        let (session, token) = unsafe { (&(*handle).session, (*cancel).token()) };
        match session.next_action(generation, &token) {
            Ok(next) => match encode_claude_next(&next) {
                Ok(blob) => write_blob(blob, out_blob, out_length),
                Err(error) => agent_status(error),
            },
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Answers the currently awaited approval. A mismatched approval or turn
    /// ID returns outcome NoOp and sends nothing. Returns a `CLAP` version 1
    /// blob: u32 outcome (0 noOp, 1 success, 2 bridgeError, 3 malformed,
    /// 4 urlerror, 5 cancelled), optional payload, u32 action_count + actions.
    #[allow(clippy::too_many_arguments)]
    fn castor_conversation_claude_resolve_approval(
        handle: *mut CastorConversationClaude,
        cancel: *mut CastorConversationNetCancel,
        approval_id: *const u8,
        approval_id_len: usize,
        turn_id: *const u8,
        turn_id_len: usize,
        approved: u8,
        out_sent: *mut u8,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null()
            || cancel.is_null()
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
        let approval_id = match unsafe { input_text(approval_id, approval_id_len, 1024) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let turn_id = match unsafe { input_text(turn_id, turn_id_len, 256) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        // SAFETY: live handle and cancellation token supplied by the caller.
        let (session, token) = unsafe { (&(*handle).session, (*cancel).token()) };
        let mut sent = RawSent(out_sent);
        match session.resolve_approval(approval_id, turn_id, approved != 0, &token, &mut sent) {
            Ok(result) => match encode_claude_approval(&result) {
                Ok(blob) => write_blob(blob, out_blob, out_length),
                Err(error) => agent_status(error),
            },
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Clears the awaited approval after a Swift-side fallback answer was sent.
    fn castor_conversation_claude_note_resolved(
        handle: *mut CastorConversationClaude,
        approval_id: *const u8,
        approval_id_len: usize,
        turn_id: *const u8,
        turn_id_len: usize,
    ) handle(handle) -> i32 {
        if handle.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let approval_id = match unsafe { input_text(approval_id, approval_id_len, 1024) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let turn_id = match unsafe { input_text(turn_id, turn_id_len, 256) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        // SAFETY: handle checked non-null.
        unsafe { (*handle).session.note_resolved(approval_id, turn_id) };
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Mirrors `ClaudeCodeBridgeSession.disconnect()` for the session state:
    /// forgets session/configuration and clears an active turn's pending
    /// approval. Returns 1 in `out_cleared` when an active turn existed.
    fn castor_conversation_claude_disconnect(
        handle: *mut CastorConversationClaude,
        out_cleared: *mut u8,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_cleared.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        // SAFETY: handle checked non-null.
        let cleared = unsafe { (*handle).session.disconnect() };
        // SAFETY: pointer checked non-null.
        unsafe {
            *out_cleared = if cleared { 1 } else { 0 };
        }
        CASTOR_OK
    }
}
