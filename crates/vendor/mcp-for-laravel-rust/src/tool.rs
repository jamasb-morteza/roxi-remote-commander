use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::registry::{self, Answer, Condition, Registry};
use crate::reply::Reply;

type Handler = Arc<dyn Fn(Value) -> Answer<Reply> + Send + Sync>;

/// Something an agent can call.
///
/// ```
/// use mcp::Tool;
/// use serde_json::json;
///
/// let tool = Tool::new("orders_count", "How many orders were placed on a day.")
///     .text("day", "The day, as YYYY-MM-DD.")
///     .handle(|arguments| async move {
///         let day = arguments["day"].as_str().unwrap_or_default().to_owned();
///
///         Ok(json!({ "day": day, "orders": 12 }))
///     });
///
/// assert_eq!(tool.name(), "orders_count");
/// ```
#[derive(Clone)]
pub struct Tool {
    name: String,
    title: Option<String>,
    description: String,
    properties: serde_json::Map<String, Value>,
    required: Vec<String>,
    output: Option<Value>,
    writes: bool,
    destructive: Option<bool>,
    idempotent: bool,
    closed_world: bool,
    meta: Option<Value>,
    condition: Option<Condition>,
    requires: Option<String>,
    limit: Option<(u32, Duration)>,
    handler: Handler,
}

impl Tool {
    /// A tool with its name, as agents call it, and a description that tells an agent when to
    /// use it. The name may hold letters, digits, `_`, `-`, and `.`; a tool with another name
    /// isn't registered.
    pub fn new(name: &str, description: &str) -> Self {
        Self {
            name: name.to_owned(),
            title: None,
            description: description.to_owned(),
            properties: serde_json::Map::new(),
            required: Vec::new(),
            output: None,
            writes: false,
            destructive: None,
            idempotent: false,
            closed_world: false,
            meta: None,
            condition: None,
            requires: None,
            limit: None,
            handler: Arc::new(|_| Box::pin(async { Err("The tool does nothing yet.".to_owned()) })),
        }
    }

    /// A name for people, which clients show instead of the tool's name.
    pub fn title(mut self, title: &str) -> Self {
        self.title = Some(title.to_owned());
        self
    }

    /// A required text argument.
    pub fn text(self, name: &str, description: &str) -> Self {
        self.argument(
            name,
            json!({ "type": "string", "description": description }),
            true,
        )
    }

    /// An optional text argument.
    pub fn optional_text(self, name: &str, description: &str) -> Self {
        self.argument(
            name,
            json!({ "type": "string", "description": description }),
            false,
        )
    }

    /// A required number argument.
    pub fn number(self, name: &str, description: &str) -> Self {
        self.argument(
            name,
            json!({ "type": "number", "description": description }),
            true,
        )
    }

    /// An optional number argument.
    pub fn optional_number(self, name: &str, description: &str) -> Self {
        self.argument(
            name,
            json!({ "type": "number", "description": description }),
            false,
        )
    }

    /// A required whole-number argument, such as an ID.
    pub fn integer(self, name: &str, description: &str) -> Self {
        self.argument(
            name,
            json!({ "type": "integer", "description": description }),
            true,
        )
    }

    /// An optional whole-number argument, such as a limit.
    pub fn optional_integer(self, name: &str, description: &str) -> Self {
        self.argument(
            name,
            json!({ "type": "integer", "description": description }),
            false,
        )
    }

    /// A required argument that is one of a few texts.
    pub fn choice(self, name: &str, description: &str, choices: &[&str]) -> Self {
        self.argument(
            name,
            json!({ "type": "string", "description": description, "enum": choices }),
            true,
        )
    }

    /// An optional argument that is one of a few texts.
    pub fn optional_choice(self, name: &str, description: &str, choices: &[&str]) -> Self {
        self.argument(
            name,
            json!({ "type": "string", "description": description, "enum": choices }),
            false,
        )
    }

    /// An optional yes-or-no argument.
    pub fn flag(self, name: &str, description: &str) -> Self {
        self.argument(
            name,
            json!({ "type": "boolean", "description": description }),
            false,
        )
    }

    /// An argument described by any JSON Schema.
    pub fn argument(mut self, name: &str, schema: Value, required: bool) -> Self {
        self.properties.insert(name.to_owned(), schema);
        if required {
            self.required.push(name.to_owned());
        }
        self
    }

