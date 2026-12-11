use super::thread::Message;
use super::{Inbox, Info};
use mlua::{Lua, LuaString, Table, Value};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

#[cfg(not(target_os = "ios"))]
mod jit;
#[cfg(any(target_os = "ios", test))]
mod interp;

const STOP_GRACE: Duration = Duration::from_secs(5);
const WARM_FILE: &str = "warm.json";
const WARM_MESSAGE: &str = "warm.message";
const WARM_WAIT: Duration = Duration::from_secs(90);
const MOST_COMPILERS: usize = 4;

fn compilers() -> usize {
    std::thread::available_parallelism().map_or(1, |count| (count.get() / 4).clamp(1, MOST_COMPILERS))
}

fn lower_priority() {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 10);
    }
}
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const WRITE_TIMEOUT: Duration = Duration::from_secs(20);
const MEMORY_DEFAULT: u64 = 256;
const MEMORY_MOST: u64 = 4096;

pub const FAILED: i32 = -1;
pub const DENIED: i32 = -2;
pub const MISSING: i32 = -3;
pub const TOO_SMALL: i32 = -4;

const MESSAGE: i32 = 1;
const CONNECTED: i32 = 2;
const DATA: i32 = 3;
const CLOSED: i32 = 4;
const RESOLVED: i32 = 5;
const STOP: i32 = 6;
const LINKED: i32 = 7;
const SUSPEND: i32 = 8;

static MODULES: AtomicU64 = AtomicU64::new(1);

pub enum Note {
    Message(Vec<u8>),
    Exit(Option<String>),
}

#[derive(Clone)]
pub enum Sink {
    Main(Sender<Inbox>),
    Thread(Sender<Message>, Sender<Inbox>),
    Held(Arc<Hold>),
}

impl Sink {
    fn note(&self, key: u64, note: Note) {
        match self {
            Sink::Main(inbox) => {
                let _ = inbox.send(Inbox::Wasm(key, note));
            }
            Sink::Thread(thread, _) => {
                let _ = thread.send(Message::Wasm(key, note));
            }
            Sink::Held(hold) => {
                let mut held = hold.lock();
                match &held.target {
                    _ if held.dropped => {}
                    Some(target) => target.note(key, note),
                    None => held.notes.push((key, note)),
                }
            }
        }
    }

    fn log(&self, level: &str, text: String) {
        let inbox = match self {
            Sink::Main(inbox) | Sink::Thread(_, inbox) => inbox,
            Sink::Held(hold) => {
                let mut held = hold.lock();
                match &held.target {
                    _ if held.dropped => {}
                    Some(target) => target.log(level, text),
                    None => held.logs.push((level.to_owned(), text)),
                }
                return;
            }
        };
        let _ = inbox.send(Inbox::Log(level.to_owned(), text));
    }
}

#[derive(Default)]
pub struct Hold(Mutex<Held>);

#[derive(Default)]
struct Held {
    target: Option<Sink>,
    notes: Vec<(u64, Note)>,
    logs: Vec<(String, String)>,
    dropped: bool,
}

impl Hold {
    fn lock(&self) -> std::sync::MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn attach(&self, sink: Sink) {
        let mut held = self.lock();
        for (level, text) in held.logs.drain(..) {
            sink.log(&level, text);
        }
        for (key, note) in held.notes.drain(..) {
            sink.note(key, note);
        }
        held.target = Some(sink);
    }

    fn drop_all(&self) {
        let mut held = self.lock();
        held.dropped = true;
        held.notes.clear();
        held.logs.clear();
        held.target = None;
    }
}

struct Event {
    kind: i32,
    handle: u32,
    data: Vec<u8>,
}

#[derive(Default)]
pub struct Queue {
    events: Mutex<VecDeque<Event>>,
    ready: Condvar,
    stopping: AtomicBool,
}

pub enum Taken {
    Event(i32, u32, Vec<u8>),
    TooBig(u32, usize),
    Nothing,
}

impl Queue {
    fn push(&self, kind: i32, handle: u32, data: Vec<u8>) {
        self.events.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push_back(Event { kind, handle, data });
        self.ready.notify_one();
    }

