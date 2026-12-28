//! The server agents connect to: the Model Context Protocol over HTTP, for programs on this computer only.
//! The tools are those of the command line. They work on the map's files from threads of their own;
//! the window only tells them what is on screen, and shows what they point out.

use eframe::egui::Context;
use map_core::Rect;
use mapmaker::mcp::{self, Home, Mark, Now, Window};
use serde_json::{Value, json};
use std::{collections::BTreeMap, io::Read, path::Path, panic::{AssertUnwindSafe, catch_unwind}, sync::{Arc, Mutex, MutexGuard}, time::{Duration, Instant}};
use tiny_http::{Header, Method, Request, Response};

/// Tried first, so that agents set up once keep working. A second editor takes the next free one.
pub const PORT: u16 = 4747;
const PORTS: u16 = 10;
/// Enough for one agent's drawing not to hold up another's questions.
const THREADS: usize = 4;
/// No sensible list of commands is larger.
const MOST_BYTES: usize = 32 << 20;
/// How long a tool waits for the editor to start, or for the person's last change to be saved.
const LONGEST_WAIT: Duration = Duration::from_secs(3);
/// Places pointed out at once. The oldest go first.
const MOST_MARKS: usize = 12;
/// Agents that said nothing for this long are no longer listed.
const GONE_AFTER: Duration = Duration::from_secs(15 * 60);

/// A place on the map that an agent pointed out.
#[derive(Clone, Debug)]
pub struct Shown {
    pub id: u64,
    pub mark: Mark,
}

#[derive(Default)]
struct State {
    now: Option<Now>,
    saved: bool,
    marks: Vec<Shown>,
    counted: u64,
    /// By session: the agent's name, and when it last asked for something.
    agents: BTreeMap<String, (String, Instant)>,
}

struct Shared {
    state: Mutex<State>,
    /// Tools take turns. Each may use a lot of the graphics card.
    turn: Mutex<()>,
    ctx: Context,
}

