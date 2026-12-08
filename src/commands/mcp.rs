//! Minimal Model Context Protocol server on stdio (JSON-RPC 2.0, one message
//! per line). Read-only tools over the active account's provider.

use std::sync::Arc;

use anyhow::Result;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use crate::models::Comment;
use crate::service::{FeedQuery, SearchQuery, Service};

pub const PROTOCOL: &str = "2025-06-18";

fn tools() -> Value {
    let feed_props = json!({
        "subreddit": {"type": "string", "description": "rust, r/rust, popular or home (default home)"},
        "sort": {"type": "string", "description": "best, hot, new, top, rising, controversial"},
        "time": {"type": "string", "description": "for top: hour, day, week, month, year, all"},
        "after": {"type": "string", "description": "pagination cursor from a previous page"},
        "limit": {"type": "integer", "minimum": 1, "maximum": 100}
    });
    json!([
        {
            "name": "list_accounts",
            "description": "List saved Reddit accounts/sources (secrets masked) and which one is active.",
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "switch_account",
            "description": "Make a saved account active (persisted). Use an id from list_accounts; `config` selects config.toml.",
            "inputSchema": {"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]}
        },
        {
            "name": "get_feed",
            "description": "Read a feed of posts: the front page (the logged-in user's subscriptions when signed in), popular, or a subreddit.",
            "inputSchema": {"type": "object", "properties": feed_props}
        },
        {
            "name": "get_post",
            "description": "Read one post by id (abc123, t3_abc123 or a permalink).",
            "inputSchema": {"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]}
        },
        {
            "name": "get_comments",
            "description": "Read a post's comment tree.",
            "inputSchema": {"type": "object", "properties": {
                "id": {"type": "string"},
                "sort": {"type": "string", "description": "best, top, new, controversial, old"},
                "max_depth": {"type": "integer", "minimum": 0, "description": "trim replies deeper than this"}
            }, "required": ["id"]}
        },
        {
            "name": "get_subreddit",
            "description": "Read a subreddit's title, description and subscriber count.",
            "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}
        },
        {
            "name": "discover_groups",
            "description": "pit.world groups (Usenet-style newsgroups at social.<name>.pit.world) to join: 10 suggestions for an empty query, else groups and hierarchies matching it. Read one with get_feed(subreddit=<name>).",
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 50}
            }}
        },
        {
            "name": "join_group",
            "description": "Join (subscribe to) a pit.world group on the server, or leave it with leave=true. Needs a signed-in groups account.",
            "inputSchema": {"type": "object", "properties": {
                "name": {"type": "string"},
                "leave": {"type": "boolean"}
            }, "required": ["name"]}
        },
        {
            "name": "search",
            "description": "Search posts across Reddit or within one subreddit (when the source supports search).",
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string"},
                "subreddit": {"type": "string"},
                "sort": {"type": "string", "description": "best (relevance), hot, new, top, controversial"},
                "time": {"type": "string"},
                "after": {"type": "string"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 100}
            }, "required": ["query"]}
        }
    ])
}

fn s(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|v| !v.trim().is_empty())
}

fn n(args: &Value, key: &str) -> Option<u32> {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|v| v.min(u32::MAX as u64) as u32)
}

fn trim_depth(comments: &mut [Comment], depth: u32) {
    for comment in comments {
        if depth == 0 {
            comment.replies.clear();
        } else {
            trim_depth(&mut comment.replies, depth - 1);
        }
    }
}

