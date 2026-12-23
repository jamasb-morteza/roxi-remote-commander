# MCP for Laravel Rust

[![Tests](https://github.com/swissrust/mcp-for-laravel-rust/actions/workflows/tests.yml/badge.svg)](https://github.com/swissrust/mcp-for-laravel-rust/actions/workflows/tests.yml)
[![Crates.io](https://img.shields.io/crates/v/mcp-for-laravel-rust.svg)](https://crates.io/crates/mcp-for-laravel-rust)
[![License](https://img.shields.io/crates/l/mcp-for-laravel-rust.svg)](LICENSE.md)

A [Model Context Protocol](https://modelcontextprotocol.io) server for [Laravel for Rust](https://laravel.com/rust) applications. Register tools, and Claude Code and other AI agents can call them. The tools run inside your application, with its database, configuration, and services. Prompts give people ready-made instructions, and resources give agents something to read.

You ask Claude Code how many orders came in yesterday. It can read your code, but not your data. To answer, it would need database credentials and a guess at your SQL, or you would write a second service that repeats what your application already knows. With this package you write the answer once, as a function inside the application:

```rust
use laravel::db;
use laravel::prelude::*;
use laravel::time::Timestamp;
use mcp::Tool;
use serde_json::json;

mcp::register(
    Tool::new("orders_count", "How many orders were placed on a day.")
        .text("day", "The day, as YYYY-MM-DD.")
        .handle(|arguments| async move {
            let day = arguments["day"].as_str().unwrap_or_default().to_owned();
            let from: Timestamp = format!("{day}T00:00:00Z").parse().map_err(|_| "The day must look like 2026-12-01.")?;
            let until = from.plus(24.hours());
            let orders = db::query!("SELECT COUNT(*) FROM orders WHERE created_at >= {from} AND created_at < {until}")
                .scalar::<i64>()
                .await
                .map_err(|error| error.to_string())?
                .unwrap_or(0);

            Ok(json!({ "day": day, "orders": orders }))
        }),
);
```

After `laravel mcp:install`, the agent finds the tool. Asked "How many orders did we get yesterday?" on 2 December, it calls `orders_count` with `{ "day": "2026-12-01" }` and gets:

```json
{ "day": "2026-12-01", "orders": 12 }
```

The query compares `created_at` with a range of two bound times, so it runs the same on SQLite, MySQL, and PostgreSQL. A day is a day in UTC.

What you get over handing an agent the database, or writing a server by hand:

| | |
| --- | --- |
| One place for the rules | A tool is a function of the application. It uses the same database connection, configuration, and services as your routes, so an agent counts orders the way the application does. |
| An agent that can't break anything | Tools that change something are off until `MCP_ALLOW_WRITES=true`. Over HTTP, each token has a name and its own abilities, and a tool can be limited to so many calls a minute. |
| Mistakes the agent can fix | Arguments are checked before your function runs. A wrong one is answered with a sentence, such as ``The argument `day` is required.``, and the agent calls again. |
| A server that stays up | A tool has 60 seconds and one mebibyte for its answer. A function that panics fails its own call. Every call is a line in the log. |
| Tests | `mcp::testing::tool("orders_count", json!({ "day": "2026-12-01" }))` calls a tool the way an agent would, without a client. |

You don't need it for an agent that only reads and edits your code. And when a program calls, not a model, write an ordinary route: a tool's answer is made to be read by an agent.

- [Installation](#installation)
- [Tools](#tools): [arguments](#arguments), [typed arguments](#typed-arguments), [answers](#answers), [tools that change something](#tools-that-change-something), [hints for clients](#hints-for-clients), [conditions](#offering-something-only-sometimes)
- [Prompts](#prompts)
- [Resources](#resources)
- [Who is calling](#who-is-calling): [tokens](#tokens), [your own users](#your-own-users), [what a tool needs](#what-a-tool-needs), [limits](#how-often-a-caller-may-call)
- [Answers that keep their promise](#answers-that-keep-their-promise)
- [Long-running tools](#long-running-tools): [progress](#progress), [when the client gives up](#when-the-client-gives-up)
- [Asking the user](#asking-the-user)
- [Suggestions while typing](#suggestions-while-typing)
- [Telling clients what changed](#telling-clients-what-changed)
- [More than one server](#more-than-one-server)
- [Serving](#serving): [standard input and output](#standard-input-and-output), [HTTP](#http), [OAuth](#oauth), [protocol revisions](#protocol-revisions)
- [Limits that protect the server](#limits-that-protect-the-server)
- [Configuration](#configuration)
- [Commands](#commands)
- [Testing](#testing)
- [Skills for packages](#skills-for-packages)
- [Coming from Laravel MCP for PHP](#coming-from-laravel-mcp-for-php)
- [Troubleshooting](#troubleshooting)

## Installation

```sh
cargo add mcp-for-laravel-rust
```

Register the service provider in `src/app.rs`:

```rust
Application::configure().with_providers(|providers| {
    providers.add(mcp::McpServiceProvider);
})
```

Then set the application up for agents:

```sh
laravel mcp:install
```

This adds the server to `.mcp.json`, where Claude Code finds it, and writes the [agent skills](https://agentskills.io) of your packages to `.agents/skills`. If the application has a `.cursor` or `.vscode` directory, the server is added for Cursor and VS Code too. Open the application in your client, allow the server, and ask.

## Tools

A tool is something an agent can call. Register it in a service provider's `register`:

```rust
use mcp::Tool;
use serde_json::json;

mcp::register(
    Tool::new("orders_count", "How many orders were placed on a day.")
        .text("day", "The day, as YYYY-MM-DD.")
        .handle(|arguments| async move {
            let day = arguments["day"].as_str().unwrap_or_default().to_owned();
            let orders = orders_on(&day).await.map_err(|error| error.to_string())?;

            Ok(json!({ "day": day, "orders": orders }))
        }),
);
```

The description is what an agent decides by, so say what the tool answers and when to use it. A name holds letters, digits, `_`, `-`, and `.`, and 128 characters at most; a tool with another name isn't registered, and the log says so. `.title("Count orders")` gives it a name for people.

### Arguments

| Argument | |
| --- | --- |
| `text(name, description)` | Required text |
| `optional_text(name, description)` | Optional text |
| `number(name, description)` | Required number |
| `optional_number(name, description)` | Optional number |
| `integer(name, description)` | Required whole number, such as an ID |
| `optional_integer(name, description)` | Optional whole number, such as a limit |
| `choice(name, description, &["a", "b"])` | Required, one of a few texts |
| `optional_choice(name, description, &["a", "b"])` | Optional, one of a few texts |
| `flag(name, description)` | Optional yes or no |
| `argument(name, schema, required)` | Anything, described by a JSON Schema |

Before the handler runs, the server checks that every required argument is there, that each argument has the type its schema names, and that a choice is one of the choices. What doesn't fit is told to the agent in a sentence, such as ``The argument `id` must be a whole number.``, and the agent calls again. A schema you pass to `argument` can say more than a type; the rest is your handler's to check.

### Typed arguments

Instead of picking values out of JSON, read the arguments into a type of yours with `handle_with`:

```rust
use serde::Deserialize;

#[derive(Deserialize)]
struct Refund {
    order: u64,
    reason: Option<String>,
}

mcp::register(
    Tool::new("orders_refund", "Refunds an order.")
        .integer("order", "The order's ID.")
        .optional_text("reason", "Why, for the customer's receipt.")
        .destructive()
        .handle_with(|refund: Refund| async move {
            refund_order(refund.order, refund.reason).await.map_err(|error| error.to_string())?;

            Ok(format!("Order {} is refunded.", refund.order))
        }),
);
```

Arguments that don't fit the type are told to the agent, and the handler doesn't run.

### Answers

A handler answers with `Ok` of any of these:

| Answer | What the agent gets |
| --- | --- |
| A JSON object, `json!({ .. })` | Structured data, and the same as text for clients that only read text |
| A `String` or `&str` | Text |
| A `Reply` | What you build: several pieces, images, audio, metadata |

What it returns as `Err(message)` goes to the agent as the tool's result, marked as an error, so the agent can read what went wrong and call again differently. Write it for the agent: `There is no order 8.` helps, a stack trace doesn't.

```rust
use mcp::Reply;

Ok(Reply::text("Orders, week 49")
    .and(Reply::image(&chart_png, "image/png"))
    .with_structured(json!({ "week": 49, "orders": 310 })))
```

| `Reply` | |
| --- | --- |
| `Reply::text(text)` | Text |
| `Reply::error(message)` | An error, the same as `Err(message)` |
| `Reply::image(bytes, mime_type)` | An image, such as a chart |
| `Reply::audio(bytes, mime_type)` | Audio |
| `Reply::structured(json)` | Structured data, with its text form |
| `.and(reply)` | Another piece after this one |
| `.with_structured(json)` | Structured data next to text you wrote yourself |
| `.with_meta(json)` | The result's `_meta`, for clients that read it |

If the tool always answers with the same shape, describe it with `.output(schema)`, a JSON Schema of an object. Clients can then rely on it.

### Tools that change something

Mark a tool that changes something with `.writes()`:

```rust
Tool::new("orders_note", "Adds a note to an order.").integer("id", "The order's ID.").writes()
```

Such tools aren't offered, and can't be called, unless `MCP_ALLOW_WRITES=true`. An agent that can only read can't break anything, so start there.

While writes are off, `laravel mcp:tools` lists the tool as `writes, off (MCP_ALLOW_WRITES)`, and an agent that calls it anyway is told *There is no tool named `orders_note`.*

### Hints for clients

Clients use these to decide whether to ask the person before a call. They are hints: what protects your data is `MCP_ALLOW_WRITES` and your handler.

| | |
| --- | --- |
| `.writes()` | Changes something |
| `.destructive()` | Changes or deletes what is there, and can't be taken back. Counts as writing |
| `.only_adds()` | Writes, but changes and deletes nothing that is there. Counts as writing |
| `.idempotent()` | Calling it again with the same arguments does no more than the first call |
| `.closed_world()` | Works only with the application's own data, and reaches nothing outside, such as the web |
| `.meta(json)` | The tool's `_meta` |

### Offering something only sometimes

`.when(condition)` offers a tool, a prompt, or a resource only while the condition holds. It is asked each time agents list or call, so it can follow a feature flag:

```rust
Tool::new("orders_forecast", "Forecasts next week's orders.")
    .when(|| !laravel::config::config().app.env.is_production())
```

While it doesn't hold, the tool isn't listed and can't be called.

## Prompts

A prompt is a ready-made instruction a person picks in their client. Claude Code shows the prompts of the server `app`, which is the name `mcp:install` gives it, as slash commands: `/mcp__app__orders_review`. The application fills a prompt with what it knows:

```rust
use mcp::{Message, Prompt};

mcp::prompt(
    Prompt::new("orders_review", "Reviews the orders of a day for anything unusual.")
        .argument("day", "The day, as YYYY-MM-DD.")
        .optional_argument("focus", "What to look at first, such as refunds.")
        .handle(|arguments| async move {
            let day = arguments["day"].as_str().unwrap_or_default();
            let focus = arguments["focus"].as_str().unwrap_or("anything unusual");

            Ok(vec![Message::user(format!(
                "Call orders_count for {day}, compare it with the week before, and look for {focus}."
            ))])
        }),
);
```

A prompt's arguments are always texts. `Message::user(text)` is sent as the person's message; `Message::assistant(text)` reads as something the assistant already said, which sets the tone for what follows. `.title`, `.meta`, and `.when` work as they do for tools.

## Resources

A resource is something an agent can read as context: guidelines, a schema, a report.

```rust
use mcp::Resource;

mcp::resource(
    Resource::new("returns_policy", "How returns are handled, for answers to customers.")
        .mime_type("text/markdown")
        .handle(|_| async {
            tokio::fs::read_to_string("resources/docs/returns.md")
                .await
                .map_err(|error| error.to_string())
        }),
);
```

Its address is `app://resources/returns_policy` until `.uri("shop://policies/returns")` says otherwise. A handler answers with text (`String`, `&str`, or JSON, which is sent as text) or with bytes (`Vec<u8>`) for binary content such as an image; set the `mime_type` to match.

### Templates

With `{placeholders}` in its address, one resource stands for many:

```rust
mcp::resource(
    Resource::new("order", "One order, with its lines.")
        .uri("shop://orders/{id}")
        .mime_type("application/json")
        .handle(|asked| async move {
            let id: u64 = asked["id"]
                .as_str()
                .and_then(|id| id.parse().ok())
                .ok_or("An order's ID is a number.")?;

            order_as_json(id).await.map_err(|error| error.to_string())
        }),
);
```

The handler gets a JSON object with what stands in each placeholder, and the address that was asked for as `uri`. A placeholder stands for one part of a path: it is never empty and never holds a `/`. An agent chooses these values, so treat them like any input: parse them, and never build a file path from one.

| | |
| --- | --- |
| `.uri(address)` | The address, or a template with `{placeholders}` |
| `.mime_type(type)` | What kind of content it is. `text/plain` unless said |
| `.title(title)` | A name for people |
| `.for_the_user()`, `.for_the_assistant()` | Who it is meant for |
| `.priority(0.0..=1.0)` | How much it matters, from "may be left out" to "needed" |
| `.last_modified(time)` | When it last changed, as an ISO 8601 time |
| `.meta(json)`, `.when(condition)`, `.requires(ability)` | As for tools |
| `.complete(placeholder, ..)` | [Suggestions](#suggestions-while-typing) for a placeholder of the address |

## Who is calling

Over standard input and output, the caller is you, at your terminal, and may do everything. Over HTTP, every request comes with a token, and the token decides who the caller is and what they may do.

### Tokens

`MCP_TOKEN` is the token that may do everything. `MCP_TOKENS` adds more, each with a name and abilities:

```ini
MCP_TOKEN=<32 random characters or more>
MCP_TOKENS="support=<token>:orders.read customers.*, ci=<token>:reports.export"
```

An entry is `name=token`, then `:` and the abilities, separated by spaces. An ability that ends in `.*` covers everything under it, and `*` covers everything. A token without abilities reaches only tools that need none. Create tokens with `openssl rand -hex 32`; shorter ones than 32 characters open nothing.

### Your own users

For tokens that aren't in the configuration, such as your users' API tokens, say who a token belongs to:

```rust
use mcp::Caller;

mcp::authenticate_with(|token| async move {
    let user = User::find_by_api_token(&token).await?;

    Some(Caller::new(user.id.to_string()).allow(user.abilities()))
});
```

Return `None` for a token you don't know. With [Permission for Laravel Rust](https://crates.io/crates/permission-for-laravel-rust), the abilities are the user's permissions: `user.abilities().await.ok()?.permissions()`.

When only this function knows tokens, turn the endpoint on with `MCP_HTTP=true`.

### What a tool needs

```rust
mcp::register(
    Tool::new("orders_refund", "Refunds an order.")
        .integer("order", "The order's ID.")
        .writes()
        .requires("orders.refund")
        .handle(|arguments| async move {
            let caller = mcp::caller().ok_or("Nobody is calling.")?;
            tracing::info!(by = caller.name(), order = %arguments["order"], "refunding");

            Ok(json!({ "refunded": arguments["order"] }))
        }),
);
```

A caller without the ability doesn't see the tool in the list, and calling it is answered like a typo: *There is no tool named `orders_refund`.* Nothing tells them that it exists. Prompts and resources take `.requires` too.

`mcp::caller()` gives a handler the caller: its `name()`, and `can("ability")` for finer checks inside one tool.

### How often a caller may call

```rust
use std::time::Duration;

Tool::new("reports_export", "Exports the month's report.")
    .limit(5, Duration::from_secs(60))
```

A sixth call within the minute is answered with how long to wait, as a tool error the agent can read. Each caller has calls of its own. `MCP_CALLS_PER_MINUTE` sets a limit over all tools of a caller.

## Answers that keep their promise

A tool that says what its answer looks like is held to it:

```rust
Tool::new("orders_total", "The total of a day's orders.")
    .text("day", "The day, as YYYY-MM-DD.")
    .output(json!({
        "type": "object",
        "properties": { "total": { "type": "integer" }, "currency": { "type": "string" } },
        "required": ["total", "currency"],
    }))
    .handle(|_| async { Ok(json!({ "total": 1240, "currency": "CHF" })) })
```

Clients and agents rely on the schema, so an answer that doesn't fit isn't passed on. The agent and the log are told what doesn't fit (`` `total` must be integer, but is a string ``) and that it is a mistake in the tool, and your tests fail on it. The check covers types, `properties`, `required`, `items`, `enum`, `const`, `additionalProperties: false`, and the simple limits (`minimum`, `maxLength`, `minItems`, and their counterparts). Other keywords are passed over.

## Long-running tools

### Progress

```rust
Tool::new("orders_import", "Imports orders from a file.").handle(|arguments| async move {
    let rows = read_rows(&arguments).await.map_err(|error| error.to_string())?;
    let total = rows.len() as f64;

    for (done, row) in rows.iter().enumerate() {
        import(row).await.map_err(|error| error.to_string())?;
        mcp::progress(done as f64 + 1.0, Some(total), "Importing orders");
    }

    Ok(json!({ "imported": rows.len() }))
})
```

A client that asked for progress shows it; for the others, `mcp::progress` does nothing. Over HTTP the server then answers on a stream: the progress first, the answer last.

### When the client gives up

A tool is stopped when its client cancels the call (over standard input and output), hangs up on a streamed answer (over HTTP), or when `MCP_TIMEOUT_SECONDS` runs out. It stops at its next `.await`, so a handler that is `async` all the way needs no code for this.

A handler that does a lot between two `.await`s can ask:

```rust
for chunk in chunks {
    if mcp::is_cancelled() {
        return Err("Stopped.".to_owned());
    }
    crunch(chunk);
}
```

What a stopped handler already wrote stays written. Make a tool that changes several things do it in a transaction.

## Asking the user

A tool can ask the person at the client something before it goes on: to confirm, to choose, to fill in what is missing.

```rust
use mcp::{Answer, Form, Reply};

Tool::new("orders_delete", "Deletes the orders of a day.")
    .text("day", "The day, as YYYY-MM-DD.")
    .destructive()
    .handle(|arguments| async move {
        let day = arguments["day"].as_str().unwrap_or_default().to_owned();

        match mcp::answer("confirm") {
            None => Ok(Reply::ask(
                "confirm",
                Form::new(format!("Delete all orders of {day}?"))
                    .flag("sure", "Yes, delete them")
                    .optional_text("reason", "Why, for the log"),
            )),
            Some(Answer::Accepted(form)) if form["sure"] == true => {
                delete_orders(&day).await.map_err(|error| error.to_string())?;
                Ok(Reply::text(format!("The orders of {day} are deleted.")))
            }
            Some(_) => Ok(Reply::text("Nothing was deleted.")),
        }
    })
```

How it goes:

1. The agent calls the tool. `mcp::answer("confirm")` is `None`, so the tool answers with a question.
2. The client shows the form to the person.
3. The client calls the tool again, with what the person did. `mcp::answer("confirm")` is now `Accepted` with the form's fields, `Declined`, or `Cancelled`.

The tool runs **from its start** the second time, so do nothing that changes something before the question is answered.

| A form's fields | |
| --- | --- |
| `.text(name, title)`, `.optional_text` | A text |
| `.number`, `.integer` | A number |
| `.flag(name, title)` | Yes or no. Starts as no |
| `.choice(name, title, &["a", "b"])` | One of a few |

The server keeps nothing between the question and the answer. The client carries a small signed text back, which is only good for 15 minutes, for the same caller, and for the same tool with the same arguments. An answer can't be replayed onto another call: confirming the deletion of one day doesn't confirm another.

> Never ask for a password, a token, or a card number in a form. What the person types passes through the client and the model.

Not every client can ask its user: clients of [earlier revisions](#protocol-revisions) can't, and newer ones say whether they can. `mcp::can_ask()` tells a handler; a tool that asks anyway gets an error that says the client can't.

## Suggestions while typing

A prompt can suggest values for its arguments while a person types them:

```rust
mcp::prompt(
    Prompt::new("review", "Reviews a file of the project.")
        .argument("language", "The file's language.")
        .argument("framework", "The framework it uses.")
        .complete("language", |typed, _| async move {
            ["php", "python", "rust"]
                .into_iter()
                .filter(|language| language.starts_with(&typed))
                .map(str::to_owned)
                .collect()
        })
        .complete("framework", |typed, known| async move {
            // `known` holds the arguments that are filled in already.
            frameworks_of(known["language"].as_str())
                .into_iter()
                .filter(|framework| framework.starts_with(&typed))
                .collect()
        })
        .handle(review),
);
```

The function gets what was typed so far and answers with what could be meant, best first. Up to 100 suggestions are sent. A resource with `{placeholders}` in its address takes `.complete("placeholder", ..)` the same way.

## Telling clients what changed

A client can listen, and is then told when the tools it is offered change, or when a resource it watches has new content:

```rust
mcp::tools_changed();
mcp::prompts_changed();
mcp::resources_changed();
mcp::resource_updated("shop://settings");
```

Call them where the change happens: after a feature flag turned that a tool's `.when` asks about, or after the record behind a resource was saved. Clients that listen ask again; nobody listening costs nothing.

They reach the clients of the process that calls them. With several processes or servers, a client is told by the one it is connected to.

## More than one server

By default an application has one server, which offers everything. An endpoint is another one, with its own address and its own part of the tools:

```rust
use mcp::Endpoint;

mcp::endpoint(
    Endpoint::new("support")
        .only(["orders_*", "customers_find"])
        .requires("support")
        .instructions("Look up orders and customers. Never share payment details."),
);
```

| | |
| --- | --- |
| `.only([..])` | The tools, prompts, and resources it offers: names, or the start of names with `*` |
| `.requires(ability)` | Who may use it at all. Everybody else gets a `404` |
| `.instructions(text)` | What it tells agents it is for |

It answers at `/api/mcp/support`, and from the terminal with `laravel mcp:serve --endpoint support`. What a tool `.requires` still holds inside an endpoint.

## Serving

### Standard input and output

`laravel mcp:serve` is what a client on your machine starts. It reads one JSON-RPC message per line and writes one answer per line. Nothing else may write to standard output while it runs: keep your logs on `stderr`, which is the default, or in files.

`mcp:install` writes this to `.mcp.json`:

```json
{
  "mcpServers": {
    "app": { "command": "cargo", "args": ["run", "--quiet", "--", "mcp:serve"] }
  }
}
```

In production, point the command at your built binary instead.

Requests are worked on side by side, so a long tool doesn't hold up a short one, and a client can cancel a request while it runs.

### HTTP

With a token set, `POST /api/mcp` serves the same tools, prompts, and resources to clients that present one:

```sh
claude mcp add --transport http shop https://shop.example.com/api/mcp --header "Authorization: Bearer $MCP_TOKEN"
```

Without a token there is no endpoint.

One request is one JSON-RPC message, and one answer, shown here on several lines:

```sh
curl https://shop.example.com/api/mcp \
  -H "Authorization: Bearer $MCP_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"orders_count","arguments":{"day":"2026-12-02"}}}'
```

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "result": {
    "content": [{ "type": "text", "text": "{\n  \"day\": \"2026-12-02\",\n  \"orders\": 12\n}" }],
    "isError": false,
    "structuredContent": { "day": "2026-12-02", "orders": 12 }
  }
}
```

Who gets in, and what the others see:

| Request | Answer |
| --- | --- |
| No token, or one nobody knows | `404`, and a line in the log (target `mcp`). Nothing tells that there is a server |
| From an address outside `MCP_ALLOW` | `404` |
| From a web page of another site (an `Origin` that isn't the application's own or in `MCP_ORIGINS`) | `403` |
| `GET` or `DELETE` | `405`: the server has neither a stream of its own nor sessions |

So:

- Serve the endpoint over HTTPS only, and treat tokens like passwords.
- Give each client a token of its own in `MCP_TOKENS`, with only the abilities it needs. Keep `MCP_TOKEN`, which may do everything, for yourself.
- Limit the endpoint to the addresses that need it with `MCP_ALLOW`, such as your office or VPN. Behind a proxy, configure the framework's trusted proxies, or every request seems to come from the proxy.
- Leave `MCP_ALLOW_WRITES` off unless an agent has to change something.
- If only you, on your machine, talk to the application, set no token at all: `mcp:serve` needs no network.

A request is answered with one JSON object. When the client asked for progress, or listens for changes, the answer is a stream of events (`text/event-stream`), which ends with the answer.

To serve the protocol from a route of your own, hand the message to a server, with who is calling:

```rust
use laravel::prelude::*;
use mcp::{Caller, Exchange, Server};
use serde_json::Value;

use crate::models::User;

pub async fn handle(user: Authenticated<User>, Json(message): Json<Value>) -> Response {
    let server = Server::new("Shop", false).instructions("Ask for one day at a time.");
    let caller = Caller::new(user.id.to_string()).allow(["orders.read"]);

    match server.answer_for(message, &Exchange::from(caller)).await {
        Some(answer) => Response::new(answer.to_string()).with_header("content-type", "application/json"),
        None => Response::new("").with_status(202),
    }
}
```

### OAuth

Clients such as Claude.ai connect to a server without a token you copied: they find out where to get one, send the person there to sign in, and come back with an access token. The server's part in that is to say where, and to check the token:

```ini
MCP_AUTHORIZATION_SERVERS=https://auth.example.com
MCP_SCOPES="orders.read orders.refund"
```

```rust
mcp::authenticate_with(|token| async move {
    let claims = verify_access_token(&token).await?;

    Some(Caller::new(claims.subject).allow(claims.scopes))
});
```

With `MCP_AUTHORIZATION_SERVERS` set:

- A request without a known token gets a `401` with a `WWW-Authenticate` header that points at the server's metadata.
- The metadata (RFC 9728) is served at `/.well-known/oauth-protected-resource/api/mcp` and at `/.well-known/oauth-protected-resource`. It names the authorization servers and the scopes.
- A token that is known but lacks what an endpoint `.requires` gets a `403` that names the scope.

Checking the token is your function's job, and so is the part that makes this safe: the signature, the expiry, and that the token was **issued for this server** (its audience). A token that was issued for another service must not be let in.

This package is not an authorization server, and it ships no JWT library. Use the one your identity provider gives you.

### Protocol revisions

The protocol changed its shape in revision 2026-07-28: a client no longer introduces itself once, but says in every request which revision it speaks. The server answers both generations on the same endpoint, and tells them apart by the request:

| | Up to 2025-11-25 | Since 2026-07-28 |
| --- | --- | --- |
| Start | `initialize` | None: every request carries its revision |
| What the server is | The answer to `initialize` | `server/discover` |
| Lists | Page by page | Page by page, and they say how long clients may keep them |
| Progress, cancellation | Yes | Yes |
| Asking the user | No | Yes |
| Listening for changes | No | Yes |
| Batches of messages | Yes, up to 20 | No |

Revisions 2026-07-28, 2025-11-25, 2025-06-18, 2025-03-26, and 2024-11-05 are spoken. A client that names another is told which exist.

## Limits that protect the server

| | |
| --- | --- |
| Time | A tool, prompt, or resource gets `MCP_TIMEOUT_SECONDS` (60). After that it is stopped, and the agent is told. |
| Size | An answer holds `MCP_LARGEST_ANSWER` bytes at most (1 MiB). A larger one is replaced by a message that tells the agent to filter or page, instead of filling its context. |
| Calls | A tool's `.limit`, and `MCP_CALLS_PER_MINUTE` over all tools, hold for each caller. |
| Lists | A list is sent in pages of `MCP_PAGE_SIZE` (100). |
| Panics | A handler that panics fails its own call. The agent gets a plain message, the log gets the details, and the server keeps answering. |
| Batches | One request of an earlier revision holds 20 messages at most. |
| Log | Every tool call is logged with target `mcp`: the tool, the caller, whether it writes, whether it failed, and how long it took. Arguments aren't logged, since they may hold personal data. |

## Configuration

| Variable | Default | |
| --- | --- | --- |
| `MCP_TOKEN` | | A bearer token whose owner may do everything, at least 32 characters. |
| `MCP_TOKENS` | | More tokens with names and abilities: `name=token:ability ability, ..`. |
| `MCP_HTTP` | On with a token or an authorization server | Whether there is an HTTP endpoint. Turn it on when only `mcp::authenticate_with` knows the tokens. |
| `MCP_ALLOW` | | The addresses and networks that may use the HTTP endpoint. Unset, the token alone decides. |
| `MCP_ORIGINS` | | The origins of web pages that may call the endpoint from a browser, such as `https://claude.ai`. |
| `MCP_PATH` | `/mcp` | The endpoint's path under the API prefix. |
| `MCP_ALLOW_WRITES` | `false` | Whether tools that write are offered. |
| `MCP_INSTRUCTIONS` | | What the server is for and how to use it, in a few sentences. |
| `MCP_TIMEOUT_SECONDS` | `60` | How long a tool, prompt, or resource may take. |
| `MCP_LARGEST_ANSWER` | `1048576` | How many bytes one answer may hold. |
| `MCP_PAGE_SIZE` | `100` | How many tools, prompts, or resources one page of a list holds. |
| `MCP_CALLS_PER_MINUTE` | `0` | How many tools one caller may call a minute. `0` sets no limit. |
| `MCP_AUTHORIZATION_SERVERS` | | The OAuth authorization servers whose tokens the endpoint takes. |
| `MCP_SCOPES` | | The scopes clients can ask the authorization server for. |

## Commands

| Command | |
| --- | --- |
| `mcp:install` | Writes the skills and adds the server for Claude Code, and for Cursor and VS Code if the application has their directory |
| `mcp:serve` | Serves over standard input and output. `--endpoint name` serves [one endpoint](#more-than-one-server) |
| `mcp:tools` | Lists the tools, prompts, and resources, and whether they are offered |
| `mcp:inspector` | Opens the [MCP Inspector](https://modelcontextprotocol.io/docs/tools/inspector) on the application, to try everything by hand. Needs Node.js, and downloads the inspector with `npx` |

`mcp:tools` says for each tool whether agents are offered it:

| Offered | |
| --- | --- |
| `reads` | Offered. It changes nothing |
| `writes` | Offered. It changes something, and `MCP_ALLOW_WRITES` is on |
| `writes, off (MCP_ALLOW_WRITES)` | Not offered until `MCP_ALLOW_WRITES=true` |
| `off (its own condition)` | Not offered while its `.when` condition doesn't hold |

It doesn't know who calls, so a tool that `.requires` an ability is listed as offered.

## Testing

`mcp::testing` calls tools, prompts, and resources the way an agent would, without a client or a token:

```rust
use laravel::testing::prelude::*;

#[laravel::test]
async fn orders_are_counted(_app: Application) {
    let answer = mcp::testing::tool("orders_count", json!({ "day": "2026-12-03" })).await;

    answer.assert_ok().assert_see("12");
    assert_eq!(answer.structured()["orders"], 12);
}

#[laravel::test]
async fn a_day_is_required(_app: Application) {
    mcp::testing::tool("orders_count", json!({}))
        .await
        .assert_has_errors()
        .assert_see("The argument `day` is required.");
}
```

| | |
| --- | --- |
| `testing::tool(name, arguments)` | Calls a tool. Tools that write can be called too |
| `testing::prompt(name, arguments)` | Gets a prompt |
| `testing::resource(uri)` | Reads a resource |
| `.assert_ok()`, `.assert_has_errors()` | Whether it worked |
| `.assert_see(text)`, `.assert_dont_see(text)` | What the answer's text holds |
| `.text()`, `.structured()`, `.result()` | The text, the structured data, the whole result |

The application has to be created first, so that its providers have registered what you call: take `app` in the test, even if you don't use it.

To test as somebody, and with a user who answers questions, use a client:

```rust
use laravel::testing::prelude::*;
use mcp::Caller;

#[laravel::test]
async fn only_finance_refunds(_app: Application) {
    let support = mcp::testing::client().acting_as(Caller::new("support").allow(["orders.read"]));
    let finance = mcp::testing::client().acting_as(Caller::new("finance").allow(["orders.*"]));

    assert!(!support.tools().await.contains(&"orders_refund".to_owned()));
    support.tool("orders_refund", json!({ "order": 7 })).await.assert_has_errors();
    finance.tool("orders_refund", json!({ "order": 7 })).await.assert_ok();
}

#[laravel::test]
async fn deleting_asks_first(_app: Application) {
    let unsure = mcp::testing::client().declining("confirm");
    unsure.tool("orders_delete", json!({ "day": "2026-12-03" })).await.assert_see("Nothing was deleted.");

    let sure = mcp::testing::client().answering("confirm", json!({ "sure": true }));
    sure.tool("orders_delete", json!({ "day": "2026-12-03" })).await.assert_see("are deleted");
}
```

| | |
| --- | --- |
| `testing::client()` | A client that may do everything |
| `.acting_as(caller)` | Makes it somebody |
| `.answering(key, fields)`, `.declining(key)` | What its user does with a question. The client goes back and forth as a real one does |
| `.of(server)` | Asks another server, such as an endpoint's |
| `.tool`, `.prompt`, `.resource` | As above |
| `.tools()` | The names of the tools it is offered, over all pages |
| `.complete(prompt, argument, typed)` | What is suggested for an argument |
| `.request(method, params)` | Any request of the protocol |
| `.question(key)`, `.error()` on an answer | The form a tool asked with; the protocol's error |

A tool whose answer doesn't fit its `.output` schema fails `assert_ok`, so a schema that drifted from the code is found by the tool's own test.

## Skills for packages

A package can ship instructions for coding agents, and `mcp:install` writes them into the application:

```rust
mcp::skill("orders", include_str!("../skills/orders/SKILL.md"));
```

Call it in the package's service provider. A skill is a Markdown file that starts with its name and with when to use it:

```markdown
---
name: orders
description: Works with the orders of the shop. Use when counting, refunding, or exporting orders.
---

# Orders

Count orders with `orders::count(day)`, never with SQL of your own.
```

`laravel mcp:install` writes it to `.agents/skills/orders/SKILL.md` in the application, where coding agents look for skills. Run it again after a package was updated: the file is written anew. The name becomes a directory, so it holds letters, digits, `-`, and `_`; a skill with another name is skipped, and the command says so.

## Coming from Laravel MCP for PHP

| Laravel MCP | Here |
| --- | --- |
| A `Tool` class with `handle` | `Tool::new(..).handle(..)`, registered with `mcp::register` |
| `schema()` with `$schema->string()` | `.text`, `.integer`, `.choice`, `.flag`, `.argument` |
| `$request->validate([..])` | Types and choices are checked for you; `handle_with` reads the arguments into your type |
| `outputSchema()` | `.output(schema)` |
| `#[Title]`, `#[IsReadOnly]`, `#[IsDestructive]`, `#[IsIdempotent]`, `#[IsOpenWorld]` | `.title`, `.writes`, `.destructive`, `.only_adds`, `.idempotent`, `.closed_world` |
| `shouldRegister()` | `.when(condition)` |
| `Response::text`, `error`, `image`, `audio`, `structured`, several responses | `Reply::text`, `error`, `image`, `audio`, `structured`, `.and` |
| `withMeta`, `$meta` | `.with_meta` on a reply, `.meta` on a tool, prompt, or resource |
| `Prompt` with `arguments()`, `asAssistant()` | `Prompt::new(..).argument(..)`, `Message::assistant` |
| `Resource`, `#[Uri]`, `#[MimeType]`, `HasUriTemplate` | `Resource::new(..).uri(..).mime_type(..)`, with `{placeholders}` for a template |
| `#[Audience]`, `#[Priority]`, `#[LastModified]` | `.for_the_user`, `.for_the_assistant`, `.priority`, `.last_modified` |
| `#[Instructions]` | `MCP_INSTRUCTIONS`, or `Server::instructions` |
| `Mcp::local`, `Mcp::web` | `mcp:serve`, and `POST /api/mcp` with a token; more servers with `mcp::endpoint` |
| `$request->user()`, `->can(..)` in a tool | `mcp::caller()`, `.requires(ability)` |
| `$response->notification('progress', ..)`, streaming | `mcp::progress(..)` |
| Completions | `.complete(argument, ..)` on a prompt or a resource |
| Sanctum and Passport guards | `MCP_TOKENS`, `mcp::authenticate_with`, and `MCP_AUTHORIZATION_SERVERS` |
| `mcp:inspector` | `mcp:inspector` |
| `Server::tool(..)->assertOk()->assertSee(..)` | `mcp::testing::tool(..).await.assert_ok().assert_see(..)` |

What Laravel MCP has and this package doesn't:

- **An authorization server.** Laravel has Passport; here the application brings its own, and this package does the resource server's part: see [OAuth](#oauth).
- **Streaming a tool's answer piece by piece.** A tool reports progress and then answers once.

Sampling (asking the client's model to write something) isn't supported; the protocol's newest revision deprecates it.

## Troubleshooting

| What you see | Why |
| --- | --- |
| The client can't connect over standard input and output | Something else writes to standard output. Keep logs on `stderr` or in files |
| A tool isn't listed | It writes and `MCP_ALLOW_WRITES` is off, its `.when` condition doesn't hold, or its name isn't a plain one. `laravel mcp:tools` says which |
| `POST /api/mcp` answers `404` | `MCP_TOKEN` is unset or shorter than 32 characters, the token is wrong, or the address isn't in `MCP_ALLOW` |
| "It took longer than 60 seconds and was stopped." | Raise `MCP_TIMEOUT_SECONDS`, or let the tool answer with less |
| "The answer is larger than … bytes" | Give the tool a filter or a page argument, or raise `MCP_LARGEST_ANSWER` |
| A new tool doesn't show up in a client that is already connected | The client still talks to the server process it started before the change. Reconnect the server: in Claude Code with `/mcp`, or by starting a new session |
| A tool isn't there for one token, but for another | It `.requires` an ability the token lacks. `MCP_TOKENS` says what each token may do |
| `POST /api/mcp` answers `403` | The request names an `Origin` that isn't the application's own. List it in `MCP_ORIGINS` if it is a page of yours |
| `POST /api/mcp` answers `400` with "Header mismatch" | A client of revision 2026-07-28 has to repeat the revision, the method, and the tool's name in the `MCP-Protocol-Version`, `Mcp-Method`, and `Mcp-Name` headers. A proxy that drops them causes this |
| "The tool answered with something else than it promised" | The tool's answer doesn't fit its `.output` schema. The log says where |
| "The answers don't belong to this call, or came too late" | The answer to a question came after 15 minutes, or with other arguments than the question was asked for. Call the tool again |
| "This was called too often" | The tool's `.limit`, or `MCP_CALLS_PER_MINUTE` |

## License

MIT. See [LICENSE.md](LICENSE.md).
