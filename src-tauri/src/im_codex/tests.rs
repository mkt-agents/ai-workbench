use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{fs, path::PathBuf};

fn pair() -> (Rpc, Rpc) {
    let (a, b) = tokio::io::duplex(64 * 1024);
    let (ar, aw) = tokio::io::split(a);
    let (br, bw) = tokio::io::split(b);
    (Rpc::new(ar, aw, None), Rpc::new(br, bw, None))
}

fn fixture() -> (ReadTools, PathBuf) {
    let dir = std::env::temp_dir().join(format!("im-codex-test-{:016x}", rand::random::<u64>()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("sample.rs"), "const SAMPLE_MARKER: u32 = 1;").unwrap();
    (ReadTools::new(dir.to_str().unwrap(), "").unwrap(), dir)
}

async fn respond(server: &mut Rpc, req: &Value, result: Value) {
    server
        .send(json!({"id":req["id"],"result":result}))
        .await
        .unwrap();
}

async fn receive(server: &mut Rpc, method: &str) -> Value {
    let req = server.recv().await.unwrap();
    assert_eq!(req["method"], method);
    req
}

async fn hello(server: &mut Rpc, authenticated: bool) {
    let req = receive(server, "initialize").await;
    assert_eq!(req["params"]["capabilities"]["experimentalApi"], true);
    // Same digits in a string are not a matching request ID.
    server
        .send(json!({"id":req["id"].to_string(),"error":{"code":-1}}))
        .await
        .unwrap();
    respond(
        server,
        &req,
        json!({"userAgent":"Fixture Desktop/0.179.0 (test)"}),
    )
    .await;
    receive(server, "initialized").await;
    let req = receive(server, "account/read").await;
    respond(
        server,
        &req,
        json!({"account":null,"requiresOpenaiAuth":!authenticated}),
    )
    .await;
}

async fn thread_req(server: &mut Rpc) -> Value {
    let req = receive(server, "thread/start").await;
    let p = &req["params"];
    assert_eq!(p["isolatedDynamicTools"], true);
    assert_eq!(p["ephemeral"], true);
    assert_eq!(p["environments"], json!([]));
    assert!(p["baseInstructions"].is_string() && p["developerInstructions"].is_string());
    for k in ["cwd", "sandbox", "approvalPolicy", "config"] {
        assert!(!p.as_object().unwrap().contains_key(k));
    }
    assert!(p["dynamicTools"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["type"] == "function"));
    req
}

fn isolated() -> Value {
    json!({"isolatedDynamicTools":true,"thread":{"id":"thread-A","ephemeral":true,"environments":[]},"model":"sample-model"})
}

fn model(id: &str) -> Value {
    json!({"model":id,"id":"picker-id","displayName":"Mock model","supportedReasoningEfforts":[{"reasoningEffort":"high"}]})
}

fn text_input(text: &str) -> TurnInput<'_> {
    TurnInput {
        text,
        images: Vec::new(),
    }
}

fn image_input(text: &str) -> TurnInput<'_> {
    let png = images::fixture_image(image::ImageFormat::Png);
    TurnInput {
        text,
        images: vec![images::Image::validated(png).unwrap()],
    }
}

#[test]
fn dynamic_tool_definitions_match_dispatch_allow_list() {
    let definitions = definitions();
    assert_eq!(definitions.len(), 17);
    for definition in definitions {
        let name = definition["name"].as_str().unwrap();
        assert!(dynamic_tool_allowed(name));
        assert_eq!(definition["type"], "function");
        assert!(definition["inputSchema"]["additionalProperties"] == false);
        if !matches!(name, "list_dir" | "list_processes") {
            assert!(definition["inputSchema"]["required"]
                .as_array()
                .is_some_and(|required| !required.is_empty()));
        }
    }
    assert!(dynamic_tool_allowed("run_command"));
    assert!(!dynamic_tool_allowed("mcp_fixture_query"));
}

