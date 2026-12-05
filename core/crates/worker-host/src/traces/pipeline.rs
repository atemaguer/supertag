//! What every trace record passes through in the Worker before it leaves the host: an ordered
//! list of stages. A stage sees one record as JSON (one line of a raw file, or the whole
//! normalized trace) and knows no harness's format. Add a stage to [`Pipeline::new`]'s list; the
//! adapters and the store are untouched by it.
use std::sync::Arc;

use serde_json::Value;

/// The most bytes of one text a trace keeps, such as one tool output. A longer one is cut and
/// ends with a line saying so and how long it was.
pub(crate) const MAX_TEXT_BYTES: usize = 256 * 1024;

pub(crate) trait Stage: Send + Sync {
    fn apply(&self, record: &mut Value);
}

/// Every string of the record, keys included, through the host's redaction: credentials a text
/// gives away by its shape, and the values of the secrets this host knows.
pub(crate) struct Redact(pub(crate) Arc<dyn Fn(&str) -> String + Send + Sync>);

impl Stage for Redact {
    fn apply(&self, record: &mut Value) {
        match record {
            Value::String(text) => *text = (self.0)(text),
            Value::Array(values) => values.iter_mut().for_each(|value| self.apply(value)),
            Value::Object(fields) => {
                for (key, mut value) in std::mem::take(fields) {
                    self.apply(&mut value);
                    fields.insert((self.0)(&key), value);
                }
            }
            _ => {}
        }
    }
}

/// Cuts every string over the limit, which then ends with [`Cap::marker`].
pub(crate) struct Cap(pub(crate) usize);

impl Cap {
    /// What a cut text ends with: that it was cut, and its original length.
    pub(crate) fn marker(original: usize) -> String {
        format!("\n[SuperTag truncated this text: it was {original} bytes]")
    }
}

impl Stage for Cap {
    fn apply(&self, record: &mut Value) {
        match record {
            Value::String(text) if text.len() > self.0 => {
                let marker = Self::marker(text.len());
                let mut end = self.0.saturating_sub(marker.len());
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.truncate(end);
                text.push_str(&marker);
            }
            Value::Array(values) => values.iter_mut().for_each(|value| self.apply(value)),
            Value::Object(fields) => fields.values_mut().for_each(|value| self.apply(value)),
            _ => {}
        }
    }
}

pub(crate) struct Pipeline {
    stages: Vec<Box<dyn Stage>>,
}

impl Pipeline {
    /// Redaction, then the size cap.
    pub(crate) fn new(redact: Arc<dyn Fn(&str) -> String + Send + Sync>) -> Self {
        Self {
            stages: vec![Box::new(Redact(redact)), Box::new(Cap(MAX_TEXT_BYTES))],
        }
    }

    pub(crate) fn record(&self, mut record: Value) -> Value {
        for stage in &self.stages {
            stage.apply(&mut record);
        }
        record
    }

    /// One line of a raw file, as the line to store. A line that is not JSON, such as one its
    /// harness was still writing when it stopped, is kept as a JSON string.
    pub(crate) fn line(&self, line: &[u8]) -> String {
        let record = serde_json::from_slice(line)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(line).into_owned()));
        self.record(record).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pipeline() -> Pipeline {
        Pipeline::new(Arc::new(|text: &str| text.replace("hunter2", "[REDACTED]")))
    }

    #[test]
    fn every_string_of_a_record_is_redacted_whatever_its_shape() {
        let line = json!({
            "type": "response_item",
            "payload": {"output": "password hunter2", "env": {"hunter2": ["hunter2", 7]}},
        })
        .to_string();
        let stored: Value = serde_json::from_str(&pipeline().line(line.as_bytes())).unwrap();
        assert_eq!(
            stored,
            json!({
                "type": "response_item",
                "payload": {"output": "password [REDACTED]", "env": {"[REDACTED]": ["[REDACTED]", 7]}},
            })
        );
        // A line that is not JSON is still redacted, and stays one JSON line.
        assert_eq!(
            pipeline().line(b"{\"half\": \"hunter2"),
            json!("{\"half\": \"[REDACTED]").to_string()
        );
    }

    #[test]
    fn a_long_text_is_cut_on_a_character_and_says_how_long_it_was() {
        let long = "é".repeat(MAX_TEXT_BYTES);
        let stored = pipeline().record(json!({"output": long, "short": "kept"}));
        let kept = stored["output"].as_str().unwrap();
        let marker = Cap::marker(long.len());
        assert!(
            kept.len() <= MAX_TEXT_BYTES && kept.ends_with(&marker),
            "{}",
            kept.len()
        );
        assert!(kept.len() > MAX_TEXT_BYTES - marker.len() - 2);
        assert_eq!(
            marker,
            "\n[SuperTag truncated this text: it was 524288 bytes]"
        );
        assert_eq!(stored["short"], "kept");
        // Cutting what was cut changes nothing.
        assert_eq!(pipeline().record(stored.clone()), stored);
    }
}
