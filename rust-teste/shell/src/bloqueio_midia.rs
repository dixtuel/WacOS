//! Ponte de mídia para a tela de bloqueio (AuthUX.dll na sessão atual do usuário).
//!
//! Expõe estado somente leitura em seção de memória `Local\WacOSAuthMediaState`
//! (ACLs: usuário atual + leitura para `SYSTEM`) e três eventos auto-reset
//! (`Prev`/`Toggle`/`Next` com `EVENT_MODIFY_STATE` para `SYSTEM`) encaminhados para
//! `ilha::media_cmd`.

use std::collections::HashSet;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::log;
use comum::windows::core::{w, PCWSTR};
use comum::windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, HANDLE, HLOCAL, WAIT_OBJECT_0,
};
use comum::windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use comum::windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use comum::windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use comum::windows::Win32::System::SystemInformation::GetTickCount64;
use comum::windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcessToken, SetEvent, WaitForMultipleObjects, INFINITE,
};

use comum::Cor;

pub const MAGIC: u32 = 0x5741_4D44; // 'WAMD'
pub const VERSION: u32 = 4;
pub const MAX_STR: usize = 128;
pub const MAX_ART: usize = 600;
pub const MAX_DEVS: usize = 4;
pub const DEV_STR: usize = 48;
pub const MAX_ANIM_PATH: usize = 260;

const SHM_NAME: PCWSTR = w!("Local\\WacOSAuthMediaState");
const CMD_SHM_NAME: PCWSTR = w!("Local\\WacOSAuthMediaCmd");
const EV_PREV_NAME: PCWSTR = w!("Local\\WacOSAuthMediaPrev");
const EV_TOGGLE_NAME: PCWSTR = w!("Local\\WacOSAuthMediaToggle");
const EV_NEXT_NAME: PCWSTR = w!("Local\\WacOSAuthMediaNext");
const EV_CMD_NAME: PCWSTR = w!("Local\\WacOSAuthMediaCmdEvt");

#[repr(C)]
struct SharedMediaCmd {
    seq: AtomicU32,
    cmd: u32,
    arg: u32,
    ack: AtomicU32,
}

#[repr(C)]
struct SharedMediaState {
    seq: AtomicU32,
    magic: u32,
    version: u32,
    has: u32,
    playing: u32,
    tint_rgb: u32,
    pos_ms: u32,
    len_ms: u32,
    updated_tick_ms: u64,
    art_gen: u32,
    art_w: u32,
    art_h: u32,
    reserved: u32,
    title: [u16; MAX_STR],
    artist: [u16; MAX_STR],
    album: [u16; MAX_STR],
    art_pbgra: [u8; MAX_ART * MAX_ART * 4],
    dev_count: u32,
    active_dev: u32,
    dev_names: [[u16; DEV_STR]; MAX_DEVS],
    eq_bars: [u8; 8],
    anim_gen: u32,
    anim_path: [u16; MAX_ANIM_PATH],
}

struct SendHandle(HANDLE);
unsafe impl Send for SendHandle {}
impl SendHandle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}
impl Drop for SendHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
            self.0 = HANDLE::default();
        }
    }
}

struct SendPtr(*mut SharedMediaState);
unsafe impl Send for SendPtr {}

struct MappingGuard {
    _map: SendHandle,
    view: SendPtr,
    last_written_gen: u32,
    has_written_art: bool,
    last_has: bool,
    last_playing: bool,
    last_tint: u32,
    last_pos_ms: u32,
    last_len_ms: u32,
    last_flags: u32,
    last_dev_hash: u64,
    last_write_tick: u64,
    last_audio_tick: u64,
    cached_vol: u8,
    cached_mute: bool,
    cached_active_dev: u32,
    cached_devs: Vec<(String, String)>,
    last_title: String,
    last_artist: String,
    last_album: String,
    last_anim_gen: u32,
    last_anim_path: String,
}

impl Drop for MappingGuard {
    fn drop(&mut self) {
        if !self.view.0.is_null() {
            unsafe {
                let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.view.0 as *mut c_void,
                });
            }
            self.view.0 = std::ptr::null_mut();
        }
    }
}

struct WorkerState {
    stop_ev: SendHandle,
    thread: Option<std::thread::JoinHandle<()>>,
}

static STATE: OnceLock<Mutex<Option<MappingGuard>>> = OnceLock::new();
static WORKER: OnceLock<Mutex<Option<WorkerState>>> = OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(true);
static STOPPING: AtomicBool = AtomicBool::new(false);
static WRITTEN_ART_GEN: AtomicU32 = AtomicU32::new(0);
static HAVE_WRITTEN_ART: AtomicBool = AtomicBool::new(false);
static EQ_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static ANIM_ENABLED: AtomicBool = AtomicBool::new(true);
static ANIM_STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static ANIM_PCT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static LIKED: OnceLock<Mutex<Option<HashSet<String>>>> = OnceLock::new();

fn dev_ids_mx() -> &'static Mutex<Vec<String>> {
    static DEV_IDS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    DEV_IDS.get_or_init(|| Mutex::new(Vec::new()))
}

