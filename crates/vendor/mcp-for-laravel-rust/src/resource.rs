use std::future::Future;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::registry::{self, Answer, Completer, Condition, Registry};
use crate::reply::base64;

type Handler = Arc<dyn Fn(Value) -> Answer<Body> + Send + Sync>;

/// Something an agent can read as context: guidelines, a schema, a report.
///
/// ```
/// use mcp::Resource;
///
/// let resource = Resource::new("returns_policy", "How returns are handled, for answers to customers.")
///     .mime_type("text/markdown")
///     .handle(|_| async { Ok("# Returns\n\nWithin 30 days.") });
///
/// assert_eq!(resource.address(), "app://resources/returns_policy");
/// ```
///
/// With `{placeholders}` in its address, a resource is a template for many:
///
/// ```
/// use mcp::Resource;
///
/// let resource = Resource::new("order", "One order, with its lines.")
///     .uri("shop://orders/{id}")
///     .handle(|asked| async move { Ok(format!("Order {}", asked["id"].as_str().unwrap_or_default())) });
/// # let _ = resource;
/// ```
#[derive(Clone)]
pub struct Resource {
    name: String,
    title: Option<String>,
    description: String,
    uri: String,
    mime_type: String,
    audience: Vec<&'static str>,
    priority: Option<f64>,
    last_modified: Option<String>,
    meta: Option<Value>,
    condition: Option<Condition>,
    requires: Option<String>,
    completers: Vec<(String, Completer)>,
    handler: Handler,
}

impl Resource {
    /// A resource with its name and a description that tells an agent when to read it. Its
    /// address is `app://resources/<name>` until [`uri`](Self::uri) says otherwise.
    pub fn new(name: &str, description: &str) -> Self {
        Self {
            name: name.to_owned(),
            title: None,
            description: description.to_owned(),
            uri: format!("app://resources/{name}"),
            mime_type: "text/plain".to_owned(),
            audience: Vec::new(),
            priority: None,
            last_modified: None,
            meta: None,
            condition: None,
            requires: None,
            completers: Vec::new(),
            handler: Arc::new(|_| Box::pin(async { Err("The resource is empty.".to_owned()) })),
        }
    }

    /// A name for people, which clients show instead of the resource's name.
    pub fn title(mut self, title: &str) -> Self {
        self.title = Some(title.to_owned());
        self
    }

    /// The resource's address. With `{placeholders}`, such as `shop://orders/{id}`, it is a
    /// template: every address that fits is read by the same handler, which gets what stands
    /// in the placeholders. A placeholder stands for one part of a path, never for a `/`.
    pub fn uri(mut self, uri: &str) -> Self {
        self.uri = uri.to_owned();
        self
    }

    /// What kind of content it is, such as `text/markdown` or `image/png`. `text/plain`
    /// unless said.
    pub fn mime_type(mut self, mime_type: &str) -> Self {
        self.mime_type = mime_type.to_owned();
        self
    }

    /// Says the resource is meant for the person to see.
    pub fn for_the_user(mut self) -> Self {
        self.audience.push("user");
        self
    }

    /// Says the resource is meant for the assistant to work with.
    pub fn for_the_assistant(mut self) -> Self {
        self.audience.push("assistant");
        self
    }

    /// How much the resource matters, from `0.0` (may be left out) to `1.0` (needed).
    pub fn priority(mut self, priority: f64) -> Self {
        self.priority = Some(priority.clamp(0.0, 1.0));
        self
    }

    /// When the content last changed, as an ISO 8601 time such as `2026-12-03T09:00:00Z`.
    pub fn last_modified(mut self, time: &str) -> Self {
        self.last_modified = Some(time.to_owned());
        self
    }

    /// Metadata for the client, sent as the resource's `_meta`.
    pub fn meta(mut self, meta: Value) -> Self {
        self.meta = Some(meta);
        self
    }

    /// Offers the resource only to callers with an ability.
    pub fn requires(mut self, ability: &str) -> Self {
        self.requires = Some(ability.to_owned());
        self
    }