    /// Describes the structured data the tool answers with, as a JSON Schema of an object.
    /// Clients can then rely on the answer's shape.
    pub fn output(mut self, schema: Value) -> Self {
        self.output = Some(schema);
        self
    }

    /// Marks the tool as one that changes something. Such tools are only offered with
    /// `MCP_ALLOW_WRITES=true`.
    pub fn writes(mut self) -> Self {
        self.writes = true;
        self
    }

    /// Marks the tool as one that changes or deletes what is there, which can't be taken
    /// back. Clients ask before they call it. It counts as a tool that writes.
    pub fn destructive(mut self) -> Self {
        self.writes = true;
        self.destructive = Some(true);
        self
    }

    /// Marks the tool as one that writes, but only adds: it changes and deletes nothing that
    /// is there.
    pub fn only_adds(mut self) -> Self {
        self.writes = true;
        self.destructive = Some(false);
        self
    }

    /// Marks the tool as one that may be called again with the same arguments without doing
    /// more than the first call did.
    pub fn idempotent(mut self) -> Self {
        self.idempotent = true;
        self
    }

    /// Marks the tool as one that only works with the application's own data, and reaches
    /// nothing outside of it, such as the web.
    pub fn closed_world(mut self) -> Self {
        self.closed_world = true;
        self
    }

    /// Metadata for the client, sent as the tool's `_meta`.
    pub fn meta(mut self, meta: Value) -> Self {
        self.meta = Some(meta);
        self
    }

    /// Offers the tool only to callers with an ability, such as `orders.refund`. Callers
    /// without it don't see the tool, and can't call it.
    ///
    /// A caller's abilities come with its token: from `MCP_TOKENS`, or from the function given
    /// to [`authenticate_with`](crate::authenticate_with). `MCP_TOKEN`'s owner and the
    /// developer at the terminal may do everything.
    pub fn requires(mut self, ability: &str) -> Self {
        self.requires = Some(ability.to_owned());
        self
    }

    /// Lets one caller call the tool only so many times in a span of time. A call too many is
    /// answered with how long to wait.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use mcp::Tool;
    ///
    /// let tool = Tool::new("reports_export", "Exports the month's report.")
    ///     .limit(5, Duration::from_secs(60));
    /// # let _ = tool;
    /// ```
    pub fn limit(mut self, times: u32, per: Duration) -> Self {
        self.limit = Some((times, per));
        self
    }

    /// Offers the tool only while the condition holds. It is asked each time agents list or
    /// call tools, so it can follow a feature flag or the environment.
    pub fn when(mut self, condition: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.condition = Some(Arc::new(condition));
        self
    }