    pub fn take(&self, timeout: f64, capacity: usize) -> Taken {
        let mut events = self.events.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if events.is_empty() && timeout != 0.0 {
            events = if timeout < 0.0 {
                self.ready.wait_while(events, |events| events.is_empty()).unwrap_or_else(|poisoned| poisoned.into_inner())
            } else {
                let wait = Duration::from_secs_f64((timeout / 1000.0).min(86_400.0));
                self.ready.wait_timeout_while(events, wait, |events| events.is_empty()).unwrap_or_else(|poisoned| poisoned.into_inner()).0
            };
        }
        match events.front() {
            None => Taken::Nothing,
            Some(event) if event.data.len() > capacity => Taken::TooBig(event.handle, event.data.len()),
            Some(_) => {
                let event = events.pop_front().expect("the queue has an event");
                Taken::Event(event.kind, event.handle, event.data)
            }
        }
    }
}

enum Writer {
    Plain(TcpStream),
    Tls(Arc<Mutex<rustls::ClientConnection>>, TcpStream, Vec<u8>),
}

struct Roots {
    data: PathBuf,
    cache: PathBuf,
    plugin: PathBuf,
}

pub struct Host {
    key: u64,
    plugin: String,
    roots: Roots,
    network: bool,
    queue: Arc<Queue>,
    sink: Sink,
    next: u32,
    sockets: Arc<Mutex<HashMap<u32, Writer>>>,
    files: HashMap<u32, File>,
    mapped: std::collections::HashSet<(u64, u64)>,
    started: Instant,
    pub cache: PathBuf,
}

fn inside(path: &str) -> Option<(&str, PathBuf)> {
    let (root, rest) = path.split_once('/').unwrap_or((path, ""));
    let mut relative = PathBuf::new();
    for part in rest.split('/').filter(|part| !part.is_empty()) {
        if part.contains('\\') || part.contains(':') || part == "." || part == ".." {
            return None;
        }
        relative.push(part);
    }
    matches!(Path::new(&relative).components().next(), None | Some(Component::Normal(_))).then_some((root, relative))
}

fn public(address: &SocketAddr) -> bool {
    match address.ip() {
        IpAddr::V4(ip) => super::socket::allowed(ip),
        IpAddr::V6(_) => false,
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(unix)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buffer, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buffer, offset)
}

#[cfg(unix)]
fn write_at(file: &File, bytes: &[u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, offset)
}

#[cfg(windows)]
fn write_at(file: &File, mut bytes: &[u8], mut offset: u64) -> std::io::Result<()> {
    while !bytes.is_empty() {
        let written = std::os::windows::fs::FileExt::seek_write(file, bytes, offset)?;
        bytes = &bytes[written..];
        offset += written as u64;
    }
    Ok(())
}

fn millis(time: std::time::SystemTime) -> f64 {
    time.duration_since(std::time::UNIX_EPOCH).map(|since| since.as_secs_f64() * 1000.0).unwrap_or(0.0)
}

impl Host {
    fn handle(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        self.next
    }

    fn path(&self, path: &[u8], writes: bool) -> Result<PathBuf, i32> {
        let path = std::str::from_utf8(path).map_err(|_| DENIED)?;
        let (root, relative) = inside(path).ok_or(DENIED)?;
        let base = match (root, writes) {
            ("data", _) => &self.roots.data,
            ("cache", _) => &self.roots.cache,
            ("plugin", false) => &self.roots.plugin,
            _ => return Err(DENIED),
        };
        Ok(base.join(relative))
    }

    pub fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    pub fn wall(&self) -> f64 {
        millis(std::time::SystemTime::now())
    }

    pub fn log(&self, level: i32, bytes: &[u8]) {
        self.sink.log(if level == 0 { "log" } else { "warn" }, text(bytes));
    }

    pub fn send(&self, bytes: &[u8]) {
        self.sink.note(self.key, Note::Message(bytes.to_vec()));
    }

    pub fn queue(&self) -> &Queue {
        &self.queue
    }

    pub fn pipe(&self, name: &[u8], bytes: &[u8], is_text: bool) -> i32 {
        super::socket::pipe(&self.plugin, &text(name)).push(is_text, bytes.to_vec());
        0
    }

    pub fn resolve(&mut self, host: &[u8]) -> i32 {
        if !self.network {
            return DENIED;
        }
        let handle = self.handle();
        let host = text(host);
        let queue = self.queue.clone();
        std::thread::spawn(move || {
            let found: Vec<String> = (host.as_str(), 0)
                .to_socket_addrs()
                .map(|addresses| addresses.filter(public).map(|address| address.ip().to_string()).collect())
                .unwrap_or_default();
            queue.push(RESOLVED, handle, found.join(" ").into_bytes());
        });
        handle as i32
    }

