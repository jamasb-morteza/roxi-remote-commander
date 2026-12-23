use serde_json::{Value, json};

/// What a tool answers with: text, images, audio, structured data, or what went wrong.
///
/// A handler rarely builds one by hand. Whatever it returns in `Ok` is turned into a reply:
/// a `serde_json::Value`, a `String`, or a `Reply`.
///
/// ```
/// use mcp::Reply;
/// use serde_json::json;
///
/// let reply = Reply::text("Sunny, 22 °C")
///     .with_structured(json!({ "temperature": 22, "conditions": "sunny" }));
///
/// assert!(!reply.is_error());
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    content: Vec<Value>,
    structured: Option<Value>,
    failed: bool,
    meta: Option<Value>,
    asks: Vec<(String, Value)>,
}

impl Reply {
    /// Plain text.
    pub fn text(text: impl Into<String>) -> Self {
        Self::of(json!({ "type": "text", "text": text.into() }), false)
    }

    /// What went wrong, in words the agent can act on. It reaches the agent as the tool's
    /// result, marked as an error.
    pub fn error(message: impl Into<String>) -> Self {
        Self::of(json!({ "type": "text", "text": message.into() }), true)
    }

    /// An image, such as a chart, with its MIME type (`image/png`).
    pub fn image(bytes: &[u8], mime_type: &str) -> Self {
        Self::of(
            json!({ "type": "image", "data": base64(bytes), "mimeType": mime_type }),
            false,
        )
    }

    /// Audio, with its MIME type (`audio/mpeg`).
    pub fn audio(bytes: &[u8], mime_type: &str) -> Self {
        Self::of(
            json!({ "type": "audio", "data": base64(bytes), "mimeType": mime_type }),
            false,
        )
    }

    /// Structured data: the client gets it as data, and as text for clients that only read
    /// text. This is what a handler that returns a JSON object answers with.
    pub fn structured(value: Value) -> Self {
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();

        Self::text(text).with_structured(value)
    }

    /// Adds the contents of another reply after this one's, to answer with several pieces. An
    /// error in either makes the whole reply one.
    pub fn and(mut self, other: Reply) -> Self {
        self.content.extend(other.content);
        self.failed |= other.failed;
        self.structured = self.structured.or(other.structured);
        self.meta = self.meta.or(other.meta);
        self.asks.extend(other.asks);
        self
    }

    /// Structured data next to the text this reply already holds. Only a JSON object can be
    /// structured data; anything else is left out.
    pub fn with_structured(mut self, value: Value) -> Self {
        if value.is_object() {
            self.structured = Some(value);
        }
        self
    }

    /// Metadata for the client, sent as the result's `_meta`.
    pub fn with_meta(mut self, meta: Value) -> Self {
        self.meta = Some(meta);
        self
    }

    /// Asks the user something instead of answering: the client shows the form, and calls the
    /// tool again with what the user did. Read that with [`mcp::answer`](crate::answer) under
    /// the same key.
    ///
    /// ```
    /// use mcp::{Form, Reply};
    ///
    /// let reply = Reply::ask("confirm", Form::new("Delete 3 orders?").flag("sure", "Yes, delete them"));
    ///
    /// assert!(reply.is_question());
    /// ```
    ///
    /// The tool runs again from its start when the answer comes, so do nothing that changes
    /// something before the question is answered. Not every client can ask its user; see
    /// [`mcp::can_ask`](crate::can_ask).
    pub fn ask(key: &str, form: crate::call::Form) -> Self {
        Self {
            content: Vec::new(),
            structured: None,
            failed: false,
            meta: None,
            asks: vec![(key.to_owned(), form.into_request())],
        }
    }

    /// Whether the reply asks the user something instead of answering.
    pub fn is_question(&self) -> bool {
        !self.asks.is_empty()
    }

    /// The questions, by their key.
    pub(crate) fn questions(&self) -> &[(String, Value)] {
        &self.asks
    }

    /// The structured data, when the reply has some.
    pub(crate) fn structured_content(&self) -> Option<&Value> {
        self.structured.as_ref()
    }

    /// Whether the reply tells of an error.
    pub fn is_error(&self) -> bool {
        self.failed
    }

    fn of(content: Value, failed: bool) -> Self {
        Self {
            content: vec![content],
            structured: None,
            failed,
            meta: None,
            asks: Vec::new(),
        }
    }

    /// How many bytes the reply puts into the agent's context, roughly.
    pub(crate) fn size(&self) -> usize {
        self.content
            .iter()
            .map(|content| {
                ["text", "data"]
                    .iter()
                    .filter_map(|key| content[*key].as_str())
                    .map(str::len)
                    .sum::<usize>()
            })
            .sum()
    }

    pub(crate) fn into_result(self) -> Value {
        let mut result = json!({ "content": self.content, "isError": self.failed });
        if let Some(structured) = self.structured {
            result["structuredContent"] = structured;
        }
        if let Some(meta) = self.meta {
            result["_meta"] = meta;
        }
        result
    }
}

impl From<Value> for Reply {
    fn from(value: Value) -> Self {
        match value {
            Value::String(text) => Self::text(text),
            value => Self::structured(value),
        }
    }
}

impl From<String> for Reply {
    fn from(text: String) -> Self {
        Self::text(text)
    }
}

impl From<&str> for Reply {
    fn from(text: &str) -> Self {
        Self::text(text)
    }
}

/// Bytes as base64, which is how the protocol carries images, audio, and other binary data.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);

    for chunk in bytes.chunks(3) {
        let group = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for position in 0..4 {
            if position <= chunk.len() {
                let index = (group >> (18 - 6 * position)) & 63;
                encoded.push(char::from(ALPHABET[index as usize]));
            } else {
                encoded.push('=');
            }
        }
    }

    encoded
}

#[cfg(test)]
mod tests {
    use super::base64;

    #[test]
    fn bytes_are_encoded_as_base64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }
}
