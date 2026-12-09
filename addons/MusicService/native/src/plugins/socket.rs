use base64::Engine as _;
use mlua::{Lua, Table, UserData, UserDataMethods};
use sha1::{Digest, Sha1};
use std::collections::{HashMap, VecDeque};
use std::io::{Error, Read, Result, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

const AHEAD: usize = 1 << 20;
const FRAME_LIMIT: usize = 64 << 20;
const PIPE_LIMIT: usize = 8 << 20;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const UDP_IDLE: Duration = Duration::from_secs(300);

pub fn accept_key(key: &str) -> String {
    let mut hash = Sha1::new();
    hash.update(key.trim().as_bytes());
    hash.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64::engine::general_purpose::STANDARD.encode(hash.finalize())
}

pub fn handshake(key: &str) -> String {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept_key(key)
    )
}

pub fn write_frame(out: &mut impl Write, op: u8, data: &[u8]) -> Result<()> {
    let mut frame = vec![0x80 | op];
    match data.len() {
        length @ 0..126 => frame.push(length as u8),
        length @ 126..65536 => {
            frame.push(126);
            frame.extend((length as u16).to_be_bytes());
        }
        length => {
            frame.push(127);
            frame.extend((length as u64).to_be_bytes());
        }
    }
    frame.extend(data);
    out.write_all(&frame)
}

pub fn read_frame(input: &mut impl Read) -> Result<(u8, Vec<u8>)> {
    let mut head = [0; 2];
    input.read_exact(&mut head)?;
    let mut length = (head[1] & 127) as usize;
    if length == 126 {
        let mut bytes = [0; 2];
        input.read_exact(&mut bytes)?;
        length = u16::from_be_bytes(bytes) as usize;
    } else if length == 127 {
        let mut bytes = [0; 8];
        input.read_exact(&mut bytes)?;
        length = u64::from_be_bytes(bytes) as usize;
    }
    if head[1] & 128 == 0 || length > FRAME_LIMIT {
        return Err(Error::other("bad frame"));
    }
    let mut mask = [0; 4];
    input.read_exact(&mut mask)?;
    let mut data = vec![0; length];
    input.read_exact(&mut data)?;
    for (index, byte) in data.iter_mut().enumerate() {
        *byte ^= mask[index & 3];
    }
    Ok((head[0] & 15, data))
}

pub fn allowed(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(ip.is_loopback()
        || ip.is_multicast()
        || ip.is_broadcast()
        || a == 0
        || ip.is_link_local()
        || ip.is_private()
        || a == 100 && b & 0xc0 == 64
        || a >= 240
        || a == 198 && b & 0xfe == 18
        || a == 192 && b == 0)
}

