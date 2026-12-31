//! End-to-end framed LSP 3.17 JSON-RPC 2.0 integration tests exercising `p_lsp::run_stdio_server`.

use std::io::Cursor;
use std::path::PathBuf;

use p_lsp::protocol::{path_to_uri, read_message};
use p_lsp::run_stdio_server;
use serde_json::{Value, json};

/// Encodes a list of JSON-RPC messages with LSP `Content-Length` headers and runs `run_stdio_server`.
fn run_session(messages: &[Value]) -> Vec<Value> {
    let mut input = Vec::new();
    for msg in messages {
        let body = serde_json::to_vec(msg).expect("serialize request");
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        input.extend_from_slice(header.as_bytes());
        input.extend_from_slice(&body);
    }

    let mut output = Vec::new();
    run_stdio_server(Cursor::new(input), &mut output).expect("run_stdio_server succeeded");

    let mut reader = Cursor::new(output);
    let mut responses = Vec::new();
    while let Some(msg) = read_message(&mut reader).expect("read framed response") {
        responses.push(msg);
    }
    responses
}

fn find_response(msgs: &[Value], id: i64) -> &Value {
    msgs.iter()
        .find(|m| m.get("id") == Some(&json!(id)))
        .unwrap_or_else(|| panic!("missing response for id={id}; got: {msgs:#?}"))
}

fn published_for_uri<'a>(msgs: &'a [Value], uri: &str) -> Vec<&'a Value> {
    msgs.iter()
        .filter(|m| {
            m.get("method") == Some(&json!("textDocument/publishDiagnostics"))
                && m.pointer("/params/uri") == Some(&json!(uri))
        })
        .collect()
}

/// Computes 0-based `(line, character)` for the first occurrence of `needle` in `text`.
fn pos_of(text: &str, needle: &str) -> (u32, u32) {
    let byte_off = text
        .find(needle)
        .unwrap_or_else(|| panic!("needle '{needle}' not found in source"));
    let prefix = &text[..byte_off];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let col = text[line_start..byte_off].encode_utf16().count() as u32;
    (line, col)
}

fn tutorial_client_server_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../Tutorial/1_ClientServer")
        .canonicalize()
        .expect("Tutorial/1_ClientServer exists")
}

#[test]
fn diagnostics_multi_error_and_lints_then_clear_on_fix() {
    let uri = "file:///virtual/p_lsp_test/diag_test.p";

    // 1. Multi-error semantic file (undefined event + type mismatch).
    let broken_src = "\
event ePing: int;
machine M {
    var count: int;
    start state S {
        on ePong do {
            count = true;
        }
    }
}
";

    // 2. Semantically valid file with p-lint L0101 (dead state) + L0102 (cold scenario start).
    let lint_src = "\
event ePing;
machine M {
    start state S {
        on ePing do {}
    }
    state DeadState {}
}
scenario BadScenario observes ePing {
    start cold state Init {
        on ePing goto Done;
    }
    cold state Done {}
}
";

    // 3. Clean fixed file (zero errors, zero lints).
    let clean_src = "\
event ePing;
machine M {
    start state S {
        on ePing do {
            send this, ePing;
        }
    }
}
scenario GoodScenario observes ePing {
    start hot state Init {
        on ePing goto Done;
    }
    cold state Done {}
}
";

    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_test", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "p",
                    "version": 1,
                    "text": broken_src
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 2 },
                "contentChanges": [{ "text": lint_src }]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 3 },
                "contentChanges": [{ "text": clean_src }]
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);

    // Verify initialize capabilities.
    let init = find_response(&responses, 1);
    assert_eq!(
        init.pointer("/result/capabilities/hoverProvider"),
        Some(&json!(true))
    );
    assert_eq!(
        init.pointer("/result/capabilities/definitionProvider"),
        Some(&json!(true))
    );
    assert_eq!(
        init.pointer("/result/capabilities/referencesProvider"),
        Some(&json!(true))
    );
    assert_eq!(
        init.pointer("/result/capabilities/documentFormattingProvider"),
        Some(&json!(true))
    );

    let pubs = published_for_uri(&responses, uri);
    assert_eq!(pubs.len(), 3, "expected 3 publishDiagnostics notifications");

    // Notification 1: multi-error semantic diagnostics (E0103 + E0201).
    let diags_v1 = pubs[0]
        .pointer("/params/diagnostics")
        .and_then(Value::as_array)
        .expect("v1 diagnostics array");
    assert!(
        diags_v1.len() >= 2,
        "expected >= 2 multi-error diagnostics, got: {diags_v1:#?}"
    );
    assert!(
        diags_v1
            .iter()
            .any(|d| d.get("code") == Some(&json!("E0103"))
                && d.get("source") == Some(&json!("p4"))
                && d.get("severity") == Some(&json!(1))),
        "expected E0103 error in {diags_v1:#?}"
    );
    assert!(
        diags_v1
            .iter()
            .any(|d| d.get("code") == Some(&json!("E0201"))),
        "expected E0201 type mismatch in {diags_v1:#?}"
    );
    let (epong_line, epong_col) = pos_of(broken_src, "ePong");
    let epong_diag = diags_v1
        .iter()
        .find(|d| d.get("code") == Some(&json!("E0103")))
        .unwrap();
    assert_eq!(
        epong_diag.pointer("/range/start/line"),
        Some(&json!(epong_line))
    );
    assert_eq!(
        epong_diag.pointer("/range/start/character"),
        Some(&json!(epong_col))
    );

    // Notification 2: p-lint diagnostics (L0101 dead state + L0102 cold scenario start).
    let diags_v2 = pubs[1]
        .pointer("/params/diagnostics")
        .and_then(Value::as_array)
        .expect("v2 diagnostics array");
    assert!(
        diags_v2
            .iter()
            .any(|d| d.get("code") == Some(&json!("L0101"))
                && d.get("severity") == Some(&json!(2))
                && d.get("relatedInformation").is_some()),
        "expected L0101 warning with relatedInformation, got: {diags_v2:#?}"
    );
    assert!(
        diags_v2.iter().any(|d| d.get("code") == Some(&json!("L0102"))
            && d.get("severity") == Some(&json!(2))),
        "expected L0102 warning, got: {diags_v2:#?}"
    );

    // Notification 3: fixed file publishes empty diagnostics list.
    let diags_v3 = pubs[2]
        .pointer("/params/diagnostics")
        .and_then(Value::as_array)
        .expect("v3 diagnostics array");
    assert!(
        diags_v3.is_empty(),
        "expected empty diagnostics after fix, got: {diags_v3:#?}"
    );

    // Clean shutdown response.
    let shutdown = find_response(&responses, 2);
    assert_eq!(shutdown.get("result"), Some(&Value::Null));
}

#[test]
fn multifile_pproj_hover_definition_references_and_rename() {
    let proj_dir = tutorial_client_server_dir();
    let client_path = proj_dir.join("PSrc/Client.p");
    let server_path = proj_dir.join("PSrc/Server.p");
    let client_text = std::fs::read_to_string(&client_path).expect("read Client.p");
    let server_text = std::fs::read_to_string(&server_path).expect("read Server.p");

    let root_uri = path_to_uri(&proj_dir.to_string_lossy());
    let client_uri = path_to_uri(&client_path.to_string_lossy());
    let server_uri = path_to_uri(&server_path.to_string_lossy());

    // Positions inside Client.p:
    // 1. `BankServer` in `var server : BankServer;`
    let bank_line_needle = "var server : BankServer;";
    let (bank_line, bank_base_col) = pos_of(&client_text, bank_line_needle);
    let bank_col = bank_base_col + "var server : ".len() as u32;

    // 2. `eWithDrawReq` in `send server, eWithDrawReq,`
    let send_needle = "send server, eWithDrawReq";
    let (ev_line, ev_base_col) = pos_of(&client_text, send_needle);
    let ev_col = ev_base_col + "send server, ".len() as u32;

    // 3. `currentBalance` in `var currentBalance: int;`
    let (bal_line, bal_base_col) = pos_of(&client_text, "var currentBalance: int;");
    let bal_col = bal_base_col + "var ".len() as u32;

    // Expected definition line of `machine BankServer` in Server.p:
    let (srv_def_line, _) = pos_of(&server_text, "machine BankServer");

    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": root_uri, "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": client_uri,
                    "languageId": "p",
                    "version": 1,
                    "text": client_text
                }
            }
        }),
        // Hover on `eWithDrawReq`
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": { "uri": client_uri },
                "position": { "line": ev_line, "character": ev_col }
            }
        }),
        // Hover on `currentBalance`
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/hover",
            "params": {
                "textDocument": { "uri": client_uri },
                "position": { "line": bal_line, "character": bal_col }
            }
        }),
        // Go-to-definition from `BankServer` in Client.p -> Server.p
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/definition",
            "params": {
                "textDocument": { "uri": client_uri },
                "position": { "line": bank_line, "character": bank_col }
            }
        }),
        // Find references of `eWithDrawReq` across the whole ClientServer.pproj
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/references",
            "params": {
                "textDocument": { "uri": client_uri },
                "position": { "line": ev_line, "character": ev_col },
                "context": { "includeDeclaration": true }
            }
        }),
        // prepareRename on `eWithDrawReq`
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "textDocument/prepareRename",
            "params": {
                "textDocument": { "uri": client_uri },
                "position": { "line": ev_line, "character": ev_col }
            }
        }),
        // Workspace rename `eWithDrawReq` -> `eWithdrawRequest`
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "textDocument/rename",
            "params": {
                "textDocument": { "uri": client_uri },
                "position": { "line": ev_line, "character": ev_col },
                "newName": "eWithdrawRequest"
            }
        }),
        // Invalid rename to P keyword `machine` must return JSON-RPC InvalidParams error
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "textDocument/rename",
            "params": {
                "textDocument": { "uri": client_uri },
                "position": { "line": ev_line, "character": ev_col },
                "newName": "machine"
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 9, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);

    // 1. Hover on event shows payload type in Markdown.
    let ev_hover = find_response(&responses, 2);
    let ev_md = ev_hover
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .expect("event hover markdown");
    assert!(
        ev_md.contains("event eWithDrawReq") && ev_md.contains("source: Client"),
        "unexpected event hover: {ev_md}"
    );

    // 2. Hover on variable shows type + field role.
    let var_hover = find_response(&responses, 3);
    let var_md = var_hover
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .expect("var hover markdown");
    assert!(
        var_md.contains("var currentBalance: int") && var_md.contains("Client"),
        "unexpected var hover: {var_md}"
    );

    // 3. Go-to-definition jumps across files from Client.p -> Server.p.
    let def = find_response(&responses, 4);
    assert_eq!(def.pointer("/result/uri"), Some(&json!(server_uri)));
    assert_eq!(
        def.pointer("/result/range/start/line"),
        Some(&json!(srv_def_line))
    );

    // 4. Find references finds cross-file sites in Client.p and Server.p (and specs).
    let refs = find_response(&responses, 5)
        .get("result")
        .and_then(Value::as_array)
        .expect("references array");
    assert!(
        refs.len() >= 4,
        "expected >= 4 cross-file references for eWithDrawReq, got: {refs:#?}"
    );
    assert!(
        refs.iter()
            .any(|loc| loc.get("uri") == Some(&json!(client_uri))),
        "expected reference in Client.p"
    );
    assert!(
        refs.iter()
            .any(|loc| loc.get("uri") == Some(&json!(server_uri))),
        "expected reference in Server.p"
    );

    // 5. prepareRename returns exact placeholder.
    let prep = find_response(&responses, 6);
    assert_eq!(
        prep.pointer("/result/placeholder"),
        Some(&json!("eWithDrawReq"))
    );

    // 6. Workspace rename produces multi-file WorkspaceEdit updating Client.p and Server.p.
    let rename = find_response(&responses, 7);
    let changes = rename
        .pointer("/result/changes")
        .and_then(Value::as_object)
        .expect("WorkspaceEdit changes map");
    assert!(
        changes.len() >= 2,
        "expected multi-file WorkspaceEdit, got: {changes:#?}"
    );
    assert!(changes.contains_key(&client_uri));
    assert!(changes.contains_key(&server_uri));
    for edits in changes.values() {
        for edit in edits.as_array().unwrap() {
            assert_eq!(edit.get("newText"), Some(&json!("eWithdrawRequest")));
        }
    }

    // 7. Invalid keyword rename fails cleanly with JSON-RPC error -32602.
    let bad_rename = find_response(&responses, 8);
    assert_eq!(bad_rename.pointer("/error/code"), Some(&json!(-32602)));
}

#[test]
fn code_actions_typo_and_lint_quickfixes() {
    // Part A: Typo quick-fix (`eWirte` -> `eWrite`).
    let typo_uri = "file:///virtual/p_lsp_ca/typo.p";
    let typo_src = "\
event eWrite: int;
machine M {
    start state S {
        on eWirte do (x: int) {}
    }
}
";
    let (typo_line, typo_col) = pos_of(typo_src, "eWirte");

    // Part B: Lint quick-fixes (`L0102` cold scenario start, `L0101` dead state, `L0103` missing observes).
    let lint_uri = "file:///virtual/p_lsp_ca/lints.p";
    let lint_src = "\
event ePing;
event ePong;
scenario S1 observes ePing {
    start cold state Init {
        on ePing goto Done;
        on ePong do {}
    }
    cold state Done {}
    state Unreachable {}
}
";
    let (init_line, init_col) = pos_of(lint_src, "Init");
    let (epong_line, epong_col) = pos_of(lint_src, "on ePong do {}");
    let (dead_line, dead_col) = pos_of(lint_src, "Unreachable");

    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_ca", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": typo_uri,
                    "languageId": "p",
                    "version": 1,
                    "text": typo_src
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": typo_uri },
                "range": {
                    "start": { "line": typo_line, "character": typo_col },
                    "end": { "line": typo_line, "character": typo_col + 6 }
                }
            }
        }),
        // Close typo file and open lint file so project compiles to Core IR + p-lint.
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didClose",
            "params": { "textDocument": { "uri": typo_uri } }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": lint_uri,
                    "languageId": "p",
                    "version": 1,
                    "text": lint_src
                }
            }
        }),
        // CodeAction for L0102 (start cold state Init)
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": lint_uri },
                "range": {
                    "start": { "line": init_line, "character": init_col },
                    "end": { "line": init_line, "character": init_col + 4 }
                }
            }
        }),
        // CodeAction for L0103 (on ePong not in observes)
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": lint_uri },
                "range": {
                    "start": { "line": epong_line, "character": epong_col },
                    "end": { "line": epong_line, "character": epong_col + 14 }
                }
            }
        }),
        // CodeAction for L0101 (dead state Unreachable)
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": lint_uri },
                "range": {
                    "start": { "line": dead_line, "character": dead_col },
                    "end": { "line": dead_line, "character": dead_col + 11 }
                }
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 6, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);

    // Typo quick-fix replaces `eWirte` with `eWrite`.
    let typo_actions = find_response(&responses, 2)
        .get("result")
        .and_then(Value::as_array)
        .expect("typo actions");
    assert!(
        typo_actions.iter().any(|a| {
            a.get("kind") == Some(&json!("quickfix"))
                && a.pointer(&format!("/edit/changes/{}/0/newText", escape_ptr(typo_uri)))
                    == Some(&json!("eWrite"))
        }),
        "expected typo quick-fix replacing eWirte with eWrite, got: {typo_actions:#?}"
    );

    // L0102 quick-fix changes `cold` to `hot`.
    let l0102_actions = find_response(&responses, 3)
        .get("result")
        .and_then(Value::as_array)
        .expect("L0102 actions");
    assert!(
        l0102_actions.iter().any(|a| {
            a.get("kind") == Some(&json!("quickfix"))
                && a.pointer(&format!("/edit/changes/{}/0/newText", escape_ptr(lint_uri)))
                    == Some(&json!("hot"))
        }),
        "expected L0102 quick-fix replacing cold with hot, got: {l0102_actions:#?}"
    );

    // L0103 quick-fix adds `, ePong` to observes list.
    let l0103_actions = find_response(&responses, 4)
        .get("result")
        .and_then(Value::as_array)
        .expect("L0103 actions");
    assert!(
        l0103_actions.iter().any(|a| {
            a.pointer(&format!("/edit/changes/{}/0/newText", escape_ptr(lint_uri)))
                == Some(&json!(", ePong"))
        }),
        "expected L0103 quick-fix adding ePong to observes, got: {l0103_actions:#?}"
    );

    // L0101 quick-fix offers removing dead state.
    let l0101_actions = find_response(&responses, 5)
        .get("result")
        .and_then(Value::as_array)
        .expect("L0101 actions");
    assert!(
        l0101_actions.iter().any(|a| {
            a.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains("Remove unreachable state"))
                && a.pointer(&format!("/edit/changes/{}/0/newText", escape_ptr(lint_uri)))
                    == Some(&json!(""))
        }),
        "expected L0101 remove dead state quick-fix, got: {l0101_actions:#?}"
    );
}