    pub fn connect(&mut self, host: &[u8], port: i32, tls: bool) -> i32 {
        if !self.network {
            return DENIED;
        }
        let Ok(port) = u16::try_from(port) else {
            return FAILED;
        };
        let handle = self.handle();
        let host = text(host);
        let queue = self.queue.clone();
        let sockets = self.sockets.clone();
        std::thread::spawn(move || match open(&host, port, tls) {
            Ok((writer, reader)) => {
                sockets.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(handle, writer);
                queue.push(CONNECTED, handle, Vec::new());
                let problem = pump(reader, handle, &queue);
                if sockets.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&handle).is_some() {
                    queue.push(CLOSED, handle, problem.unwrap_or_default().into_bytes());
                }
            }
            Err(problem) => queue.push(CLOSED, handle, problem.into_bytes()),
        });
        handle as i32
    }

    pub fn write(&mut self, handle: u32, bytes: &[u8]) -> i32 {
        let mut sockets = self.sockets.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(writer) = sockets.get_mut(&handle) else {
            return FAILED;
        };
        let written = match writer {
            Writer::Plain(stream) => stream.write_all(bytes),
            Writer::Tls(connection, stream, _) => {
                let mut connection = connection.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                connection.writer().write_all(bytes).and_then(|()| send_tls(&mut connection, stream))
            }
        };
        match written {
            Ok(()) => bytes.len() as i32,
            Err(_) => FAILED,
        }
    }

    pub fn close(&mut self, handle: u32) {
        if let Some(writer) = self.sockets.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&handle) {
            match writer {
                Writer::Plain(stream) | Writer::Tls(_, stream, _) => {
                    let _ = stream.shutdown(Shutdown::Both);
                }
            }
        }
    }

    pub fn peer(&self, handle: u32) -> Result<Vec<u8>, i32> {
        match self.sockets.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&handle) {
            Some(Writer::Tls(_, _, peer)) => Ok(peer.clone()),
            Some(Writer::Plain(_)) => Err(MISSING),
            None => Err(FAILED),
        }
    }

    pub fn open(&mut self, path: &[u8], flags: i32) -> i32 {
        let writes = flags & 2 != 0;
        let path = match self.path(path, writes) {
            Ok(path) => path,
            Err(code) => return code,
        };
        if flags & 4 != 0 {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let opened = std::fs::OpenOptions::new()
            .read(flags & 1 != 0 || !writes)
            .write(writes)
            .create(writes && flags & 4 != 0)
            .truncate(writes && flags & 8 != 0)
            .open(&path);
        match opened {
            Ok(file) => {
                let handle = self.handle();
                self.files.insert(handle, file);
                handle as i32
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => MISSING,
            Err(_) => FAILED,
        }
    }

    pub fn read(&self, handle: u32, offset: i64, buffer: &mut [u8]) -> i32 {
        let Some(file) = self.files.get(&handle) else {
            return FAILED;
        };
        let mut filled = 0;
        while filled < buffer.len() {
            match read_at(file, &mut buffer[filled..], offset.max(0) as u64 + filled as u64) {
                Ok(0) => break,
                Ok(count) => filled += count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return FAILED,
            }
        }
        filled as i32
    }

    pub fn write_file(&self, handle: u32, offset: i64, bytes: &[u8]) -> i32 {
        match self.files.get(&handle).map(|file| write_at(file, bytes, offset.max(0) as u64)) {
            Some(Ok(())) => bytes.len() as i32,
            _ => FAILED,
        }
    }

    pub fn size(&self, handle: u32) -> i64 {
        self.files.get(&handle).and_then(|file| file.metadata().ok()).map(|meta| meta.len() as i64).unwrap_or(FAILED as i64)
    }

    pub fn resize(&self, handle: u32, size: i64) -> i32 {
        if let Some(file) = self.files.get(&handle) {
            if self.is_mapped(file) && file.metadata().map(|meta| (size.max(0) as u64) < meta.len()).unwrap_or(true) {
                return DENIED;
            }
        }
        match self.files.get(&handle).map(|file| file.set_len(size.max(0) as u64)) {
            Some(Ok(())) => 0,
            _ => FAILED,
        }
    }

    pub fn flush(&self, handle: u32) -> i32 {
        match self.files.get(&handle).map(File::sync_data) {
            Some(Ok(())) => 0,
            _ => FAILED,
        }
    }

    pub fn set_time(&self, handle: u32, time: f64) -> i32 {
        let Some(file) = self.files.get(&handle) else {
            return FAILED;
        };
        let when = std::time::UNIX_EPOCH + Duration::from_secs_f64(time.max(0.0) / 1000.0);
        match file.set_times(std::fs::FileTimes::new().set_modified(when)) {
            Ok(()) => 0,
            Err(_) => FAILED,
        }
    }

    pub fn shut(&mut self, handle: u32) {
        self.files.remove(&handle);
    }

    pub fn remove(&self, path: &[u8]) -> i32 {
        let path = match self.path(path, true) {
            Ok(path) => path,
            Err(code) => return code,
        };
        let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        match removed {
            Ok(()) => 0,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => MISSING,
            Err(_) => FAILED,
        }
    }

    pub fn rename(&self, from: &[u8], to: &[u8]) -> i32 {
        let (from, to) = match (self.path(from, true), self.path(to, true)) {
            (Ok(from), Ok(to)) => (from, to),
            (Err(code), _) | (_, Err(code)) => return code,
        };
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::rename(&from, &to) {
            Ok(()) => 0,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => MISSING,
            Err(_) => FAILED,
        }
    }

    pub fn mkdir(&self, path: &[u8]) -> i32 {
        match self.path(path, true).map(std::fs::create_dir_all) {
            Ok(Ok(())) => 0,
            Ok(Err(_)) => FAILED,
            Err(code) => code,
        }
    }

    pub fn info(&self, path: &[u8]) -> Result<(i64, f64, i32), i32> {
        let path = self.path(path, false)?;
        let meta = std::fs::metadata(path).map_err(|error| if error.kind() == std::io::ErrorKind::NotFound { MISSING } else { FAILED })?;
        let time = meta.modified().map(millis).unwrap_or(0.0);
        Ok((meta.len() as i64, time, if meta.is_dir() { 2 } else { 1 }))
    }

    pub fn list(&self, path: &[u8]) -> Result<Vec<u8>, i32> {
        let path = self.path(path, false)?;
        let entries = std::fs::read_dir(path).map_err(|error| if error.kind() == std::io::ErrorKind::NotFound { MISSING } else { FAILED })?;
        let mut out = String::new();
        for entry in entries.flatten() {
            out.push_str(&entry.file_name().to_string_lossy());
            if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                out.push('/');
            }
            out.push('\n');
        }
        Ok(out.into_bytes())
    }
}