fn liked_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("WacOS").join("liked_tracks.txt"))
}

fn track_key(title: &str, artist: &str) -> String {
    format!("{}\t{}", title.trim().to_lowercase(), artist.trim().to_lowercase())
}

fn with_liked<R>(f: impl FnOnce(&mut HashSet<String>) -> R) -> R {
    let mut guard = LIKED.get_or_init(|| Mutex::new(None)).lock().unwrap();
    if guard.is_none() {
        let mut set = HashSet::new();
        if let Some(p) = liked_path() {
            if let Ok(txt) = std::fs::read_to_string(p) {
                for line in txt.lines() {
                    let s = line.trim();
                    if !s.is_empty() {
                        set.insert(s.to_string());
                    }
                }
            }
        }
        *guard = Some(set);
    }
    f(guard.as_mut().unwrap())
}

fn save_liked(set: &HashSet<String>) {
    if let Some(p) = liked_path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut items: Vec<&str> = set.iter().map(|s| s.as_str()).collect();
        items.sort_unstable();
        let _ = std::fs::write(p, items.join("\n"));
    }
}

fn state_mx() -> &'static Mutex<Option<MappingGuard>> {
    STATE.get_or_init(|| Mutex::new(None))
}

fn worker_mx() -> &'static Mutex<Option<WorkerState>> {
    WORKER.get_or_init(|| Mutex::new(None))
}

fn current_user_sid() -> Option<String> {
    unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() {
            return None;
        }
        let _tok_guard = SendHandle(tok);
        let mut buf = [0u8; 256];
        let mut got = 0u32;
        if GetTokenInformation(
            tok,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut c_void),
            buf.len() as u32,
            &mut got,
        )
        .is_err()
        {
            return None;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid_w = comum::windows::core::PWSTR::null();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid_w).is_err() || sid_w.is_null() {
            return None;
        }
        let s = sid_w.to_string().ok();
        let _ = LocalFree(HLOCAL(sid_w.0 as *mut c_void));
        s
    }
}

unsafe fn with_sddl<R>(sddl: &str, f: impl FnOnce(*const SECURITY_ATTRIBUTES) -> R) -> R {
    let mut wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let mut psd = PSECURITY_DESCRIPTOR::default();
    if ConvertStringSecurityDescriptorToSecurityDescriptorW(
        PCWSTR(wide.as_mut_ptr()),
        SDDL_REVISION_1,
        &mut psd,
        None,
    )
    .is_ok()
        && !psd.0.is_null()
    {
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: psd.0,
            bInheritHandle: false.into(),
        };
        let out = f(&sa);
        let _ = LocalFree(HLOCAL(psd.0));
        out
    } else {
        f(std::ptr::null())
    }
}

fn sddl_for(sy_rights: &str) -> String {
    match current_user_sid() {
        Some(sid) => format!("D:(A;;GA;;;{sid})(A;;{sy_rights};;;SY)"),
        None => format!("D:(A;;GA;;;OW)(A;;{sy_rights};;;SY)"),
    }
}

fn encode_utf16_slice(dst: &mut [u16], text: &str) {
    if dst.is_empty() {
        return;
    }
    let max = dst.len();
    let mut i = 0usize;
    for ch in text.chars() {
        let mut buf = [0u16; 2];
        let enc = ch.encode_utf16(&mut buf);
        if i + enc.len() >= max {
            break;
        }
        dst[i..i + enc.len()].copy_from_slice(enc);
        i += enc.len();
    }
    dst[i] = 0;
}

fn encode_utf16(dst: &mut [u16; MAX_STR], text: &str) {
    encode_utf16_slice(dst, text);
}

fn pack_rgb(c: Cor) -> u32 {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 16) | (g << 8) | b
}

fn secs_to_ms(secs: f64) -> u32 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0;
    }
    (secs * 1000.0).round().clamp(0.0, u32::MAX as f64) as u32
}

fn ensure_mapping(slot: &mut Option<MappingGuard>) -> Option<&mut MappingGuard> {
    if slot.is_some() {
        return slot.as_mut();
    }
    let size = std::mem::size_of::<SharedMediaState>() as u32;
    let sddl = sddl_for("GR");
    unsafe {
        let map = with_sddl(&sddl, |sa| {
            let sa_opt = if sa.is_null() { None } else { Some(sa) };
            CreateFileMappingW(
                comum::windows::Win32::Foundation::INVALID_HANDLE_VALUE,
                sa_opt,
                PAGE_READWRITE,
                0,
                size,
                SHM_NAME,
            )
        });
        let map = match map {
            Ok(h) if !h.is_invalid() => h,
            Ok(_) | Err(_) => {
                log!("bloqueio_midia: CreateFileMappingW falhou ({:?})", GetLastError());
                return None;
            }
        };
        let addr = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, size as usize);
        if addr.Value.is_null() {
            log!("bloqueio_midia: MapViewOfFile falhou ({:?})", GetLastError());
            let _ = CloseHandle(map);
            return None;
        }
        let ptr = addr.Value as *mut SharedMediaState;
        std::ptr::write_bytes(ptr, 0, 1);
        (*ptr).magic = MAGIC;
        (*ptr).version = VERSION;
        (*ptr).seq.store(0, Ordering::Release);
        WRITTEN_ART_GEN.store(0, Ordering::Relaxed);
        HAVE_WRITTEN_ART.store(false, Ordering::Relaxed);
        *slot = Some(MappingGuard {
            _map: SendHandle(map),
            view: SendPtr(ptr),
            last_written_gen: 0,
            has_written_art: false,
            last_has: false,
            last_playing: false,
            last_tint: 0,
            last_pos_ms: 0,
            last_len_ms: 0,
            last_flags: 0,
            last_dev_hash: 0,
            last_write_tick: 0,
            last_audio_tick: 0,
            cached_vol: 100,
            cached_mute: false,
            cached_active_dev: 0,
            cached_devs: Vec::new(),
            last_title: String::new(),
            last_artist: String::new(),
            last_album: String::new(),
            last_anim_gen: 0,
            last_anim_path: String::new(),
        });
    }
    slot.as_mut()
}

