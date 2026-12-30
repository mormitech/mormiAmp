//! MCP (Model Context Protocol) server: lets AI assistants control the player.
//!
//! The running app answers HTTP ("streamable HTTP", one JSON answer per POST). This computer and
//! the local network just connect; others need a token made in Preferences, and are dropped
//! unread while there is none. `mormiamp mcp` is the same server on stdin / stdout for clients
//! that start a command: it hands the calls to the running app, and starts it if needed.
//!
//! What the tools do is in `control`.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{channel, Receiver, Sender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde_json::{json, Value};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};

use crate::{
    config, control, log,
    tokens::{self, Token},
    updater, App,
};

/// Protocol versions this server speaks, newest first
const PROTOCOLS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_HEAD: u64 = 16 * 1024;
const MAX_BODY: usize = 1024 * 1024;
const MAX_CONNECTIONS: usize = 32;
/// Of those from outside, so that they cannot keep the local network out
const MAX_OUTSIDE: usize = 8;
/// How long the app may take to get to a request: a modal dialog holds it up
const APP_PATIENCE: Duration = Duration::from_secs(20);

// --- requests to the app ---

/// Something to do on the app's own thread
pub type Job = Box<dyn FnOnce(&mut App, &ActiveEventLoop) + Send>;

/// Runs jobs in the app from other threads
#[derive(Clone)]
pub struct Remote {
    jobs: Sender<Job>,
    proxy: EventLoopProxy<()>,
}

impl Remote {
    pub fn new(proxy: EventLoopProxy<()>) -> (Remote, Receiver<Job>) {
        let (jobs, rx) = channel();
        (Remote { jobs, proxy }, rx)
    }

    /// Has the app do something when it gets to it
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn later(&self, f: impl FnOnce(&mut App, &ActiveEventLoop) + Send + 'static) {
        let _ = self.jobs.send(Box::new(f));
        let _ = self.proxy.send_event(());
    }

    pub fn run<T: Send + 'static>(&self, f: impl FnOnce(&mut App, &ActiveEventLoop) -> Result<T, String> + Send + 'static) -> Result<T, String> {
        let (tx, rx) = channel();
        let end = Instant::now() + APP_PATIENCE;
        let job: Job = Box::new(move |app, el| {
            // nobody waits for it any more: doing it late would only surprise
            if Instant::now() < end {
                let _ = tx.send(f(app, el));
            }
        });
        self.jobs.send(job).map_err(|_| "mormiAmp is closing")?;
        let _ = self.proxy.send_event(());
        rx.recv_timeout(APP_PATIENCE).map_err(|_| "mormiAmp does not answer; a dialog may be open in it")?
    }
}

// --- protocol ---

fn reply(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn tool_result(id: &Value, r: Result<Value, String>) -> Value {
    reply(
        id,
        match r {
            Ok(v) => json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v}),
            Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
        },
    )
}

/// Answers one message from a client with these permissions. None for notifications, which get no answer.
fn answer(msg: &Value, scopes: u8, call: &mut dyn FnMut(&str, &Value) -> Result<Value, String>) -> Option<Value> {
    let Some(method) = msg["method"].as_str() else {
        // an answer to a request; this server makes none
        let is_answer = msg.get("result").is_some() || msg.get("error").is_some();
        return (!is_answer).then(|| error(&Value::Null, -32600, "Invalid request"));
    };
    let id = msg.get("id")?;
    let params = &msg["params"];
    Some(match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or("");
            let version = PROTOCOLS.into_iter().find(|p| *p == asked).unwrap_or(PROTOCOLS[0]);
            reply(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "mormiamp", "title": "mormiAmp", "version": updater::VERSION},
                    "instructions": "Controls the mormiAmp music player. Tracks are numbered from 1 in playlist order, as in the playlist window; \
                                     numbers change when the list changes. File paths are paths on the computer the player runs on. \
                                     When asked what the player did, or why something does not play or work, look into get_log.",
                }),
            )
        }
        "ping" => reply(id, json!({})),
        "tools/list" => reply(id, json!({"tools": control::tools().into_iter().filter(|t| may(scopes, &t["name"], &Value::Null)).collect::<Vec<_>>()})),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            let none = json!({});
            let args = params.get("arguments").filter(|a| !a.is_null()).unwrap_or(&none);
            let tools = control::tools();
            match tools.iter().find(|t| t["name"] == name) {
                None => error(id, -32602, &format!("Unknown tool: {name}")),
                Some(t) if !may(scopes, &t["name"], args) => tool_result(id, Err(format!("This token does not permit {name}"))),
                Some(t) => tool_result(id, check(&t["inputSchema"], args, "arguments").and_then(|()| call(name, args))),
            }
        }
        _ => error(id, -32601, &format!("Method not found: {method}")),
    })
}