fn open(host: &str, port: u16, tls: bool) -> Result<(Writer, Box<dyn FnMut(&mut [u8]) -> std::io::Result<usize> + Send>), String> {
    let mut last = format!("couldn't find {host}");
    let mut connected = None;
    for address in (host, port).to_socket_addrs().map_err(|error| error.to_string())? {
        if !public(&address) {
            last = format!("{host} isn't a public address");
            continue;
        }
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(stream) => {
                connected = Some(stream);
                break;
            }
            Err(error) => last = error.to_string(),
        }
    }
    let raw = connected.ok_or(last)?;
    let _ = raw.set_nodelay(true);
    let _ = raw.set_write_timeout(Some(WRITE_TIMEOUT));
    let reader = raw.try_clone().map_err(|error| error.to_string())?;
    if !tls {
        let mut reader = reader;
        return Ok((Writer::Plain(raw), Box::new(move |buffer| reader.read(buffer))));
    }
    let name = rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|error| error.to_string())?;
    let mut connection = rustls::ClientConnection::new(super::tcp::tls_config(), name).map_err(|error| error.to_string())?;
    let mut socket = reader;
    socket.set_read_timeout(Some(CONNECT_TIMEOUT)).map_err(|error| error.to_string())?;
    while connection.is_handshaking() {
        connection.complete_io(&mut socket).map_err(|error| error.to_string())?;
    }
    socket.set_read_timeout(None).map_err(|error| error.to_string())?;
    let peer = peer_info(&connection);
    let shared = Arc::new(Mutex::new(connection));
    let reading = shared.clone();
    let sending = raw.try_clone().map_err(|error| error.to_string())?;
    let mut incoming = vec![0; 64 * 1024];
    let (mut start, mut end) = (0, 0);
    let read = move |buffer: &mut [u8]| loop {
        {
            let mut connection = reading.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            while start < end {
                match connection.read_tls(&mut &incoming[start..end]) {
                    Ok(0) | Err(_) => break,
                    Ok(used) => start += used,
                }
                if let Err(error) = connection.process_new_packets() {
                    let _ = send_tls(&mut connection, &sending);
                    return Err(std::io::Error::other(error));
                }
            }
            send_tls(&mut connection, &sending)?;
            match connection.reader().read(buffer) {
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                other => return other,
            }
        }
        if start < end {
            return Err(std::io::Error::other("TLS data couldn't be processed"));
        }
        start = 0;
        end = socket.read(&mut incoming)?;
        if end == 0 {
            return Ok(0);
        }
    };
    Ok((Writer::Tls(shared, raw, peer), Box::new(read)))
}