fn clear_mapping(g: &mut MappingGuard) {
    if !g.last_has && g.last_write_tick > 0 {
        return;
    }
    let now = unsafe { GetTickCount64() };
    unsafe {
        let p = &mut *g.view.0;
        let next_odd = p.seq.load(Ordering::Relaxed).wrapping_add(1) | 1;
        p.seq.store(next_odd, Ordering::Release);
        std::sync::atomic::fence(Ordering::SeqCst);
        p.magic = MAGIC;
        p.version = VERSION;
        p.has = 0;
        p.playing = 0;
        p.tint_rgb = 0;
        p.pos_ms = 0;
        p.len_ms = 0;
        p.updated_tick_ms = now;
        p.art_w = 0;
        p.art_h = 0;
        p.title[0] = 0;
        p.artist[0] = 0;
        p.album[0] = 0;
        p.anim_gen = 0;
        p.anim_path[0] = 0;
        p.seq.store(next_odd.wrapping_add(1), Ordering::Release);
    }
    g.last_has = false;
    g.last_playing = false;
    g.last_tint = 0;
    g.last_pos_ms = 0;
    g.last_len_ms = 0;
    g.last_flags = 0;
    g.last_write_tick = now;
    g.last_title.clear();
    g.last_artist.clear();
    g.last_album.clear();
    g.last_anim_gen = 0;
    g.last_anim_path.clear();
    g.has_written_art = false;
    HAVE_WRITTEN_ART.store(false, Ordering::Relaxed);
}

fn create_named_event(name: PCWSTR, sddl: &str) -> Option<SendHandle> {
    unsafe {
        let ev = with_sddl(sddl, |sa| {
            let sa_opt = if sa.is_null() { None } else { Some(sa) };
            CreateEventW(sa_opt, false, false, name)
        });
        match ev {
            Ok(h) if !h.is_invalid() => Some(SendHandle(h)),
            _ => {
                log!("bloqueio_midia: CreateEventW falhou ({:?})", GetLastError());
                None
            }
        }
    }
}

pub fn needs_art(art_gen: u32) -> bool {
    ENABLED.load(Ordering::Relaxed)
        && (!HAVE_WRITTEN_ART.load(Ordering::Relaxed)
            || WRITTEN_ART_GEN.load(Ordering::Relaxed) != art_gen)
}

fn refresh_cached_audio(g: &mut MappingGuard, now: u64, force: bool) -> bool {
    if !force && g.last_audio_tick > 0 && now.saturating_sub(g.last_audio_tick) < 1200 {
        return false;
    }
    g.last_audio_tick = now;
    let (vol, mute) = crate::som::lock_audio_state();
    let outs = crate::central::outputs();
    let mut devs = Vec::with_capacity(MAX_DEVS);
    let mut ids = Vec::with_capacity(MAX_DEVS);
    let mut active = 0u32;
    let mut h = 14695981039346656037u64;
    for o in outs.into_iter().take(MAX_DEVS) {
        if o.def {
            active = devs.len() as u32;
        }
        for b in o.name.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(1099511628211);
        }
        h ^= if o.def { 1 } else { 0 };
        ids.push(o.id.clone());
        devs.push((o.id, o.name));
    }
    *dev_ids_mx().lock().unwrap() = ids;
    let changed = g.cached_vol != vol || g.cached_mute != mute || g.cached_active_dev != active || g.last_dev_hash != h;
    g.cached_vol = vol;
    g.cached_mute = mute;
    g.cached_active_dev = active;
    g.last_dev_hash = h;
    g.cached_devs = devs;
    changed
}