#[test]
fn formatting_document_symbols_completion_and_lifecycle() {
    let uri = "file:///virtual/p_lsp_feat/sample.p";
    let src = "\
event ePing: int;
enum Status { OK, ERR }
machine Worker {
    var count: int;
    start state Idle {
        on ePing do (v: int) {
            count = count + v;
        }
    }
    fun Helper(): int {
        return count;
    }
}
";
    let (inside_line, inside_col) = pos_of(src, "count = count + v;");

    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_feat", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "p",
                    "version": 1,
                    "text": src
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/formatting",
            "params": {
                "textDocument": { "uri": uri },
                "options": { "tabSize": 4, "insertSpaces": true }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/documentSymbol",
            "params": { "textDocument": { "uri": uri } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": inside_line, "character": inside_col }
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 5, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);

    // 1. Formatting returns a full-document TextEdit.
    let fmt_edits = find_response(&responses, 2)
        .get("result")
        .and_then(Value::as_array)
        .expect("formatting edits");
    assert_eq!(fmt_edits.len(), 1);
    assert_eq!(fmt_edits[0].pointer("/range/start/line"), Some(&json!(0)));
    assert_eq!(
        fmt_edits[0].pointer("/range/start/character"),
        Some(&json!(0))
    );
    assert!(
        fmt_edits[0]
            .get("newText")
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains("machine Worker"))
    );

    // 2. Document symbols include top-level event, enum, machine + nested members.
    let syms = find_response(&responses, 3)
        .get("result")
        .and_then(Value::as_array)
        .expect("document symbols");
    let names: Vec<&str> = syms
        .iter()
        .filter_map(|s| s.get("name").and_then(Value::as_str))
        .collect();
    assert!(names.contains(&"ePing"), "missing ePing in {names:?}");
    assert!(names.contains(&"Status"), "missing Status in {names:?}");
    assert!(names.contains(&"Worker"), "missing Worker in {names:?}");

    let worker = syms
        .iter()
        .find(|s| s.get("name") == Some(&json!("Worker")))
        .unwrap();
    let children: Vec<&str> = worker
        .get("children")
        .and_then(Value::as_array)
        .expect("Worker children")
        .iter()
        .filter_map(|c| c.get("name").and_then(Value::as_str))
        .collect();
    assert!(
        children.contains(&"count"),
        "missing field count in {children:?}"
    );
    assert!(
        children.contains(&"Idle"),
        "missing state Idle in {children:?}"
    );
    assert!(
        children.contains(&"Helper"),
        "missing method Helper in {children:?}"
    );

    // 3. Completion includes symbols in scope (machine, event, state, field, method) + P keywords.
    let comp_items = find_response(&responses, 4)
        .get("result")
        .and_then(Value::as_array)
        .expect("completion items");
    let labels: Vec<&str> = comp_items
        .iter()
        .filter_map(|i| i.get("label").and_then(Value::as_str))
        .collect();
    for expected in [
        "Worker", "ePing", "Idle", "count", "Helper", "Status", "OK", "machine", "send",
    ] {
        assert!(
            labels.contains(&expected),
            "expected completion label '{expected}' in {labels:?}"
        );
    }

    // 4. Shutdown succeeded cleanly.
    assert_eq!(
        find_response(&responses, 5).get("result"),
        Some(&Value::Null)
    );
}

#[test]
fn the_buffer_annotation_has_hover_and_completion() {
    let uri = "file:///virtual/p_lsp_buffer/sample.p";
    let good = "\
machine Disk [buffer = perSender] { start state S {} }
machine Plain { var bag: seq[int]; start state S { entry { bag[0] = 1; } } }
";
    // What is being typed does not parse yet. Each `|` is a cursor.
    let typed = "\
machine A [|
machine B [bu|
machine C [buffer = |
machine D [buffer = per|
machine E [buffer = bag] |
machine F { var xs: seq[int]; start state S { entry { xs[|
";
    let open = |uri: &str, text: &str| {
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument":
                { "uri": uri, "languageId": "p", "version": 1, "text": text } }
        })
    };
    let ask = |id: i64, method: &str, uri: &str, line: u32, character: u32| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": format!("textDocument/{method}"),
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character }
            }
        })
    };
    let mut session = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_buffer", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        open(uri, good),
        ask(2, "hover", uri, 0, 9),
        ask(3, "hover", uri, 1, 9),
    ];
    for (i, line) in typed.lines().enumerate() {
        // One file for each line, so that no line is read as a part of the one before.
        let uri = format!("file:///virtual/p_lsp_buffer/typed{i}.p");
        let cursor = line.find('|').unwrap() as u32;
        session.push(open(&uri, &line.replace('|', "")));
        session.push(ask(10 + i as i64, "completion", &uri, 0, cursor));
    }
    session.push(json!({ "jsonrpc": "2.0", "id": 5, "method": "shutdown", "params": null }));
    session.push(json!({ "jsonrpc": "2.0", "method": "exit", "params": null }));
    let responses = run_session(&session);

    let hover = |id| find_response(&responses, id)["result"].to_string();
    assert!(
        hover(2).contains("machine Disk [buffer = perSender]"),
        "{}",
        hover(2)
    );
    assert!(hover(3).contains("machine Plain"), "{}", hover(3));
    assert!(!hover(3).contains("[buffer"), "{}", hover(3));

    let labels = |id| -> Vec<&str> {
        (find_response(&responses, id)["result"]
            .as_array()
            .unwrap()
            .iter())
        .map(|item| item["label"].as_str().unwrap())
        .collect()
    };
    assert_eq!(labels(10), ["buffer"]);
    assert_eq!(labels(11), ["buffer"]);
    assert_eq!(labels(12), ["queue", "perSender", "bag"]);
    assert_eq!(labels(13), ["queue", "perSender", "bag"]);
    for elsewhere in [14, 15] {
        assert!(labels(elsewhere).contains(&"send"));
        assert!(!labels(elsewhere).contains(&"perSender"));
    }
}

#[test]
fn actions_appear_in_the_outline_and_their_bodies_are_understood() {
    let uri = "file:///virtual/p_lsp_action/sample.p";
    let text = "\
event eReq: int;
machine Client {
    var next: int;
    start state Asking {
        entry {}
        action ask when Below(next) {
            var id: int;
            id = next + 1;
            send this, eReq, id;
        }
        fair action giveUp { goto Done; }
        ignore eReq;
    }
    state Done { ignore eReq; }
    fun Below(n: int): bool { return n < 3; }
}
machine Main { start state S {} }
";
    let doc = json!({ "uri": uri });
    let ask = |id: i64, method: &str, needle: &str| {
        let (line, character) = pos_of(text, needle);
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": format!("textDocument/{method}"),
            "params": {
                "textDocument": doc,
                "position": { "line": line, "character": character },
                "context": { "includeDeclaration": true }
            }
        })
    };
    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_action", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument":
                { "uri": uri, "languageId": "p", "version": 1, "text": text } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/documentSymbol",
            "params": { "textDocument": doc }
        }),
        ask(3, "hover", "Asking"),
        ask(4, "hover", "Done"),
        ask(5, "hover", "id = next"),
        ask(6, "completion", "id = next"),
        ask(7, "definition", "Below(next)"),
        ask(8, "references", "next: int"),
        json!({ "jsonrpc": "2.0", "id": 9, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);
    let result = |id| &find_response(&responses, id)["result"];
    let member = |symbols: &Value, name: &str| -> Value {
        (symbols.as_array().unwrap().iter())
            .find(|s| s["name"] == name)
            .unwrap_or_else(|| panic!("no '{name}' in {symbols}"))
            .clone()
    };

    let client = member(result(2), "Client");
    let asking = member(&client["children"], "Asking");
    let actions: Vec<(&str, &str)> = (asking["children"].as_array().unwrap().iter())
        .map(|a| (a["name"].as_str().unwrap(), a["detail"].as_str().unwrap()))
        .collect();
    assert_eq!(actions, [("ask", "action"), ("giveUp", "fair action")]);
    let (line, character) = pos_of(text, "ask when");
    assert_eq!(
        asking["children"][0]["selectionRange"]["start"],
        json!({ "line": line, "character": character })
    );
    assert!(member(&client["children"], "Done")["children"].is_null());

    let asking = result(3).to_string();
    assert!(asking.contains("actions: `ask, giveUp`"), "{asking}");
    assert!(!result(4).to_string().contains("actions"));

    // Names in the body and in the condition of an action.
    assert!(result(5).to_string().contains("int"), "{}", result(5));
    let labels: Vec<&str> = (result(6).as_array().unwrap().iter())
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    for word in ["next", "Below", "action", "fair", "when"] {
        assert!(labels.contains(&word), "{word} is missing in {labels:?}");
    }
    let (line, _) = pos_of(text, "fun Below");
    assert!(
        (result(7).to_string()).contains(&format!("\"line\":{line}")),
        "{}",
        result(7)
    );
    assert_eq!(result(8).as_array().unwrap().len(), 3);

    // The local variable of the action is a candidate for a name that is typed wrong.
    let title = |actions: &Value| -> Vec<String> {
        (actions.as_array().unwrap().iter())
            .map(|a| a["title"].as_str().unwrap().to_string())
            .collect()
    };
    let wrong = text.replace("eReq, id;", "eReq, idd;");
    let (line, character) = pos_of(&wrong, "idd");
    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_action", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument":
                { "uri": uri, "languageId": "p", "version": 1, "text": wrong } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": doc,
                "range": {
                    "start": { "line": line, "character": character },
                    "end": { "line": line, "character": character + 3 }
                },
                "context": { "diagnostics": [] }
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);
    let titles = title(&find_response(&responses, 2)["result"]);
    assert!(titles.iter().any(|t| t.contains("'id'")), "{titles:?}");
}

#[test]
fn a_machine_without_states_shows_no_state() {
    let uri = "file:///virtual/p_lsp_direct/sample.p";
    let text = "\
event eReq: int;
machine Server {
    var total: int;
    on eReq do (n: int) { total = total + n; }
    fun Total(): int { return total; }
}
machine Main { start state S {} }
";
    let doc = json!({ "uri": uri });
    let ask = |id: i64, method: &str, needle: &str| {
        let (line, character) = pos_of(text, needle);
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": format!("textDocument/{method}"),
            "params": {
                "textDocument": doc,
                "position": { "line": line, "character": character }
            }
        })
    };
    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_direct", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument":
                { "uri": uri, "languageId": "p", "version": 1, "text": text } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/documentSymbol",
            "params": { "textDocument": doc }
        }),
        ask(3, "hover", "Server"),
        ask(4, "hover", "Main"),
        ask(5, "hover", "total + n"),
        ask(6, "completion", "total + n"),
        json!({ "jsonrpc": "2.0", "id": 7, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);
    let result = |id| &find_response(&responses, id)["result"];
    let server = (result(2).as_array().unwrap().iter())
        .find(|s| s["name"] == "Server")
        .unwrap();
    let names: Vec<&str> = (server["children"].as_array().unwrap().iter())
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["total", "Total"]);

    // The name is the machine's, not that of its only state.
    let hover = |id| result(id).to_string();
    assert!(hover(3).contains("machine Server"), "{}", hover(3));
    assert!(!hover(3).contains("state"), "{}", hover(3));
    assert!(hover(4).contains("states: `S`"), "{}", hover(4));
    assert!(hover(5).contains("var total: int"), "{}", hover(5));
    let state_names: Vec<&Value> = (result(6).as_array().unwrap().iter())
        .filter(|item| {
            item["detail"]
                .as_str()
                .is_some_and(|d| d.starts_with("state of"))
        })
        .collect();
    assert!(state_names.is_empty(), "{state_names:?}");
}

/// Escapes `/` and `~` for JSON Pointer lookups (RFC 6901).
#[test]
fn machine_parameters_have_hover_outline_completion_and_rename() {
    let dir = "file:///virtual/p_lsp_params";
    let uri = format!("{dir}/sample.p");
    let text = "\
event eAdd: int;
machine Sum(reader: machine, step: int) [buffer = bag] {
    var total: int;
    on eAdd do (n: int) { total = total + n * step; }
}
machine Plain { start state S { entry (n: int) { } } }
machine Main {
    start state S {
        entry {
            new Sum(reader = this, step = 2);
        }
    }
}
";
    // Each `|` is a cursor. An argument can start at the first five, but not at the others.
    let typed = [
        "new Sum(|);",
        "new Sum(st|);",
        "new Sum(step = 2, |);",
        "new Sum(step = xs[0], re|);",
        "new Sum(step = sizeof(xs), |);",
        "new Sum(step = |);",
        "new Sum(step = sizeof(|));",
        "new Sum(step = 2, reader = this)|;",
        "new Plain(|);",
        "xs[|] = 1;",
        "xs += (0, |);",
    ];
    let open = |uri: &str, text: &str| {
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument":
                { "uri": uri, "languageId": "p", "version": 1, "text": text } }
        })
    };
    let ask = |id: i64, method: &str, uri: &str, (line, character): (u32, u32)| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": format!("textDocument/{method}"),
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "newName": "factor"
            }
        })
    };
    let named_argument = pos_of(text, "step = 2");
    let mut session = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": dir, "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        open(&uri, text),
        ask(2, "documentSymbol", &uri, (0, 0)),
        ask(3, "hover", &uri, pos_of(text, "Sum")),
        ask(4, "hover", &uri, named_argument),
        ask(5, "hover", &uri, pos_of(text, "total + n")),
        ask(6, "definition", &uri, named_argument),
        ask(7, "rename", &uri, named_argument),
        // The declaration is no call.
        ask(8, "completion", &uri, pos_of(text, "step: int")),
    ];
    for (i, line) in typed.iter().enumerate() {
        let uri = format!("{dir}{i}/typed.p");
        let text = text.replace("new Sum(reader = this, step = 2);", line);
        let text = text.replace("        entry {\n", "        entry { var xs: seq[int];\n");
        let cursor = pos_of(&text, "|");
        session.push(open(&uri, &text.replace('|', "")));
        session.push(ask(20 + i as i64, "completion", &uri, cursor));
    }
    session.push(json!({ "jsonrpc": "2.0", "id": 9, "method": "shutdown", "params": null }));
    session.push(json!({ "jsonrpc": "2.0", "method": "exit", "params": null }));
    let responses = run_session(&session);
    let result = |id| &find_response(&responses, id)["result"];

    let sum = (result(2).as_array().unwrap().iter())
        .find(|s| s["name"] == "Sum")
        .unwrap();
    let children: Vec<&str> = (sum["children"].as_array().unwrap().iter())
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(children, ["reader", "step", "total"]);

    let hover = |id| result(id)["contents"]["value"].as_str().unwrap();
    assert!(
        hover(3).contains("machine Sum(reader: machine, step: int) [buffer = bag]"),
        "{}",
        hover(3)
    );
    assert!(!hover(3).contains("payload"), "{}", hover(3));
    assert_eq!(
        hover(4),
        "```p\nstep: int\n```\n\nparameter of machine `Sum`"
    );
    assert_eq!(
        hover(5),
        "```p\nvar total: int\n```\n\nfield of machine `Sum`"
    );

    let (line, character) = pos_of(text, "step: int");
    assert_eq!(
        result(6)["range"]["start"],
        json!({ "line": line, "character": character })
    );
    let edits = result(7)["changes"][&uri].as_array().unwrap();
    let mut places: Vec<(u64, u64)> = (edits.iter())
        .map(|e| {
            assert_eq!(e["newText"], "factor");
            let start = &e["range"]["start"];
            (
                start["line"].as_u64().unwrap(),
                start["character"].as_u64().unwrap(),
            )
        })
        .collect();
    places.sort_unstable();
    let expected = ["step: int", "step; }", "step = 2"]
        .map(|needle| pos_of(text, needle))
        .map(|(line, character)| (u64::from(line), u64::from(character)));
    assert_eq!(places, expected);

    let items = result(8).as_array().unwrap();
    assert!(!items.is_empty());
    assert!(
        (items.iter()).all(|item| !item["label"].as_str().unwrap().ends_with(" =")),
        "{items:?}"
    );

    for (i, line) in typed.iter().enumerate() {
        let items = result(20 + i as i64).as_array().unwrap();
        let named: Vec<(&str, &str)> = (items.iter())
            .filter(|item| item["label"].as_str().unwrap().ends_with(" ="))
            .map(|item| {
                (
                    item["label"].as_str().unwrap(),
                    item["detail"].as_str().unwrap(),
                )
            })
            .collect();
        let expected: &[(&str, &str)] = if i < 5 {
            &[("reader =", "Sum: machine"), ("step =", "Sum: int")]
        } else {
            &[]
        };
        assert_eq!(named, expected, "{line}");
    }
}

