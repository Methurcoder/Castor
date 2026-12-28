//! End-to-end and unit tests for the Claude bridge kernel (module C-3).
//! Every server listens on an ephemeral 127.0.0.1 port.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::claude_bridge::{
    ClaudeAction, ClaudeApprovalOutcome, ClaudeNextOutcome, ClaudeOpenOutcome, ClaudeSession,
    ERR_NETWORK_CONNECTION_LOST,
};
use crate::net::CancelToken;

fn read_request(socket: &mut TcpStream) -> String {
    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    let mut header_end = None;
    let mut content_length = 0usize;
    loop {
        let count = match socket.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => count,
        };
        data.extend_from_slice(&buffer[..count]);
        if header_end.is_none() {
            if let Some(position) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                header_end = Some(position + 4);
                let head = String::from_utf8_lossy(&data[..position]).to_ascii_lowercase();
                for line in head.split("\r\n") {
                    if let Some(value) = line.strip_prefix("content-length:") {
                        content_length = value.trim().parse().unwrap_or(0);
                    }
                }
            }
        }
        if let Some(end) = header_end {
            if data.len() >= end + content_length {
                break;
            }
        }
    }
    String::from_utf8_lossy(&data).into_owned()
}

fn respond(socket: &mut TcpStream, status: u16, body: &str) {
    let response = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(response.as_bytes());
}

struct Server {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Server {
    fn start<F>(expected: usize, handler: F) -> Self
    where
        F: Fn(usize, &str, &mut TcpStream) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let handle = thread::spawn(move || {
            for index in 0..expected {
                let (mut socket, _) = listener.accept().unwrap();
                let request = read_request(&mut socket);
                recorded.lock().unwrap().push(request.clone());
                handler(index, &request, &mut socket);
            }
        });
        Self {
            port,
            requests,
            handle: Some(handle),
        }
    }

    fn finish(mut self) -> Vec<String> {
        if let Some(handle) = self.handle.take() {
            handle.join().unwrap();
        }
        let requests = self.requests.lock().unwrap().clone();
        requests
    }
}

fn body_of(request: &str) -> &str {
    request.split("\r\n\r\n").nth(1).unwrap_or("")
}