#[tokio::test]
async fn probe_follows_pages_returns_slug_and_checks_isolation_without_turn() {
    let (mut client, mut server) = pair();
    let mock = async move {
        hello(&mut server, true).await;
        let req = receive(&mut server, "model/list").await;
        respond(
            &mut server,
            &req,
            json!({"data":[model("model-1")],"nextCursor":"page2"}),
        )
        .await;
        let req = receive(&mut server, "model/list").await;
        assert_eq!(req["params"]["cursor"], "page2");
        respond(
            &mut server,
            &req,
            json!({"data":[model("model-1"),model("model-2")],"nextCursor":null}),
        )
        .await;
        let req = thread_req(&mut server).await;
        respond(&mut server, &req, isolated()).await;
    };
    let (r, _) = tokio::join!(inspect(&mut client), mock);
    let probe = r.unwrap();
    assert!(probe.authenticated && probe.isolated_tools);
    assert_eq!(probe.default_model.as_deref(), Some("sample-model"));
    assert_eq!(probe.version, "0.179.0");
    assert_eq!(probe.models.len(), 2);
    assert_eq!(probe.models[1].id, "model-2");
    assert_eq!(probe.models[1].efforts, ["high"]);
}

#[tokio::test]
async fn old_server_silently_ignoring_isolation_never_receives_profile_or_user_input() {
    let (mut client, mut server) = pair();
    let mock = async move {
        hello(&mut server, true).await;
        let req = thread_req(&mut server).await;
        assert!(!req.to_string().contains("private-fixture"));
        let mut ack = isolated();
        ack.as_object_mut().unwrap().remove("isolatedDynamicTools");
        respond(&mut server, &req, ack).await;
    };
    let (r, _) = tokio::join!(
        start(
            &mut client,
            "",
            "",
            "private-fixture-instructions",
            image_input("private-fixture-question")
        ),
        mock
    );
    assert!(matches!(r,Err(e) if e==ISOLATION));
}

#[tokio::test]
async fn missing_login_and_repeated_cursors_fail_closed() {
    let (mut client, mut server) = pair();
    let (r, _) = tokio::join!(
        start(&mut client, "", "", "fixture", text_input("fixture")),
        hello(&mut server, false)
    );
    assert!(matches!(r,Err(e) if e==AUTH));
    let mock = async {
        for _ in 0..2 {
            let req = receive(&mut server, "model/list").await;
            respond(&mut server, &req, json!({"data":[],"nextCursor":"again"})).await;
        }
    };
    let (r, _) = tokio::join!(models(&mut client), mock);
    assert_eq!(r.unwrap_err(), PROTOCOL);
}

#[tokio::test]
async fn stale_model_effort_cannot_start_a_turn() {
    let (mut client, mut server) = pair();
    let mock = async move {
        hello(&mut server, true).await;
        let req = thread_req(&mut server).await;
        assert_eq!(req["params"]["model"], "sample-model");
        respond(&mut server, &req, isolated()).await;
        let req = receive(&mut server, "model/list").await;
        respond(
            &mut server,
            &req,
            json!({"data":[model("sample-model")],"nextCursor":null}),
        )
        .await;
    };
    let (r, _) = tokio::join!(
        start(
            &mut client,
            "sample-model",
            "invalid",
            "fixture",
            text_input("fixture")
        ),
        mock
    );
    assert!(matches!(r,Err(e) if e==MODEL));
}

#[tokio::test]
async fn permission_maps_to_native_thread_policy() {
    for (permission, sandbox, approval) in [
        ("read", "read-only", "never"),
        ("workspace", "workspace-write", "on-request"),
        ("review", "workspace-write", "on-request"),
        ("full", "danger-full-access", "never"),
        ("unknown", "read-only", "never"),
    ] {
        let (mut client, mut server) = pair();
        let permission = permission.to_string();
        let mock = async {
            hello(&mut server, true).await;
            let req = receive(&mut server, "thread/start").await;
            assert_eq!(req["params"]["sandbox"], sandbox);
            assert_eq!(req["params"]["approvalPolicy"], approval);
            respond(&mut server, &req, isolated()).await;
            let turn = receive(&mut server, "turn/start").await;
            respond(&mut server, &turn, json!({"turn":{"id":"turn-A"}})).await;
        };
        let (result, _) = tokio::join!(
            start_with_permission(
                &mut client,
                "",
                "",
                "rules",
                text_input("question"),
                Some(permission.as_str()),
            ),
            mock
        );
        assert!(result.is_ok());
    }
}