#[test]
fn test_blocks_have_hover_completion_definition_and_rename() {
    let dir = "file:///virtual/p_lsp_tests";
    let uri = format!("{dir}/sample.p");
    let text = "\
event eSum: int;
machine Driver(count: int, fast: bool) {
    entry { announce eSum, count; }
}
spec AtMost(most: int) observes eSum {
    on eSum do (n: int) { assert n <= most; }
}
spec Quiet observes eSum { ignore eSum; }
test tcSum(n: int in [1, 2], f: bool in [true]) where n > 0 {
    system { Driver };
    main Driver(fast = f, count = n);
    check AtMost(n + 1), Quiet, AtMost(most = 3);
}
test tcPlain { system { Driver }; main Driver(1, true); }
";
    let driver: &[(&str, &str)] = &[("count =", "Driver: int"), ("fast =", "Driver: bool")];
    let at_most: &[(&str, &str)] = &[("most =", "AtMost: int")];
    // Each `|` is a cursor, with the argument names that can start there.
    let typed = [
        ("main Driver(|);", driver),
        ("main Driver(count = 1, |);", driver),
        ("main Driver(count = Max(1, 2), fa|);", driver),
        ("check AtMost(|);", at_most),
        ("check Quiet, AtMost(|);", at_most),
        ("check AtMost(Max(1, 2)), Quiet, AtMost(mo|);", at_most),
        ("check AtMost(most = |);", &[]),
        ("check Quiet(|);", &[]),
        ("check AtMost(Max(|", &[]),
        ("main Max(|", &[]),
        ("main Driver(1, true); Driver(|", &[]),
        ("check Quiet; AtMost(|", &[]),
    ];
    let open = |uri: &str, text: &str| {
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument":
                { "uri": uri, "languageId": "p", "version": 1, "text": text } }
        })
    };
    let ask = |id: i64, method: &str, uri: &str, (line, character): (u32, u32)| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": format!("textDocument/{method}"),
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "newName": "size"
            }
        })
    };
    let mut session = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": dir, "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        open(&uri, text),
        ask(2, "hover", &uri, pos_of(text, "tcSum")),
        ask(3, "hover", &uri, pos_of(text, "tcPlain")),
        ask(4, "hover", &uri, pos_of(text, "n + 1")),
        ask(5, "hover", &uri, pos_of(text, "most = 3")),
        ask(6, "definition", &uri, pos_of(text, "Quiet, AtMost")),
        ask(7, "definition", &uri, pos_of(text, "Driver(fast")),
        ask(8, "rename", &uri, pos_of(text, "n: int in")),
        ask(9, "hover", &uri, pos_of(text, "AtMost(most: int)")),
    ];
    for (i, (line, _)) in typed.iter().enumerate() {
        let uri = format!("{dir}{i}/typed.p");
        let text = format!("{text}test tcTyped {{\n    {line}\n");
        let cursor = pos_of(&text, "|");
        session.push(open(&uri, &text.replace('|', "")));
        session.push(ask(20 + i as i64, "completion", &uri, cursor));
    }
    session.push(json!({ "jsonrpc": "2.0", "id": 10, "method": "shutdown", "params": null }));
    session.push(json!({ "jsonrpc": "2.0", "method": "exit", "params": null }));
    let responses = run_session(&session);
    let result = |id| &find_response(&responses, id)["result"];

    let hover = |id| result(id)["contents"]["value"].as_str().unwrap();
    assert_eq!(
        hover(2),
        "```p\ntest tcSum(n: int, f: bool)\n```\n\nstarts with `Driver` · checks `AtMost`, `Quiet`"
    );
    assert_eq!(hover(3), "```p\ntest tcPlain\n```\n\nstarts with `Driver`");
    assert_eq!(hover(4), "```p\nn: int\n```\n\nparameter of test `tcSum`");
    assert_eq!(
        hover(5),
        "```p\nmost: int\n```\n\nparameter of spec `AtMost`"
    );
    assert!(
        hover(9).contains("spec AtMost(most: int) observes eSum"),
        "{}",
        hover(9)
    );
    for (id, declared) in [(6, "Quiet observes"), (7, "Driver(count: int")] {
        let (line, character) = pos_of(text, declared);
        assert_eq!(
            result(id)["range"]["start"],
            json!({ "line": line, "character": character })
        );
    }
    let mut places: Vec<(u64, u64)> = (result(8)["changes"][&uri].as_array().unwrap().iter())
        .map(|e| {
            let start = &e["range"]["start"];
            (
                start["line"].as_u64().unwrap(),
                start["character"].as_u64().unwrap(),
            )
        })
        .collect();
    places.sort_unstable();
    let expected = ["n: int in", "n > 0", "n);", "n + 1"]
        .map(|needle| pos_of(text, needle))
        .map(|(line, character)| (u64::from(line), u64::from(character)));
    assert_eq!(places, expected);

    for (i, (line, expected)) in typed.iter().enumerate() {
        let items = result(20 + i as i64).as_array().unwrap();
        let named: Vec<(&str, &str)> = (items.iter())
            .filter(|item| item["label"].as_str().unwrap().ends_with(" ="))
            .map(|item| {
                (
                    item["label"].as_str().unwrap(),
                    item["detail"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(&named, expected, "{line}");
    }
}

#[test]
fn spec_groups_and_modules_have_hover_definition_rename_and_symbols() {
    let uri = "file:///virtual/p_lsp_groups/sample.p";
    let text = "\
event eGo: int;
machine Server(size: int) { ignore eGo; }
machine Fake(size: int) { ignore eGo; }
machine Driver { entry { send new Server(1), eGo, 2; } }
spec AtMost(most: int) observes eGo { ignore eGo; }
spec Quiet observes eGo { ignore eGo; }
specs Safety = Quiet, AtMost(3);
module Servers = { Server };
module Faked = replace Server with Fake in Servers;
test tcSome {
    system union Faked, { Driver };
    main Driver;
    check Safety in { Driver };
}
test tcOther { system union Servers, { Driver }; main Driver; check Safety; }
";
    let ask = |id: i64, method: &str, needle: &str, new_name: &str| {
        let (line, character) = pos_of(text, needle);
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": format!("textDocument/{method}"),
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "newName": new_name
            }
        })
    };
    let typed_uri = "file:///virtual/p_lsp_typed/typed.p";
    let typed = format!("{text}specs Typed = Quiet, AtMost(|");
    let (line, character) = pos_of(&typed, "|");
    let open = |uri: &str, text: &str| {
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument":
                { "uri": uri, "languageId": "p", "version": 1, "text": text } }
        })
    };
    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_groups", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        open(uri, text),
        ask(2, "hover", "Safety in", ""),
        ask(3, "definition", "Safety in", ""),
        ask(4, "rename", "Safety = ", "Checks"),
        ask(5, "rename", "Safety = ", "Quiet"),
        ask(6, "rename", "Quiet observes", "Safety"),
        ask(7, "definition", "Fake in", ""),
        ask(8, "rename", "Server(size", "Host"),
        ask(9, "rename", "Servers = ", "Hosts"),
        ask(10, "documentSymbol", "event", ""),
        ask(11, "completion", "test tcSome", ""),
        ask(12, "rename", "Quiet observes", "Calm"),
        open(typed_uri, &typed.replace('|', "")),
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": typed_uri },
                "position": { "line": line, "character": character }
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 14, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);
    let result = |id| &find_response(&responses, id)["result"];
    assert_eq!(
        result(2)["contents"]["value"],
        "```p\nspecs Safety = Quiet, AtMost;\n```"
    );
    for (id, declared) in [(3, "Safety = "), (7, "Fake(size")] {
        let (line, character) = pos_of(text, declared);
        assert_eq!(
            result(id)["range"]["start"],
            json!({ "line": line, "character": character })
        );
    }
    let renamed = |id| {
        let mut places: Vec<(u64, u64)> = (result(id)["changes"][uri].as_array().unwrap().iter())
            .map(|e| {
                let start = &e["range"]["start"];
                (
                    start["line"].as_u64().unwrap(),
                    start["character"].as_u64().unwrap(),
                )
            })
            .collect();
        places.sort_unstable();
        places
    };
    let at = |needles: &[&str]| -> Vec<(u64, u64)> {
        (needles.iter())
            .map(|needle| pos_of(text, needle))
            .map(|(line, character)| (u64::from(line), u64::from(character)))
            .collect()
    };
    assert_eq!(renamed(4), at(&["Safety = ", "Safety in", "Safety; }"]));
    assert_eq!(
        renamed(8),
        at(&["Server(size", "Server(1)", "Server };", "Server with"])
    );
    assert_eq!(
        renamed(9),
        at(&["Servers = ", "Servers;", "Servers, { Driver"])
    );
    assert_eq!(renamed(12), at(&["Quiet observes", "Quiet, AtMost(3)"]));
    for (id, message) in [
        (5, "machine 'Quiet' is already declared"),
        (6, "spec group 'Safety' is already declared"),
    ] {
        let error = find_response(&responses, id)["error"]["message"].to_string();
        assert!(error.contains(message), "{error}");
    }
    let symbols = result(10).as_array().unwrap();
    let group = (symbols.iter()).find(|s| s["name"] == "Safety").unwrap();
    assert_eq!(group["detail"], "specs");
    let details = |id: i64, label: &str| -> Vec<Value> {
        (result(id).as_array().unwrap().iter())
            .filter(|item| item["label"] == label)
            .map(|item| item["detail"].clone())
            .collect()
    };
    assert_eq!(details(11, "Safety"), [json!("specs")]);
    assert_eq!(details(11, "specs").len(), 1);
    assert_eq!(details(11, "replace").len(), 1);
    assert_eq!(details(13, "most ="), [json!("AtMost: int")]);
}

#[test]
fn constants_enum_values_and_switch_have_hover_definition_rename_and_symbols() {
    let uri = "file:///virtual/p_lsp_constants/sample.p";
    let text = "\
enum Color { RED, GREEN }
enum Light { GREEN, YELLOW }
const N: int = 2 * 2;
const NAMES = {1: \"a\"};
const PAIR = (color = Color.GREEN, n = -N, all = [1.5]);
event eGo: Color;
machine M {
    var light: Light;
    var top: int = N + 1;
    entry {
        light = GREEN;
        switch (light) {
            case Light.GREEN { var inner = N; top = inner; }
            case YELLOW { receive { case eGo (c) {} } }
        }
    }
    on eGo do (color) { assert color == RED; }
}
test tcA(n: int in [N, 9]) where (n > N) { system { M }; main M; }
const MAYBE: seq[option[int]] = [none, 4];
";
    let ask = |id: i64, method: &str, (line, character): (u32, u32), new_name: &str| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": format!("textDocument/{method}"),
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "newName": new_name
            }
        })
    };
    let at = |needle: &str| pos_of(text, needle);
    // The place in the middle of a text.
    let after = |before: &str, needle: &str| {
        let (line, character) = pos_of(text, &format!("{before}{needle}"));
        (line, character + before.len() as u32)
    };
    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_constants", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument":
                { "uri": uri, "languageId": "p", "version": 1, "text": text } }
        }),
        ask(2, "hover", at("N + 1"), ""),
        ask(3, "hover", at("NAMES"), ""),
        ask(4, "hover", at("PAIR"), ""),
        ask(5, "definition", at("N + 1"), ""),
        ask(6, "definition", after("light = ", "GREEN"), ""),
        ask(7, "definition", after("Color.", "GREEN"), ""),
        ask(8, "definition", after("case ", "Light.GREEN"), ""),
        ask(9, "hover", after("do (", "color)"), ""),
        ask(10, "rename", at("N: int"), "SIZE"),
        ask(11, "rename", at("N: int"), "RED"),
        ask(12, "rename", at("N: int"), "inner"),
        ask(13, "rename", at("NAMES"), "PAIR"),
        ask(14, "rename", at("top: int"), "N"),
        ask(15, "rename", after("enum ", "Light"), "Lamp"),
        ask(16, "rename", after("Light { ", "GREEN"), "BLUE"),
        ask(17, "rename", after("event ", "eGo"), "N"),
        ask(18, "documentSymbol", (0, 0), ""),
        ask(19, "completion", at("light = GREEN"), ""),
        ask(20, "rename", at("inner = N"), "NAMES"),
        ask(21, "hover", at("MAYBE"), ""),
        json!({ "jsonrpc": "2.0", "id": 22, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);
    let result = |id| &find_response(&responses, id)["result"];
    for (id, shown) in [
        (21, "const MAYBE: seq[option[int]] = [none, 4];"),
        (2, "const N: int = 4;"),
        (3, "const NAMES: map[int, string] = {1: \"a\"};"),
        (
            4,
            "const PAIR: (color: Color, n: int, all: seq[float]) = (color = Color.GREEN, n = -4, all = [1.5]);",
        ),
    ] {
        let value = &result(id)["contents"]["value"];
        assert_eq!(value, &json!(format!("```p\n{shown}\n```")));
    }
    assert!(
        result(9)["contents"]["value"]
            .to_string()
            .contains("color: Color")
    );
    for (id, (line, character)) in [
        (5, at("N: int")),
        (6, after("Light { ", "GREEN")),
        (7, after("Color { RED, ", "GREEN")),
        (8, after("enum ", "Light")),
    ] {
        assert_eq!(
            result(id)["range"]["start"],
            json!({ "line": line, "character": character }),
            "{id}"
        );
    }
    let renamed = |id| {
        let mut places: Vec<(u64, u64)> = (result(id)["changes"][uri].as_array().unwrap().iter())
            .map(|e| {
                let start = &e["range"]["start"];
                (
                    start["line"].as_u64().unwrap(),
                    start["character"].as_u64().unwrap(),
                )
            })
            .collect();
        places.sort_unstable();
        places
    };
    let places = |expected: &[(u32, u32)]| -> Vec<(u64, u64)> {
        (expected.iter())
            .map(|&(line, character)| (u64::from(line), u64::from(character)))
            .collect()
    };
    assert_eq!(
        renamed(10),
        places(&[
            at("N: int"),
            after("n = -", "N"),
            at("N + 1"),
            after("inner = ", "N"),
            after("int in [", "N"),
            after("n > ", "N"),
        ])
    );
    assert_eq!(
        renamed(15),
        places(&[
            after("enum ", "Light"),
            after("light: ", "Light"),
            after("case ", "Light.GREEN"),
        ])
    );
    assert_eq!(
        renamed(16),
        places(&[
            after("Light { ", "GREEN"),
            after("light = ", "GREEN"),
            after("case Light.", "GREEN"),
        ])
    );
    for (id, message) in [
        (11, "enum element 'RED' is already declared"),
        (12, "a variable is already called 'inner'"),
        (13, "constant 'PAIR' is already declared"),
        (14, "constant 'N' is already declared"),
        (17, "constant 'N' is already declared"),
        (20, "constant 'NAMES' is already declared"),
    ] {
        let error = find_response(&responses, id)["error"]["message"].to_string();
        assert!(error.contains(message), "{error}");
    }
    let symbols = result(18).as_array().unwrap();
    let constant = (symbols.iter()).find(|s| s["name"] == "N").unwrap();
    assert_eq!(constant["detail"], "const");
    let details = |label: &str| -> Vec<Value> {
        (result(19).as_array().unwrap().iter())
            .filter(|item| item["label"] == label)
            .map(|item| item["detail"].clone())
            .collect()
    };
    assert_eq!(details("NAMES"), [json!("map[int, string]")]);
    assert_eq!(details("switch").len(), 1);
    assert_eq!(details("const").len(), 1);
    assert_eq!(details("all").len(), 1);
}

#[test]
fn values_in_strings_ifs_and_with_have_hover_definition_and_rename() {
    let uri = "file:///virtual/p_lsp_values/sample.p";
    let text = "\
type tReq = (id: int, name: string);
machine M {
    var req: tReq;
    entry {
        var count = 3;
        req = if (count > 1) req with (id = count) else req;
        print f\"é {count + 1} of {if (count > 2) req.id else Twice(count)} {{count}}\";
    }
    fun Twice(n: int): int { return n * 2; }
}
";
    let ask = |id: i64, method: &str, (line, character): (u32, u32), new_name: &str| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": format!("textDocument/{method}"),
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "newName": new_name
            }
        })
    };
    let at = |needle: &str| pos_of(text, needle);
    let after = |before: &str, needle: &str| {
        let (line, character) = pos_of(text, &format!("{before}{needle}"));
        (line, character + before.encode_utf16().count() as u32)
    };
    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_values", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument":
                { "uri": uri, "languageId": "p", "version": 1, "text": text } }
        }),
        ask(2, "hover", at("count + 1"), ""),
        ask(3, "hover", after("with (", "id = "), ""),
        ask(4, "definition", at("Twice(count)"), ""),
        ask(5, "rename", at("count = 3"), "total"),
        json!({ "jsonrpc": "2.0", "id": 6, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);
    let result = |id| &find_response(&responses, id)["result"];
    for (id, shown) in [
        (2, "```p\nvar count: int\n```\n\nlocal variable"),
        (3, "```p\nint\n```"),
    ] {
        assert_eq!(result(id)["contents"]["value"], shown, "{id}");
    }
    let (line, character) = at("Twice(n: int)");
    assert_eq!(
        result(4)["range"]["start"],
        json!({ "line": line, "character": character })
    );
    let mut places: Vec<(u64, u64)> = (result(5)["changes"][uri].as_array().unwrap().iter())
        .map(|e| {
            let start = &e["range"]["start"];
            (
                start["line"].as_u64().unwrap(),
                start["character"].as_u64().unwrap(),
            )
        })
        .collect();
    places.sort_unstable();
    let expected = [
        at("count = 3"),
        after("if (", "count > 1"),
        after("id = ", "count)"),
        at("count + 1"),
        after("if (", "count > 2"),
        after("Twice(", "count)"),
    ];
    let expected = expected.map(|(l, c)| (u64::from(l), u64::from(c)));
    assert_eq!(places, expected);
}

fn escape_ptr(seg: &str) -> String {
    seg.replace('~', "~0").replace('/', "~1")
}

