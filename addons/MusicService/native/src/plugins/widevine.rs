use super::cenc;
use mlua::{Lua, LuaString, Table, UserData, UserDataMethods, Value};
use godot::prelude::*;
use std::path::Path;
use std::sync::mpsc::{channel, Sender};

#[cfg(target_os = "android")]
#[path = "widevine_android.rs"]
mod android;

const INIT_TYPES: [&str; 3] = ["cenc", "keyids", "webm"];

pub struct Sample {
    pub data: Vec<u8>,
    pub key_id: Vec<u8>,
    pub iv: Vec<u8>,
    pub scheme: u32,
    pub pattern: (u32, u32),
    pub subsamples: Vec<(u32, u32)>,
}

enum Command {
    Open { init_type: u32, init_data: Vec<u8>, certificate: Option<Vec<u8>>, reply: Sender<Result<(String, Vec<u8>), String>> },
    Update { session: String, license: Vec<u8>, reply: Sender<Result<Vec<(Vec<u8>, u32)>, String>> },
    Decrypt { samples: Vec<Sample>, reply: Sender<Vec<Result<Vec<u8>, String>>> },
    Close { session: String },
    Stop,
}

fn scheme_of(name: &[u8]) -> Result<u32, String> {
    match name {
        b"cenc" | b"cens" => Ok(1),
        b"cbcs" | b"cbc1" => Ok(2),
        b"none" => Ok(0),
        other => Err(format!("widevine: unknown encryption scheme '{}'", String::from_utf8_lossy(other))),
    }
}

struct Session {
    id: String,
    worker: Sender<Command>,
    challenge: Vec<u8>,
    track: Option<cenc::Track>,
}

impl Session {
    fn decrypt(&self, samples: Vec<Sample>) -> Result<Vec<Result<Vec<u8>, String>>, String> {
        let (reply, answer) = channel();
        self.worker.send(Command::Decrypt { samples, reply }).map_err(|_| "widevine: the module stopped".to_string())?;
        answer.recv().map_err(|_| "widevine: the module stopped".to_string())
    }

    fn decrypt_mp4(&mut self, mut data: Vec<u8>) -> Result<Vec<u8>, String> {
        let jobs = cenc::patch(&mut data, &mut self.track)?;
        let Some(track) = self.track.as_ref() else { return Ok(data) };
        let scheme = scheme_of(&track.scheme)?;
        let samples = jobs
            .iter()
            .map(|job| Sample {
                data: data[job.range.clone()].to_vec(),
                key_id: track.key_id.clone(),
                iv: job.iv.clone(),
                scheme,
                pattern: (track.crypt, track.skip),
                subsamples: job.subsamples.clone(),
            })
            .collect();
        for (job, clear) in jobs.iter().zip(self.decrypt(samples)?) {
            data[job.range.clone()].copy_from_slice(&clear?);
        }
        Ok(data)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.worker.send(Command::Close { session: self.id.clone() });
    }
}

fn bytes_field(table: &Table, key: &str) -> mlua::Result<Vec<u8>> {
    Ok(table.get::<Option<LuaString>>(key)?.map(|text| text.as_bytes().to_vec()).unwrap_or_default())
}

