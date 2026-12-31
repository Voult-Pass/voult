//! The MCP server: JSON-RPC 2.0 over stdin and stdout, one message per line.
//!
//! Written by hand for the few methods needed. It serves both the current
//! protocol (2026-07-28: `server/discover`, the version in each request's
//! `_meta`) and the older one that starts with `initialize`.
//!
//! Only protocol messages go to stdout. Tool calls run on threads of their own,
//! so that others are answered while one waits for the user.

use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Instant;

use serde_json::{Map, Value, json};

use crate::daemon::{self, Outcome};

const MODERN: &str = "2026-07-28";
/// Versions that start with `initialize`, the newest first.
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_LINE: usize = 64 * 1024;
/// As many as the daemon takes connections from agents.
const MAX_CALLS: usize = 8;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const NO_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const WRONG_VERSION: i64 = -32022;

const PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const CLIENT_INFO: &str = "io.modelcontextprotocol/clientInfo";
const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

const INSTRUCTIONS: &str = "\
Voult is the user's password manager. When a website asks you to sign in, call \
voult_sign_in instead of asking for or typing a password. You never get the \
password: the user approves in a Voult window and Voult signs in itself.";

/// A tool call that has not been answered.
struct Call {
    id: Value,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
struct Server {
    calls: Arc<Mutex<Vec<Call>>>,
    /// The name a legacy client gave in `initialize`.
    client: Option<String>,
}

/// A thread that panicked must not take the server with it.
fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes one message as one line. Without a reader there is nothing left to do.
fn send(message: &Value) {
    let mut line = message.to_string();
    line.push('\n');
    let mut out = io::stdout().lock();
    if out
        .write_all(line.as_bytes())
        .and_then(|()| out.flush())
        .is_err()
    {
        std::process::exit(0);
    }
}

fn result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Adds what every result of the current protocol carries.
fn complete(modern: bool, mut body: Value) -> Value {
    if modern && let Some(body) = body.as_object_mut() {
        body.insert("resultType".into(), json!("complete"));
        body.insert("_meta".into(), json!({ SERVER_INFO: server_info() }));
    }
    body
}

fn server_info() -> Value {
    json!({ "name": "voult", "title": "Voult", "version": env!("CARGO_PKG_VERSION") })
}

fn tools() -> Value {
    json!([
        {
            "name": "voult_sign_in",
            "title": "Sign in with Voult",
            "description": "Sign in to a website with a login saved in the user's Voult password manager. \
    Call it with the address of the page that has the sign-in form, instead of asking the user for a password. \
    You never get the password or the user name: the user has to approve in a Voult window, and Voult signs in \
    itself in a small window of its own. When it answers that you are signed in, reload your page. \
    If the user refuses or it does not work, do not call it again by yourself; ask the user. \
    While the answer is that it waits for the user, call voult_status with wait. \
    It works only if you browse in the user's everyday Chrome with the Voult extension installed, \
    not in a browser of your own.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "Address of the page with the sign-in form, such as https://example.com/login"
                    },
                    "reason": {
                        "type": "string",
                        "description": "One short sentence saying why you need to sign in. The user sees it."
                    }
                },
                "required": ["url"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": true
            }
        },
        {
            "name": "voult_status",
            "title": "Voult status",
            "description": "Whether Voult is locked and how far the latest sign-in is. With wait, \
    answers when a sign-in that is under way has ended or newly needs the user, after 50 seconds at the latest; \
    call it again if it is still waiting.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "wait": {
                        "type": "boolean",
                        "description": "Wait for the sign-in to move on"
                    }
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false }
        },
        {
            "name": "voult_lock",
            "title": "Lock Voult",
            "description": "Lock the user's Voult password manager. Afterwards the user has to type \
    their master password before anything can be signed in.",
            "inputSchema": { "type": "object", "additionalProperties": false },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }
    ])
}

/// A tool call whose arguments were checked.
enum Task {
    SignIn { url: String, reason: Option<String> },
    Status { wait: bool },
    Lock,
}

/// `Err` with a protocol error for a call that is not one, `Ok(Err)` with a
/// text the model can correct itself from.
fn task(params: &Map<String, Value>) -> Result<Result<Task, &'static str>, &'static str> {
    let empty = Map::new();
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(a)) => a,
        Some(_) => return Err("arguments must be an object"),
    };
    Ok(match params.get("name").and_then(Value::as_str) {
        Some("voult_sign_in") => match (arguments.get("url"), arguments.get("reason")) {
            (Some(Value::String(url)), reason @ (None | Some(Value::Null | Value::String(_)))) => {
                Ok(Task::SignIn {
                    url: url.clone(),
                    reason: reason.and_then(Value::as_str).map(str::to_owned),
                })
            }
            _ => Err("voult_sign_in takes url, a string, and optionally reason, a string."),
        },
        Some("voult_status") => match arguments.get("wait") {
            None | Some(Value::Null) => Ok(Task::Status { wait: false }),
            Some(Value::Bool(wait)) => Ok(Task::Status { wait: *wait }),
            Some(_) => Err("wait must be true or false."),
        },
        Some("voult_lock") => Ok(Task::Lock),
        _ => return Err("Unknown tool"),
    })
}