#[test]
fn incremental_did_change_state_hover_and_dead_stmt_quickfix() {
    let uri = "file:///virtual/p_lsp_inc/inc.p";
    let initial = "\
event eGo;
spec Monitor observes eGo {
    start hot state Waiting {
        on eGo do {
            return;
            assert true;
        }
    }
    cold state Done {}
}
";
    let (waiting_line, waiting_col) = pos_of(initial, "Waiting");
    let (dead_stmt_line, dead_stmt_col) = pos_of(initial, "assert true;");

    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_inc", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "p",
                    "version": 1,
                    "text": initial
                }
            }
        }),
        // Hover on `Waiting` shows `start hot state Waiting`
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": waiting_line, "character": waiting_col }
            }
        }),
        // CodeAction on unreachable `assert true;` after `return;`
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": uri },
                "range": {
                    "start": { "line": dead_stmt_line, "character": dead_stmt_col },
                    "end": { "line": dead_stmt_line, "character": dead_stmt_col + 12 }
                }
            }
        }),
        // Incremental didChange removing `assert true;`
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 2 },
                "contentChanges": [{
                    "range": {
                        "start": { "line": dead_stmt_line, "character": dead_stmt_col },
                        "end": { "line": dead_stmt_line, "character": dead_stmt_col + 12 }
                    },
                    "text": ""
                }]
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 4, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);

    let hover_md = find_response(&responses, 2)
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .expect("state hover markdown");
    assert!(
        hover_md.contains("start hot state Waiting") && hover_md.contains("Monitor"),
        "unexpected state hover: {hover_md}"
    );

    let actions = find_response(&responses, 3)
        .get("result")
        .and_then(Value::as_array)
        .expect("dead stmt actions");
    assert!(
        actions.iter().any(|a| {
            a.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains("Remove unreachable statement"))
        }),
        "expected Remove unreachable statement quickfix, got: {actions:#?}"
    );

    // After incremental removal of `assert true;`, L0103 should disappear (only L0101 on Done remains).
    let pubs = published_for_uri(&responses, uri);
    assert_eq!(pubs.len(), 2);
    let diags_after = pubs[1]
        .pointer("/params/diagnostics")
        .and_then(Value::as_array)
        .expect("diagnostics after incremental edit");
    assert!(
        !diags_after
            .iter()
            .any(|d| d.get("code") == Some(&json!("L0103"))),
        "L0103 should be cleared after incremental edit, got: {diags_after:#?}"
    );
}

#[test]
fn lifecycle_errors_exit_code_and_malformed_json_recovery() {
    use p_lsp::protocol::{error_codes, read_message, write_message};
    use p_lsp::run_stdio_server_with_exit_code;

    // 1. Pre-init notification ignored, duplicate initialize rejected (-32600), incremental sync
    //    advertised as `change: 2`, post-shutdown request rejected (-32600), graceful exit -> 0.
    let mut input = Vec::new();
    let msgs = [
        // Pre-init notification must be ignored silently (no publishDiagnostics!).
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///virtual/preinit/a.p",
                    "languageId": "p",
                    "version": 1,
                    "text": "broken syntax {"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_life", "capabilities": {} }
        }),
        // Duplicate initialize -> INVALID_REQUEST (-32600)
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_life", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": null }),
        // Request after shutdown -> INVALID_REQUEST (-32600)
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/documentSymbol",
            "params": { "textDocument": { "uri": "file:///virtual/p_lsp_life/a.p" } }
        }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ];
    for m in &msgs {
        write_message(&mut input, m).unwrap();
    }
    let mut out = Vec::new();
    let code = run_stdio_server_with_exit_code(std::io::Cursor::new(input), &mut out).unwrap();
    assert_eq!(code, 0, "exit after shutdown must return exit code 0");

    let mut cursor = std::io::Cursor::new(out);
    let mut responses = Vec::new();
    while let Some(m) = read_message(&mut cursor).unwrap() {
        responses.push(m);
    }
    // Pre-init didOpen produced zero publishDiagnostics notifications.
    assert!(
        !responses
            .iter()
            .any(|m| m.get("method") == Some(&json!("textDocument/publishDiagnostics"))),
        "pre-init didOpen notification must be ignored"
    );
    assert_eq!(
        find_response(&responses, 1).pointer("/result/capabilities/textDocumentSync/change"),
        Some(&json!(2)),
        "server must advertise incremental sync (change: 2)"
    );
    assert_eq!(
        find_response(&responses, 2).pointer("/error/code"),
        Some(&json!(error_codes::INVALID_REQUEST)),
        "duplicate initialize must return INVALID_REQUEST (-32600)"
    );
    assert_eq!(
        find_response(&responses, 4).pointer("/error/code"),
        Some(&json!(error_codes::INVALID_REQUEST)),
        "request after shutdown must return INVALID_REQUEST (-32600)"
    );

    // 2. `exit` without prior `shutdown` must return exit code 1 (LSP 3.17 §3.1.2).
    let mut ungraceful_in = Vec::new();
    write_message(
        &mut ungraceful_in,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "capabilities": {} }
        }),
    )
    .unwrap();
    write_message(
        &mut ungraceful_in,
        &json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    )
    .unwrap();
    let mut ungraceful_out = Vec::new();
    let ungraceful_code =
        run_stdio_server_with_exit_code(std::io::Cursor::new(ungraceful_in), &mut ungraceful_out)
            .unwrap();
    assert_eq!(
        ungraceful_code, 1,
        "exit without prior shutdown must return exit code 1"
    );

    // 3. Malformed JSON body replies with PARSE_ERROR (-32700) non-fatally and server recovers!
    let mut bad_in = Vec::new();
    let bad_body = b"{not valid json";
    bad_in.extend_from_slice(format!("Content-Length: {}\r\n\r\n", bad_body.len()).as_bytes());
    bad_in.extend_from_slice(bad_body);
    write_message(
        &mut bad_in,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "initialize",
            "params": { "capabilities": {} }
        }),
    )
    .unwrap();
    write_message(
        &mut bad_in,
        &json!({ "jsonrpc": "2.0", "id": 11, "method": "shutdown", "params": null }),
    )
    .unwrap();
    write_message(
        &mut bad_in,
        &json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    )
    .unwrap();

    let mut bad_out = Vec::new();
    let bad_code =
        run_stdio_server_with_exit_code(std::io::Cursor::new(bad_in), &mut bad_out).unwrap();
    assert_eq!(bad_code, 0);
    let mut bad_cur = std::io::Cursor::new(bad_out);
    let mut bad_resps = Vec::new();
    while let Some(m) = read_message(&mut bad_cur).unwrap() {
        bad_resps.push(m);
    }
    assert_eq!(
        bad_resps[0].pointer("/error/code"),
        Some(&json!(error_codes::PARSE_ERROR)),
        "malformed JSON must yield PARSE_ERROR (-32700)"
    );
    assert_eq!(
        bad_resps[0].get("id"),
        Some(&Value::Null),
        "PARSE_ERROR response id must be null"
    );
    assert!(
        find_response(&bad_resps, 10).get("result").is_some(),
        "server must continue handling valid requests after PARSE_ERROR"
    );
}

/// Applies a single LSP `TextEdit` JSON object to `src` and returns the edited source string.
fn apply_lsp_edit(src: &str, edit: &Value) -> String {
    let sf = p_span::SourceFile::new(p_span::FileId(0), "edit.p".to_string(), src.to_string());
    let start = p_lsp::protocol::Position {
        line: edit.pointer("/range/start/line").unwrap().as_u64().unwrap() as u32,
        character: edit
            .pointer("/range/start/character")
            .unwrap()
            .as_u64()
            .unwrap() as u32,
    };
    let end = p_lsp::protocol::Position {
        line: edit.pointer("/range/end/line").unwrap().as_u64().unwrap() as u32,
        character: edit
            .pointer("/range/end/character")
            .unwrap()
            .as_u64()
            .unwrap() as u32,
    };
    let s_off = p_lsp::protocol::position_to_offset(&sf, start) as usize;
    let e_off = p_lsp::protocol::position_to_offset(&sf, end) as usize;
    let new_text = edit.get("newText").unwrap().as_str().unwrap();
    let mut out = src.to_string();
    out.replace_range(s_off..e_off, new_text);
    out
}

#[test]
fn fa6_01_bounded_content_length_and_header_dos_rejection() {
    use p_lsp::protocol::{
        MAX_CONTENT_LENGTH, MAX_HEADER_LINE_BYTES, MAX_HEADERS, read_message_outcome,
    };

    // 1. Oversized Content-Length (> 64 MiB) is rejected immediately without allocating.
    let huge = format!("Content-Length: {}\r\n\r\n", MAX_CONTENT_LENGTH + 1);
    let err = read_message_outcome(&mut Cursor::new(huge.as_bytes())).unwrap_err();
    assert!(
        err.contains("exceeds maximum"),
        "expected max content length error, got: {err}"
    );

    // Extreme usize-fitting Content-Length (e.g. 999 GiB) must also fail cleanly with zero OOM.
    let extreme = b"Content-Length: 999999999999\r\n\r\n";
    let err = read_message_outcome(&mut Cursor::new(&extreme[..])).unwrap_err();
    assert!(
        err.contains("exceeds maximum") || err.contains("invalid Content-Length"),
        "unexpected error for extreme Content-Length: {err}"
    );

    // 2. Unterminated header line exceeding MAX_HEADER_LINE_BYTES is rejected cleanly.
    let long_header = vec![b'A'; MAX_HEADER_LINE_BYTES + 128];
    let err = read_message_outcome(&mut Cursor::new(long_header)).unwrap_err();
    assert!(
        err.contains("header line exceeds maximum"),
        "expected max header line error, got: {err}"
    );

    // 3. Excessive header count (> MAX_HEADERS) is rejected cleanly.
    let mut many_headers = String::new();
    for i in 0..=MAX_HEADERS {
        many_headers.push_str(&format!("X-Pad-{i}: val\r\n"));
    }
    many_headers.push_str("Content-Length: 2\r\n\r\n{}");
    let err = read_message_outcome(&mut Cursor::new(many_headers.as_bytes())).unwrap_err();
    assert!(
        err.contains("exceeds maximum of"),
        "expected max header count error, got: {err}"
    );

    // 4. Duplicate conflicting Content-Length headers are rejected cleanly.
    let conflicting = b"Content-Length: 10\r\nContent-Length: 20\r\n\r\n{}";
    let err = read_message_outcome(&mut Cursor::new(&conflicting[..])).unwrap_err();
    assert!(
        err.contains("conflicting duplicate Content-Length"),
        "expected conflicting Content-Length error, got: {err}"
    );
}

#[test]
fn fa6_02_jsonrpc_2_0_dispatch_validation() {
    use p_lsp::protocol::error_codes;

    let responses = run_session(&[
        // 1. Batch array (non-object) must emit INVALID_REQUEST (-32600) with id=null.
        json!([]),
        // 2. Scalar (non-object) must emit INVALID_REQUEST (-32600) with id=null.
        json!(42),
        // 3. Wrong jsonrpc version must emit INVALID_REQUEST (-32600) echoing valid id=10.
        json!({ "jsonrpc": "1.0", "id": 10, "method": "initialize", "params": {} }),
        // 4. Invalid id types (object, array, bool) must emit INVALID_REQUEST (-32600) with id=null.
        json!({ "jsonrpc": "2.0", "id": { "bad": 1 }, "method": "initialize", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": [1], "method": "initialize", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": true, "method": "initialize", "params": {} }),
        // 5. Client responses (no `method`, with `result` or `error`) MUST be silently ignored!
        json!({ "jsonrpc": "2.0", "id": 777, "result": null }),
        json!({ "jsonrpc": "2.0", "id": 778, "error": { "code": -1, "message": "client err" } }),
        // 6. Initialize + shutdown + exit to verify server stays healthy.
        json!({
            "jsonrpc": "2.0",
            "id": "init-ok",
            "method": "initialize",
            "params": { "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);

    // Verify client responses 777 & 778 produced NO bogus error response.
    assert!(
        !responses
            .iter()
            .any(|m| m.get("id") == Some(&json!(777)) || m.get("id") == Some(&json!(778))),
        "client responses must be silently ignored, got: {responses:#?}"
    );

    // Expect exactly 6 INVALID_REQUEST responses (batch, scalar, bad jsonrpc, 3 bad ids)
    // plus 2 valid responses (initialize with string id, shutdown).
    let invalid_reqs: Vec<&Value> = responses
        .iter()
        .filter(|m| m.pointer("/error/code") == Some(&json!(error_codes::INVALID_REQUEST)))
        .collect();
    assert_eq!(
        invalid_reqs.len(),
        6,
        "expected 6 INVALID_REQUEST errors, got: {responses:#?}"
    );
    assert!(
        invalid_reqs.iter().any(|m| m.get("id") == Some(&json!(10))),
        "bad jsonrpc with valid id=10 should echo id=10"
    );
    assert_eq!(
        invalid_reqs
            .iter()
            .filter(|m| m.get("id") == Some(&Value::Null))
            .count(),
        5,
        "non-objects and bad id types must return id=null"
    );

    // String id initialize succeeded cleanly.
    let init = responses
        .iter()
        .find(|m| m.get("id") == Some(&json!("init-ok")))
        .expect("string id initialize response");
    assert!(init.get("result").is_some());
}

#[test]
fn fa6_03_quickfix_syntactic_validity_via_p_syntax_parse() {
    // 1. Single-line `on eA do { return; x = 1; }` -> comment-out quickfix must not comment out `}`.
    let inline_uri = "file:///virtual/p_lsp_fa6_03/inline.p";
    let inline_src = "\
event eA;
machine M {
    var x: int;
    start state S {
        on eA do { return; x = 1; }
    }
}
";
    let (stmt_line, stmt_col) = pos_of(inline_src, "x = 1;");

    // 2. L0102 missing accepting cold state when `state Done` already exists -> picks `Done1`!
    let done_uri = "file:///virtual/p_lsp_fa6_03/done_collision.p";
    let done_src = "\
event eGo;
scenario S observes eGo {
    start hot state Done {
        on eGo do {}
    }
}
";
    let (scen_line, scen_col) = pos_of(done_src, "scenario S");
    let scen_name_col = scen_col + "scenario ".len() as u32;

    // 3. L0103 multi-event handler `on ePing, ePong do {}` where only `ePong` is unreachable.
    let multi_uri = "file:///virtual/p_lsp_fa6_03/multi_ev.p";
    let multi_src = "\
event ePing;
event ePong;
scenario Mon observes ePing {
    start hot state S {
        on ePing, ePong do {}
        on ePing goto End;
    }
    cold state End {}
}
";
    // Note: use a single handler `on ePing, ePong goto End;` so ePing isn't duplicated.
    let multi_src_clean = "\
event ePing;
event ePong;
scenario Mon observes ePing {
    start hot state S {
        on ePing, ePong goto End;
    }
    cold state End {}
}
";
    let _ = multi_src;
    let (multi_line, multi_col) = pos_of(multi_src_clean, "on ePing, ePong goto End;");

    // 4. L0103 single-case `receive { case eNever: {} }` must NEVER offer empty `receive { }`.
    let recv_uri = "file:///virtual/p_lsp_fa6_03/single_recv.p";
    let recv_src = "\
event eGood;
event eNever;
machine Main {
    receives eGood;
    start state S {
        entry {
            send this, eGood;
            receive {
                case eNever: {}
            }
        }
        on eGood do {}
    }
}
test tcMain [main = Main] : { Main };
";
    let (recv_line, recv_col) = pos_of(recv_src, "case eNever: {}");

    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_fa6_03", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        // Test 1: inline comment-out
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": inline_uri, "languageId": "p", "version": 1, "text": inline_src } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": inline_uri },
                "range": {
                    "start": { "line": stmt_line, "character": stmt_col },
                    "end": { "line": stmt_line, "character": stmt_col + 6 }
                }
            }
        }),
        json!({ "jsonrpc": "2.0", "method": "textDocument/didClose", "params": { "textDocument": { "uri": inline_uri } } }),
        // Test 2: L0102 Done collision
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": done_uri, "languageId": "p", "version": 1, "text": done_src } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": done_uri },
                "range": {
                    "start": { "line": scen_line, "character": scen_name_col },
                    "end": { "line": scen_line, "character": scen_name_col + 1 }
                }
            }
        }),
        json!({ "jsonrpc": "2.0", "method": "textDocument/didClose", "params": { "textDocument": { "uri": done_uri } } }),
        // Test 3: L0103 multi-event handler
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": multi_uri, "languageId": "p", "version": 1, "text": multi_src_clean } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": multi_uri },
                "range": {
                    "start": { "line": multi_line, "character": multi_col },
                    "end": { "line": multi_line, "character": multi_col + 25 }
                }
            }
        }),
        json!({ "jsonrpc": "2.0", "method": "textDocument/didClose", "params": { "textDocument": { "uri": multi_uri } } }),
        // Test 4: L0103 single-case receive
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": recv_uri, "languageId": "p", "version": 1, "text": recv_src } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": recv_uri },
                "range": {
                    "start": { "line": recv_line, "character": recv_col },
                    "end": { "line": recv_line, "character": recv_col + 15 }
                }
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 6, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);

    // Check 1: Comment-out quickfix on single-line `on eA do { return; x = 1; }` parses cleanly!
    let inline_actions = find_response(&responses, 2)
        .get("result")
        .and_then(Value::as_array)
        .expect("inline actions");
    let comment_action = inline_actions
        .iter()
        .find(|a| {
            a.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains("Comment out"))
        })
        .expect("expected Comment out action");
    let comment_edit = comment_action
        .pointer(&format!("/edit/changes/{}/0", escape_ptr(inline_uri)))
        .unwrap();
    let edited_inline = apply_lsp_edit(inline_src, comment_edit);
    assert!(
        edited_inline.contains("/* x = 1; */ }"),
        "expected inline block comment preserving closing brace, got:\n{edited_inline}"
    );
    let parsed_inline = p_syntax::parse(p_span::FileId(0), &edited_inline);
    assert!(
        parsed_inline.errors.is_empty(),
        "comment-out quickfix produced syntax errors: {:?}\nsource:\n{edited_inline}",
        parsed_inline.errors
    );

    // Check 2: L0102 inserts `cold state Done1 {}` (not colliding `Done`) and parses cleanly!
    let done_actions = find_response(&responses, 3)
        .get("result")
        .and_then(Value::as_array)
        .expect("done actions");
    assert!(!done_actions.is_empty(), "expected L0102 quickfix");
    let done_edit = done_actions[0]
        .pointer(&format!("/edit/changes/{}/0", escape_ptr(done_uri)))
        .unwrap();
    let edited_done = apply_lsp_edit(done_src, done_edit);
    assert!(
        edited_done.contains("cold state Done1 {}"),
        "expected non-colliding `cold state Done1 {{}}`, got:\n{edited_done}"
    );
    let parsed_done = p_syntax::parse(p_span::FileId(0), &edited_done);
    assert!(
        parsed_done.errors.is_empty(),
        "L0102 quickfix produced syntax errors: {:?}",
        parsed_done.errors
    );

    // Check 3: Multi-event L0103 removes ONLY `, ePong` (preserving `on ePing goto End;`) and parses cleanly!
    let multi_actions = find_response(&responses, 4)
        .get("result")
        .and_then(Value::as_array)
        .expect("multi-event actions");
    let remove_ev_action = multi_actions
        .iter()
        .find(|a| {
            a.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains("Remove unreachable event 'ePong'"))
        })
        .unwrap_or_else(|| panic!("expected single-event removal action, got: {multi_actions:#?}"));
    // Must NOT offer full-handler removal/comment-out that destroys reachable `ePing`.
    assert!(
        !multi_actions.iter().any(|a| {
            a.get("title").and_then(Value::as_str).is_some_and(|t| {
                t.contains("Remove unreachable handler") || t.contains("Comment out")
            })
        }),
        "multi-event handler must not offer whole-handler delete/comment: {multi_actions:#?}"
    );
    let multi_edit = remove_ev_action
        .pointer(&format!("/edit/changes/{}/0", escape_ptr(multi_uri)))
        .unwrap();
    let edited_multi = apply_lsp_edit(multi_src_clean, multi_edit);
    assert!(
        edited_multi.contains("on ePing goto End;"),
        "expected `on ePing goto End;` after removing ePong, got:\n{edited_multi}"
    );
    let parsed_multi = p_syntax::parse(p_span::FileId(0), &edited_multi);
    assert!(
        parsed_multi.errors.is_empty(),
        "multi-event L0103 quickfix produced syntax errors: {:?}",
        parsed_multi.errors
    );

    // Check 4: Single-case `receive` emits NO invalid delete-case / comment-case quick-fix!
    let recv_actions = find_response(&responses, 5)
        .get("result")
        .and_then(Value::as_array)
        .expect("single-case receive actions");
    for act in recv_actions {
        if let Some(edit) = act.pointer(&format!("/edit/changes/{}/0", escape_ptr(recv_uri))) {
            let edited = apply_lsp_edit(recv_src, edit);
            let parsed = p_syntax::parse(p_span::FileId(0), &edited);
            assert!(
                parsed.errors.is_empty(),
                "single-case receive quickfix produced invalid P syntax: {:?}\nsource:\n{edited}",
                parsed.errors
            );
        }
    }
    assert!(
        !recv_actions.iter().any(|a| {
            a.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains("Remove unreachable") || t.contains("Comment out"))
        }),
        "single-case receive must omit delete/comment case quick-fixes: {recv_actions:#?}"
    );
}