    /// What the tool does. It gets the arguments as a JSON object, and answers with JSON, a
    /// text, or a [`Reply`]; or with a message that tells the agent what went wrong.
    pub fn handle<F, Fut, R>(mut self, handler: F) -> Self
    where
        F: Fn(Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<R, String>> + Send + 'static,
        R: Into<Reply>,
    {
        self.handler = Arc::new(move |arguments| {
            let answer = handler(arguments);
            Box::pin(async move { answer.await.map(Into::into) })
        });
        self
    }

    /// What the tool does, with the arguments read into a type of yours. Arguments that
    /// don't fit the type are told to the agent, and the handler doesn't run.
    ///
    /// ```
    /// use mcp::Tool;
    /// use serde::Deserialize;
    /// use serde_json::json;
    ///
    /// #[derive(Deserialize)]
    /// struct Day {
    ///     day: String,
    /// }
    ///
    /// let tool = Tool::new("orders_count", "How many orders were placed on a day.")
    ///     .text("day", "The day, as YYYY-MM-DD.")
    ///     .handle_with(|asked: Day| async move { Ok(json!({ "day": asked.day, "orders": 12 })) });
    /// # let _ = tool;
    /// ```
    pub fn handle_with<T, F, Fut, R>(mut self, handler: F) -> Self
    where
        T: DeserializeOwned + Send + 'static,
        F: Fn(T) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<R, String>> + Send + 'static,
        R: Into<Reply>,
    {
        self.handler = Arc::new(move |arguments| {
            let answer = serde_json::from_value::<T>(arguments)
                .map(&handler)
                .map_err(|error| format!("The arguments don't fit: {error}."));
            Box::pin(async move { answer?.await.map(Into::into) })
        });
        self
    }

    /// The tool's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The ability a caller needs for the tool, when it needs one.
    pub fn required_ability(&self) -> Option<&str> {
        self.requires.as_deref()
    }

    /// How often one caller may call the tool, and in how much time, when that is limited.
    pub fn call_limit(&self) -> Option<(u32, Duration)> {
        self.limit
    }

    /// What the tool says its answer looks like, when it says so.
    pub(crate) fn output_schema(&self) -> Option<&Value> {
        self.output.as_ref()
    }

    /// Whether the tool changes something.
    pub fn changes_something(&self) -> bool {
        self.writes
    }

    /// Whether the tool is offered right now, as far as its own condition goes.
    pub fn is_offered(&self) -> bool {
        self.condition.as_ref().is_none_or(|condition| condition())
    }

    /// Whether a condition of its own decides if it is offered, which can change at any moment.
    pub(crate) fn is_conditional(&self) -> bool {
        self.condition.is_some()
    }

    pub(crate) async fn call(&self, arguments: Value) -> Result<Reply, String> {
        if !arguments.is_object() {
            return Err("The arguments must be a JSON object.".to_owned());
        }
        if let Some(missing) = self
            .required
            .iter()
            .find(|name| arguments.get(name.as_str()).is_none_or(Value::is_null))
        {
            return Err(format!("The argument `{missing}` is required."));
        }
        for (name, schema) in &self.properties {
            match arguments.get(name) {
                Some(value) if !value.is_null() => fits(name, value, schema)?,
                _ => {}
            }
        }

        (self.handler)(arguments).await
    }

    pub(crate) fn described(&self) -> Value {
        let mut annotations = json!({ "readOnlyHint": !self.writes });
        if let Some(destructive) = self.destructive {
            annotations["destructiveHint"] = json!(destructive);
        }
        if self.idempotent {
            annotations["idempotentHint"] = json!(true);
        }
        if self.closed_world {
            annotations["openWorldHint"] = json!(false);
        }

        let mut described = json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": { "type": "object", "properties": self.properties, "required": self.required },
            "annotations": annotations,
        });
        if let Some(title) = &self.title {
            described["title"] = json!(title);
        }
        if let Some(output) = &self.output {
            described["outputSchema"] = output.clone();
        }
        if let Some(meta) = &self.meta {
            described["_meta"] = meta.clone();
        }
        described
    }
}

impl std::fmt::Debug for Tool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Tool")
            .field("name", &self.name)
            .field("writes", &self.writes)
            .finish_non_exhaustive()
    }
}

/// Checks an argument against what its schema says about its type and its choices. A schema
/// can say more than that; the rest is the handler's to check.
fn fits(name: &str, value: &Value, schema: &Value) -> Result<(), String> {
    let expected = match schema["type"].as_str() {
        Some("string") if !value.is_string() => Some("a text"),
        Some("number") if !value.is_number() => Some("a number"),
        Some("integer") if !(value.is_i64() || value.is_u64()) => Some("a whole number"),
        Some("boolean") if !value.is_boolean() => Some("true or false"),
        Some("array") if !value.is_array() => Some("a list"),
        Some("object") if !value.is_object() => Some("an object"),
        _ => None,
    };
    if let Some(expected) = expected {
        return Err(format!("The argument `{name}` must be {expected}."));
    }

    match schema["enum"].as_array() {
        Some(choices) if !choices.contains(value) => {
            let choices: Vec<String> = choices.iter().map(Value::to_string).collect();
            Err(format!(
                "The argument `{name}` must be one of {}.",
                choices.join(", ")
            ))
        }
        _ => Ok(()),
    }
}

static TOOLS: Registry<Tool> = Registry::new();

/// Offers a tool to agents. Call it from a service provider's `register`. A tool registered
/// under a name that is taken replaces the earlier one.
pub fn register(tool: Tool) {
    if registry::accepts("tool", &tool.name) {
        TOOLS.insert(&tool.name.clone(), tool);
    }
}

/// Every registered tool, by name.
pub fn tools() -> Vec<Tool> {
    TOOLS.all()
}

static SKILLS: Registry<(String, String)> = Registry::new();

/// Offers an agent skill: instructions, as a `SKILL.md`, that tell a coding agent how to work
/// with a package. `mcp:install` writes them to the application's `.agents/skills`.
pub fn skill(name: &str, contents: &str) {
    SKILLS.insert(name, (name.to_owned(), contents.to_owned()));
}

/// Every registered skill: its name and its `SKILL.md`.
pub fn skills() -> Vec<(String, String)> {
    SKILLS.all()
}
