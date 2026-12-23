use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use crate::call::{Call, Progress, Stop};
use crate::caller::Caller;
use crate::config::McpConfig;
use crate::notify::{self, Change};
use crate::prompt::{self, Prompt};
use crate::protocol::{
    self, CAPABILITIES_KEY, Era, INTERNAL, INVALID_PARAMS, LEGACY, LEGACY_RESOURCE_NOT_FOUND,
    METHOD_NOT_FOUND, MISSING_CAPABILITY, SERVER_KEY, SUBSCRIPTION_KEY, failure, failure_with,
    success,
};
use crate::registry::is_allowed;
use crate::reply::Reply;
use crate::resource::{self, Resource};
use crate::tool::{self, Tool};

/// How many messages one request may hold. Each may call a tool, and one request must not
/// start hundreds of them.
const LARGEST_BATCH: usize = 20;
/// How many suggestions a completion answers with at most, which is the protocol's limit.
const MOST_SUGGESTIONS: usize = 100;
/// How long clients may keep a list, when nothing in it can change by itself.
const LISTS_KEEP_FOR: u64 = 300_000;

/// How one message reached the server: who sent it, and how the server can reach back while it
/// works on it.
#[derive(Clone, Default)]
pub struct Exchange {
    caller: Option<Caller>,
    notifications: Option<mpsc::UnboundedSender<Value>>,
    stop: Stop,
}

impl Exchange {
    /// A message from a caller.
    pub fn from(caller: Caller) -> Self {
        Self {
            caller: Some(caller),
            ..Self::default()
        }
    }

    /// A message from somebody who may do everything, such as the developer at the terminal.
    pub fn trusted() -> Self {
        Self::from(Caller::trusted("local"))
    }

    /// Lets the server send notifications while it works: progress, and what a client that
    /// listens is told. They arrive on the receiver, to be written to the client before the
    /// answer.
    pub fn streaming(mut self) -> (Self, mpsc::UnboundedReceiver<Value>) {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.notifications = Some(sender);
        (self, receiver)
    }

    /// Tells the server that the client gave up on this message. The handler is stopped, and
    /// nothing more is sent for it.
    pub fn cancel(&self) {
        self.stop.stop();
    }

    /// The caller's name, for logs and limits.
    fn who(&self) -> &str {
        self.caller.as_ref().map_or("-", Caller::name)
    }
}

/// Why a handler has no answer.
enum Problem {
    Failed(String),
    /// The client gave up. Nothing is answered.
    Cancelled,
}

/// Answers the messages of the Model Context Protocol with the registered tools, prompts,
/// and resources.
#[derive(Debug, Clone)]
pub struct Server {
    name: String,
    instructions: Option<String>,
    allow_writes: bool,
    timeout: Duration,
    largest_answer: usize,
    page_size: usize,
    calls_a_minute: u32,
    only: Option<Vec<String>>,
}

impl Server {
    /// A server that introduces itself with the application's name. A handler gets 60
    /// seconds, and an answer may hold a mebibyte, unless said otherwise.
    pub fn new(name: impl Into<String>, allow_writes: bool) -> Self {
        Self {
            name: name.into(),
            instructions: None,
            allow_writes,
            timeout: Duration::from_secs(60),
            largest_answer: 1024 * 1024,
            page_size: 100,
            calls_a_minute: 0,
            only: None,
        }
    }

    /// The server the application's configuration describes.
    pub fn configured(config: &McpConfig) -> Self {
        let instructions = config
            .instructions
            .as_deref()
            .map(str::trim)
            .filter(|instructions| !instructions.is_empty());
        let server = Self::new(
            laravel::config::config().app.name.clone(),
            config.allow_writes,
        )
        .timeout(Duration::from_secs(config.timeout_seconds.max(1)))
        .largest_answer(config.largest_answer)
        .page_size(config.page_size)
        .calls_a_minute(config.calls_per_minute);

        match instructions {
            Some(instructions) => server.instructions(instructions),
            None => server,
        }
    }