fn complete(id: &str, status: &str) -> Value {
    json!({"method":"turn/completed","params":{"threadId":"thread-A","turn":{"id":id,"status":status,"error":{"message":"secret-fixture"}}}})
}
fn message(id: &str, phase: &str, text: &str) -> Value {
    json!({"method":"item/completed","params":{"threadId":"thread-A","turnId":id,"item":{"id":"test-item","type":"agentMessage","phase":phase,"text":text}}})
}

#[tokio::test]
async fn turn_handles_early_scoped_tools_and_only_returns_matching_final_text() {
    let (mut client, mut server) = pair();
    let (tools, dir) = fixture();
    let mock = async move {
        hello(&mut server, true).await;
        let req = thread_req(&mut server).await;
        assert!(req["params"].get("model").is_none());
        respond(&mut server, &req, isolated()).await;
        let req = receive(&mut server, "turn/start").await;
        assert!(req["params"].get("effort").is_none());
        assert_eq!(
            req["params"]["additionalContext"]["im_profile"]["value"],
            "fixture rules"
        );
        assert_eq!(req["params"]["input"][0]["text"], "fixture question");
        let mut call = json!({"id":req["id"],"method":"item/tool/call","params":{"callId":"c","threadId":"thread-A","turnId":"turn-A","tool":"code_search","arguments":{"query":"SAMPLE_MARKER"}}});
        server.send(call.clone()).await.unwrap();
        respond(&mut server, &req, json!({"turn":{"id":"turn-A"}})).await;
        let tool = server.recv().await.unwrap();
        assert_eq!(tool["id"], req["id"]);
        assert_eq!(tool["result"]["success"], true);
        assert!(tool["result"]["contentItems"][0]["text"]
            .as_str()
            .unwrap()
            .contains("sample.rs"));
        call["id"] = "second".into();
        call["params"]["turnId"] = "other-turn".into();
        server.send(call).await.unwrap();
        let rejected = server.recv().await.unwrap();
        assert_eq!(rejected["id"], "second");
        assert!(rejected["error"].is_object());
        let unknown = json!({
            "id":"unknown-tool",
            "method":"item/tool/call",
            "params":{"callId":"unknown-call","threadId":"thread-A","turnId":"turn-A","tool":"run_command","arguments":{"command":"whoami"}}
        });
        server.send(unknown).await.unwrap();
        let rejected = server.recv().await.unwrap();
        assert_eq!(rejected["id"], "unknown-tool");
        assert!(rejected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("authorized"));
        let malformed = json!({
            "id":"malformed-tool",
            "method":"item/tool/call",
            "params":{"callId":"malformed-call","threadId":"thread-A","turnId":"turn-A","tool":"code_search","arguments":"not-json-object"}
        });
        server.send(malformed).await.unwrap();
        let rejected = server.recv().await.unwrap();
        assert_eq!(rejected["id"], "malformed-tool");
        assert!(rejected["error"].is_object());
        server.send(json!({"id":"disallowed","method":"item/commandExecution/requestApproval","params":{}})).await.unwrap();
        let rejected = server.recv().await.unwrap();
        assert_eq!(rejected["error"]["message"], NATIVE_REQUEST_UNSUPPORTED);
        server
            .send(complete("foreign-turn", "completed"))
            .await
            .unwrap();
        server
            .send(message("foreign-turn", "final_answer", "not mine"))
            .await
            .unwrap();
        server
            .send(message("turn-A", "commentary", "progress"))
            .await
            .unwrap();
        server
            .send(message("turn-A", "final_answer", "fixture answer"))
            .await
            .unwrap();
        server.send(complete("turn-A", "completed")).await.unwrap();
    };
    let run = async {
        let turn = start(
            &mut client,
            "",
            "",
            "fixture rules",
            text_input("fixture question"),
        )
        .await
        .unwrap();
        answer(&mut client, &turn, tools).await
    };
    let (r, _) = tokio::join!(run, mock);
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(r.unwrap(), "fixture answer");
}

