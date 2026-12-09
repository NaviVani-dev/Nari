use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::socket::{self, Pipe};

const POLL: Duration = Duration::from_millis(25);
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);
const BODY_LIMIT: usize = 1024 * 1024;
const HEADER_LIMIT: usize = 100;
const HEAD_BYTES_LIMIT: u64 = 64 * 1024;

pub struct Incoming {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: String,
    pub reply: Sender<Outgoing>,
}

pub struct Outgoing {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub then: Then,
}

#[derive(Default)]
pub enum Then {
    #[default]
    Body,
    File(PathBuf),
    Net(String),
    Pipe(Arc<Pipe>),
}

impl Outgoing {
    pub fn text(status: u16, body: &str) -> Self {
        Self { status, headers: Vec::new(), body: body.as_bytes().to_vec(), then: Then::Body }
    }
}

pub struct Server {
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn start(port: u16, deliver: impl Fn(Incoming) -> bool + Clone + Send + 'static) -> std::io::Result<Server> {
    let listener = bind(port)?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::Builder::new().name(format!("plugin-serve-{port}")).spawn(move || {
        while !stopped.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let deliver = deliver.clone();
                    let _ = std::thread::Builder::new().name("plugin-serve-request".into()).spawn(move || answer(stream, deliver));
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(POLL),
                Err(_) => break,
            }
        }
    })?;
    Ok(Server { port, stop })
}

fn bind(port: u16) -> std::io::Result<TcpListener> {
    let mut tries = 0;
    loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && port != 0 && tries < 80 => {
                tries += 1;
                std::thread::sleep(POLL);
            }
            result => return result,
        }
    }
}

fn answer(mut stream: TcpStream, deliver: impl Fn(Incoming) -> bool) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let mut upgrade = None;
    let mut range = None;
    let outgoing = match read(&stream) {
        Some((method, target, headers, body)) => {
            let key = headers.get("sec-websocket-key").cloned();
            range = headers.get("range").cloned();
            let same_origin = headers.get("origin").is_none_or(|origin| {
                headers.get("host").is_some_and(|host| origin == &format!("http://{host}"))
            });
            let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
            let (reply, replies) = channel();
            let incoming = Incoming { method, path: decode(path, false), query: parse_query(query), headers, body, reply };
            let outgoing = if !deliver(incoming) {
                Outgoing::text(503, "the plugin was turned off")
            } else {
                replies.recv_timeout(ANSWER_TIMEOUT).unwrap_or_else(|_| Outgoing::text(504, "the plugin didn't answer"))
            };
            match (outgoing.then, key) {
                (Then::Net(what), _) if what.starts_with("dns/") => Outgoing::text(200, &socket::names(&what[4..])),
                (Then::Net(_) | Then::Pipe(_), _) if !same_origin => Outgoing::text(403, "other sites can't use this server"),
                (Then::Net(_) | Then::Pipe(_), None) => Outgoing::text(400, "expected a WebSocket"),
                (then @ (Then::Net(_) | Then::Pipe(_)), Some(key)) => {
                    upgrade = Some((then, key));
                    Outgoing::text(101, "")
                }
                (Then::File(path), _) => file(&path),
                (Then::Body, _) => Outgoing { then: Then::Body, ..outgoing },
            }
        }
        None => Outgoing::text(400, "bad request"),
    };
    if let Some((then, key)) = upgrade {
        let _ = stream.set_read_timeout(None);
        let _ = match then {
            Then::Net(what) => socket::bridge(stream, &key, &what),
            Then::Pipe(pipe) => pipe.receive(stream, &key),
            _ => Ok(()),
        };
        return;
    }
    let mut outgoing = outgoing;
    let mut part = None;
    let length = match &outgoing.then {
        Then::File(path) => {
            let size = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
            outgoing.headers.push(("Accept-Ranges".into(), "bytes".into()));
            match range.as_deref().map(|range| span(range, size)) {
                Some(Some((start, end))) => {
                    outgoing.status = 206;
                    outgoing.headers.push(("Content-Range".into(), format!("bytes {start}-{end}/{size}")));
                    part = Some((start, end - start + 1));
                    end - start + 1
                }
                Some(None) => {
                    outgoing = Outgoing::text(416, "");
                    outgoing.headers.push(("Content-Range".into(), format!("bytes */{size}")));
                    0
                }
                None => size,
            }
        }
        _ => outgoing.body.len() as u64,
    };
    let mut head = format!("HTTP/1.1 {} {}\r\nContent-Length: {length}\r\nConnection: close\r\n", outgoing.status, reason(outgoing.status));
    if !outgoing.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("content-type")) {
        head.push_str("Content-Type: text/html; charset=utf-8\r\n");
    }
    for (name, value) in &outgoing.headers {
        if !name.contains(['\r', '\n']) && !value.contains(['\r', '\n']) && !name.eq_ignore_ascii_case("content-length") {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    match &outgoing.then {
        Then::File(path) => {
            if let Ok(mut source) = std::fs::File::open(path) {
                let _ = match part {
                    Some((start, count)) => source.seek(SeekFrom::Start(start)).and_then(|_| std::io::copy(&mut source.take(count), &mut stream)),
                    None => std::io::copy(&mut source, &mut stream),
                };
            }
        }
        _ => {
            let _ = stream.write_all(&outgoing.body);
        }
    }
}

fn file(path: &Path) -> Outgoing {
    if !path.is_file() {
        return Outgoing::text(404, "not found");
    }
    let kind = match path.extension().and_then(|extension| extension.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "apk" => "application/vnd.android.package-archive",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    };
    Outgoing { status: 200, headers: vec![("Content-Type".into(), kind.into()), ("Cache-Control".into(), "no-cache".into())], body: Vec::new(), then: Then::File(path.to_path_buf()) }
}

fn span(range: &str, size: u64) -> Option<(u64, u64)> {
    let (from, to) = range.strip_prefix("bytes=")?.split_once('-')?;
    if from.contains(',') || to.contains(',') || size == 0 {
        return None;
    }
    let (start, end) = match (from.trim(), to.trim()) {
        ("", last) => (size.saturating_sub(last.parse().ok()?), size - 1),
        (first, "") => (first.parse().ok()?, size - 1),
        (first, last) => (first.parse().ok()?, last.parse::<u64>().ok()?.min(size - 1)),
    };
    (start <= end && start < size).then_some((start, end))
}

pub(crate) fn read(stream: &TcpStream) -> Option<(String, String, HashMap<String, String>, String)> {
    let mut reader = BufReader::new(stream.take(HEAD_BYTES_LIMIT + BODY_LIMIT as u64));
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_uppercase();
    let target = parts.next()?.to_owned();
    let mut headers = HashMap::new();
    for _ in 0..HEADER_LIMIT {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_lowercase(), value.trim().to_owned());
        }
    }
    let length = headers.get("content-length").and_then(|value| value.parse::<usize>().ok()).unwrap_or(0);
    if length > BODY_LIMIT {
        return None;
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some((method, target, headers, String::from_utf8_lossy(&body).into_owned()))
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(name, true), decode(value, true))
        })
        .collect()
}

