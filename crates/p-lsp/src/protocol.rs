//! LSP 3.17 JSON-RPC 2.0 framing, wire types, URI helpers, and UTF-16 position conversions.

use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};

use p_span::{SourceFile, SourceMap, Span};
use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---- JSON-RPC 2.0 Framing ----

/// Maximum allowed JSON-RPC payload size (64 MiB) to prevent OOM DoS from untrusted headers.
pub const MAX_CONTENT_LENGTH: usize = 64 * 1024 * 1024;
/// Maximum allowed byte length of a single LSP header line (8 KiB).
pub const MAX_HEADER_LINE_BYTES: usize = 8 * 1024;
/// Maximum allowed number of headers per LSP message.
pub const MAX_HEADERS: usize = 64;

/// Standard JSON-RPC 2.0 error codes used by LSP 3.17.
pub mod error_codes {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL_ERROR: i64 = -32603;
    pub const SERVER_NOT_INITIALIZED: i64 = -32002;
}

/// Outcome of reading a single framed LSP JSON-RPC 2.0 message.
#[derive(Debug)]
pub enum ReadMessageOutcome {
    /// Clean EOF reached before any header bytes.
    Eof,
    /// Successfully framed and parsed JSON-RPC message.
    Message(Value),
    /// Framing succeeded (`Content-Length` read cleanly), but the payload was invalid JSON.
    ParseError(String),
}

/// Reads a single `Content-Length: N\r\n\r\n<json>` framed LSP message, distinguishing
/// non-fatal JSON parse errors ([`ReadMessageOutcome::ParseError`]) from stream framing/I/O errors.
pub fn read_message_outcome<R: BufRead>(reader: &mut R) -> Result<ReadMessageOutcome, String> {
    let mut content_length: Option<usize> = None;
    let mut saw_any_header = false;
    let mut header_count = 0usize;
    let mut leading_blank_lines = 0usize;
    let mut raw_line = Vec::new();

    loop {
        raw_line.clear();
        let n = reader
            .by_ref()
            .take((MAX_HEADER_LINE_BYTES + 1) as u64)
            .read_until(b'\n', &mut raw_line)
            .map_err(|e| format!("failed to read LSP header: {e}"))?;
        if n == 0 {
            if !saw_any_header {
                return Ok(ReadMessageOutcome::Eof);
            }
            return Err("unexpected EOF while reading LSP headers".to_string());
        }
        if raw_line.len() > MAX_HEADER_LINE_BYTES {
            return Err(format!(
                "LSP header line exceeds maximum length of {MAX_HEADER_LINE_BYTES} bytes"
            ));
        }
        let line = std::str::from_utf8(&raw_line)
            .map_err(|e| format!("non-UTF-8 LSP header line: {e}"))?;
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            if !saw_any_header {
                // Skip a bounded number of stray blank lines before a header block.
                leading_blank_lines += 1;
                if leading_blank_lines > MAX_HEADERS {
                    return Err(format!(
                        "too many leading blank lines before LSP headers (max {MAX_HEADERS})"
                    ));
                }
                continue;
            }
            break;
        }
        saw_any_header = true;
        header_count += 1;
        if header_count > MAX_HEADERS {
            return Err(format!(
                "LSP message exceeds maximum of {MAX_HEADERS} headers"
            ));
        }
        if let Some((name, val)) = trimmed.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            let parsed = val
                .trim()
                .parse::<usize>()
                .map_err(|e| format!("invalid Content-Length header '{val}': {e}"))?;
            if parsed > MAX_CONTENT_LENGTH {
                return Err(format!(
                    "Content-Length {parsed} exceeds maximum allowed size of {MAX_CONTENT_LENGTH} bytes"
                ));
            }
            if let Some(prev) = content_length
                && prev != parsed
            {
                return Err(format!(
                    "conflicting duplicate Content-Length headers: {prev} vs {parsed}"
                ));
            }
            content_length = Some(parsed);
        }
    }

    let len =
        content_length.ok_or_else(|| "missing Content-Length header in LSP message".to_string())?;
    if len > MAX_CONTENT_LENGTH {
        return Err(format!(
            "Content-Length {len} exceeds maximum allowed size of {MAX_CONTENT_LENGTH} bytes"
        ));
    }
    let mut body = Vec::with_capacity(len.min(64 * 1024));
    reader
        .by_ref()
        .take(len as u64)
        .read_to_end(&mut body)
        .map_err(|e| format!("failed to read LSP message body ({len} bytes): {e}"))?;
    if body.len() != len {
        return Err(format!(
            "unexpected EOF while reading LSP message body (expected {len} bytes, got {})",
            body.len()
        ));
    }
    match serde_json::from_slice(&body) {
        Ok(value) => Ok(ReadMessageOutcome::Message(value)),
        Err(e) => Ok(ReadMessageOutcome::ParseError(format!(
            "failed to parse JSON-RPC body: {e}"
        ))),
    }
}

