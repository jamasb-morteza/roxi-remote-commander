---
name: mcp
description: Gives AI agents tools, prompts, and resources that run inside a Laravel for Rust application, with the mcp-for-laravel-rust package (the `mcp` crate). Use when the user asks to "add an MCP tool", "let Claude query the orders", "expose this to an agent", "make an MCP server", or "add a slash command or prompt for agents"; when registering, changing, or testing a tool, prompt, or resource; when deciding who may call what (`MCP_TOKEN`, `MCP_TOKENS`, `.requires`, `MCP_ALLOW_WRITES`); when a tool isn't listed or `/api/mcp` answers 404; or when connecting Claude Code, Cursor, or VS Code to the application with `mcp:install`.
---

# MCP for Laravel Rust

The `mcp` crate serves the Model Context Protocol from inside the application, so a handler uses the application's database, configuration, and services.

Use it when an agent has to ask the running application something, or do something in it: count orders, look a customer up, refund. When a program calls, not a model, write an ordinary route. When a coding agent only needs to know how to work with a package, ship a skill with `mcp::skill(name, include_str!("../skills/<name>/SKILL.md"))`. A tool is stopped after a minute: for longer work, dispatch a job from the tool and answer with where to look.

| Register | With | For |
| --- | --- | --- |
| `Tool` | `mcp::register(tool)` | Something an agent calls |
| `Prompt` | `mcp::prompt(prompt)` | An instruction a person picks. Claude Code shows it as the slash command `/mcp__app__<name>` |
| `Resource` | `mcp::resource(resource)` | Something an agent reads as context |

Register in a service provider's `register`. `mcp::McpServiceProvider` must be added in `src/app.rs`. The same name registered twice replaces the first. This package registers no tools of its own.

## A tool

```rust
use laravel::db;
use laravel::prelude::*;
use laravel::time::Timestamp;
use mcp::Tool;
use serde_json::json;

mcp::register(
    Tool::new("orders_count", "How many orders were placed on a day. Use it for questions about order volume.")
        .text("day", "The day, as YYYY-MM-DD.")
        .closed_world()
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

The agent gets `{ "day": "2026-12-01", "orders": 12 }` as structured data and as text.

- **Name:** `thing_action`, in snake case. Only letters, digits, `_`, `-`, `.`; a tool with another name isn't registered, and the log says so.
- **Description:** an agent decides by it. Say what the tool answers and when to use it.
- **Arguments:** `text`, `number`, `integer`, `choice(name, description, &["a", "b"])`, each with an `optional_` form; `flag` (optional yes or no); `argument(name, schema, required)` for any JSON Schema. Use `integer` for IDs and limits, not `number`. Required arguments, types, and choices are checked before the handler runs.
- **Handler:** `handle(|arguments| ..)` gets a `serde_json::Value`; `handle_with(|refund: Refund| ..)` reads the arguments into a type of yours that derives `Deserialize`. Both return `Result<_, String>`, and the `Err` text goes to the agent: write it for the agent, such as `There is no order 8.`
- **Answer:** `Ok` of a `json!({ .. })` object, a `String` or `&str`, or a `mcp::Reply`: `Reply::text("Week 49").and(Reply::image(&png, "image/png")).with_structured(json!({ "orders": 310 }))`.
- **Hints:** `.title("Count orders")`, `.idempotent()`, `.closed_world()` (reaches nothing outside the application), `.when(|| condition)` to offer it only sometimes.

## Tools that change something

```rust
use mcp::{Answer, Form, Reply, Tool};

mcp::register(
    Tool::new("orders_refund", "Refunds an order.")
        .integer("order", "The order's ID.")
        .destructive()
        .requires("orders.refund")
        .handle(|arguments| async move {
            let order = arguments["order"].as_u64().unwrap_or_default();
            match mcp::answer("confirm") {
                None => Ok(Reply::ask("confirm", Form::new(format!("Refund order {order}?")).flag("sure", "Yes, refund it"))),
                Some(Answer::Accepted(form)) if form["sure"] == true => {
                    refund_order(order).await.map_err(|error| error.to_string())?;
                    Ok(Reply::text(format!("Order {order} is refunded.")))
                }
                Some(_) => Ok(Reply::text("Nothing was refunded.")),
            }
        }),
);
```

- Mark every tool that changes something: `.writes()`, `.destructive()` when it can't be taken back, `.only_adds()` when it only adds. Such tools exist for agents only with `MCP_ALLOW_WRITES=true`. Don't set that variable for the user unasked.
- `.requires("ability")` hides the tool from callers without the ability. Give it to every tool that writes or shows what not everybody may see. Prompts and resources take it too. `.limit(10, Duration::from_secs(60))` bounds how often one caller may call.
- In a handler, `mcp::caller()` is who calls: `caller.name()` for logs, `caller.can("orders.refund")` for finer checks.
- `Reply::ask` puts a question to the person at the client. The handler runs from its start again when the answer comes: change nothing before `mcp::answer` is `Some`. Never ask for a password or a token in a form.

## Prompts and resources

```rust
use mcp::{Message, Prompt, Resource};

mcp::prompt(
    Prompt::new("orders_review", "Reviews the orders of a day for anything unusual.")
        .argument("day", "The day, as YYYY-MM-DD.")
        .handle(|arguments| async move {
            let day = arguments["day"].as_str().unwrap_or_default();
            Ok(vec![Message::user(format!("Call orders_count for {day} and tell me what stands out."))])
        }),
);