async fn call(service: &Service, name: &str, args: &Value) -> Result<Value, String> {
    let err = |e: anyhow::Error| format!("{e:#}");
    match name {
        "list_accounts" => Ok(json!({"accounts": service.accounts(), "source": service.info()})),
        "switch_account" => {
            let id = s(args, "id").ok_or("id is required")?;
            let account = service.switch(&id).map_err(err)?;
            Ok(json!({"active": account, "source": service.info().provider}))
        }
        "get_feed" => {
            let page = service
                .feed(FeedQuery {
                    sub: s(args, "subreddit"),
                    sort: s(args, "sort"),
                    time: s(args, "time"),
                    after: s(args, "after"),
                    limit: n(args, "limit"),
                })
                .await
                .map_err(err)?;
            serde_json::to_value(page).map_err(|e| e.to_string())
        }
        "get_post" => {
            let id = s(args, "id").ok_or("id is required")?;
            let post = service.post(&id).await.map_err(err)?;
            serde_json::to_value(post).map_err(|e| e.to_string())
        }
        "get_comments" => {
            let id = s(args, "id").ok_or("id is required")?;
            let mut comments = service
                .comments(&id, s(args, "sort").as_deref())
                .await
                .map_err(err)?;
            if let Some(depth) = n(args, "max_depth") {
                trim_depth(&mut comments, depth);
            }
            Ok(json!({"post_id": id, "comments": comments}))
        }
        "discover_groups" => {
            let groups = service
                .discover_groups(&s(args, "query").unwrap_or_default(), n(args, "limit"))
                .await
                .map_err(err)?;
            Ok(json!({ "groups": groups }))
        }
        "join_group" => {
            let name = s(args, "name").ok_or("name is required")?;
            let on = !args.get("leave").and_then(Value::as_bool).unwrap_or(false);
            service.join_group(&name, on).await.map_err(err)?;
            Ok(json!({ "group": name, "joined": on }))
        }
        "get_subreddit" => {
            let name = s(args, "name").ok_or("name is required")?;
            let sub = service.subreddit(&name).await.map_err(err)?;
            serde_json::to_value(sub).map_err(|e| e.to_string())
        }
        "search" => {
            let query = s(args, "query").ok_or("query is required")?;
            let page = service
                .search(SearchQuery {
                    query,
                    sub: s(args, "subreddit"),
                    sort: s(args, "sort"),
                    time: s(args, "time"),
                    after: s(args, "after"),
                    limit: n(args, "limit"),
                })
                .await
                .map_err(err)?;
            serde_json::to_value(page).map_err(|e| e.to_string())
        }
        _ => Err(format!("unknown tool {name}")),
    }
}

/// Handle one JSON-RPC message. Notifications get no reply.
pub async fn handle(service: &Service, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let result = match method {
        "initialize" => json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "reddttytui", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Read-only Reddit tools. list_accounts shows the saved sources; get_feed with no subreddit reads the active account's front page. Post ids from get_feed work with get_post and get_comments."
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let params = msg.get("params").cloned().unwrap_or(json!({}));
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match call(service, name, &args).await {
                Ok(value) => json!({
                    "content": [{"type": "text", "text": value.to_string()}],
                    "structuredContent": {"result": value}
                }),
                Err(error) => {
                    json!({"content": [{"type": "text", "text": error}], "isError": true})
                }
            }
        }
        _ => {
            return id.map(|id| {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("method not found: {method}")}})
            });
        }
    };
    id.map(|id| json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

pub async fn serve(service: Arc<Service>) -> Result<()> {
    let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&service, &msg).await,
            Err(e) => Some(
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}}),
            ),
        };
        if let Some(reply) = reply {
            stdout.write_all(format!("{reply}\n").as_bytes()).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> (tempfile::TempDir, Service) {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::demo(&dir.path().join("accounts.toml")).unwrap();
        (dir, service)
    }

    #[tokio::test]
    async fn initialize_and_tools_list() {
        let (_dir, service) = service();
        let init = handle(
            &service,
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        )
        .await
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL);
        let list = handle(
            &service,
            &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        )
        .await
        .unwrap();
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        for expected in [
            "list_accounts",
            "switch_account",
            "get_feed",
            "get_post",
            "get_comments",
            "get_subreddit",
            "search",
        ] {
            assert!(names.contains(&expected), "{expected}");
        }
        assert!(
            handle(
                &service,
                &json!({"jsonrpc":"2.0","method":"notifications/initialized"})
            )
            .await
            .is_none()
        );
        let missing = handle(&service, &json!({"jsonrpc":"2.0","id":3,"method":"nope"}))
            .await
            .unwrap();
        assert_eq!(missing["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn tools_call_against_demo() {
        let (_dir, service) = service();
        let feed = handle(
            &service,
            &json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_feed","arguments":{"limit":5}}}),
        )
        .await
        .unwrap();
        let result = &feed["result"]["structuredContent"]["result"];
        let posts = result["posts"].as_array().unwrap();
        assert!(!posts.is_empty());
        let id = posts[0]["id"].as_str().unwrap().to_string();

        let comments = handle(
            &service,
            &json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"get_comments","arguments":{"id": id, "max_depth": 0}}}),
        )
        .await
        .unwrap();
        assert!(comments["result"].get("isError").is_none());
        for c in comments["result"]["structuredContent"]["result"]["comments"]
            .as_array()
            .unwrap()
        {
            assert!(c["replies"].as_array().unwrap().is_empty());
        }

        let accounts = handle(
            &service,
            &json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"list_accounts","arguments":{}}}),
        )
        .await
        .unwrap();
        assert_eq!(
            accounts["result"]["structuredContent"]["result"]["accounts"][0]["id"],
            "config"
        );

        let bad = handle(
            &service,
            &json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"get_post","arguments":{}}}),
        )
        .await
        .unwrap();
        assert_eq!(bad["result"]["isError"], true);
    }
}