fn may(scopes: u8, tool: &Value, args: &Value) -> bool {
    let needed = control::scope(tool.as_str().unwrap_or(""), args);
    needed & scopes == needed
}

/// Checks a value against the parts of JSON Schema the tools use
fn check(schema: &Value, v: &Value, name: &str) -> Result<(), String> {
    let kind = schema["type"].as_str().unwrap_or("");
    let ok = match kind {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "integer" => v.is_i64(),
        "number" => v.is_number(),
        _ => true,
    };
    if !ok {
        return Err(format!("{name} must be of type {kind}"));
    }
    if let Some(all) = schema["enum"].as_array().filter(|a| !a.contains(v)) {
        return Err(format!("{name} must be one of {}", Value::from(all.clone())));
    }
    if let Some(n) = v.as_f64() {
        if schema["minimum"].as_f64().is_some_and(|m| n < m) || schema["maximum"].as_f64().is_some_and(|m| n > m) {
            return Err(format!("{name} is out of range ({} to {})", schema["minimum"], schema["maximum"]));
        }
    }
    if let Some(list) = v.as_array() {
        if schema["minItems"].as_u64().is_some_and(|m| (list.len() as u64) < m) {
            return Err(format!("{name} is empty"));
        }
        for x in list {
            check(&schema["items"], x, &format!("each of {name}"))?;
        }
    }
    if let Some(map) = v.as_object() {
        for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !map.contains_key(r) {
                return Err(format!("{r} is missing"));
            }
        }
        for (k, x) in map {
            check(schema["properties"].get(k).ok_or(format!("Unknown argument: {k}"))?, x, k)?;
        }
    }
    Ok(())
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

// --- HTTP ---

/// This computer or the local network, as opposed to the internet
fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => a.is_loopback(),
    }
}

/// Is the `Host` header an address or a name of the local network? A web page can point a domain of its own at
/// this computer and then send requests without an origin check getting in the way, but such a name has a dot.
fn is_local_host(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        Some((n, port)) if port.bytes().all(|b| b.is_ascii_digit()) => n,
        _ => host,
    };
    match name.parse::<Ipv4Addr>() {
        Ok(ip) => is_local(ip.into()),
        Err(_) => {
            let name = name.to_ascii_lowercase();
            let plain = name.strip_suffix(".local").unwrap_or(&name);
            !plain.is_empty() && plain.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        }
    }
}

impl Access {
    /// The permissions of a token, if it is one and still valid
    fn scopes(&self, secret: &str) -> Option<u8> {
        self.tokens.iter().find(|t| same(secret, &t.secret)).filter(|t| t.valid(tokens::now())).map(|t| t.scopes)
    }
}

/// Who may use the server
struct Access {
    /// for clients that are not on the local network
    tokens: Vec<Token>,
    is_local: fn(IpAddr) -> bool,
}

/// This computer's address on the local network. Nothing is sent: it asks which address would be used.
fn own_address() -> Ipv4Addr {
    let find = || {
        let s = UdpSocket::bind("0.0.0.0:0")?;
        s.connect("192.0.2.1:9")?;
        s.local_addr()
    };
    match find().map(|a: SocketAddr| a.ip()) {
        Ok(IpAddr::V4(a)) if is_local(a.into()) => a,
        _ => Ipv4Addr::LOCALHOST,
    }
}

