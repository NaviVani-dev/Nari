use super::cenc;
use mlua::{Lua, LuaString, UserData, UserDataMethods, Value};
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr::{null, null_mut};

const WIDEVINE: [u8; 16] = [0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed];
const NOT_PROVISIONED: i32 = -20001;
const KEY_TYPE_STREAMING: i32 = 1;
const TRY_AGAIN: isize = -1;
const WAIT_US: i64 = 10_000;
const DRAIN_TRIES: u32 = 30;
const END_OF_STREAM: u32 = 4;

#[repr(C)]
struct ByteArray {
    ptr: *const u8,
    length: usize,
}

#[repr(C)]
struct KeyValue {
    key: *const c_char,
    value: *const c_char,
}

#[repr(C)]
#[derive(Default)]
struct BufferInfo {
    offset: i32,
    size: i32,
    time: i64,
    flags: u32,
}

#[repr(C)]
struct Pattern {
    encrypt: i32,
    skip: i32,
}

#[link(name = "mediandk")]
extern "C" {
    fn AMediaDrm_isCryptoSchemeSupported(uuid: *const u8, mime: *const c_char) -> bool;
    fn AMediaDrm_createByUUID(uuid: *const u8) -> *mut c_void;
    fn AMediaDrm_release(drm: *mut c_void);
    fn AMediaDrm_setPropertyString(drm: *mut c_void, name: *const c_char, value: *const c_char) -> i32;
    fn AMediaDrm_openSession(drm: *mut c_void, session: *mut ByteArray) -> i32;
    fn AMediaDrm_closeSession(drm: *mut c_void, session: *const ByteArray) -> i32;
    fn AMediaDrm_getKeyRequest(
        drm: *mut c_void,
        scope: *const ByteArray,
        init: *const u8,
        init_size: usize,
        mime: *const c_char,
        key_type: i32,
        optional: *const KeyValue,
        optional_count: usize,
        request: *mut *const u8,
        request_size: *mut usize,
    ) -> i32;
    fn AMediaDrm_provideKeyResponse(drm: *mut c_void, scope: *const ByteArray, response: *const u8, size: usize, key_set: *mut ByteArray) -> i32;
    fn AMediaDrm_queryKeyStatus(drm: *mut c_void, scope: *const ByteArray, pairs: *mut KeyValue, count: *mut usize) -> i32;
    fn AMediaDrm_getProvisionRequest(drm: *mut c_void, request: *mut *const u8, size: *mut usize, url: *mut *const c_char) -> i32;
    fn AMediaDrm_provideProvisionResponse(drm: *mut c_void, response: *const u8, size: usize) -> i32;
    fn AMediaCrypto_new(uuid: *const u8, init: *const c_void, size: usize) -> *mut c_void;
    fn AMediaCrypto_delete(crypto: *mut c_void);
    fn AMediaCodec_createDecoderByType(mime: *const c_char) -> *mut c_void;
    fn AMediaCodec_configure(codec: *mut c_void, format: *const c_void, surface: *mut c_void, crypto: *mut c_void, flags: u32) -> i32;
    fn AMediaCodec_start(codec: *mut c_void) -> i32;
    fn AMediaCodec_stop(codec: *mut c_void) -> i32;
    fn AMediaCodec_delete(codec: *mut c_void) -> i32;
    fn AMediaCodec_flush(codec: *mut c_void) -> i32;
    fn AMediaCodec_dequeueInputBuffer(codec: *mut c_void, timeout: i64) -> isize;
    fn AMediaCodec_getInputBuffer(codec: *mut c_void, index: usize, size: *mut usize) -> *mut u8;
    fn AMediaCodec_queueInputBuffer(codec: *mut c_void, index: usize, offset: i64, size: usize, time: u64, flags: u32) -> i32;
    fn AMediaCodec_queueSecureInputBuffer(codec: *mut c_void, index: usize, offset: i64, info: *mut c_void, size: usize, time: u64, flags: u32) -> i32;
    fn AMediaCodec_dequeueOutputBuffer(codec: *mut c_void, info: *mut BufferInfo, timeout: i64) -> isize;
    fn AMediaCodec_getOutputBuffer(codec: *mut c_void, index: usize, size: *mut usize) -> *mut u8;
    fn AMediaCodec_releaseOutputBuffer(codec: *mut c_void, index: usize, render: bool) -> i32;
    fn AMediaCodec_getOutputFormat(codec: *mut c_void) -> *mut c_void;
    fn AMediaFormat_new() -> *mut c_void;
    fn AMediaFormat_delete(format: *mut c_void) -> i32;
    fn AMediaFormat_setString(format: *mut c_void, name: *const c_char, value: *const c_char);
    fn AMediaFormat_setInt32(format: *mut c_void, name: *const c_char, value: i32);
    fn AMediaFormat_setBuffer(format: *mut c_void, name: *const c_char, data: *const c_void, size: usize);
    fn AMediaFormat_getInt32(format: *mut c_void, name: *const c_char, value: *mut i32) -> bool;
    fn AMediaCodecCryptoInfo_new(subsamples: i32, key: *mut u8, iv: *mut u8, mode: i32, clear: *mut usize, encrypted: *mut usize) -> *mut c_void;
    fn AMediaCodecCryptoInfo_setPattern(info: *mut c_void, pattern: *mut Pattern);
    fn AMediaCodecCryptoInfo_delete(info: *mut c_void) -> i32;
}