fn send_tls(connection: &mut rustls::ClientConnection, mut stream: &TcpStream) -> std::io::Result<()> {
    while connection.wants_write() {
        connection.write_tls(&mut stream)?;
    }
    Ok(())
}

fn peer_info(connection: &rustls::ClientConnection) -> Vec<u8> {
    let protocol = match connection.protocol_version() {
        Some(rustls::ProtocolVersion::TLSv1_3) => "TLSv1.3".to_owned(),
        Some(rustls::ProtocolVersion::TLSv1_2) => "TLSv1.2".to_owned(),
        other => format!("{other:?}"),
    };
    let cipher = connection.negotiated_cipher_suite().map(|suite| format!("{:?}", suite.suite()).replacen("TLS13_", "TLS_", 1)).unwrap_or_default();
    let mut out = Vec::new();
    let certificates = connection.peer_certificates().unwrap_or_default();
    for item in [protocol.as_bytes(), cipher.as_bytes()].into_iter().chain(certificates.iter().map(|certificate| certificate.as_ref())) {
        out.extend_from_slice(&(item.len() as u32).to_le_bytes());
        out.extend_from_slice(item);
    }
    out
}

fn pump(mut read: Box<dyn FnMut(&mut [u8]) -> std::io::Result<usize> + Send>, handle: u32, queue: &Queue) -> Option<String> {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match read(&mut buffer) {
            Ok(0) => return None,
            Ok(count) => queue.push(DATA, handle, buffer[..count].to_vec()),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Some(error.to_string()),
        }
        if queue.stopping.load(Ordering::Relaxed) {
            return None;
        }
    }
}

fn file_key(file: &File) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        file.metadata().ok().map(|meta| (meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        None
    }
}

impl Host {
    fn is_mapped(&self, file: &File) -> bool {
        file_key(file).is_some_and(|key| self.mapped.contains(&key))
    }

    pub fn map(&mut self, memory: &mut [u8], handle: u32, offset: i64, at: i32, len: i32) -> i32 {
        let Some(file) = self.files.get(&handle) else {
            return FAILED;
        };
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as usize;
            let (Ok(at), Ok(len), Ok(offset)) = (usize::try_from(at as u32), usize::try_from(len as u32), u64::try_from(offset)) else {
                return FAILED;
            };
            let Ok(size) = file.metadata().map(|meta| meta.len()) else {
                return FAILED;
            };
            let base = memory.as_mut_ptr() as usize;
            let length = len.div_ceil(page) * page;
            let fits = at.checked_add(length).is_some_and(|end| end <= memory.len());
            let backed = offset.checked_add(len as u64).is_some_and(|end| end <= size);
            if len == 0 || !fits || !backed || (base + at) % page != 0 || offset % page as u64 != 0 {
                return FAILED;
            }
            let mapped = unsafe {
                libc::mmap(
                    (base + at) as *mut libc::c_void,
                    length,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_FIXED,
                    file.as_raw_fd(),
                    offset as libc::off_t,
                )
            };
            if mapped == libc::MAP_FAILED {
                return FAILED;
            }
            if let Some(key) = file_key(file) {
                self.mapped.insert(key);
            }
            0
        }
        #[cfg(not(unix))]
        {
            let _ = (file, memory, offset, at, len);
            FAILED
        }
    }
}

pub fn discard_mapped(memory: &mut [u8], at: i32, len: i32) {
    #[cfg(unix)]
    {
        let (Ok(at), Ok(len)) = (usize::try_from(at as u32), usize::try_from(len as u32)) else {
            return;
        };
        let Some(end) = at.checked_add(len).filter(|end| *end <= memory.len()) else {
            return;
        };
        let page = 64 * 1024;
        let base = memory.as_mut_ptr() as usize;
        let first = (base + at).div_ceil(page) * page;
        let last = (base + end) / page * page;
        if last > first {
            unsafe {
                libc::mmap(
                    first as *mut libc::c_void,
                    last - first,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_FIXED | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                );
            }
        }
    }
    #[cfg(not(unix))]
    discard(memory, at, len);
}

