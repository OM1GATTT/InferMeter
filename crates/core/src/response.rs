use crate::facts::Usage;
use serde_json::Value;

const USAGE_BUFFER_LIMIT: usize = 2 * 1024 * 1024;

pub(crate) fn is_event_stream(value: &str) -> bool {
    value
        .split(';')
        .next()
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"))
}

pub(crate) struct ResponseReader {
    stream: bool,
    buffer: Vec<u8>,
    data: Vec<u8>,
    discard: bool,
    discard_event: bool,
    pub usage: Usage,
    pub failed: bool,
    pub terminated: bool,
    pub first_content_ms: Option<u64>,
}

impl ResponseReader {
    pub fn new(stream: bool) -> Self {
        Self {
            stream,
            buffer: Vec::new(),
            data: Vec::new(),
            discard: false,
            discard_event: false,
            usage: Usage::default(),
            failed: false,
            terminated: false,
            first_content_ms: None,
        }
    }

    pub fn push(&mut self, chunk: &[u8], elapsed_ms: u64) {
        if !self.stream {
            if self.buffer.len() + chunk.len() > USAGE_BUFFER_LIMIT {
                self.discard = true;
                self.buffer.clear();
            }
            if !self.discard {
                self.buffer.extend(chunk);
            }
            return;
        }
        for line in chunk.split_inclusive(|&byte| byte == b'\n') {
            if self.buffer.len() + line.len() > USAGE_BUFFER_LIMIT {
                self.discard = true;
                self.buffer.clear();
            }
            if !self.discard {
                self.buffer.extend(line);
            }
            if line.ends_with(b"\n") {
                if self.discard {
                    self.discard_event = true;
                } else {
                    self.process_line(elapsed_ms);
                }
                self.discard = false;
                self.buffer.clear();
            }
        }
    }

    fn process_line(&mut self, elapsed_ms: u64) {
        let line = self.buffer.strip_suffix(b"\n").unwrap_or(&self.buffer);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            self.process_event(elapsed_ms);
        } else if !self.discard_event
            && let Some(value) = line.strip_prefix(b"data:")
        {
            let value = value.strip_prefix(b" ").unwrap_or(value);
            if self.data.len() + value.len() < USAGE_BUFFER_LIMIT {
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data.extend(value);
            } else {
                self.discard_event = true;
            }
        }
    }

    fn process_event(&mut self, elapsed_ms: u64) {
        if !self.discard_event {
            if self.data == b"[DONE]" {
                self.terminated = true;
            } else if let Ok(value) = serde_json::from_slice(&self.data) {
                self.capture(value, elapsed_ms);
            }
        }
        self.data.clear();
        self.discard_event = false;
    }

    pub fn complete(&mut self, elapsed_ms: u64) {
        if self.stream {
            if !self.discard && !self.buffer.is_empty() {
                self.process_line(elapsed_ms);
            }
            if !self.discard {
                self.process_event(elapsed_ms);
            }
        } else if let Ok(value) = serde_json::from_slice(&self.buffer) {
            self.capture(value, elapsed_ms);
        }
    }

    fn capture(&mut self, value: Value, elapsed_ms: u64) {
        let event = value.get("type").and_then(Value::as_str);
        self.failed |= value.get("error").is_some_and(|error| !error.is_null())
            || matches!(event, Some("response.failed" | "error"));
        if self.stream {
            let choices = value.get("choices").and_then(Value::as_array);
            self.terminated |= event == Some("response.completed")
                || choices.is_some_and(|choices| {
                    choices.iter().any(|choice| {
                        choice
                            .get("finish_reason")
                            .and_then(Value::as_str)
                            .is_some()
                    })
                });
            if self.first_content_ms.is_none() {
                let has_text = |candidate: Option<&Value>| {
                    candidate
                        .and_then(Value::as_str)
                        .is_some_and(|text| !text.is_empty())
                };
                let content = (event == Some("response.output_text.delta")
                    && has_text(value.get("delta")))
                    || choices.is_some_and(|choices| {
                        choices.iter().any(|choice| {
                            has_text(choice.pointer("/delta/content"))
                                || has_text(choice.get("text"))
                        })
                    });
                if content {
                    self.first_content_ms = Some(elapsed_ms);
                }
            }
        }
        let usage = value
            .get("usage")
            .or_else(|| value.pointer("/response/usage"));
        let Some(usage) = usage else { return };
        let count = |field| {
            usage
                .get(field)
                .and_then(Value::as_i64)
                .filter(|v| (0..=1_000_000_000).contains(v))
        };
        let input = count("prompt_tokens").or_else(|| count("input_tokens"));
        let output = count("completion_tokens").or_else(|| count("output_tokens"));
        let total = count("total_tokens").or_else(|| Some(input? + output?));
        if total.is_some() || input.is_some() || output.is_some() {
            self.usage = Usage {
                input,
                output,
                total,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_text_skips_roles_and_waits_for_the_complete_event() {
        let mut reader = ResponseReader::new(true);
        reader.push(
            b"data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\r\n\r\n",
            5,
        );
        reader.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"", 9);
        assert_eq!(reader.first_content_ms, None);
        reader.push(b"Hello\"}}]}\r\n\r\n", 17);
        reader.push(
            b"data: {\"choices\":[],\"usage\":{\"total_tokens\":7}}\n\ndata: [DONE]\n\n",
            30,
        );
        assert_eq!(reader.first_content_ms, Some(17));
        assert_eq!(reader.usage.total, Some(7));
        assert!(reader.terminated);
    }
}
