use std::future::Future;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::registry::{self, Answer, Completer, Condition, Registry};

type Handler = Arc<dyn Fn(Value) -> Answer<Vec<Message>> + Send + Sync>;

/// A reusable instruction a person picks in their client, such as a slash command in Claude
/// Code. The application fills it with what it knows.
///
/// ```
/// use mcp::{Message, Prompt};
///
/// let prompt = Prompt::new("orders_review", "Reviews the orders of a day for anything unusual.")
///     .argument("day", "The day, as YYYY-MM-DD.")
///     .handle(|arguments| async move {
///         let day = arguments["day"].as_str().unwrap_or_default();
///
///         Ok(vec![Message::user(format!(
///             "Look at the orders of {day} and tell me what stands out."
///         ))])
///     });
///
/// assert_eq!(prompt.name(), "orders_review");
/// ```
#[derive(Clone)]
pub struct Prompt {
    name: String,
    title: Option<String>,
    description: String,
    arguments: Vec<(String, String, bool)>,
    meta: Option<Value>,
    condition: Option<Condition>,
    requires: Option<String>,
    completers: Vec<(String, Completer)>,
    handler: Handler,
}

impl Prompt {
    /// A prompt with its name and a description that tells people what it is for.
    pub fn new(name: &str, description: &str) -> Self {
        Self {
            name: name.to_owned(),
            title: None,
            description: description.to_owned(),
            arguments: Vec::new(),
            meta: None,
            condition: None,
            requires: None,
            completers: Vec::new(),
            handler: Arc::new(|_| Box::pin(async { Ok(Vec::new()) })),
        }
    }

    /// A name for people, which clients show instead of the prompt's name.
    pub fn title(mut self, title: &str) -> Self {
        self.title = Some(title.to_owned());
        self
    }

    /// A required argument. A prompt's arguments are always texts.
    pub fn argument(mut self, name: &str, description: &str) -> Self {
        self.arguments
            .push((name.to_owned(), description.to_owned(), true));
        self
    }

    /// An optional argument.
    pub fn optional_argument(mut self, name: &str, description: &str) -> Self {
        self.arguments
            .push((name.to_owned(), description.to_owned(), false));
        self
    }

    /// Metadata for the client, sent as the prompt's `_meta`.
    pub fn meta(mut self, meta: Value) -> Self {
        self.meta = Some(meta);
        self
    }

    /// Offers the prompt only to callers with an ability.
    pub fn requires(mut self, ability: &str) -> Self {
        self.requires = Some(ability.to_owned());
        self
    }

    /// Suggests values for an argument while a person types it. The function gets what was
    /// typed so far and the arguments that are already filled in, and answers with what could
    /// be meant, best first.
    ///
    /// ```
    /// use mcp::Prompt;
    ///
    /// let prompt = Prompt::new("review", "Reviews a file of the project.")
    ///     .argument("language", "The file's language.")
    ///     .complete("language", |typed, _| async move {
    ///         ["python", "php", "rust"]
    ///             .into_iter()
    ///             .filter(|language| language.starts_with(&typed))
    ///             .map(str::to_owned)
    ///             .collect()
    ///     });
    /// # let _ = prompt;
    /// ```
    pub fn complete<F, Fut>(mut self, argument: &str, suggest: F) -> Self
    where
        F: Fn(String, Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Vec<String>> + Send + 'static,
    {
        self.completers.push((
            argument.to_owned(),
            Arc::new(move |typed, known| Box::pin(suggest(typed, known))),
        ));
        self
    }

    /// Offers the prompt only while the condition holds.
    pub fn when(mut self, condition: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.condition = Some(Arc::new(condition));
        self
    }

    /// Writes the prompt's messages. It gets the arguments as a JSON object of texts.
    pub fn handle<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Vec<Message>, String>> + Send + 'static,
    {
        self.handler = Arc::new(move |arguments| Box::pin(handler(arguments)));
        self
    }

    /// The prompt's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the prompt is offered right now.
    pub fn is_offered(&self) -> bool {
        self.condition.as_ref().is_none_or(|condition| condition())
    }

    /// Whether a condition of its own decides if it is offered, which can change at any moment.
    pub(crate) fn is_conditional(&self) -> bool {
        self.condition.is_some()
    }

    /// The ability a caller needs for the prompt, when it needs one.
    pub fn required_ability(&self) -> Option<&str> {
        self.requires.as_deref()
    }

    /// What suggests values for one of the prompt's arguments.
    pub(crate) fn completer(&self, argument: &str) -> Option<Completer> {
        self.completers
            .iter()
            .find(|(name, _)| name == argument)
            .map(|(_, completer)| Arc::clone(completer))
    }

    pub(crate) fn completes(&self) -> bool {
        !self.completers.is_empty()
    }

    pub(crate) async fn get(&self, arguments: Value) -> Result<Value, String> {
        for (name, _, required) in &self.arguments {
            match arguments.get(name) {
                Some(Value::String(_)) => {}
                None | Some(Value::Null) if !required => {}
                None | Some(Value::Null) => {
                    return Err(format!("The argument `{name}` is required."));
                }
                Some(_) => return Err(format!("The argument `{name}` must be a text.")),
            }
        }

        let messages: Vec<Value> = (self.handler)(arguments)
            .await?
            .into_iter()
            .map(|message| {
                json!({ "role": message.role, "content": { "type": "text", "text": message.text } })
            })
            .collect();

        Ok(json!({ "description": self.description, "messages": messages }))
    }

    pub(crate) fn described(&self) -> Value {
        let arguments: Vec<Value> = self
            .arguments
            .iter()
            .map(|(name, description, required)| {
                json!({ "name": name, "description": description, "required": required })
            })
            .collect();

        let mut described = json!({
            "name": self.name,
            "description": self.description,
            "arguments": arguments,
        });
        if let Some(title) = &self.title {
            described["title"] = json!(title);
        }
        if let Some(meta) = &self.meta {
            described["_meta"] = meta.clone();
        }
        described
    }
}

impl std::fmt::Debug for Prompt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Prompt")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// One message of a prompt: what the person says, or what the assistant has already said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    role: &'static str,
    text: String,
}

impl Message {
    /// A message that is sent as the person's.
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: "user",
            text: text.into(),
        }
    }

    /// A message that reads as the assistant's own, to set the tone of what follows.
    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            role: "assistant",
            text: text.into(),
        }
    }
}

static PROMPTS: Registry<Prompt> = Registry::new();

/// Offers a prompt to the people who use the application's server. Call it from a service
/// provider's `register`.
pub fn prompt(prompt: Prompt) {
    if registry::accepts("prompt", &prompt.name) {
        PROMPTS.insert(&prompt.name.clone(), prompt);
    }
}

/// Every registered prompt, by name.
pub fn prompts() -> Vec<Prompt> {
    PROMPTS.all()
}
