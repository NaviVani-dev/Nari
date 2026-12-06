use crate::tray::Display;
use std::ffi::{c_char, c_int, c_uchar, c_ulong, c_void};
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::OnceLock;

type WireToEvent = unsafe extern "C" fn(Display, *mut c_void, *const u32) -> c_int;

#[repr(C)]
#[derive(Clone, Copy)]
struct Value {
    high: c_int,
    low: u32,
}

struct Sync {
    ext: libloading::Library,
    x11: &'static libloading::Library,
    display: usize,
    counter: c_ulong,
}

const CLIENT_MESSAGE: c_int = 33;
const ATOM: c_ulong = 4;
const CARDINAL: c_ulong = 6;
const REPLACE: c_int = 0;
const APPEND: c_int = 2;
const NONE: i64 = -1;

static SYNC: OnceLock<Option<Sync>> = OnceLock::new();
static ORIGINAL: OnceLock<WireToEvent> = OnceLock::new();
static PROTOCOLS: AtomicU32 = AtomicU32::new(0);
static REQUEST: AtomicU32 = AtomicU32::new(0);
static ASKED: AtomicI64 = AtomicI64::new(NONE);
static DRAWING: AtomicI64 = AtomicI64::new(NONE);

unsafe extern "C" fn watch(display: Display, event: *mut c_void, wire: *const u32) -> c_int {
    let message = std::slice::from_raw_parts(wire, 8);
    if message[2] == PROTOCOLS.load(Ordering::Relaxed) && message[3] == REQUEST.load(Ordering::Relaxed) {
        ASKED.store((message[6] as i64) << 32 | message[5] as i64, Ordering::Release);
    }
    ORIGINAL.get().map_or(0, |original| original(display, event, wire))
}

unsafe fn connect() -> Option<Sync> {
    type Property = unsafe extern "C" fn(Display, c_ulong, c_ulong, c_ulong, c_int, c_int, *const c_uchar, c_int) -> c_int;

    let (x11, display, window) = crate::tray::x11_window()?;
    let ext = libloading::Library::new("libXext.so.6").ok()?;
    let query = ext.get::<unsafe extern "C" fn(Display, *mut c_int, *mut c_int) -> c_int>(b"XSyncQueryExtension").ok()?;
    let initialize = ext.get::<unsafe extern "C" fn(Display, *mut c_int, *mut c_int) -> c_int>(b"XSyncInitialize").ok()?;
    let create = ext.get::<unsafe extern "C" fn(Display, Value) -> c_ulong>(b"XSyncCreateCounter").ok()?;
    let intern = x11.get::<unsafe extern "C" fn(Display, *const c_char, c_int) -> c_ulong>(b"XInternAtom").ok()?;
    let change = x11.get::<Property>(b"XChangeProperty").ok()?;
    let flush = x11.get::<unsafe extern "C" fn(Display) -> c_int>(b"XFlush").ok()?;
    let hook = x11.get::<unsafe extern "C" fn(Display, c_int, WireToEvent) -> Option<WireToEvent>>(b"XESetWireToEvent").ok()?;

    let (mut first, mut second) = (0, 0);
    if query(display, &mut first, &mut second) == 0 || initialize(display, &mut first, &mut second) == 0 {
        return None;
    }
    let protocols = intern(display, c"WM_PROTOCOLS".as_ptr(), 0);
    let request = intern(display, c"_NET_WM_SYNC_REQUEST".as_ptr(), 0);
    let property = intern(display, c"_NET_WM_SYNC_REQUEST_COUNTER".as_ptr(), 0);
    PROTOCOLS.store(protocols as u32, Ordering::Relaxed);
    REQUEST.store(request as u32, Ordering::Relaxed);
    let _ = ORIGINAL.set(hook(display, CLIENT_MESSAGE, watch)?);

    let counter = create(display, Value { high: 0, low: 0 });
    change(display, window, protocols, ATOM, 32, APPEND, (&request as *const c_ulong).cast(), 1);
    change(display, window, property, CARDINAL, 32, REPLACE, (&counter as *const c_ulong).cast(), 1);
    flush(display);
    Some(Sync { ext, x11, display: display as usize, counter })
}

pub fn start() -> bool {
    SYNC.get_or_init(|| unsafe { connect() }).is_some()
}

pub fn begin_frame() {
    end_frame();
    DRAWING.store(ASKED.swap(NONE, Ordering::AcqRel), Ordering::Relaxed);
}

pub fn end_frame() {
    let drawn = DRAWING.swap(NONE, Ordering::Relaxed);
    let Some(Some(sync)) = SYNC.get() else {
        return;
    };
    if drawn == NONE {
        return;
    }
    unsafe {
        let (Ok(set), Ok(flush)) = (
            sync.ext.get::<unsafe extern "C" fn(Display, c_ulong, Value) -> c_int>(b"XSyncSetCounter"),
            sync.x11.get::<unsafe extern "C" fn(Display) -> c_int>(b"XFlush"),
        ) else {
            return;
        };
        let display = sync.display as Display;
        set(display, sync.counter, Value { high: (drawn >> 32) as c_int, low: drawn as u32 });
        flush(display);
    }
}