#[tokio::test]
async fn isolated_image_turn_sends_inline_bytes_for_the_resolved_model() {
    let (mut client, mut server) = pair();
    let mock = async move {
        hello(&mut server, true).await;
        let req = thread_req(&mut server).await;
        respond(&mut server, &req, isolated()).await;
        let req = receive(&mut server, "model/list").await;
        let mut vision = model("sample-model");
        vision["inputModalities"] = json!(["text", "image"]);
        respond(&mut server, &req, json!({"data":[vision]})).await;
        let req = receive(&mut server, "turn/start").await;
        let input = &req["params"]["input"];
        let encoded = STANDARD.encode(images::fixture_image(image::ImageFormat::Png));
        assert_eq!(
            input,
            &json!([
                {"type":"text","text":"这个报错是什么原因？"},
                {"type":"image","url":format!("data:image/png;base64,{encoded}")}
            ])
        );
        for method in ["item/started", "item/completed"] {
            server.send(json!({"method":method,"params":{"item":{"type":"userMessage","content":input}}})).await.unwrap();
        }
        respond(&mut server, &req, json!({"turn":{"id":"turn-A"}})).await;
    };
    let (result, _) = tokio::join!(
        start(
            &mut client,
            "",
            "",
            "rules",
            image_input("这个报错是什么原因？")
        ),
        mock
    );
    assert_eq!(result.unwrap().id, "turn-A");
    assert!(client.early.is_empty());
}

#[tokio::test]
async fn known_text_model_does_not_receive_the_image_turn() {
    let (mut client, mut server) = pair();
    let mock = async move {
        hello(&mut server, true).await;
        let req = thread_req(&mut server).await;
        respond(&mut server, &req, isolated()).await;
        let req = receive(&mut server, "model/list").await;
        let mut text = model("sample-model");
        text["inputModalities"] = json!(["text"]);
        respond(&mut server, &req, json!({"data":[text]})).await;
        assert!(timeout(Duration::from_millis(30), server.recv())
            .await
            .is_err());
    };
    let (result, _) = tokio::join!(
        start(
            &mut client,
            "",
            "",
            "rules",
            image_input(images::IMAGE_QUESTION)
        ),
        mock
    );
    assert!(matches!(result, Err(error) if error == TEXT_ONLY));
}

#[tokio::test]
async fn watch_cancel_and_deadline_interrupt_only_current_turn() {
    for signal in [true, false] {
        let (mut client, mut server) = pair();
        let (tools, dir) = fixture();
        let (tx, mut rx) = watch::channel(false);
        let budget = Duration::from_millis(if signal { 1000 } else { 10 });
        let mock = async {
            if signal {
                tx.send(true).unwrap();
            }
            let req = receive(&mut server, "turn/interrupt").await;
            respond(&mut server, &req, json!({})).await;
            assert_eq!(
                req["params"],
                json!({"threadId":"thread-A","turnId":"turn-A"})
            );
        };
        let (r, _) = tokio::join!(
            drive(
                &mut client,
                Turn {
                    thread: "thread-A".into(),
                    id: "turn-A".into()
                },
                tools,
                &mut rx,
                budget,
                None,
                None
            ),
            mock
        );
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(r.unwrap_err(), if signal { CANCELLED } else { TIMEOUT });
    }
}