pub fn names(host: &str) -> String {
    let Ok(found) = (host, 0).to_socket_addrs() else {
        return String::new();
    };
    found
        .filter_map(|address| match address.ip() {
            IpAddr::V4(ip) => Some(ip.to_string()),
            IpAddr::V6(_) => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn bridge(mut stream: TcpStream, key: &str, what: &str) -> Result<()> {
    stream.set_nodelay(true)?;
    if what == "udp" {
        stream.write_all(handshake(key).as_bytes())?;
        return udp(stream);
    }
    let to = match what.strip_prefix("tcp/").and_then(|target| target.parse().ok()) {
        Some(SocketAddr::V4(address)) if allowed(*address.ip()) => SocketAddr::V4(address),
        _ => return Err(Error::other("destination not allowed")),
    };
    stream.write_all(handshake(key).as_bytes())?;
    tcp(stream, to)
}

fn tcp(mut client: TcpStream, to: SocketAddr) -> Result<()> {
    let Ok(mut remote) = TcpStream::connect_timeout(&to, CONNECT_TIMEOUT) else {
        return write_frame(&mut client, 8, &[]);
    };
    remote.set_nodelay(true)?;
    write_frame(&mut client, 1, b"on")?;
    let out = Arc::new(Mutex::new(client.try_clone()?));
    let due = Arc::new((Mutex::new(0usize), Condvar::new()));
    let (mut reader, writer, pending) = (remote.try_clone()?, out.clone(), due.clone());
    std::thread::Builder::new().name("plugin-net-tcp".into()).spawn(move || {
        let mut buffer = vec![0; 65536];
        loop {
            let read = match reader.read(&mut buffer) {
                Ok(read) if read > 0 => read,
                _ => break,
            };
            let Ok(mut sent) = pending.0.lock() else { break };
            while *sent > AHEAD {
                match pending.1.wait(sent) {
                    Ok(next) => sent = next,
                    Err(_) => return,
                }
            }
            *sent += read;
            drop(sent);
            let Ok(mut socket) = writer.lock() else { break };
            if write_frame(&mut *socket, 2, &buffer[..read]).is_err() {
                break;
            }
        }
        if let Ok(mut socket) = writer.lock() {
            let _ = write_frame(&mut *socket, 8, &[]);
        }
    })?;
    let result = loop {
        match read_frame(&mut client) {
            Ok((0 | 2, data)) => {
                if let Err(error) = remote.write_all(&data) {
                    break Err(error);
                }
            }
            Ok((1, data)) => {
                let read: usize = std::str::from_utf8(&data).ok().and_then(|text| text.parse().ok()).unwrap_or(0);
                if let Ok(mut sent) = due.0.lock() {
                    *sent = sent.saturating_sub(read);
                    due.1.notify_one();
                }
            }
            Ok((9, data)) => {
                if let Ok(mut socket) = out.lock() {
                    write_frame(&mut *socket, 10, &data)?;
                }
            }
            Ok((8, _)) => {
                if let Ok(mut socket) = out.lock() {
                    let _ = write_frame(&mut *socket, 8, &[]);
                }
                break Ok(());
            }
            Ok(_) => {}
            Err(error) => break Err(error),
        }
    };
    if let Ok(mut sent) = due.0.lock() {
        *sent = 0;
        due.1.notify_one();
    }
    let _ = remote.shutdown(Shutdown::Both);
    let _ = client.shutdown(Shutdown::Both);
    result
}

fn udp(mut client: TcpStream) -> Result<()> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    let (receiver, mut out) = (socket.try_clone()?, client.try_clone()?);
    receiver.set_read_timeout(Some(UDP_IDLE))?;
    std::thread::Builder::new().name("plugin-net-udp".into()).spawn(move || {
        let mut buffer = vec![0; 65536];
        while let Ok((read, SocketAddr::V4(from))) = receiver.recv_from(&mut buffer) {
            let mut data = from.ip().octets().to_vec();
            data.extend(from.port().to_be_bytes());
            data.extend(&buffer[..read]);
            if write_frame(&mut out, 2, &data).is_err() {
                break;
            }
        }
        let _ = out.shutdown(Shutdown::Both);
    })?;
    loop {
        match read_frame(&mut client)? {
            (2, data) => {
                if let Some((head, datagram)) = data.split_first_chunk::<6>() {
                    let ip = Ipv4Addr::new(head[0], head[1], head[2], head[3]);
                    if allowed(ip) {
                        let _ = socket.send_to(datagram, (ip, u16::from_be_bytes([head[4], head[5]])));
                    }
                }
            }
            (8, _) => {
                let _ = write_frame(&mut client, 8, &[]);
                let _ = client.shutdown(Shutdown::Both);
                return Ok(());
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct Queue {
    messages: VecDeque<(bool, Vec<u8>)>,
    bytes: usize,
    connected: usize,
}

#[derive(Default)]
pub struct Pipe {
    queue: Mutex<Queue>,
    ready: Condvar,
}

impl Pipe {
    pub(crate) fn push(&self, text: bool, data: Vec<u8>) {
        let mut queue = self.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        queue.bytes += data.len();
        queue.messages.push_back((text, data));
        while queue.bytes > PIPE_LIMIT {
            let Some(index) = queue.messages.iter().position(|(text, _)| !text) else { break };
            if let Some((_, dropped)) = queue.messages.remove(index) {
                queue.bytes -= dropped.len();
            }
        }
        self.ready.notify_all();
    }

    fn connected(&self, change: isize) {
        let mut queue = self.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        queue.connected = queue.connected.saturating_add_signed(change);
        self.ready.notify_all();
    }

    pub(crate) fn read(&self, timeout: Duration) -> Option<(bool, Vec<u8>)> {
        let queue = self.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (mut queue, _) = self
            .ready
            .wait_timeout_while(queue, timeout, |queue| queue.messages.is_empty())
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let message = queue.messages.pop_front()?;
        queue.bytes -= message.1.len();
        Some(message)
    }

    pub fn receive(&self, mut stream: TcpStream, key: &str) -> Result<()> {
        stream.write_all(handshake(key).as_bytes())?;
        self.connected(1);
        let result = loop {
            match read_frame(&mut stream) {
                Ok((1, data)) => self.push(true, data),
                Ok((0 | 2, data)) => self.push(false, data),
                Ok((9, data)) => write_frame(&mut stream, 10, &data)?,
                Ok((8, _)) => {
                    let _ = write_frame(&mut stream, 8, &[]);
                    break Ok(());
                }
                Ok(_) => {}
                Err(error) => break Err(error),
            }
        };
        self.connected(-1);
        let _ = stream.shutdown(Shutdown::Both);
        result
    }
}

pub fn pipe(plugin: &str, name: &str) -> Arc<Pipe> {
    static PIPES: OnceLock<Mutex<HashMap<(String, String), Arc<Pipe>>>> = OnceLock::new();
    PIPES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry((plugin.to_owned(), name.to_owned()))
        .or_default()
        .clone()
}

struct PipeHandle(Arc<Pipe>);

impl UserData for PipeHandle {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("read", |lua, pipe, timeout: Option<f64>| {
            let wait = Duration::from_secs_f64(timeout.unwrap_or(0.0).clamp(0.0, 60.0));
            Ok(match pipe.0.read(wait) {
                Some((text, data)) => (Some(lua.create_string(data)?), text),
                None => (None, false),
            })
        });
        methods.add_method("size", |_, pipe, ()| Ok(pipe.0.queue.lock().map(|queue| queue.bytes).unwrap_or(0)));
        methods.add_method("connected", |_, pipe, ()| Ok(pipe.0.queue.lock().map(|queue| queue.connected > 0).unwrap_or(false)));
    }
}

pub fn install(lua: &Lua, nari: &Table, plugin: &str) -> mlua::Result<()> {
    let plugin = plugin.to_owned();
    nari.set("pipe", lua.create_function(move |_, name: String| Ok(PipeHandle(pipe(&plugin, &name))))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_like_a_browser_sends_them() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        for length in [0, 5, 126, 70000] {
            let data = vec![7; length];
            let mut frame = vec![];
            write_frame(&mut frame, 2, &data).unwrap();
            let head = frame.len() - length;
            frame[1] |= 128;
            let mut masked = frame[..head].to_vec();
            masked.extend([1, 2, 3, 4]);
            masked.extend(data.iter().enumerate().map(|(index, byte)| byte ^ [1, 2, 3, 4][index & 3]));
            assert_eq!(read_frame(&mut &masked[..]).unwrap(), (2, data));
            assert!(read_frame(&mut &frame[..head]).is_err());
        }
    }

    #[test]
    fn only_public_addresses_are_reachable() {
        for (ip, reachable) in [("1.1.1.1", true), ("127.0.0.1", false), ("192.168.1.2", false), ("10.0.0.1", false), ("169.254.169.254", false), ("100.64.0.1", false)] {
            assert_eq!(allowed(ip.parse().unwrap()), reachable, "{ip}");
        }
    }

    #[test]
    fn pipes_keep_order_and_drop_old_audio_first() {
        let pipe = Pipe::default();
        pipe.push(true, b"{\"rate\":48000}".to_vec());
        for _ in 0..3 {
            pipe.push(false, vec![0; PIPE_LIMIT / 2]);
        }
        assert_eq!(pipe.read(Duration::ZERO).map(|(text, _)| text), Some(true));
        let mut audio = 0;
        while pipe.read(Duration::ZERO).is_some() {
            audio += 1;
        }
        assert_eq!(audio, 1);
        assert!(pipe.read(Duration::from_millis(10)).is_none());
    }
}
