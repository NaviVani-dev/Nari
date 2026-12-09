use super::{discard, discard_mapped, slice, slice_mut, Host, Start, Taken, FAILED, LINKED, MISSING, TOO_SMALL};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub struct State {
    host: Host,
    memory: Option<Memory>,
    linker: Option<Linker<State>>,
    limits: StoreLimits,
    links: Links,
}

#[derive(Default)]
struct Links {
    next: u32,
    pending: HashSet<u32>,
    ready: Arc<Mutex<HashMap<u32, Result<Module, String>>>>,
    worker: Option<std::sync::mpsc::Sender<(u32, Vec<u8>)>>,
}

fn link(caller: &mut Caller<'_, State>, module: Result<Module, String>) -> i32 {
    let Some(linker) = caller.data().linker.clone() else {
        return FAILED;
    };
    match module.and_then(|module| instantiate(&linker, &mut *caller, &module).map_err(|error| error.to_string())) {
        Ok(_) => 1,
        Err(error) => {
            caller.data().host.log(1, format!("code_link: {error}").as_bytes());
            FAILED
        }
    }
}

fn split<'a>(caller: &'a mut Caller<'_, State>) -> Option<(&'a mut [u8], &'a mut State)> {
    let memory = caller.data().memory?;
    Some(memory.data_and_store_mut(caller))
}

fn bytes(caller: &mut Caller<'_, State>, at: i32, len: i32) -> Option<Vec<u8>> {
    let (memory, _) = split(caller)?;
    slice(memory, at, len).map(<[u8]>::to_vec)
}

fn put(memory: &mut [u8], at: i32, data: &[u8]) -> bool {
    match slice_mut(memory, at, data.len() as i32) {
        Some(target) => {
            target.copy_from_slice(data);
            true
        }
        None => false,
    }
}