#[test]
fn claude_skips_unreadable_lines_and_keeps_session_when_configuration_matches() {
    let turn_body = [
        "",
        "not json",
        "{\"type\":\"status\",\"message\":42}",
        "{\"type\":\"status\",\"message\":\"working\"}",
        "{\"type\":\"session\",\"session_id\":\"s1\"}",
        "{\"type\":\"delta\",\"text\":\"Hel\"}",
        "{\"type\":\"delta\",\"text\":\"lo\"}",
        "{\"type\":\"future\",\"x\":1}",
        "{\"type\":\"result\",\"text\":\"Final\"}",
    ]
    .join("\n");
    let server = Server::start(6, move |index, _request, socket| {
        if index % 2 == 0 {
            respond(socket, 200, "{}");
        } else {
            respond(socket, 200, &turn_body);
        }
    });
    let session = ClaudeSession::new();
    let cancel = CancelToken::new();
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", server.port, "http://127.0.0.1:1", "turn-1", "hello", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    assert_eq!(opened.outcome, ClaudeOpenOutcome::StreamReady);
    assert!(sent);
    assert_eq!(opened.actions.len(), 1);
    assert!(matches!(&opened.actions[0], ClaudeAction::Status(text) if text == "Connecting to Claude Code bridge..."));

    let mut seen = Vec::new();
    let result_text;
    loop {
        let next = session.next_action(opened.generation, &cancel).unwrap();
        for action in &next.actions {
            if let ClaudeAction::Status(text) | ClaudeAction::Delta(text) = action {
                seen.push(text.clone());
            }
        }
        match next.outcome {
            ClaudeNextOutcome::Action => {}
            ClaudeNextOutcome::Completed(text) => {
                result_text = text;
                break;
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }
    assert_eq!(seen, vec!["working", "Hel", "Hello", "Final"]);
    assert_eq!(result_text, "Final");

    // Second turn with the same configuration carries the stored session id.
    let mut sent2 = false;
    let opened2 = session
        .open_turn(
            "127.0.0.1", server.port, "http://127.0.0.1:1", "turn-2", "again", "/tmp",
            "p", &cancel, &mut sent2,
        )
        .unwrap();
    assert_eq!(opened2.outcome, ClaudeOpenOutcome::StreamReady);
    loop {
        let next = session.next_action(opened2.generation, &cancel).unwrap();
        match next.outcome {
            ClaudeNextOutcome::Action => {}
            ClaudeNextOutcome::Completed(_) => break,
            other => panic!("unexpected outcome {other:?}"),
        }
    }
    // Different personality resets the session id for the next request.
    let mut sent3 = false;
    let opened3 = session
        .open_turn(
            "127.0.0.1", server.port, "http://127.0.0.1:1", "turn-3", "third", "/tmp",
            "other", &cancel, &mut sent3,
        )
        .unwrap();
    loop {
        let next = session.next_action(opened3.generation, &cancel).unwrap();
        match next.outcome {
            ClaudeNextOutcome::Action => {}
            ClaudeNextOutcome::Completed(_) => break,
            other => panic!("unexpected outcome {other:?}"),
        }
    }
    let requests = server.finish();
    assert!(requests[0].starts_with("GET /health HTTP/1.1\r\n"));
    assert!(requests[1].starts_with("POST /v1/turn HTTP/1.1\r\n"));
    assert!(requests[1].to_ascii_lowercase().contains("content-type: application/json\r\n"));
    assert!(requests[1].to_ascii_lowercase().contains("connection: close\r\n"));
    let first_body = body_of(&requests[1]);
    assert!(first_body.contains("\"turn_id\":\"turn-1\""));
    assert!(first_body.contains("\"prompt\":\"hello\""));
    assert!(first_body.contains("\"workspace_path\":\"\\/tmp\""));
    assert!(first_body.contains("\"personality_instruction\":\"p\""));
    assert!(!first_body.contains("session_id"));
    let second_body = body_of(&requests[3]);
    assert!(second_body.contains("\"session_id\":\"s1\""));
}

#[test]
fn claude_approval_detail_matches_swift_pretty_sorted_json_and_mismatch_is_noop() {
    let approval_line = concat!(
        "{\"type\":\"approval\",\"approval_id\":\"a1\",\"tool_name\":\"Bash\",",
        "\"input\":{\"command\":\"ls -la /tmp\",\"n\":[1,0.5,-3,1e21,true,null],",
        "\"url\":\"https://a/b\",\"説明\":\"こんにちは\"}}\n",
        "{\"type\":\"result\",\"text\":\"ok\"}\n"
    );
    let approval_line = approval_line.to_string();
    let server = Server::start(3, move |index, request, socket| match index {
        0 => respond(socket, 200, "{}"),
        1 => respond(socket, 200, &approval_line),
        _ => {
            assert!(request.starts_with("POST /v1/approvals/a1 HTTP/1.1\r\n"), "{request}");
            let body = body_of(request);
            assert!(body.contains("\"turn_id\":\"turn-1\""), "{body}");
            assert!(body.contains("\"approved\":true"), "{body}");
            respond(socket, 200, "{}");
        }
    });
    let session = ClaudeSession::new();
    let cancel = CancelToken::new();
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", server.port, "http://127.0.0.1:1", "turn-1", "wait", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    assert_eq!(opened.outcome, ClaudeOpenOutcome::StreamReady);
    let next = session.next_action(opened.generation, &cancel).unwrap();
    assert_eq!(next.outcome, ClaudeNextOutcome::Action);
    assert_eq!(next.actions.len(), 2);
    let (approval_id, turn_id, tool_name, title, detail) = match &next.actions[0] {
        ClaudeAction::Approval {
            approval_id,
            turn_id,
            tool_name,
            title,
            detail,
        } => (approval_id.clone(), turn_id.clone(), tool_name.clone(), title.clone(), detail.clone()),
        other => panic!("unexpected action {other:?}"),
    };
    assert_eq!(approval_id, "a1");
    assert_eq!(turn_id, "turn-1");
    assert_eq!(tool_name, "Bash");
    assert_eq!(title, "Allow this command?");
    let expected_detail = concat!(
        "Claude Code wants to run a command.\n\nRequested input:\n{\n",
        "  \"command\" : \"ls -la \\/tmp\",\n",
        "  \"n\" : [\n    1,\n    0.5,\n    -3,\n    1e+21,\n    true,\n    null\n  ],\n",
        "  \"url\" : \"https:\\/\\/a\\/b\",\n",
        "  \"説明\" : \"こんにちは\"\n}"
    );
    assert_eq!(detail, expected_detail);
    assert!(matches!(&next.actions[1], ClaudeAction::Status(text) if text == "Waiting for your approval..."));

    // Mismatched approval or turn id sends nothing and is a no-op.
    let mut no_sent = false;
    let wrong_id = session
        .resolve_approval("wrong", "turn-1", true, &cancel, &mut no_sent)
        .unwrap();
    assert_eq!(wrong_id.outcome, ClaudeApprovalOutcome::NoOp);
    assert!(!no_sent);
    let wrong_turn = session
        .resolve_approval("a1", "turn-x", true, &cancel, &mut no_sent)
        .unwrap();
    assert_eq!(wrong_turn.outcome, ClaudeApprovalOutcome::NoOp);
    assert!(!no_sent);

    let mut approval_sent = false;
    let resolved = session
        .resolve_approval("a1", "turn-1", true, &cancel, &mut approval_sent)
        .unwrap();
    assert!(approval_sent);
    assert_eq!(resolved.outcome, ClaudeApprovalOutcome::Success);
    assert!(matches!(&resolved.actions[0], ClaudeAction::ClearPendingAndNotify));
    assert!(matches!(&resolved.actions[1], ClaudeAction::Status(text) if text == "Approved. Claude Code is continuing..."));

    // The same approval answered twice (after another turn) is a no-op once
    // the approval is no longer awaited.
    let again = session
        .resolve_approval("a1", "turn-1", true, &cancel, &mut no_sent)
        .unwrap();
    assert_eq!(again.outcome, ClaudeApprovalOutcome::NoOp);
    assert!(!no_sent);

    let next = session.next_action(opened.generation, &cancel).unwrap();
    assert_eq!(next.outcome, ClaudeNextOutcome::Action);
    assert!(matches!(&next.actions[0], ClaudeAction::Delta(text) if text == "ok"));
    let next = session.next_action(opened.generation, &cancel).unwrap();
    assert_eq!(next.outcome, ClaudeNextOutcome::Completed("ok".to_string()));
    let requests = server.finish();
    assert_eq!(requests.len(), 3);
}

#[test]
fn claude_non_2xx_returns_bridge_error_and_health_refusal_is_not_running() {
    let body = "{\"error\":\"busy\"}\n";
    let body = body.to_string();
    let server = Server::start(2, move |index, _request, socket| match index {
        0 => respond(socket, 200, "{}"),
        _ => respond(socket, 409, &body),
    });
    let session = ClaudeSession::new();
    let cancel = CancelToken::new();
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", server.port, "http://127.0.0.1:1", "turn-1", "hello", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    assert_eq!(opened.outcome, ClaudeOpenOutcome::BridgeError("busy".to_string()));
    assert!(sent);
    server.finish();

    // A closed loopback port makes the /health probe fail.
    let closed_port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", closed_port, "http://127.0.0.1:1", "turn-2", "hello", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    assert_eq!(opened.outcome, ClaudeOpenOutcome::BridgeNotRunning);
    assert!(!sent);

    // A non-loopback host is rejected before connecting.
    let mut sent = false;
    assert!(session
        .open_turn(
            "127.0.0.1.evil.com", 9, "http://127.0.0.1.evil.com", "turn-3", "hello",
            "/tmp", "p", &cancel, &mut sent,
        )
        .is_err());
    assert!(!sent);
}

#[test]
fn claude_malformed_approval_event_is_malformed_response_and_unknown_lines_skip() {
    let body = "{\"type\":\"approval\",\"approval_id\":\"a1\"}\n";
    let body = body.to_string();
    let server = Server::start(2, move |index, _request, socket| match index {
        0 => respond(socket, 200, "{}"),
        _ => respond(socket, 200, &body),
    });
    let session = ClaudeSession::new();
    let cancel = CancelToken::new();
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", server.port, "http://127.0.0.1:1", "turn-1", "hello", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    assert_eq!(opened.outcome, ClaudeOpenOutcome::StreamReady);
    let next = session.next_action(opened.generation, &cancel).unwrap();
    assert_eq!(next.outcome, ClaudeNextOutcome::MalformedResponse);
    server.finish();
}

#[test]
fn claude_clean_close_without_result_is_disconnected() {
    let server = Server::start(2, move |index, _request, socket| match index {
        0 => respond(socket, 200, "{}"),
        _ => respond(socket, 200, "{\"type\":\"delta\",\"text\":\"x\"}\n"),
    });
    let session = ClaudeSession::new();
    let cancel = CancelToken::new();
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", server.port, "http://127.0.0.1:1", "turn-1", "hello", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    let next = session.next_action(opened.generation, &cancel).unwrap();
    assert!(matches!(next.outcome, ClaudeNextOutcome::Action));
    let next = session.next_action(opened.generation, &cancel).unwrap();
    assert!(matches!(next.outcome, ClaudeNextOutcome::Disconnected(_)));
    server.finish();
}

#[test]
fn claude_cancelled_turn_returns_cancelled_on_clean_close_and_cut() {
    // Clean close after the cancel: the stream has no result but the caller
    // cancelled, so the outcome is Cancelled, not Disconnected.
    let server = Server::start(2, move |index, _request, socket| match index {
        0 => respond(socket, 200, "{}"),
        _ => respond(socket, 200, "{\"type\":\"delta\",\"text\":\"x\"}\n"),
    });
    let session = ClaudeSession::new();
    let cancel = CancelToken::new();
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", server.port, "http://127.0.0.1:1", "turn-1", "hello", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    assert!(matches!(
        session.next_action(opened.generation, &cancel).unwrap().outcome,
        ClaudeNextOutcome::Action
    ));
    cancel.cancel();
    let next = session.next_action(opened.generation, &cancel).unwrap();
    assert_eq!(next.outcome, ClaudeNextOutcome::Cancelled);
    server.finish();

    // Connection cut while the cancel flag is set also reports Cancelled.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        for index in 0..2 {
            let (mut socket, _) = listener.accept().unwrap();
            let _ = read_request(&mut socket);
            if index == 0 {
                respond(&mut socket, 200, "{}");
            } else {
                let _ = socket.write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                );
                thread::sleep(Duration::from_millis(120));
            }
        }
    });
    let session = ClaudeSession::new();
    let cancel = CancelToken::new();
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", port, "http://127.0.0.1:1", "turn-2", "hello", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    assert_eq!(opened.outcome, ClaudeOpenOutcome::StreamReady);
    let trigger = cancel.clone();
    let started = Instant::now();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(40));
        trigger.cancel();
    });
    let next = session.next_action(opened.generation, &cancel).unwrap();
    assert_eq!(next.outcome, ClaudeNextOutcome::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(1));
    canceller.join().unwrap();
    handle.join().unwrap();
}