/// Goes on after a panic elsewhere: nothing here is left half done.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    /// What is on screen, once `ready`, or as it is when that takes too long.
    fn wait_until(&self, ready: impl Fn(&State) -> bool) -> Option<Now> {
        let until = Instant::now() + LONGEST_WAIT;
        loop {
            let s = lock(&self.state);
            if ready(&s) || Instant::now() >= until {
                return s.now.clone();
            }
            drop(s);
            self.ctx.request_repaint();
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Window for Shared {
    fn point_out(&self, mark: Mark) {
        let mut s = lock(&self.state);
        s.counted += 1;
        let id = s.counted;
        s.marks.push(Shown { id, mark });
        let extra = s.marks.len().saturating_sub(MOST_MARKS);
        s.marks.drain(..extra);
        self.ctx.request_repaint();
    }

    fn clear_marks(&self, by: &str) -> usize {
        let mut s = lock(&self.state);
        let before = s.marks.len();
        s.marks.retain(|m| m.mark.by != by);
        self.ctx.request_repaint();
        before - s.marks.len()
    }
}

pub struct Server {
    port: u16,
    http: Arc<tiny_http::Server>,
    shared: Arc<Shared>,
}

impl Server {
    /// Starts listening. With a port, only that one will do.
    pub fn start(ctx: &Context, port: Option<u16>) -> Result<Server, String> {
        let ports = port.map_or(PORT..PORT + PORTS, |p| p..p.saturating_add(1));
        let mut problem = String::from("no port to try");
        for port in ports {
            // Only this computer can reach this address.
            match tiny_http::Server::http(("127.0.0.1", port)) {
                Ok(http) => {
                    let port = http.server_addr().to_ip().map_or(port, |a| a.port());
                    let shared = Arc::new(Shared { state: Default::default(), turn: Mutex::new(()), ctx: ctx.clone() });
                    let http = Arc::new(http);
                    for _ in 0..THREADS {
                        let (http, shared) = (http.clone(), shared.clone());
                        std::thread::spawn(move || {
                            while let Ok(request) = http.recv() {
                                answer(&shared, request);
                            }
                        });
                    }
                    return Ok(Server { port, http, shared });
                }
                Err(e) => problem = e.to_string(),
            }
        }
        Err(problem)
    }

    pub fn address(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    /// Call every frame with what is on screen. A place on another map is no longer shown.
    pub fn tell(&self, now: Now, saved: bool) {
        let mut s = lock(&self.shared.state);
        if s.now.as_ref().is_some_and(|n| n.folder != now.folder) {
            s.marks.clear();
        }
        (s.now, s.saved) = (Some(now), saved);
    }

    pub fn marks(&self) -> Vec<Shown> {
        lock(&self.shared.state).marks.clone()
    }

    pub fn close_mark(&self, id: u64) {
        lock(&self.shared.state).marks.retain(|m| m.id != id);
    }

    /// The first place an agent wants the view moved to. Each is returned once.
    pub fn go_to(&self) -> Option<Rect> {
        let mut s = lock(&self.shared.state);
        let m = s.marks.iter_mut().find(|m| m.mark.go)?;
        m.mark.go = false;
        Some(m.mark.area)
    }

    /// The agents heard from lately, the last one first, with how long ago that was.
    pub fn agents(&self) -> Vec<(String, Duration)> {
        let mut s = lock(&self.shared.state);
        s.agents.retain(|_, a| a.1.elapsed() < GONE_AFTER);
        let mut all: BTreeMap<String, Duration> = BTreeMap::new();
        for (name, last) in s.agents.values() {
            let ago = all.entry(name.clone()).or_insert(Duration::MAX);
            *ago = last.elapsed().min(*ago);
        }
        let mut all: Vec<_> = all.into_iter().collect();
        all.sort_by_key(|a| a.1);
        all
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        for _ in 0..THREADS {
            self.http.unblock();
        }
    }
}

fn header<'a>(r: &'a Request, name: &'static str) -> Option<&'a str> {
    r.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}

/// True for this computer's own names, with or without a port.
fn is_local(host: &str) -> bool {
    let name = host.strip_prefix('[').and_then(|h| h.split_once(']')).map_or_else(|| host.split(':').next().unwrap_or_default(), |h| h.0);
    ["127.0.0.1", "localhost", "::1"].iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// Why a request isn't answered. Web pages open in a browser on this computer must not reach the maps:
/// browsers always say which page is asking, and which name they looked up.
fn refusal(r: &Request) -> Option<(u16, &'static str)> {
    if !header(r, "Host").is_some_and(is_local) {
        return Some((403, "only programs on this computer can connect"));
    }
    if header(r, "Origin").is_some_and(|o| !o.split_once("://").is_some_and(|(_, host)| is_local(host))) {
        return Some((403, "web pages can't connect"));
    }
    if r.url().split('?').next() != Some("/mcp") {
        return Some((404, "the address ends in /mcp"));
    }
    match r.method() {
        Method::Post if header(r, "Content-Type").is_some_and(|t| t.split(';').next().unwrap_or_default().trim().eq_ignore_ascii_case("application/json")) => None,
        Method::Post => Some((415, "send application/json")),
        Method::Delete => None,
        // This server never speaks first, so there is no stream to open.
        _ => Some((405, "use POST")),
    }
}

fn send(request: Request, code: u16, body: &str, session: Option<&str>) {
    let head = |name: &str, value: &str| Header::from_bytes(name, value).expect("a plain header");
    let mut response = Response::from_string(body).with_status_code(code).with_header(head("Content-Type", "application/json"));
    if let Some(s) = session {
        response.add_header(head("Mcp-Session-Id", s));
    }
    if code == 405 {
        response.add_header(head("Allow", "POST, DELETE"));
    }
    let _ = request.respond(response); // the agent may have gone meanwhile
}

fn problem(code: i32, text: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": null, "error": { "code": code, "message": text } })
}

fn answer(shared: &Shared, mut request: Request) {
    if let Some((code, why)) = refusal(&request) {
        return send(request, code, &problem(-32600, why).to_string(), None);
    }
    let session = header(&request, "Mcp-Session-Id").map(str::to_owned);
    if *request.method() == Method::Delete {
        lock(&shared.state).agents.remove(&session.unwrap_or_default());
        return send(request, 200, "", None);
    }
    let mut body = vec![];
    if request.as_reader().take(MOST_BYTES as u64 + 1).read_to_end(&mut body).is_err() || body.len() > MOST_BYTES {
        return send(request, 413, &problem(-32600, "that message is too large").to_string(), None);
    }
    let message: Value = match serde_json::from_slice(&body) {
        Ok(m) => m,
        Err(e) => return send(request, 400, &problem(-32700, &e.to_string()).to_string(), None),
    };
    // Older agents may send several at once.
    let (messages, several) = match message {
        Value::Array(list) => (list, true),
        one => (vec![one], false),
    };
    let mut new = None;
    let mut replies = vec![];
    for m in &messages {
        let (who, started) = meet(shared, session.as_deref(), m);
        new = started.or(new);
        replies.extend(reply(shared, m, who));
    }
    if replies.is_empty() {
        return send(request, 202, "", None);
    }
    let body = if several { Value::Array(replies) } else { replies.remove(0) };
    send(request, 200, &body.to_string(), new.as_deref());
}

/// The agent's name, and its new session if it just connected.
/// An unknown session is fine: the editor may have been started again since.
fn meet(shared: &Shared, session: Option<&str>, message: &Value) -> (String, Option<String>) {
    let mut s = lock(&shared.state);
    if message["method"] == "initialize" {
        let info = &message["params"]["clientInfo"];
        let name = info["title"].as_str().or(info["name"].as_str()).unwrap_or_default().trim();
        let name: String = if name.is_empty() { "Agent".into() } else { name.split(['-', '_', ' ']).map(map_core::title).collect::<Vec<_>>().join(" ").chars().take(40).collect() };
        s.counted += 1;
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let id = format!("{time:x}-{}", s.counted);
        s.agents.insert(id.clone(), (name.clone(), Instant::now()));
        shared.ctx.request_repaint();
        return (name, Some(id));
    }
    let session: String = session.unwrap_or_default().chars().take(80).collect();
    // Only one that does something is worth listing without a name.
    if message["method"] == "tools/call" {
        s.agents.entry(session.clone()).or_insert_with(|| ("Agent".into(), Instant::now()));
    }
    let Some(known) = s.agents.get_mut(&session) else { return ("Agent".into(), None) };
    known.1 = Instant::now();
    (known.0.clone(), None)
}

fn reply(shared: &Shared, message: &Value, who: String) -> Option<Value> {
    message.get("id")?;
    let works = message["method"] == "tools/call";
    let _turn = works.then(|| lock(&shared.turn));
    let now = if works { shared.wait_until(|s| s.now.is_some() && s.saved) } else { None };
    let id = message["id"].clone();
    let maps = now.as_ref().and_then(|n| n.folder.parent()).map(Path::to_owned).unwrap_or_default();
    let home = Home { maps, window: Some((shared, now)), who };
    // A mistake in one tool must not end the server.
    let done = catch_unwind(AssertUnwindSafe(|| mcp::reply(&home, message)));
    if works {
        shared.ctx.request_repaint(); // shows a change sooner
    }
    done.unwrap_or_else(|_| Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": "that went wrong inside the editor; nothing was changed by this call unless history shows it" } })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpStream};

    /// Sends a raw request and returns the status, the head and the body.
    fn ask(port: u16, method: &str, heads: &[(&str, &str)], body: &str) -> (u16, String, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let heads: String = heads.iter().map(|(n, v)| format!("{n}: {v}\r\n")).collect();
        write!(s, "{method} /mcp HTTP/1.1\r\n{heads}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        let mut all = String::new();
        s.read_to_string(&mut all).unwrap();
        let (head, body) = all.split_once("\r\n\r\n").unwrap();
        (head.split(' ').nth(1).unwrap().parse().unwrap(), head.to_lowercase(), body.into())
    }

    #[test]
    fn agents_connect_and_web_pages_do_not() {
        let folder = std::env::temp_dir().join(format!("mapmaker-server-{}", std::process::id())).join("isle");
        crate::document::Document::create(&folder, "Isle", map_core::USUAL_SIZE).unwrap();
        let server = Server::start(&Context::default(), Some(0)).unwrap();
        let port = server.port;
        let now = Now { folder: folder.clone(), view: Rect { min: [0.0; 2], max: [800.0, 600.0] }, tool: "Pan".into(), layer: "Land".into(), selected: vec![], pointer: None };
        server.tell(now.clone(), true);

        let host = format!("127.0.0.1:{port}");
        let usual = [("Host", host.as_str()), ("Content-Type", "application/json")];
        let hello = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"test-agent"}}}"#;
        let (code, head, body) = ask(port, "POST", &usual, hello);
        assert_eq!(code, 200, "{body}");
        let session = head.lines().find_map(|l| l.strip_prefix("mcp-session-id: ")).unwrap().to_owned();
        assert_eq!(server.agents()[0].0, "Test Agent");
        assert_eq!(ask(port, "POST", &usual, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).0, 202);

        let heads = [usual[0], usual[1], ("Mcp-Session-Id", session.as_str())];
        let point = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"point_out","arguments":{"at":"100,100,50,50","note":"Look","go":true}}}"#;
        assert_eq!(ask(port, "POST", &heads, point).0, 200);
        let marks = server.marks();
        assert_eq!((marks[0].mark.by.as_str(), marks[0].mark.note.as_str()), ("Test Agent", "Look"));
        assert_eq!((server.go_to().map(|r| r.max), server.go_to()), (Some([150.0, 150.0]), None));

        assert_eq!(ask(port, "GET", &usual, "").0, 405);
        assert_eq!(ask(port, "POST", &usual, "{").0, 400);
        assert_eq!(ask(port, "POST", &[usual[0], ("Content-Type", "text/plain")], hello).0, 415);
        assert_eq!(ask(port, "POST", &[usual[0], usual[1], ("Origin", "https://example.com")], hello).0, 403);
        assert_eq!(ask(port, "POST", &[("Host", "example.com"), usual[1]], hello).0, 403);
        assert_eq!(ask(port, "POST", &[("Host", "localhost.example.com"), usual[1]], hello).0, 403);

        server.tell(Now { folder: folder.with_file_name("other"), ..now }, true);
        assert!(server.marks().is_empty(), "places belong to one map");
        assert_eq!(ask(port, "DELETE", &heads, "").0, 200);
        std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
    }
}