fn register(linker: &mut Linker<State>) -> Res<()> {
    linker.func_wrap("nari", "log", |mut caller: Caller<'_, State>, level: i32, at: i32, len: i32| {
        if let Some(text) = bytes(&mut caller, at, len) {
            caller.data().host.log(level, &text);
        }
    })?;
    linker.func_wrap("nari", "now", |caller: Caller<'_, State>| caller.data().host.now())?;
    linker.func_wrap("nari", "wall", |caller: Caller<'_, State>| caller.data().host.wall())?;
    linker.func_wrap("nari", "random", |mut caller: Caller<'_, State>, at: i32, len: i32| {
        if let Some((memory, _)) = split(&mut caller) {
            if let Some(target) = slice_mut(memory, at, len) {
                for chunk in target.chunks_mut(8) {
                    let value = rand::random::<u64>().to_le_bytes();
                    chunk.copy_from_slice(&value[..chunk.len()]);
                }
            }
        }
    })?;
    linker.func_wrap("nari", "send", |mut caller: Caller<'_, State>, at: i32, len: i32| {
        if let Some(data) = bytes(&mut caller, at, len) {
            caller.data().host.send(&data);
        }
    })?;
    linker.func_wrap("nari", "wait", |mut caller: Caller<'_, State>, timeout: f64, buffer: i32, capacity: i32, info: i32| -> i32 {
        let Some((memory, state)) = split(&mut caller) else {
            return FAILED;
        };
        match state.host.queue().take(timeout, capacity.max(0) as usize) {
            Taken::Nothing => 0,
            Taken::TooBig(handle, len) => {
                let mut out = [0u8; 8];
                out[..4].copy_from_slice(&handle.to_le_bytes());
                out[4..].copy_from_slice(&(len as u32).to_le_bytes());
                put(memory, info, &out);
                TOO_SMALL
            }
            Taken::Event(kind, handle, data) => {
                let mut out = [0u8; 8];
                out[..4].copy_from_slice(&handle.to_le_bytes());
                out[4..].copy_from_slice(&(data.len() as u32).to_le_bytes());
                if !put(memory, buffer, &data) || !put(memory, info, &out) {
                    return FAILED;
                }
                kind
            }
        }
    })?;
    linker.func_wrap("nari", "dns_resolve", |mut caller: Caller<'_, State>, at: i32, len: i32| -> i32 {
        match bytes(&mut caller, at, len) {
            Some(host) => caller.data_mut().host.resolve(&host),
            None => FAILED,
        }
    })?;
    linker.func_wrap("nari", "tcp_connect", |mut caller: Caller<'_, State>, at: i32, len: i32, port: i32, tls: i32| -> i32 {
        match bytes(&mut caller, at, len) {
            Some(host) => caller.data_mut().host.connect(&host, port, tls != 0),
            None => FAILED,
        }
    })?;
    linker.func_wrap("nari", "tcp_write", |mut caller: Caller<'_, State>, socket: i32, at: i32, len: i32| -> i32 {
        let Some((memory, state)) = split(&mut caller) else {
            return FAILED;
        };
        match slice(memory, at, len) {
            Some(data) => state.host.write(socket as u32, data),
            None => FAILED,
        }
    })?;
    linker.func_wrap("nari", "tcp_close", |mut caller: Caller<'_, State>, socket: i32| caller.data_mut().host.close(socket as u32))?;
    linker.func_wrap("nari", "tls_peer", |mut caller: Caller<'_, State>, socket: i32, buffer: i32, capacity: i32| -> i32 {
        let Some((memory, state)) = split(&mut caller) else {
            return FAILED;
        };
        match state.host.peer(socket as u32) {
            Ok(peer) => {
                if peer.len() <= capacity.max(0) as usize && !put(memory, buffer, &peer) {
                    return FAILED;
                }
                peer.len() as i32
            }
            Err(code) => code,
        }
    })?;
    linker.func_wrap("nari", "file_open", |mut caller: Caller<'_, State>, at: i32, len: i32, flags: i32| -> i32 {
        match bytes(&mut caller, at, len) {
            Some(path) => caller.data_mut().host.open(&path, flags),
            None => FAILED,
        }
    })?;
    linker.func_wrap("nari", "file_read", |mut caller: Caller<'_, State>, file: i32, offset: i64, at: i32, len: i32| -> i32 {
        let Some((memory, state)) = split(&mut caller) else {
            return FAILED;
        };
        match slice_mut(memory, at, len) {
            Some(target) => state.host.read(file as u32, offset, target),
            None => FAILED,
        }
    })?;
    linker.func_wrap("nari", "file_write", |mut caller: Caller<'_, State>, file: i32, offset: i64, at: i32, len: i32| -> i32 {
        let Some((memory, state)) = split(&mut caller) else {
            return FAILED;
        };
        match slice(memory, at, len) {
            Some(data) => state.host.write_file(file as u32, offset, data),
            None => FAILED,
        }
    })?;
    linker.func_wrap("nari", "file_size", |caller: Caller<'_, State>, file: i32| -> i64 { caller.data().host.size(file as u32) })?;
    linker.func_wrap("nari", "file_resize", |caller: Caller<'_, State>, file: i32, size: i64| -> i32 { caller.data().host.resize(file as u32, size) })?;
    linker.func_wrap("nari", "file_flush", |caller: Caller<'_, State>, file: i32| -> i32 { caller.data().host.flush(file as u32) })?;
    linker.func_wrap("nari", "file_set_time", |caller: Caller<'_, State>, file: i32, time: f64| -> i32 { caller.data().host.set_time(file as u32, time) })?;
    linker.func_wrap("nari", "file_close", |mut caller: Caller<'_, State>, file: i32| caller.data_mut().host.shut(file as u32))?;
    linker.func_wrap("nari", "path_remove", |mut caller: Caller<'_, State>, at: i32, len: i32| -> i32 {
        match bytes(&mut caller, at, len) {
            Some(path) => caller.data().host.remove(&path),
            None => FAILED,
        }
    })?;
    linker.func_wrap("nari", "path_mkdir", |mut caller: Caller<'_, State>, at: i32, len: i32| -> i32 {
        match bytes(&mut caller, at, len) {
            Some(path) => caller.data().host.mkdir(&path),
            None => FAILED,
        }
    })?;
    linker.func_wrap("nari", "path_rename", |mut caller: Caller<'_, State>, from: i32, from_len: i32, to: i32, to_len: i32| -> i32 {
        match (bytes(&mut caller, from, from_len), bytes(&mut caller, to, to_len)) {
            (Some(from), Some(to)) => caller.data().host.rename(&from, &to),
            _ => FAILED,
        }
    })?;
    linker.func_wrap("nari", "path_info", |mut caller: Caller<'_, State>, at: i32, len: i32, out: i32| -> i32 {
        let Some(path) = bytes(&mut caller, at, len) else {
            return FAILED;
        };
        let Some((memory, state)) = split(&mut caller) else {
            return FAILED;
        };
        match state.host.info(&path) {
            Ok((size, time, kind)) => {
                let mut data = [0u8; 20];
                data[..8].copy_from_slice(&size.to_le_bytes());
                data[8..16].copy_from_slice(&time.to_le_bytes());
                data[16..].copy_from_slice(&kind.to_le_bytes());
                if put(memory, out, &data) {
                    0
                } else {
                    FAILED
                }
            }
            Err(code) => code,
        }
    })?;
    linker.func_wrap("nari", "path_list", |mut caller: Caller<'_, State>, at: i32, len: i32, buffer: i32, capacity: i32| -> i32 {
        let Some(path) = bytes(&mut caller, at, len) else {
            return FAILED;
        };
        let Some((memory, state)) = split(&mut caller) else {
            return FAILED;
        };
        match state.host.list(&path) {
            Ok(list) => {
                if list.len() <= capacity.max(0) as usize && !put(memory, buffer, &list) {
                    return FAILED;
                }
                list.len() as i32
            }
            Err(code) => code,
        }
    })?;
    linker.func_wrap("nari", "pipe_write", |mut caller: Caller<'_, State>, name: i32, name_len: i32, at: i32, len: i32, text: i32| -> i32 {
        let Some(name) = bytes(&mut caller, name, name_len) else {
            return FAILED;
        };
        let Some((memory, state)) = split(&mut caller) else {
            return FAILED;
        };
        match slice(memory, at, len) {
            Some(data) => state.host.pipe(&name, data, text != 0),
            None => FAILED,
        }
    })?;
    linker.func_wrap("nari", "memory_discard", |mut caller: Caller<'_, State>, at: i32, len: i32| {
        if let Some((memory, _)) = split(&mut caller) {
            if MAPS_FILES {
                discard_mapped(memory, at, len);
            } else {
                discard(memory, at, len);
            }
        }
    })?;
    linker.func_wrap("nari", "memory_map", |mut caller: Caller<'_, State>, file: i32, offset: i64, at: i32, len: i32| -> i32 {
        if !MAPS_FILES {
            return FAILED;
        }
        match split(&mut caller) {
            Some((memory, state)) => state.host.map(memory, file as u32, offset, at, len),
            None => FAILED,
        }
    })?;
    linker.func_wrap("nari", "code_link", |mut caller: Caller<'_, State>, at: i32, len: i32| -> i32 {
        let Some(code) = bytes(&mut caller, at, len) else {
            return FAILED;
        };
        let engine = caller.engine().clone();
        let module = compile(&engine, &code, &caller.data().host.cache).map_err(|error| error.to_string());
        link(&mut caller, module)
    })?;
    linker.func_wrap("nari", "code_link_start", |mut caller: Caller<'_, State>, at: i32, len: i32| -> i32 {
        let Some(code) = bytes(&mut caller, at, len) else {
            return FAILED;
        };
        let engine = caller.engine().clone();
        let state = caller.data_mut();
        state.links.next += 1;
        let ticket = state.links.next;
        state.links.pending.insert(ticket);
        if let Some(module) = cached(&engine, &code, &state.host.cache) {
            state.links.ready.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(ticket, Ok(module));
            state.host.queue.push(LINKED, ticket, Vec::new());
            return ticket as i32;
        }
        let worker = state.links.worker.get_or_insert_with(|| {
            let (sender, receiver) = std::sync::mpsc::channel::<(u32, Vec<u8>)>();
            let receiver = Arc::new(Mutex::new(receiver));
            for index in 0..super::compilers() {
                let (engine, receiver) = (engine.clone(), receiver.clone());
                let (cache, queue, ready) = (state.host.cache.clone(), state.host.queue.clone(), state.links.ready.clone());
                let _ = std::thread::Builder::new().name(format!("wasm link {index}")).spawn(move || {
                    super::lower_priority();
                    loop {
                        let next = receiver.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).recv();
                        let Ok((ticket, code)) = next else {
                            break;
                        };
                        let module = compile(&engine, &code, &cache).map_err(|error| error.to_string());
                        ready.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(ticket, module);
                        queue.push(LINKED, ticket, Vec::new());
                        super::release_memory();
                    }
                });
            }
            sender
        });
        match worker.send((ticket, code)) {
            Ok(()) => ticket as i32,
            Err(_) => FAILED,
        }
    })?;
    linker.func_wrap("nari", "code_link_poll", |mut caller: Caller<'_, State>, ticket: i32| -> i32 {
        let ticket = ticket as u32;
        let links = &mut caller.data_mut().links;
        if !links.pending.contains(&ticket) {
            return MISSING;
        }
        let Some(module) = links.ready.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&ticket) else {
            return 0;
        };
        links.pending.remove(&ticket);
        link(&mut caller, module)
    })?;
    Ok(())
}