pub fn discard(memory: &mut [u8], at: i32, len: i32) {
    #[cfg(unix)]
    {
        let (Ok(at), Ok(len)) = (usize::try_from(at as u32), usize::try_from(len as u32)) else {
            return;
        };
        let Some(end) = at.checked_add(len).filter(|end| *end <= memory.len()) else {
            return;
        };
        let page = 64 * 1024;
        let base = memory.as_mut_ptr() as usize;
        let first = (base + at).div_ceil(page) * page;
        let last = (base + end) / page * page;
        if last > first {
            unsafe {
                libc::madvise(first as *mut libc::c_void, last - first, libc::MADV_DONTNEED);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (memory, at, len);
    }
}

pub fn slice(memory: &[u8], at: i32, len: i32) -> Option<&[u8]> {
    let at = at as u32 as usize;
    memory.get(at..at.checked_add(len as u32 as usize)?)
}

pub fn slice_mut(memory: &mut [u8], at: i32, len: i32) -> Option<&mut [u8]> {
    let at = at as u32 as usize;
    memory.get_mut(at..at.checked_add(len as u32 as usize)?)
}

pub struct Handle {
    queue: Arc<Queue>,
    kill: Arc<dyn Fn() + Send + Sync>,
    first: Option<First>,
}

enum First {
    Record(Launch),
    Expect(Vec<u8>, Launch, Arc<Hold>),
}

#[derive(Clone)]
struct Launch {
    plugin: String,
    data: PathBuf,
    folder: PathBuf,
    path: PathBuf,
    memory: u64,
    network: bool,
}

impl Launch {
    fn cache(&self) -> PathBuf {
        self.data.join(".cache").join(&self.plugin)
    }

    fn run(&self, key: u64, bytes: Vec<u8>, queue: Arc<Queue>, sink: Sink) -> Arc<dyn Fn() + Send + Sync> {
        let cache = self.cache();
        let live = Live::new(queue.clone());
        let host = Host {
            key,
            plugin: self.plugin.clone(),
            roots: Roots { data: self.data.join(&self.plugin), cache: cache.join("files"), plugin: self.folder.clone() },
            network: self.network,
            queue: queue.clone(),
            sink: sink.clone(),
            next: 0,
            sockets: Arc::default(),
            files: HashMap::new(),
            mapped: Default::default(),
            started: Instant::now(),
            cache: cache.join("code"),
        };
        start(Start {
            bytes,
            host,
            memory: self.memory,
            name: format!("wasm-{}", self.plugin),
            done: Box::new(move |problem| {
                let _live = live;
                queue.stopping.store(true, Ordering::Relaxed);
                sink.note(key, Note::Exit(problem));
            }),
        })
    }

    fn save(&self, first: &[u8]) {
        let cache = self.cache();
        let record = serde_json::json!({ "path": self.path, "folder": self.folder, "memory": self.memory, "network": self.network });
        let _ = std::fs::create_dir_all(&cache);
        let _ = std::fs::write(cache.join(WARM_MESSAGE), first);
        let _ = std::fs::write(cache.join(WARM_FILE), record.to_string());
    }

    fn forget(&self) {
        let _ = std::fs::remove_file(self.cache().join(WARM_FILE));
    }

    fn same(&self, other: &Launch) -> bool {
        self.path == other.path && self.memory == other.memory && self.network == other.network && self.folder == other.folder
    }
}

struct Warm {
    launch: Launch,
    first: Vec<u8>,
    key: u64,
    queue: Arc<Queue>,
    kill: Arc<dyn Fn() + Send + Sync>,
    hold: Arc<Hold>,
}

static WARM: LazyLock<Mutex<HashMap<String, Warm>>> = LazyLock::new(Mutex::default);

fn warm_list() -> std::sync::MutexGuard<'static, HashMap<String, Warm>> {
    WARM.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn retire(warm: Warm) {
    warm.hold.drop_all();
    drop(Handle { queue: warm.queue, kill: warm.kill, first: None });
}

pub fn warm(data: &Path, ids: &[String]) {
    for id in ids {
        let cache = data.join(".cache").join(id);
        let Some(record) = std::fs::read_to_string(cache.join(WARM_FILE)).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) else {
            continue;
        };
        let (Some(path), Some(folder), Some(memory), Some(network)) = (record["path"].as_str(), record["folder"].as_str(), record["memory"].as_u64(), record["network"].as_bool()) else {
            continue;
        };
        let launch = Launch { plugin: id.clone(), data: data.to_owned(), folder: PathBuf::from(folder), path: PathBuf::from(path), memory: memory.clamp(1, MEMORY_MOST), network };
        let inside = launch.path.starts_with(data.join(id)) || launch.path.starts_with(&launch.folder);
        if !inside || warm_list().contains_key(id) {
            continue;
        }
        let (Ok(first), Ok(bytes)) = (std::fs::read(cache.join(WARM_MESSAGE)), std::fs::read(&launch.path)) else {
            continue;
        };
        let key = MODULES.fetch_add(1, Ordering::Relaxed);
        let queue = Arc::new(Queue::default());
        queue.push(MESSAGE, 0, first.clone());
        let hold = Arc::new(Hold::default());
        let kill = launch.run(key, bytes, queue.clone(), Sink::Held(hold.clone()));
        warm_list().insert(id.clone(), Warm { launch, first, key, queue, kill, hold });
        let id = id.clone();
        std::thread::spawn(move || {
            std::thread::sleep(WARM_WAIT);
            let mut list = warm_list();
            if list.get(&id).is_some_and(|warm| warm.key == key) {
                let warm = list.remove(&id).expect("checked above");
                drop(list);
                warm.launch.forget();
                retire(warm);
            }
        });
    }
}

#[cfg(test)]
pub fn warming(id: &str) -> bool {
    warm_list().contains_key(id)
}

fn claim(launch: &Launch) -> Option<Warm> {
    let warm = warm_list().remove(&launch.plugin)?;
    if warm.launch.same(launch) && !warm.queue.stopping.load(Ordering::Relaxed) {
        return Some(warm);
    }
    retire(warm);
    None
}

impl Handle {
    fn send(&self, bytes: Vec<u8>) {
        self.queue.push(MESSAGE, 0, bytes);
    }

    fn deliver(&mut self, key: u64, bytes: Vec<u8>, sink: &Sink) {
        match self.first.take() {
            None => self.send(bytes),
            Some(First::Record(launch)) => {
                launch.save(&bytes);
                self.send(bytes);
            }
            Some(First::Expect(expected, _, _)) if expected == bytes => {}
            Some(First::Expect(_, launch, hold)) => {
                hold.drop_all();
                let Ok(code) = std::fs::read(&launch.path) else {
                    return self.send(bytes);
                };
                let queue = Arc::new(Queue::default());
                let kill = launch.run(key, code, queue.clone(), sink.clone());
                drop(std::mem::replace(self, Handle { queue, kill, first: None }));
                launch.save(&bytes);
                self.send(bytes);
            }
        }
    }

    fn stop(&self) {
        if self.queue.stopping.swap(true, Ordering::Relaxed) {
            return;
        }
        self.queue.push(STOP, 0, Vec::new());
        let kill = self.kill.clone();
        std::thread::spawn(move || {
            std::thread::sleep(STOP_GRACE);
            kill();
        });
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop();
    }
}

static LIVE: LazyLock<(Mutex<Vec<Arc<Queue>>>, Condvar)> = LazyLock::new(Default::default);

struct Live(Arc<Queue>);

impl Live {
    fn new(queue: Arc<Queue>) -> Self {
        LIVE.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(queue.clone());
        Live(queue)
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        LIVE.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).retain(|queue| !Arc::ptr_eq(queue, &self.0));
        LIVE.1.notify_all();
    }
}