impl UserData for Session {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("challenge", |lua, session, ()| lua.create_string(&session.challenge));
        methods.add_method("update", |lua, session, license: LuaString| {
            let (reply, answer) = channel();
            let sent = session.worker.send(Command::Update { session: session.id.clone(), license: license.as_bytes().to_vec(), reply });
            let result = sent.map_err(|_| "the module stopped".to_string()).and_then(|_| answer.recv().map_err(|_| "the module stopped".to_string())?);
            match result {
                Ok(keys) => {
                    let list = lua.create_table()?;
                    for (id, status) in keys {
                        let key = lua.create_table()?;
                        key.set("id", super::hex(&id))?;
                        key.set("usable", status == 0)?;
                        list.push(key)?;
                    }
                    Ok((Value::Table(list), Value::Nil))
                }
                Err(problem) => Ok((Value::Nil, Value::String(lua.create_string(problem)?))),
            }
        });
        methods.add_method_mut("decrypt_mp4", |lua, session, data: LuaString| {
            let clear = session.decrypt_mp4(data.as_bytes().to_vec()).map_err(mlua::Error::runtime)?;
            lua.create_string(clear)
        });
        methods.add_method("decrypt", |lua, session, (data, spec): (LuaString, Table)| {
            let mut subsamples = Vec::new();
            for pair in spec.get::<Option<Table>>("subsamples")?.map(|list| list.sequence_values::<Table>().collect::<Vec<_>>()).unwrap_or_default() {
                let pair = pair?;
                subsamples.push((pair.get::<u32>(1)?, pair.get::<u32>(2)?));
            }
            let pattern = spec.get::<Option<Table>>("pattern")?;
            let mut iv = bytes_field(&spec, "iv")?;
            iv.resize(16, 0);
            let sample = Sample {
                data: data.as_bytes().to_vec(),
                key_id: bytes_field(&spec, "key_id")?,
                iv,
                scheme: scheme_of(spec.get::<Option<String>>("scheme")?.unwrap_or_else(|| "cenc".into()).as_bytes()).map_err(mlua::Error::runtime)?,
                pattern: pattern.map(|pair| Ok::<_, mlua::Error>((pair.get::<u32>(1)?, pair.get::<u32>(2)?))).transpose()?.unwrap_or((0, 0)),
                subsamples,
            };
            let result = session.decrypt(vec![sample]).map_err(mlua::Error::runtime)?.pop().unwrap_or_else(|| Err("nothing came back".into()));
            lua.create_string(result.map_err(mlua::Error::runtime)?)
        });
    }
}

#[cfg_attr(target_os = "android", allow(unreachable_code, unused_variables))]
fn open(lua: &Lua, spec: Table) -> mlua::Result<(Value, Value)> {
    let init_type = spec.get::<Option<String>>("type")?.unwrap_or_else(|| "cenc".into());
    let Some(init_type) = INIT_TYPES.iter().position(|name| *name == init_type) else {
        return Err(mlua::Error::runtime("nari.widevine(): type is cenc, keyids or webm"));
    };
    let init_data = bytes_field(&spec, "init_data")?;
    #[cfg(target_os = "android")]
    return android::open(lua, init_data);
    let certificate = spec.get::<Option<LuaString>>("certificate")?.map(|text| text.as_bytes().to_vec());
    let failed = |problem: String| -> mlua::Result<(Value, Value)> { Ok((Value::Nil, Value::String(lua.create_string(problem)?))) };
    let worker = match host::worker() {
        Ok(worker) => worker,
        Err(problem) => return failed(problem),
    };
    let (reply, answer) = channel();
    if worker.send(Command::Open { init_type: init_type as u32, init_data, certificate, reply }).is_err() {
        return failed("the Widevine module stopped".into());
    }
    match answer.recv() {
        Ok(Ok((id, challenge))) => Ok((Value::UserData(lua.create_userdata(Session { id, worker, challenge, track: None })?), Value::Nil)),
        Ok(Err(problem)) => failed(problem),
        Err(_) => failed("the Widevine module stopped".into()),
    }
}

pub fn shutdown() {
    host::shutdown();
}

pub fn install(lua: &Lua, nari: &Table, info: &super::Info) -> mlua::Result<()> {
    let policy = info.policy.clone();
    nari.set(
        "widevine",
        lua.create_function(move |lua, spec: Table| {
            policy.require_network("nari.widevine()")?;
            open(lua, spec)
        })?,
    )
}

#[derive(GodotClass)]
#[class(base = RefCounted, init)]
pub struct WidevineModule {}

#[godot_api]
impl WidevineModule {
    #[func]
    fn supported() -> bool {
        cfg!(not(target_os = "ios"))
    }

    #[func]
    fn from_system() -> bool {
        cfg!(target_os = "android")
    }

