//! Lets AI agents use the app, with the Model Context Protocol (https://modelcontextprotocol.io).
//!
//! The agent starts the app as `raw-power --mcp [folder]`, writes one JSON message per line to its
//! input, and reads the answers from its output. What the agent can do is in `agent`.
//!
//! Since July 2026, each request tells the version of the protocol. Older clients shake hands once
//! instead. Both work.

use std::{
    collections::HashSet,
    io::{BufRead, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use serde_json::{Map, Value, json};

const MODERN: &str = "2026-07-28";
/// Those with a handshake, the newest one first.
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// The tools only change with the app.
const FRESH_MS: u64 = 3_600_000;

const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const UNKNOWN_METHOD: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const UNSUPPORTED_VERSION: i32 = -32022;

/// What the tools of an agent need.
pub trait Tools: Send + 'static {
    const INSTRUCTIONS: &'static str;

    fn list() -> Value;

    /// Returns the content of the answer. An error is shown to the agent, which can try something
    /// else. Long work ends early once `stop` returns true.
    fn call(
        &mut self,
        name: &str,
        arguments: &Map<String, Value>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<Value>, String>;
}

pub fn text(text: impl Into<String>) -> Value {
    json!({"type": "text", "text": text.into()})
}

#[derive(Default)]
struct Shared {
    /// Requests that nobody wants any more, as JSON.
    cancelled: Mutex<HashSet<String>>,
    /// The client has gone.
    closed: AtomicBool,
}

impl Shared {
    fn cancelled(&self) -> MutexGuard<'_, HashSet<String>> {
        self.cancelled.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_cancelled(&self, id: &Value) -> bool {
        self.cancelled().contains(&id.to_string())
    }
}

struct Call {
    id: Value,
    is_modern: bool,
    name: String,
    arguments: Map<String, Value>,
}

/// Runs until the client closes the input. Tools run one after the other on another thread, so that
/// the client can cancel them.
pub fn serve<T: Tools>(input: impl BufRead, output: impl Write + Send + 'static, mut tools: T) {
    let output = Arc::new(Mutex::new(output));
    let shared = Arc::new(Shared::default());
    let (calls, receiver) = mpsc::channel::<Call>();
    let worker = thread::spawn({
        let (output, shared) = (output.clone(), shared.clone());
        move || {
            for call in receiver {
                let stop =
                    || shared.closed.load(Ordering::Relaxed) || shared.is_cancelled(&call.id);
                if !shared.is_cancelled(&call.id) {
                    let result = run(&mut tools, &call, &stop);
                    // Nobody expects an answer to a cancelled request.
                    if !shared.is_cancelled(&call.id) {
                        send(&output, &answer(&call.id, result, call.is_modern));
                    }
                }
                shared.cancelled().remove(&call.id.to_string());
            }
        }
    });
    let mut has_handshake = false;
    for line in input.split(b'\n') {
        let Ok(line) = line else {
            break;
        };
        if line.trim_ascii().is_empty() {
            continue;
        }
        let reply = match serde_json::from_slice(&line) {
            Ok(message) => receive::<T>(&message, &mut has_handshake, &shared, &calls),
            Err(_) => Some(failure(&Value::Null, PARSE_ERROR, "This is not JSON")),
        };
        if let Some(reply) = reply {
            send(&output, &reply);
        }
    }
    shared.closed.store(true, Ordering::Relaxed);
    drop(calls);
    let _ = worker.join();
}

fn send(output: &Mutex<impl Write>, message: &Value) {
    let mut output = output.lock().unwrap_or_else(|e| e.into_inner());
    // Fails if the client has gone; then the input ends as well.
    let _ = writeln!(output, "{message}").and_then(|()| output.flush());
}

fn failure(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn server() -> Value {
    json!({"name": "raw-power", "title": "Raw Power", "version": env!("CARGO_PKG_VERSION")})
}

fn answer(id: &Value, mut result: Value, is_modern: bool) -> Value {
    if is_modern {
        result["resultType"] = "complete".into();
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo": server()});
    }
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// Returns the reply, unless there is none, or it follows once the tool is done.
fn receive<T: Tools>(
    message: &Value,
    has_handshake: &mut bool,
    shared: &Shared,
    calls: &mpsc::Sender<Call>,
) -> Option<Value> {
    let method = message.get("method").and_then(Value::as_str);
    let params = message.get("params").unwrap_or(&Value::Null);
    let Some(id) = message.get("id") else {
        if method == Some("notifications/cancelled")
            && let Some(id) = params.get("requestId")
        {
            shared.cancelled().insert(id.to_string());
        }
        return None;
    };
    let Some(method) = method else {
        return Some(failure(id, INVALID_REQUEST, "The method is missing"));
    };
    if method == "initialize" {
        *has_handshake = true;
        let wanted = params.get("protocolVersion").and_then(Value::as_str);
        let version = LEGACY.into_iter().find(|version| Some(*version) == wanted);
        let result = json!({
            "protocolVersion": version.unwrap_or(LEGACY[0]),
            "capabilities": {"tools": {}},
            "serverInfo": server(),
            "instructions": T::INSTRUCTIONS,
        });
        return Some(answer(id, result, false));
    }

    let meta = |name: &str| {
        params
            .get("_meta")?
            .get(format!("io.modelcontextprotocol/{name}"))
    };
    let version = meta("protocolVersion").and_then(Value::as_str);
    let is_modern = version.is_some();
    match version {
        Some(MODERN) if meta("clientCapabilities").is_none() => {
            let missing = "io.modelcontextprotocol/clientCapabilities is missing in _meta";
            return Some(failure(id, INVALID_PARAMS, missing));
        }
        Some(MODERN) => {}
        Some(other) => {
            let mut reply = failure(id, UNSUPPORTED_VERSION, "Unsupported protocol version");
            reply["error"]["data"] = json!({"supported": [MODERN], "requested": other});
            return Some(reply);
        }
        None if *has_handshake => {}
        None => {
            let missing = "io.modelcontextprotocol/protocolVersion is missing in _meta";
            return Some(failure(id, INVALID_PARAMS, missing));
        }
    }
    let result = match method {
        "server/discover" if is_modern => json!({
            "supportedVersions": [MODERN],
            "capabilities": {"tools": {}},
            "instructions": T::INSTRUCTIONS,
            "ttlMs": FRESH_MS,
            "cacheScope": "public",
        }),
        "ping" if !is_modern => json!({}),
        "tools/list" => {
            let mut result = json!({"tools": T::list()});
            if is_modern {
                result["ttlMs"] = FRESH_MS.into();
                result["cacheScope"] = "public".into();
            }
            result
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str);
            let tools = T::list();
            let mut names = tools
                .as_array()
                .into_iter()
                .flatten()
                .map(|tool| &tool["name"]);
            let Some(name) = name.filter(|name| names.any(|other| other == name)) else {
                return Some(failure(id, INVALID_PARAMS, "Unknown tool"));
            };
            let call = Call {
                id: id.clone(),
                is_modern,
                name: name.to_owned(),
                arguments: match params.get("arguments") {
                    Some(Value::Object(arguments)) => arguments.clone(),
                    None | Some(Value::Null) => Map::new(),
                    _ => {
                        let wrong = "The arguments must be an object";
                        return Some(failure(id, INVALID_PARAMS, wrong));
                    }
                },
            };
            // Cannot fail: the worker runs until `calls` is dropped.
            let _ = calls.send(call);
            return None;
        }
        _ => return Some(failure(id, UNKNOWN_METHOD, "Unknown method")),
    };
    Some(answer(id, result, is_modern))
}

fn run(tools: &mut impl Tools, call: &Call, stop: &dyn Fn() -> bool) -> Value {
    // Some unusual files make libraries panic; that must not end the server.
    let result = catch_unwind(AssertUnwindSafe(|| {
        tools.call(&call.name, &call.arguments, stop)
    }));
    match result.unwrap_or_else(|_| Err("Something went wrong inside of Raw Power".to_owned())) {
        Ok(content) => json!({"content": content, "isError": false}),
        Err(error) => json!({"content": [text(error)], "isError": true}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;

    impl Tools for Echo {
        const INSTRUCTIONS: &'static str = "Hello";

        fn list() -> Value {
            json!([{"name": "echo", "inputSchema": {"type": "object"}}])
        }

        fn call(
            &mut self,
            _: &str,
            arguments: &Map<String, Value>,
            _: &dyn Fn() -> bool,
        ) -> Result<Vec<Value>, String> {
            match arguments.get("say").and_then(Value::as_str) {
                Some("panic") => panic!("as wanted"),
                Some(say) => Ok(vec![text(say)]),
                None => Err("Nothing to say".to_owned()),
            }
        }
    }

    #[derive(Clone, Default)]
    struct Output(Arc<Mutex<Vec<u8>>>);

    impl Write for Output {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// The answers by the numbers of their requests.
    fn talk(messages: &[Value]) -> impl Fn(u64) -> Value + use<> {
        let input: Vec<String> = messages.iter().map(Value::to_string).collect();
        let output = Output::default();
        serve(input.join("\n").as_bytes(), output.clone(), Echo);
        let bytes = output.0.lock().unwrap().clone();
        let answers: Vec<Value> = (String::from_utf8(bytes).unwrap().lines())
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        move |id| {
            let mut found = answers.iter().filter(|answer| answer["id"] == id);
            let answer = found.next().cloned().unwrap_or_default();
            assert!(found.next().is_none(), "two answers");
            answer
        }
    }

    fn call(id: u64, say: &str) -> Value {
        let params = json!({"name": "echo", "arguments": {"say": say}});
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params})
    }

    fn modern(mut message: Value, version: &str) -> Value {
        message["params"]["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        message
    }

    #[test]
    fn older_clients_shake_hands() {
        let start = |id: u64, version: &str| {
            json!({"jsonrpc": "2.0", "id": id, "method": "initialize",
                   "params": {"protocolVersion": version}})
        };
        let answers = talk(&[
            // Newer clients try this first, and then fall back.
            json!({"jsonrpc": "2.0", "id": 0, "method": "tools/list"}),
            start(1, "2025-06-18"),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
            call(4, "hi"),
            call(5, "panic"),
            json!({"jsonrpc": "2.0", "id": 6, "method": "resources/list"}),
            start(7, "1999-01-01"),
        ]);
        assert_eq!(answers(0)["error"]["code"], INVALID_PARAMS);
        assert_eq!(answers(1)["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(answers(1)["result"]["instructions"], "Hello");
        assert_eq!(answers(2)["result"], json!({}));
        assert_eq!(answers(3)["result"]["tools"][0]["name"], "echo");
        let result = json!({"content": [{"type": "text", "text": "hi"}], "isError": false});
        assert_eq!(answers(4)["result"], result);
        // The server goes on after a crash.
        assert_eq!(answers(5)["result"]["isError"], true);
        assert_eq!(answers(6)["error"]["code"], UNKNOWN_METHOD);
        assert_eq!(answers(7)["result"]["protocolVersion"], LEGACY[0]);
    }

    #[test]
    fn newer_clients_tell_the_version_with_each_request() {
        let list = |id: u64| json!({"jsonrpc": "2.0", "id": id, "method": "tools/list"});
        let discover = json!({"jsonrpc": "2.0", "id": 1, "method": "server/discover"});
        let mut incomplete = modern(list(5), MODERN);
        let meta = incomplete["params"]["_meta"].as_object_mut().unwrap();
        meta.remove("io.modelcontextprotocol/clientCapabilities");
        let answers = talk(&[
            modern(discover, MODERN),
            modern(list(2), MODERN),
            modern(call(3, "hi"), MODERN),
            modern(list(4), "2030-01-01"),
            incomplete,
        ]);
        assert_eq!(answers(1)["result"]["supportedVersions"][0], MODERN);
        for id in 1..=3 {
            let result = &answers(id)["result"];
            assert_eq!(result["resultType"], "complete");
            let server = &result["_meta"]["io.modelcontextprotocol/serverInfo"];
            assert_eq!(server["name"], "raw-power");
        }
        assert_eq!(answers(2)["result"]["cacheScope"], "public");
        assert_eq!(answers(4)["error"]["code"], UNSUPPORTED_VERSION);
        assert_eq!(answers(4)["error"]["data"]["supported"][0], MODERN);
        assert_eq!(answers(5)["error"]["code"], INVALID_PARAMS);
    }

    #[test]
    fn cancelled_requests_get_no_answer() {
        let shared = Shared::default();
        let (calls, receiver) = mpsc::channel();
        let cancel = json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                            "params": {"requestId": "a"}});
        assert_eq!(receive::<Echo>(&cancel, &mut true, &shared, &calls), None);
        assert!(shared.is_cancelled(&json!("a")) && !shared.is_cancelled(&json!("b")));
        assert!(receiver.try_recv().is_err());
    }
}
