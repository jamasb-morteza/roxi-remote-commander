//! Calls tools, prompts, and resources in tests, the way an agent would, without a client.
//!
//! ```
//! # use mcp::Tool;
//! # use serde_json::json;
//! # async fn test() {
//! mcp::register(
//!     Tool::new("orders_count", "How many orders were placed on a day.")
//!         .text("day", "The day, as YYYY-MM-DD.")
//!         .handle(|arguments| async move { Ok(json!({ "day": arguments["day"], "orders": 12 })) }),
//! );
//!
//! let answer = mcp::testing::tool("orders_count", json!({ "day": "2026-12-03" })).await;
//!
//! answer.assert_ok().assert_see("12");
//! assert_eq!(answer.structured()["orders"], 12);
//! # }
//! ```
//!
//! Tools that write can be called too: the server these functions ask allows writes.

use serde_json::{Map, Value, json};

use crate::caller::Caller;
use crate::server::{Exchange, Server};

/// Calls a tool with its arguments.
pub async fn tool(name: &str, arguments: Value) -> Answered {
    ask(
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await
}

/// Gets a prompt with its arguments.
pub async fn prompt(name: &str, arguments: Value) -> Answered {
    ask(
        "prompts/get",
        json!({ "name": name, "arguments": arguments }),
    )
    .await
}

/// Reads the resource at an address.
pub async fn resource(uri: &str) -> Answered {
    ask("resources/read", json!({ "uri": uri })).await
}

async fn ask(method: &str, params: Value) -> Answered {
    let answer = Server::new("testing", true)
        .answer(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .await
        .unwrap_or_default();

    Answered { answer }
}

/// A client for tests, which speaks the protocol's newest revision and can be somebody: a
/// caller with abilities, and a user who answers questions.
///
/// ```
/// # use mcp::{Answer, Caller, Form, Reply, Tool};
/// # use serde_json::json;
/// # async fn test() {
/// mcp::register(
///     Tool::new("orders_delete", "Deletes the orders of a day.")
///         .requires("orders.delete")
///         .handle(|_| async {
///             match mcp::answer("confirm") {
///                 None => Ok(Reply::ask("confirm", Form::new("Delete them?").flag("sure", "Yes"))),
///                 Some(Answer::Accepted(form)) if form["sure"] == true => Ok(Reply::text("Deleted.")),
///                 Some(_) => Ok(Reply::text("Nothing was deleted.")),
///             }
///         }),
/// );
///
/// let support = mcp::testing::client().acting_as(Caller::new("support").allow(["orders.read"]));
/// support.tool("orders_delete", json!({})).await.assert_has_errors();
///
/// let admin = mcp::testing::client()
///     .acting_as(Caller::new("admin").allow(["orders.*"]))
///     .answering("confirm", json!({ "sure": true }));
/// admin.tool("orders_delete", json!({})).await.assert_ok().assert_see("Deleted.");
/// # }
/// ```
#[derive(Debug, Clone)]
#[must_use]
pub struct Client {
    caller: Caller,
    answers: Map<String, Value>,
    can_be_asked: bool,
    server: Server,
}

/// A client that may do everything, and whose user can't be asked anything yet.
pub fn client() -> Client {
    Client {
        caller: Caller::trusted("testing"),
        answers: Map::new(),
        can_be_asked: false,
        server: Server::new("testing", true),
    }
}

impl Client {
    /// Makes the client somebody: tools that need an ability the caller lacks aren't offered.
    pub fn acting_as(mut self, caller: Caller) -> Self {
        self.caller = caller;
        self
    }

    /// Asks another server than the one that offers everything, such as an endpoint's:
    /// `Endpoint::new("support").only(["orders_*"]).server(&config)`.
    pub fn of(mut self, server: Server) -> Self {
        self.server = server;
        self
    }

    /// Lets the user fill in the form of the question with this key, with these fields.
    pub fn answering(mut self, key: &str, fields: Value) -> Self {
        self.answers.insert(
            key.to_owned(),
            json!({ "action": "accept", "content": fields }),
        );
        self.can_be_asked = true;
        self
    }

    /// Lets the user say no to the question with this key.
    pub fn declining(mut self, key: &str) -> Self {
        self.answers
            .insert(key.to_owned(), json!({ "action": "decline" }));
        self.can_be_asked = true;
        self
    }

    /// Calls a tool. When the tool asks the user something, the client answers as it was told
    /// to and calls again, the way a real client does.
    pub async fn tool(&self, name: &str, arguments: Value) -> Answered {
        let mut params = json!({ "name": name, "arguments": arguments });
        // A tool may ask more than once, but a test that goes around forever helps nobody.
        for _ in 0..8 {
            let answered = self.request("tools/call", params.clone()).await;
            let result = answered.result();
            if result["resultType"] != "input_required" {
                return answered;
            }
            let asked: Vec<&String> = result["inputRequests"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(key, _)| key)
                .collect();
            let Some(answers) = asked
                .iter()
                .map(|key| Some(((*key).clone(), self.answers.get(*key)?.clone())))
                .collect::<Option<Map<String, Value>>>()
            else {
                // A question the test has no answer for: the test gets to look at it.
                return answered;
            };
            params["inputResponses"] = Value::Object(answers);
            params["requestState"] = result["requestState"].clone();
        }

        self.request("tools/call", params).await
    }

    /// Gets a prompt with its arguments.
    pub async fn prompt(&self, name: &str, arguments: Value) -> Answered {
        self.request(
            "prompts/get",
            json!({ "name": name, "arguments": arguments }),
        )
        .await
    }

    /// Reads the resource at an address.
    pub async fn resource(&self, uri: &str) -> Answered {
        self.request("resources/read", json!({ "uri": uri })).await
    }

    /// The names of the tools the client is offered, over all pages of the list.
    pub async fn tools(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut cursor = Value::Null;
        loop {
            let answered = self
                .request("tools/list", json!({ "cursor": cursor }))
                .await;
            let result = answered.result();
            names.extend(
                result["tools"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|tool| tool["name"].as_str().map(str::to_owned)),
            );
            match &result["nextCursor"] {
                Value::Null => return names,
                next => cursor = next.clone(),
            }
        }
    }

    /// What the server suggests for an argument of a prompt, given what was typed so far.
    pub async fn complete(&self, prompt: &str, argument: &str, typed: &str) -> Vec<String> {
        let params = json!({
            "ref": { "type": "ref/prompt", "name": prompt },
            "argument": { "name": argument, "value": typed },
        });
        let answered = self.request("completion/complete", params).await;

        answered.result()["completion"]["values"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect()
    }

    /// Sends any request of the protocol, and answers with what the server said.
    pub async fn request(&self, method: &str, mut params: Value) -> Answered {
        let capabilities = if self.can_be_asked {
            json!({ "elicitation": {} })
        } else {
            json!({})
        };
        params["_meta"][crate::protocol::VERSION_KEY] = json!(crate::protocol::MODERN);
        params["_meta"][crate::protocol::CAPABILITIES_KEY] = capabilities;
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });

        let answer = self
            .server
            .answer_for(message, &Exchange::from(self.caller.clone()))
            .await
            .unwrap_or_default();

        Answered { answer }
    }
}

/// What the server answered, with assertions that panic with the answer when they fail.
#[derive(Debug, Clone)]
#[must_use]
pub struct Answered {
    answer: Value,
}

impl Answered {
    /// Whether the answer tells of an error: one the tool reported, or one of the protocol,
    /// such as an unknown name.
    pub fn is_error(&self) -> bool {
        self.answer["error"].is_object() || self.answer["result"]["isError"] == true
    }

    /// All the text of the answer: a tool's text contents, a prompt's messages, a resource's
    /// text, or the error's message.
    pub fn text(&self) -> String {
        let result = &self.answer["result"];
        let texts = [
            (&result["content"], "/text"),
            (&result["messages"], "/content/text"),
            (&result["contents"], "/text"),
        ];
        let mut text: Vec<&str> = texts
            .iter()
            .flat_map(|(list, pointer)| {
                list.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry.pointer(pointer)?.as_str())
            })
            .collect();
        text.extend(self.answer["error"]["message"].as_str());

        text.join("\n")
    }

    /// The structured data a tool answered with, or `null`.
    pub fn structured(&self) -> &Value {
        &self.answer["result"]["structuredContent"]
    }

    /// The form the tool asks the user to fill in under a key, when the client had no answer
    /// for it: its `message`, and its `requestedSchema`.
    pub fn question(&self, key: &str) -> Option<&Value> {
        self.answer["result"]["inputRequests"]
            .get(key)
            .map(|request| &request["params"])
    }

    /// The protocol's error, or `null` when the server answered with a result.
    pub fn error(&self) -> &Value {
        &self.answer["error"]
    }

    /// The whole result as the protocol sends it, or `null` after a protocol error.
    pub fn result(&self) -> &Value {
        &self.answer["result"]
    }

    /// Panics when the answer tells of an error.
    #[track_caller]
    pub fn assert_ok(&self) -> &Self {
        assert!(!self.is_error(), "expected no error, got: {}", self.answer);
        self
    }

    /// Panics unless the answer tells of an error.
    #[track_caller]
    pub fn assert_has_errors(&self) -> &Self {
        assert!(self.is_error(), "expected an error, got: {}", self.answer);
        self
    }

    /// Panics unless the answer's text holds the given text.
    #[track_caller]
    pub fn assert_see(&self, text: &str) -> &Self {
        assert!(
            self.text().contains(text),
            "expected to see `{text}` in: {}",
            self.answer
        );
        self
    }

    /// Panics when the answer's text holds the given text.
    #[track_caller]
    pub fn assert_dont_see(&self, text: &str) -> &Self {
        assert!(
            !self.text().contains(text),
            "expected not to see `{text}` in: {}",
            self.answer
        );
        self
    }
}