    #[func]
    fn platform() -> VarDictionary {
        let mut found = VarDictionary::new();
        if let Some((os, platform, arch, folder, file)) = host::PLATFORM {
            found.set("os", os);
            found.set("platform", platform);
            found.set("arch", arch);
            found.set("folder", folder);
            found.set("file", file);
        }
        found
    }

    #[func]
    fn refuse(problem: GString) {
        host::refuse(problem.to_string());
    }

    #[func]
    fn activate(path: GString) -> GString {
        GString::from(host::activate(Path::new(&path.to_string())).err().unwrap_or_default().as_str())
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
mod host {
    pub const PLATFORM: Option<(&str, &str, &str, &str, &str)> = None;

    const MISSING: &str = "Widevine is not available on this device";

    pub fn activate(_path: &std::path::Path) -> Result<(), String> {
        #[cfg(target_os = "android")]
        if super::android::supported() {
            return Ok(());
        }
        Err(MISSING.into())
    }

    pub fn refuse(_problem: String) {}

    pub fn shutdown() {}

    pub fn worker() -> Result<std::sync::mpsc::Sender<super::Command>, String> {
        Err(MISSING.into())
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod host {
    use super::{Command, Sample};
    use std::collections::{HashMap, VecDeque};
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
    use std::sync::{Condvar, Mutex};
    use std::time::{Duration, Instant, SystemTime};

    const KEY_SYSTEM: &str = "com.widevine.alpha";
    const INTERFACE: i32 = 10;
    const PROMISE_WAIT: Duration = Duration::from_secs(15);
    const IDLE: Duration = Duration::from_secs(3600);

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub const PLATFORM: Option<(&str, &str, &str, &str, &str)> = Some(("linux", "Linux", "x64", "linux_x64", "libwidevinecdm.so"));
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    pub const PLATFORM: Option<(&str, &str, &str, &str, &str)> = Some(("linux", "Linux", "arm64", "linux_arm64", "libwidevinecdm.so"));
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub const PLATFORM: Option<(&str, &str, &str, &str, &str)> = Some(("win", "Windows", "x64", "win_x64", "widevinecdm.dll"));
    #[cfg(all(windows, target_arch = "aarch64"))]
    pub const PLATFORM: Option<(&str, &str, &str, &str, &str)> = Some(("win", "Windows", "arm64", "win_arm64", "widevinecdm.dll"));
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    pub const PLATFORM: Option<(&str, &str, &str, &str, &str)> = Some(("mac", "Mac OS X", "x64", "mac_x64", "libwidevinecdm.dylib"));
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub const PLATFORM: Option<(&str, &str, &str, &str, &str)> = Some(("mac", "Mac OS X", "arm64", "mac_arm64", "libwidevinecdm.dylib"));

    static WORKER: Mutex<Option<(PathBuf, Sender<Command>)>> = Mutex::new(None);
    static ACTIVATED: Condvar = Condvar::new();
    static REFUSED: Mutex<Option<String>> = Mutex::new(None);
    static RUNNING: Mutex<Vec<(Sender<Command>, std::thread::JoinHandle<()>)>> = Mutex::new(Vec::new());

    pub fn shutdown() {
        WORKER.lock().unwrap_or_else(|poison| poison.into_inner()).take();
        for (sender, handle) in RUNNING.lock().unwrap_or_else(|poison| poison.into_inner()).drain(..) {
            let _ = sender.send(Command::Stop);
            let _ = handle.join();
        }
    }

    pub fn refuse(problem: String) {
        let _slot = WORKER.lock().unwrap_or_else(|poison| poison.into_inner());
        *REFUSED.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(problem);
        ACTIVATED.notify_all();
    }
    const READY_WAIT: Duration = Duration::from_secs(180);

    pub fn activate(path: &Path) -> Result<(), String> {
        let mut slot = WORKER.lock().unwrap_or_else(|poison| poison.into_inner());
        if slot.as_ref().is_some_and(|(active, _)| active == path) {
            return Ok(());
        }
        let owned = path.to_path_buf();
        let (sender, receiver) = channel();
        let (ready, started) = channel();
        let handle = std::thread::Builder::new()
            .name("widevine".into())
            .spawn(move || match Cdm::load(&owned) {
                Ok(mut cdm) => {
                    let _ = ready.send(Ok(()));
                    cdm.serve(receiver);
                }
                Err(problem) => {
                    let _ = ready.send(Err(problem));
                }
            })
            .map_err(|error| error.to_string())?;
        started.recv().map_err(|_| "the Widevine thread stopped".to_string())??;
        RUNNING.lock().unwrap_or_else(|poison| poison.into_inner()).push((sender.clone(), handle));
        *slot = Some((path.to_path_buf(), sender));
        *REFUSED.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
        ACTIVATED.notify_all();
        Ok(())
    }

    pub fn worker() -> Result<Sender<Command>, String> {
        let slot = WORKER.lock().unwrap_or_else(|poison| poison.into_inner());
        let refused = || REFUSED.lock().unwrap_or_else(|poison| poison.into_inner()).clone();
        let (slot, _) = ACTIVATED.wait_timeout_while(slot, READY_WAIT, |slot| slot.is_none() && refused().is_none()).unwrap_or_else(|poison| poison.into_inner());
        if slot.is_none() {
            if let Some(problem) = refused() {
                return Err(problem);
            }
        }
        slot.as_ref()
            .map(|(_, sender)| sender.clone())
            .ok_or_else(|| "Widevine isn't ready: the plugin must call nari.widevine_ready() and the user must accept".to_string())
    }

    type Ptr = *mut c_void;

    struct Vtable<const N: usize>([*const (); N]);
    unsafe impl<const N: usize> Sync for Vtable<N> {}

    #[repr(C)]
    struct InputBuffer {
        data: *const u8,
        data_size: u32,
        scheme: u32,
        key_id: *const u8,
        key_id_size: u32,
        _pad1: u32,
        iv: *const u8,
        iv_size: u32,
        _pad2: u32,
        subsamples: *const u32,
        num_subsamples: u32,
        _pad3: u32,
        crypt: u32,
        skip: u32,
        timestamp: i64,
    }

    #[repr(C)]
    struct KeyInformation {
        key_id: *const u8,
        key_id_size: u32,
        status: u32,
        system_code: u32,
    }

    const _: () = assert!(std::mem::size_of::<InputBuffer>() == 80 && std::mem::size_of::<KeyInformation>() == 24);

    enum Promise {
        Done,
        Session(String),
        Failed(String),
    }

    #[derive(Default)]
    struct State {
        initialized: Option<bool>,
        promises: HashMap<u32, Promise>,
        messages: HashMap<String, Vec<u8>>,
        keys: HashMap<String, Vec<(Vec<u8>, u32)>>,
        timers: Vec<(Instant, usize)>,
        later: VecDeque<Box<dyn FnOnce()>>,
    }

    #[repr(C)]
    struct Object<T> {
        vtable: *const usize,
        inner: T,
    }

    struct BufferData {
        bytes: Vec<u8>,
        size: u32,
    }

    struct BlockData {
        buffer: *mut Object<BufferData>,
        timestamp: i64,
    }

    unsafe fn state<'a>(host: *mut Object<*mut State>) -> &'a mut State {
        &mut *(*host).inner
    }

    unsafe fn text(data: *const u8, size: u32) -> Vec<u8> {
        if data.is_null() || size == 0 {
            return Vec::new();
        }
        std::slice::from_raw_parts(data, size as usize).to_vec()
    }

    unsafe fn session_name(data: *const u8, size: u32) -> String {
        String::from_utf8_lossy(&text(data, size)).into_owned()
    }

    extern "C" fn ignore(_: Ptr) {}

    extern "C" fn buffer_destroy(this: *mut Object<BufferData>) {
        unsafe { drop(Box::from_raw(this)) }
    }
    extern "C" fn buffer_capacity(this: *mut Object<BufferData>) -> u32 {
        unsafe { (*this).inner.bytes.len() as u32 }
    }
    extern "C" fn buffer_data(this: *mut Object<BufferData>) -> *mut u8 {
        unsafe { (*this).inner.bytes.as_mut_ptr() }
    }
    extern "C" fn buffer_set_size(this: *mut Object<BufferData>, size: u32) {
        unsafe { (*this).inner.size = size }
    }
    extern "C" fn buffer_size(this: *mut Object<BufferData>) -> u32 {
        unsafe { (*this).inner.size }
    }
    static BUFFER: Vtable<7> = Vtable([
        buffer_destroy as *const (),
        buffer_capacity as *const (),
        buffer_data as *const (),
        buffer_set_size as *const (),
        buffer_size as *const (),
        ignore as *const (),
        ignore as *const (),
    ]);

    extern "C" fn block_set_buffer(this: *mut Object<BlockData>, buffer: *mut Object<BufferData>) {
        unsafe { (*this).inner.buffer = buffer }
    }
    extern "C" fn block_buffer(this: *mut Object<BlockData>) -> *mut Object<BufferData> {
        unsafe { (*this).inner.buffer }
    }
    extern "C" fn block_set_timestamp(this: *mut Object<BlockData>, timestamp: i64) {
        unsafe { (*this).inner.timestamp = timestamp }
    }
    extern "C" fn block_timestamp(this: *mut Object<BlockData>) -> i64 {
        unsafe { (*this).inner.timestamp }
    }
    static BLOCK: Vtable<6> = Vtable([
        block_set_buffer as *const (),
        block_buffer as *const (),
        block_set_timestamp as *const (),
        block_timestamp as *const (),
        ignore as *const (),
        ignore as *const (),
    ]);

    extern "C" fn file_open(this: *mut Object<(Ptr, *mut State)>, _name: *const u8, _size: u32) {
        let (client, state) = unsafe { (*this).inner };
        unsafe { &mut *state }.later.push_back(Box::new(move || unsafe {
            let call: extern "C" fn(Ptr, u32) = std::mem::transmute(*(*(client as *const *const usize)));
            call(client, 2);
        }));
    }
    extern "C" fn file_read(_: Ptr) {}
    extern "C" fn file_write(_: Ptr, _: *const u8, _: u32) {}
    extern "C" fn file_close(this: *mut Object<(Ptr, *mut State)>) {
        unsafe { drop(Box::from_raw(this)) }
    }
    static FILE: Vtable<6> = Vtable([file_open as *const (), file_read as *const (), file_write as *const (), file_close as *const (), ignore as *const (), ignore as *const ()]);

    type Host = Object<*mut State>;

    extern "C" fn host_allocate(_: *mut Host, capacity: u32) -> *mut Object<BufferData> {
        Box::into_raw(Box::new(Object { vtable: BUFFER.0.as_ptr() as *const usize, inner: BufferData { bytes: vec![0; capacity as usize], size: 0 } }))
    }
    extern "C" fn host_set_timer(this: *mut Host, delay: i64, context: Ptr) {
        unsafe { state(this) }.timers.push((Instant::now() + Duration::from_millis(delay.max(0) as u64), context as usize));
    }
    extern "C" fn host_wall_time(_: *mut Host) -> f64 {
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|time| time.as_secs_f64()).unwrap_or(0.0)
    }
    extern "C" fn host_initialized(this: *mut Host, success: bool) {
        unsafe { state(this) }.initialized = Some(success);
    }
    extern "C" fn host_key_status(this: *mut Host, promise: u32, _status: u32) {
        unsafe { state(this) }.promises.insert(promise, Promise::Done);
    }
    extern "C" fn host_new_session(this: *mut Host, promise: u32, id: *const u8, size: u32) {
        let name = unsafe { session_name(id, size) };
        unsafe { state(this) }.promises.insert(promise, Promise::Session(name));
    }
    extern "C" fn host_resolve(this: *mut Host, promise: u32) {
        unsafe { state(this) }.promises.insert(promise, Promise::Done);
    }
    extern "C" fn host_reject(this: *mut Host, promise: u32, exception: u32, code: u32, message: *const u8, size: u32) {
        let message = unsafe { session_name(message, size) };
        unsafe { state(this) }.promises.insert(promise, Promise::Failed(format!("{message} (exception {exception}, code {code})")));
    }
    extern "C" fn host_message(this: *mut Host, id: *const u8, size: u32, _kind: u32, message: *const u8, length: u32) {
        let (name, body) = unsafe { (session_name(id, size), text(message, length)) };
        unsafe { state(this) }.messages.insert(name, body);
    }
    extern "C" fn host_keys(this: *mut Host, id: *const u8, size: u32, _more: bool, keys: *const KeyInformation, count: u32) {
        let name = unsafe { session_name(id, size) };
        let list = (0..count as usize)
            .map(|index| unsafe {
                let key = &*keys.add(index);
                (text(key.key_id, key.key_id_size), key.status)
            })
            .collect();
        unsafe { state(this) }.keys.insert(name, list);
    }
    extern "C" fn host_expiration(_: *mut Host, _: *const u8, _: u32, _: f64) {}
    extern "C" fn host_closed(_: *mut Host, _: *const u8, _: u32) {}
    extern "C" fn host_platform_challenge(_: *mut Host, _: *const u8, _: u32, _: *const u8, _: u32) {}
    extern "C" fn host_enable_protection(_: *mut Host, _: u32) {}
    extern "C" fn host_query_protection(this: *mut Host) {
        let cdm = CDM.with(|cdm| cdm.get());
        unsafe { state(this) }.later.push_back(Box::new(move || unsafe {
            let call: extern "C" fn(Ptr, u32, u32, u32) = slot(cdm, 17);
            call(cdm, 0, 1 << 1, 0);
        }));
    }
    extern "C" fn host_deferred(_: *mut Host, _: u32, _: u32) {}
    extern "C" fn host_file(this: *mut Host, client: Ptr) -> Ptr {
        let state = unsafe { (*this).inner };
        Box::into_raw(Box::new(Object { vtable: FILE.0.as_ptr() as *const usize, inner: (client, state) })) as Ptr
    }
    extern "C" fn host_storage_id(this: *mut Host, version: u32) {
        let cdm = CDM.with(|cdm| cdm.get());
        unsafe { state(this) }.later.push_back(Box::new(move || unsafe {
            let call: extern "C" fn(Ptr, u32, *const u8, u32) = slot(cdm, 18);
            call(cdm, version, std::ptr::null(), 0);
        }));
    }
    static HOST: Vtable<20> = Vtable([
        host_allocate as *const (),
        host_set_timer as *const (),
        host_wall_time as *const (),
        host_initialized as *const (),
        host_key_status as *const (),
        host_new_session as *const (),
        host_resolve as *const (),
        host_reject as *const (),
        host_message as *const (),
        host_keys as *const (),
        host_expiration as *const (),
        host_closed as *const (),
        host_platform_challenge as *const (),
        host_enable_protection as *const (),
        host_query_protection as *const (),
        host_deferred as *const (),
        host_file as *const (),
        host_storage_id as *const (),
        ignore as *const (),
        ignore as *const (),
    ]);

    thread_local! {
        static CDM: std::cell::Cell<Ptr> = const { std::cell::Cell::new(std::ptr::null_mut()) };
    }

    unsafe fn slot<T: Copy>(object: Ptr, index: usize) -> T {
        let table = *(object as *const *const usize);
        std::mem::transmute_copy(&*table.add(index))
    }

    extern "C" fn get_host(version: i32, user_data: Ptr) -> Ptr {
        if version == INTERFACE { user_data } else { std::ptr::null_mut() }
    }

    struct Cdm {
        _library: std::mem::ManuallyDrop<libloading::Library>,
        cdm: Ptr,
        state: *mut State,
        _host: Box<Host>,
        next: u32,
    }

    impl Cdm {
        fn load(path: &Path) -> Result<Self, String> {
            let library = unsafe { libloading::Library::new(path) }.map_err(|error| format!("the Widevine module didn't load: {error}"))?;
            let state = Box::into_raw(Box::<State>::default());
            let mut host = Box::new(Object { vtable: HOST.0.as_ptr() as *const usize, inner: state });
            let cdm = unsafe {
                let initialize: libloading::Symbol<extern "C" fn()> = library.get(b"InitializeCdmModule_4").map_err(|error| error.to_string())?;
                initialize();
                let create: libloading::Symbol<extern "C" fn(i32, *const u8, u32, extern "C" fn(i32, Ptr) -> Ptr, Ptr) -> Ptr> =
                    library.get(b"CreateCdmInstance").map_err(|error| error.to_string())?;
                create(INTERFACE, KEY_SYSTEM.as_ptr(), KEY_SYSTEM.len() as u32, get_host, &mut *host as *mut Host as Ptr)
            };
            if cdm.is_null() {
                return Err("the Widevine module refused to start".into());
            }
            CDM.with(|slot| slot.set(cdm));
            let mut loaded = Self { _library: std::mem::ManuallyDrop::new(library), cdm, state, _host: host, next: 0 };
            unsafe {
                let initialize: extern "C" fn(Ptr, bool, bool, bool) = slot(cdm, 0);
                initialize(cdm, false, false, false);
            }
            let deadline = Instant::now() + PROMISE_WAIT;
            while loaded.state().initialized.is_none() && Instant::now() < deadline {
                loaded.pump(Duration::from_millis(10));
            }
            match loaded.state().initialized {
                Some(true) => Ok(loaded),
                _ => Err("the Widevine module didn't initialize".into()),
            }
        }

        fn state(&mut self) -> &mut State {
            unsafe { &mut *self.state }
        }

        fn pump(&mut self, wait: Duration) {
            while let Some(job) = self.state().later.pop_front() {
                job();
            }
            let now = Instant::now();
            let (due, waiting): (Vec<_>, Vec<_>) = self.state().timers.drain(..).partition(|(when, _)| *when <= now);
            self.state().timers = waiting;
            for (_, context) in due {
                unsafe {
                    let expired: extern "C" fn(Ptr, Ptr) = slot(self.cdm, 8);
                    expired(self.cdm, context as Ptr);
                }
            }
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
        }

        fn promise(&mut self, call: impl FnOnce(Ptr, u32)) -> Result<Option<String>, String> {
            self.next += 1;
            let id = self.next;
            call(self.cdm, id);
            let deadline = Instant::now() + PROMISE_WAIT;
            loop {
                match self.state().promises.remove(&id) {
                    Some(Promise::Done) => return Ok(None),
                    Some(Promise::Session(name)) => return Ok(Some(name)),
                    Some(Promise::Failed(problem)) => return Err(format!("Widevine refused: {problem}")),
                    None if Instant::now() > deadline => return Err("Widevine didn't answer".into()),
                    None => self.pump(Duration::from_millis(5)),
                }
            }
        }

        fn open(&mut self, init_type: u32, init_data: &[u8], certificate: Option<Vec<u8>>) -> Result<(String, Vec<u8>), String> {
            if let Some(certificate) = certificate {
                self.promise(|cdm, id| unsafe {
                    let call: extern "C" fn(Ptr, u32, *const u8, u32) = slot(cdm, 2);
                    call(cdm, id, certificate.as_ptr(), certificate.len() as u32);
                })?;
            }
            let session = self
                .promise(|cdm, id| unsafe {
                    let call: extern "C" fn(Ptr, u32, u32, u32, *const u8, u32) = slot(cdm, 3);
                    call(cdm, id, 0, init_type, init_data.as_ptr(), init_data.len() as u32);
                })?
                .ok_or("Widevine opened no session")?;
            self.pump(Duration::ZERO);
            let challenge = self.state().messages.remove(&session).ok_or("Widevine made no license request")?;
            Ok((session, challenge))
        }

        fn update(&mut self, session: &str, license: &[u8]) -> Result<Vec<(Vec<u8>, u32)>, String> {
            self.promise(|cdm, id| unsafe {
                let call: extern "C" fn(Ptr, u32, *const u8, u32, *const u8, u32) = slot(cdm, 5);
                call(cdm, id, session.as_ptr(), session.len() as u32, license.as_ptr(), license.len() as u32);
            })?;
            self.pump(Duration::ZERO);
            Ok(self.state().keys.get(session).cloned().unwrap_or_default())
        }

        fn close(&mut self, session: &str) {
            let _ = self.promise(|cdm, id| unsafe {
                let call: extern "C" fn(Ptr, u32, *const u8, u32) = slot(cdm, 6);
                call(cdm, id, session.as_ptr(), session.len() as u32);
            });
            self.state().keys.remove(session);
            self.state().messages.remove(session);
        }

        fn decrypt(&mut self, sample: &Sample) -> Result<Vec<u8>, String> {
            let subsamples: Vec<u32> = sample.subsamples.iter().flat_map(|(clear, cipher)| [*clear, *cipher]).collect();
            let input = InputBuffer {
                data: sample.data.as_ptr(),
                data_size: sample.data.len() as u32,
                scheme: sample.scheme,
                key_id: sample.key_id.as_ptr(),
                key_id_size: sample.key_id.len() as u32,
                _pad1: 0,
                iv: sample.iv.as_ptr(),
                iv_size: sample.iv.len() as u32,
                _pad2: 0,
                subsamples: if subsamples.is_empty() { std::ptr::null() } else { subsamples.as_ptr() },
                num_subsamples: sample.subsamples.len() as u32,
                _pad3: 0,
                crypt: sample.pattern.0,
                skip: sample.pattern.1,
                timestamp: 0,
            };
            let mut block = Object { vtable: BLOCK.0.as_ptr() as *const usize, inner: BlockData { buffer: std::ptr::null_mut(), timestamp: 0 } };
            let status = unsafe {
                let call: extern "C" fn(Ptr, *const InputBuffer, *mut Object<BlockData>) -> u32 = slot(self.cdm, 9);
                call(self.cdm, &input, &mut block)
            };
            let buffer = block.inner.buffer;
            let clear = (!buffer.is_null()).then(|| unsafe {
                let data = &(*buffer).inner;
                let clear = data.bytes[..data.size as usize].to_vec();
                buffer_destroy(buffer);
                clear
            });
            match (status, clear) {
                (0, Some(clear)) if clear.len() == sample.data.len() => Ok(clear),
                (0, _) => Err("Widevine returned a sample of the wrong size".into()),
                (2, _) => Err("Widevine has no key for this sample".into()),
                (status, _) => Err(format!("Widevine couldn't decrypt the sample (status {status})")),
            }
        }

        fn serve(&mut self, receiver: Receiver<Command>) {
            loop {
                let wait = self.state().timers.iter().map(|(when, _)| when.saturating_duration_since(Instant::now())).min().unwrap_or(IDLE);
                match receiver.recv_timeout(wait) {
                    Ok(Command::Open { init_type, init_data, certificate, reply }) => {
                        let _ = reply.send(self.open(init_type, &init_data, certificate));
                    }
                    Ok(Command::Update { session, license, reply }) => {
                        let _ = reply.send(self.update(&session, &license));
                    }
                    Ok(Command::Decrypt { samples, reply }) => {
                        let _ = reply.send(samples.iter().map(|sample| self.decrypt(sample)).collect());
                    }
                    Ok(Command::Close { session }) => self.close(&session),
                    Ok(Command::Stop) => return,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                self.pump(Duration::ZERO);
            }
        }
    }

    impl Drop for Cdm {
        fn drop(&mut self) {
            unsafe {
                let destroy: extern "C" fn(Ptr) = slot(self.cdm, 19);
                destroy(self.cdm);
            }
        }
    }
}