fn tool_result(id: &Value, modern: bool, outcome: &Outcome) -> Value {
    result(
        id,
        complete(
            modern,
            json!({
                "content": [{ "type": "text", "text": outcome.text }],
                "isError": outcome.failed,
            }),
        ),
    )
}

impl Server {
    /// Handles one line; the answer, unless it comes later or never.
    fn line(&mut self, line: &[u8]) -> Option<Value> {
        if line.iter().all(u8::is_ascii_whitespace) {
            return None;
        }
        let Ok(message) = serde_json::from_slice::<Value>(line) else {
            return Some(error(&Value::Null, PARSE_ERROR, "Parse error"));
        };
        let invalid = || Some(error(&Value::Null, INVALID_REQUEST, "Invalid request"));
        let Value::Object(message) = message else {
            return invalid();
        };
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            // We send no requests, so a response is not for us to answer.
            let response = message.contains_key("result") || message.contains_key("error");
            return if response { None } else { invalid() };
        };
        let empty = Map::new();
        let params = message.get("params").and_then(Value::as_object);
        let params = params.unwrap_or(&empty);
        let Some(id) = message.get("id") else {
            if method == "notifications/cancelled" {
                self.cancel(params.get("requestId"));
            }
            return None;
        };
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return invalid();
        }
        if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return invalid();
        }
        self.request(id, method, params)
    }

    fn request(&mut self, id: &Value, method: &str, params: &Map<String, Value>) -> Option<Value> {
        let meta = params.get("_meta").and_then(Value::as_object);
        let version = meta.and_then(|m| m.get(PROTOCOL_VERSION));
        // The current protocol says its version in every request.
        let modern = version.is_some() && method != "initialize";
        if modern {
            if version.and_then(Value::as_str) != Some(MODERN) {
                let mut refusal = error(id, WRONG_VERSION, "Unsupported protocol version");
                refusal["error"]["data"] = json!({ "supported": [MODERN], "requested": version });
                return Some(refusal);
            }
            if !meta.is_some_and(|m| m.get(CLIENT_CAPABILITIES).is_some_and(Value::is_object)) {
                return Some(error(id, INVALID_PARAMS, "Missing client capabilities"));
            }
        } else if method == "server/discover" {
            return Some(error(id, INVALID_PARAMS, "Missing protocol version"));
        }
        let name_of = |info: Option<&Value>| {
            info.and_then(|i| i.get("name"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let body = match method {
            "initialize" => {
                self.client = name_of(params.get("clientInfo"));
                let asked = params.get("protocolVersion").and_then(Value::as_str);
                let version = LEGACY.iter().find(|v| Some(**v) == asked);
                json!({
                    "protocolVersion": version.unwrap_or(&LEGACY[0]),
                    "capabilities": { "tools": {} },
                    "serverInfo": server_info(),
                    "instructions": INSTRUCTIONS,
                })
            }
            "server/discover" => complete(
                modern,
                json!({
                    "supportedVersions": [MODERN],
                    "capabilities": { "tools": {} },
                    "instructions": INSTRUCTIONS,
                    "ttlMs": 3_600_000,
                    "cacheScope": "public",
                }),
            ),
            "ping" => complete(modern, json!({})),
            "tools/list" => {
                let mut list = json!({ "tools": tools() });
                if modern {
                    list["ttlMs"] = json!(3_600_000);
                    list["cacheScope"] = json!("public");
                }
                complete(modern, list)
            }
            "tools/call" => {
                let name = if modern {
                    name_of(meta.and_then(|m| m.get(CLIENT_INFO)))
                } else {
                    self.client.clone()
                };
                return match task(params) {
                    Err(message) => Some(error(id, INVALID_PARAMS, message)),
                    Ok(Err(text)) => Some(tool_result(id, modern, &Outcome::failure(text))),
                    Ok(Ok(task)) => self.call(id, modern, name, task),
                };
            }
            _ => return Some(error(id, NO_METHOD, "Method not found")),
        };
        Some(result(id, body))
    }

    /// Runs a tool call on its own thread, which answers when it is done.
    fn call(&self, id: &Value, modern: bool, name: Option<String>, task: Task) -> Option<Value> {
        // The wait counts from here.
        let deadline = Instant::now() + daemon::limit();
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut calls = held(&self.calls);
            if calls.len() >= MAX_CALLS {
                let busy = Outcome::failure("Too many calls at once. Wait for one to end.");
                return Some(tool_result(id, modern, &busy));
            }
            calls.push(Call {
                id: id.clone(),
                cancelled: cancelled.clone(),
            });
        }
        let calls = self.calls.clone();
        let answer_to = id.clone();
        let flag = cancelled.clone();
        let spawned = thread::Builder::new().spawn(move || {
            let gone = || flag.load(Ordering::SeqCst);
            let outcome = match task {
                Task::SignIn { url, reason } => {
                    daemon::sign_in(&url, reason.as_deref(), name.as_deref(), deadline, &gone)
                }
                Task::Status { wait } => daemon::status(wait, deadline, &gone),
                Task::Lock => daemon::lock(),
            };
            // Free the place before the answer, so the next call finds it.
            held(&calls).retain(|c| !Arc::ptr_eq(&c.cancelled, &flag));
            if !gone() {
                send(&tool_result(&answer_to, modern, &outcome));
            }
        });
        if spawned.is_err() {
            held(&self.calls).retain(|c| !Arc::ptr_eq(&c.cancelled, &cancelled));
            let outcome = Outcome::failure("Voult could not start the call.");
            return Some(tool_result(id, modern, &outcome));
        }
        None
    }

    /// The call still ends by itself, but is not answered.
    fn cancel(&self, id: Option<&Value>) {
        for call in held(&self.calls).iter() {
            if Some(&call.id) == id {
                call.cancelled.store(true, Ordering::SeqCst);
            }
        }
    }
}

/// A line of at most `MAX_LINE` bytes, without the newline.
enum Line {
    Whole(Vec<u8>),
    /// It was longer, and was skipped to its end without being kept.
    TooLong,
}

/// `None` at the end of input.
fn next_line(input: &mut impl BufRead) -> io::Result<Option<Line>> {
    let mut line = Vec::new();
    let mut long = false;
    loop {
        let chunk = match input.fill_buf() {
            Ok(chunk) => chunk,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if chunk.is_empty() {
            if line.is_empty() && !long {
                return Ok(None);
            }
            break;
        }
        let end = chunk.iter().position(|&b| b == b'\n');
        let part = &chunk[..end.unwrap_or(chunk.len())];
        if !long && line.len() + part.len() <= MAX_LINE {
            line.extend_from_slice(part);
        } else {
            long = true;
            line.clear();
        }
        let used = end.map_or(chunk.len(), |at| at + 1);
        input.consume(used);
        if end.is_some() {
            break;
        }
    }
    Ok(Some(if long {
        Line::TooLong
    } else {
        Line::Whole(line)
    }))
}

/// Serves until the client closes stdin. Calls still waiting then end with the
/// process.
pub fn serve() {
    let mut server = Server::default();
    let mut input = io::stdin().lock();
    while let Ok(Some(line)) = next_line(&mut input) {
        let answer = match line {
            Line::Whole(line) => server.line(&line),
            Line::TooLong => Some(error(&Value::Null, INVALID_REQUEST, "Message too long")),
        };
        if let Some(answer) = answer {
            send(&answer);
        }
    }
    // Held until the process is gone, so that no thread is cut off mid-line.
    std::mem::forget(io::stdout().lock());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(server: &mut Server, line: &str) -> Value {
        server.line(line.as_bytes()).unwrap_or(Value::Null)
    }

    #[test]
    fn initialize_keeps_a_known_version() {
        let mut server = Server::default();
        for (asked, got) in [("2025-06-18", "2025-06-18"), ("1900-01-01", "2025-11-25")] {
            let answer = ask(
                &mut server,
                &json!({"jsonrpc":"2.0","id":1,"method":"initialize",
                    "params":{"protocolVersion":asked,"clientInfo":{"name":"a"}}})
                .to_string(),
            );
            assert_eq!(answer["result"]["protocolVersion"], got);
            assert!(answer["result"].get("resultType").is_none());
        }
        assert_eq!(server.client.as_deref(), Some("a"));
    }

    #[test]
    fn errors_and_silence() {
        let mut server = Server::default();
        for (line, code) in [
            ("{", PARSE_ERROR),
            ("[]", INVALID_REQUEST),
            ("{}", INVALID_REQUEST),
            (
                r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
                INVALID_REQUEST,
            ),
            (r#"{"id":1,"method":"ping"}"#, INVALID_REQUEST),
            (r#"{"jsonrpc":"2.0","id":1,"method":"x"}"#, NO_METHOD),
            (
                r#"{"jsonrpc":"2.0","id":1,"method":"server/discover"}"#,
                INVALID_PARAMS,
            ),
            (
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"x"}}"#,
                INVALID_PARAMS,
            ),
        ] {
            assert_eq!(ask(&mut server, line)["error"]["code"], code, "{line}");
        }
        let deep = "[".repeat(10_000);
        assert_eq!(ask(&mut server, &deep)["error"]["code"], PARSE_ERROR);
        for quiet in [
            "  ",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","method":"x"}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":7}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
        ] {
            assert_eq!(ask(&mut server, quiet), Value::Null, "{quiet}");
        }
    }

    #[test]
    fn long_lines_are_skipped() {
        let mut input = vec![b'a'; MAX_LINE + 1];
        input.push(b'\n');
        input.extend(vec![b'b'; MAX_LINE]);
        input.extend(b"\nlast");
        let mut input = io::BufReader::with_capacity(100, input.as_slice());
        assert!(matches!(next_line(&mut input), Ok(Some(Line::TooLong))));
        assert!(matches!(next_line(&mut input), Ok(Some(Line::Whole(l))) if l.len() == MAX_LINE));
        assert!(matches!(next_line(&mut input), Ok(Some(Line::Whole(l))) if l == b"last"));
        assert!(matches!(next_line(&mut input), Ok(None)));
    }
}