/// The running HTTP server; dropping it stops listening
pub struct Server {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(port: u16, tokens: Vec<Token>, remote: Remote) -> Result<Server, String> {
        Server::serve(port, Access { tokens, is_local }, move |name, args| {
            let r = control::call(&remote, name, args);
            let what: String = if args.as_object().is_some_and(|a| !a.is_empty()) { format!("{name} {args}") } else { name.into() }.chars().take(300).collect();
            match &r {
                Err(e) => log::warning(format!("MCP: {what} failed: {e}")),
                Ok(_) if control::only_looks(name, args) => log::debug(format!("MCP: {what}")),
                Ok(_) => log::info(format!("MCP: {what}")),
            }
            r
        })
    }

    fn serve(port: u16, access: Access, call: impl Fn(&str, &Value) -> Result<Value, String> + Send + Sync + 'static) -> Result<Server, String> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(|e| match e.kind() {
            io::ErrorKind::AddrInUse => format!("Not running: port {port} is in use"),
            _ => format!("Not running: {e}"),
        })?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let shared = Arc::new((access, call));
        let outside = Arc::new(());
        let thread = thread::spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Relaxed) {
                    break;
                }
                let Ok(stream) = stream else {
                    // out of file handles, most likely: do not spin
                    thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let Ok(peer) = stream.peer_addr() else { continue };
                let local = (shared.0.is_local)(peer.ip());
                let guest = (!local).then(|| outside.clone());
                let full = if local {
                    Arc::strong_count(&shared) - Arc::strong_count(&outside) > MAX_CONNECTIONS
                } else {
                    !shared.0.tokens.iter().any(|t| t.valid(tokens::now())) || Arc::strong_count(&outside) > MAX_OUTSIDE + 1
                };
                if full {
                    continue;
                }
                let shared = shared.clone();
                thread::spawn(move || {
                    let _guest = guest;
                    let _ = connection(stream, local, &shared.0, &shared.1);
                });
            }
        });
        Ok(Server { port, stop, thread: Some(thread) })
    }

    pub fn url(&self) -> String {
        format!("http://{}:{}/mcp", own_address(), self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        // wakes the thread, and the port is free once it has ended
        if TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_secs(1)).is_ok() {
            let _ = self.thread.take().map(JoinHandle::join);
        }
    }
}

/// One request, one answer
fn connection(mut stream: TcpStream, local: bool, access: &Access, call: &dyn Fn(&str, &Value) -> Result<Value, String>) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let (status, body) = respond(&stream, local, access, call)?;
    if status.starts_with("401") || status.starts_with("403") {
        let from = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
        log::warning(format!("MCP: refused a request from {from} ({status})"));
    }
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let allow = if status.starts_with("405") { "Allow: POST\r\n" } else { "" };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{allow}Cache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

