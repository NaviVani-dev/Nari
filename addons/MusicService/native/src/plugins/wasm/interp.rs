use std::path::Path;
use wasmi::*;

type Res<T> = std::result::Result<T, wasmi::Error>;

fn new_engine() -> Res<Engine> {
    let mut config = Config::default();
    config.compilation_mode(CompilationMode::LazyTranslation);
    config.wasm_simd(true);
    Ok(Engine::new(&config))
}

fn prepare(_store: &mut Store<State>) {}

fn killer(_engine: &Engine) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(|| {})
}

fn cached(engine: &Engine, code: &[u8], cache: &Path) -> Option<Module> {
    compile(engine, code, cache).ok()
}

fn compile(engine: &Engine, code: &[u8], _cache: &Path) -> Res<Module> {
    Module::new(engine, code)
}

fn instantiate(linker: &Linker<State>, store: impl AsContextMut<Data = State>, module: &Module) -> Res<Instance> {
    linker.instantiate_and_start(store, module)
}

fn define_main(linker: &mut Linker<State>, store: &mut Store<State>, instance: &Instance) -> Res<()> {
    let exports: Vec<(String, Extern)> = instance.exports(&*store).map(|export| (export.name().to_owned(), export.into_extern())).collect();
    for (name, item) in exports {
        linker.define("main", &name, item)?;
    }
    Ok(())
}

const MAPS_FILES: bool = false;

include!("host.rs");