#[test]
fn fa6_04_workspace_rename_collision_and_shadowing_capture_rejection() {
    use p_lsp::protocol::error_codes;

    let uri = "file:///virtual/p_lsp_fa6_04/rename_conflict.p";
    let src = "\
fun GlobalHelper(): int {
    return 1;
}
machine M {
    var x: int;
    var z: int;
    start state S1 {
        entry {
            var y: int;
            y = x + z + Helper();
        }
    }
    state S2 {}
    fun Helper(): int {
        var localInMethod: int;
        localInMethod = x;
        return localInMethod;
    }
}
";
    let (y_line, y_base) = pos_of(src, "var y: int;");
    let y_col = y_base + "var ".len() as u32;

    let (x_line, x_base) = pos_of(src, "var x: int;");
    let x_col = x_base + "var ".len() as u32;

    let (s1_line, s1_base) = pos_of(src, "start state S1");
    let s1_col = s1_base + "start state ".len() as u32;

    let (h_line, h_base) = pos_of(src, "fun Helper(): int");
    let h_col = h_base + "fun ".len() as u32;

    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_fa6_04", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": uri, "languageId": "p", "version": 1, "text": src } }
        }),
        // 1. Rename local `y` -> `x` (shadows enclosing machine field `x`) -> INVALID_PARAMS
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/rename",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": y_line, "character": y_col },
                "newName": "x"
            }
        }),
        // 2. Rename field `x` -> `localInMethod` (captured by method local `localInMethod`) -> INVALID_PARAMS
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/rename",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": x_line, "character": x_col },
                "newName": "localInMethod"
            }
        }),
        // 3. Rename field `x` -> `z` (duplicate machine field) -> INVALID_PARAMS
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/rename",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": x_line, "character": x_col },
                "newName": "z"
            }
        }),
        // 4. Rename state `S1` -> `S2` (duplicate state in machine) -> INVALID_PARAMS
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/rename",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": s1_line, "character": s1_col },
                "newName": "S2"
            }
        }),
        // 5. Rename method `Helper` -> `GlobalHelper` (shadows global function) -> INVALID_PARAMS
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "textDocument/rename",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": h_line, "character": h_col },
                "newName": "GlobalHelper"
            }
        }),
        // 6. Rename local `y` -> `freshLocal` (conflict-free) -> SUCCEEDS!
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "textDocument/rename",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": y_line, "character": y_col },
                "newName": "freshLocal"
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 8, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);

    for id in [2, 3, 4, 5, 6] {
        let resp = find_response(&responses, id);
        assert_eq!(
            resp.pointer("/error/code"),
            Some(&json!(error_codes::INVALID_PARAMS)),
            "rename id={id} should have been rejected with INVALID_PARAMS, got: {resp:#?}"
        );
    }

    let ok_rename = find_response(&responses, 7);
    let edits = ok_rename
        .pointer(&format!("/result/changes/{}", escape_ptr(uri)))
        .and_then(Value::as_array)
        .expect("conflict-free rename must return edits");
    assert_eq!(
        edits.len(),
        2,
        "expected decl + use edits for `y`: {edits:#?}"
    );
}

#[test]
fn fa6_05_and_06_uri_symlinks_unopened_didchange_and_scoped_typos() {
    use p_lsp::analysis::{WorkspaceState, canonical_or_normalized};
    use p_lsp::protocol::uri_to_path;

    // 1. URI normalization edge cases (FA6-05).
    assert_eq!(
        uri_to_path("file:///C:/Users/Alice/Main.p").as_deref(),
        Some("C:/Users/Alice/Main.p")
    );
    assert_eq!(
        uri_to_path("file:///c%3A/Users/Alice/Main.p?v=1#L12").as_deref(),
        Some("c:/Users/Alice/Main.p")
    );
    assert_eq!(
        uri_to_path("file:///tmp/dir/a.p?query=1#frag").as_deref(),
        Some("/tmp/dir/a.p")
    );
    assert_eq!(
        uri_to_path("file://localhost/tmp/dir/a.p").as_deref(),
        Some("/tmp/dir/a.p")
    );
    assert_eq!(uri_to_path("file://remote.example.com/tmp/a.p"), None);
    assert_eq!(uri_to_path("file:///tmp/%FF%FEbad.p"), None);

    // 2. Symlinked unsaved file resolution & .pproj discovery (Unix symlinks).
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("p4-lsp-symlink-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real_ws = base.join("real_ws");
        let real_psrc = real_ws.join("PSrc");
        let link_ws = base.join("link_ws");
        std::fs::create_dir_all(&real_psrc).unwrap();
        std::fs::write(
            real_ws.join("Demo.pproj"),
            "<Project><ProjectName>Demo</ProjectName><InputFiles><PFile>./PSrc</PFile></InputFiles></Project>\n",
        )
        .unwrap();
        std::fs::write(real_psrc.join("Shared.p"), "event eShared;\n").unwrap();
        symlink(&real_ws, &link_ws).unwrap();

        let unsaved_via_link = link_ws.join("PSrc/UnsavedNew.p");
        let unsaved_via_real = real_ws.join("PSrc/UnsavedNew.p");
        assert_eq!(
            canonical_or_normalized(&unsaved_via_link.to_string_lossy()),
            canonical_or_normalized(&unsaved_via_real.to_string_lossy()),
            "unsaved file under symlinked workspace must canonicalize to real path"
        );

        let unsaved_uri = path_to_uri(&unsaved_via_link.to_string_lossy());
        let root_uri = path_to_uri(&link_ws.to_string_lossy());
        let unsaved_src = "machine UsesShared { start state S { on eShared do {} } }\n";

        let responses = run_session(&[
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "rootUri": root_uri, "capabilities": {} }
            }),
            json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
            json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {
                    "textDocument": {
                        "uri": unsaved_uri,
                        "languageId": "p",
                        "version": 1,
                        "text": unsaved_src
                    }
                }
            }),
            // Unopened incremental didChange must be ignored cleanly!
            json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didChange",
                "params": {
                    "textDocument": { "uri": "file:///virtual/never_opened.p", "version": 2 },
                    "contentChanges": [{
                        "range": {
                            "start": { "line": 0, "character": 0 },
                            "end": { "line": 0, "character": 1 }
                        },
                        "text": "broken"
                    }]
                }
            }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null }),
            json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
        ]);

        // UnsavedNew.p discovered Demo.pproj and resolved `eShared` from Shared.p with zero errors!
        let pubs = published_for_uri(&responses, &unsaved_uri);
        assert!(
            !pubs.is_empty(),
            "expected publishDiagnostics for unsaved symlink file"
        );
        let diags = pubs
            .last()
            .unwrap()
            .pointer("/params/diagnostics")
            .and_then(Value::as_array)
            .unwrap();
        assert!(
            diags.is_empty(),
            "unsaved file under symlinked .pproj should resolve Shared.p cleanly, got: {diags:#?}"
        );

        // Unopened incremental didChange emitted zero publishDiagnostics.
        assert!(
            published_for_uri(&responses, "file:///virtual/never_opened.p").is_empty(),
            "unopened incremental didChange must not publish diagnostics"
        );

        // Closing one symlink alias preserves the other open alias in `path_to_uri`.
        let mut ws = WorkspaceState::new();
        let real_uri = path_to_uri(&real_psrc.join("Shared.p").to_string_lossy());
        let link_uri = path_to_uri(&link_ws.join("PSrc/Shared.p").to_string_lossy());
        ws.open_document(real_uri.clone(), 1, "event eShared;\n".to_string());
        ws.open_document(link_uri.clone(), 1, "event eShared;\n".to_string());
        ws.close_document(&link_uri);
        let canon_shared = canonical_or_normalized(&real_psrc.join("Shared.p").to_string_lossy());
        assert_eq!(
            ws.path_to_uri.get(&canon_shared).map(String::as_str),
            Some(real_uri.as_str()),
            "closing one symlink alias must not clobber remaining open URI"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    // 3. Scoped typo suggestions (FA6-06): private vars/states of unrelated MachineA must NOT leak into MachineB.
    let scope_uri = "file:///virtual/p_lsp_fa6_06/scoped_typos.p";
    let scope_src = "\
machine MachineA {
    var secretAlpha: int;
    start state AlphaState {
        entry {
            secretAlpha = 1;
        }
    }
}
machine MachineB {
    var betaCount: int;
    start state BetaState {
        entry {
            betaCount = secretAlph;
            goto AlphaStat;
        }
    }
}
";
    let (var_line, var_col) = pos_of(scope_src, "secretAlph;");
    let (st_line, st_col) = pos_of(scope_src, "AlphaStat;");

    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_fa6_06", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": scope_uri, "languageId": "p", "version": 1, "text": scope_src } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": scope_uri },
                "range": {
                    "start": { "line": var_line, "character": var_col },
                    "end": { "line": var_line, "character": var_col + 10 }
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": scope_uri },
                "range": {
                    "start": { "line": st_line, "character": st_col },
                    "end": { "line": st_line, "character": st_col + 9 }
                }
            }
        }),
        json!({ "jsonrpc": "2.0", "id": 4, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ]);

    let var_actions = find_response(&responses, 2)
        .get("result")
        .and_then(Value::as_array)
        .unwrap();
    assert!(
        !var_actions.iter().any(|a| {
            a.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains("secretAlpha"))
        }),
        "typo in MachineB must not suggest private field `secretAlpha` from MachineA: {var_actions:#?}"
    );

    let st_actions = find_response(&responses, 3)
        .get("result")
        .and_then(Value::as_array)
        .unwrap();
    assert!(
        !st_actions.iter().any(|a| {
            a.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains("AlphaState"))
        }),
        "typo in MachineB must not suggest state `AlphaState` from MachineA: {st_actions:#?}"
    );
}

/// Runs one session on a file and returns the results of the requests, in their order.
fn ask(uri: &str, src: &str, requests: &[(&str, Value)]) -> Vec<Value> {
    let mut messages = vec![
        json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_ask", "capabilities": {} } }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
            "textDocument": { "uri": uri, "languageId": "p", "version": 1, "text": src } } }),
    ];
    for (i, (method, params)) in requests.iter().enumerate() {
        let mut params = params.clone();
        params["textDocument"] = json!({ "uri": uri });
        messages.push(json!({ "jsonrpc": "2.0", "id": i + 1, "method": method, "params": params }));
    }
    messages.push(json!({ "jsonrpc": "2.0", "id": -1, "method": "shutdown", "params": null }));
    messages.push(json!({ "jsonrpc": "2.0", "method": "exit", "params": null }));
    let responses = run_session(&messages);
    (1..=requests.len())
        .map(|id| find_response(&responses, id as i64)["result"].clone())
        .collect()
}

fn position(src: &str, needle: &str) -> Value {
    let (line, character) = pos_of(src, needle);
    json!({ "line": line, "character": character })
}

/// Two blocks declare a `v`, and the one of the first block has no written type.
#[test]
fn variables_of_a_block_have_hover_definition_and_rename() {
    let uri = "file:///virtual/p_lsp_ask/blocks.p";
    let src = "\
event ePing: int;
machine Worker {
    var limit = 3;
    start state Idle {
        on ePing do (n: int) {
            if (n > limit) {
                var v = 2.5;
                v = v + 1.0;
            }
            var v: string;
            v = \"b\";
        }
    }
}
";
    let at = |needle| json!({ "position": position(src, needle) });
    let results = ask(
        uri,
        src,
        &[
            ("textDocument/hover", at("v = v + 1.0")),
            ("textDocument/hover", at("v = \"b\"")),
            ("textDocument/hover", at("limit) {")),
            ("textDocument/definition", at("v = v + 1.0")),
            (
                "textDocument/rename",
                json!({ "position": position(src, "v = \"b\""), "newName": "word" }),
            ),
        ],
    );
    for (result, text) in results.iter().zip(["v: float", "v: string", "limit: int"]) {
        assert!(result.to_string().contains(text), "{result}");
    }
    let (line, _) = pos_of(src, "var v = 2.5");
    let definition = results[3].to_string();
    assert!(
        definition.contains(&format!("\"line\":{line}")),
        "{definition}"
    );
    let edits = results[4].to_string();
    assert_eq!(edits.matches("\"newText\":\"word\"").count(), 2, "{edits}");
}

/// The code that a loop stands for has variables of its own, which must not show.
#[test]
fn variables_of_a_loop_have_hover_definition_and_rename() {
    let uri = "file:///virtual/p_lsp_ask/loops.p";
    let src = "\
machine Worker {
    var ages: map[string, int];
    start state Idle {
        entry {
            var sum = 0;
            for (i in 0 ..< 3)
                invariant i <= 3;
            {
                if (i == 1) { break; }
                sum += i;
            }
            for (name, i in ages) { sum += i; }
        }
    }
}
";
    let at = |needle| json!({ "position": position(src, needle) });
    let rename = |needle| json!({ "position": position(src, needle), "newName": "round" });
    let results = ask(
        uri,
        src,
        &[
            ("textDocument/hover", at("i <= 3")),
            ("textDocument/hover", at("i == 1")),
            ("textDocument/hover", at("name, i")),
            ("textDocument/hover", at("i in ages")),
            ("textDocument/definition", at("i <= 3")),
            ("textDocument/rename", rename("i == 1")),
            ("textDocument/rename", rename("i in ages")),
        ],
    );
    for (result, text) in results
        .iter()
        .zip(["i: int", "i: int", "name: string", "i: int"])
    {
        assert!(result.to_string().contains(text), "{result}");
    }
    let (line, _) = pos_of(src, "i in 0");
    let definition = results[4].to_string();
    assert!(
        definition.contains(&format!("\"line\":{line}")),
        "{definition}"
    );
    for (edits, count) in results[5..].iter().zip([4, 2]) {
        let edits = edits.to_string();
        let found = edits.matches("\"newText\":\"round\"").count();
        assert_eq!(found, count, "{edits}");
    }
}