fn c(text: &str) -> CString {
    CString::new(text).unwrap_or_default()
}

pub fn supported() -> bool {
    unsafe { AMediaDrm_isCryptoSchemeSupported(WIDEVINE.as_ptr(), null()) }
}

fn provision(drm: *mut c_void) -> Result<(), String> {
    let mut request = null();
    let mut size = 1usize;
    let mut url = null();
    let status = unsafe { AMediaDrm_getProvisionRequest(drm, &mut request, &mut size, &mut url) };
    if status != 0 || request.is_null() || url.is_null() {
        return Err(format!("Widevine couldn't ask to set up this device ({status})"));
    }
    let request = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(request, size) }).into_owned();
    let url = unsafe { CStr::from_ptr(url) }.to_string_lossy().into_owned();
    let mut response = super::super::agent()
        .post(format!("{url}&signedRequest={request}"))
        .header("Content-Type", "application/json")
        .send_empty()
        .map_err(|error| format!("Widevine's setup server can't be reached: {error}"))?;
    let body = response.body_mut().read_to_vec().map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("Widevine's setup server answered {}", response.status()));
    }
    match unsafe { AMediaDrm_provideProvisionResponse(drm, body.as_ptr(), body.len()) } {
        0 => Ok(()),
        status => Err(format!("Widevine didn't accept this device's setup ({status})")),
    }
}

struct Codec {
    codec: *mut c_void,
    rate: i32,
    channels: i32,
    bits: i32,
    queued: u64,
    done: u64,
    ended: bool,
}

impl Codec {
    fn open(config: &AudioConfig, crypto: *mut c_void) -> Result<Self, String> {
        unsafe {
            let codec = AMediaCodec_createDecoderByType(c("audio/mp4a-latm").as_ptr());
            if codec.is_null() {
                return Err("this device has no AAC decoder".into());
            }
            let format = AMediaFormat_new();
            AMediaFormat_setString(format, c("mime").as_ptr(), c("audio/mp4a-latm").as_ptr());
            AMediaFormat_setInt32(format, c("sample-rate").as_ptr(), config.rate);
            AMediaFormat_setInt32(format, c("channel-count").as_ptr(), config.channels);
            AMediaFormat_setInt32(format, c("is-adts").as_ptr(), 0);
            AMediaFormat_setBuffer(format, c("csd-0").as_ptr(), config.specific.as_ptr() as *const c_void, config.specific.len());
            let status = AMediaCodec_configure(codec, format, null_mut(), crypto, 0);
            AMediaFormat_delete(format);
            if status != 0 || AMediaCodec_start(codec) != 0 {
                AMediaCodec_delete(codec);
                return Err(format!("the AAC decoder didn't start ({status})"));
            }
            Ok(Self { codec, rate: config.rate, channels: config.channels, bits: 16, queued: 0, done: 0, ended: false })
        }
    }

    fn read_format(&mut self) {
        unsafe {
            let format = AMediaCodec_getOutputFormat(self.codec);
            if format.is_null() {
                return;
            }
            let mut value = 0;
            if AMediaFormat_getInt32(format, c("sample-rate").as_ptr(), &mut value) {
                self.rate = value;
            }
            if AMediaFormat_getInt32(format, c("channel-count").as_ptr(), &mut value) {
                self.channels = value;
            }
            if AMediaFormat_getInt32(format, c("pcm-encoding").as_ptr(), &mut value) {
                self.bits = if value == 4 { 32 } else { 16 };
            }
            AMediaFormat_delete(format);
        }
    }