type Answer = (&'static str, Option<Value>);

fn respond(stream: &TcpStream, local: bool, access: &Access, call: &dyn Fn(&str, &Value) -> Result<Value, String>) -> io::Result<Answer> {
    let fail = |status, message: &str| Ok((status, Some(error(&Value::Null, -32600, message))));
    let mut head = BufReader::new(stream).take(MAX_HEAD);
    let mut line = || -> io::Result<String> {
        let mut l = String::new();
        head.read_line(&mut l)?;
        // cut off by the limit or by the other side
        l.strip_suffix('\n').map(|l| l.trim_end().to_string()).ok_or(io::ErrorKind::InvalidData.into())
    };
    let request = line()?;
    let (mut length, mut auth, mut host, mut origin, mut encoded) = (Some(0), String::new(), String::new(), false, false);
    loop {
        let l = line()?;
        if l.is_empty() {
            break;
        }
        let Some((k, v)) = l.split_once(':') else { return fail("400 Bad Request", "Bad header") };
        let v = v.trim();
        match k.to_ascii_lowercase().as_str() {
            "content-length" => length = v.parse::<usize>().ok().filter(|n| *n <= MAX_BODY),
            "authorization" => auth = v.to_string(),
            "host" => host = v.to_string(),
            "origin" => origin = true,
            "transfer-encoding" => encoded = true,
            _ => {}
        }
    }
    let given = auth.split_once(' ').filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer")).map_or("", |(_, t)| t.trim());
    let token = access.scopes(given);
    if !local && token.is_none() {
        return fail("401 Unauthorized", "From outside the local network a token is needed; create one in mormiAmp's Preferences");
    }
    let Some(length) = length else { return fail("413 Content Too Large", "The request is too large") };
    let mut body = vec![0; length];
    head.into_inner().read_exact(&mut body)?;

    let mut parts = request.split(' ');
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    // only web pages send an origin, and none of them has business here
    if origin {
        return fail("403 Forbidden", "Requests from web pages are not allowed");
    }
    // also what comes through a tunnel or proxy on this computer, under a public name
    let scopes = match token {
        _ if local && is_local_host(&host) => tokens::ALL,
        Some(scopes) => scopes,
        None => return fail("403 Forbidden", "Without a valid token, use this computer's IP address or its plain name"),
    };
    if path.split('?').next() != Some("/mcp") {
        return fail("404 Not Found", "The MCP endpoint is /mcp");
    }
    if method != "POST" {
        return fail("405 Method Not Allowed", "Use POST");
    }
    if encoded {
        return fail("411 Length Required", "Send a Content-Length");
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return Ok(("400 Bad Request", Some(error(&Value::Null, -32700, "Not JSON"))));
    };
    Ok(match answer(&msg, scopes, &mut |name, args| call(name, args)) {
        Some(v) => ("200 OK", Some(v)),
        None => ("202 Accepted", None),
    })
}

// --- stdin / stdout ---

/// `mormiamp mcp`
pub fn stdio() {
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let result = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => answer(&msg, tokens::ALL, &mut call_app),
            Err(_) => Some(error(&Value::Null, -32700, "Not JSON")),
        };
        if let Some(r) = result {
            if writeln!(out, "{r}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    }
}

/// None when the app is not running
fn post(port: u16, body: &str) -> Option<Result<Value, String>> {
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout_read(Duration::from_secs(120)).build();
    let res = agent
        .post(&format!("http://127.0.0.1:{port}/mcp"))
        .set("Content-Type", "application/json")
        .send_string(body);
    Some(match res {
        Ok(r) => r.into_string().map_err(|e| e.to_string()).and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string())),
        Err(ureq::Error::Status(401, _)) => Err("An older mormiAmp is running; quit it and try again".into()),
        Err(ureq::Error::Status(c, _)) => Err(format!("mormiAmp answered HTTP {c}")),
        Err(ureq::Error::Transport(t)) if t.kind() == ureq::ErrorKind::ConnectionFailed => return None,
        Err(e) => Err(e.to_string()),
    })
}

fn call_app(name: &str, args: &Value) -> Result<Value, String> {
    let s = config::load_settings();
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}).to_string();
    let answer = match post(s.mcp_port, &body) {
        Some(a) => a?,
        None => {
            if let Some(r) = control::without_app(name, args) {
                return r;
            }
            if !s.mcp {
                return Err("The MCP server is turned off in mormiAmp's Preferences".into());
            }
            start_app()?;
            let end = Instant::now() + Duration::from_secs(20);
            loop {
                thread::sleep(Duration::from_millis(250));
                if let Some(a) = post(s.mcp_port, &body) {
                    break a?;
                }
                if Instant::now() > end {
                    return Err(format!("mormiAmp was started but does not answer on port {}", s.mcp_port));
                }
            }
        }
    };
    let r = &answer["result"];
    let text = || r["content"][0]["text"].as_str().or(answer["error"]["message"].as_str()).unwrap_or("Unexpected answer").to_string();
    match r.get("structuredContent") {
        Some(v) => Ok(v.clone()),
        None => Err(text()),
    }
}