/// Three queries have an `x`, and each is a variable of its own.
#[test]
fn variables_of_a_query_have_hover_definition_and_rename() {
    let uri = "file:///virtual/p_lsp_ask/queries.p";
    let src = "\
machine Worker {
    var ages: map[string, int];
    var far: set[float];
    var ok: bool;
    start state Idle {
        entry {
            ok = forall (name, x in ages) :: x > 3 && name != \"\";
            far = {x + 0.5 for x in far if x < 2.0};
            ok = exists (x in 0 ..< ages[\"a\"], y in far) :: x == 1;
        }
    }
}
invariant old: forall (w: Worker, age in w.ages) :: age != \"\";
";
    let at = |needle| json!({ "position": position(src, needle) });
    let rename = |needle| json!({ "position": position(src, needle), "newName": "one" });
    let results = ask(
        uri,
        src,
        &[
            ("textDocument/hover", at("x > 3")),
            ("textDocument/hover", at("name != ")),
            ("textDocument/hover", at("x + 0.5")),
            ("textDocument/hover", at("x == 1")),
            ("textDocument/hover", at("y in far")),
            ("textDocument/hover", at("age != ")),
            ("textDocument/definition", at("x + 0.5")),
            ("textDocument/rename", rename("x > 3")),
            ("textDocument/rename", rename("x < 2.0")),
            ("textDocument/rename", rename("x in 0")),
            ("textDocument/rename", rename("ages: map")),
            ("textDocument/rename", rename("age in")),
        ],
    );
    let types = [
        "x: int",
        "name: string",
        "x: float",
        "x: int",
        "y: float",
        "age: string",
    ];
    for (result, text) in results.iter().zip(types) {
        assert!(result.to_string().contains(text), "{text}: {result}");
    }
    // The element comes before the place that declares its variable.
    let start = &results[6]["range"]["start"];
    assert_eq!(*start, position(src, "x in far if"));
    for (edits, count) in results[7..].iter().zip([2, 3, 2, 4, 2]) {
        let edits = edits.to_string();
        let found = edits.matches("\"newText\":\"one\"").count();
        assert_eq!(found, count, "{edits}");
    }
}

/// The fix for a typo offers a variable only where the variable is visible.
#[test]
fn typo_fixes_know_the_blocks() {
    let uri = "file:///virtual/p_lsp_ask/typos.p";
    let src = "\
machine Worker {
    start state Idle {
        entry {
            if (true) {
                var beforehand = 2;
                beforehan = 3;
            }
            beforeha = 4;
        }
    }
}
";
    let fix = |needle| {
        let start = position(src, needle);
        json!({ "range": { "start": start, "end": start } })
    };
    let results = ask(
        uri,
        src,
        &[
            ("textDocument/codeAction", fix("beforehan = 3")),
            ("textDocument/codeAction", fix("beforeha = 4")),
        ],
    );
    assert!(
        results[0].to_string().contains("beforehand"),
        "{}",
        results[0]
    );
    assert!(
        !results[1].to_string().contains("beforehand"),
        "{}",
        results[1]
    );
}

/// `if (var x = ..)` stands for a test and a copy, which must not show.
#[test]
fn options_have_hover_definition_rename_and_completion() {
    let uri = "file:///virtual/p_lsp_ask/options.p";
    let src = "\
event ePing: option[int];
machine Worker {
    var best: option[int];
    start state Waiting {
        on ePing do (n) {
            if (var got = n) {
                best = got + best.getOr(0);
                gott = 1;
            } else {
                best = none;
                gotten = 2;
            }
        }
        on idle do { best = 1; }
    }
}
";
    let at = |needle| json!({ "position": position(src, needle) });
    let fix = |needle| {
        let start = position(src, needle);
        json!({ "range": { "start": start, "end": start } })
    };
    let valid = src.replace("                gott = 1;\n", "");
    let valid = valid.replace("                gotten = 2;\n", "");
    let at_valid = |needle| json!({ "position": position(&valid, needle) });
    let results = ask(
        uri,
        &valid,
        &[
            ("textDocument/hover", at_valid("got = n")),
            ("textDocument/hover", at_valid("got + best")),
            ("textDocument/hover", at_valid("best.getOr")),
            ("textDocument/hover", at_valid("n) {\n                best")),
            ("textDocument/definition", at_valid("got + best")),
            (
                "textDocument/rename",
                json!({ "position": position(&valid, "got + best"), "newName": "value" }),
            ),
            ("textDocument/completion", at_valid("best = 1")),
        ],
    );
    let types = [
        "got: int",
        "got: int",
        "best: option[int]",
        "n: option[int]",
    ];
    for (result, text) in results.iter().zip(types) {
        assert!(result.to_string().contains(text), "{text}: {result}");
    }
    let start = position(&valid, "got = n");
    assert_eq!(results[4]["range"]["start"], start);
    let edits = results[5].to_string();
    assert_eq!(edits.matches("\"newText\":\"value\"").count(), 2, "{edits}");
    let labels: Vec<_> = (results[6].as_array().unwrap().iter())
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert!(labels.contains(&"none") && labels.contains(&"idle"));

    // The variable is visible in the first branch only.
    let results = ask(
        uri,
        src,
        &[
            ("textDocument/codeAction", fix("gott = 1")),
            ("textDocument/codeAction", fix("gotten = 2")),
            ("textDocument/hover", at("best = none")),
        ],
    );
    let offers_it = |result: &Value| result.to_string().contains("\"newText\":\"got\"");
    assert!(offers_it(&results[0]), "{}", results[0]);
    assert!(!offers_it(&results[1]), "{}", results[1]);
}

#[test]
fn reachable_has_a_symbol_hover_completion_and_rename() {
    let uri = "file:///virtual/p_lsp_reachable/model.p";
    let src = "\
machine M { var x: int; start state S { } }
reachable first: exists (m: M) :: m.x == 1;
reachable second: exists (m: M) :: m.x == 2;
";
    let at = |needle: &str, plus: u32| {
        let (line, character) = pos_of(src, needle);
        json!({ "line": line, "character": character + plus })
    };
    let request = |id: i64, method: &str, position: Option<Value>, new_name: Option<&str>| {
        let mut params = json!({
            "textDocument": { "uri": uri },
            "context": { "includeDeclaration": true }
        });
        if let Some(position) = position {
            params["position"] = position;
        }
        if let Some(name) = new_name {
            params["newName"] = json!(name);
        }
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
    };
    let name = Some(at("first:", 1));
    let responses = run_session(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": "file:///virtual/p_lsp_reachable", "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": uri, "languageId": "p", "version": 1, "text": src } }
        }),
        request(2, "textDocument/documentSymbol", None, None),
        request(3, "textDocument/hover", name.clone(), None),
        request(4, "textDocument/rename", name.clone(), Some("third")),
        request(5, "textDocument/rename", name, Some("second")),
        // A field that only a `reachable` uses.
        request(6, "textDocument/references", Some(at("x: int", 0)), None),
        request(
            7,
            "textDocument/completion",
            Some(at("reachable second", 3)),
            None,
        ),
        json!({ "jsonrpc": "2.0", "id": 8, "method": "shutdown" }),
        json!({ "jsonrpc": "2.0", "method": "exit" }),
    ]);
    let result = |id| &find_response(&responses, id)["result"];

    let symbols: Vec<_> = (result(2).as_array().unwrap().iter())
        .map(|s| (s["name"].as_str().unwrap(), s["detail"].as_str().unwrap()))
        .collect();
    assert!(symbols.contains(&("first", "reachable")), "{symbols:?}");
    assert!(result(3).to_string().contains("reachable first"));
    assert!(result(4).to_string().contains("third"));
    let error = &find_response(&responses, 5)["error"]["message"];
    assert!(
        error
            .to_string()
            .contains("reachable 'second' already exists")
    );
    assert!(result(6).as_array().unwrap().len() >= 2, "{}", result(6));
    assert!(result(7).to_string().contains("\"reachable\""));
}

#[test]
fn names_inside_the_values_of_a_property_are_known() {
    let uri = "file:///virtual/p_lsp_ask/values.p";
    let src = "\
const LIMIT = 2;
machine M { var x: int; var r: (n: int, up: int); start state S { } }
reachable both: exists (m: M) ::
    if (m.x == LIMIT) (exists (other: M) :: other.r with (n = m.x) == m.r) else f\"{m.x}\" == \"1\";
";
    let all = json!({
        "position": position(src, "x: int"), "context": { "includeDeclaration": true }
    });
    let rename = |of, to| json!({ "position": position(src, of), "newName": to });
    let results = ask(
        uri,
        src,
        &[
            (
                "textDocument/hover",
                json!({ "position": position(src, "LIMIT)") }),
            ),
            ("textDocument/references", all),
            ("textDocument/rename", rename("LIMIT)", "MOST")),
            ("textDocument/rename", rename("m: M", "n")),
            ("textDocument/rename", rename("m: M", "other")),
            ("textDocument/rename", rename("other: M", "m")),
        ],
    );
    assert!(results[0].to_string().contains("const LIMIT: int = 2;"));
    assert_eq!(results[1].as_array().unwrap().len(), 4, "{}", results[1]);
    let edits = |result: &Value| result["changes"][uri].as_array().map_or(0, Vec::len);
    let counts: Vec<usize> = results[2..].iter().map(edits).collect();
    assert_eq!(counts, [2, 5, 0, 0], "{results:?}");
}

/// The compiler reports two of these with one name, so a rename must not make them.
#[test]
fn a_property_cannot_get_the_name_of_another_one() {
    let uri = "file:///virtual/p_lsp_ask/names.p";
    let src = "\
machine M { var x: int; start state S { } }
invariant small: forall (m: M) :: m.x < 9;
axiom fact: 1 > 0;
reachable first: exists (m: M) :: m.x == 1;
Lemma group { invariant inner: forall (m: M) :: m.x < 10; }
";
    let rename = |of, to| json!({ "position": position(src, of), "newName": to });
    let cases = [
        ("small:", "fact", false),
        ("small:", "first", false),
        ("small:", "group", false),
        ("first:", "inner", false),
        ("group {", "small", false),
        ("inner:", "outer", true),
    ];
    let requests: Vec<_> = (cases.iter())
        .map(|&(of, to, _)| ("textDocument/rename", rename(of, to)))
        .collect();
    for (result, (of, to, works)) in ask(uri, src, &requests).iter().zip(cases) {
        assert_eq!(!result.is_null(), works, "{of} {to}: {result}");
    }
}

/// The words of a specification are not reserved, so they are offered and can also be names.
#[test]
fn specifications_have_new_names() {
    let uri = "file:///virtual/p_lsp_ask/spec_names.p";
    let src = "\
event ePing;
machine Main { var count: int; start state S { entry { send this, ePing; } ignore ePing; } }
init forall (m: Main) :: m.count == 0;
lemma small { invariant inner: forall (m: Main) :: m.count == 0; }
theorem big { invariant whose: forall (e: ePing) :: sent e ==> exists (m: Main) :: e sentBy m; }
proof done { prove small; prove big using small; }
";
    let at = |needle| json!({ "position": position(src, needle) });
    let rename = |to| {
        let params = json!({ "position": position(src, "count: int"), "newName": to });
        ("textDocument/rename", params)
    };
    let results = ask(
        uri,
        src,
        &[
            ("textDocument/hover", at("small; prove")),
            ("textDocument/hover", at("big using")),
            ("textDocument/hover", at("inner")),
            ("textDocument/documentSymbol", json!({})),
            ("textDocument/completion", at("sent e ==>")),
            ("textDocument/definition", at("m; }")),
            rename("before"),
            rename("theorem"),
        ],
    );
    assert!(
        results[0].to_string().contains("lemma small"),
        "{}",
        results[0]
    );
    assert!(
        results[1].to_string().contains("theorem big"),
        "{}",
        results[1]
    );
    assert!(
        results[2].to_string().contains("in lemma `small`"),
        "{}",
        results[2]
    );
    let symbols = results[3].as_array().unwrap().iter();
    let symbols: Vec<_> = (symbols.map(|s| (s["name"].as_str(), s["detail"].as_str()))).collect();
    for expected in [("small", "lemma"), ("big", "theorem")] {
        let (name, detail) = expected;
        assert!(symbols.contains(&(Some(name), Some(detail))), "{symbols:?}");
    }
    let words = results[4].as_array().unwrap().iter();
    let words: Vec<_> = words.filter_map(|w| w["label"].as_str()).collect();
    for word in [
        "axiom", "before", "init", "lemma", "proof", "prove", "sentBy", "targets", "theorem",
    ] {
        assert!(words.contains(&word), "{word}: {words:?}");
    }
    assert_eq!(results[5]["range"]["start"]["line"], 4, "{}", results[5]);
    for result in &results[6..] {
        let edits = result["changes"][uri].as_array().map_or(0, Vec::len);
        assert_eq!(edits, 3, "{result}");
    }
}

/// `send all` stands for a loop with a variable `target`.
#[test]
fn a_variable_can_get_a_name_that_send_all_uses_inside() {
    let uri = "file:///virtual/p_lsp_ask/send_all.p";
    let src = "\
event ePing: int;
machine Main {
    var all: seq[machine];
    entry {
        var count = 1;
        var other = 2;
        send all all, ePing, count + other;
    }
    ignore ePing;
}
";
    let rename = |name: &str| {
        let params = json!({ "position": position(src, "count"), "newName": name });
        ("textDocument/rename", params)
    };
    let names = ["target", "payload"];
    let requests: Vec<_> = names.into_iter().chain(["other"]).map(rename).collect();
    let results = ask(uri, src, &requests);
    for (name, result) in names.iter().zip(&results) {
        let edits = result.to_string();
        let new = format!("\"newText\":\"{name}\"");
        assert_eq!(edits.matches(&new).count(), 2, "{name}: {edits}");
    }
    // A name that the program uses is still refused.
    assert!(results[names.len()].is_null(), "{}", results[names.len()]);
}

/// The text of each edit, with the text around it: `[x]` marks what a rename replaces.
fn renamed(src: &str, result: &Value) -> Vec<String> {
    let changes = result["changes"].as_object().expect("a rename");
    let edits = changes.values().flat_map(|e| e.as_array().unwrap());
    let mut places: Vec<(u64, u64, String)> = edits
        .map(|edit| {
            let place = |end: &str, part: &str| edit["range"][end][part].as_u64().unwrap();
            let (line, from, to) = (
                place("start", "line"),
                place("start", "character"),
                place("end", "character"),
            );
            let text = src.lines().nth(line as usize).unwrap();
            let (before, rest) = text.split_at(from as usize);
            let (name, after) = rest.split_at((to - from) as usize);
            let text = format!("{before}[{name}]{after}");
            (line, from, text.trim().to_string())
        })
        .collect();
    places.sort();
    places.into_iter().map(|(_, _, text)| text).collect()
}

const DEFINITIONS: &str = "\
event eGo;
const top: int;
const known: int = 3;
pure weight(n: int, by: machine): int;
pure doubled(n: int): int = 2 * n;
pure next(n: int): int;
machine Driver {
    var field: int;
    var rest: int;
    start state Init {
        entry {
            var here = 5;
            define weight(m, by) = if (by == this) m + here + field else doubled(m);
            field = weight(top, this);
        }
    }
}
invariant small: forall (d: Driver) :: weight(d.field, d) < top;
test tcOne(count: int in [1, 2]) {
    system { Driver };
    main Driver;
    define top = count + known;
    define next(k) = k + 1;
}
";

#[test]
fn definitions_have_hover_definition_and_references() {
    let uri = "file:///virtual/p_lsp_ask/define.p";
    let src = DEFINITIONS;
    let at = |needle: &str| json!({ "position": position(src, needle) });
    let hover = |needle| ("textDocument/hover", at(needle));
    let results = ask(
        uri,
        src,
        &[
            hover("top = count"),
            hover("weight(m, by)"),
            hover("m + here"),
            hover("here + field"),
            hover("count + known"),
            ("textDocument/definition", at("weight(m, by)")),
            ("textDocument/definition", at("top = count")),
            ("textDocument/completion", at("var here")),
        ],
    );
    for (result, texts) in results.iter().zip([
        &["const top: int;", "a test or its driver defines it"][..],
        &[
            "pure weight(n: int, by: machine): int",
            "a test or its driver defines it",
        ],
        &["m: int", "parameter"],
        &["here: int", "local variable"],
        &["count: int", "parameter of test"],
    ]) {
        for text in texts {
            assert!(result.to_string().contains(text), "{text}: {result}");
        }
    }
    for (result, line) in [(&results[5], 3), (&results[6], 1)] {
        assert_eq!(result["range"]["start"]["line"], line, "{result}");
    }
    let items = results[7].as_array().expect("a list of words");
    let kind = |name: &str| {
        let item = items.iter().find(|item| item["label"] == name);
        item.map(|item| (item["kind"].as_u64().unwrap(), item["detail"].as_str()))
    };
    assert_eq!(kind("top"), Some((21, Some("int"))));
    assert_eq!(kind("known"), Some((21, Some("int"))));
    assert_eq!(kind("weight"), Some((3, Some("pure -> int"))));
    assert_eq!(kind("define").map(|(kind, _)| kind), Some(14));
}

