//! Server-sent events framing shared by `pask-web` (which writes the frames of
//! `POST /api/ask/stream`) and the web build of `pask-gui` (which reads them
//! incrementally in the browser).
//!
//! Each event is one `data:` line holding a JSON object, followed by a blank
//! line. The JSON is the same object `/api/ask` writes as one NDJSON line
//! (`{"type":"delta",...}`), so both endpoints share one event vocabulary.

use serde_json::Value;

/// Serializes one event as an SSE frame: `data: <json>\n\n`.
///
/// `serde_json` escapes newlines inside strings, so the JSON always fits on a
/// single `data:` line.
pub fn frame(event: &Value) -> String {
    format!("data: {event}\n\n")
}

/// Reassembles SSE frames from text that arrives in arbitrary pieces.
///
/// Feed decoded text with [`SseParser::push`]; it returns the `data` payload of
/// every frame completed so far. A frame split across pushes (even in the
/// middle of the `data:` prefix) is held until its blank line arrives.
#[derive(Debug, Default)]
pub struct SseParser {
    buf: String,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds newly decoded text and returns the data of each completed frame.
    pub fn push(&mut self, text: &str) -> Vec<String> {
        self.buf.push_str(text);
        let mut out = Vec::new();
        loop {
            // A frame ends at a blank line: "\n\n" or "\r\n\r\n".
            let lf = self.buf.find("\n\n").map(|i| (i, 2));
            let crlf = self.buf.find("\r\n\r\n").map(|i| (i, 4));
            let Some((end, sep)) = [lf, crlf].into_iter().flatten().min_by_key(|&(i, _)| i) else {
                break;
            };
            let block: String = self.buf.drain(..end + sep).collect();
            if let Some(data) = frame_data(&block) {
                out.push(data);
            }
        }
        out
    }

    /// Returns the data of a last frame that ended without a blank line, if any.
    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.buf);
        frame_data(&rest)
    }
}

/// Joins the `data:` lines of one frame; `None` for comment-only or empty frames.
fn frame_data(block: &str) -> Option<String> {
    let mut data: Vec<&str> = Vec::new();
    for line in block.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(rest) = line.strip_prefix("data:") {
            data.push(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    if data.is_empty() {
        None
    } else {
        Some(data.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn frame_is_one_data_line_even_with_newlines_in_text() {
        let ev = json!({ "type": "delta", "channel": "qq", "delta": "第一行\n第二行\n", "first_ms": 12 });
        let f = frame(&ev);
        assert!(f.starts_with("data: {"));
        assert!(f.ends_with("}\n\n"));
        assert_eq!(f.matches('\n').count(), 2);
        let mut p = SseParser::new();
        let got = p.push(&f);
        assert_eq!(got.len(), 1);
        assert_eq!(serde_json::from_str::<Value>(&got[0]).unwrap(), ev);
    }

    #[test]
    fn frames_split_at_every_byte_boundary_are_reassembled() {
        let events = vec![
            json!({ "type": "delta", "channel": "qq", "delta": "你好，世界 🌍\n", "first_ms": 5 }),
            json!({ "type": "done", "channel": "metaso", "text": "done", "related": [], "sources": null }),
            json!({ "type": "turn_done" }),
        ];
        let wire: String = events.iter().map(frame).collect();
        // Decode bytes incrementally like TextDecoder with { stream: true } does,
        // feeding the parser one decoded piece per byte chunk, for every chunk size.
        for size in 1..=wire.len() {
            let mut p = SseParser::new();
            let mut pending: Vec<u8> = Vec::new();
            let mut got = Vec::new();
            for chunk in wire.as_bytes().chunks(size) {
                pending.extend_from_slice(chunk);
                let valid = match std::str::from_utf8(&pending) {
                    Ok(_) => pending.len(),
                    Err(e) => e.valid_up_to(),
                };
                let text = String::from_utf8(pending.drain(..valid).collect()).unwrap();
                got.extend(p.push(&text));
            }
            assert!(pending.is_empty(), "size {size}");
            let parsed: Vec<Value> = got.iter().map(|d| serde_json::from_str(d).unwrap()).collect();
            assert_eq!(parsed, events, "chunk size {size}");
        }
    }

    #[test]
    fn crlf_comments_and_multiline_data() {
        let mut p = SseParser::new();
        assert!(p.push(": keep-alive\r\n\r\n").is_empty());
        assert!(p.push("data: {\"a\":").is_empty());
        let got = p.push("1}\r\ndata: 2\r\n\r\ndata: tail");
        assert_eq!(got, vec!["{\"a\":1}\n2".to_string()]);
        assert_eq!(p.finish().as_deref(), Some("tail"));
        assert_eq!(p.finish(), None);
    }
}