    fn drain(&mut self, pcm: &mut Vec<u8>, wait: i64) -> bool {
        let mut info = BufferInfo::default();
        let index = unsafe { AMediaCodec_dequeueOutputBuffer(self.codec, &mut info, wait) };
        if index == TRY_AGAIN {
            return false;
        }
        if index < 0 {
            self.read_format();
            return true;
        }
        self.done += 1;
        self.ended |= info.flags & END_OF_STREAM != 0;
        unsafe {
            let mut size = 0;
            let data = AMediaCodec_getOutputBuffer(self.codec, index as usize, &mut size);
            if !data.is_null() && info.size > 0 {
                pcm.extend_from_slice(std::slice::from_raw_parts(data.add(info.offset as usize), info.size as usize));
            }
            AMediaCodec_releaseOutputBuffer(self.codec, index as usize, false);
        }
        true
    }

    fn queue(&mut self, sample: &[u8], crypto: Option<(&cenc::Track, &cenc::Job)>, pcm: &mut Vec<u8>) -> Result<(), String> {
        let index = loop {
            let index = unsafe { AMediaCodec_dequeueInputBuffer(self.codec, WAIT_US) };
            if index >= 0 {
                break index as usize;
            }
            self.drain(pcm, 0);
        };
        let mut room = 0;
        let buffer = unsafe { AMediaCodec_getInputBuffer(self.codec, index, &mut room) };
        if buffer.is_null() || room < sample.len() {
            return Err("the AAC decoder's buffer is too small".into());
        }
        unsafe { std::ptr::copy_nonoverlapping(sample.as_ptr(), buffer, sample.len()) };
        let time = self.queued * 1000;
        self.queued += 1;
        let status = match crypto {
            None => unsafe { AMediaCodec_queueInputBuffer(self.codec, index, 0, sample.len(), time, 0) },
            Some((track, job)) => unsafe {
                let parts = if job.subsamples.is_empty() { vec![(0, sample.len() as u32)] } else { job.subsamples.clone() };
                let mut clear: Vec<usize> = parts.iter().map(|(clear, _)| *clear as usize).collect();
                let mut encrypted: Vec<usize> = parts.iter().map(|(_, encrypted)| *encrypted as usize).collect();
                let mut key = [0u8; 16];
                key[..track.key_id.len().min(16)].copy_from_slice(&track.key_id[..track.key_id.len().min(16)]);
                let mut iv = [0u8; 16];
                iv[..job.iv.len().min(16)].copy_from_slice(&job.iv[..job.iv.len().min(16)]);
                let mode = if matches!(&track.scheme, b"cbcs" | b"cbc1") { 2 } else { 1 };
                let info = AMediaCodecCryptoInfo_new(parts.len() as i32, key.as_mut_ptr(), iv.as_mut_ptr(), mode, clear.as_mut_ptr(), encrypted.as_mut_ptr());
                if track.crypt > 0 || track.skip > 0 {
                    AMediaCodecCryptoInfo_setPattern(info, &mut Pattern { encrypt: track.crypt as i32, skip: track.skip as i32 });
                }
                let status = AMediaCodec_queueSecureInputBuffer(self.codec, index, 0, info, sample.len(), time, 0);
                AMediaCodecCryptoInfo_delete(info);
                status
            },
        };
        if status != 0 {
            return Err(format!("Widevine couldn't decrypt the sample ({status})"));
        }
        self.drain(pcm, 0);
        Ok(())
    }

    fn finish(&mut self, pcm: &mut Vec<u8>) {
        let index = loop {
            let index = unsafe { AMediaCodec_dequeueInputBuffer(self.codec, WAIT_US) };
            if index >= 0 {
                break index as usize;
            }
            self.drain(pcm, 0);
        };
        self.ended = false;
        unsafe { AMediaCodec_queueInputBuffer(self.codec, index, 0, 0, self.queued * 1000, END_OF_STREAM) };
        let mut idle = 0;
        while !self.ended && idle < DRAIN_TRIES {
            if !self.drain(pcm, WAIT_US) {
                idle += 1;
            }
        }
        unsafe { AMediaCodec_flush(self.codec) };
        self.done = self.queued;
    }
}

impl Drop for Codec {
    fn drop(&mut self) {
        unsafe {
            AMediaCodec_stop(self.codec);
            AMediaCodec_delete(self.codec);
        }
    }
}

struct AudioConfig {
    specific: Vec<u8>,
    rate: i32,
    channels: i32,
}

fn descriptor(data: &[u8], at: &mut usize) -> Option<(u8, usize)> {
    let tag = *data.get(*at)?;
    *at += 1;
    let mut size = 0usize;
    for _ in 0..4 {
        let byte = *data.get(*at)?;
        *at += 1;
        size = size << 7 | (byte & 0x7f) as usize;
        if byte & 0x80 == 0 {
            break;
        }
    }
    Some((tag, size))
}