/// Reads a single `Content-Length: N\r\n\r\n<json>` framed LSP message.
///
/// Returns `Ok(None)` on clean EOF before the next message header.
pub fn read_message<R: BufRead>(reader: &mut R) -> Result<Option<Value>, String> {
    match read_message_outcome(reader)? {
        ReadMessageOutcome::Eof => Ok(None),
        ReadMessageOutcome::Message(v) => Ok(Some(v)),
        ReadMessageOutcome::ParseError(e) => Err(e),
    }
}

/// Writes a single JSON-RPC 2.0 message framed with `Content-Length: N\r\n\r\n`.
pub fn write_message<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> Result<(), String> {
    let payload = serde_json::to_vec(msg)
        .map_err(|e| format!("failed to serialize JSON-RPC message: {e}"))?;
    write!(writer, "Content-Length: {}\r\n\r\n", payload.len())
        .map_err(|e| format!("failed to write LSP header: {e}"))?;
    writer
        .write_all(&payload)
        .map_err(|e| format!("failed to write LSP body: {e}"))?;
    writer
        .flush()
        .map_err(|e| format!("failed to flush LSP output stream: {e}"))?;
    Ok(())
}

/// JSON-RPC 2.0 success response (`result` is always serialized, even when `null`).
#[derive(Debug, Clone, Serialize)]
pub struct RpcSuccessResponse {
    pub jsonrpc: &'static str,
    pub id: Value,
    pub result: Value,
}

impl RpcSuccessResponse {
    pub fn new(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result,
        }
    }
}

/// JSON-RPC 2.0 error object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// JSON-RPC 2.0 error response.
#[derive(Debug, Clone, Serialize)]
pub struct RpcErrorResponse {
    pub jsonrpc: &'static str,
    pub id: Value,
    pub error: RpcError,
}

impl RpcErrorResponse {
    pub fn new(id: Value, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            error: RpcError {
                code,
                message: message.into(),
                data: None,
            },
        }
    }
}

/// JSON-RPC 2.0 server-to-client notification.
#[derive(Debug, Clone, Serialize)]
pub struct RpcNotification<P: Serialize> {
    pub jsonrpc: &'static str,
    pub method: &'static str,
    pub params: P,
}

impl<P: Serialize> RpcNotification<P> {
    pub fn new(method: &'static str, params: P) -> Self {
        Self {
            jsonrpc: "2.0",
            method,
            params,
        }
    }
}

// ---- Core LSP 3.17 Types ----

/// 0-indexed line and UTF-16 code unit character offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