    /// Suggests values for a placeholder of the resource's address, such as the `id` of
    /// `shop://orders/{id}`. The function gets what was typed so far and the placeholders that
    /// are already filled in.
    pub fn complete<F, Fut>(mut self, placeholder: &str, suggest: F) -> Self
    where
        F: Fn(String, Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Vec<String>> + Send + 'static,
    {
        self.completers.push((
            placeholder.to_owned(),
            Arc::new(move |typed, known| Box::pin(suggest(typed, known))),
        ));
        self
    }

    /// Offers the resource only while the condition holds.
    pub fn when(mut self, condition: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.condition = Some(Arc::new(condition));
        self
    }

    /// Reads the content: a text, or bytes for binary content. It gets a JSON object with
    /// the address that was asked for as `uri` and, for a template, what stands in each
    /// placeholder. An agent chooses those values, so treat them like any input.
    pub fn handle<F, Fut, B>(mut self, handler: F) -> Self
    where
        F: Fn(Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<B, String>> + Send + 'static,
        B: Into<Body>,
    {
        self.handler = Arc::new(move |asked| {
            let answer = handler(asked);
            Box::pin(async move { answer.await.map(Into::into) })
        });
        self
    }

    /// The resource's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The resource's address, or its template.
    pub fn address(&self) -> &str {
        &self.uri
    }

    /// Whether the address is a template for many resources.
    pub fn is_template(&self) -> bool {
        self.uri.contains('{')
    }

    /// Whether the resource is offered right now.
    pub fn is_offered(&self) -> bool {
        self.condition.as_ref().is_none_or(|condition| condition())
    }

    /// Whether a condition of its own decides if it is offered, which can change at any moment.
    pub(crate) fn is_conditional(&self) -> bool {
        self.condition.is_some()
    }

    /// The ability a caller needs for the resource, when it needs one.
    pub fn required_ability(&self) -> Option<&str> {
        self.requires.as_deref()
    }

    /// What suggests values for one of the address's placeholders.
    pub(crate) fn completer(&self, placeholder: &str) -> Option<Completer> {
        self.completers
            .iter()
            .find(|(name, _)| name == placeholder)
            .map(|(_, completer)| Arc::clone(completer))
    }

    pub(crate) fn completes(&self) -> bool {
        !self.completers.is_empty()
    }

    /// What stands in the placeholders when an address is this resource's, with the address
    /// itself as `uri`.
    pub(crate) fn asked_by(&self, uri: &str) -> Option<Value> {
        let mut asked = if self.is_template() {
            placeholders(&self.uri, uri)?
        } else if self.uri == uri {
            serde_json::Map::new()
        } else {
            return None;
        };
        asked.insert("uri".to_owned(), json!(uri));

        Some(Value::Object(asked))
    }

    /// The content, as the protocol sends it, or `None` when it holds more bytes than allowed.
    pub(crate) async fn read_within(
        &self,
        asked: Value,
        largest: usize,
    ) -> Result<Option<Value>, String> {
        let uri = asked["uri"].clone();
        let body = (self.handler)(asked).await?;
        if body.size() > largest {
            return Ok(None);
        }

        let mut contents = json!({ "uri": uri, "mimeType": self.mime_type });
        match body {
            Body::Text(text) => contents["text"] = json!(text),
            Body::Blob(bytes) => contents["blob"] = json!(base64(&bytes)),
        }

        Ok(Some(json!({ "contents": [contents] })))
    }

    pub(crate) fn described(&self) -> Value {
        let address = if self.is_template() {
            "uriTemplate"
        } else {
            "uri"
        };
        let mut described = json!({
            address: self.uri,
            "name": self.name,
            "description": self.description,
            "mimeType": self.mime_type,
        });
        if let Some(title) = &self.title {
            described["title"] = json!(title);
        }

        let mut annotations = serde_json::Map::new();
        if !self.audience.is_empty() {
            annotations.insert("audience".to_owned(), json!(self.audience));
        }
        if let Some(priority) = self.priority {
            annotations.insert("priority".to_owned(), json!(priority));
        }
        if let Some(time) = &self.last_modified {
            annotations.insert("lastModified".to_owned(), json!(time));
        }
        if !annotations.is_empty() {
            described["annotations"] = Value::Object(annotations);
        }
        if let Some(meta) = &self.meta {
            described["_meta"] = meta.clone();
        }
        described
    }
}

impl std::fmt::Debug for Resource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Resource")
            .field("name", &self.name)
            .field("uri", &self.uri)
            .finish_non_exhaustive()
    }
}

/// A resource's content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// Text, sent as it is.
    Text(String),
    /// Binary content, such as an image or a PDF.
    Blob(Vec<u8>),
}

impl Body {
    pub(crate) fn size(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Blob(bytes) => bytes.len(),
        }
    }
}

impl From<String> for Body {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for Body {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<Vec<u8>> for Body {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Blob(bytes)
    }
}

impl From<Value> for Body {
    fn from(value: Value) -> Self {
        Self::Text(serde_json::to_string_pretty(&value).unwrap_or_default())
    }
}

/// What stands in a template's placeholders in an address, or `None` when the address
/// doesn't fit the template. A placeholder takes at least one character and no `/`.
fn placeholders(template: &str, uri: &str) -> Option<serde_json::Map<String, Value>> {
    let mut found = serde_json::Map::new();
    let mut template = template;
    let mut rest = uri;

    while let Some(opens) = template.find('{') {
        let closes = opens + template[opens..].find('}')?;
        let name = &template[opens + 1..closes];
        rest = rest.strip_prefix(&template[..opens])?;
        template = &template[closes + 1..];

        // The placeholder ends where the text up to the next placeholder begins.
        let follows = &template[..template.find('{').unwrap_or(template.len())];
        let ends = if follows.is_empty() {
            rest.len()
        } else {
            rest.find(follows)?
        };
        let value = &rest[..ends];
        if value.is_empty() || value.contains('/') {
            return None;
        }
        found.insert(name.to_owned(), json!(value));
        rest = &rest[ends..];
    }

    (template == rest).then_some(found)
}

static RESOURCES: Registry<Resource> = Registry::new();

/// Offers a resource to agents. Call it from a service provider's `register`.
pub fn resource(resource: Resource) {
    if registry::accepts("resource", &resource.name) {
        RESOURCES.insert(&resource.name.clone(), resource);
    }
}

/// Every registered resource, by name.
pub fn resources() -> Vec<Resource> {
    RESOURCES.all()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::placeholders;

    #[test]
    fn an_address_fills_the_placeholders_of_a_template_it_fits() {
        let found = placeholders(
            "shop://users/{user}/files/{file}",
            "shop://users/7/files/a.txt",
        )
        .expect("fits");

        assert_eq!(found["user"], json!("7"));
        assert_eq!(found["file"], json!("a.txt"));
    }

    #[test]
    fn an_address_that_doesnt_fit_fills_nothing() {
        let template = "shop://orders/{id}";

        assert!(placeholders(template, "shop://orders/").is_none());
        assert!(placeholders(template, "shop://orders/7/lines").is_none());
        assert!(placeholders(template, "shop://invoices/7").is_none());
        assert!(placeholders("shop://orders/{id}/lines", "shop://orders/7").is_none());
        assert!(placeholders("shop://orders/{id", "shop://orders/7").is_none());
    }
}
