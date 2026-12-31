//! LSP 3.17 JSON-RPC 2.0 request/notification dispatcher and stdio server loop.

use std::io::{BufRead, Write};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::analysis::WorkspaceState;
use crate::features;
use crate::protocol::{
    CodeActionParams, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, DocumentFormattingParams,
    DocumentSymbolParams, ReadMessageOutcome, ReferenceParams, RenameParams, RpcErrorResponse,
    RpcNotification, RpcSuccessResponse, TextDocumentPositionParams, error_codes,
    read_message_outcome, uri_to_path, write_message,
};

/// Stateful LSP 3.17 server wrapping [`WorkspaceState`] over generic streams.
#[derive(Default)]
pub struct LspServer {
    pub workspace: WorkspaceState,
    pub initialized: bool,
    pub shutdown_requested: bool,
    pub should_exit: bool,
    pub saw_exit: bool,
}

impl LspServer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the LSP 3.17 §3.1.2 process exit code: `0` when `shutdown` was received prior to
    /// `exit` (or on clean EOF without `exit`), and `1` when `exit` arrived without a prior
    /// `shutdown` request.
    #[inline]
    pub fn exit_code(&self) -> i32 {
        if self.saw_exit && !self.shutdown_requested {
            1
        } else {
            0
        }
    }

    /// Runs the JSON-RPC 2.0 message loop until `exit` or EOF.
    pub fn run<R: BufRead, W: Write>(
        &mut self,
        mut reader: R,
        mut writer: W,
    ) -> Result<(), String> {
        while !self.should_exit {
            match read_message_outcome(&mut reader)? {
                ReadMessageOutcome::Eof => break,
                ReadMessageOutcome::ParseError(err) => {
                    write_message(
                        &mut writer,
                        &RpcErrorResponse::new(Value::Null, error_codes::PARSE_ERROR, err),
                    )?;
                }
                ReadMessageOutcome::Message(msg) => {
                    self.handle_message(msg, &mut writer)?;
                }
            }
        }
        Ok(())
    }

    /// Dispatches a single parsed JSON-RPC 2.0 request or notification.
    pub fn handle_message<W: Write>(&mut self, msg: Value, writer: &mut W) -> Result<(), String> {
        let Some(obj) = msg.as_object() else {
            return write_message(
                writer,
                &RpcErrorResponse::new(
                    Value::Null,
                    error_codes::INVALID_REQUEST,
                    "JSON-RPC message must be a JSON object",
                ),
            );
        };

        let raw_id = obj.get("id");
        let valid_id = raw_id.filter(|v| is_valid_rpc_id(v)).cloned();

        if obj.get("jsonrpc") != Some(&Value::String("2.0".to_string())) {
            return write_message(
                writer,
                &RpcErrorResponse::new(
                    valid_id.unwrap_or(Value::Null),
                    error_codes::INVALID_REQUEST,
                    "missing or invalid 'jsonrpc' field (expected \"2.0\")",
                ),
            );
        }

        if raw_id.is_some() && valid_id.is_none() {
            return write_message(
                writer,
                &RpcErrorResponse::new(
                    Value::Null,
                    error_codes::INVALID_REQUEST,
                    "invalid JSON-RPC 'id' (must be a string, number, or null)",
                ),
            );
        }

        let method = match obj.get("method") {
            Some(Value::String(m)) => m.clone(),
            Some(_) => {
                return write_message(
                    writer,
                    &RpcErrorResponse::new(
                        valid_id.unwrap_or(Value::Null),
                        error_codes::INVALID_REQUEST,
                        "'method' field must be a string",
                    ),
                );
            }
            None => {
                // Per JSON-RPC 2.0 §5, silently ignore client responses (`result` or `error` without `method`).
                if obj.contains_key("result") || obj.contains_key("error") {
                    return Ok(());
                }
                return write_message(
                    writer,
                    &RpcErrorResponse::new(
                        valid_id.unwrap_or(Value::Null),
                        error_codes::INVALID_REQUEST,
                        "missing 'method' field in JSON-RPC request",
                    ),
                );
            }
        };

        let params = obj.get("params").cloned().unwrap_or(Value::Null);

        match valid_id {
            Some(req_id) => self.handle_request(req_id, &method, params, writer),
            None => self.handle_notification(&method, params, writer),
        }
    }

    fn handle_request<W: Write>(
        &mut self,
        id: Value,
        method: &str,
        params: Value,
        writer: &mut W,
    ) -> Result<(), String> {
        if self.shutdown_requested {
            return write_message(
                writer,
                &RpcErrorResponse::new(
                    id,
                    error_codes::INVALID_REQUEST,
                    format!("server is shutting down; rejecting request '{method}'"),
                ),
            );
        }

        if method == "initialize" {
            if self.initialized {
                return write_message(
                    writer,
                    &RpcErrorResponse::new(
                        id,
                        error_codes::INVALID_REQUEST,
                        "server has already been initialized",
                    ),
                );
            }
            self.extract_workspace_roots(&params);
            self.initialized = true;
            let result = server_capabilities_response();
            return write_message(writer, &RpcSuccessResponse::new(id, result));
        }

        if !self.initialized {
            return write_message(
                writer,
                &RpcErrorResponse::new(
                    id,
                    error_codes::SERVER_NOT_INITIALIZED,
                    "server has not been initialized yet",
                ),
            );
        }

        match method {
            "shutdown" => {
                self.shutdown_requested = true;
                write_message(writer, &RpcSuccessResponse::new(id, Value::Null))
            }
            "textDocument/hover" => {
                let p: TextDocumentPositionParams = match parse_params(params) {
                    Ok(v) => v,
                    Err(e) => {
                        return write_message(
                            writer,
                            &RpcErrorResponse::new(id, error_codes::INVALID_PARAMS, e),
                        );
                    }
                };
                self.ensure_analyzed(&p.text_document.uri);
                let hover = self
                    .workspace
                    .snapshot
                    .as_ref()
                    .and_then(|s| features::hover(s, &p.text_document.uri, p.position));
                let result = serde_json::to_value(hover)
                    .map_err(|e| format!("failed to serialize hover: {e}"))?;
                write_message(writer, &RpcSuccessResponse::new(id, result))
            }
            "textDocument/definition" => {
                let p: TextDocumentPositionParams = match parse_params(params) {
                    Ok(v) => v,
                    Err(e) => {
                        return write_message(
                            writer,
                            &RpcErrorResponse::new(id, error_codes::INVALID_PARAMS, e),
                        );
                    }
                };
                self.ensure_analyzed(&p.text_document.uri);
                let loc =
                    self.workspace.snapshot.as_ref().and_then(|s| {
                        features::goto_definition(s, &p.text_document.uri, p.position)
                    });
                let result = serde_json::to_value(loc)
                    .map_err(|e| format!("failed to serialize definition: {e}"))?;
                write_message(writer, &RpcSuccessResponse::new(id, result))
            }
            "textDocument/references" => {
                let p: ReferenceParams = match parse_params(params) {
                    Ok(v) => v,
                    Err(e) => {
                        return write_message(
                            writer,
                            &RpcErrorResponse::new(id, error_codes::INVALID_PARAMS, e),
                        );
                    }
                };
                self.ensure_analyzed(&p.text_document.uri);
                let locs = self
                    .workspace
                    .snapshot
                    .as_ref()
                    .map(|s| {
                        features::find_references(
                            s,
                            &p.text_document.uri,
                            p.position,
                            p.context.include_declaration,
                        )
                    })
                    .unwrap_or_default();
                let result = serde_json::to_value(locs)
                    .map_err(|e| format!("failed to serialize references: {e}"))?;
                write_message(writer, &RpcSuccessResponse::new(id, result))
            }
            "textDocument/prepareRename" => {
                let p: TextDocumentPositionParams = match parse_params(params) {
                    Ok(v) => v,
                    Err(e) => {
                        return write_message(
                            writer,
                            &RpcErrorResponse::new(id, error_codes::INVALID_PARAMS, e),
                        );
                    }
                };
                self.ensure_analyzed(&p.text_document.uri);
                let prep =
                    self.workspace.snapshot.as_ref().and_then(|s| {
                        features::prepare_rename(s, &p.text_document.uri, p.position)
                    });
                let result = serde_json::to_value(prep)
                    .map_err(|e| format!("failed to serialize prepareRename: {e}"))?;
                write_message(writer, &RpcSuccessResponse::new(id, result))
            }
            "textDocument/rename" => {
                let p: RenameParams = match parse_params(params) {
                    Ok(v) => v,
                    Err(e) => {
                        return write_message(
                            writer,
                            &RpcErrorResponse::new(id, error_codes::INVALID_PARAMS, e),
                        );
                    }
                };
                self.ensure_analyzed(&p.text_document.uri);
                let res = match self.workspace.snapshot.as_ref() {
                    Some(s) => features::rename(s, &p.text_document.uri, p.position, &p.new_name),
                    None => Ok(None),
                };
                match res {
                    Ok(edit) => {
                        let result = serde_json::to_value(edit)
                            .map_err(|e| format!("failed to serialize rename: {e}"))?;
                        write_message(writer, &RpcSuccessResponse::new(id, result))
                    }
                    Err(msg) => write_message(
                        writer,
                        &RpcErrorResponse::new(id, error_codes::INVALID_PARAMS, msg),
                    ),
                }
            }
            "textDocument/codeAction" => {
                let p: CodeActionParams = match parse_params(params) {
                    Ok(v) => v,
                    Err(e) => {
                        return write_message(
                            writer,
                            &RpcErrorResponse::new(id, error_codes::INVALID_PARAMS, e),
                        );
                    }
                };
                self.ensure_analyzed(&p.text_document.uri);
                let actions = self
                    .workspace
                    .snapshot
                    .as_ref()
                    .map(|s| features::code_actions(s, &p.text_document.uri, p.range))
                    .unwrap_or_default();
                let result = serde_json::to_value(actions)
                    .map_err(|e| format!("failed to serialize codeAction: {e}"))?;
                write_message(writer, &RpcSuccessResponse::new(id, result))
            }
            "textDocument/formatting" => {
                let p: DocumentFormattingParams = match parse_params(params) {
                    Ok(v) => v,
                    Err(e) => {
                        return write_message(
                            writer,
                            &RpcErrorResponse::new(id, error_codes::INVALID_PARAMS, e),
                        );
                    }
                };
                let uri = &p.text_document.uri;
                let text = self.workspace.document_text(uri);
                let edits = text
                    .zip(self.workspace.projects_used_by(uri))
                    .map(|(text, projects)| {
                        features::format_document(&text, p.options.tab_size, &projects)
                    })
                    .unwrap_or_default();
                let result = serde_json::to_value(edits)
                    .map_err(|e| format!("failed to serialize formatting: {e}"))?;
                write_message(writer, &RpcSuccessResponse::new(id, result))
            }
            "textDocument/documentSymbol" => {
                let p: DocumentSymbolParams = match parse_params(params) {
                    Ok(v) => v,
                    Err(e) => {
                        return write_message(
                            writer,
                            &RpcErrorResponse::new(id, error_codes::INVALID_PARAMS, e),
                        );
                    }
                };
                self.ensure_analyzed(&p.text_document.uri);
                let syms = self
                    .workspace
                    .snapshot
                    .as_ref()
                    .map(|s| features::document_symbols(s, &p.text_document.uri))
                    .unwrap_or_default();
                let result = serde_json::to_value(syms)
                    .map_err(|e| format!("failed to serialize documentSymbol: {e}"))?;
                write_message(writer, &RpcSuccessResponse::new(id, result))
            }
            "textDocument/completion" => {
                let p: TextDocumentPositionParams = match parse_params(params) {
                    Ok(v) => v,
                    Err(e) => {
                        return write_message(
                            writer,
                            &RpcErrorResponse::new(id, error_codes::INVALID_PARAMS, e),
                        );
                    }
                };
                self.ensure_analyzed(&p.text_document.uri);
                let items = self
                    .workspace
                    .snapshot
                    .as_ref()
                    .map(|s| features::completions(s, &p.text_document.uri, p.position))
                    .unwrap_or_default();
                let result = serde_json::to_value(items)
                    .map_err(|e| format!("failed to serialize completion: {e}"))?;
                write_message(writer, &RpcSuccessResponse::new(id, result))
            }
            other => write_message(
                writer,
                &RpcErrorResponse::new(
                    id,
                    error_codes::METHOD_NOT_FOUND,
                    format!("unsupported LSP request method '{other}'"),
                ),
            ),
        }
    }

    fn handle_notification<W: Write>(
        &mut self,
        method: &str,
        params: Value,
        writer: &mut W,
    ) -> Result<(), String> {
        if method == "exit" {
            self.saw_exit = true;
            self.should_exit = true;
            return Ok(());
        }

        if !self.initialized || self.shutdown_requested {
            return Ok(());
        }

        match method {
            "initialized" => Ok(()),
            "textDocument/didOpen" => {
                if let Ok(p) = parse_params::<DidOpenTextDocumentParams>(params) {
                    let uri = p.text_document.uri;
                    self.workspace.open_document(
                        uri.clone(),
                        p.text_document.version,
                        p.text_document.text,
                    );
                    self.workspace.analyze(Some(&uri));
                    self.publish_all_diagnostics(writer)?;
                }
                Ok(())
            }
            "textDocument/didChange" => {
                if let Ok(p) = parse_params::<DidChangeTextDocumentParams>(params) {
                    let uri = p.text_document.uri;
                    if self.workspace.change_document(
                        &uri,
                        p.text_document.version,
                        &p.content_changes,
                    ) {
                        self.workspace.analyze(Some(&uri));
                        self.publish_all_diagnostics(writer)?;
                    }
                }
                Ok(())
            }
            "textDocument/didSave" => {
                if let Ok(p) = parse_params::<DidSaveTextDocumentParams>(params) {
                    let uri = p.text_document.uri;
                    self.workspace.save_document(&uri, p.text);
                    self.workspace.analyze(Some(&uri));
                    self.publish_all_diagnostics(writer)?;
                }
                Ok(())
            }
            "textDocument/didClose" => {
                if let Ok(p) = parse_params::<DidCloseTextDocumentParams>(params) {
                    self.workspace.close_document(&p.text_document.uri);
                    let next_uri = self.workspace.open_docs.keys().next().cloned();
                    self.workspace.analyze(next_uri.as_deref());
                    self.publish_all_diagnostics(writer)?;
                }
                Ok(())
            }
            // Ignore optional client notifications such as `$/cancelRequest` and `$/setTrace`.
            _ => Ok(()),
        }
    }

    fn ensure_analyzed(&mut self, uri: &str) {
        let already_covered = self
            .workspace
            .snapshot
            .as_ref()
            .is_some_and(|s| s.file_id_for_uri(uri).is_some());
        if !already_covered {
            self.workspace.analyze(Some(uri));
        }
    }

    fn publish_all_diagnostics<W: Write>(&mut self, writer: &mut W) -> Result<(), String> {
        let notifications = features::collect_publish_diagnostics(&mut self.workspace);
        for params in notifications {
            write_message(
                writer,
                &RpcNotification::new("textDocument/publishDiagnostics", params),
            )?;
        }
        Ok(())
    }

    fn extract_workspace_roots(&mut self, params: &Value) {
        let mut roots = Vec::new();
        if let Some(folders) = params.get("workspaceFolders").and_then(Value::as_array) {
            for f in folders {
                if let Some(uri) = f.get("uri").and_then(Value::as_str)
                    && let Some(path) = uri_to_path(uri)
                {
                    roots.push(path);
                }
            }
        }
        if roots.is_empty() {
            if let Some(root_uri) = params.get("rootUri").and_then(Value::as_str)
                && let Some(path) = uri_to_path(root_uri)
            {
                roots.push(path);
            } else if let Some(root_path) = params.get("rootPath").and_then(Value::as_str)
                && !root_path.is_empty()
            {
                roots.push(root_path.to_string());
            }
        }
        self.workspace.set_workspace_roots(roots);
    }
}

fn is_valid_rpc_id(v: &Value) -> bool {
    matches!(v, Value::String(_) | Value::Number(_) | Value::Null)
}

fn parse_params<T: DeserializeOwned>(params: Value) -> Result<T, String> {
    serde_json::from_value(params).map_err(|e| format!("invalid LSP params: {e}"))
}

fn server_capabilities_response() -> Value {
    json!({
        "capabilities": {
            "positionEncoding": "utf-16",
            "textDocumentSync": {
                "openClose": true,
                "change": 2,
                "save": {
                    "includeText": true
                }
            },
            "hoverProvider": true,
            "definitionProvider": true,
            "referencesProvider": true,
            "renameProvider": {
                "prepareProvider": true
            },
            "codeActionProvider": {
                "codeActionKinds": ["quickfix"]
            },
            "documentFormattingProvider": true,
            "documentSymbolProvider": true,
            "completionProvider": {
                "triggerCharacters": [".", ":"]
            }
        },
        "serverInfo": {
            "name": "p4-lsp",
            "version": env!("CARGO_PKG_VERSION")
        }
    })
}