mcp::resource(
    Resource::new("order", "One order, with its lines.")
        .uri("shop://orders/{id}")
        .mime_type("application/json")
        .handle(|asked| async move {
            let id: u64 = asked["id"].as_str().and_then(|id| id.parse().ok()).ok_or("An order's ID is a number.")?;
            order_as_json(id).await.map_err(|error| error.to_string())
        }),
);
```

- A prompt's arguments are texts: `argument` is required, `optional_argument` isn't. `.complete("day", |typed, known| async move { .. })` suggests values and returns a `Vec<String>`.
- Without `.uri`, a resource's address is `app://resources/<name>`. With `{placeholders}` it is a template; the handler gets their values as texts, and the address as `uri`. An agent chooses those values: parse them, and never build a file path from one.
- A resource answers with text, or with `Vec<u8>` for binary content. Set `.mime_type` to match.

## Mistakes to avoid

| Mistake | Instead |
| --- | --- |
| Returning a `laravel::Error` with `?` | The error type is `String`: `.map_err(|error| error.to_string())?` |
| A writing tool without `.writes()` | Agents can call it while writes are off. Always mark it |
| Asserting that a tool is missing because writes are off, in a test | `mcp::testing` allows writes. Test `.requires` with a caller instead |
| `.output(schema)` with a text answer, or a schema that drifted | The call fails. Answer with a JSON object that fits, and test the tool |
| A tool that lists everything | An answer over 1 MiB (`MCP_LARGEST_ANSWER`) is replaced by a hint. Give it a filter and an `optional_integer("limit", ..)` |
| `println!` in the application | `mcp:serve` talks over standard output. Log with `tracing`, which goes to `stderr` |
| Expecting a new tool in a client that is already connected | The client talks to the server process it started earlier. Reconnect the server, in Claude Code with `/mcp` |

## More

- **Progress:** `mcp::progress(done, Some(total), "Importing orders")` in a loop; `done` has to grow.
- **Stopping:** a handler stops at its next `.await` when the client gives up or after `MCP_TIMEOUT_SECONDS` (60). Check `mcp::is_cancelled()` only in long work without an `.await`. Make several changes in one transaction.
- **A server for a team:** `mcp::endpoint(Endpoint::new("support").only(["orders_*", "customers_find"]).requires("support"))` answers at `/api/mcp/support`.
- **Your users' tokens:** `mcp::authenticate_with(|token| async move { .. })` returns `Some(Caller::new(name).allow(abilities))`, or `None`.

The README has a section for each, and for OAuth, output schemas ("Answers that keep their promise"), telling clients what changed, and every `MCP_*` variable.

## Serving and commands

`laravel mcp:serve` serves over standard input and output, where the caller may do everything; `--endpoint support` serves one endpoint. With a token set, `POST /api/mcp` serves the same over HTTP to clients that send it as a bearer token. Without one there is no endpoint, and a wrong token gets a `404` (a `401` when `MCP_AUTHORIZATION_SERVERS` is set).

| Variable | Default | |
| --- | --- | --- |
| `MCP_TOKEN` | | The token that may do everything over HTTP. Under 32 characters it opens nothing. Tokens live in `.env`, never in `.mcp.json` or code |
| `MCP_TOKENS` | | More tokens: `support=<token>:orders.read customers.*, ci=<token>:reports.export` |
| `MCP_ALLOW_WRITES` | `false` | Whether tools that write are offered |

Commands: `laravel mcp:install` writes the packages' skills to `.agents/skills` and adds the server `app` to `.mcp.json` (and for Cursor and VS Code if their directory exists). `laravel mcp:tools` lists tools, prompts, and resources, and says why a tool isn't offered: run it first when a tool is missing. `laravel mcp:inspector` opens the MCP Inspector on the application, and needs Node.js.

## Testing

```rust
use laravel::testing::prelude::*;
use mcp::Caller;

#[laravel::test]
async fn orders_are_counted(_app: Application) {
    let answer = mcp::testing::tool("orders_count", json!({ "day": "2026-12-03" })).await;
    assert_eq!(answer.assert_ok().structured()["orders"], 12);
    mcp::testing::tool("orders_count", json!({})).await.assert_has_errors().assert_see("The argument `day` is required.");
}

#[laravel::test]
async fn only_finance_refunds(_app: Application) {
    let support = mcp::testing::client().acting_as(Caller::new("support").allow(["orders.read"]));
    let finance = mcp::testing::client().acting_as(Caller::new("finance").allow(["orders.*"])).answering("confirm", json!({ "sure": true }));

    assert!(!support.tools().await.contains(&"orders_refund".to_owned()));
    support.tool("orders_refund", json!({ "order": 7 })).await.assert_has_errors();
    finance.tool("orders_refund", json!({ "order": 7 })).await.assert_see("Order 7 is refunded.");
}
```

- Take `app` in the test, even unused: the providers must have registered what you call. `laravel::testing::prelude` brings `json!`.
- `mcp::testing::tool`, `prompt(name, arguments)`, and `resource(uri)` call as somebody who may do everything, with writes allowed. `mcp::testing::client()` can be somebody (`.acting_as`), and its user can answer a question (`.answering(key, fields)`, `.declining(key)`). An answer has `assert_ok`, `assert_has_errors`, `assert_see`, `assert_dont_see`, `text()`, and `structured()`.
- Test every `.requires` from both sides: a caller who has the ability, and one who doesn't.
