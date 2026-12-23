use laravel::config::Section;
use laravel::console::{Console, command};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use crate::config::McpConfig;
use crate::server::{Exchange, Server};

/// Serve the application's tools, prompts, and resources to an AI agent over standard input and output
#[command("mcp:serve")]
pub async fn serve(
    /// Serve an endpoint that was added with `mcp::endpoint`, instead of everything.
    #[arg(long, value_name = "NAME")]
    endpoint: Option<String>,
    config: Section<McpConfig>,
) -> laravel::Result<()> {
    let Some(endpoint) = crate::endpoint::named(endpoint.as_deref()) else {
        let names: Vec<String> = crate::endpoints()
            .iter()
            .map(|endpoint| endpoint.name().to_owned())
            .collect();
        return Err(std::io::Error::other(format!(
            "There is no such endpoint. There are: {}.",
            if names.is_empty() {
                "none".to_owned()
            } else {
                names.join(", ")
            }
        ))
        .into());
    };
    let server = endpoint.server(&config);

    converse(
        server,
        BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
    )
    .await
}

/// Answers the lines of a client until it has no more to say. Each request is worked on by
/// itself, so that a long one doesn't hold up the others, and so that it can be cancelled.
pub(crate) async fn converse<I, O>(server: Server, input: I, mut output: O) -> laravel::Result<()>
where
    I: tokio::io::AsyncBufRead + Unpin,
    O: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (lines_out, mut written) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        while let Some(line) = written.recv().await {
            let line = format!("{line}\n");
            if output.write_all(line.as_bytes()).await.is_err() || output.flush().await.is_err() {
                break;
            }
        }
    });

    // The requests that are being worked on, by their ID, so that the client can cancel them.
    let running: Arc<Mutex<HashMap<String, Exchange>>> = Arc::default();
    let context = laravel::context::Context::current();
    let mut requests = tokio::task::JoinSet::new();
    let mut listeners = Vec::new();
    let mut lines = input.lines();

    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            let unreadable = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "The message isn't JSON." } });
            let _ = lines_out.send(unreadable.to_string());
            continue;
        };
        if message["method"] == "notifications/cancelled" {
            let cancelled = running
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&message["params"]["requestId"].to_string());
            if let Some(exchange) = cancelled {
                exchange.cancel();
            }
            continue;
        }

        let (exchange, mut notifications) = Exchange::trusted().streaming();
        if message["method"] == "subscriptions/listen" {
            listeners.push(exchange.clone());
        }
        let id = message
            .get("id")
            .filter(|id| !id.is_null())
            .map(Value::to_string);
        if let Some(id) = &id {
            running
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(id.clone(), exchange.clone());
        }

        let (server, lines_out, running) =
            (server.clone(), lines_out.clone(), Arc::clone(&running));
        let work = async move {
            let answering = server.answer_for(message, &exchange);
            tokio::pin!(answering);
            let answer = loop {
                tokio::select! {
                    answer = &mut answering => break answer,
                    Some(notification) = notifications.recv() => {
                        let _ = lines_out.send(notification.to_string());
                    }
                }
            };
            // What was said just before the answer still comes before it.
            while let Ok(notification) = notifications.try_recv() {
                let _ = lines_out.send(notification.to_string());
            }
            if let Some(id) = id {
                running
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .remove(&id);
            }
            if let Some(answer) = answer {
                let _ = lines_out.send(answer.to_string());
            }
        };
        match context.clone() {
            Some(context) => requests.spawn(context.scope(work)),
            None => requests.spawn(work),
        };
    }

    // The client has no more to say. What it asked is still answered, as when a file of
    // requests is piped in; only those that listen for changes would wait forever.
    for listener in listeners {
        listener.cancel();
    }
    while requests.join_next().await.is_some() {}
    drop(lines_out);
    let _ = writer.await;

    Ok(())
}

