//! JSON-RPC 2.0 wire types for the editor session protocol.
//!
//! One newline-delimited JSON message per line. The editor sends
//! [`Request`]s, Doni replies with [`Response`]s. Standard error codes
//! follow the JSON-RPC spec.

use std::io::{self, BufRead, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// An incoming JSON-RPC request from the editor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub jsonrpc: String,
    pub id: Value,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub jsonrpc: String,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;

impl Response {
    pub fn success(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn error(id: Value, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id,
            result: None,
            error: Some(RpcError {
                code,
                message: message.into(),
                data: None,
            }),
        }
    }

    pub fn error_with_data(id: Value, code: i64, message: impl Into<String>, data: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id,
            result: None,
            error: Some(RpcError {
                code,
                message: message.into(),
                data: Some(data),
            }),
        }
    }
}

pub fn read_message(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut content_length: Option<usize> = None;
    let mut header_line = String::new();

    loop {
        header_line.clear();
        let bytes_read = reader.read_line(&mut header_line)?;
        if bytes_read == 0 {
            return Ok(None);
        }

        let trimmed = header_line.trim();
        if trimmed.is_empty() {
            break;
        }

        if let Some(Ok(len)) = trimmed
            .strip_prefix("Content-Length:")
            .map(|s| s.trim().parse::<usize>())
        {
            content_length = Some(len);
        }
    }

    let len = content_length
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;

    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;

    String::from_utf8(body)
        .map(Some)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8 in body"))
}

pub fn write_message(writer: &mut impl Write, body: &str) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    writer.flush()
}

pub fn write_response(writer: &mut impl Write, response: &Response) -> io::Result<()> {
    let body = serde_json::to_string(response).map_err(io::Error::other)?;
    write_message(writer, &body)
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn read_valid_message() {
        let raw = "Content-Length: 14\r\n\r\n{\"hello\":true}";
        let mut reader = io::BufReader::new(raw.as_bytes());
        let msg = read_message(&mut reader).unwrap().unwrap();
        assert_eq!(msg, "{\"hello\":true}");
    }

    #[test]
    fn read_eof_returns_none() {
        let mut reader = io::BufReader::new(&b""[..]);
        assert!(read_message(&mut reader).unwrap().is_none());
    }

    #[test]
    fn read_missing_content_length() {
        let raw = "X-Extra: foo\r\n\r\n{}";
        let mut reader = io::BufReader::new(raw.as_bytes());
        let err = read_message(&mut reader).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn write_message_roundtrip() {
        let body = "{\"ok\":true}";
        let mut buf = Vec::new();
        write_message(&mut buf, body).unwrap();
        let output = String::from_utf8(buf).unwrap();
        assert!(output.starts_with("Content-Length: 11\r\n\r\n"));
        assert!(output.ends_with(body));
    }

    #[test]
    fn write_response_success() {
        let resp = Response::success(Value::Number(1.into()), serde_json::json!({"status": "ok"}));
        let mut buf = Vec::new();
        write_response(&mut buf, &resp).unwrap();
        let output = String::from_utf8(buf).unwrap();
        assert!(output.contains("\"result\""));
        assert!(!output.contains("\"error\""));
    }

    #[test]
    fn write_response_error() {
        let resp = Response::error(Value::Number(1.into()), METHOD_NOT_FOUND, "not found");
        let mut buf = Vec::new();
        write_response(&mut buf, &resp).unwrap();
        let output = String::from_utf8(buf).unwrap();
        assert!(output.contains("\"error\""));
        assert!(!output.contains("\"result\""));
    }

    #[test]
    fn error_with_data_includes_data() {
        let resp = Response::error_with_data(
            Value::Number(1.into()),
            INVALID_PARAMS,
            "bad",
            serde_json::json!([{"line": 1}]),
        );
        let serialized = serde_json::to_string(&resp).unwrap();
        assert!(serialized.contains("\"data\""));
    }

    #[test]
    fn request_deserialize() {
        let raw = r#"{"jsonrpc":"2.0","id":1,"method":"doni/eval","params":{"source":"meta {}"}}"#;
        let req: Request = serde_json::from_str(raw).unwrap();
        assert_eq!(req.method, "doni/eval");
        assert_eq!(req.params.get("source").unwrap(), "meta {}");
    }

    #[test]
    fn request_without_params() {
        let raw = r#"{"jsonrpc":"2.0","id":2,"method":"doni/shutdown"}"#;
        let req: Request = serde_json::from_str(raw).unwrap();
        assert_eq!(req.method, "doni/shutdown");
        assert!(req.params.is_null());
    }

    #[test]
    fn read_crlf_and_lf_headers() {
        let raw = "Content-Length: 2\r\n\r\n{}";
        let mut reader = io::BufReader::new(raw.as_bytes());
        assert_eq!(read_message(&mut reader).unwrap().unwrap(), "{}");

        let raw_lf = "Content-Length: 2\n\n{}";
        let mut reader_lf = io::BufReader::new(raw_lf.as_bytes());
        assert_eq!(read_message(&mut reader_lf).unwrap().unwrap(), "{}");
    }

    #[test]
    fn multiple_messages() {
        let raw = "Content-Length: 2\r\n\r\n{}Content-Length: 4\r\n\r\ntrue";
        let mut reader = io::BufReader::new(raw.as_bytes());
        assert_eq!(read_message(&mut reader).unwrap().unwrap(), "{}");
        assert_eq!(read_message(&mut reader).unwrap().unwrap(), "true");
    }

    #[test]
    fn invalid_utf8_body_returns_error() {
        let body: &[u8] = &[0xff, 0xfe];
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let mut data = header.into_bytes();
        data.extend_from_slice(body);
        let mut reader = io::BufReader::new(&data[..]);
        let err = read_message(&mut reader).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