fn run(engine: Engine, code: Vec<u8>, host: Host, memory: u64) -> Result<(), String> {
    let cache = host.cache.clone();
    let limits = StoreLimitsBuilder::new()
        .memory_size((memory as usize) << 20)
        .instances(1 << 20)
        .tables(1 << 20)
        .memories(16)
        .build();
    let mut store = Store::new(&engine, State { host, memory: None, linker: None, limits, links: Links::default() });
    store.limiter(|state| &mut state.limits);
    prepare(&mut store);
    let mut linker = Linker::new(&engine);
    register(&mut linker).map_err(|error| error.to_string())?;
    let module = compile(&engine, &code, &cache).map_err(|error| error.to_string())?;
    let instance = instantiate(&linker, &mut store, &module).map_err(|error| error.to_string())?;
    let memory = instance.get_memory(&mut store, "memory").ok_or("the module doesn't export its memory")?;
    store.data_mut().memory = Some(memory);
    define_main(&mut linker, &mut store, &instance).map_err(|error| error.to_string())?;
    store.data_mut().linker = Some(linker);
    let main = instance.get_typed_func::<(), ()>(&mut store, "nari_main").map_err(|_| "the module doesn't export nari_main".to_owned())?;
    main.call(&mut store, ()).map_err(|error| error.to_string())
}

pub fn start(start: Start) -> Arc<dyn Fn() + Send + Sync> {
    let Start { bytes, host, memory, name, done } = start;
    let engine = match new_engine() {
        Ok(engine) => engine,
        Err(error) => {
            done(Some(error.to_string()));
            return Arc::new(|| {});
        }
    };
    let kill = killer(&engine);
    let spawned = std::thread::Builder::new().name(name).stack_size(8 << 20).spawn(move || {
        let result = run(engine, bytes, host, memory);
        done(result.err());
    });
    if let Err(error) = spawned {
        return Arc::new(move || drop(error.to_string()));
    }
    kill
}