/// List the tools, prompts, and resources AI agents are offered
#[command("mcp:tools")]
pub async fn tools(config: Section<McpConfig>, console: &mut Console) {
    let tools = crate::tools();
    let prompts = crate::prompts();
    let resources = crate::resources();
    if tools.is_empty() && prompts.is_empty() && resources.is_empty() {
        console.warn("No tools, prompts, or resources are registered.");
        return;
    }

    if !tools.is_empty() {
        let rows: Vec<[String; 2]> = tools
            .iter()
            .map(|tool| {
                let offered = match (
                    tool.is_offered(),
                    tool.changes_something(),
                    config.allow_writes,
                ) {
                    (false, _, _) => "off (its own condition)",
                    (true, false, _) => "reads",
                    (true, true, true) => "writes",
                    (true, true, false) => "writes, off (MCP_ALLOW_WRITES)",
                };
                [tool.name().to_owned(), offered.to_owned()]
            })
            .collect();
        console.table(["Tool", "Offered"], rows);
    }

    if !prompts.is_empty() {
        let rows: Vec<[String; 2]> = prompts
            .iter()
            .map(|prompt| [prompt.name().to_owned(), offered(prompt.is_offered())])
            .collect();
        console.table(["Prompt", "Offered"], rows);
    }

    if !resources.is_empty() {
        let rows: Vec<[String; 3]> = resources
            .iter()
            .map(|resource| {
                [
                    resource.name().to_owned(),
                    resource.address().to_owned(),
                    offered(resource.is_offered()),
                ]
            })
            .collect();
        console.table(["Resource", "Address", "Offered"], rows);
    }
}

fn offered(is_offered: bool) -> String {
    if is_offered {
        "yes"
    } else {
        "off (its own condition)"
    }
    .to_owned()
}

/// Open the MCP Inspector on the application's server, to try its tools by hand
#[command("mcp:inspector")]
pub async fn inspector(console: &mut Console) -> laravel::Result<()> {
    let application = std::env::current_exe()?;
    console.line("Starting the MCP Inspector with npx. It serves this application over standard input and output:");
    console.line(format!("  {} mcp:serve", application.display()));

    let status = tokio::process::Command::new("npx")
        .arg("--yes")
        .arg("@modelcontextprotocol/inspector")
        .arg(&application)
        .arg("mcp:serve")
        .status()
        .await
        .map_err(|error| {
            std::io::Error::other(format!(
                "npx couldn't be started, is Node.js installed? {error}"
            ))
        })?;
    if !status.success() {
        return Err(std::io::Error::other("The MCP Inspector stopped with an error.").into());
    }

    Ok(())
}

/// Set the application up for AI agents: the skills of its packages, and the server for Claude Code, Cursor, and VS Code
#[command("mcp:install")]
pub async fn install(console: &mut Console) -> laravel::Result<()> {
    let base = laravel::config::config().app.base_path.clone();

    for (name, contents) in crate::skills() {
        // A skill's name becomes a directory, so it has to be a plain name.
        if name.is_empty()
            || !name.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
            })
        {
            console.warn(format!(
                "The skill `{name}` was skipped: its name isn't a plain one."
            ));
            continue;
        }
        let directory = base.join(".agents/skills").join(&name);
        tokio::fs::create_dir_all(&directory).await?;
        tokio::fs::write(directory.join("SKILL.md"), contents).await?;
        console.line(format!("Skill written: .agents/skills/{name}/SKILL.md"));
    }

    let server =
        serde_json::json!({ "command": "cargo", "args": ["run", "--quiet", "--", "mcp:serve"] });
    add_server(&base, ".mcp.json", "mcpServers", server.clone(), console).await?;
    // Other editors are set up when the application already has their directory.
    if base.join(".cursor").is_dir() {
        add_server(
            &base,
            ".cursor/mcp.json",
            "mcpServers",
            server.clone(),
            console,
        )
        .await?;
    }
    if base.join(".vscode").is_dir() {
        let mut server = server;
        server["type"] = serde_json::json!("stdio");
        add_server(&base, ".vscode/mcp.json", "servers", server, console).await?;
    }

    console.success("Open the application in Claude Code and allow the server. Its tools are listed by `mcp:tools`.");

    Ok(())
}