fn decode(text: &str, plus_is_space: bool) -> String {
    let bytes = text.as_bytes();
    let hex = |byte: u8| (byte as char).to_digit(16).map(|digit| digit as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%' && index + 2 < bytes.len())
            .then(|| Some(hex(bytes[index + 1])? * 16 + hex(bytes[index + 2])?))
            .flatten();
        match (escaped, bytes[index]) {
            (Some(byte), _) => {
                out.push(byte);
                index += 3;
                continue;
            }
            (None, b'+') if plus_is_space => out.push(b' '),
            (None, byte) => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn reason(status: u16) -> &'static str {
    match status {
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Status",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_byte_ranges() {
        assert_eq!(span("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(span("bytes=900-", 1000), Some((900, 999)));
        assert_eq!(span("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(span("bytes=500-5000", 1000), Some((500, 999)));
        assert_eq!(span("bytes=1000-", 1000), None);
        assert_eq!(span("bytes=0-1,5-9", 1000), None);
    }

    #[test]
    fn serves_requests_through_the_inbox() {
        let (outbox, inbox) = channel();
        let server = start(0, move |incoming| outbox.send(incoming).is_ok()).unwrap();
        let port = server.port;
        assert!(start(port, |_| true).is_err(), "a fixed port that is taken fails");
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream
                .write_all(b"POST /callback%20here?code=a%2Bb&state=x+y HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\nhello")
                .unwrap();
            let mut text = String::new();
            stream.read_to_string(&mut text).unwrap();
            text
        });
        let Ok(incoming) = inbox.recv_timeout(Duration::from_secs(5)) else {
            panic!("no request arrived");
        };
        assert_eq!((incoming.method.as_str(), incoming.path.as_str(), incoming.body.as_str()), ("POST", "/callback here", "hello"));
        assert_eq!(incoming.query.get("code").map(String::as_str), Some("a+b"));
        assert_eq!(incoming.query.get("state").map(String::as_str), Some("x y"));
        incoming
            .reply
            .send(Outgoing { status: 302, headers: vec![("Location".into(), "/done".into())], body: b"bye".to_vec(), then: Then::Body })
            .unwrap();
        let text = client.join().unwrap();
        assert!(text.starts_with("HTTP/1.1 302 Found\r\n") && text.contains("Location: /done") && text.ends_with("bye"), "{text}");
        drop(server);
    }

    #[test]
    fn upgrades_same_origin_websockets_into_pipes() {
        let pipe = socket::pipe("test", "audio");
        let (outbox, inbox) = channel::<Incoming>();
        let answering = pipe.clone();
        std::thread::spawn(move || {
            while let Ok(incoming) = inbox.recv() {
                let then = if incoming.path == "/pcm" { Then::Pipe(answering.clone()) } else { Then::Body };
                let _ = incoming.reply.send(Outgoing { then, ..Outgoing::text(200, "page") });
            }
        });
        let server = start(0, move |incoming| outbox.send(incoming).is_ok()).unwrap();
        let open = |origin: &str| {
            let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
            let request = format!(
                "GET /pcm HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: {origin}\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
                server.port
            );
            stream.write_all(request.as_bytes()).unwrap();
            stream
        };
        let mut foreign = String::new();
        open("https://evil.example").read_to_string(&mut foreign).unwrap();
        assert!(foreign.starts_with("HTTP/1.1 403"), "{foreign}");
        let mut stream = open(&format!("http://127.0.0.1:{}", server.port));
        let mut head = [0; 129];
        stream.read_exact(&mut head).unwrap();
        assert!(String::from_utf8_lossy(&head).contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));
        stream.write_all(&[0x81, 0x80 | 2, 0, 0, 0, 0, b'h', b'i']).unwrap();
        stream.write_all(&[0x82, 0x80 | 3, 1, 1, 1, 1, 0, 1, 2]).unwrap();
        assert_eq!(pipe.read(Duration::from_secs(5)), Some((true, b"hi".to_vec())));
        assert_eq!(pipe.read(Duration::from_secs(5)), Some((false, vec![1, 0, 3])));
    }
}