fn write_audio_into_mapping(g: &mut MappingGuard, media_flags: u32) -> u32 {
    let mut full_flags = media_flags & 0x0001_00DF;
    if g.cached_mute {
        full_flags |= 1 << 5;
    }
    full_flags |= (g.cached_vol as u32) << 8;
    full_flags |= ((ANIM_STATE.load(Ordering::Relaxed) as u32) & 0x3) << 17;
    full_flags |= ((ANIM_PCT.load(Ordering::Relaxed).min(100) as u32) & 0x7F) << 19;
    unsafe {
        let p = &mut *g.view.0;
        p.reserved = full_flags;
        p.dev_count = (g.cached_devs.len() as u32).min(MAX_DEVS as u32);
        p.active_dev = g.cached_active_dev;
        for (idx, row) in p.dev_names.iter_mut().enumerate() {
            if let Some((_, name)) = g.cached_devs.get(idx) {
                encode_utf16_slice(row, name);
            } else {
                row[0] = 0;
            }
        }
    }
    full_flags
}

fn push_audio_update_now() {
    let mut guard = state_mx().lock().unwrap();
    let Some(g) = guard.as_mut() else { return; };
    if !g.last_has {
        return;
    }
    let now = unsafe { GetTickCount64() };
    refresh_cached_audio(g, now, true);
    let base_flags = g.last_flags & 0x0001_00DF;
    unsafe {
        let p = &mut *g.view.0;
        let next_odd = p.seq.load(Ordering::Relaxed).wrapping_add(1) | 1;
        p.seq.store(next_odd, Ordering::Release);
        std::sync::atomic::fence(Ordering::SeqCst);
        let full = write_audio_into_mapping(g, base_flags);
        g.last_flags = full;
        p.seq.store(next_odd.wrapping_add(1), Ordering::Release);
    }
}

pub fn publish(
    has: bool,
    playing: bool,
    tint: Cor,
    pos_s: f64,
    len_s: f64,
    title: &str,
    artist: &str,
    album: &str,
    art_gen: u32,
    art_w: u32,
    art_h: u32,
    art_px: &[u8],
    media_flags: u32,
    anim_gen: u32,
    anim_path: &str,
) {
    if STOPPING.load(Ordering::Relaxed) {
        return;
    }
    let mut guard = state_mx().lock().unwrap();
    let Some(g) = ensure_mapping(&mut guard) else {
        return;
    };
    if !ENABLED.load(Ordering::Relaxed) || !has {
        clear_mapping(g);
        return;
    }

    let pos_ms = secs_to_ms(pos_s);
    let len_ms = secs_to_ms(len_s);
    let tint_rgb = pack_rgb(tint);
    let now = unsafe { GetTickCount64() };
    let audio_changed = refresh_cached_audio(g, now, !g.last_has);
    let liked_bit = if !title.trim().is_empty() && with_liked(|s| s.contains(&track_key(title, artist))) {
        1 << 6
    } else {
        0
    };
    let anim_bits = (if ANIM_ENABLED.load(Ordering::Relaxed) { 1 << 7 } else { 0 })
        | (if !anim_path.is_empty() { 1 << 16 } else { 0 });
    let effective_media_flags = (media_flags & 0x1F) | liked_bit | anim_bits;
    let full_flags = effective_media_flags
        | (if g.cached_mute { 1 << 5 } else { 0 })
        | ((g.cached_vol as u32) << 8)
        | (((ANIM_STATE.load(Ordering::Relaxed) as u32) & 0x3) << 17)
        | (((ANIM_PCT.load(Ordering::Relaxed).min(100) as u32) & 0x7F) << 19);

    let art_dirty = !g.has_written_art || g.last_written_gen != art_gen;
    let anim_dirty = g.last_anim_gen != anim_gen || g.last_anim_path != anim_path;
    let meta_changed = !g.last_has
        || g.last_playing != playing
        || g.last_tint != tint_rgb
        || g.last_len_ms != len_ms
        || g.last_flags != full_flags
        || audio_changed
        || g.last_title != title
        || g.last_artist != artist
        || g.last_album != album
        || art_dirty
        || anim_dirty;
    let pos_changed = pos_ms.abs_diff(g.last_pos_ms) >= 350
        || (playing && now.saturating_sub(g.last_write_tick) >= 900);

    if !meta_changed && !pos_changed {
        return;
    }

    // Só redimensiona capa nova quando art_gen muda e art_px veio preenchido.
    let mut scaled_art: Option<(u32, u32, Vec<u8>)> = None;
    if art_dirty && art_w > 0 && art_h > 0 && !art_px.is_empty() {
        let expected = (art_w as usize)
            .saturating_mul(art_h as usize)
            .saturating_mul(4);
        if art_px.len() >= expected {
            if art_w <= MAX_ART as u32 && art_h <= MAX_ART as u32 {
                scaled_art = Some((art_w, art_h, art_px[..expected].to_vec()));
            } else {
                let mut img = crate::ui::Img {
                    w: art_w,
                    h: art_h,
                    px: art_px[..expected].to_vec(),
                };
                crate::ui::downscale(&mut img, MAX_ART as u32);
                if img.w > 0
                    && img.h > 0
                    && img.w <= MAX_ART as u32
                    && img.h <= MAX_ART as u32
                    && img.px.len() <= MAX_ART * MAX_ART * 4
                {
                    scaled_art = Some((img.w, img.h, img.px));
                }
            }
        }
    }

    unsafe {
        let p = &mut *g.view.0;
        let next_odd = p.seq.load(Ordering::Relaxed).wrapping_add(1) | 1;
        p.seq.store(next_odd, Ordering::Release);
        std::sync::atomic::fence(Ordering::SeqCst);

        p.magic = MAGIC;
        p.version = VERSION;
        p.has = 1;
        p.playing = if playing { 1 } else { 0 };
        p.tint_rgb = tint_rgb;
        p.pos_ms = pos_ms;
        p.len_ms = len_ms;
        p.updated_tick_ms = now;
        let written_flags = write_audio_into_mapping(g, effective_media_flags);

        if meta_changed {
            encode_utf16(&mut p.title, title);
            encode_utf16(&mut p.artist, artist);
            encode_utf16(&mut p.album, album);
            p.anim_gen = anim_gen;
            encode_utf16_slice(&mut p.anim_path, anim_path);
        }

        if let Some((sw, sh, ref px)) = scaled_art {
            let copy_len = px.len().min(p.art_pbgra.len());
            p.art_pbgra[..copy_len].copy_from_slice(&px[..copy_len]);
            p.art_w = sw;
            p.art_h = sh;
            p.art_gen = art_gen;
            g.last_written_gen = art_gen;
            g.has_written_art = true;
            WRITTEN_ART_GEN.store(art_gen, Ordering::Relaxed);
            HAVE_WRITTEN_ART.store(true, Ordering::Relaxed);
        } else if art_dirty && art_w == 0 {
            p.art_w = 0;
            p.art_h = 0;
            p.art_gen = art_gen;
            g.last_written_gen = art_gen;
            g.has_written_art = false;
            WRITTEN_ART_GEN.store(art_gen, Ordering::Relaxed);
            HAVE_WRITTEN_ART.store(false, Ordering::Relaxed);
        }

        p.seq.store(next_odd.wrapping_add(1), Ordering::Release);
        g.last_flags = written_flags;
    }

    g.last_has = true;
    g.last_playing = playing;
    g.last_tint = tint_rgb;
    g.last_pos_ms = pos_ms;
    g.last_len_ms = len_ms;
    g.last_write_tick = now;
    if g.last_title != title {
        g.last_title.clear();
        g.last_title.push_str(title);
    }
    if g.last_artist != artist {
        g.last_artist.clear();
        g.last_artist.push_str(artist);
    }
    if g.last_album != album {
        g.last_album.clear();
        g.last_album.push_str(album);
    }
    g.last_anim_gen = anim_gen;
    if g.last_anim_path != anim_path {
        g.last_anim_path.clear();
        g.last_anim_path.push_str(anim_path);
    }
}