pub fn running() -> bool {
    !LIVE.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).is_empty()
}

pub fn stop_all() {
    for queue in LIVE.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter() {
        if !queue.stopping.swap(true, Ordering::Relaxed) {
            queue.push(STOP, 0, Vec::new());
        }
    }
}

pub fn suspend() {
    for queue in LIVE.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter() {
        if !queue.stopping.load(Ordering::Relaxed) {
            queue.push(SUSPEND, 0, Vec::new());
        }
    }
}

pub fn settle(wait: Duration) {
    stop_all();
    let deadline = Instant::now() + wait;
    let mut live = LIVE.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while !live.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        live = LIVE.1.wait_timeout(live, left).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
    }
}

#[derive(Default)]
struct Modules(HashMap<u64, Handle>);

pub struct Start {
    pub bytes: Vec<u8>,
    pub host: Host,
    pub memory: u64,
    pub name: String,
    pub done: Box<dyn FnOnce(Option<String>) + Send>,
}

use crate::storage::release_memory;

fn interpreted() -> bool {
    cfg!(target_os = "ios") || cfg!(test) && std::env::var_os("NARI_WASM_INTERPRETER").is_some()
}

#[cfg(target_os = "ios")]
fn start(start: Start) -> Arc<dyn Fn() + Send + Sync> {
    interp::start(start)
}

