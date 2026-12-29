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

/// Escapes `/` and `~` for JSON Pointer lookups (RFC 6901).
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