fn audio_config(init: &[u8]) -> Option<AudioConfig> {
    let entry = init.windows(4).position(|window| window == b"mp4a")?;
    let body = entry + 4;
    let channels = u16::from_be_bytes(init.get(body + 16..body + 18)?.try_into().ok()?) as i32;
    let rate = u16::from_be_bytes(init.get(body + 24..body + 26)?.try_into().ok()?) as i32;
    let esds = body + init.get(body..)?.windows(4).position(|window| window == b"esds")?;
    let mut at = esds + 8;
    let (tag, _) = descriptor(init, &mut at)?;
    if tag != 3 {
        return None;
    }
    let flags = *init.get(at + 2)?;
    at += 3;
    if flags & 0x80 != 0 {
        at += 2;
    }
    if flags & 0x40 != 0 {
        at += 1 + *init.get(at)? as usize;
    }
    if flags & 0x20 != 0 {
        at += 2;
    }
    let (tag, _) = descriptor(init, &mut at)?;
    if tag != 4 {
        return None;
    }
    at += 13;
    let (tag, size) = descriptor(init, &mut at)?;
    if tag != 5 {
        return None;
    }
    Some(AudioConfig { specific: init.get(at..at + size)?.to_vec(), rate, channels })
}

pub struct Session {
    drm: *mut c_void,
    id: Vec<u8>,
    challenge: Vec<u8>,
    crypto: *mut c_void,
    codec: Option<Codec>,
    track: Option<cenc::Track>,
    config: Option<AudioConfig>,
    waiting: Option<(Vec<u8>, Vec<cenc::Job>, usize)>,
}

unsafe impl Send for Session {}

impl Session {
    fn scope(&self) -> ByteArray {
        ByteArray { ptr: self.id.as_ptr(), length: self.id.len() }
    }

    fn open(init_data: &[u8]) -> Result<Self, String> {
        let drm = unsafe { AMediaDrm_createByUUID(WIDEVINE.as_ptr()) };
        if drm.is_null() {
            return Err("Widevine is not available on this device".into());
        }
        let mut session = Self { drm, id: Vec::new(), challenge: Vec::new(), crypto: null_mut(), codec: None, track: None, config: None, waiting: None };
        unsafe { AMediaDrm_setPropertyString(drm, c("securityLevel").as_ptr(), c("L3").as_ptr()) };
        let mut id = ByteArray { ptr: null(), length: 0 };
        let mut status = unsafe { AMediaDrm_openSession(drm, &mut id) };
        if status == NOT_PROVISIONED {
            provision(drm)?;
            status = unsafe { AMediaDrm_openSession(drm, &mut id) };
        }
        if status != 0 {
            return Err(format!("Widevine opened no session ({status})"));
        }
        session.id = unsafe { std::slice::from_raw_parts(id.ptr, id.length) }.to_vec();
        let scope = session.scope();
        let mut request = null();
        let mut size = 0;
        let status = unsafe {
            AMediaDrm_getKeyRequest(drm, &scope, init_data.as_ptr(), init_data.len(), c("audio/mp4").as_ptr(), KEY_TYPE_STREAMING, null(), 0, &mut request, &mut size)
        };
        if status != 0 || request.is_null() {
            return Err(format!("Widevine made no license request ({status})"));
        }
        session.challenge = unsafe { std::slice::from_raw_parts(request, size) }.to_vec();
        Ok(session)
    }

    fn update(&mut self, license: &[u8]) -> Result<Vec<(String, bool)>, String> {
        let scope = self.scope();
        let mut key_set = ByteArray { ptr: null(), length: 0 };
        let status = unsafe { AMediaDrm_provideKeyResponse(self.drm, &scope, license.as_ptr(), license.len(), &mut key_set) };
        if status != 0 {
            return Err(format!("Widevine refused the license ({status})"));
        }
        let mut pairs: Vec<KeyValue> = (0..32).map(|_| KeyValue { key: null(), value: null() }).collect();
        let mut count = pairs.len();
        let mut found = Vec::new();
        if unsafe { AMediaDrm_queryKeyStatus(self.drm, &scope, pairs.as_mut_ptr(), &mut count) } == 0 {
            for pair in &pairs[..count] {
                if pair.key.is_null() || pair.value.is_null() {
                    continue;
                }
                found.push(unsafe { (CStr::from_ptr(pair.key).to_string_lossy().into_owned(), CStr::from_ptr(pair.value).to_string_lossy().into_owned()) });
            }
        }
        if found.iter().any(|(key, value)| key == "PlayAllowed" && value != "True") {
            return Err("the license doesn't allow playback".into());
        }
        self.crypto = unsafe { AMediaCrypto_new(WIDEVINE.as_ptr(), self.id.as_ptr() as *const c_void, self.id.len()) };
        if self.crypto.is_null() {
            return Err("Widevine's decrypter didn't start".into());
        }
        Ok(found.into_iter().map(|(key, value)| (key, value == "True")).collect())
    }