#[tokio::test]
async fn cancellation_replies_to_pending_server_request_before_interrupt() {
    let (mut client, mut server) = pair();
    let (tools, dir) = fixture();
    let (tx, mut rx) = watch::channel(false);
    client.pending_reply = Some((json!("pending-approval"), json!({"decision":"cancel"})));
    tx.send(true).unwrap();
    let mock = async {
        let response = server.recv().await.unwrap();
        assert_eq!(response, json!({"id":"pending-approval","result":{"decision":"cancel"}}));
        let req = receive(&mut server, "turn/interrupt").await;
        assert_eq!(req["params"], json!({"threadId":"thread-A","turnId":"turn-A"}));
        respond(&mut server, &req, json!({})).await;
    };
    let (result, _) = tokio::join!(drive(&mut client, Turn { thread:"thread-A".into(),id:"turn-A".into() },tools,&mut rx,Duration::from_secs(1),None,None), mock);
    assert_eq!(result.unwrap_err(), CANCELLED);
    assert!(client.pending_reply.is_none());
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn attachment_marker_uses_same_scope_and_gate_as_dynamic_delivery() {
    let (mut tools, dir) = fixture();
    let (_tx, mut cancel) = watch::channel(false);
    let mut kinds = HashSet::new();
    let mut sent = HashSet::new();
    let result = deliver_marked_attachments("正文\nWECOM_ATTACH:sample.rs\nWECOM_ATTACH:../outside.txt".into(), &mut tools, None, &mut kinds, &mut sent, &mut cancel).await.unwrap();
    assert!(result.contains("正文"));
    assert_eq!(result.matches("附件未发送").count(), 2);
    assert!(!result.contains("WECOM_ATTACH"));
    assert!(sent.is_empty());
    sent.insert(tools.attachment_key("sample.rs").unwrap());
    let result = deliver_marked_attachments("WECOM_ATTACH:./sample.rs".into(), &mut tools, None, &mut kinds, &mut sent, &mut cancel).await.unwrap();
    assert!(result.contains("已在本轮提交"));
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn failed_turn_discards_partial_text_and_redacts_errors() {
    let (mut client, mut server) = pair();
    let (tools, dir) = fixture();
    let mock = async {
        server
            .send(message("turn-A", "final_answer", "earlier text"))
            .await
            .unwrap();
        server.send(complete("turn-A", "failed")).await.unwrap();
    };
    let turn = Turn {
        thread: "thread-A".into(),
        id: "turn-A".into(),
    };
    let (r, _) = tokio::join!(answer(&mut client, &turn, tools), mock);
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(r.unwrap_err(), TURN);
}

#[test]
fn native_request_parser_validates_approval_and_scope() {
    let request = json!({
        "id": 10,
        "method": "item/commandExecution/requestApproval",
        "params": {
            "cwd": "C:/work",
            "itemId": "item-1",
            "permissions": {},
            "startedAtMs": 123,
            "threadId": "thread-A",
            "turnId": "turn-A"
        }
    });
    let parsed = parse_native_request(&request).unwrap().unwrap();
    assert_eq!(parsed.id, json!(10));
    assert!(parsed.is_scoped_to(&Turn {
        thread: "thread-A".into(),
        id: "turn-A".into()
    }));
    assert!(!parsed.is_scoped_to(&Turn {
        thread: "other-thread".into(),
        id: "turn-A".into()
    }));
}

#[test]
fn native_request_parser_keeps_user_input_bounded_and_marks_secret() {
    let request = json!({
        "id": "input-1",
        "method": "item/tool/requestUserInput",
        "params": {
            "isBlocking": true,
            "itemId": "item-2",
            "threadId": "thread-A",
            "turnId": "turn-A",
            "questions": [{
                "header": "Token",
                "id": "token",
                "question": "请输入令牌",
                "isSecret": true,
                "options": [{"label": "Use", "description": "Use existing token"}]
            }]
        }
    });
    let parsed = parse_native_request(&request).unwrap().unwrap();
    let NativeRequestKind::UserInput { questions, .. } = parsed.kind else {
        panic!("expected user input");
    };
    assert_eq!(questions.len(), 1);
    assert!(questions[0].is_secret);
    assert_eq!(questions[0].options[0].label, "Use");
}

#[test]
fn native_request_parser_rejects_invalid_or_unknown_requests_without_echoing_data() {
    let malformed = json!({
        "id": {"secret": "do-not-echo"},
        "method": "item/fileChange/requestApproval",
        "params": {}
    });
    let error = parse_native_request(&malformed).unwrap_err();
    assert_eq!(error, "invalid native request id");
    assert!(!error.contains("do-not-echo"));

    let unknown = json!({
        "id": 1,
        "method": "item/unknown/requestApproval",
        "params": {"secret": "do-not-echo"}
    });
    assert!(parse_native_request(&unknown).unwrap().is_none());

    let bad_questions = json!({
        "id": 1,
        "method": "item/tool/requestUserInput",
        "params": {
            "isBlocking": true,
            "itemId": "item-2",
            "threadId": "thread-A",
            "turnId": "turn-A",
            "questions": []
        }
    });
    assert_eq!(
        parse_native_request(&bad_questions).unwrap_err(),
        "invalid native user-input questions"
    );
}

#[test]
fn native_user_input_and_mcp_form_answers_are_bounded() {
    let questions = vec![NativeQuestion {
        id: "mode".into(),
        header: "Mode".into(),
        question: "选择模式".into(),
        is_secret: false,
        is_other: false,
        options: Vec::new(),
    }];
    assert_eq!(
        parse_user_answers("review", &questions).unwrap()["mode"],
        vec!["review"]
    );
    assert!(parse_user_answers("", &questions).is_err());
    assert!(parse_user_answers("token=fixture-secret-value", &questions).is_err());
    assert!(parse_user_answers("x".repeat(4097).as_str(), &questions).is_err());
    let secret = NativeQuestion { is_secret: true, ..questions[0].clone() };
    assert!(parse_user_answers("value", &[secret]).is_err());
    assert!(parse_elicitation_content(r#"{"host":"example.test"}"#, Some(&json!({"type":"object"}))).is_ok());
    assert!(parse_elicitation_content("example.test", Some(&json!({"type":"object"}))).is_err());
}

#[test]
fn duplicate_question_ids_are_rejected() {
    let question = json!({"id":"same","header":"Mode","question":"Choose mode"});
    assert_eq!(parse_questions(&json!({"questions":[question.clone(),question]})).unwrap_err(), "duplicate native user-input question ID");
}

#[tokio::test]
async fn isolated_turn_declines_even_valid_native_command_request_and_replayed_ids() {
    let (mut client, mut server) = pair();
    let (tools, dir) = fixture();
    let mock = async {
        let request = json!({"id":"approval-A","method":"item/commandExecution/requestApproval","params":{"threadId":"thread-A","turnId":"turn-A","itemId":"item-A","startedAtMs":123,"cwd":"C:/fixture","command":"echo fixture"}});
        server.send(request.clone()).await.unwrap();
        assert_eq!(server.recv().await.unwrap(), json!({"id":"approval-A","result":{"decision":"decline"}}));
        server.send(request).await.unwrap();
        assert!(server.recv().await.unwrap()["error"].is_object());
        server.send(message("turn-A","final_answer","fixture answer")).await.unwrap();
        server.send(complete("turn-A","completed")).await.unwrap();
    };
    let turn = Turn { thread:"thread-A".into(), id:"turn-A".into() };
    let (r, _) = tokio::join!(answer(&mut client,&turn,tools), mock);
    assert_eq!(r.unwrap(), "fixture answer");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn desktop_image_tool_reply_uses_inline_content_items() {
    let encoded = STANDARD.encode(images::fixture_image(image::ImageFormat::Png));
    let result = desktop_reply(Ok(json!({"text":"fixture screen","desktopImage":encoded})), true);
    assert_eq!(result["success"], true);
    assert_eq!(result["contentItems"][1]["imageUrl"], format!("data:image/png;base64,{encoded}"));
    assert!(desktop_reply(Ok(json!({"desktopImage":"a".repeat(3_500_001)})), false)["success"] == false);
}

#[test]
fn mcp_elicitation_request_requires_a_scoped_form_schema() {
    let request = json!({
        "id": 7,
        "method": "mcpServer/elicitation/request",
        "params": {
            "serverName": "fixture",
            "threadId": "thread-A",
            "turnId": null,
            "mode": "form",
            "message": "选择环境",
            "requestedSchema": {"type":"object"}
        }
    });
    let parsed = parse_native_request(&request).unwrap().unwrap();
    assert!(matches!(parsed.kind, NativeRequestKind::McpElicitation { turn_id: None, .. }));
    let invalid = json!({
        "id": 8,
        "method": "mcpServer/elicitation/request",
        "params": {
            "serverName": "fixture",
            "threadId": "thread-A",
            "mode": "url",
            "message": "open",
            "requestedSchema": {"type":"object"}
        }
    });
    assert_eq!(parse_native_request(&invalid).unwrap_err(), "unsupported MCP elicitation mode");
}