#[test]
fn definitions_can_be_renamed() {
    let uri = "file:///virtual/p_lsp_ask/define.p";
    let src = DEFINITIONS;
    let rename = |needle: &str, new_name: &str| {
        let params = json!({ "position": position(src, needle), "newName": new_name });
        ("textDocument/rename", params)
    };
    let results = ask(
        uri,
        src,
        &[
            rename("top: int", "limit"),
            rename("weight(m, by)", "load"),
            rename("m + here", "k"),
            rename("here + field", "there"),
            rename("field: int", "total"),
        ],
    );
    let expected: [&[&str]; 5] = [
        &[
            "const [top]: int;",
            "field = weight([top], this);",
            "invariant small: forall (d: Driver) :: weight(d.field, d) < [top];",
            "define [top] = count + known;",
        ],
        &[
            "pure [weight](n: int, by: machine): int;",
            "define [weight](m, by) = if (by == this) m + here + field else doubled(m);",
            "field = [weight](top, this);",
            "invariant small: forall (d: Driver) :: [weight](d.field, d) < top;",
        ],
        &[
            "define weight([m], by) = if (by == this) m + here + field else doubled(m);",
            "define weight(m, by) = if (by == this) [m] + here + field else doubled(m);",
            "define weight(m, by) = if (by == this) m + here + field else doubled([m]);",
        ],
        &[
            "var [here] = 5;",
            "define weight(m, by) = if (by == this) m + [here] + field else doubled(m);",
        ],
        &[
            "var [field]: int;",
            "define weight(m, by) = if (by == this) m + here + [field] else doubled(m);",
            "[field] = weight(top, this);",
            "invariant small: forall (d: Driver) :: weight(d.[field], d) < top;",
        ],
    ];
    for (result, places) in results.iter().zip(expected) {
        assert_eq!(renamed(src, result), places);
    }
}

/// A new name must not change what another name means.
#[test]
fn a_definition_does_not_get_a_name_that_is_in_use() {
    let uri = "file:///virtual/p_lsp_ask/define.p";
    let src = DEFINITIONS;
    let cases = [
        // The definition would find its own `m`, `by` or the variable of the driver.
        ("here = 5", "m", "nested receive handler or definition"),
        ("field: int", "by", "would be captured by a local variable"),
        ("m + here", "here", "same function scope"),
        ("m + here", "field", "same function scope"),
        ("m + here", "rest", "would shadow field"),
        ("m + here", "by", "same function scope"),
        ("m + here", "top", "constant 'top' is already declared"),
        ("count: int", "top", "constant 'top' is already declared"),
        ("count: int", "k", "a definition in test 'tcOne'"),
        ("k + 1", "count", "test 'tcOne' already has a parameter"),
        ("top: int", "known", "constant 'known' is already declared"),
        ("known: int", "top", "constant 'top' is already declared"),
        ("top: int", "here", "a variable is already called 'here'"),
        ("top: int", "eGo", "event 'eGo' is already declared"),
        ("weight(n", "doubled", "'doubled' is already declared"),
    ];
    for (needle, new_name, reason) in cases {
        let position = position(src, needle);
        let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "textDocument/rename",
            "params": { "textDocument": { "uri": uri }, "position": position, "newName": new_name } });
        let responses = run_session(&[
            json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": { "rootUri": "file:///virtual/p_lsp_ask", "capabilities": {} } }),
            json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
            json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
                "textDocument": { "uri": uri, "languageId": "p", "version": 1, "text": src } } }),
            request,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null }),
            json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
        ]);
        let response = find_response(&responses, 1);
        let message = response["error"]["message"].as_str().unwrap_or_default();
        assert!(
            message.contains(reason),
            "{needle} -> {new_name}: {response}"
        );
    }
}

const EXPECTATIONS: &str = "\
event eAdd: int;
machine Counter { var count: int; start state S { on eAdd do (n: int) { count += n; } } }
machine Driver(number: int) { start state S { entry { send new Counter(), eAdd, number; } } }
spec Few observes eAdd { start state S { on eAdd do (n: int) { assert n < 2; } } }
invariant small: forall (c: Counter) :: c.count < 2;
reachable done: true;
test tcSmall { system { Counter }; main Driver(3); expect violation small; }
test tcFew { system { Counter }; main Driver(3); check Few; expect violation Few; }
test tcOne(added: int in [1, 2]) {
  system { Counter }; main Driver(added);
  reachable all: exists (c: Counter) :: c.count == added;
  reachable none_yet: forall (c: Counter) :: c.count == 0;
}
test tcTwo { system { Counter }; main Driver(2); reachable all: true; }
";

/// What a test expects can be asked about and renamed from both places.
#[test]
fn what_a_test_expects_has_hover_definition_and_rename() {
    let uri = "file:///virtual/p_lsp_ask/expect.p";
    let src = EXPECTATIONS;
    let at = |needle: &str| json!({ "position": position(src, needle) });
    let rename = |needle: &str, to: &str| {
        let mut params = at(needle);
        params["newName"] = json!(to);
        params
    };
    let results = ask(
        uri,
        src,
        &[
            ("textDocument/hover", at("tcSmall")),
            ("textDocument/hover", at("tcFew")),
            ("textDocument/hover", at("small; }")),
            ("textDocument/definition", at("small; }")),
            ("textDocument/definition", at("Few; }")),
            ("textDocument/rename", rename("small:", "little")),
            ("textDocument/rename", rename("Few; }", "Rare")),
        ],
    );
    let text = |i: usize| results[i].to_string();
    assert!(
        text(0).contains("expects a violation of `small`"),
        "{}",
        text(0)
    );
    assert!(text(1).contains("checks `Few`"), "{}", text(1));
    assert!(
        text(1).contains("expects a violation of `Few`"),
        "{}",
        text(1)
    );
    assert!(text(2).contains("invariant small"), "{}", text(2));
    let line = |i: usize| {
        let found = &results[i];
        let place = found.get(0).unwrap_or(found);
        place["range"]["start"]["line"].as_u64()
    };
    assert_eq!((line(3), line(4)), (Some(4), Some(3)));

    assert_eq!(
        renamed(src, &results[5]),
        [
            "invariant [small]: forall (c: Counter) :: c.count < 2;",
            "test tcSmall { system { Counter }; main Driver(3); expect violation [small]; }",
        ]
    );
    assert_eq!(
        renamed(src, &results[6]),
        [
            "spec [Few] observes eAdd { start state S { on eAdd do (n: int) { assert n < 2; } } }",
            "test tcFew { system { Counter }; main Driver(3); check [Few]; expect violation Few; }",
            "test tcFew { system { Counter }; main Driver(3); check Few; expect violation [Few]; }",
        ]
    );
}

#[test]
fn a_reachable_in_a_test_belongs_to_that_test() {
    let uri = "file:///virtual/p_lsp_ask/reachable_in_test.p";
    let src = EXPECTATIONS;
    let rename =
        |needle: &str, to: &str| json!({ "position": position(src, needle), "newName": to });
    let results = ask(
        uri,
        src,
        &[
            (
                "textDocument/hover",
                json!({ "position": position(src, "all: exists") }),
            ),
            (
                "textDocument/hover",
                json!({ "position": position(src, "done: true") }),
            ),
            ("textDocument/documentSymbol", json!({})),
            ("textDocument/rename", rename("added: int", "count_")),
            ("textDocument/rename", rename("none_yet", "fresh")),
            (
                "textDocument/completion",
                json!({ "position": position(src, "tcTwo") }),
            ),
            // The names that are in use: in the same test, outside of tests, and not in another
            // test.
            ("textDocument/rename", rename("none_yet", "all")),
            ("textDocument/rename", rename("none_yet", "done")),
            ("textDocument/rename", rename("none_yet", "small")),
            ("textDocument/rename", rename("small:", "none_yet")),
            ("textDocument/rename", rename("all: true", "none_yet")),
        ],
    );
    let hover = results[0].to_string();
    assert!(
        hover.contains("reachable all") && hover.contains("in test `tcOne`"),
        "{hover}"
    );
    assert!(
        !results[1].to_string().contains("in test"),
        "{}",
        results[1]
    );

    let symbols = results[2].as_array().unwrap();
    let children = |test: &str| -> Vec<&str> {
        let test = symbols.iter().find(|s| s["name"] == test).unwrap();
        let children = test["children"].as_array().map_or(&[][..], Vec::as_slice);
        children.iter().filter_map(|c| c["name"].as_str()).collect()
    };
    assert_eq!(children("tcOne"), ["all", "none_yet"]);
    assert!(children("tcSmall").is_empty());

    assert_eq!(
        renamed(src, &results[3]),
        [
            "test tcOne([added]: int in [1, 2]) {",
            "system { Counter }; main Driver([added]);",
            "reachable all: exists (c: Counter) :: c.count == [added];",
        ]
    );
    assert_eq!(
        renamed(src, &results[4]),
        ["reachable [none_yet]: forall (c: Counter) :: c.count == 0;"]
    );

    let words = results[5].to_string();
    assert!(words.contains("\"expect\"") && words.contains("\"violation\""));

    let works: Vec<bool> = results[6..].iter().map(|r| !r.is_null()).collect();
    assert_eq!(works, [false, false, false, false, true]);
}

/// A typo inside a `reachable` of a test can be a parameter of the test or a machine.
#[test]
fn typo_fixes_know_a_reachable_in_a_test() {
    let uri = "file:///virtual/p_lsp_ask/typo_in_test.p";
    let src = EXPECTATIONS.replace("c.count == added", "c.count == addd");
    let results = ask(
        uri,
        &src,
        &[(
            "textDocument/codeAction",
            json!({
                "range": { "start": position(&src, "addd;"), "end": position(&src, "addd;") },
                "context": { "diagnostics": [] }
            }),
        )],
    );
    assert!(results[0].to_string().contains("added"), "{}", results[0]);
}

/// The messages in an editor that opens the file `open` of a project on disk with `text`, each
/// behind the name of its file.
fn messages_in_project(name: &str, files: &[(&str, &str)], open: &str, text: &str) -> Vec<String> {
    let (_, responses) = ask_in_project(name, files, open, text, &[]);
    let mut messages = Vec::new();
    for response in &responses {
        if response["method"] == "textDocument/publishDiagnostics" {
            let uri = response["params"]["uri"].as_str().unwrap();
            let file = uri.rsplit('/').next().unwrap();
            let diagnostics = response["params"]["diagnostics"].as_array().unwrap();
            let shown = diagnostics.iter().map(|d| d["message"].as_str().unwrap());
            messages.extend(shown.map(|message| format!("{file}: {message}")));
        }
    }
    messages
}

/// Opens the file `open` with the content `text` in a folder with `files`, and sends requests about
/// it, with the ids 10, 11, ... Also gives the address of the folder.
fn ask_in_project(
    name: &str,
    files: &[(&str, &str)],
    open: &str,
    text: &str,
    requests: &[(&str, Value)],
) -> (String, Vec<Value>) {
    let root = std::env::temp_dir().join(format!("p4-lsp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (file, content) in files {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let folder = path_to_uri(&root.to_string_lossy());
    let uri = path_to_uri(&root.join(open).to_string_lossy());
    let mut messages = vec![
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "rootUri": folder, "capabilities": {} }
        }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": {
                "uri": uri, "languageId": "p", "version": 1, "text": text
            } }
        }),
    ];
    for (i, (method, params)) in requests.iter().enumerate() {
        let mut params = params.clone();
        params["textDocument"] = json!({ "uri": uri });
        messages.push(json!({
            "jsonrpc": "2.0", "id": 10 + i, "method": method, "params": params
        }));
    }
    messages.push(json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null }));
    messages.push(json!({ "jsonrpc": "2.0", "method": "exit", "params": null }));
    let responses = run_session(&messages);
    let _ = std::fs::remove_dir_all(&root);
    (folder, responses)
}

#[test]
fn a_file_belongs_to_the_project_of_its_p_toml() {
    let toml = "[project]\nname = \"lock\"\n";
    let uses = "machine Uses { start state S { on eShared do { } } }\n";
    let shared = ("src/Shared.p", "event eShared;\n");
    let open = |name: &str, files: &[(&str, &str)], open: &str| {
        messages_in_project(name, files, open, uses)
    };
    let unknown = |messages: Vec<String>| messages.iter().any(|m| m.contains("'eShared'"));

    let project = [("p.toml", toml), shared];
    assert_eq!(open("toml", &project, "src/Uses.p"), [""; 0]);
    assert_eq!(open("toml-deep", &project, "test/deep/Uses.p"), [""; 0]);
    // It wins over a `.pproj` in the same folder, which knows only the open file.
    let pproj = "<Project><InputFiles><PFile>src/Uses.p</PFile></InputFiles></Project>";
    let both = [
        ("A.pproj", pproj),
        ("p.toml", toml),
        shared,
        ("src/Uses.p", uses),
    ];
    assert_eq!(open("toml-pproj", &both, "src/Uses.p"), [""; 0]);
    let only = [both[0], both[2], both[3]];
    assert!(unknown(open("pproj", &only, "src/Uses.p")));
    // The nearest project is the right one.
    let nested = [
        ("p.toml", toml),
        shared,
        ("inner/p.toml", toml),
        ("inner/src/B.p", "event eB;"),
    ];
    assert!(unknown(open("toml-nested", &nested, "inner/src/Uses.p")));

    // A mistake in the project file is shown there.
    let broken = [("p.toml", "[project]\nname = 5"), shared];
    let expected = ["p.toml: 'name' has to be a text in quotes"];
    assert_eq!(open("toml-broken", &broken, "src/Uses.p"), expected);
}

