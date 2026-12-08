//! MCP 集成测试：使用 duplex 字节流 + 本地 mock HTTP 服务器测试完整桥接与决策流程。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use kotone_plugin_jev::bridge;
use kotone_plugin_jev::client::JevEngine;
use kotone_plugin_jev::state::JevConfig;

#[derive(Debug, Clone)]
struct RecordedHttp {
    path: String,
    headers: HashMap<String, String>,
    #[allow(dead_code)]
    body: Value,
}

async fn start_mock_jev_server() -> (u16, Arc<Mutex<Vec<RecordedHttp>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_c = recorded.clone();

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let rec_c = recorded_c.clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let Ok(n) = sock.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let head_str = String::from_utf8_lossy(&raw[..pos]);
                            for line in head_str.lines().skip(1) {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(end) = header_end {
                        if raw.len() >= end + content_len {
                            break;
                        }
                    }
                }
                let Some(end) = header_end else {
                    return;
                };
                let head_str = String::from_utf8_lossy(&raw[..end - 4]);
                let first_line = head_str.lines().next().unwrap_or_default();
                let path = first_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_string();
                let mut headers = HashMap::new();
                for line in head_str.lines().skip(1) {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                let body_bytes = &raw[end..end + content_len];
                let body_val: Value = serde_json::from_slice(body_bytes).unwrap_or(Value::Null);

                rec_c.lock().unwrap().push(RecordedHttp {
                    path: path.clone(),
                    headers,
                    body: body_val.clone(),
                });

                let q_type = body_val
                    .pointer("/questions/decision/type")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");

                let (status_line, resp_body) = if path.starts_with("/fail") {
                    (
                        "HTTP/1.1 500 Internal Server Error",
                        json!({
                            "error": {
                                "message": "upstream failure with Bearer leaked_token_xyz and apikey_fake_999"
                            }
                        })
                        .to_string(),
                    )
                } else if q_type == "choice" {
                    (
                        "HTTP/1.1 200 OK",
                        json!({
                            "answers": {
                                "decision": {
                                    "type": "choice",
                                    "choice": "stay_silent",
                                    "confidence": 0.91,
                                    "probabilities": {
                                        "stay_silent": 0.94,
                                        "react_game": 0.06
                                    }
                                }
                            }
                        })
                        .to_string(),
                    )
                } else if q_type == "noul" {
                    (
                        "HTTP/1.1 200 OK",
                        json!({
                            "answers": {
                                "decision": {
                                    "type": "noul",
                                    "noul": 0.82
                                }
                            }
                        })
                        .to_string(),
                    )
                } else if q_type == "score" {
                    (
                        "HTTP/1.1 200 OK",
                        json!({
                            "answers": {
                                "decision": {
                                    "type": "score",
                                    "score": 3.4,
                                    "confidence": 0.87,
                                    "probabilities": {
                                        "0": 0.02,
                                        "1": 0.08,
                                        "2": 0.25,
                                        "3": 0.50,
                                        "4": 0.15
                                    },
                                    "legend": {
                                        "0": "极低",
                                        "1": "较低",
                                        "2": "一般",
                                        "3": "较高",
                                        "4": "极高"
                                    }
                                }
                            }
                        })
                        .to_string(),
                    )
                } else {
                    (
                        "HTTP/1.1 400 Bad Request",
                        r#"{"error":"bad question"}"#.into(),
                    )
                };

                let resp = format!(
                    "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    (port, recorded)
}

#[tokio::test]
async fn full_mcp_and_kotone_bridge_roundtrip() {
    let (port, recorded_http) = start_mock_jev_server().await;
    let base_ok = format!("http://127.0.0.1:{port}");
    let base_fail = format!("http://127.0.0.1:{port}/fail/v1/systemone");

    let (client_to_srv_read, mut client_to_srv_write) = tokio::io::duplex(64 * 1024);
    let (srv_to_client_read, srv_to_client_write) = tokio::io::duplex(64 * 1024);

    let engine = JevEngine::new(JevConfig::default());
    let server_handle = tokio::spawn(bridge::serve_streams(
        client_to_srv_read,
        srv_to_client_write,
        engine.clone(),
    ));

    let (bridge_tx, mut bridge_rx) = mpsc::unbounded_channel::<(String, Value)>();
    let (rpc_tx, mut rpc_rx) = mpsc::unbounded_channel::<Value>();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Value>();

    tokio::spawn(async move {
        while let Some(v) = out_rx.recv().await {
            let mut s = serde_json::to_string(&v).unwrap();
            s.push('\n');
            if client_to_srv_write.write_all(s.as_bytes()).await.is_err() {
                break;
            }
            let _ = client_to_srv_write.flush().await;
        }
    });

    let active_base = Arc::new(Mutex::new(base_ok.clone()));
    let active_base_c = active_base.clone();
    let out_tx_c = out_tx.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(srv_to_client_read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let msg: Value = serde_json::from_str(&line).unwrap();
            if let Some(method) = msg.get("method").and_then(Value::as_str) {
                let id = msg["id"].clone();
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                let _ = bridge_tx.send((method.to_string(), params.clone()));
                let result = match method {
                    "kotone/settings.get" => {
                        let cur_base = active_base_c.lock().unwrap().clone();
                        json!({
                            "version": 1,
                            "values": {
                                "base_url": cur_base,
                                "model": "jev-latest",
                                "timeout_ms": 5000,
                                "persona_fallback": "温和克制的游戏伙伴"
                            }
                        })
                    }
                    "kotone/secret.get" => {
                        let name = params["name"].as_str().unwrap_or_default();
                        if name == "api_key" {
                            json!({ "value": "mock-secret-value-123" })
                        } else {
                            json!({ "value": Value::Null })
                        }
                    }
                    "kotone/state.patch" => json!({}),
                    "kotone/event.emit" => json!({ "id": "evt_1", "seq": 1 }),
                    _ => json!({}),
                };
                let _ = out_tx_c.send(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": result,
                }));
            } else {
                let _ = rpc_tx.send(msg);
            }
        }
    });

    // 1. initialize
    out_tx
        .send(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {
                    "experimental": {
                        "kotone": {
                            "bridgeApi": 1,
                            "kotone": "0.2.0",
                            "plugin": "jev",
                            "dirs": { "data": "d", "cache": "c", "logs": "l" }
                        }
                    }
                },
                "clientInfo": { "name": "Kotone", "version": "0.2.0" }
            }
        }))
        .unwrap();

    let init_resp = tokio::time::timeout(Duration::from_secs(3), rpc_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(init_resp["id"], 1);
    assert_eq!(init_resp["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(
        init_resp["result"]["serverInfo"]["name"],
        "kotone-plugin-jev"
    );

    // 2. notifications/initialized -> settings.get, secret.get, state.patch
    out_tx
        .send(json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
            "params": {}
        }))
        .unwrap();

    let mut saw_settings = false;
    let mut saw_secret = false;
    let mut saw_state_patch = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline && !(saw_settings && saw_secret && saw_state_patch)
    {
        if let Ok(Some((method, params))) =
            tokio::time::timeout(Duration::from_millis(500), bridge_rx.recv()).await
        {
            match method.as_str() {
                "kotone/settings.get" => saw_settings = true,
                "kotone/secret.get" => saw_secret = true,
                "kotone/state.patch"
                    if params.pointer("/patch/configured") == Some(&json!(true))
                        && params
                            .pointer("/patch/nowUnixMs")
                            .and_then(Value::as_u64)
                            .is_some_and(|v| v > 0) =>
                {
                    saw_state_patch = true;
                }
                _ => {}
            }
        }
    }
    assert!(
        saw_settings && saw_secret && saw_state_patch,
        "settings={saw_settings} secret={saw_secret} state={saw_state_patch}"
    );

    // 3. tools/list & resources/read
    out_tx
        .send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }))
        .unwrap();
    let tools_resp = rpc_rx.recv().await.unwrap();
    assert_eq!(tools_resp["result"]["tools"].as_array().unwrap().len(), 4);

    out_tx
        .send(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "resources/read",
            "params": { "uri": "ui://jev/home" }
        }))
        .unwrap();
    let ui_resp = rpc_rx.recv().await.unwrap();
    let html = ui_resp["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(html.contains("Jev 决策引擎"));
    assert!(html.contains("Jev Decision Engine"));

    // 4. jev.choose
    out_tx
        .send(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "jev.choose",
                "arguments": {
                    "context": { "inTeamfight": true },
                    "options": ["stay_silent", "react_game"],
                    "tag": "proactive_idle"
                }
            }
        }))
        .unwrap();
    let choose_resp = rpc_rx.recv().await.unwrap();
    assert_eq!(choose_resp["result"]["isError"], false);
    assert_eq!(
        choose_resp["result"]["structuredContent"]["choice"],
        "stay_silent"
    );
    assert_eq!(
        choose_resp["result"]["structuredContent"]["probability"],
        0.94
    );

    // 5. jev.yes_no
    out_tx
        .send(json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "jev.yes_no",
                "arguments": {
                    "context": "玩家刚结束游戏并回到桌面",
                    "question": "适合轻声打招呼吗？",
                    "threshold": 0.75,
                    "tag": "check"
                }
            }
        }))
        .unwrap();
    let yn_resp = rpc_rx.recv().await.unwrap();
    assert_eq!(yn_resp["result"]["isError"], false);
    assert_eq!(yn_resp["result"]["structuredContent"]["yes"], true);
    assert_eq!(yn_resp["result"]["structuredContent"]["probability"], 0.82);

    // 6. jev.score
    out_tx
        .send(json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "jev.score",
                "arguments": {
                    "context": "对局进入后期大龙团前",
                    "question": "紧张程度",
                    "tag": "tension"
                }
            }
        }))
        .unwrap();
    let score_resp = rpc_rx.recv().await.unwrap();
    assert_eq!(score_resp["result"]["isError"], false);
    assert_eq!(score_resp["result"]["structuredContent"]["score"], 3.4);
    assert_eq!(
        score_resp["result"]["structuredContent"]["probability"],
        0.50
    );

    // Verify HTTP requests hit /v1/systemone with Bearer token
    {
        let reqs = recorded_http.lock().unwrap();
        assert_eq!(reqs.len(), 3);
        for req in reqs.iter() {
            assert_eq!(req.path, "/v1/systemone");
            assert_eq!(
                req.headers.get("authorization").map(String::as_str),
                Some("Bearer mock-secret-value-123")
            );
        }
    }

    // Wait for 3 jev.decided events
    let mut decided_count = 0usize;
    let ev_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < ev_deadline && decided_count < 3 {
        if let Ok(Some((method, _))) =
            tokio::time::timeout(Duration::from_millis(300), bridge_rx.recv()).await
        {
            if method == "kotone/event.emit" {
                decided_count += 1;
            }
        }
    }
    assert_eq!(decided_count, 3);

    // 7. settings_changed -> switch to failing endpoint -> jev.failed + secret redaction
    *active_base.lock().unwrap() = base_fail;
    out_tx
        .send(json!({
            "jsonrpc": "2.0",
            "method": "notifications/kotone/settings_changed",
            "params": {}
        }))
        .unwrap();

    let cfg_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < cfg_deadline {
        if engine.config().base_url.contains("/fail") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(engine.config().base_url.contains("/fail"));

    out_tx
        .send(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "jev.choose",
                "arguments": {
                    "context": "test failure",
                    "options": ["a", "b"],
                    "tag": "fail_test"
                }
            }
        }))
        .unwrap();
    let fail_resp = rpc_rx.recv().await.unwrap();
    assert_eq!(fail_resp["result"]["isError"], true);
    let err_txt = fail_resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(!err_txt.contains("leaked_token_xyz"));
    assert!(!err_txt.contains("apikey_fake_999"));
    assert!(err_txt.contains("***"));

    let mut saw_failed_event = false;
    let fail_ev_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < fail_ev_deadline && !saw_failed_event {
        if let Ok(Some((method, params))) =
            tokio::time::timeout(Duration::from_millis(300), bridge_rx.recv()).await
        {
            if method == "kotone/event.emit" && params["event"] == "jev.failed" {
                saw_failed_event = true;
            }
        }
    }
    assert!(saw_failed_event);

    // 8. jev.status
    out_tx
        .send(json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": { "name": "jev.status", "arguments": {} }
        }))
        .unwrap();
    let status_resp = rpc_rx.recv().await.unwrap();
    let st = &status_resp["result"]["structuredContent"];
    assert_eq!(st["configured"], true);
    assert_eq!(st["totalCalls"], 4);
    assert_eq!(st["successCalls"], 3);
    assert_eq!(st["failedCalls"], 1);
    assert_eq!(st["hitRate"], 0.75);
    assert_eq!(st["recentDecisions"].as_array().unwrap().len(), 4);

    drop(out_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), server_handle).await;
}
