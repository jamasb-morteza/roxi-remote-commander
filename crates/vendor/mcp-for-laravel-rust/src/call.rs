//! What a handler can know and do while it runs: who calls, how to report progress, whether
//! the client gave up, and what the user answered when asked.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use tokio::sync::{Notify, mpsc};

use crate::caller::Caller;

tokio::task_local! {
    static CALL: Arc<Call>;
}

/// One call of a tool, a prompt, or a resource.
#[derive(Default)]
pub(crate) struct Call {
    pub(crate) caller: Option<Caller>,
    pub(crate) progress: Option<Progress>,
    pub(crate) stop: Stop,
    /// What the user answered to earlier questions, by the question's key.
    pub(crate) answers: Map<String, Value>,
    pub(crate) can_ask: bool,
}

/// Where progress goes: the client's token for it, and the stream to the client.
pub(crate) struct Progress {
    pub(crate) token: Value,
    pub(crate) messages: mpsc::UnboundedSender<Value>,
    last: Mutex<f64>,
}

impl Progress {
    pub(crate) fn new(token: Value, messages: mpsc::UnboundedSender<Value>) -> Self {
        Self {
            token,
            messages,
            last: Mutex::new(f64::NEG_INFINITY),
        }
    }
}

/// Tells a handler that its client gave up.
#[derive(Clone, Default)]
pub(crate) struct Stop {
    stopped: Arc<AtomicBool>,
    told: Arc<Notify>,
}

impl Stop {
    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.told.notify_waiters();
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub(crate) async fn stopped(&self) {
        loop {
            let told = self.told.notified();
            if self.is_stopped() {
                return;
            }
            told.await;
        }
    }
}

impl Call {
    /// Runs a handler as this call.
    pub(crate) async fn scope<F: Future>(self: Arc<Self>, work: F) -> F::Output {
        CALL.scope(self, work).await
    }
}

fn current() -> Option<Arc<Call>> {
    CALL.try_with(Arc::clone).ok()
}

/// Who is calling the tool, the prompt, or the resource that is running. `None` outside a
/// call, and in tests that don't name a caller.
///
/// ```no_run
/// # use serde_json::json;
/// # async fn handler() -> Result<serde_json::Value, String> {
/// let caller = mcp::caller().ok_or("Nobody is calling.")?;
///
/// Ok(json!({ "orders_of": caller.name() }))
/// # }
/// ```
pub fn caller() -> Option<Caller> {
    current()?.caller.clone()
}

/// Tells the client how far a long-running tool is. Clients that asked for progress show it;
/// for the others this does nothing.
///
/// ```no_run
/// # async fn import(rows: Vec<u32>) {
/// let total = rows.len() as f64;
/// for (done, row) in rows.iter().enumerate() {
///     // ...
///     mcp::progress(done as f64 + 1.0, Some(total), "Importing orders");
/// }
/// # }
/// ```
///
/// `done` has to grow from call to call; a call that doesn't grow it is left out.
pub fn progress(done: f64, total: Option<f64>, message: &str) {
    let Some(call) = current() else {
        return;
    };
    let Some(progress) = &call.progress else {
        return;
    };
    let mut last = progress
        .last
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !done.is_finite() || done <= *last || call.stop.is_stopped() {
        return;
    }
    *last = done;

    let mut params = json!({ "progressToken": progress.token, "progress": done });
    if let Some(total) = total.filter(|total| total.is_finite()) {
        params["total"] = json!(total);
    }
    if !message.is_empty() {
        params["message"] = json!(message);
    }
    let _ = progress
        .messages
        .send(json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": params }));
}

/// Whether the client gave up on the call that is running. A handler that works in steps can
/// check between them and stop early. A handler that doesn't check is stopped anyway, at its
/// next `.await`.
pub fn is_cancelled() -> bool {
    current().is_some_and(|call| call.stop.is_stopped())
}

/// Whether the user can be asked something during this call: the client has to support it.
/// When it can't, [`Reply::ask`](crate::Reply::ask) fails the call with a message that says so.
pub fn can_ask() -> bool {
    current().is_some_and(|call| call.can_ask)
}

/// What the user did with a question.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The user filled the form in. The fields are the form's.
    Accepted(Value),
    /// The user said no.
    Declined,
    /// The user closed the question without answering.
    Cancelled,
}

/// The user's answer to a question this call asked earlier, by the question's key. `None`
/// when it wasn't asked yet: then ask it, with [`Reply::ask`](crate::Reply::ask).
///
/// ```no_run
/// use mcp::{Answer, Form, Reply};
///
/// # async fn handler() -> Result<Reply, String> {
/// match mcp::answer("confirm") {
///     None => Ok(Reply::ask("confirm", Form::new("Delete 3 orders?").flag("sure", "Yes, delete them"))),
///     Some(Answer::Accepted(form)) if form["sure"] == true => Ok(Reply::text("Deleted.")),
///     Some(_) => Ok(Reply::text("Nothing was deleted.")),
/// }
/// # }
/// ```
pub fn answer(key: &str) -> Option<Answer> {
    let call = current()?;
    let given = call.answers.get(key)?;

    Some(match given["action"].as_str() {
        Some("accept") => Answer::Accepted(given.get("content").cloned().unwrap_or(json!({}))),
        Some("decline") => Answer::Declined,
        _ => Answer::Cancelled,
    })
}