pub fn anim_enabled() -> bool {
    ANIM_ENABLED.load(Ordering::Relaxed)
}

pub fn anim_is_idle() -> bool {
    ANIM_STATE.load(Ordering::Relaxed) == 0
}

pub fn set_anim_progress(state: u8, pct: u8) {
    let st = state.min(3);
    let p_pct = pct.min(100);
    let prev_st = ANIM_STATE.swap(st, Ordering::AcqRel);
    let prev_pct = ANIM_PCT.swap(p_pct, Ordering::AcqRel);
    if prev_st == st && prev_pct == p_pct {
        return;
    }
    let mut guard = state_mx().lock().unwrap();
    let Some(g) = guard.as_mut() else { return; };
    if !g.last_has {
        return;
    }
    let base_flags = g.last_flags & 0x0001_00DF;
    unsafe {
        let sp = &mut *g.view.0;
        let next_odd = sp.seq.load(Ordering::Relaxed).wrapping_add(1) | 1;
        sp.seq.store(next_odd, Ordering::Release);
        std::sync::atomic::fence(Ordering::SeqCst);
        g.last_flags = write_audio_into_mapping(g, base_flags);
        sp.seq.store(next_odd.wrapping_add(1), Ordering::Release);
    }
}

pub fn start() {
    STOPPING.store(false, Ordering::Release);
    let enabled = crate::shell::setting("bloqueio_musica", "1") != "0";
    ENABLED.store(enabled, Ordering::Release);
    let anim_on = crate::shell::setting("bloqueio_capa_animada", "1") != "0";
    ANIM_ENABLED.store(anim_on, Ordering::Release);

    {
        let mut guard = state_mx().lock().unwrap();
        let _ = ensure_mapping(&mut guard);
    }

    let mut wguard = worker_mx().lock().unwrap();
    if wguard.is_some() {
        return;
    }

    let ev_sddl = sddl_for("0x0002"); // SYSTEM: apenas EVENT_MODIFY_STATE
    let Some(ev_prev) = create_named_event(EV_PREV_NAME, &ev_sddl) else {
        return;
    };
    let Some(ev_toggle) = create_named_event(EV_TOGGLE_NAME, &ev_sddl) else {
        return;
    };
    let Some(ev_next) = create_named_event(EV_NEXT_NAME, &ev_sddl) else {
        return;
    };
    let Some(ev_cmd) = create_named_event(EV_CMD_NAME, &ev_sddl) else {
        return;
    };

    let cmd_sddl = sddl_for("GRGW");
    let cmd_sz = std::mem::size_of::<SharedMediaCmd>() as u32;
    let cmd_map_opt: Option<(SendHandle, SendPtr)> = unsafe {
        let m = with_sddl(&cmd_sddl, |sa| {
            let sa_opt = if sa.is_null() { None } else { Some(sa) };
            CreateFileMappingW(
                comum::windows::Win32::Foundation::INVALID_HANDLE_VALUE,
                sa_opt,
                PAGE_READWRITE,
                0,
                cmd_sz,
                CMD_SHM_NAME,
            )
        });
        match m {
            Ok(h) if !h.is_invalid() => {
                let addr = MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, cmd_sz as usize);
                if addr.Value.is_null() {
                    let _ = CloseHandle(h);
                    None
                } else {
                    let ptr = addr.Value as *mut SharedMediaCmd;
                    std::ptr::write_bytes(ptr, 0, 1);
                    Some((SendHandle(h), SendPtr(ptr as *mut SharedMediaState)))
                }
            }
            _ => None,
        }
    };
    let stop_raw = match unsafe { CreateEventW(None, true, false, None) } {
        Ok(h) if !h.is_invalid() => h,
        _ => return,
    };
    let stop_for_worker = unsafe {
        let mut dup = HANDLE::default();
        let proc_h = GetCurrentProcess();
        let ok = comum::windows::Win32::Foundation::DuplicateHandle(
            proc_h,
            stop_raw,
            proc_h,
            &mut dup,
            0,
            false,
            comum::windows::Win32::Foundation::DUPLICATE_SAME_ACCESS,
        );
        if ok.is_err() || dup.is_invalid() {
            let _ = CloseHandle(stop_raw);
            return;
        }
        SendHandle(dup)
    };

    let thread = std::thread::Builder::new()
        .name("bloqueio-midia".into())
        .spawn(move || {
            let _cmd_keep = cmd_map_opt;
            let cmd_ptr = _cmd_keep.as_ref().map(|x| x.1.0 as *mut SharedMediaCmd);
            let mut last_cmd_seq = 0u32;
            let handles = [
                ev_prev.raw(),
                ev_toggle.raw(),
                ev_next.raw(),
                ev_cmd.raw(),
                stop_for_worker.raw(),
            ];
            let mut last_cmd_at = 0u64;
            let mut eq_seq = 0u8;
            loop {
                let now_loop = unsafe { GetTickCount64() };
                let eq_until = EQ_UNTIL_MS.load(Ordering::Relaxed);
                let eq_on = now_loop < eq_until;
                let timeout = if eq_on { 33 } else { INFINITE };
                let r = unsafe { WaitForMultipleObjects(&handles, false, timeout) };
                if STOPPING.load(Ordering::Acquire) {
                    crate::espectro::liga_lock(false);
                    break;
                }
                let now_after = unsafe { GetTickCount64() };
                if now_after < EQ_UNTIL_MS.load(Ordering::Relaxed) {
                    let mut raw = [0.0f32; crate::espectro::N];
                    let vivo = crate::espectro::bandas(&mut raw);
                    const RANGES: [(usize, usize); 6] = [(0, 6), (6, 13), (13, 21), (21, 29), (29, 37), (37, 48)];
                    let mut packed = [0u8; 8];
                    if vivo {
                        for (bi, &(lo, hi)) in RANGES.iter().enumerate() {
                            let mut pk = 0.0f32;
                            let mut sum = 0.0f32;
                            for j in lo..hi {
                                let v = raw[j];
                                if v > pk { pk = v; }
                                sum += v;
                            }
                            let avg = sum / ((hi - lo) as f32);
                            let val = (pk * 0.65 + avg * 0.35).clamp(0.0, 1.0);
                            packed[bi] = (val * 255.0).round() as u8;
                        }
                        packed[6] = 1;
                    }
                    eq_seq = eq_seq.wrapping_add(1);
                    packed[7] = eq_seq;
                    if let Ok(mut guard) = state_mx().try_lock() {
                        if let Some(g) = guard.as_mut() {
                            unsafe {
                                std::ptr::write_volatile(&mut (*g.view.0).eq_bars, packed);
                            }
                        }
                    }
                } else if eq_on {
                    crate::espectro::liga_lock(false);
                    if let Ok(mut guard) = state_mx().try_lock() {
                        if let Some(g) = guard.as_mut() {
                            unsafe {
                                std::ptr::write_volatile(&mut (*g.view.0).eq_bars, [0u8; 8]);
                            }
                        }
                    }
                }
                if r.0 == 0x0000_0102 { // WAIT_TIMEOUT
                    continue;
                }
                let idx = r.0.wrapping_sub(WAIT_OBJECT_0.0);
                if idx == 4 || idx > 4 {
                    crate::espectro::liga_lock(false);
                    break;
                }
                if !ENABLED.load(Ordering::Relaxed) {
                    continue;
                }
                if idx == 3 {
                    if let Some(cp) = cmd_ptr {
                        unsafe {
                            std::sync::atomic::fence(Ordering::SeqCst);
                            let p = &*cp;
                            let s = p.seq.load(Ordering::Acquire);
                            if s != last_cmd_seq {
                                last_cmd_seq = s;
                                let c = p.cmd;
                                let arg = p.arg;
                                p.ack.store(s, Ordering::Release);
                                match c {
                                    1..=3 => crate::ilha::media_cmd(c as i32, 0.0),
                                    4 => crate::ilha::media_cmd(4, if arg != 0 { 1.0 } else { 0.0 }),
                                    5 => crate::ilha::media_cmd(5, arg as f64 / 1000.0),
                                    6 => crate::ilha::media_cmd(6, (arg % 3) as f64),
                                    7 => {
                                        let pct = arg.min(100) as u8;
                                        crate::som::volume_pedir((pct as f32) / 100.0);
                                        let mut guard = state_mx().lock().unwrap();
                                        if let Some(g) = guard.as_mut() {
                                            g.cached_vol = pct;
                                            g.cached_mute = pct == 0;
                                            let base_flags = g.last_flags & 0x0001_00DF;
                                            let sp = &mut *g.view.0;
                                            let next_odd = sp.seq.load(Ordering::Relaxed).wrapping_add(1) | 1;
                                            sp.seq.store(next_odd, Ordering::Release);
                                            std::sync::atomic::fence(Ordering::SeqCst);
                                            g.last_flags = write_audio_into_mapping(g, base_flags);
                                            sp.seq.store(next_odd.wrapping_add(1), Ordering::Release);
                                        }
                                    }
                                    8 => {
                                        let (v, m) = crate::som::lock_toggle_mute();
                                        let mut guard = state_mx().lock().unwrap();
                                        if let Some(g) = guard.as_mut() {
                                            g.cached_vol = v;
                                            g.cached_mute = m;
                                            let base_flags = g.last_flags & 0x0001_00DF;
                                            let sp = &mut *g.view.0;
                                            let next_odd = sp.seq.load(Ordering::Relaxed).wrapping_add(1) | 1;
                                            sp.seq.store(next_odd, Ordering::Release);
                                            std::sync::atomic::fence(Ordering::SeqCst);
                                            g.last_flags = write_audio_into_mapping(g, base_flags);
                                            sp.seq.store(next_odd.wrapping_add(1), Ordering::Release);
                                        }
                                    }
                                    9 => {
                                        let id_opt = dev_ids_mx().lock().unwrap().get(arg as usize).cloned();
                                        if let Some(id) = id_opt {
                                            crate::som::lock_set_default_output(&id);
                                            push_audio_update_now();
                                        }
                                    }
                                    10 => {
                                        let mut guard = state_mx().lock().unwrap();
                                        if let Some(g) = guard.as_mut() {
                                            if !g.last_title.trim().is_empty() {
                                                let k = track_key(&g.last_title, &g.last_artist);
                                                let on = arg != 0;
                                                with_liked(|set| {
                                                    if on {
                                                        set.insert(k);
                                                    } else {
                                                        set.remove(&k);
                                                    }
                                                    save_liked(set);
                                                });
                                                let base_flags = (g.last_flags & 0x0001_009F) | (if on { 1 << 6 } else { 0 });
                                                let sp = &mut *g.view.0;
                                                let next_odd = sp.seq.load(Ordering::Relaxed).wrapping_add(1) | 1;
                                                sp.seq.store(next_odd, Ordering::Release);
                                                std::sync::atomic::fence(Ordering::SeqCst);
                                                g.last_flags = write_audio_into_mapping(g, base_flags);
                                                sp.seq.store(next_odd.wrapping_add(1), Ordering::Release);
                                            }
                                        }
                                    }
                                    11 => {
                                        if arg != 0 {
                                            let t = unsafe { GetTickCount64() };
                                            EQ_UNTIL_MS.store(t + 4000, Ordering::Release);
                                            crate::espectro::liga_lock(true);
                                        } else {
                                            EQ_UNTIL_MS.store(0, Ordering::Release);
                                            crate::espectro::liga_lock(false);
                                        }
                                    }
                                    12 => {
                                        let on = arg != 0;
                                        let was_on = ANIM_ENABLED.swap(on, Ordering::AcqRel);
                                        crate::shell::set_setting("bloqueio_capa_animada", if on { "1" } else { "0" });
                                        if on && !was_on && ANIM_STATE.load(Ordering::Relaxed) != 2 {
                                            ANIM_STATE.store(0, Ordering::Release);
                                            ANIM_PCT.store(0, Ordering::Release);
                                        }
                                        let mut guard = state_mx().lock().unwrap();
                                        if let Some(g) = guard.as_mut() {
                                            let base_flags = (g.last_flags & 0x0001_005F) | (if on { 1 << 7 } else { 0 });
                                            let sp = &mut *g.view.0;
                                            let next_odd = sp.seq.load(Ordering::Relaxed).wrapping_add(1) | 1;
                                            sp.seq.store(next_odd, Ordering::Release);
                                            std::sync::atomic::fence(Ordering::SeqCst);
                                            g.last_flags = write_audio_into_mapping(g, base_flags);
                                            sp.seq.store(next_odd.wrapping_add(1), Ordering::Release);
                                        }
                                        drop(guard);
                                        if on && !was_on {
                                            crate::ilha::media_wake_lock();
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    continue;
                }
                let now = unsafe { GetTickCount64() };
                if now.saturating_sub(last_cmd_at) < 120 {
                    continue;
                }
                last_cmd_at = now;
                let cmd = match idx {
                    0 => 3, // SkipPrevious
                    1 => 1, // TogglePlayPause
                    2 => 2, // SkipNext
                    _ => continue,
                };
                crate::ilha::media_cmd(cmd, 0.0);
            }
        })
        .ok();

    *wguard = Some(WorkerState {
        stop_ev: SendHandle(stop_raw),
        thread,
    });
}

pub fn reload() {
    let enabled = crate::shell::setting("bloqueio_musica", "1") != "0";
    let prev = ENABLED.swap(enabled, Ordering::AcqRel);
    let anim_on = crate::shell::setting("bloqueio_capa_animada", "1") != "0";
    ANIM_ENABLED.store(anim_on, Ordering::Release);
    if !enabled {
        let mut guard = state_mx().lock().unwrap();
        if let Some(g) = guard.as_mut() {
            clear_mapping(g);
        }
    } else if !prev {
        crate::ilha::media_wake_lock();
    }
}

pub fn stop() {
    STOPPING.store(true, Ordering::Release);
    if let Some(mut ws) = worker_mx().lock().unwrap().take() {
        unsafe {
            let _ = SetEvent(ws.stop_ev.raw());
        }
        if let Some(t) = ws.thread.take() {
            let _ = t.join();
        }
    }
    let mut guard = state_mx().lock().unwrap();
    if let Some(g) = guard.as_mut() {
        clear_mapping(g);
    }
    *guard = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_state_layout_matches_cpp_contract() {
        assert_eq!(std::mem::size_of::<SharedMediaState>(), 1_441_752);
        assert_eq!(std::mem::offset_of!(SharedMediaState, seq), 0);
        assert_eq!(std::mem::offset_of!(SharedMediaState, magic), 4);
        assert_eq!(std::mem::offset_of!(SharedMediaState, version), 8);
        assert_eq!(std::mem::offset_of!(SharedMediaState, has), 12);
        assert_eq!(std::mem::offset_of!(SharedMediaState, playing), 16);
        assert_eq!(std::mem::offset_of!(SharedMediaState, tint_rgb), 20);
        assert_eq!(std::mem::offset_of!(SharedMediaState, pos_ms), 24);
        assert_eq!(std::mem::offset_of!(SharedMediaState, len_ms), 28);
        assert_eq!(std::mem::offset_of!(SharedMediaState, updated_tick_ms), 32);
        assert_eq!(std::mem::offset_of!(SharedMediaState, art_gen), 40);
        assert_eq!(std::mem::offset_of!(SharedMediaState, art_w), 44);
        assert_eq!(std::mem::offset_of!(SharedMediaState, art_h), 48);
        assert_eq!(std::mem::offset_of!(SharedMediaState, reserved), 52);
        assert_eq!(std::mem::offset_of!(SharedMediaState, title), 56);
        assert_eq!(std::mem::offset_of!(SharedMediaState, artist), 312);
        assert_eq!(std::mem::offset_of!(SharedMediaState, album), 568);
        assert_eq!(std::mem::offset_of!(SharedMediaState, art_pbgra), 824);
        assert_eq!(std::mem::offset_of!(SharedMediaState, dev_count), 1_440_824);
        assert_eq!(std::mem::offset_of!(SharedMediaState, active_dev), 1_440_828);
        assert_eq!(std::mem::offset_of!(SharedMediaState, dev_names), 1_440_832);
        assert_eq!(std::mem::offset_of!(SharedMediaState, eq_bars), 1_441_216);
        assert_eq!(std::mem::offset_of!(SharedMediaState, anim_gen), 1_441_224);
        assert_eq!(std::mem::offset_of!(SharedMediaState, anim_path), 1_441_228);
        assert_eq!(std::mem::size_of::<SharedMediaCmd>(), 16);
    }

    #[test]
    fn encode_utf16_truncates_on_char_boundary_with_nul() {
        let mut buf = [0xFFFFu16; MAX_STR];
        let s = format!("{}𝄞extra", "a".repeat(MAX_STR - 2));
        encode_utf16(&mut buf, &s);
        let nul = buf.iter().position(|&c| c == 0).expect("must be NUL terminated");
        assert_eq!(nul, MAX_STR - 2);
        assert!(String::from_utf16(&buf[..nul]).is_ok());
    }

    #[test]
    fn pack_rgb_and_secs_clamp_cleanly() {
        let c = Cor { r: 1.5, g: 0.5, b: -0.2, a: 1.0 };
        assert_eq!(pack_rgb(c), 0x00FF_8000);
        assert_eq!(secs_to_ms(-5.0), 0);
        assert_eq!(secs_to_ms(f64::NAN), 0);
        assert_eq!(secs_to_ms(12.345), 12345);
    }
}