#[cfg(not(target_os = "ios"))]
fn start(start: Start) -> Arc<dyn Fn() + Send + Sync> {
    #[cfg(test)]
    if interpreted() {
        return interp::start(start);
    }
    jit::start(start)
}

pub fn install(lua: &Lua, info: &Info, sink: Sink) -> mlua::Result<()> {
    lua.set_app_data(Modules::default());
    let globals = lua.globals();
    let starting = info.clone();
    let stopping = info.clone();
    let resend = sink.clone();
    globals.set("__nari_wasm_engine", if interpreted() { "interpreter" } else { "jit" })?;
    globals.set(
        "__nari_wasm_start",
        lua.create_function(move |lua, (file, options): (String, Option<Table>)| {
            let info = &starting;
            let (root, relative) = inside(&file).map(|(root, relative)| (root.to_owned(), relative)).ok_or_else(|| mlua::Error::runtime(format!("nari.wasm(): '{file}' isn't a plain path")))?;
            let path = match root.as_str() {
                "data" => info.data.join(&info.id).join(&relative),
                _ => info.folder.join(&file),
            };
            info.policy.check(&path.to_string_lossy(), false).map_err(mlua::Error::runtime)?;
            let bytes = std::fs::read(&path).map_err(|error| mlua::Error::runtime(format!("nari.wasm(): can't read '{file}': {error}")))?;
            let memory = match &options {
                Some(options) => options.get::<Option<u64>>("memory")?.unwrap_or(MEMORY_DEFAULT),
                None => MEMORY_DEFAULT,
            }
            .clamp(1, MEMORY_MOST);
            let launch = Launch { plugin: info.id.clone(), data: info.data.clone(), folder: info.folder.clone(), path: path.clone(), memory, network: info.policy.network };
            if let Some(warm) = claim(&launch) {
                warm.hold.attach(sink.clone());
                let handle = Handle { queue: warm.queue, kill: warm.kill, first: Some(First::Expect(warm.first, launch, warm.hold)) };
                lua.app_data_mut::<Modules>().ok_or_else(|| mlua::Error::runtime("the plugin stopped"))?.0.insert(warm.key, handle);
                return Ok(warm.key);
            }
            let key = MODULES.fetch_add(1, Ordering::Relaxed);
            let queue = Arc::new(Queue::default());
            let kill = launch.run(key, bytes, queue.clone(), sink.clone());
            lua.app_data_mut::<Modules>().ok_or_else(|| mlua::Error::runtime("the plugin stopped"))?.0.insert(key, Handle { queue, kill, first: Some(First::Record(launch)) });
            Ok(key)
        })?,
    )?;
    globals.set(
        "__nari_wasm_send",
        lua.create_function(move |lua, (key, bytes): (u64, LuaString)| {
            if let Some(mut modules) = lua.app_data_mut::<Modules>() {
                if let Some(handle) = modules.0.get_mut(&key) {
                    handle.deliver(key, bytes.as_bytes().to_vec(), &resend);
                }
            }
            Ok(())
        })?,
    )?;
    globals.set(
        "__nari_wasm_stop",
        lua.create_function(move |lua, key: u64| {
            if let Some(mut modules) = lua.app_data_mut::<Modules>() {
                modules.0.remove(&key);
            }
            Launch { plugin: stopping.id.clone(), data: stopping.data.clone(), folder: PathBuf::new(), path: PathBuf::new(), memory: 0, network: false }.forget();
            Ok(())
        })?,
    )?;
    Ok(())
}

pub fn deliver(lua: &Lua, key: u64, note: Note) -> mlua::Result<()> {
    let event: mlua::Function = lua.globals().get("__nari_wasm_event")?;
    match note {
        Note::Message(bytes) => event.call::<()>((key, "message", lua.create_string(bytes)?)),
        Note::Exit(problem) => {
            if let Some(mut modules) = lua.app_data_mut::<Modules>() {
                modules.0.remove(&key);
            }
            let problem = match problem {
                Some(problem) => Value::String(lua.create_string(problem)?),
                None => Value::Nil,
            };
            event.call::<()>((key, "exit", problem))
        }
    }
}