/// A question for the user: a message, and a few fields to fill in.
///
/// ```
/// use mcp::Form;
///
/// let form = Form::new("Who should the invoice go to?")
///     .text("name", "Name")
///     .optional_text("note", "A note for the invoice")
///     .choice("language", "Language", &["de", "fr", "en"]);
/// # let _ = form;
/// ```
///
/// A form is flat: texts, numbers, switches, and choices. Never ask for a password, a token, or
/// a card number this way: what the user types passes through the client and the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    message: String,
    properties: Map<String, Value>,
    required: Vec<String>,
}

impl Form {
    /// A form with the message the user reads above it.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            properties: Map::new(),
            required: Vec::new(),
        }
    }

    /// A text the user has to fill in.
    #[must_use]
    pub fn text(self, name: &str, title: &str) -> Self {
        self.field(name, json!({ "type": "string", "title": title }), true)
    }

    /// A text the user may leave empty.
    #[must_use]
    pub fn optional_text(self, name: &str, title: &str) -> Self {
        self.field(name, json!({ "type": "string", "title": title }), false)
    }

    /// A number the user has to fill in.
    #[must_use]
    pub fn number(self, name: &str, title: &str) -> Self {
        self.field(name, json!({ "type": "number", "title": title }), true)
    }

    /// A whole number the user has to fill in.
    #[must_use]
    pub fn integer(self, name: &str, title: &str) -> Self {
        self.field(name, json!({ "type": "integer", "title": title }), true)
    }

    /// A switch: yes or no. It starts as no.
    #[must_use]
    pub fn flag(self, name: &str, title: &str) -> Self {
        self.field(
            name,
            json!({ "type": "boolean", "title": title, "default": false }),
            true,
        )
    }

    /// One of a few choices.
    #[must_use]
    pub fn choice(self, name: &str, title: &str, choices: &[&str]) -> Self {
        self.field(
            name,
            json!({ "type": "string", "title": title, "enum": choices }),
            true,
        )
    }

    fn field(mut self, name: &str, schema: Value, required: bool) -> Self {
        self.properties.insert(name.to_owned(), schema);
        if required {
            self.required.push(name.to_owned());
        }
        self
    }

    /// The form as the protocol's request to ask the user.
    pub(crate) fn into_request(self) -> Value {
        json!({
            "method": "elicitation/create",
            "params": {
                "mode": "form",
                "message": self.message,
                "requestedSchema": {
                    "type": "object",
                    "properties": self.properties,
                    "required": self.required,
                },
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn progress_only_grows_and_goes_to_who_asked_for_it() {
        let (messages, mut received) = mpsc::unbounded_channel();
        let call = Arc::new(Call {
            progress: Some(Progress::new(json!("token-1"), messages)),
            ..Call::default()
        });

        call.scope(async {
            progress(1.0, Some(4.0), "Importing");
            progress(1.0, Some(4.0), "Again");
            progress(0.5, None, "Backwards");
            progress(2.0, None, "");
        })
        .await;
        progress(3.0, None, "Outside a call");

        let first = received.recv().await.unwrap();
        let second = received.recv().await.unwrap();
        assert_eq!(
            first["params"],
            json!({ "progressToken": "token-1", "progress": 1.0, "total": 4.0, "message": "Importing" })
        );
        assert_eq!(
            second["params"],
            json!({ "progressToken": "token-1", "progress": 2.0 })
        );
        assert!(received.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_handler_learns_who_calls_what_was_answered_and_when_to_stop() {
        let mut answers = Map::new();
        answers.insert(
            "confirm".to_owned(),
            json!({ "action": "accept", "content": { "sure": true } }),
        );
        answers.insert("other".to_owned(), json!({ "action": "decline" }));
        let call = Arc::new(Call {
            caller: Some(Caller::new("anna")),
            answers,
            can_ask: true,
            ..Call::default()
        });
        let stop = call.stop.clone();

        call.scope(async move {
            assert_eq!(caller().unwrap().name(), "anna");
            assert!(can_ask());
            assert_eq!(
                answer("confirm"),
                Some(Answer::Accepted(json!({ "sure": true })))
            );
            assert_eq!(answer("other"), Some(Answer::Declined));
            assert_eq!(answer("never-asked"), None);
            assert!(!is_cancelled());
            stop.stop();
            assert!(is_cancelled());
            stop.stopped().await;
        })
        .await;

        assert!(caller().is_none() && !can_ask() && !is_cancelled());
    }

    #[test]
    fn a_form_becomes_a_flat_schema() {
        let request = Form::new("Who?")
            .text("name", "Name")
            .optional_text("note", "Note")
            .flag("sure", "Sure")
            .choice("language", "Language", &["de", "fr"])
            .into_request();

        assert_eq!(request["method"], "elicitation/create");
        assert_eq!(request["params"]["mode"], "form");
        assert_eq!(
            request["params"]["requestedSchema"]["required"],
            json!(["name", "sure", "language"])
        );
        assert_eq!(
            request["params"]["requestedSchema"]["properties"]["language"]["enum"],
            json!(["de", "fr"])
        );
    }
}