    /// Tells agents what the server is for and how to use it. Clients hand it to the model
    /// when they connect.
    pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }

    /// How long a handler may take before it is stopped.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// How many bytes one answer may hold. A larger one is replaced by a message that tells
    /// the agent to ask for less.
    pub fn largest_answer(mut self, bytes: usize) -> Self {
        self.largest_answer = bytes;
        self
    }

    /// How many tools, prompts, or resources one page of a list holds.
    pub fn page_size(mut self, items: usize) -> Self {
        self.page_size = items.max(1);
        self
    }

    /// How many tools one caller may call a minute, over all tools. `0` sets no limit.
    pub fn calls_a_minute(mut self, calls: u32) -> Self {
        self.calls_a_minute = calls;
        self
    }

    /// Offers only the tools, prompts, and resources whose names fit one of these patterns.
    /// A pattern is a name, or the start of names followed by `*`: `orders_*`.
    pub fn only<P: Into<String>>(mut self, patterns: impl IntoIterator<Item = P>) -> Self {
        self.only = Some(patterns.into_iter().map(Into::into).collect());
        self
    }

    fn serves(&self, name: &str) -> bool {
        self.only.as_ref().is_none_or(|patterns| {
            patterns
                .iter()
                .any(|pattern| match pattern.strip_suffix('*') {
                    Some(start) => name.starts_with(start),
                    None => pattern == name,
                })
        })
    }

    /// The tools agents are offered: all that only read, and with writes allowed, the rest.
    pub fn tools(&self) -> Vec<Tool> {
        tool::tools()
            .into_iter()
            .filter(|tool| self.allow_writes || !tool.changes_something())
            .filter(|tool| tool.is_offered() && self.serves(tool.name()))
            .collect()
    }

    /// The prompts people are offered.
    pub fn prompts(&self) -> Vec<Prompt> {
        prompt::prompts()
            .into_iter()
            .filter(|prompt| prompt.is_offered() && self.serves(prompt.name()))
            .collect()
    }

    /// The resources agents are offered.
    pub fn resources(&self) -> Vec<Resource> {
        resource::resources()
            .into_iter()
            .filter(|resource| resource.is_offered() && self.serves(resource.name()))
            .collect()
    }

    fn tools_for(&self, caller: Option<&Caller>) -> Vec<Tool> {
        let mut tools = self.tools();
        tools.retain(|tool| is_allowed(tool.required_ability(), caller));
        tools
    }

    fn prompts_for(&self, caller: Option<&Caller>) -> Vec<Prompt> {
        let mut prompts = self.prompts();
        prompts.retain(|prompt| is_allowed(prompt.required_ability(), caller));
        prompts
    }

    fn resources_for(&self, caller: Option<&Caller>) -> Vec<Resource> {
        let mut resources = self.resources();
        resources.retain(|resource| is_allowed(resource.required_ability(), caller));
        resources
    }

    /// Answers one line a client sent, from somebody who may do everything. `None` when the
    /// line needs no answer.
    pub async fn answer_line(&self, line: &str) -> Option<String> {
        self.answer_line_for(line, &Exchange::trusted()).await
    }

    /// Answers one line a client sent. `None` when the line needs no answer.
    pub async fn answer_line_for(&self, line: &str, exchange: &Exchange) -> Option<String> {
        let answer = match serde_json::from_str::<Value>(line) {
            Ok(message) => self.answer_for(message, exchange).await?,
            Err(_) => failure(Value::Null, -32700, "The message isn't JSON."),
        };

        Some(answer.to_string())
    }

    /// Answers one JSON-RPC message from somebody who may do everything. `None` for
    /// notifications, which need no answer.
    pub async fn answer(&self, message: Value) -> Option<Value> {
        self.answer_for(message, &Exchange::trusted()).await
    }

    /// Answers one JSON-RPC message, or, from clients of earlier revisions, a batch of them.
    /// `None` for notifications, and for a message whose client gave up.
    pub async fn answer_for(&self, message: Value, exchange: &Exchange) -> Option<Value> {
        if let Value::Array(batch) = message {
            if batch.len() > LARGEST_BATCH {
                return Some(failure(
                    Value::Null,
                    -32600,
                    "The batch holds more messages than the server answers at once.",
                ));
            }
            let mut answers = Vec::new();
            for message in batch {
                answers.extend(self.answer_one(message, exchange).await);
            }
            return (!answers.is_empty()).then_some(Value::Array(answers));
        }

        self.answer_one(message, exchange).await
    }

    async fn answer_one(&self, message: Value, exchange: &Exchange) -> Option<Value> {
        let id = message.get("id").cloned().filter(|id| !id.is_null());
        let Some(method) = message["method"].as_str() else {
            // An answer to something the server asked, which it never does.
            return id.map(|id| failure(id, -32600, "The message has no method."));
        };
        // Without an ID it is a notification: nothing to answer, whatever it says.
        let id = id?;
        let params = &message["params"];

        let era = match protocol::era_of(params) {
            Ok(era) => era,
            Err((code, problem, data)) => return Some(failure_with(id, code, &problem, data)),
        };
        let caller = exchange.caller.as_ref();

        let answer = match (method, era) {
            ("initialize", Era::Legacy) => success(id, self.introduction(params)),
            ("server/discover", Era::Modern) => success(id, self.complete(era, self.discovery())),
            ("ping", _) => success(id, self.complete(era, json!({}))),
            ("tools/list", _) => {
                let tools = self.tools_for(caller);
                let private = tools.iter().any(|tool| tool.required_ability().is_some());
                let items = tools
                    .iter()
                    .map(|tool| (tool.name().to_owned(), tool.described()));
                self.listed(id, era, "tools", items.collect(), params, private)
            }
            ("tools/call", _) => return self.call(id, era, params, exchange).await,
            ("prompts/list", _) => {
                let prompts = self.prompts_for(caller);
                let private = prompts
                    .iter()
                    .any(|prompt| prompt.required_ability().is_some());
                let items = prompts
                    .iter()
                    .map(|prompt| (prompt.name().to_owned(), prompt.described()));
                self.listed(id, era, "prompts", items.collect(), params, private)
            }
            ("prompts/get", _) => return self.prompt(id, era, params, exchange).await,
            ("resources/list", _) => self.listed_resources(id, era, params, caller, false),
            ("resources/templates/list", _) => self.listed_resources(id, era, params, caller, true),
            ("resources/read", _) => return self.read(id, era, params, exchange).await,
            ("completion/complete", _) => self.suggest(id, era, params, caller).await,
            ("subscriptions/listen", Era::Modern) => {
                return self.listen(id, params, exchange).await;
            }
            ("initialize", Era::Modern) => failure(
                id,
                METHOD_NOT_FOUND,
                "Revision 2026-07-28 has no `initialize`: send the request itself, or `server/discover`.",
            ),
            _ => failure(
                id,
                METHOD_NOT_FOUND,
                &format!("The method `{method}` isn't supported."),
            ),
        };

        Some(answer)
    }

    /// Whether clients of the stateless revision know this method, which decides between "no
    /// such method" and other mistakes before a request is read further.
    pub(crate) fn knows(method: &str) -> bool {
        matches!(
            method,
            "server/discover"
                | "ping"
                | "tools/list"
                | "tools/call"
                | "prompts/list"
                | "prompts/get"
                | "resources/list"
                | "resources/templates/list"
                | "resources/read"
                | "completion/complete"
                | "subscriptions/listen"
        )
    }

    /// What the server can do, as both generations of the protocol say it.
    fn capabilities(&self, era: Era) -> Value {
        // Only clients of the stateless revision can listen for changes.
        let changes = |more: Value| if era == Era::Modern { more } else { json!({}) };
        let mut capabilities = json!({ "tools": changes(json!({ "listChanged": true })) });

        let (prompts, resources) = (self.prompts(), self.resources());
        if !prompts.is_empty() {
            capabilities["prompts"] = changes(json!({ "listChanged": true }));
        }
        if !resources.is_empty() {
            capabilities["resources"] = changes(json!({ "listChanged": true, "subscribe": true }));
        }
        if prompts.iter().any(Prompt::completes) || resources.iter().any(Resource::completes) {
            capabilities["completions"] = json!({});
        }

        capabilities
    }

    fn identity(&self) -> Value {
        json!({ "name": self.name, "version": env!("CARGO_PKG_VERSION") })
    }

    /// The answer to `initialize`, for clients of the revisions before 2026-07-28.
    fn introduction(&self, params: &Value) -> Value {
        let asked = params["protocolVersion"].as_str().unwrap_or_default();
        let version = LEGACY
            .iter()
            .find(|version| **version == asked)
            .unwrap_or(&LEGACY[0]);

        let mut introduction = json!({
            "protocolVersion": version,
            "capabilities": self.capabilities(Era::Legacy),
            "serverInfo": self.identity(),
        });
        if let Some(instructions) = &self.instructions {
            introduction["instructions"] = json!(instructions);
        }
        introduction
    }

    /// The answer to `server/discover`.
    fn discovery(&self) -> Value {
        let mut discovery = json!({
            "supportedVersions": protocol::supported(),
            "capabilities": self.capabilities(Era::Modern),
            "ttlMs": LISTS_KEEP_FOR,
            "cacheScope": "public",
        });
        if let Some(instructions) = &self.instructions {
            discovery["instructions"] = json!(instructions);
        }
        discovery
    }

    /// A result as its generation writes it: the stateless revision says on every result that
    /// it is complete, and who answered.
    fn complete(&self, era: Era, mut result: Value) -> Value {
        if era == Era::Modern {
            result["resultType"] = json!("complete");
            result["_meta"][SERVER_KEY] = self.identity();
        }
        result
    }

    /// One page of a list.
    fn listed(
        &self,
        id: Value,
        era: Era,
        key: &str,
        items: Vec<(String, Value)>,
        params: &Value,
        private: bool,
    ) -> Value {
        let cursor = match &params["cursor"] {
            Value::Null => None,
            Value::String(cursor) => Some(cursor.as_str()),
            _ => return failure(id, INVALID_PARAMS, "Invalid cursor"),
        };
        let Ok((page, next)) = protocol::page(items, cursor, self.page_size) else {
            return failure(id, INVALID_PARAMS, "Invalid cursor");
        };

        let mut result = json!({ key: page });
        if let Some(next) = next {
            result["nextCursor"] = json!(next);
        }
        if era == Era::Modern {
            // What an item's own condition decides can change at any moment.
            let conditional = tool::tools().iter().any(Tool::is_conditional)
                || prompt::prompts().iter().any(Prompt::is_conditional)
                || resource::resources().iter().any(Resource::is_conditional);
            result["ttlMs"] = json!(if conditional { 0 } else { LISTS_KEEP_FOR });
            result["cacheScope"] = json!(if private { "private" } else { "public" });
        }

        success(id, self.complete(era, result))
    }

    fn listed_resources(
        &self,
        id: Value,
        era: Era,
        params: &Value,
        caller: Option<&Caller>,
        templates: bool,
    ) -> Value {
        let resources = self.resources_for(caller);
        let private = resources
            .iter()
            .any(|resource| resource.required_ability().is_some());
        let items = resources
            .iter()
            .filter(|resource| resource.is_template() == templates)
            .map(|resource| (resource.name().to_owned(), resource.described()))
            .collect();
        let key = if templates {
            "resourceTemplates"
        } else {
            "resources"
        };

        self.listed(id, era, key, items, params, private)
    }

    /// Everything a handler can know about its call.
    fn call_of(
        &self,
        era: Era,
        params: &Value,
        exchange: &Exchange,
        answers: Map<String, Value>,
    ) -> Arc<Call> {
        let progress = match (&params["_meta"]["progressToken"], &exchange.notifications) {
            (token @ (Value::String(_) | Value::Number(_)), Some(notifications)) => {
                Some(Progress::new(token.clone(), notifications.clone()))
            }
            _ => None,
        };

        Arc::new(Call {
            caller: exchange.caller.clone(),
            progress,
            stop: exchange.stop.clone(),
            answers,
            can_ask: era == Era::Modern
                && params["_meta"][CAPABILITIES_KEY]["elicitation"].is_object(),
        })
    }

    async fn call(
        &self,
        id: Value,
        era: Era,
        params: &Value,
        exchange: &Exchange,
    ) -> Option<Value> {
        let name = params["name"].as_str().unwrap_or_default();
        let caller = exchange.caller.as_ref();
        let Some(tool) = self
            .tools_for(caller)
            .into_iter()
            .find(|tool| tool.name() == name)
        else {
            return Some(failure(
                id,
                INVALID_PARAMS,
                &format!("There is no tool named `{name}`."),
            ));
        };
        let arguments = match &params["arguments"] {
            Value::Null => json!({}),
            arguments => arguments.clone(),
        };

        // What the user answered to a question of an earlier try only counts when it comes
        // back with the state this server signed for this very call.
        let answers = match &params["inputResponses"] {
            Value::Object(answers) if !answers.is_empty() => {
                let state = params["requestState"].as_str().unwrap_or_default();
                if !crate::state::verify(state, exchange.who(), "tools/call", name, &arguments) {
                    return Some(failure(
                        id,
                        INVALID_PARAMS,
                        "The answers don't belong to this call, or came too late. Call the tool again from the start.",
                    ));
                }
                answers.clone()
            }
            _ => Map::new(),
        };

        let limits = [
            (self.calls_a_minute > 0).then_some((
                "*",
                self.calls_a_minute,
                Duration::from_secs(60),
            )),
            tool.call_limit().map(|(times, per)| (name, times, per)),
        ];
        for (counted, times, per) in limits.into_iter().flatten() {
            if let Err(wait) = crate::limit::LIMITER.admit(exchange.who(), counted, times, per) {
                tracing::warn!(target: "mcp", tool = name, caller = exchange.who(), "called too often");
                let reply = Reply::error(format!(
                    "This was called too often: at most {times} times in {} seconds. Try again in {} seconds.",
                    per.as_secs().max(1),
                    wait.as_secs().max(1)
                ));
                return Some(success(id, self.complete(era, reply.into_result())));
            }
        }

        let writes = tool.changes_something();
        let schema = tool.output_schema().cloned();
        let call = self.call_of(era, params, exchange, answers);
        let can_ask = call.can_ask;
        let started = Instant::now();
        let work = {
            let arguments = arguments.clone();
            async move { tool.call(arguments).await }
        };

        // What a tool reports as wrong goes to the agent as the tool's result, so it can read
        // it and try again differently.
        let reply = match self.guarded(call, work).await {
            Ok(reply) if reply.size() > self.largest_answer => Reply::error(self.too_large()),
            Ok(reply) => reply,
            Err(Problem::Failed(problem)) => Reply::error(problem),
            Err(Problem::Cancelled) => {
                tracing::info!(target: "mcp", tool = name, caller = exchange.who(), "cancelled");
                return None;
            }
        };

        if reply.is_question() {
            if !can_ask {
                return Some(match era {
                    Era::Modern => failure_with(
                        id,
                        MISSING_CAPABILITY,
                        "The tool needs to ask the user something, which this client didn't say it can do.",
                        Some(json!({ "requiredCapabilities": { "elicitation": {} } })),
                    ),
                    Era::Legacy => success(
                        id,
                        Reply::error("The tool needs to ask the user something, and this client can't ask its user.")
                            .into_result(),
                    ),
                });
            }
            let questions: Map<String, Value> = reply.questions().iter().cloned().collect();
            let mut result = json!({
                "resultType": "input_required",
                "inputRequests": questions,
                "requestState": crate::state::issue(exchange.who(), "tools/call", name, &arguments),
            });
            result["_meta"][SERVER_KEY] = self.identity();
            return Some(success(id, result));
        }

        // A tool that says what its answer looks like has to keep to it.
        let reply = match (&schema, reply.is_error()) {
            (Some(schema), false) => {
                let fits = match reply.structured_content() {
                    Some(structured) => crate::schema::check(structured, schema),
                    None => Err("the answer holds no structured data".to_owned()),
                };
                match fits {
                    Ok(()) => reply,
                    Err(problem) => {
                        tracing::error!(target: "mcp", tool = name, problem, "a tool's answer doesn't fit its own schema");
                        Reply::error(format!(
                            "The tool answered with something else than it promised: {problem}. That is a mistake in the tool, not in how it was called."
                        ))
                    }
                }
            }
            _ => reply,
        };

        tracing::info!(
            target: "mcp",
            tool = name,
            caller = exchange.who(),
            writes,
            failed = reply.is_error(),
            milliseconds = started.elapsed().as_millis() as u64,
            "tool called"
        );

        Some(success(id, self.complete(era, reply.into_result())))
    }

    async fn prompt(
        &self,
        id: Value,
        era: Era,
        params: &Value,
        exchange: &Exchange,
    ) -> Option<Value> {
        let name = params["name"].as_str().unwrap_or_default();
        let caller = exchange.caller.as_ref();
        let Some(prompt) = self
            .prompts_for(caller)
            .into_iter()
            .find(|prompt| prompt.name() == name)
        else {
            return Some(failure(
                id,
                INVALID_PARAMS,
                &format!("There is no prompt named `{name}`."),
            ));
        };
        let arguments = match &params["arguments"] {
            Value::Null => json!({}),
            arguments => arguments.clone(),
        };

        let call = self.call_of(era, params, exchange, Map::new());
        let got = self.guarded(call, async move { prompt.get(arguments).await });
        Some(match got.await {
            Ok(result) => success(id, self.complete(era, result)),
            Err(Problem::Failed(problem)) => failure(id, INVALID_PARAMS, &problem),
            Err(Problem::Cancelled) => return None,
        })
    }

    async fn read(
        &self,
        id: Value,
        era: Era,
        params: &Value,
        exchange: &Exchange,
    ) -> Option<Value> {
        let uri = params["uri"].as_str().unwrap_or_default();
        // An address that is registered as it stands wins over a template it also fits.
        let resources = self.resources_for(exchange.caller.as_ref());
        let found = resources
            .iter()
            .filter(|resource| !resource.is_template())
            .chain(resources.iter().filter(|resource| resource.is_template()))
            .find_map(|resource| Some((resource.clone(), resource.asked_by(uri)?)));
        let Some((resource, asked)) = found else {
            return Some(match era {
                Era::Modern => failure_with(
                    id,
                    INVALID_PARAMS,
                    "Resource not found",
                    Some(json!({ "uri": uri })),
                ),
                Era::Legacy => failure(
                    id,
                    LEGACY_RESOURCE_NOT_FOUND,
                    &format!("There is no resource at `{uri}`."),
                ),
            });
        };

        let largest = self.largest_answer;
        let call = self.call_of(era, params, exchange, Map::new());
        let read = self.guarded(
            call,
            async move { resource.read_within(asked, largest).await },
        );
        Some(match read.await {
            Ok(Some(mut result)) => {
                if era == Era::Modern {
                    // What a resource holds can change at any moment, and may be the caller's own.
                    result["ttlMs"] = json!(0);
                    result["cacheScope"] = json!("private");
                }
                success(id, self.complete(era, result))
            }
            Ok(None) => failure(id, INTERNAL, &self.too_large()),
            Err(Problem::Failed(problem)) => failure(id, INTERNAL, &problem),
            Err(Problem::Cancelled) => return None,
        })
    }

    /// Suggests values for an argument of a prompt, or a placeholder of a resource's address.
    async fn suggest(&self, id: Value, era: Era, params: &Value, caller: Option<&Caller>) -> Value {
        let argument = params["argument"]["name"].as_str().unwrap_or_default();
        let Some(typed) = params["argument"]["value"].as_str() else {
            return failure(
                id,
                INVALID_PARAMS,
                "The completion needs `argument`, with a `name` and a `value`.",
            );
        };
        let known = match &params["context"]["arguments"] {
            known @ Value::Object(_) => known.clone(),
            _ => json!({}),
        };

        let completer = match params["ref"]["type"].as_str() {
            Some("ref/prompt") => {
                let name = params["ref"]["name"].as_str().unwrap_or_default();
                let prompts = self.prompts_for(caller);
                match prompts.iter().find(|prompt| prompt.name() == name) {
                    Some(prompt) => prompt.completer(argument),
                    None => {
                        return failure(
                            id,
                            INVALID_PARAMS,
                            &format!("There is no prompt named `{name}`."),
                        );
                    }
                }
            }
            Some("ref/resource") => {
                let uri = params["ref"]["uri"].as_str().unwrap_or_default();
                let resources = self.resources_for(caller);
                match resources.iter().find(|resource| resource.address() == uri) {
                    Some(resource) => resource.completer(argument),
                    None => {
                        return failure(
                            id,
                            INVALID_PARAMS,
                            &format!("There is no resource template `{uri}`."),
                        );
                    }
                }
            }
            _ => {
                return failure(
                    id,
                    INVALID_PARAMS,
                    "The completion's `ref` must be a `ref/prompt` or a `ref/resource`.",
                );
            }
        };

        let mut values = match completer {
            Some(completer) => {
                let call = Arc::new(Call {
                    caller: caller.cloned(),
                    ..Call::default()
                });
                let typed = typed.to_owned();
                let suggested =
                    self.guarded(call, async move { Ok(completer(typed, known).await) });
                suggested.await.unwrap_or_default()
            }
            None => Vec::new(),
        };
        let total = values.len();
        values.truncate(MOST_SUGGESTIONS);

        let completion =
            json!({ "values": values, "total": total, "hasMore": total > MOST_SUGGESTIONS });
        success(id, self.complete(era, json!({ "completion": completion })))
    }

    /// Tells a client that listens what changes, until it stops listening.
    async fn listen(&self, id: Value, params: &Value, exchange: &Exchange) -> Option<Value> {
        let Some(out) = &exchange.notifications else {
            return Some(failure(
                id,
                METHOD_NOT_FOUND,
                "Listening needs a connection the server can write to while it waits.",
            ));
        };
        let wanted = &params["notifications"];
        let wants = |kind: &str| wanted[kind].as_bool() == Some(true);
        let (tools, prompts, resources) = (
            wants("toolsListChanged"),
            wants("promptsListChanged"),
            wants("resourcesListChanged"),
        );
        // Only resources the caller may read are watched.
        let readable = self.resources_for(exchange.caller.as_ref());
        let watched: Vec<String> = wanted["resourceSubscriptions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|uri| {
                readable
                    .iter()
                    .any(|resource| resource.asked_by(uri).is_some())
            })
            .map(str::to_owned)
            .collect();

        let told = |method: &str, mut params: Value| {
            params["_meta"][SUBSCRIPTION_KEY] = id.clone();
            json!({ "jsonrpc": "2.0", "method": method, "params": params })
        };
        let mut honoured = Map::new();
        for (kind, wanted) in [
            ("toolsListChanged", tools),
            ("promptsListChanged", prompts),
            ("resourcesListChanged", resources),
        ] {
            if wanted {
                honoured.insert(kind.to_owned(), json!(true));
            }
        }
        if !watched.is_empty() {
            honoured.insert("resourceSubscriptions".to_owned(), json!(watched));
        }

        let mut changes = notify::listen();
        out.send(told(
            "notifications/subscriptions/acknowledged",
            json!({ "notifications": honoured }),
        ))
        .ok()?;

        loop {
            let change = tokio::select! {
                () = exchange.stop.stopped() => return None,
                () = out.closed() => return None,
                change = changes.recv() => change,
            };
            let notifications: Vec<Value> = match change {
                Ok(Change::Tools) if tools => {
                    vec![told("notifications/tools/list_changed", json!({}))]
                }
                Ok(Change::Prompts) if prompts => {
                    vec![told("notifications/prompts/list_changed", json!({}))]
                }
                Ok(Change::Resources) if resources => {
                    vec![told("notifications/resources/list_changed", json!({}))]
                }
                Ok(Change::Resource(uri)) if watched.contains(&uri) => {
                    vec![told(
                        "notifications/resources/updated",
                        json!({ "uri": uri }),
                    )]
                }
                Ok(_) => Vec::new(),
                // So much changed that some of it was missed: say that everything did.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => [
                    (tools, "notifications/tools/list_changed"),
                    (prompts, "notifications/prompts/list_changed"),
                    (resources, "notifications/resources/list_changed"),
                ]
                .into_iter()
                .filter(|(wanted, _)| *wanted)
                .map(|(_, method)| told(method, json!({})))
                .collect(),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            };
            for notification in notifications {
                out.send(notification).ok()?;
            }
        }

        let mut result = json!({});
        result["_meta"][SUBSCRIPTION_KEY] = id.clone();
        Some(success(id, self.complete(Era::Modern, result)))
    }

    /// Runs a handler on its own task, so that neither a panic nor a handler that never
    /// finishes takes the server down with it, and stops it when its client gives up.
    async fn guarded<T, F>(&self, call: Arc<Call>, work: F) -> Result<T, Problem>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, String>> + Send + 'static,
    {
        let stop = call.stop.clone();
        let work = call.scope(work);
        // The task keeps the application's context, so a handler still reaches the container,
        // the configuration, and the database.
        let task = match laravel::context::Context::current() {
            Some(context) => tokio::spawn(context.scope(work)),
            None => tokio::spawn(work),
        };
        // Whatever ends this function, the handler ends with it: also a client that hangs up,
        // which drops the request this runs in.
        let mut task = Running(task);

        tokio::select! {
            () = stop.stopped() => Err(Problem::Cancelled),
            finished = tokio::time::timeout(self.timeout, &mut task.0) => match finished {
                Ok(Ok(answer)) => answer.map_err(Problem::Failed),
                Ok(Err(error)) => {
                    tracing::error!(target: "mcp", %error, "a handler failed unexpectedly");
                    Err(Problem::Failed("It failed unexpectedly. The application's log says more.".to_owned()))
                }
                Err(_) => Err(Problem::Failed(format!(
                    "It took longer than {} seconds and was stopped.",
                    self.timeout.as_secs()
                ))),
            },
        }
    }

    fn too_large(&self) -> String {
        format!(
            "The answer is larger than {} bytes, which is more than the server sends at once. Ask for less: filter, or ask page by page.",
            self.largest_answer
        )
    }
}

/// A handler's task, which is stopped when nobody waits for it anymore.
struct Running<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for Running<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}