fn start_app() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundle = exe.ancestors().nth(3).filter(|a| a.extension().is_some_and(|e| e == "app"));
    let mut cmd = match bundle {
        Some(app) if cfg!(target_os = "macos") => {
            let mut c = Command::new("/usr/bin/open");
            c.arg("-g").arg(app);
            c
        }
        _ => Command::new(&exe),
    };
    // the player goes on when the client ends this process and its group
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    updater::spawn_detached(&mut cmd).map_err(|e| format!("Cannot start mormiAmp: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    const LOCAL: Access = Access { tokens: Vec::new(), is_local };

    fn token(secret: &str, scopes: u8, until: Option<u64>) -> Token {
        Token { secret: secret.into(), scopes, until }
    }

    fn echo(name: &str, args: &Value) -> Result<Value, String> {
        if name == "stop" { Err("no".into()) } else { Ok(json!({"name": name, "args": args})) }
    }

    fn ask(msg: Value) -> Option<Value> {
        answer(&msg, tokens::ALL, &mut echo)
    }

    fn call(name: &str, args: Value) -> Value {
        ask(json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": name, "arguments": args}})).unwrap()
    }

    #[test]
    fn protocol() {
        let init = |v: &str| ask(json!({"id": 1, "method": "initialize", "params": {"protocolVersion": v}})).unwrap()["result"]["protocolVersion"].clone();
        assert_eq!(init("2025-03-26"), "2025-03-26");
        assert_eq!(init("1999-01-01"), PROTOCOLS[0]);
        assert_eq!(ask(json!({"method": "notifications/initialized"})), None);
        assert_eq!(ask(json!({"id": 1, "method": "nope"})).unwrap()["error"]["code"], -32601);
        assert_eq!(ask(json!([1])).unwrap()["error"]["code"], -32600);
        assert_eq!(call("nope", json!({}))["error"]["code"], -32602);
        assert_eq!(call("stop", json!({}))["result"]["isError"], true);
        assert_eq!(call("play", json!({"track": 2}))["result"]["structuredContent"]["args"]["track"], 2);
    }

    #[test]
    fn arguments_are_checked() {
        for (tool, args) in [
            ("set_volume", json!({})),
            ("set_volume", json!({"volume": 101})),
            ("set_volume", json!({"volume": "50"})),
            ("play", json!({"trak": 1})),
            ("play", json!({"track": 0})),
            ("sort_playlist", json!({"order": "size"})),
            ("remove_tracks", json!({"tracks": [1, "2"]})),
            ("set_equalizer", json!({"bands_db": {"61": 1}})),
            ("open_files", json!({"paths": []})),
            ("get_log", json!({"min_severity": "fatal"})),
            ("get_log", json!({"severities": ["error", "all"]})),
        ] {
            assert_eq!(call(tool, args.clone())["result"]["isError"], true, "{tool} {args}");
        }
        assert!(call("set_equalizer", json!({"bands_db": {"60": -3.5}}))["result"]["structuredContent"].is_object());
    }

    #[test]
    fn only_local_addresses() {
        for (ip, local) in [
            ("127.0.0.1", true),
            ("192.168.1.20", true),
            ("10.1.2.3", true),
            ("172.31.0.1", true),
            ("169.254.3.4", true),
            ("172.32.0.1", false),
            ("8.8.8.8", false),
            ("192.169.0.1", false),
            ("2001:db8::1", false),
        ] {
            assert_eq!(is_local(ip.parse().unwrap()), local, "{ip}");
        }
    }

    fn http(port: u16, raw: &str) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    #[test]
    fn outside_the_local_network() {
        let ask = |tokens: Vec<Token>, auth: &str| {
            let server = Server::serve(0, Access { tokens, is_local: |_| false }, echo).unwrap();
            http(server.port, &format!("POST /mcp HTTP/1.1\r\nHost: amp.example\r\n{auth}Content-Length: 24\r\n\r\n{{\"id\":1,\"method\":\"ping\"}}"))
        };
        let two = || vec![token(&"f".repeat(32), 0, Some(1)), token(TOKEN, 0, Some(u64::MAX))];
        let auth = format!("Authorization: Bearer {TOKEN}\r\n");
        // no valid tokens: not even an answer
        assert_eq!(ask(vec![token(TOKEN, tokens::ALL, Some(1))], &auth), "");
        assert_eq!(ask(vec![], ""), "");
        assert_eq!(ask(vec![], &auth), "");
        assert_eq!(ask(vec![], "Authorization: Bearer \r\n"), "");
        assert!(ask(two(), "").starts_with("HTTP/1.1 401"));
        assert!(ask(two(), "Authorization: Bearer x\r\n").starts_with("HTTP/1.1 401"));
        assert!(ask(two(), &format!("Authorization: Bearer {}\r\n", "f".repeat(32))).starts_with("HTTP/1.1 401"), "expired");
        assert!(ask(two(), &auth).starts_with("HTTP/1.1 200"), "{}", ask(two(), &auth));
        assert!(ask(two(), &format!("{auth}Origin: http://evil.example\r\n")).starts_with("HTTP/1.1 403"));
    }

    #[test]
    fn tokens_do_what_they_may() {
        let ask = |scopes: u8, msg: Value| answer(&msg, scopes, &mut echo).unwrap();
        let listed = |scopes| ask(scopes, json!({"id": 1, "method": "tools/list"}))["result"]["tools"].as_array().unwrap().len();
        assert_eq!(listed(tokens::ALL), control::tools().len());
        assert!(listed(0) < listed(tokens::PLAYBACK));
        let allowed = |scopes, tool: &str, args: Value| {
            ask(scopes, json!({"id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}))["result"].get("isError").is_none()
        };
        assert!(allowed(0, "get_status", json!({})));
        assert!(!allowed(0, "play", json!({})));
        assert!(allowed(tokens::PLAYBACK, "play", json!({})));
        assert!(!allowed(tokens::PLAYBACK, "clear_playlist", json!({})));
        assert!(!allowed(tokens::ALL & !tokens::TAGS, "edit_track_tags", json!({})));
        assert!(!allowed(tokens::ALL & !tokens::APP, "get_log", json!({})));
        assert!(allowed(tokens::APP, "get_log", json!({"min_severity": "error"})));
        assert!(allowed(0, "check_for_updates", json!({})));
        assert!(!allowed(0, "check_for_updates", json!({"offer_install": true})));
        assert!(allowed(tokens::APP, "check_for_updates", json!({"offer_install": true})));
    }

    #[test]
    fn without_a_token() {
        let server = Server::serve(0, Access { tokens: vec![token(TOKEN, tokens::ALL, None)], is_local }, echo).unwrap();
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let status = |headers: &str| {
            let out = http(server.port, &format!("POST /mcp HTTP/1.1\r\n{headers}Content-Length: {}\r\n\r\n{ping}", ping.len()));
            out.split(' ').nth(1).unwrap_or("").to_string()
        };
        for (headers, expected) in [
            ("Host: 192.168.1.2:47800\r\n", "200"),
            ("Host: localhost:47800\r\n", "200"),
            ("Host: my-pc\r\n", "200"),
            ("Host: Mac-mini.local:47800\r\n", "200"),
            ("Host: 192.168.1.2\r\nAuthorization: Bearer old\r\n", "200"),
            ("Host: 192.168.1.2\r\nOrigin: http://192.168.1.2\r\n", "403"),
            ("Host: 192.168.1.2\r\nOrigin: null\r\n", "403"),
            // a domain pointed at this computer
            ("Host: evil.example:47800\r\n", "403"),
            ("Host: 192.168.1.2.evil.example\r\n", "403"),
            ("Host: evil.example.local\r\n", "403"),
            ("Host: 8.8.8.8\r\n", "403"),
            ("Host: \r\n", "403"),
            ("", "403"),
        ] {
            assert_eq!(status(headers), expected, "{headers:?}");
        }
        // the token opens it under any name
        assert_eq!(status(&format!("Host: amp.example\r\nAuthorization: Bearer {TOKEN}\r\n")), "200");
    }

    #[test]
    fn http_requests() {
        let server = Server::serve(0, LOCAL, echo).unwrap();
        let port = server.port;
        let req = |method: &str, path: &str, headers: &str, body: &str| {
            http(port, &format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()))
        };
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        assert!(req("POST", "/mcp", "", ping).starts_with("HTTP/1.1 200"));
        assert!(req("POST", "/mcp", "", r#"{"method":"notifications/initialized"}"#).starts_with("HTTP/1.1 202"));
        assert!(req("POST", "/mcp", &format!("Origin: http://evil.example\r\n"), ping).starts_with("HTTP/1.1 403"));
        assert!(req("GET", "/mcp", "", "").starts_with("HTTP/1.1 405"));
        assert!(req("POST", "/", "", ping).starts_with("HTTP/1.1 404"));
        assert!(req("POST", "/mcp", "", "{").starts_with("HTTP/1.1 400"));
        assert!(http(port, "POST /mcp HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n").starts_with("HTTP/1.1 413"));
        // endless header lines are cut off
        assert_eq!(http(port, &"x".repeat(MAX_HEAD as usize + 1)), "");
        // the port is free again at once
        drop(server);
        assert!(TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok());
    }
}
