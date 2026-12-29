//! C ABI for the phase 5 Codex app-server bridge (C-4 `codexServer`).
//!
//! All protocol decisions (request ids, turn generations, 64-entry stale turn
//! list, notification filtering, approval matching, unknown-request -32601
//! replies, generated image decoding) and the loopback WebSocket transport
//! live in `castor-conversation::codex_server`; this layer checks pointers
//! and sizes, runs each call under `castor_ffi!` (panic-safe), and encodes
//! the actions/outcomes as little-endian blobs for the Swift wrapper.

use std::sync::atomic::{AtomicBool, Ordering};

use castor_conversation::agent::{compact_json, AgentError};
use castor_conversation::codex_server::{
    CodexAction, CodexConnectOutcome, CodexHost, CodexInterruptOutcome, CodexReadOutcome,
    CodexResolveOutcome, CodexSendOutcome,
};
use castor_conversation::net::MAX_REQUEST_BODY_BYTES;

use crate::conversation_agent::{
    agent_status, input_bytes, input_text, push_u32, write_blob, Blob, RawSent,
};
use crate::{FfiHandle, CASTOR_INVALID_ARGUMENT, CASTOR_OK};

fn encode_codex_actions(blob: &mut Blob, actions: &[CodexAction]) -> Result<(), AgentError> {
    blob.u32(push_u32(actions.len())?)?;
    for action in actions {
        match action {
            CodexAction::Status(text) => {
                blob.u8(0)?;
                blob.text(text)?;
            }
            CodexAction::Delta(text) => {
                blob.u8(1)?;
                blob.text(text)?;
            }
            CodexAction::Approval {
                request_id,
                kind,
                title,
                detail,
                permissions,
            } => {
                blob.u8(2)?;
                let id_json = compact_json(request_id)?;
                blob.text(&id_json)?;
                blob.u8(*kind)?;
                blob.text(title)?;
                blob.text(detail)?;
                match permissions {
                    Some(value) => {
                        let permissions_json = compact_json(value)?;
                        blob.u8(1)?;
                        blob.text(&permissions_json)?;
                    }
                    None => blob.u8(0)?,
                }
            }
            CodexAction::ClearPendingAndNotify => blob.u8(3)?,
            CodexAction::TurnFinished { kind, message } => {
                blob.u8(4)?;
                blob.u8(*kind)?;
                blob.text(message)?;
            }
        }
    }
    Ok(())
}

/// Codex app-server session state and connection handle.
pub struct CastorConversationCodex {
    poisoned: AtomicBool,
    host: CodexHost,
}

