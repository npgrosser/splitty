//! Wire-format codec for session messages.
//!
//! Provides a compact binary frame format for terminal output (avoiding JSON/base64
//! overhead on the hot path) and JSON deserialization for incoming client messages.
//! Server→client events use `ServerEvent` with serde serialization directly.

use splitty_core::protocol::upload::Exact;
// Re-export core protocol types used by the other session modules.
pub use splitty_core::protocol::checkout::{MSG_CHOICES, MSG_SUMMARY};
pub use splitty_core::protocol::{
    Request, MSG_MUX_OP, MSG_MUX_RESYNC, MSG_MUX_WORKSPACE_RESYNC, MSG_VIEWER_ANCHOR,
    MSG_VIEWER_FILES, MSG_VIEWER_READ, MSG_VIEWER_REVIEW, MSG_VIEWER_REVIEW_ANSWER,
    MSG_VIEWER_WRITE,
};

/// Encode a binary frame for terminal output.
///
/// Format: `[1 byte: session ID length] [N bytes: session ID] [payload bytes]`
///
/// This is the hot path for terminal output — avoids JSON/base64 overhead.
pub fn encode_binary_frame(session_id: &str, data: &[u8]) -> Vec<u8> {
    let id_bytes = session_id.as_bytes();
    let mut frame = Vec::with_capacity(1 + id_bytes.len() + data.len());
    frame.push(id_bytes.len() as u8);
    frame.extend_from_slice(id_bytes);
    frame.extend_from_slice(data);
    frame
}

/// Decode a binary frame back into (session_id, payload).
pub fn decode_binary_frame(data: &[u8]) -> Option<(&str, &[u8])> {
    if data.is_empty() {
        return None;
    }
    let id_len = data[0] as usize;
    if data.len() < 1 + id_len {
        return None;
    }
    let id = std::str::from_utf8(&data[1..1 + id_len]).ok()?;
    let payload = &data[1 + id_len..];
    Some((id, payload))
}

/// A terminal session request carried as JSON.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonRequest {
    #[serde(rename = "type")]
    pub msg_type: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub cols: u16,
    #[serde(default)]
    pub rows: u16,
    #[serde(default)]
    pub dir: String,
    #[serde(default)]
    pub request_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub offset: u64,
    #[serde(default)]
    pub exact: Option<Exact>,
    #[serde(default)]
    pub takeover: bool,
    #[serde(default)]
    pub redraw: bool,
    #[serde(default)]
    pub terminal_state: bool,
}

impl JsonRequest {
    /// Validate scalar types before serde can format a peer-controlled string
    /// into a potentially much larger type-error message. Successful conversion
    /// moves strings out of the already charged DOM, including large images.
    pub fn from_value(value: serde_json::Value) -> Result<Self, &'static str> {
        let object = value.as_object().ok_or("expected a session object")?;
        for (name, value) in object {
            let valid = match name.as_str() {
                "type" | "id" | "data" | "dir" | "requestId" | "name" => value.is_string(),
                "cols" | "rows" => value
                    .as_u64()
                    .is_some_and(|number| u16::try_from(number).is_ok()),
                "size" => value.is_null() || value.as_u64().is_some(),
                "offset" => value.as_u64().is_some(),
                "exact" => Exact::is_valid(value),
                "takeover" | "redraw" | "terminalState" => value.is_boolean(),
                _ => true,
            };
            if !valid {
                return Err("invalid session field type");
            }
        }
        serde_json::from_value(value).map_err(|_| "invalid session request")
    }
}