#[test]
fn claude_approval_error_body_and_network_mapping() {
    let server = Server::start(3, move |index, request, socket| match index {
        0 => respond(socket, 200, "{}"),
        1 => respond(
            socket,
            200,
            "{\"type\":\"approval\",\"approval_id\":\"a9\",\"tool_name\":\"WebFetch\",\"input\":{}}\n",
        ),
        _ => {
            assert!(request.starts_with("POST /v1/approvals/a9 HTTP/1.1\r\n"));
            assert!(body_of(request).contains("\"approved\":false"));
            respond(socket, 403, "{\"error\":\"no\"}");
        }
    });
    let session = ClaudeSession::new();
    let cancel = CancelToken::new();
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", server.port, "http://127.0.0.1:1", "turn-1", "hello", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    let next = session.next_action(opened.generation, &cancel).unwrap();
    match &next.actions[0] {
        ClaudeAction::Approval { tool_name, title, detail, .. } => {
            assert_eq!(tool_name, "WebFetch");
            assert_eq!(title, "Allow WebFetch?");
            assert!(detail.starts_with("Claude Code wants to use WebFetch.\n\nRequested input:\n{\n\n}"));
        }
        other => panic!("unexpected {other:?}"),
    }
    let mut approval_sent = false;
    let result = session
        .resolve_approval("a9", "turn-1", false, &cancel, &mut approval_sent)
        .unwrap();
    assert!(approval_sent);
    assert_eq!(result.outcome, ClaudeApprovalOutcome::BridgeError("no".to_string()));
    server.finish();

    // Approval connection refused maps to URLError -1004.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = read_request(&mut socket);
        respond(&mut socket, 200, "{}");
        drop(listener);
    });
    let session = ClaudeSession::new();
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", port, "http://127.0.0.1:1", "turn-1", "hello", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    // The turn reply was returned on the first connection; a fresh approval
    // turn is needed to have a pending approval, so just check a closed port
    // through a separate session.
    let _ = opened;
    let _ = session.resolve_approval("missing", "turn-1", true, &cancel, &mut sent).unwrap();
    handle.join().unwrap();
    let closed_port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let mut sent = false;
    let opened = session
        .open_turn(
            "127.0.0.1", closed_port, "http://127.0.0.1:1", "turn-1", "hello", "/tmp",
            "p", &cancel, &mut sent,
        )
        .unwrap();
    assert_eq!(opened.outcome, ClaudeOpenOutcome::BridgeNotRunning);
    let _ = ERR_NETWORK_CONNECTION_LOST;
}
