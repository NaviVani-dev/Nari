use sha2::{Digest, Sha256};
use std::hash::{Hash, Hasher};
use std::path::Path;
use wasmtime::*;

type Res<T> = wasmtime::Result<T>;

const CODE_CACHE_MIN: u64 = 384 << 20;
const CODE_CACHE_MAX: u64 = 1 << 30;

fn cache_limit(cache: &Path) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if let Ok(path) = std::ffi::CString::new(cache.as_os_str().as_bytes()) {
            let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
            if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } == 0 {
                let free = stats.f_bavail as u64 * stats.f_frsize as u64;
                return (free / 20).clamp(CODE_CACHE_MIN, CODE_CACHE_MAX);
            }
        }
    }
    CODE_CACHE_MIN
}

fn new_engine() -> Res<Engine> {
    let mut config = Config::new();
    config.epoch_interruption(true);
    config.generate_address_map(false);
    static POOL: std::sync::Once = std::sync::Once::new();
    POOL.call_once(|| {
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(super::compilers())
            .thread_name(|index| format!("wasm compile {index}"))
            .start_handler(|_| super::lower_priority())
            .build_global();
    });
    config.parallel_compilation(super::compilers() > 1);
    Engine::new(&config)
}

fn prepare(store: &mut Store<State>) {
    store.set_epoch_deadline(1);
    store.epoch_deadline_trap();
}

fn killer(engine: &Engine) -> Arc<dyn Fn() + Send + Sync> {
    let engine = engine.clone();
    Arc::new(move || engine.increment_epoch())
}

fn cache_path(engine: &Engine, code: &[u8], cache: &Path) -> std::path::PathBuf {
    let mut compatible = std::collections::hash_map::DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut compatible);
    let mut digest = Sha256::new();
    digest.update(compatible.finish().to_le_bytes());
    digest.update(code);
    cache.join(format!("{}.cwasm", super::super::hex(&digest.finalize()[..16])))
}

fn cached(engine: &Engine, code: &[u8], cache: &Path) -> Option<Module> {
    let path = cache_path(engine, code, cache);
    if !path.is_file() {
        return None;
    }
    let module = unsafe { Module::deserialize_file(engine, &path) }.ok()?;
    if let Ok(file) = std::fs::File::options().write(true).open(&path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
    Some(module)
}

fn compile(engine: &Engine, code: &[u8], cache: &Path) -> Res<Module> {
    if let Some(module) = cached(engine, code, cache) {
        return Ok(module);
    }
    let path = cache_path(engine, code, cache);
    let compiled = engine.precompile_module(code)?;
    let _ = std::fs::create_dir_all(cache);
    let partial = path.with_extension(format!("{}.part", std::process::id()));
    static WRITTEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if WRITTEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 64 == 0 {
        prune(cache);
    }
    if std::fs::write(&partial, &compiled).is_ok() && std::fs::rename(&partial, &path).is_ok() {
        if let Ok(module) = unsafe { Module::deserialize_file(engine, &path) } {
            return Ok(module);
        }
    }
    unsafe { Module::deserialize(engine, &compiled) }
}

fn prune(cache: &Path) {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|entry| entry.metadata().ok().map(|meta| (meta.modified().ok(), meta.len(), entry.path())))
        .collect();
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    let limit = cache_limit(cache);
    files.sort_by_key(|(time, _, _)| *time);
    for (_, size, path) in files {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= size;
        }
    }
}

fn instantiate(linker: &Linker<State>, store: impl AsContextMut<Data = State>, module: &Module) -> Res<Instance> {
    linker.instantiate(store, module)
}

fn define_main(linker: &mut Linker<State>, store: &mut Store<State>, instance: &Instance) -> Res<()> {
    linker.instance(store, "main", *instance)?;
    Ok(())
}

const MAPS_FILES: bool = true;

include!("host.rs");
