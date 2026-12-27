//! The companion's tools, served to one Claude Code over MCP. It listens on
//! this computer only, on a port of its own, and answers nobody without the
//! token, which Claude Code reads from a private file. Dropping the desk stops
//! it and any tool still at work. While one is, Claude Code has nothing to say,
//! so [`Desk::is_busy`] tells that silence from a real one.

use std::convert::Infallible;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use adk_rust::prelude::Tool;
use adk_rust::tool::SimpleToolContext;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode, header};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

const LARGEST: usize = 1 << 20;
const LANGUAGE: &str = "2025-06-18";
pub const NAME: &str = "memoire";

type Tools = Arc<[Arc<dyn Tool>]>;

struct Working(Arc<AtomicUsize>);

impl Working {
    fn on(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count.clone())
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Desk {
    port: u16,
    token: String,
    tools: Tools,
    working: Arc<AtomicUsize>,
    serving: tokio::task::AbortHandle,
}

impl Desk {
    pub async fn open(tools: Vec<Arc<dyn Tool>>) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let token = format!(
            "{}{}",
            adk_rust::SessionId::generate(),
            adk_rust::SessionId::generate()
        );
        let tools: Tools = tools.into();
        let working = Arc::<AtomicUsize>::default();
        let serve = serve(listener, token.clone(), tools.clone(), working.clone());
        let serving = tokio::spawn(serve).abort_handle();
        Ok(Self {
            port,
            token,
            tools,
            working,
            serving,
        })
    }

    pub fn is_busy(&self) -> bool {
        self.working.load(Ordering::Relaxed) > 0
    }

    pub fn names(&self) -> Vec<String> {
        self.tools
            .iter()
            .map(|tool| format!("mcp__{NAME}__{}", tool.name()))
            .collect()
    }

    pub fn config(&self) -> Value {
        json!({ "mcpServers": { NAME: {
            "type": "http",
            "url": format!("http://127.0.0.1:{}/mcp", self.port),
            "headers": { "Authorization": format!("Bearer {}", self.token) },
        }}})
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

async fn serve(listener: TcpListener, token: String, tools: Tools, working: Arc<AtomicUsize>) {
    let token: Arc<str> = format!("Bearer {token}").into();
    let mut open = JoinSet::new();
    loop {
        while open.try_join_next().is_some() {}
        let Ok((socket, _)) = listener.accept().await else {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            continue;
        };
        let (token, tools, working) = (token.clone(), tools.clone(), working.clone());
        open.spawn(async move {
            let service = service_fn(move |request| {
                let (token, tools, working) = (token.clone(), tools.clone(), working.clone());
                async move { Ok::<_, Infallible>(respond(request, &token, &tools, &working).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(socket), service)
                .await;
        });
    }
}

fn plain(status: StatusCode) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::default());
    *response.status_mut() = status;
    response
}

async fn respond(
    request: Request<Incoming>,
    token: &str,
    tools: &Tools,
    working: &Arc<AtomicUsize>,
) -> Response<Full<Bytes>> {
    let shown = request.headers().get(header::AUTHORIZATION);
    if shown.is_none_or(|shown| shown.as_bytes() != token.as_bytes()) {
        return plain(StatusCode::UNAUTHORIZED);
    }
    if request.method() != Method::POST {
        return plain(StatusCode::METHOD_NOT_ALLOWED);
    }
    let Ok(body) = Limited::new(request.into_body(), LARGEST).collect().await else {
        return plain(StatusCode::PAYLOAD_TOO_LARGE);
    };
    let Ok(message) = serde_json::from_slice::<Value>(&body.to_bytes()) else {
        return plain(StatusCode::BAD_REQUEST);
    };
    let Some(id) = message.get("id").cloned() else {
        return plain(StatusCode::ACCEPTED);
    };
    let _working = Working::on(working);
    let answer = match answer(&message, tools).await {
        Some(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        None => json!({ "jsonrpc": "2.0", "id": id,
            "error": { "code": -32601, "message": "Method not found" } }),
    };
    let mut response = Response::new(Full::from(answer.to_string()));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    response
}

async fn answer(message: &Value, tools: &Tools) -> Option<Value> {
    let params = &message["params"];
    match message["method"].as_str()? {
        "initialize" => Some(json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or(LANGUAGE),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": NAME, "version": env!("CARGO_PKG_VERSION") },
        })),
        "ping" => Some(json!({})),
        "tools/list" => {
            let tools: Vec<Value> = tools
                .iter()
                .map(|tool| {
                    let mut said = tool.declaration();
                    let schema = match said["parameters"].take() {
                        Value::Null => json!({ "type": "object" }),
                        schema => schema,
                    };
                    json!({
                        "name": tool.name(),
                        "description": said["description"],
                        "inputSchema": schema,
                    })
                })
                .collect();
            Some(json!({ "tools": tools }))
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            let result = match tools.iter().find(|tool| tool.name() == name) {
                Some(tool) => {
                    let args = match &params["arguments"] {
                        Value::Null => json!({}),
                        args => args.clone(),
                    };
                    tool.execute(Arc::new(SimpleToolContext::new(NAME)), args)
                        .await
                        .map_err(|error| error.to_string())
                }
                None => Err("that tool can't be used now".to_string()),
            };
            let (text, failed) = match result {
                Ok(value) => (value.to_string(), false),
                Err(error) => (error, true),
            };
            Some(json!({ "content": [{ "type": "text", "text": text }], "isError": failed }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adk_rust::prelude::FunctionTool;

    fn echo() -> Arc<dyn Tool> {
        Arc::new(FunctionTool::new(
            "echo",
            "Says it back.",
            |_, args| async { Ok(args) },
        ))
    }

    async fn post(desk: &Desk, token: &str, message: Value) -> (u16, Value) {
        let response = reqwest::Client::new()
            .post(format!("http://127.0.0.1:{}/mcp", desk.port))
            .bearer_auth(token)
            .json(&message)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or_default())
    }

    #[test]
    fn it_answers_only_with_the_token_and_only_what_is_laid_out() {
        crate::runtime::runtime().block_on(async {
            let desk = Desk::open(vec![echo()]).await.unwrap();
            let token = desk.token.clone();
            let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
            assert_eq!(post(&desk, "guess", list.clone()).await.0, 401);
            let (_, listed) = post(&desk, &token, list).await;
            assert_eq!(listed["result"]["tools"][0]["name"], "echo");

            let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": "echo", "arguments": { "a": 1 } } });
            let (_, said) = post(&desk, &token, call.clone()).await;
            assert_eq!(said["result"]["content"][0]["text"], r#"{"a":1}"#);
            let mut unknown = call;
            unknown["params"]["name"] = "Bash".into();
            let (_, said) = post(&desk, &token, unknown).await;
            assert_eq!(said["result"]["isError"], true);

            let other = json!({ "jsonrpc": "2.0", "id": 3, "method": "server/discover" });
            assert_eq!(post(&desk, &token, other).await.1["error"]["code"], -32601);
            let told = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
            assert_eq!(post(&desk, &token, told).await.0, 202);
        });
    }
}