/// Adds the server to a client's settings file, and keeps what is there.
async fn add_server(
    base: &std::path::Path,
    file: &str,
    key: &str,
    server: serde_json::Value,
    console: &mut Console,
) -> laravel::Result<()> {
    let path = base.join(file);
    let mut settings: serde_json::Value = match tokio::fs::read(&path).await {
        Ok(existing) => serde_json::from_slice(&existing).map_err(|error| {
            std::io::Error::other(format!(
                "{file} isn't valid JSON, and was left alone: {error}"
            ))
        })?,
        Err(_) => serde_json::json!({}),
    };
    if !settings.is_object() {
        return Err(std::io::Error::other(format!(
            "{file} isn't a JSON object, and was left alone."
        ))
        .into());
    }
    if !settings[key].is_object() {
        settings[key] = serde_json::json!({});
    }
    settings[key][SERVER] = server;
    tokio::fs::write(
        &path,
        serde_json::to_string_pretty(&settings).unwrap_or_default() + "\n",
    )
    .await?;
    console.line(format!("Server `{SERVER}` written: {file}"));

    Ok(())
}

/// The name agents know the application's server by.
const SERVER: &str = "app";

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::{Value, json};
    use tokio::io::AsyncReadExt;

    use super::converse;
    use crate::{Server, Tool};

    const META: &str = r#""_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}"#;

    /// What the server writes for the lines a client sends, line by line.
    async fn conversation(lines: &[String]) -> Vec<Value> {
        crate::register(
            Tool::new("stdio_import", "Reports how far it is.").handle(|_| async {
                crate::progress(1.0, Some(2.0), "Half");
                crate::progress(2.0, Some(2.0), "Done");
                Ok(json!("imported"))
            }),
        );
        crate::register(
            Tool::new("stdio_forever", "Never finishes by itself.").handle(|_| async {
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(json!("finished"))
            }),
        );

        let input = lines.join("\n").into_bytes();
        let (output, mut written) = tokio::io::duplex(64 * 1024);
        let server = Server::new("Shop", true).only(["stdio_*"]);
        converse(server, &input[..], output).await.unwrap();

        let mut text = String::new();
        written.read_to_string(&mut text).await.unwrap();
        text.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn every_request_of_a_piped_conversation_is_answered() {
        let said = conversation(&[
            format!(r#"{{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{{{META}}}}}"#),
            String::new(),
            "this isn't JSON".to_owned(),
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.to_owned(),
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#.to_owned(),
        ])
        .await;

        assert_eq!(said.len(), 3);
        let by_id = |id: Value| said.iter().find(|line| line["id"] == id).unwrap();
        assert_eq!(
            by_id(json!(1))["result"]["supportedVersions"][0],
            "2026-07-28"
        );
        assert_eq!(
            by_id(json!(2))["result"]["tools"].as_array().unwrap().len(),
            2
        );
        assert_eq!(by_id(Value::Null)["error"]["code"], -32700);
    }

    #[tokio::test]
    async fn progress_is_written_before_the_answer() {
        let said = conversation(&[
            r#"{"jsonrpc":"2.0","id":"a","method":"tools/call","params":{"name":"stdio_import","_meta":{"progressToken":7}}}"#
                .to_owned(),
        ])
        .await;

        let methods: Vec<&str> = said
            .iter()
            .map(|line| line["method"].as_str().unwrap_or("answer"))
            .collect();
        assert_eq!(
            methods,
            ["notifications/progress", "notifications/progress", "answer"]
        );
        assert_eq!(
            said[0]["params"],
            json!({ "progressToken": 7, "progress": 1.0, "total": 2.0, "message": "Half" })
        );
        assert_eq!(said[2]["result"]["content"][0]["text"], "imported");
    }

    #[tokio::test]
    async fn a_cancelled_request_is_stopped_and_not_answered() {
        let started = std::time::Instant::now();
        let said = conversation(&[
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"stdio_forever"}}"#.to_owned(),
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":5,"reason":"The user gave up"}}"#.to_owned(),
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"unknown"}}"#.to_owned(),
            r#"{"jsonrpc":"2.0","id":6,"method":"ping"}"#.to_owned(),
        ])
        .await;

        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0]["id"], 6);
    }

    #[tokio::test]
    async fn a_listener_ends_when_the_client_has_no_more_to_say() {
        let said = conversation(&[format!(
            r#"{{"jsonrpc":"2.0","id":9,"method":"subscriptions/listen","params":{{{META},"notifications":{{"toolsListChanged":true}}}}}}"#
        )])
        .await;

        assert_eq!(
            said[0]["method"],
            "notifications/subscriptions/acknowledged"
        );
        assert_eq!(
            said[0]["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"],
            9
        );
    }
}