const APP_TOML: &str = "\
[project]
name = \"app\"
[dependencies]
common = { path = \"../common\" }
";

/// `common` uses `util`, which `app` does not list.
const PROJECTS: [(&str, &str); 6] = [
    ("app/p.toml", APP_TOML),
    ("app/src/Own.p", "event eOwn: common.Row;\n"),
    (
        "common/p.toml",
        "[project]\nname = \"common\"\n[dependencies]\nutil = { path = \"../util\" }\n",
    ),
    (
        "common/src/Timer.p",
        "enum Color { RED, BLUE }
type Row = (n: int, t: util.Tag);
event eTimeout: Row;
event eNobody;
const LIMIT = 5;
fun Next(n: int): int { return n + LIMIT; }
pure double(n: int): int = n + n;
machine Timer {
    var user: machine;
    start state S { on eNobody do { } }
}
lemma L { invariant positive: LIMIT > 0; }
test tcTimer { system { Timer }; main Timer; }
",
    ),
    ("util/p.toml", "[project]\nname = \"util\"\n"),
    (
        "util/src/Tag.p",
        "type Tag = int;\nmachine Deep { start state S { } }\n",
    ),
];

fn labels(result: &Value) -> Vec<&str> {
    let items = result.as_array().expect("a list of completions");
    items
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect()
}

/// Completion works in the middle of typing, when the file has mistakes.
#[test]
fn names_of_another_project_are_completed() {
    let complete = |text: &str| -> Value {
        let (before, after) = text.split_once('|').expect("a `|` at the cursor");
        let line = before.matches('\n').count();
        let column = before.len() - before.rfind('\n').map_or(0, |i| i + 1);
        let request = json!({ "position": { "line": line, "character": column } });
        let text = format!("{before}{after}");
        let requests = [("textDocument/completion", request)];
        let (_, responses) =
            ask_in_project("complete", &PROJECTS, "app/src/Main.p", &text, &requests);
        find_response(&responses, 10)["result"].clone()
    };
    let common = [
        "BLUE", "Color", "L", "LIMIT", "Next", "RED", "Row", "Timer", "double", "eNobody",
        "eTimeout", "positive",
    ];
    for text in [
        "machine M { var t: common.|",
        "machine M { var t: common.Ti|",
        "machine M { start state S { entry { send this, common.| } } }",
        "import common.{|",
        "import common.{Timer, |};",
        "import common.{Ti|};\nmachine M { }",
        "import common.|",
    ] {
        assert_eq!(labels(&complete(text)), common, "{text}");
    }
    let items = complete("event eA: common.|;");
    let detail = |label: &str| {
        let items = items.as_array().unwrap();
        let item = items.iter().find(|i| i["label"] == label).unwrap();
        (
            item["kind"].as_u64().unwrap(),
            item["detail"].as_str().unwrap(),
        )
    };
    assert_eq!(detail("Timer"), (7, "machine of common"));
    assert_eq!(detail("RED"), (20, "value of Color of common"));
    assert_eq!(detail("positive"), (10, "invariant of common"));

    assert_eq!(labels(&complete("import |")), ["common", "std"]);
    for text in [
        // Here, `common` is a field, and the import has ended.
        "machine M { start state S { entry { x = r.common.| } } }",
        "import common.{Timer}; machine M { start state S { | } }",
        // It is used by `common`, and not by `app`.
        "machine M { var t: util.| }",
    ] {
        let found = complete(text);
        assert!(labels(&found).contains(&"while"), "{text}: {found}");
        assert!(!labels(&found).contains(&"Color"), "{text}: {found}");
        assert!(!labels(&found).contains(&"Tag"), "{text}: {found}");
    }

    // Everywhere else, they have their full names, and the short ones that the file imports.
    let found =
        complete("import common.{Timer, RED};\nmachine M { start state S { entry { | } } }");
    let found = labels(&found);
    for name in [
        "common",
        "import",
        "eOwn",
        "common.Timer",
        "Timer",
        "common.Color",
        "common.RED",
        "RED",
        "common.BLUE",
        "common.eTimeout",
        "common.Next",
        "common.double",
        "common.LIMIT",
        "common.Row",
    ] {
        assert!(found.contains(&name), "{name} is missing: {found:?}");
    }
    for name in [
        "BLUE",
        "Color",
        "eTimeout",
        "Next",
        "LIMIT",
        "Row",
        "util",
        "util.Tag",
        "util.Deep",
        "tcTimer",
        "common.tcTimer",
    ] {
        assert!(!found.contains(&name), "{name} is not usable: {found:?}");
    }
}

/// Two projects have a `Thing`, and the short name is only for the one that is imported.
#[test]
fn completes_the_short_name_of_what_is_imported() {
    let app = "[project]\nname = \"app\"\n[dependencies]\none = { path = \"../one\" }\n\
               two = { path = \"../two\" }\n";
    let files = [
        ("one/p.toml", "[project]\nname = \"one\"\n"),
        ("one/src/One.p", "event Thing;\n"),
        ("two/p.toml", "[project]\nname = \"two\"\n"),
        ("two/src/Two.p", "machine Thing { start state S { } }\n"),
        ("app/p.toml", app),
    ];
    let text = "import two.{Thing};\nmachine M { start state S { } }\n";
    let position = json!({ "position": { "line": 1, "character": 27 } });
    let requests = [("textDocument/completion", position)];
    let (_, responses) = ask_in_project("short_names", &files, "app/src/Main.p", text, &requests);
    let items = find_response(&responses, 10)["result"].clone();
    let mut things: Vec<(&str, u64)> = (items.as_array().unwrap().iter())
        .map(|i| (i["label"].as_str().unwrap(), i["kind"].as_u64().unwrap()))
        .filter(|(label, _)| label.ends_with("Thing"))
        .collect();
    things.sort_unstable();
    assert_eq!(things, [("Thing", 7), ("one.Thing", 23), ("two.Thing", 7)]);
}

/// Tests can use other projects too.
#[test]
fn completes_names_of_another_project_in_a_test_file() {
    let text = "machine Driver { var t: common.";
    let position = json!({ "position": { "line": 0, "character": text.len() } });
    let requests = [("textDocument/completion", position)];
    let (_, responses) = ask_in_project("test_file", &PROJECTS, "app/test/T.p", text, &requests);
    let found = find_response(&responses, 10)["result"].clone();
    assert!(labels(&found).contains(&"Timer"), "{found}");
    assert!(!labels(&found).contains(&"while"), "{found}");
}

const USES: &str = "\
import common.{Timer, RED};
event eMine: int;
machine M {
    var t: common.Timer;
    var c: common.Color;
    start state S {
        entry {
            t = new Timer();
            c = RED;
            assert common.Next(1) == 6;
            send this, eMine, common.LIMIT;
        }
        on eMine do (n: int) { }
    }
}
test tc { system { M, common.Timer }; main M; }
";

#[test]
fn names_of_another_project_have_hover_definition_and_references() {
    let hover = |needle: &str| {
        let position = json!({ "position": position(USES, needle) });
        ("textDocument/hover", position)
    };
    let definition = |needle: &str| {
        let position = json!({ "position": position(USES, needle) });
        ("textDocument/definition", position)
    };
    let mut references = json!({ "position": position(USES, "Timer, RED") });
    references["context"] = json!({ "includeDeclaration": true });
    let requests = [
        hover("common.Timer;"),
        hover("Timer, RED"),
        hover("common.LIMIT"),
        definition("Timer;"),
        definition("Timer, RED"),
        definition("Timer()"),
        definition("RED};"),
        definition("common.Next"),
        ("textDocument/references", references),
    ];
    let (folder, responses) = ask_in_project("hover", &PROJECTS, "app/src/Main.p", USES, &requests);
    let result = |i: i64| &find_response(&responses, 10 + i)["result"];
    for i in [0, 1] {
        let text = result(i)["contents"]["value"].as_str().unwrap();
        assert!(text.contains("machine common.Timer"), "{text}");
    }
    let text = result(2)["contents"]["value"].as_str().unwrap();
    assert!(text.contains("common.LIMIT"), "{text}");

    let place = |found: &Value| {
        let file = found["uri"].as_str().unwrap().strip_prefix(&folder);
        let file = file.expect("a file of the test").to_string();
        let start = &found["range"]["start"];
        let (line, column) = (start["line"].as_u64(), start["character"].as_u64());
        (file, line.unwrap(), column.unwrap())
    };
    let timer = "/common/src/Timer.p".to_string();
    for i in [3, 4, 5] {
        assert_eq!(place(result(i)), (timer.clone(), 7, 8), "{i}");
    }
    assert_eq!(place(result(6)), (timer.clone(), 0, 13));
    assert_eq!(place(result(7)), (timer.clone(), 5, 4));

    let own = "/app/src/Main.p".to_string();
    let mut found: Vec<_> = result(8).as_array().unwrap().iter().map(place).collect();
    found.sort();
    let expected = [
        (own.clone(), 0, 15),
        (own.clone(), 3, 11),
        (own.clone(), 7, 20),
        (own, 15, 22),
        (timer, 7, 8),
    ];
    assert_eq!(found, expected);
}

const USES_STD: &str = "\
import std.{Timer};
machine M {
    var t: Timer;
    start state S {
        entry { t = new Timer(this); std.StartTimer(t); }
        on std.eTimeOut do { }
    }
}
test tc { system { std.Timer }; main M; }
";

/// `std` is there for each file, in a project or not, and before anything uses it.
#[test]
fn names_of_the_library_are_completed() {
    let library = [
        "CancelTimer",
        "FailureInjector",
        "StartTimer",
        "Timer",
        "eCancelTimer",
        "eNodeFailed",
        "eStartTimer",
        "eTimeOut",
    ];
    let loose: [(&str, &str); 0] = [];
    for files in [&PROJECTS[..], &loose] {
        let complete = |text: &str| {
            let position = json!({ "position": { "line": 0, "character": text.len() } });
            let requests = [("textDocument/completion", position)];
            let (_, responses) = ask_in_project("std", files, "app/src/Main.p", text, &requests);
            find_response(&responses, 10)["result"].clone()
        };
        for text in [
            "machine M { var t: std.",
            "import std.{",
            "import std.{Timer, ",
        ] {
            assert_eq!(labels(&complete(text)), library, "{text}");
        }
        let found = complete("event eA: std.");
        assert_eq!(found[3]["detail"], "machine of std");
        let found = complete("machine M { var t: ");
        assert!(labels(&found).contains(&"std"), "{found}");
        assert!(!labels(&found).contains(&"std.Timer"), "{found}");
    }
}

#[test]
fn names_of_the_library_have_hover_and_references_but_no_rename() {
    let at = |needle: &str| json!({ "position": position(USES_STD, needle) });
    let mut references = at("Timer;");
    references["context"] = json!({ "includeDeclaration": true });
    let mut rename = at("Timer;");
    rename["newName"] = json!("Clock");
    let requests = [
        ("textDocument/hover", at("Timer;")),
        ("textDocument/hover", at("std.StartTimer")),
        ("textDocument/references", references),
        ("textDocument/rename", rename),
        ("textDocument/prepareRename", at("Timer;")),
        ("textDocument/definition", at("Timer;")),
    ];
    let (_, responses) = ask_in_project("std_uses", &[], "Main.p", USES_STD, &requests);
    let response = |i: i64| find_response(&responses, 10 + i);
    let hover = |i: i64| response(i)["result"]["contents"]["value"].clone();
    let text = hover(0).as_str().unwrap().to_string();
    assert!(text.contains("machine std.Timer"), "{text}");
    let text = hover(1).as_str().unwrap().to_string();
    assert!(text.contains("std.StartTimer"), "{text}");
    let lines: Vec<u64> = (response(2)["result"].as_array().unwrap().iter())
        .map(|place| place["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [0, 2, 4, 8]);
    let refused = "this belongs to 'std', the library that comes with p";
    assert_eq!(response(3)["error"]["message"], refused);
    assert_eq!(response(4)["result"], Value::Null);
    // This server has no folder for the library, so there is no file to show.
    assert_eq!(response(5)["result"], Value::Null);

    // Its own mistakes and warnings would be ours, and nothing about it is published.
    let published = (responses.iter())
        .filter(|r| r["method"] == "textDocument/publishDiagnostics")
        .map(|r| {
            (
                r["params"]["uri"].clone(),
                r["params"]["diagnostics"].clone(),
            )
        });
    for (uri, diagnostics) in published {
        assert!(uri.as_str().unwrap().ends_with("/Main.p"), "{uri}");
        assert_eq!(diagnostics, json!([]));
    }
}

#[test]
fn another_project_that_uses_the_library_is_completed() {
    let common = "event eA: std.Timer;
fun F(x: any): std.Timer { return x as std.Timer; }
machine M { var t: std.Timer; start state S { on std.eTimeOut do { } } }
type T = (timer: std.Timer);
";
    let files = [
        ("common/p.toml", "[project]\nname = \"common\"\n"),
        ("common/src/C.p", common),
        ("app/p.toml", APP_TOML),
    ];
    let text = "machine M { var t: common.";
    let position = json!({ "position": { "line": 0, "character": text.len() } });
    let requests = [("textDocument/completion", position)];
    let (_, responses) = ask_in_project("std_there", &files, "app/src/Main.p", text, &requests);
    let found = find_response(&responses, 10)["result"].clone();
    assert_eq!(labels(&found), ["F", "M", "T", "eA"]);
}

/// An editor can only show files, so the server writes those of the library that a program uses.
#[test]
fn the_definition_of_a_library_name_is_in_a_file() {
    let folder = std::env::temp_dir().join(format!("p4-lsp-library-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let mut server = p_lsp::LspServer::new();
    server.workspace.library_folder = Some(folder.clone());
    let uri = "file:///nowhere/Main.p";
    let mut place = |text: &str| {
        let docs = &mut server.workspace;
        docs.open_document(uri.to_string(), 1, text.to_string());
        let snapshot = docs.analyze(Some(uri));
        let (line, character) = pos_of(text, "Timer;");
        let position = p_lsp::protocol::Position { line, character };
        let found = p_lsp::features::goto_definition(snapshot, uri, position);
        found.map(|found| (found.uri, found.range.start.line))
    };
    let file = folder.join("Timer.p");
    let text = p_driver::library::LIBRARY[1].text;
    let line = text.lines().position(|l| l.starts_with("machine Timer"));
    let expected = (path_to_uri(&file.to_string_lossy()), line.unwrap() as u32);
    assert_eq!(place(USES_STD), Some(expected.clone()));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    assert!(!folder.join("FailureInjector.p").exists());
    // Whatever somebody writes there, it shows what `p` uses.
    std::fs::write(&file, "event eOther;").unwrap();
    assert_eq!(place(USES_STD), Some(expected));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    let _ = std::fs::remove_dir_all(&folder);
}

/// The tests of `common`, which are not read here, can use its names as well.
#[test]
fn names_of_another_project_are_renamed_there() {
    let rename = |needle: &str, new_name: &str| {
        let params = json!({ "position": position(USES, needle), "newName": new_name });
        ("textDocument/rename", params)
    };
    let prepare = |needle: &str| {
        let position = json!({ "position": position(USES, needle) });
        ("textDocument/prepareRename", position)
    };
    let requests = [
        rename("common.Timer;", "Clock"),
        rename("Timer()", "Clock"),
        rename("common.LIMIT", "MAX"),
        rename("eMine", "common"),
        rename("M {", "Timer"),
        rename("eMine", "eYours"),
        prepare("common.Timer;"),
        prepare("Timer, RED"),
        prepare("eMine"),
        rename("eMine", "std"),
    ];
    let (_, responses) = ask_in_project("rename", &PROJECTS, "app/src/Main.p", USES, &requests);
    let error = |i: i64| find_response(&responses, 10 + i)["error"]["message"].clone();
    let there = "this belongs to the project 'common'; rename it there";
    for i in [0, 1, 2] {
        assert_eq!(error(i), there, "{i}");
    }
    assert_eq!(error(3), "'common' is the name of a project");
    assert_eq!(error(4), "a file imports 'common.Timer'");
    assert_eq!(error(9), "'std' is the name of a project");
    let expected = [
        "event [eMine]: int;",
        "send this, [eMine], common.LIMIT;",
        "on [eMine] do (n: int) { }",
    ];
    assert_eq!(
        renamed(USES, &find_response(&responses, 15)["result"]),
        expected
    );
    assert_eq!(find_response(&responses, 16)["result"], Value::Null);
    assert_eq!(find_response(&responses, 17)["result"], Value::Null);
    assert_eq!(
        find_response(&responses, 18)["result"]["placeholder"],
        "eMine"
    );
}

#[test]
fn messages_and_fixes_know_other_projects() {
    let open = |text: &str, files: &[(&str, &str)], requests: &[(&str, Value)]| {
        ask_in_project("fixes", files, "app/src/Main.p", text, requests).1
    };
    // What is needed for a fix: the full name, or a similar one.
    for (text, wrong, right) in [
        ("machine M { var t: Timer; }", "Timer", "common.Timer"),
        (
            "fun F(t: machine) { StartTimer(t); }",
            "StartTimer",
            "std.StartTimer",
        ),
        ("machine M { var t: std.Tmer; }", "std.Tmer", "std.Timer"),
        (
            "machine M { var t: common.Tmer; }",
            "common.Tmer",
            "common.Timer",
        ),
        (
            "machine M { var t: comon.Timer; }",
            "comon.Timer",
            "common.Timer",
        ),
    ] {
        let start = position(text, wrong);
        let context = json!({ "diagnostics": [] });
        let request = json!({ "range": { "start": start, "end": start }, "context": context });
        let responses = open(text, &PROJECTS, &[("textDocument/codeAction", request)]);
        let actions = &find_response(&responses, 10)["result"];
        let title = format!("Replace '{wrong}' with '{right}'");
        assert_eq!(actions[0]["title"], title, "{text}: {actions}");
        assert_eq!(actions.as_array().unwrap().len(), 1, "{actions}");
    }

    // A cast to a type of another project keeps its meaning.
    let text = "fun F(x: any): common.Row {\nreturn x as common.Row;\n}\n";
    let request = json!({ "options": { "tabSize": 4, "insertSpaces": true } });
    let responses = open(
        text,
        &PROJECTS,
        &[("textDocument/formatting", request.clone())],
    );
    let edits = &find_response(&responses, 10)["result"];
    let expected = "fun F(x: any): common.Row {\n    return x as common.Row;\n}\n";
    assert_eq!(edits[0]["newText"], expected, "{edits}");
    // Without a usable `p.toml`, nobody knows what it means.
    let broken = [("app/p.toml", "[project]\nname = 5")];
    let responses = open(text, &broken, &[("textDocument/formatting", request)]);
    assert_eq!(find_response(&responses, 10)["result"], json!([]));

    // The handler for `eNobody` in `common` is no concern of `app`, but a mistake there is.
    let published = |files: &[(&str, &str)], text: &str| {
        let responses = open(text, files, &[]);
        let shown = responses
            .iter()
            .filter(|r| r["method"] == "textDocument/publishDiagnostics");
        let mut out = Vec::new();
        for shown in shown {
            let file = shown["params"]["uri"].as_str().unwrap();
            let file = file.rsplit('/').next().unwrap().to_string();
            for message in shown["params"]["diagnostics"].as_array().unwrap() {
                out.push((
                    file.clone(),
                    message["message"].as_str().unwrap().to_string(),
                ));
            }
        }
        out
    };
    let own = "event eGo;
machine Main { start state S { entry { new common.Timer(); } on eGo do { } } }
test tc { system { common.Timer }; main Main; }
";
    let found = published(&PROJECTS, own);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].0 == "Main.p" && found[0].1.contains("'eGo'"),
        "{found:?}"
    );
    let mut files = PROJECTS;
    files[3].1 = "machine Timer { var x: Nothing; }\n";
    files[1].1 = "event eOwn;\n";
    let found = published(&files, "event eGo;");
    let messages: Vec<&str> = found.iter().map(|(_, m)| m.as_str()).collect();
    assert!(found.iter().any(|(file, _)| file == "Timer.p"), "{found:?}");
    assert!(
        messages.iter().any(|m| m.contains("'Nothing'")),
        "{found:?}"
    );
}