    fn decode_mp4(&mut self, mut data: Vec<u8>, restart: bool, last: bool, limit: Option<usize>) -> Result<(Vec<u8>, bool), String> {
        if !data.is_empty() {
            let before = self.track.is_some();
            let jobs = cenc::patch(&mut data, &mut self.track)?;
            if !before || self.config.is_none() {
                if let Some(config) = audio_config(&data) {
                    self.config = Some(config);
                }
            }
            self.waiting = Some((data, jobs, 0));
        }
        if restart {
            if let Some(codec) = self.codec.as_mut() {
                unsafe { AMediaCodec_flush(codec.codec) };
                codec.done = codec.queued;
            }
        }
        if self.codec.is_none() {
            let config = self.config.as_ref().ok_or("the song has no AAC track")?;
            if self.crypto.is_null() {
                return Err("load a license before decoding".into());
            }
            self.codec = Some(Codec::open(config, self.crypto)?);
        }
        let track = self.track.clone();
        let codec = self.codec.as_mut().unwrap();
        let mut pcm = Vec::new();
        let mut more = false;
        if let Some((data, jobs, from)) = self.waiting.take() {
            let to = limit.map_or(jobs.len(), |limit| (from + limit).min(jobs.len()));
            for job in &jobs[from..to] {
                codec.queue(&data[job.range.clone()], track.as_ref().map(|track| (track, job)), &mut pcm)?;
            }
            more = to < jobs.len();
            if more {
                self.waiting = Some((data, jobs, to));
            }
        }
        if last && !more {
            codec.finish(&mut pcm);
            return Ok((pcm, false));
        }
        while codec.drain(&mut pcm, 0) {}
        Ok((pcm, more))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.codec = None;
        unsafe {
            if !self.crypto.is_null() {
                AMediaCrypto_delete(self.crypto);
            }
            if !self.id.is_empty() {
                let scope = self.scope();
                AMediaDrm_closeSession(self.drm, &scope);
            }
            AMediaDrm_release(self.drm);
        }
    }
}

impl UserData for Session {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("challenge", |lua, session, ()| lua.create_string(&session.challenge));
        methods.add_method("output", |_, _, ()| Ok("pcm"));
        methods.add_method_mut("update", |lua, session, license: LuaString| match session.update(&license.as_bytes()) {
            Ok(keys) => {
                let list = lua.create_table()?;
                for (name, usable) in keys {
                    let key = lua.create_table()?;
                    key.set("id", name)?;
                    key.set("usable", usable)?;
                    list.push(key)?;
                }
                Ok((Value::Table(list), Value::Nil))
            }
            Err(problem) => Ok((Value::Nil, Value::String(lua.create_string(problem)?))),
        });
        methods.add_method_mut("decode_mp4", |lua, session, (data, restart, last, limit): (LuaString, Option<bool>, Option<bool>, Option<usize>)| {
            let (pcm, more) = session.decode_mp4(data.as_bytes().to_vec(), restart.unwrap_or(false), last.unwrap_or(false), limit).map_err(mlua::Error::runtime)?;
            Ok((lua.create_string(pcm)?, more))
        });
        methods.add_method("format", |lua, session, ()| {
            let format = lua.create_table()?;
            match (&session.codec, &session.config) {
                (Some(codec), _) => {
                    format.set("rate", codec.rate)?;
                    format.set("channels", codec.channels)?;
                    format.set("bits", codec.bits)?;
                }
                (None, Some(config)) => {
                    format.set("rate", config.rate)?;
                    format.set("channels", config.channels)?;
                    format.set("bits", 16)?;
                }
                _ => return Ok(Value::Nil),
            }
            Ok(Value::Table(format))
        });
    }
}

pub fn open(lua: &Lua, init_data: Vec<u8>) -> mlua::Result<(Value, Value)> {
    match Session::open(&init_data) {
        Ok(session) => Ok((Value::UserData(lua.create_userdata(session)?), Value::Nil)),
        Err(problem) => Ok((Value::Nil, Value::String(lua.create_string(problem)?))),
    }
}