/// Decode a JSON wire request into a protocol Request.
pub fn decode_request(jr: JsonRequest) -> Request {
    let data = if jr.data.is_empty() {
        Vec::new()
    } else {
        jr.data.into_bytes()
    };
    Request {
        msg_type: jr.msg_type,
        id: jr.id,
        data,
        cols: jr.cols,
        rows: jr.rows,
        dir: jr.dir,
        request_id: jr.request_id,
        name: jr.name,
        size: jr.size,
        offset: jr.offset,
        exact: jr.exact,
        takeover: jr.takeover,
        redraw: jr.redraw,
        terminal_state: jr.terminal_state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admitted_scalar_conversion_moves_payload_and_bounds_type_errors() {
        let data = "x".repeat(1024 * 1024);
        let pointer = data.as_ptr();
        let mut value = serde_json::json!({"type":"save_image"});
        value["data"] = serde_json::Value::String(data);
        let request = JsonRequest::from_value(value).unwrap();
        let request = decode_request(request);
        assert_eq!(
            request.data.as_ptr(),
            pointer,
            "conversion must move the admitted String buffer"
        );
        for field in ["cols", "rows", "size", "offset", "redraw", "takeover"] {
            let value = serde_json::json!({"type":"resize", field:"\u{7f}".repeat(131_073)});
            assert_eq!(
                JsonRequest::from_value(value).unwrap_err(),
                "invalid session field type"
            );
        }
        for value in [
            serde_json::json!({"type":"resize", "cols":65536}),
            serde_json::json!({"type":"resize", "rows":-1}),
        ] {
            assert!(JsonRequest::from_value(value).is_err());
        }
        let request = JsonRequest::from_value(
            serde_json::json!({"type":"resize", "cols":80,"rows":24,"size":null}),
        )
        .unwrap();
        assert_eq!((request.cols, request.rows, request.size), (80, 24, None));
    }

    #[test]
    fn test_binary_frame_roundtrip() {
        let session_id = "sess-abc123";
        let payload = b"hello world terminal output";

        let frame = encode_binary_frame(session_id, payload);
        let (decoded_id, decoded_payload) = decode_binary_frame(&frame).unwrap();

        assert_eq!(decoded_id, session_id);
        assert_eq!(decoded_payload, payload);
    }

    #[test]
    fn test_binary_frame_empty_payload() {
        let session_id = "sess-x";
        let payload = b"";

        let frame = encode_binary_frame(session_id, payload);
        let (decoded_id, decoded_payload) = decode_binary_frame(&frame).unwrap();

        assert_eq!(decoded_id, session_id);
        assert!(decoded_payload.is_empty());
    }

    #[test]
    fn test_decode_binary_frame_empty_input() {
        assert!(decode_binary_frame(&[]).is_none());
    }

    #[test]
    fn test_decode_binary_frame_truncated() {
        // id_len says 10 but only 3 bytes follow
        assert!(decode_binary_frame(&[10, 0, 0, 0]).is_none());
    }

    #[test]
    fn terminal_state_is_an_explicit_boolean_opt_in() {
        let request = |value| JsonRequest::from_value(value).map(decode_request);
        assert!(
            !request(serde_json::json!({"type":"attach"}))
                .unwrap()
                .terminal_state
        );
        assert!(
            request(serde_json::json!({"type":"attach","terminalState":true}))
                .unwrap()
                .terminal_state
        );
        assert!(request(serde_json::json!({"type":"attach","terminalState":"true"})).is_err());
    }

    #[test]
    fn test_decode_size_flags() {
        let decode = |json: &str| decode_request(serde_json::from_str(json).unwrap());
        let resize = decode(r#"{"type":"resize","id":"s","cols":100,"rows":30,"redraw":true}"#);
        assert!(resize.redraw);
        assert_eq!((resize.cols, resize.rows), (100, 30));
        assert!(decode(r#"{"type":"activity","takeover":true}"#).takeover);
    }

    /// `upload` carries its request id, offset and chunk, and the first chunk
    /// the file's name and size.
    #[test]
    fn test_decode_upload_request() {
        let decode = |json: &str| decode_request(serde_json::from_str(json).unwrap());
        let first = decode(
            r#"{"type":"upload","requestId":"u1","offset":0,"data":"AAE=","name":"a b.pdf","size":3000000000,"dir":"/work"}"#,
        );
        assert_eq!(first.msg_type, splitty_core::protocol::MSG_UPLOAD);
        assert_eq!(first.request_id, "u1");
        assert_eq!(first.name, "a b.pdf");
        assert_eq!(first.dir, "/work");
        assert_eq!(first.size, Some(3_000_000_000));
        assert_eq!(first.offset, 0);
        assert_eq!(first.data, b"AAE=");
        assert_eq!(first.exact, None);
        let exact = |exact: serde_json::Value| {
            let message = serde_json::json!({"type":"upload","requestId":"u1","exact":exact});
            JsonRequest::from_value(message).map(|request| decode_request(request).exact)
        };
        let kept = exact(serde_json::json!({"mode":384,"replaces":"f-1-2-3"})).unwrap();
        let kept = kept.unwrap();
        assert_eq!((kept.mode, kept.number), (Some(0o600), false));
        assert_eq!(kept.replaces.as_deref(), Some("f-1-2-3"));
        for malformed in [
            serde_json::json!(true),
            serde_json::json!({"mode": 0o4755}),
            serde_json::json!({"number": "yes"}),
            serde_json::json!({"replaces": "x".repeat(129)}),
            serde_json::json!({"path": "/etc"}),
        ] {
            assert_eq!(exact(malformed), Err("invalid session field type"));
        }
        let next = decode(r#"{"type":"upload","requestId":"u1","offset":1048576,"data":""}"#);
        assert_eq!(next.offset, 1_048_576);
        assert_eq!(next.size, None);
        assert!(next.name.is_empty());
        assert!(next.dir.is_empty());
        let cancel = decode(r#"{"type":"upload_cancel","requestId":"u1"}"#);
        assert_eq!(cancel.msg_type, splitty_core::protocol::MSG_UPLOAD_CANCEL);
        assert_eq!(cancel.request_id, "u1");
    }

    /// `save_image` carries its request id and the image's base64 text,
    /// which the dispatcher decodes.
    #[test]
    fn test_decode_save_image_request() {
        let json_str = r#"{"type":"save_image","requestId":"r1","data":"iVBORw0KGgo="}"#;

        let jr: JsonRequest = serde_json::from_str(json_str).unwrap();
        let req = decode_request(jr);

        assert_eq!(req.msg_type, splitty_core::protocol::MSG_SAVE_IMAGE);
        assert_eq!(req.request_id, "r1");
        assert_eq!(req.data, b"iVBORw0KGgo=");
        assert_eq!(req.id, "");
    }
}