impl Range {
    pub fn overlaps(&self, other: &Range) -> bool {
        self.start <= other.end && other.start <= self.end
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub uri: String,
    pub range: Range,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextEdit {
    pub range: Range,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorkspaceEdit {
    pub changes: BTreeMap<String, Vec<TextEdit>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticRelatedInformation {
    pub location: Location,
    pub message: String,
}

/// LSP 3.17 Diagnostic severity constants.
pub mod diagnostic_severity {
    pub const ERROR: u32 = 1;
    pub const WARNING: u32 = 2;
    pub const INFORMATION: u32 = 3;
    pub const HINT: u32 = 4;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LspDiagnostic {
    pub range: Range,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub related_information: Option<Vec<DiagnosticRelatedInformation>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishDiagnosticsParams {
    pub uri: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    pub diagnostics: Vec<LspDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkupContent {
    pub kind: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hover {
    pub contents: MarkupContent,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<Range>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrepareRenameResult {
    pub range: Range,
    pub placeholder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeAction {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<Vec<LspDiagnostic>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_preferred: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<WorkspaceEdit>,
}

/// LSP 3.17 SymbolKind constants.
pub mod symbol_kind {
    pub const MODULE: u32 = 2;
    pub const NAMESPACE: u32 = 3;
    pub const CLASS: u32 = 5;
    pub const METHOD: u32 = 6;
    pub const PROPERTY: u32 = 7;
    pub const FIELD: u32 = 8;
    pub const ENUM: u32 = 10;
    pub const INTERFACE: u32 = 11;
    pub const FUNCTION: u32 = 12;
    pub const VARIABLE: u32 = 13;
    pub const CONSTANT: u32 = 14;
    pub const OBJECT: u32 = 19;
    pub const ENUM_MEMBER: u32 = 22;
    pub const STRUCT: u32 = 23;
    pub const EVENT: u32 = 24;
    pub const TYPE_PARAMETER: u32 = 26;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSymbol {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub kind: u32,
    pub range: Range,
    pub selection_range: Range,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<DocumentSymbol>>,
}

/// LSP 3.17 CompletionItemKind constants.
pub mod completion_item_kind {
    pub const METHOD: u32 = 2;
    pub const FUNCTION: u32 = 3;
    pub const FIELD: u32 = 5;
    pub const VARIABLE: u32 = 6;
    pub const CLASS: u32 = 7;
    pub const INTERFACE: u32 = 8;
    pub const MODULE: u32 = 9;
    pub const PROPERTY: u32 = 10;
    pub const ENUM: u32 = 13;
    pub const KEYWORD: u32 = 14;
    pub const ENUM_MEMBER: u32 = 20;
    pub const CONSTANT: u32 = 21;
    pub const STRUCT: u32 = 22;
    pub const EVENT: u32 = 23;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionItem {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

// ---- Request Parameter Structs ----

#[derive(Debug, Clone, Deserialize)]
pub struct TextDocumentIdentifier {
    pub uri: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDocumentItem {
    pub uri: String,
    pub version: i64,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionedTextDocumentIdentifier {
    pub uri: String,
    pub version: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DidOpenTextDocumentParams {
    pub text_document: TextDocumentItem,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TextDocumentContentChangeEvent {
    pub range: Option<Range>,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DidChangeTextDocumentParams {
    pub text_document: VersionedTextDocumentIdentifier,
    pub content_changes: Vec<TextDocumentContentChangeEvent>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DidCloseTextDocumentParams {
    pub text_document: TextDocumentIdentifier,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DidSaveTextDocumentParams {
    pub text_document: TextDocumentIdentifier,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDocumentPositionParams {
    pub text_document: TextDocumentIdentifier,
    pub position: Position,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceContext {
    pub include_declaration: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceParams {
    pub text_document: TextDocumentIdentifier,
    pub position: Position,
    pub context: ReferenceContext,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameParams {
    pub text_document: TextDocumentIdentifier,
    pub position: Position,
    pub new_name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeActionParams {
    pub text_document: TextDocumentIdentifier,
    pub range: Range,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormattingOptions {
    #[serde(default = "default_tab_size")]
    pub tab_size: u32,
}

fn default_tab_size() -> u32 {
    4
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentFormattingParams {
    pub text_document: TextDocumentIdentifier,
    pub options: FormattingOptions,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSymbolParams {
    pub text_document: TextDocumentIdentifier,
}

// ---- URI <-> Path Helpers ----

/// Normalizes a slash-delimited filesystem path (collapsing `.` and `..`).
pub fn normalize_path(path: &str) -> String {
    let p = path.replace('\\', "/");
    let bytes = p.as_bytes();
    let (drive_prefix, rest) = if bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'/')
    {
        (Some(&p[..2]), &p[2..])
    } else {
        (None, p.as_str())
    };
    let abs = rest.starts_with('/') || drive_prefix.is_some();
    let mut stack: Vec<&str> = Vec::new();
    for seg in rest.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(last) = stack.last()
                    && *last != ".."
                {
                    stack.pop();
                    continue;
                }
                if !abs {
                    stack.push("..");
                }
            }
            s => stack.push(s),
        }
    }
    let joined = stack.join("/");
    if let Some(drive) = drive_prefix {
        format!("{drive}/{joined}")
    } else if abs {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

/// Converts a filesystem path into a canonical `file://` URI.
pub fn path_to_uri(path: &str) -> String {
    let norm = normalize_path(path);
    let mut encoded = String::with_capacity(norm.len() + 8);
    encoded.push_str("file://");
    if !norm.starts_with('/') {
        encoded.push('/');
    }
    for b in norm.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                encoded.push(b as char);
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(encoded, "%{b:02X}");
            }
        }
    }
    encoded
}

/// Converts a `file://` URI into a normalized filesystem path.
pub fn uri_to_path(uri: &str) -> Option<String> {
    let scheme = uri.get(..7)?;
    if !scheme.eq_ignore_ascii_case("file://") {
        return None;
    }
    let after_scheme = &uri[7..];
    // Strip `?query` and `#fragment` before percent-decoding.
    let without_qf = match after_scheme.find(['?', '#']) {
        Some(idx) => &after_scheme[..idx],
        None => after_scheme,
    };
    // Split into `authority` and `path`; `path` must start with `/`.
    let slash_idx = without_qf.find('/')?;
    let authority = &without_qf[..slash_idx];
    if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
        return None;
    }
    let raw_path = &without_qf[slash_idx..];
    let decoded = percent_decode(raw_path)?;
    if decoded.is_empty() {
        return None;
    }
    // Strip leading `/` before a Windows drive prefix (`/[A-Za-z]:/` or `/[A-Za-z]:`).
    let bytes = decoded.as_bytes();
    let stripped = if bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
        && (bytes.len() == 3 || bytes[3] == b'/')
    {
        &decoded[1..]
    } else {
        decoded.as_str()
    };
    Some(normalize_path(stripped))
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ---- UTF-16 <-> Byte Offset Conversion ----

/// Converts a byte offset in `file` into a 0-based UTF-16 LSP [`Position`].
pub fn offset_to_position(file: &SourceFile, byte_offset: u32) -> Position {
    let mut clamped = (byte_offset as usize).min(file.text.len());
    while clamped > 0 && !file.text.is_char_boundary(clamped) {
        clamped -= 1;
    }
    let (line_1, _) = file.line_col(clamped as u32);
    let line_start = file.line_start_offset(line_1);
    let prefix = &file.text[line_start..clamped.max(line_start)];
    let utf16_col = prefix.encode_utf16().count() as u32;
    Position {
        line: line_1.saturating_sub(1),
        character: utf16_col,
    }
}

/// Converts a 0-based UTF-16 LSP [`Position`] into a byte offset inside `file`.
pub fn position_to_offset(file: &SourceFile, pos: Position) -> u32 {
    let line_1 = pos.line.saturating_add(1);
    if line_1 > file.line_count() {
        return file.text.len() as u32;
    }
    let line_start = file.line_start_offset(line_1);
    let line_text = file.line_text(line_1);
    let mut utf16_units = 0u32;
    for (byte_idx, ch) in line_text.char_indices() {
        if utf16_units >= pos.character {
            return (line_start + byte_idx) as u32;
        }
        utf16_units += ch.len_utf16() as u32;
    }
    (line_start + line_text.len()) as u32
}

/// Converts a `p_span::Span` into a 0-based UTF-16 LSP [`Range`].
pub fn span_to_range(sm: &SourceMap, span: Span) -> Option<Range> {
    if span.is_dummy() {
        return None;
    }
    let file = sm.get(span.file)?;
    Some(Range {
        start: offset_to_position(file, span.start),
        end: offset_to_position(file, span.end),
    })
}

/// Computes a [`Range`] spanning the entire document text (for full-document formatting).
pub fn full_document_range(text: &str) -> Range {
    let sf = SourceFile::new(p_span::FileId(0), String::new(), text.to_string());
    let end = offset_to_position(&sf, text.len() as u32);
    Range {
        start: Position {
            line: 0,
            character: 0,
        },
        end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p_span::FileId;

    #[test]
    fn utf16_position_roundtrip_handles_multibyte_chars() {
        // '≺' is 3 UTF-8 bytes / 1 UTF-16 unit; '😀' is 4 UTF-8 bytes / 2 UTF-16 units.
        let text = "a ≺ b\n😀x\n";
        let sf = SourceFile::new(FileId(0), "t.p".to_string(), text.to_string());

        let b_off = text.find('b').unwrap() as u32;
        let b_pos = offset_to_position(&sf, b_off);
        assert_eq!(
            b_pos,
            Position {
                line: 0,
                character: 4
            }
        );
        assert_eq!(position_to_offset(&sf, b_pos), b_off);

        let x_off = text.find('x').unwrap() as u32;
        let x_pos = offset_to_position(&sf, x_off);
        assert_eq!(
            x_pos,
            Position {
                line: 1,
                character: 2
            }
        );
        assert_eq!(position_to_offset(&sf, x_pos), x_off);
    }

    #[test]
    fn uri_roundtrip_with_spaces() {
        let p = "/tmp/my project/Client.p";
        let uri = path_to_uri(p);
        assert_eq!(uri, "file:///tmp/my%20project/Client.p");
        assert_eq!(uri_to_path(&uri).as_deref(), Some(p));
    }
}