impl FfiHandle for CastorConversationCodex {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

crate::castor_ffi! {
    /// Debug/test hook: shortens the WebSocket writer idle timeout (ms).
    fn castor_conversation_codex_set_write_timeout_ms(timeout_ms: u32) -> i32 {
        if timeout_ms == 0 || timeout_ms > 600_000 {
            return CASTOR_INVALID_ARGUMENT;
        }
        castor_conversation::websocket::set_writer_timeout(std::time::Duration::from_millis(
            timeout_ms as u64,
        ));
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Creates a Codex app-server session handle.
    fn castor_conversation_codex_create() -> *mut CastorConversationCodex {
        Box::into_raw(Box::new(CastorConversationCodex {
            poisoned: AtomicBool::new(false),
            host: CodexHost::new(),
        }))
    }
}

crate::castor_ffi! {
    /// Frees a Codex session handle, including a poisoned one.
    fn castor_conversation_codex_free(handle: *mut CastorConversationCodex) -> () {
        if handle.is_null() {
            return;
        }
        // SAFETY: caller passes a pointer from _create exactly once.
        unsafe {
            let handle = Box::from_raw(handle);
            let _ = handle.host.close();
        }
    }
}

crate::castor_ffi! {
    /// Connects: `/readyz` probe, WebSocket handshake (loopback only, accept
    /// and extension checks), `initialize` request/response and `initialized`.
    /// Returns a `CDXC` version 1 blob: u32 outcome (0 ready, 1 already
    /// connected, 2 serverNotRunning, 3 server(message), 4 malformed,
    /// 5 cancelled), u64 generation, optional server message, u32 action
    /// count + actions.
    #[allow(clippy::too_many_arguments)]
    fn castor_conversation_codex_connect(
        handle: *mut CastorConversationCodex,
        host: *const u8,
        host_len: usize,
        port: u16,
        path: *const u8,
        path_len: usize,
        key: *const u8,
        key_len: usize,
        out_sent: *mut u8,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null()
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
        let host_name = match unsafe { input_text(host, host_len, 256) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let path = match unsafe { input_text(path, path_len, 8192) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let key = match unsafe { input_text(key, key_len, 16384) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        // SAFETY: handle checked non-null.
        let codex = unsafe { &(*handle).host };
        let mut sent = RawSent(out_sent);
        match codex.connect(host_name, port, path, key, &mut sent) {
            Ok(result) => {
                let mut blob = match Blob::new(b"CDXC") {
                    Ok(blob) => blob,
                    Err(error) => return agent_status(error),
                };
                let encoded = (|| -> Result<(), AgentError> {
                    match &result.outcome {
                        CodexConnectOutcome::Ready(generation) => {
                            blob.u32(0)?;
                            blob.u64(*generation)?;
                        }
                        CodexConnectOutcome::AlreadyConnected => {
                            blob.u32(1)?;
                            blob.u64(0)?;
                        }
                        CodexConnectOutcome::ServerNotRunning => {
                            blob.u32(2)?;
                            blob.u64(0)?;
                        }
                        CodexConnectOutcome::Server(message) => {
                            blob.u32(3)?;
                            blob.u64(0)?;
                            blob.text(message)?;
                        }
                        CodexConnectOutcome::MalformedResponse => {
                            blob.u32(4)?;
                            blob.u64(0)?;
                        }
                        CodexConnectOutcome::Cancelled => {
                            blob.u32(5)?;
                            blob.u64(0)?;
                        }
                    }
                    encode_codex_actions(&mut blob, &result.actions)
                })();
                match encoded {
                    Ok(()) => write_blob(blob.bytes, out_blob, out_length),
                    Err(error) => agent_status(error),
                }
            }
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Reserves the next request id (1, 2, ...). Returns 0 on failure.
    fn castor_conversation_codex_next_request_id(
        handle: *mut CastorConversationCodex,
    ) handle(handle) -> i64 {
        if handle.is_null() {
            return 0;
        }
        // SAFETY: handle checked non-null.
        unsafe { (*handle).host.next_request_id().unwrap_or(0) }
    }
}

crate::castor_ffi! {
    /// Sends one request envelope `{id, method, params}` built in Rust from
    /// the params JSON object. Returns a `CDXS` version 1 blob: u32 outcome
    /// (0 sent, 1 notConnected, 2 disconnected), optional message. `out_sent`
    /// records the first written byte.
    #[allow(clippy::too_many_arguments)]
    fn castor_conversation_codex_send_request(
        handle: *mut CastorConversationCodex,
        id: i64,
        method: *const u8,
        method_len: usize,
        params_json: *const u8,
        params_json_len: usize,
        out_sent: *mut u8,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null()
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
        let method = match unsafe { input_text(method, method_len, 256) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let params = match unsafe {
            input_bytes(params_json, params_json_len, MAX_REQUEST_BODY_BYTES)
        } {
            Ok(value) => value,
            Err(status) => return status,
        };
        // SAFETY: handle checked non-null.
        let codex = unsafe { &(*handle).host };
        let mut sent = RawSent(out_sent);
        match codex.send_request(id, method, params, &mut sent) {
            Ok(outcome) => {
                let mut blob = match Blob::new(b"CDXS") {
                    Ok(blob) => blob,
                    Err(error) => return agent_status(error),
                };
                let encoded = (|| -> Result<(), AgentError> {
                    match outcome {
                        CodexSendOutcome::Sent => blob.u32(0)?,
                        CodexSendOutcome::NotConnected => blob.u32(1)?,
                        CodexSendOutcome::Disconnected(message) => {
                            blob.u32(2)?;
                            blob.text(&message)?;
                        }
                    }
                    Ok(())
                })();
                match encoded {
                    Ok(()) => write_blob(blob.bytes, out_blob, out_length),
                    Err(error) => agent_status(error),
                }
            }
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Blocks until the next processed WebSocket event for `generation`.
    /// Returns a `CDXR` version 1 blob: u32 outcome (0 actions, 1 response
    /// envelope, 2 closed, 3 cancelled, 4 stale); for closed: u8 armed +
    /// u32 len + reason; for actions: u32 count + actions; for response:
    /// u32 len + UTF-8 JSON bytes.
    fn castor_conversation_codex_receive_next(
        handle: *mut CastorConversationCodex,
        generation: u64,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        // SAFETY: handle checked non-null.
        let codex = unsafe { &(*handle).host };
        match codex.receive_next(generation) {
            Ok(outcome) => {
                let mut blob = match Blob::new(b"CDXR") {
                    Ok(blob) => blob,
                    Err(error) => return agent_status(error),
                };
                let encoded = (|| -> Result<(), AgentError> {
                    match outcome {
                        CodexReadOutcome::Actions(actions) => {
                            blob.u32(0)?;
                            encode_codex_actions(&mut blob, &actions)?;
                        }
                        CodexReadOutcome::Response(bytes) => {
                            blob.u32(1)?;
                            let text = String::from_utf8(bytes)
                                .map_err(|_| AgentError::InvalidArgument("response utf8"))?;
                            blob.text(&text)?;
                        }
                        CodexReadOutcome::Closed { armed, reason } => {
                            blob.u32(2)?;
                            blob.u8(if armed { 1 } else { 0 })?;
                            blob.text(&reason)?;
                        }
                        CodexReadOutcome::Cancelled => blob.u32(3)?,
                        CodexReadOutcome::Stale => blob.u32(4)?,
                    }
                    Ok(())
                })();
                match encoded {
                    Ok(()) => write_blob(blob.bytes, out_blob, out_length),
                    Err(error) => agent_status(error),
                }
            }
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Answers the currently awaited approval. A mismatched request ID sends
    /// nothing and returns NoOp. Blob `CDXA` version 1: u32 outcome
    /// (0 noOp, 1 success, 2 notConnected, 3 disconnected, 4 cancelled),
    /// optional message, u32 action_count + actions.
    #[allow(clippy::too_many_arguments)]
    fn castor_conversation_codex_resolve_approval(
        handle: *mut CastorConversationCodex,
        request_id_json: *const u8,
        request_id_json_len: usize,
        approved: u8,
        out_sent: *mut u8,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null()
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
        let id_json = match unsafe { input_bytes(request_id_json, request_id_json_len, 65536) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        // SAFETY: handle checked non-null.
        let codex = unsafe { &(*handle).host };
        let mut sent = RawSent(out_sent);
        match codex.resolve_approval(id_json, approved != 0, &mut sent) {
            Ok(result) => {
                let mut blob = match Blob::new(b"CDXA") {
                    Ok(blob) => blob,
                    Err(error) => return agent_status(error),
                };
                let encoded = (|| -> Result<(), AgentError> {
                    match &result.outcome {
                        CodexResolveOutcome::NoOp => blob.u32(0)?,
                        CodexResolveOutcome::Success => blob.u32(1)?,
                        CodexResolveOutcome::NotConnected => blob.u32(2)?,
                        CodexResolveOutcome::Disconnected(message) => {
                            blob.u32(3)?;
                            blob.text(message)?;
                        }
                        CodexResolveOutcome::Cancelled => blob.u32(4)?,
                    }
                    encode_codex_actions(&mut blob, &result.actions)
                })();
                match encoded {
                    Ok(()) => write_blob(blob.bytes, out_blob, out_length),
                    Err(error) => agent_status(error),
                }
            }
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Starts a turn generation and resets per-turn buffers. Returns the new
    /// generation (>0), or 0 on a Rust failure.
    fn castor_conversation_codex_begin_turn(
        handle: *mut CastorConversationCodex,
        requires_image_generation: u8,
    ) handle(handle) -> i64 {
        if handle.is_null() {
            return 0;
        }
        // SAFETY: handle checked non-null.
        unsafe { (*handle).host.begin_turn(requires_image_generation != 0).unwrap_or(0) }
    }
}

crate::castor_ffi! {
    /// Marks that Swift installed its turn continuation for `generation`.
    fn castor_conversation_codex_arm_turn(
        handle: *mut CastorConversationCodex,
        generation: i64,
        out_armed: *mut u8,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_armed.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        // SAFETY: pointer checked non-null.
        unsafe {
            *out_armed = 0;
        }
        // SAFETY: handle checked non-null.
        let codex = unsafe { &(*handle).host };
        match codex.arm_turn(generation) {
            Ok(armed) => {
                // SAFETY: pointer checked non-null.
                unsafe {
                    *out_armed = if armed { 1 } else { 0 };
                }
                CASTOR_OK
            }
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Applies the `activateTurn` rule after a `turn/start` response; a
    /// cancelled/stale generation retires the turn and sends turn/interrupt.
    #[allow(clippy::too_many_arguments)]
    fn castor_conversation_codex_activate_turn(
        handle: *mut CastorConversationCodex,
        generation: i64,
        has_turn_id: u8,
        turn_id: *const u8,
        turn_id_len: usize,
        thread_id: *const u8,
        thread_id_len: usize,
    ) handle(handle) -> i32 {
        if handle.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let turn_id = if has_turn_id != 0 {
            match unsafe { input_text(turn_id, turn_id_len, 1024) } {
                Ok(value) => Some(value),
                Err(status) => return status,
            }
        } else {
            None
        };
        let thread_id = match unsafe { input_text(thread_id, thread_id_len, 1024) } {
            Ok(value) => value,
            Err(status) => return status,
        };
        // SAFETY: handle checked non-null.
        let codex = unsafe { &(*handle).host };
        match codex.activate_turn(generation, turn_id, thread_id) {
            Ok(()) => CASTOR_OK,
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// `failTurnStart`: returns blob `CDXF` version 1 with u32 outcome
    /// (0 no-op, 1 finished).
    fn castor_conversation_codex_fail_turn_start(
        handle: *mut CastorConversationCodex,
        generation: i64,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        // SAFETY: handle checked non-null.
        let codex = unsafe { &(*handle).host };
        match codex.fail_turn_start(generation) {
            Ok(finished) => {
                let mut blob = match Blob::new(b"CDXF") {
                    Ok(blob) => blob,
                    Err(error) => return agent_status(error),
                };
                match blob.u32(if finished { 1 } else { 0 }) {
                    Ok(()) => write_blob(blob.bytes, out_blob, out_length),
                    Err(error) => agent_status(error),
                }
            }
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Cancels the active turn generation: answers an outstanding approval
    /// with the cancel result and sends turn/interrupt when known. Returns
    /// blob `CDXI` version 1 with u32 outcome (0 no-op, 1 interrupted).
    fn castor_conversation_codex_interrupt(
        handle: *mut CastorConversationCodex,
        generation: i64,
        thread_id: *const u8,
        thread_id_len: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let thread_id = if thread_id_len == 0 {
            None
        } else {
            match unsafe { input_text(thread_id, thread_id_len, 1024) } {
                Ok(value) => Some(value),
                Err(status) => return status,
            }
        };
        // SAFETY: handle checked non-null.
        let codex = unsafe { &(*handle).host };
        match codex.interrupt(generation, thread_id) {
            Ok(outcome) => {
                let mut blob = match Blob::new(b"CDXI") {
                    Ok(blob) => blob,
                    Err(error) => return agent_status(error),
                };
                let value = match outcome {
                    CodexInterruptOutcome::NoOp => 0u32,
                    CodexInterruptOutcome::Interrupted => 1u32,
                };
                match blob.u32(value) {
                    Ok(()) => write_blob(blob.bytes, out_blob, out_length),
                    Err(error) => agent_status(error),
                }
            }
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Copies the last decoded generated image (PNG/JPEG bytes), if any.
    /// Writes a null blob and length 0 when no image was decoded.
    fn castor_conversation_codex_generated_image(
        handle: *mut CastorConversationCodex,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        // SAFETY: pointers checked non-null.
        unsafe {
            *out_blob = std::ptr::null_mut();
            *out_length = 0;
        }
        // SAFETY: handle checked non-null.
        let codex = unsafe { &(*handle).host };
        match codex.generated_image() {
            Ok(Some(bytes)) => write_blob(bytes, out_blob, out_length),
            Ok(None) => CASTOR_OK,
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Closes the connection and resets connected state. If an armed turn
    /// existed it is retired and its pending approval cleared; `out_armed`
    /// reports that so the wrapper can mirror `failPendingWork`/`finishTurn`.
    fn castor_conversation_codex_close(
        handle: *mut CastorConversationCodex,
        out_armed: *mut u8,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_armed.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        // SAFETY: pointer checked non-null.
        unsafe {
            *out_armed = 0;
        }
        // SAFETY: handle checked non-null.
        let codex = unsafe { &(*handle).host };
        match codex.close() {
            Ok(armed) => {
                // SAFETY: pointer checked non-null.
                unsafe {
                    *out_armed = if armed { 1 } else { 0 };
                }
                CASTOR_OK
            }
            Err(error) => agent_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Cancels the in-flight connect or receive read (task cancellation).
    fn castor_conversation_codex_cancel(
        handle: *mut CastorConversationCodex,
    ) handle(handle) -> () {
        if handle.is_null() {
            return;
        }
        // SAFETY: handle checked non-null.
        let _ = unsafe { (*handle).host.cancel() };
    }
}
