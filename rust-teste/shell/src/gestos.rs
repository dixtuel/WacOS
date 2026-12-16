//! gestos.rs: três dedos no touchpad de precisão, como no Mac (pedido do Hades no Discord: "three finger swipe
//! left/right to switch windows instead of getting the alt + tab screen"). Ajuste `gesto_tres_dedos`, DESLIGADO por
//! padrão (Ajustes > Trackpad).
//!
//! Por que Raw Input e não o gesto do Windows: o Windows só oferece, para três dedos, "trocar de app" com a tela dele
//! (a do Alt+Tab), "trocar de área de trabalho" ou "áudio". Nenhum troca de janela direto. Então o Shell lê o próprio
//! touchpad (HID página 0x0D, uso 0x05 = touchpad de precisão) por Raw Input, conta os dedos encostados e mede o
//! deslocamento do centro deles:
//!   - para os lados: troca para o app anterior/seguinte na ordem de uso (a mesma do seletor, sem mostrar painel nenhum);
//!     dedos para a esquerda = o próximo da lista (mais antigo), para a direita = volta. Enquanto os gestos seguem
//!     (até 2 s entre um e outro), a ordem fica congelada, então dá para andar por vários apps e voltar;
//!   - para cima: Mission Control; para baixo: Exposé do app da frente (os gestos de três dedos do Mac).
//! O Raw Input não tira o gesto do Windows (as duas coisas aconteceriam juntas), então, ao ligar, o Shell guarda o valor
//! de HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad\ThreeFingerSlideEnabled em
//! %APPDATA%\Shell\gesto-tres-dedos-antes.txt e o põe em 0 ("nada"); ao desligar, devolve o valor guardado (ou apaga o
//! valor, se ele não existia) e apaga o arquivo. Sem touchpad de precisão no PC, nada disso acontece (nem o registro é
//! mexido, nem a janela é criada).
//! A pinça opcional de quatro dedos usa os mesmos contatos para abrir o Launchpad ou mostrar a mesa.
//! Uma janela de mensagens em uma thread dedicada recebe WM_INPUT e lê o touchpad com as funções HidP_*
//! do hid.dll, declaradas aqui (o crate windows não tem essas features ligadas no comum, e ligar recompilaria tudo).
#![allow(non_snake_case)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::GetCurrentThreadId;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::{anim, apps, espaco_slide, jogo, launchpad, log, mesa, missioncontrol, shell};

mod pinca;
use pinca::{Action, Motion, Pinch};

const T_SCRUB_END: usize = 0x4754;
const FLICKER_GRACE_MS: f64 = 45.0;

static PAUSED: AtomicBool = AtomicBool::new(false);
static WANT_ACTIVE: AtomicBool = AtomicBool::new(false);
static INPUT_TID: AtomicU32 = AtomicU32::new(0);
static INPUT_STARTING: AtomicBool = AtomicBool::new(false);
static LAST_ON: AtomicBool = AtomicBool::new(false);
static CFG_3_HORIZ: AtomicBool = AtomicBool::new(false);
static CFG_SCRUB: AtomicBool = AtomicBool::new(false);
static CFG_TARGET_FINGERS: AtomicUsize = AtomicUsize::new(3);
static CFG_REDUCE_MOTION: AtomicBool = AtomicBool::new(false);
static CFG_SLIDE: AtomicBool = AtomicBool::new(false);
static CFG_SPACE_ANIMS: AtomicBool = AtomicBool::new(true);
static CFG_PINCH: AtomicBool = AtomicBool::new(false);
static SCRUB_DY: Mutex<f32> = Mutex::new(0.0);
static SCRUB_QUEUED: AtomicBool = AtomicBool::new(false);
static SLIDE_DX: Mutex<f32> = Mutex::new(0.0);
static SLIDE_QUEUED: AtomicBool = AtomicBool::new(false);

fn queue_scrub_dy(dy: f32) {
    *SCRUB_DY.lock().unwrap() += dy;
    if !SCRUB_QUEUED.swap(true, Ordering::AcqRel) {
        shell::na_interface(Box::new(|| {
            SCRUB_QUEUED.store(false, Ordering::Release);
            let mut g = SCRUB_DY.lock().unwrap();
            let d = *g;
            *g = 0.0;
            drop(g);
            if d.abs() > 1e-6 {
                missioncontrol::scrub_update(d);
            }
        }));
    }
}

fn flush_scrub_begin_and_dy(dy: f32) {
    *SCRUB_DY.lock().unwrap() = 0.0;
    SCRUB_QUEUED.store(false, Ordering::Release);
    shell::na_interface(Box::new(move || {
        missioncontrol::scrub_begin(false);
        missioncontrol::scrub_update(dy);
    }));
}

fn flush_scrub_end(vel: f32) {
    *SCRUB_DY.lock().unwrap() = 0.0;
    SCRUB_QUEUED.store(false, Ordering::Release);
    shell::na_interface(Box::new(move || missioncontrol::scrub_end(vel)));
}

fn queue_slide_dx(dx: f32) {
    *SLIDE_DX.lock().unwrap() += dx;
    if !SLIDE_QUEUED.swap(true, Ordering::AcqRel) {
        shell::na_interface(Box::new(|| {
            SLIDE_QUEUED.store(false, Ordering::Release);
            let mut g = SLIDE_DX.lock().unwrap();
            let d = *g;
            *g = 0.0;
            drop(g);
            if d.abs() > 1e-6 {
                espaco_slide::scrub_update(d);
            }
        }));
    }
}

fn flush_slide_begin_and_dx(mode: espaco_slide::SlideMode, dx: f32) {
    *SLIDE_DX.lock().unwrap() = 0.0;
    SLIDE_QUEUED.store(false, Ordering::Release);
    shell::na_interface(Box::new(move || {
        espaco_slide::scrub_begin(mode);
        espaco_slide::scrub_update(dx);
    }));
}

fn flush_slide_end(vel: f32) {
    *SLIDE_DX.lock().unwrap() = 0.0;
    SLIDE_QUEUED.store(false, Ordering::Release);
    shell::na_interface(Box::new(move || espaco_slide::scrub_end(vel)));
}

#[derive(Default)]
pub struct HorizTracker {
    pub active: bool,
    pub scrubbing: bool,
    pub start_x: f32,
    pub start_y: f32,
    pub last_x: f32,
    pub last_ms: f64,
    pub vel_x: f32,
    pub off_since_ms: Option<f64>,
}

impl HorizTracker {
    const GAIN_X: f32 = 1.45;

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn is_horiz_leaning(&self, mean_x: f32, mean_y: f32) -> bool {
        if !self.active {
            return false;
        }
        let dx = (mean_x - self.start_x).abs();
        let dy = (mean_y - self.start_y).abs();
        dx > dy * 1.15 && (dx >= 0.012 || self.vel_x.abs() >= 0.30)
    }

    /// Feeds normalized (x, y) in [0, 1] and returns `(start_slide, dx_scaled, ended)`.
    pub fn update(&mut self, contacts: usize, mean_x: f32, mean_y: f32, target_fingers: usize, now_ms: f64) -> (bool, f32, bool) {
        if contacts == 0 {
            let was_scrub = self.scrubbing;
            self.active = false;
            self.scrubbing = false;
            self.off_since_ms = None;
            return (false, 0.0, was_scrub);
        }
        if contacts != target_fingers {
            if !self.active {
                return (false, 0.0, false);
            }
            let since = *self.off_since_ms.get_or_insert(now_ms);
            if now_ms - since < FLICKER_GRACE_MS {
                return (false, 0.0, false);
            }
            let was_scrub = self.scrubbing;
            self.active = false;
            self.scrubbing = false;
            self.off_since_ms = None;
            return (false, 0.0, was_scrub);
        }
        self.off_since_ms = None;
        if !self.active {
            self.active = true;
            self.scrubbing = false;
            self.start_x = mean_x;
            self.start_y = mean_y;
            self.last_x = mean_x;
            self.last_ms = now_ms;
            self.vel_x = 0.0;
            return (false, 0.0, false);
        }
        let dx_total = mean_x - self.start_x;
        let dy_total = mean_y - self.start_y;
        let dx_step = mean_x - self.last_x;
        let dt = ((now_ms - self.last_ms) / 1000.0).max(0.004) as f32;
        if dx_step.abs() > 1e-5 {
            let peel_off = (self.vel_x > 0.35 && dx_step < 0.0 && dx_step.abs() < 0.008) || (self.vel_x < -0.35 && dx_step > 0.0 && dx_step.abs() < 0.008);
            if !peel_off {
                let inst_v = (dx_step * Self::GAIN_X) / dt;
                self.vel_x = self.vel_x * 0.65 + inst_v * 0.35;
            }
        }
        self.last_x = mean_x;
        self.last_ms = now_ms;
        if !self.scrubbing {
            if dx_total.abs() >= 0.018 && dx_total.abs() > dy_total.abs() * 1.15 {
                self.scrubbing = true;
                return (true, dx_total * Self::GAIN_X, false);
            }
            return (false, 0.0, false);
        }
        (false, dx_step * Self::GAIN_X, false)
    }
}

#[derive(Default)]
pub struct CentroidTracker {
    pub active: bool,
    pub scrubbing: bool,
    pub start_y: f32,
    pub last_y: f32,
    pub last_ms: f64,
    pub vel_y: f32,
    pub off_since_ms: Option<f64>,
}

impl CentroidTracker {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Feeds normalized Y in [0, 1] (0 = top, 1 = bottom) and returns `(start_scrub, dy_up, ended)`.
    pub fn update(&mut self, contacts: usize, mean_y: f32, target_fingers: usize, now_ms: f64) -> (bool, f32, bool) {
        self.update_dir(contacts, mean_y, target_fingers, true, now_ms)
    }

    /// Same as `update`, but `allow_down_start = false` prevents tiny downward wobbles from starting scrub while MC is closed.
    pub fn update_dir(&mut self, contacts: usize, mean_y: f32, target_fingers: usize, allow_down_start: bool, now_ms: f64) -> (bool, f32, bool) {
        if contacts == 0 {
            let was_scrub = self.scrubbing;
            self.active = false;
            self.scrubbing = false;
            self.off_since_ms = None;
            return (false, 0.0, was_scrub);
        }
        if contacts != target_fingers {
            if !self.active {
                return (false, 0.0, false);
            }
            let since = *self.off_since_ms.get_or_insert(now_ms);
            if now_ms - since < FLICKER_GRACE_MS {
                return (false, 0.0, false);
            }
            let was_scrub = self.scrubbing;
            self.active = false;
            self.scrubbing = false;
            self.off_since_ms = None;
            return (false, 0.0, was_scrub);
        }
        self.off_since_ms = None;
        if !self.active {
            self.active = true;
            self.scrubbing = false;
            self.start_y = mean_y;
            self.last_y = mean_y;
            self.last_ms = now_ms;
            self.vel_y = 0.0;
            return (false, 0.0, false);
        }
        let dy_total = self.start_y - mean_y;
        let dy_step = self.last_y - mean_y;
        let dt = ((now_ms - self.last_ms) / 1000.0).max(0.004) as f32;
        if dy_step.abs() > 1e-5 {
            let peel_off = (self.vel_y > 0.35 && dy_step < 0.0 && dy_step.abs() < 0.008) || (self.vel_y < -0.35 && dy_step > 0.0 && dy_step.abs() < 0.008);
            if !peel_off {
                let inst_v = (dy_step * 3.4) / dt;
                self.vel_y = self.vel_y * 0.65 + inst_v * 0.35;
            }
        }
        self.last_y = mean_y;
        self.last_ms = now_ms;
        if !self.scrubbing {
            let trigger = if allow_down_start { dy_total.abs() >= 0.018 } else { dy_total >= 0.018 };
            if trigger {
                self.scrubbing = true;
                return (true, dy_total * 3.4, false);
            }
            return (false, 0.0, false);
        }
        (false, dy_step * 3.4, false)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwipeAction {
    None,
    Horiz(i32),
    Vert(bool),
}

#[derive(Default)]
pub struct SwipeDetector {
    pub ini: Option<(f32, f32)>,
    pub last: (f32, f32),
    pub last_ms: f64,
    pub vel: (f32, f32),
    pub off_since_ms: Option<f64>,
    pub vert_done: bool,
    pub horiz_fired: bool,
    pub last_fire_ms: f64,
}

impl SwipeDetector {
    const DIST_FIRST: f32 = 0.075;
    const DIST_STEP: f32 = 0.09;
    const FLICK_MIN_DIST: f32 = 0.035;
    const FLICK_MIN_VEL: f32 = 0.45;
    const AXIS_RATIO: f32 = 1.15;
    const STEP_COOLDOWN_MS: f64 = 140.0;

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn horiz_dominant(&self, c: (f32, f32)) -> bool {
        let Some(ini) = self.ini else { return false };
        let dx = (c.0 - ini.0).abs();
        let dy = (c.1 - ini.1).abs();
        dx > dy * Self::AXIS_RATIO && (dx >= 0.015 || self.vel.0.abs() >= 0.35)
    }

    pub fn feed(&mut self, contacts: usize, c: (f32, f32), allow_vert: bool, now_ms: f64) -> SwipeAction {
        self.feed_for(contacts, 3, c, allow_vert, now_ms)
    }

    // Só a descida é discreta. Uma subida rápida pertence ao controle 1:1
    // e não deve travá-lo marcando vert_done no detector do Exposé.
    fn feed_down(&mut self, contacts: usize, target: usize, c: (f32, f32), now_ms: f64) -> bool {
        let down = self.ini.is_some_and(|(_, y)| c.1 > y);
        self.feed_for(contacts, target, c, down, now_ms) == SwipeAction::Vert(false)
    }

    pub fn feed_for(&mut self, contacts: usize, target: usize, c: (f32, f32), allow_vert: bool, now_ms: f64) -> SwipeAction {
        if contacts == 0 {
            self.reset();
            return SwipeAction::None;
        }
        if contacts != target {
            if self.ini.is_none() {
                return SwipeAction::None;
            }
            let since = *self.off_since_ms.get_or_insert(now_ms);
            if now_ms - since >= FLICKER_GRACE_MS {
                self.reset();
            }
            return SwipeAction::None;
        }
        self.off_since_ms = None;
        let Some(ini) = self.ini else {
            self.ini = Some(c);
            self.last = c;
            self.last_ms = now_ms;
            self.vel = (0.0, 0.0);
            return SwipeAction::None;
        };
        let dt = ((now_ms - self.last_ms) / 1000.0).max(0.004) as f32;
        let sx = c.0 - self.last.0;
        let sy = c.1 - self.last.1;
        if sx.abs() > 1e-5 {
            self.vel.0 = self.vel.0 * 0.6 + (sx / dt) * 0.4;
        }
        if sy.abs() > 1e-5 {
            self.vel.1 = self.vel.1 * 0.6 + (sy / dt) * 0.4;
        }
        self.last = c;
        self.last_ms = now_ms;

        if self.vert_done {
            return SwipeAction::None;
        }

        let dx = c.0 - ini.0;
        let dy = c.1 - ini.1;

        let dist_req = if self.horiz_fired { Self::DIST_STEP } else { Self::DIST_FIRST };
        let cooldown_ok = !self.horiz_fired || (now_ms - self.last_fire_ms >= Self::STEP_COOLDOWN_MS);
        let dist_hit = dx.abs() >= dist_req;
        let flick_hit = !self.horiz_fired && dx.abs() >= Self::FLICK_MIN_DIST && self.vel.0.abs() >= Self::FLICK_MIN_VEL && (dx * self.vel.0 > 0.0);
        if cooldown_ok && (dist_hit || flick_hit) && dx.abs() > dy.abs() * Self::AXIS_RATIO {
            self.ini = Some(c);
            self.horiz_fired = true;
            self.last_fire_ms = now_ms;
            self.vel = (0.0, 0.0);
            return SwipeAction::Horiz(if dx < 0.0 { 1 } else { -1 });
        }

        if allow_vert && !self.horiz_fired {
            let v_dist = dy.abs() >= Self::DIST_FIRST;
            let v_flick = dy.abs() >= Self::FLICK_MIN_DIST && self.vel.1.abs() >= Self::FLICK_MIN_VEL && (dy * self.vel.1 > 0.0);
            if (v_dist || v_flick) && dy.abs() > dx.abs() * Self::AXIS_RATIO {
                self.vert_done = true;
                return SwipeAction::Vert(dy < 0.0);
            }
        }

        SwipeAction::None
    }
}

pub fn wrap_step(pos: usize, dir: i32, len: usize) -> Option<usize> {
    if len <= 1 {
        return None;
    }
    if pos == usize::MAX {
        return Some(if dir >= 0 { 0 } else { len - 1 });
    }
    Some(((pos as i64 + dir as i64).rem_euclid(len as i64)) as usize)
}

// ---- Raw Input e HidP (user32 / hid.dll)
#[repr(C)]
struct RawInputDevice {
    usage_page: u16,
    usage: u16,
    flags: u32,
    target: HWND,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct RawInputDeviceList {
    device: HANDLE,
    tipo: u32,
}
#[repr(C)]
#[derive(Default)]
struct HidpCaps {
    usage: u16,
    usage_page: u16,
    input_len: u16,
    output_len: u16,
    feature_len: u16,
    reserved: [u16; 17],
    n_link: u16,
    n_in_button: u16,
    n_in_value: u16,
    n_in_data: u16,
    n_out_button: u16,
    n_out_value: u16,
    n_out_data: u16,
    n_feat_button: u16,
    n_feat_value: u16,
    n_feat_data: u16,
}
/// HIDP_VALUE_CAPS (72 bytes); a união Range/NotRange começa com UsageMin = Usage
#[repr(C)]
#[derive(Clone, Copy)]
struct HidpValueCaps {
    usage_page: u16,
    report_id: u8,
    is_alias: u8,
    bit_field: u16,
    link_collection: u16,
    link_usage: u16,
    link_usage_page: u16,
    is_range: u8,
    is_string_range: u8,
    is_designator_range: u8,
    is_absolute: u8,
    has_null: u8,
    reserved: u8,
    bit_size: u16,
    report_count: u16,
    reserved2: [u16; 5],
    units_exp: u32,
    units: u32,
    logical_min: i32,
    logical_max: i32,
    physical_min: i32,
    physical_max: i32,
    usage_min: u16,
    usage_max: u16,
    resto: [u16; 6],
}

/// HIDP_BUTTON_CAPS (72 bytes)
#[repr(C)]
#[derive(Clone, Copy)]
struct HidpButtonCaps {
    usage_page: u16,
    report_id: u8,
    is_alias: u8,
    bit_field: u16,
    link_collection: u16,
    link_usage: u16,
    link_usage_page: u16,
    is_range: u8,
    is_string_range: u8,
    is_designator_range: u8,
    is_absolute: u8,
    reserved: [u32; 10],
    usage_min: u16,
    usage_max: u16,
    resto: [u16; 6],
}

#[link(name = "user32")]
extern "system" {
    fn RegisterRawInputDevices(p: *const RawInputDevice, n: u32, cb: u32) -> BOOL;
    fn GetRawInputData(h: isize, cmd: u32, data: *mut c_void, size: *mut u32, header: u32) -> u32;
    fn GetRawInputDeviceInfoW(h: HANDLE, cmd: u32, data: *mut c_void, size: *mut u32) -> u32;
    fn GetRawInputDeviceList(list: *mut RawInputDeviceList, n: *mut u32, cb: u32) -> u32;
}
#[link(name = "hid")]
extern "system" {
    fn HidP_GetCaps(pp: *const c_void, caps: *mut HidpCaps) -> i32;
    fn HidP_GetValueCaps(tipo: i32, caps: *mut HidpValueCaps, len: *mut u16, pp: *const c_void) -> i32;
    fn HidP_GetButtonCaps(tipo: i32, caps: *mut HidpButtonCaps, len: *mut u16, pp: *const c_void) -> i32;
    fn HidP_GetUsageValue(tipo: i32, page: u16, link: u16, usage: u16, val: *mut u32, pp: *const c_void, rep: *const u8, len: u32) -> i32;
    fn HidP_GetUsages(tipo: i32, page: u16, link: u16, list: *mut u16, n: *mut u32, pp: *const c_void, rep: *const u8, len: u32) -> i32;
}
const RID_INPUT: u32 = 0x1000_0003;
const RIDI_PREPARSEDDATA: u32 = 0x2000_0005;
const RIDI_DEVICEINFO: u32 = 0x2000_000b;
const RIM_TYPEHID: u32 = 2;
const RIDEV_REMOVE: u32 = 0x1;
const RIDEV_INPUTSINK: u32 = 0x100;
const HIDP_INPUT: i32 = 0;
const HIDP_OK: i32 = 0x0011_0000;
const HEADER: usize = 24; // RAWINPUTHEADER em 64 bits
const PAG_BOTAO: u16 = 0x09;
const PAG_DIGITALIZADOR: u16 = 0x0D;
const USO_TOUCHPAD: u16 = 0x05;
const USO_TIP: u16 = 0x42;
const USO_CONFIDENCE: u16 = 0x47;
const USO_CONTACT_ID: u16 = 0x51;
const USO_CONTACT_COUNT: u16 = 0x54;

/// um touchpad: os dados pré-analisados do HID e, por dedo (coleção lógica), a faixa do X e do Y
struct Dev {
    pp: Vec<u8>,
    dedos: Vec<(u16, i32, i32, i32, i32)>, // (coleção, x mín, x máx, y mín, y máx), ordenado por coleção
    cc_link: Option<u16>,                  // Contact Count (0x54)
    has_confidence: bool,                  // Confidence (0x47) para rejeição de palma
    button_link: Option<u16>,              // botão físico do touchpad (page 0x09, usage 0x01)
}
#[derive(Default)]
struct InputState {
    wnd: HWND,
    devs: HashMap<isize, Option<Dev>>,
    contatos: HashMap<u32, (f32, f32)>,       // id do contato -> posição (0..1)
    frame_contatos: HashMap<u32, (f32, f32)>, // contatos acumulados do scan atual (quando há Contact Count)
    frame_rem: usize,                         // contatos restantes esperados no scan híbrido atual
    ultimo: u32,                              // GetTickCount do último relatório
    swipe: SwipeDetector,
    down_swipe: SwipeDetector,
    tracker: CentroidTracker,
    horiz_3: HorizTracker,
    horiz_4: HorizTracker,
    mc_swipe_fired: bool,
    pinch: Pinch,
}

thread_local! {
    static INP: RefCell<InputState> = RefCell::new(InputState::default());
}

#[derive(Default)]
struct TrocaState {
    ordem: Vec<String>,
    pos: usize,
    ult_gesto: u32,
}
static TROCA: comum::Global<Option<TrocaState>> = comum::Global::new(None);
fn troca_s() -> &'static mut TrocaState {
    TROCA.get().get_or_insert_with(TrocaState::default)
}

fn ligado() -> bool {
    shell::setting("gesto_tres_dedos", "0") == "1" && !shell::so_dock()
}
fn scrub_ligado() -> bool {
    shell::setting("gestos_trackpad", "0") == "1" && !shell::so_dock()
}
fn dedos_alvo() -> usize {
    if shell::setting("gestos_dedos", "3") == "4" { 4 } else { 3 }
}
pub fn pausar(on: bool) {
    PAUSED.store(on, Ordering::Relaxed);
}

/// há um touchpad de precisão no PC? (sem ele, o ajuste não faz nada nem mexe no registro)
fn tem_touchpad() -> bool {
    unsafe {
        let mut n = 0u32;
        let cb = std::mem::size_of::<RawInputDeviceList>() as u32;
        if GetRawInputDeviceList(std::ptr::null_mut(), &mut n, cb) == u32::MAX || n == 0 {
            return false;
        }
        let mut v = vec![RawInputDeviceList { device: HANDLE::default(), tipo: 0 }; n as usize];
        let got = GetRawInputDeviceList(v.as_mut_ptr(), &mut n, cb);
        if got == u32::MAX {
            return false;
        }
        v.truncate(got as usize);
        v.iter().filter(|d| d.tipo == RIM_TYPEHID).any(|d| {
            // RID_DEVICE_INFO: cbSize, dwType e a parte do HID (vendor, product, versão, página, uso)
            let mut info = [0u32; 8];
            info[0] = 32;
            let mut sz = 32u32;
            if GetRawInputDeviceInfoW(d.device, RIDI_DEVICEINFO, info.as_mut_ptr() as *mut c_void, &mut sz) == u32::MAX {
                return false;
            }
            let pagina = (info[5] & 0xFFFF) as u16;
            let uso = (info[5] >> 16) as u16;
            pagina == PAG_DIGITALIZADOR && uso == USO_TOUCHPAD
        })
    }
}

// ---- o gesto do Windows: guardado e desligado enquanto o nosso vale
const CHAVE_PTP: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\PrecisionTouchPad");
const VALOR_PTP: PCWSTR = w!("ThreeFingerSlideEnabled");
const VALOR_PTP4: PCWSTR = w!("FourFingerSlideEnabled");
fn le_ptp_val(valor: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut sz = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, CHAVE_PTP, valor, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut c_void), Some(&mut sz)) };
    (r == ERROR_SUCCESS).then_some(v)
}
fn grava_ptp_val(valor: PCWSTR, v: Option<u32>) {
    unsafe {
        let r = match v {
            Some(v) => RegSetKeyValueW(HKEY_CURRENT_USER, CHAVE_PTP, valor, REG_DWORD.0, Some(&v as *const u32 as *const c_void), 4),
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, CHAVE_PTP, valor),
        };
        log!("gestos: PTP = {:?} ({})", v, r.0);
    }
}
fn arquivo_antes() -> std::path::PathBuf {
    comum::data_path("gesto-tres-dedos-antes.txt")
}
fn arquivo_antes_4() -> std::path::PathBuf {
    comum::data_path("gesto-quatro-dedos-antes.txt")
}
fn desliga_ptp(valor: PCWSTR, f: std::path::PathBuf, label: &str) {
    if !f.exists() {
        let antes = le_ptp_val(valor).map(|v| v.to_string()).unwrap_or_else(|| "ausente".into());
        if std::fs::write(&f, &antes).is_err() {
            log!("gestos: não deu para guardar {label}; o gesto do Windows fica como está");
            return;
        }
        log!("gestos: {label} do Windows guardado ({antes})");
    }
    if le_ptp_val(valor) != Some(0) {
        grava_ptp_val(valor, Some(0));
    }
}
fn devolve_ptp(valor: PCWSTR, f: std::path::PathBuf, label: &str) {
    let Ok(antes) = std::fs::read_to_string(&f) else { return };
    let antes = antes.trim();
    grava_ptp_val(valor, if antes == "ausente" { None } else { antes.parse().ok() });
    let _ = std::fs::remove_file(&f);
    log!("gestos: {label} do Windows devolvido ({antes})");
}
fn desliga_gesto_do_windows() {
    desliga_ptp(VALOR_PTP, arquivo_antes(), "gesto de três dedos");
}
fn devolve_gesto_do_windows() {
    devolve_ptp(VALOR_PTP, arquivo_antes(), "gesto de três dedos");
}
fn desliga_gesto_4_do_windows() {
    desliga_ptp(VALOR_PTP4, arquivo_antes_4(), "gesto de quatro dedos");
}
fn devolve_gesto_4_do_windows() {
    devolve_ptp(VALOR_PTP4, arquivo_antes_4(), "gesto de quatro dedos");
}

fn ensure_input_thread(need: bool) {
    WANT_ACTIVE.store(need, Ordering::Release);
    let tid = INPUT_TID.load(Ordering::Acquire);
    if need && tid == 0 && INPUT_STARTING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
        std::thread::spawn(|| unsafe {
            shell::thread_de_gancho();
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            INPUT_TID.store(GetCurrentThreadId(), Ordering::Release);
            INPUT_STARTING.store(false, Ordering::Release);
            let hi = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellGestos"), ..Default::default() });
            while WANT_ACTIVE.load(Ordering::Acquire) {
                let wnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("ShellGestos"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, hi, None).unwrap_or_default();
                if wnd.0.is_null() {
                    break;
                }
                let d = RawInputDevice { usage_page: PAG_DIGITALIZADOR, usage: USO_TOUCHPAD, flags: RIDEV_INPUTSINK, target: wnd };
                if !RegisterRawInputDevices(&d, 1, std::mem::size_of::<RawInputDevice>() as u32).as_bool() {
                    log!("gestos: RegisterRawInputDevices falhou");
                    let _ = DestroyWindow(wnd);
                    break;
                }
                INP.with(|cell| {
                    let mut st = cell.borrow_mut();
                    st.wnd = wnd;
                    st.devs.clear();
                    st.contatos.clear();
                    st.frame_contatos.clear();
                    st.frame_rem = 0;
                    st.swipe.reset();
                    st.down_swipe.reset();
                    st.tracker.reset();
                    st.horiz_3.reset();
                    st.horiz_4.reset();
                    st.pinch.reset();
                });
                while WANT_ACTIVE.load(Ordering::Acquire) && GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let rem = RawInputDevice { usage_page: PAG_DIGITALIZADOR, usage: USO_TOUCHPAD, flags: RIDEV_REMOVE, target: HWND::default() };
                let _ = RegisterRawInputDevices(&rem, 1, std::mem::size_of::<RawInputDevice>() as u32);
                let _ = KillTimer(wnd, T_SCRUB_END);
                let _ = DestroyWindow(wnd);
                INP.with(|cell| {
                    *cell.borrow_mut() = InputState::default();
                });
            }
            INPUT_TID.store(0, Ordering::Release);
        });
    } else if !need && tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

/// Returns `(need_3_ptp_suppress, need_4_ptp_suppress, want_input)`.
fn sync_config(quer_3_horiz: bool, quer_scrub: bool, quer_slide: bool, reduce_motion: bool, target: usize) -> (bool, bool, bool) {
    let slide_active = quer_slide && !reduce_motion;
    let need_3 = quer_3_horiz || (quer_scrub && target == 3);
    let need_4 = quer_scrub || slide_active;
    let want = quer_3_horiz || quer_scrub || slide_active;
    (need_3, need_4, want)
}

/// liga/desliga conforme o ajuste (na abertura do Shell e a cada ShellAjustesMudaram); thread da interface
pub fn sync() {
    let quer_3_horiz = ligado();
    let quer_scrub = scrub_ligado();
    let target = dedos_alvo();
    let reduce_motion = anim::reduce_motion();
    let quer_slide = shell::setting("espaco_slide", "0") == "1";
    let ws_anims = anim::workspace_anims();
    let quer_pinca = shell::setting("gestos_pinca", "0") == "1" && !shell::so_dock();
    CFG_PINCH.store(quer_pinca, Ordering::Release);
    CFG_3_HORIZ.store(quer_3_horiz, Ordering::Release);
    CFG_SCRUB.store(quer_scrub, Ordering::Release);
    CFG_TARGET_FINGERS.store(target, Ordering::Release);
    CFG_REDUCE_MOTION.store(reduce_motion, Ordering::Release);
    CFG_SLIDE.store(quer_slide, Ordering::Release);
    CFG_SPACE_ANIMS.store(ws_anims, Ordering::Release);
    let (need_3_ptp_suppress, need_4_ptp_suppress, want_input) =
        sync_config(quer_3_horiz, quer_scrub, quer_slide && ws_anims, reduce_motion, target);
    // A pinça sozinha não desliga os deslizes nativos do Windows.
    let quer = (want_input || quer_pinca) && tem_touchpad();
    if quer {
        if need_3_ptp_suppress {
            desliga_gesto_do_windows();
        } else {
            devolve_gesto_do_windows();
        }
        if need_4_ptp_suppress {
            desliga_gesto_4_do_windows();
        } else {
            devolve_gesto_4_do_windows();
        }
    } else {
        devolve_gesto_do_windows();
        devolve_gesto_4_do_windows();
    }
    ensure_input_thread(quer);
    let was = LAST_ON.swap(quer, Ordering::AcqRel);
    if quer != was {
        if quer {
            log!("gestos: touchpad ligado (thread dedicada, 3-dedos={}, scrub={}, slide-1:1={}, pinca={})", quer_3_horiz, quer_scrub, quer_slide && !reduce_motion, quer_pinca);
        } else {
            log!("gestos: touchpad desligado");
        }
    }
}
/// o Shell vai fechar: o gesto do Windows volta (o Shell sem rodar não pode deixar o touchpad sem gesto nenhum)
pub fn sair() {
    ensure_input_thread(false);
    LAST_ON.store(false, Ordering::Release);
    devolve_gesto_do_windows();
    devolve_gesto_4_do_windows();
}

fn ensure_dev(st: &mut InputState, h: HANDLE) -> bool {
    st.devs
        .entry(h.0 as isize)
        .or_insert_with(|| unsafe {
            let mut sz = 0u32;
            GetRawInputDeviceInfoW(h, RIDI_PREPARSEDDATA, std::ptr::null_mut(), &mut sz);
            if sz == 0 {
                return None;
            }
            let mut pp = vec![0u8; sz as usize];
            if GetRawInputDeviceInfoW(h, RIDI_PREPARSEDDATA, pp.as_mut_ptr() as *mut c_void, &mut sz) == u32::MAX {
                return None;
            }
            let mut caps = HidpCaps::default();
            if HidP_GetCaps(pp.as_ptr() as *const c_void, &mut caps) != HIDP_OK || caps.usage_page != PAG_DIGITALIZADOR || caps.usage != USO_TOUCHPAD {
                return None;
            }
            let mut n = caps.n_in_value;
            let mut vc = vec![std::mem::zeroed::<HidpValueCaps>(); n as usize];
            if n == 0 || HidP_GetValueCaps(HIDP_INPUT, vc.as_mut_ptr(), &mut n, pp.as_ptr() as *const c_void) != HIDP_OK {
                return None;
            }
            vc.truncate(n as usize);
            let tem = |c: &HidpValueCaps, u: u16| c.usage_page == 1 && if c.is_range != 0 { (c.usage_min..=c.usage_max).contains(&u) } else { c.usage_min == u };
            let mut dedos = Vec::new();
            for x in vc.iter().filter(|c| tem(c, 0x30)) {
                if let Some(y) = vc.iter().find(|c| c.link_collection == x.link_collection && tem(c, 0x31)) {
                    if x.logical_max > x.logical_min && y.logical_max > y.logical_min {
                        dedos.push((x.link_collection, x.logical_min, x.logical_max, y.logical_min, y.logical_max));
                    }
                }
            }
            dedos.sort_by_key(|d| d.0);
            let has_v = |c: &HidpValueCaps, page: u16, u: u16| c.usage_page == page && if c.is_range != 0 { (c.usage_min..=c.usage_max).contains(&u) } else { c.usage_min == u };
            let cc_link = vc.iter().find(|c| has_v(c, PAG_DIGITALIZADOR, USO_CONTACT_COUNT)).map(|c| c.link_collection);
            let mut has_confidence = false;
            let mut button_link = None;
            let mut bn = caps.n_in_button;
            if bn > 0 {
                let mut bc = vec![std::mem::zeroed::<HidpButtonCaps>(); bn as usize];
                if HidP_GetButtonCaps(HIDP_INPUT, bc.as_mut_ptr(), &mut bn, pp.as_ptr() as *const c_void) == HIDP_OK {
                    bc.truncate(bn as usize);
                    let has_b = |c: &HidpButtonCaps, page: u16, u: u16| c.usage_page == page && if c.is_range != 0 { (c.usage_min..=c.usage_max).contains(&u) } else { c.usage_min == u };
                    has_confidence = bc.iter().any(|c| has_b(c, PAG_DIGITALIZADOR, USO_CONFIDENCE));
                    button_link = bc.iter().find(|c| has_b(c, PAG_BOTAO, 0x01)).map(|c| c.link_collection);
                }
            }
            log!("gestos: touchpad com {} dedos no relatório (cc={:?}, conf={}, btn={:?})", dedos.len(), cc_link, has_confidence, button_link);
            (!dedos.is_empty()).then_some(Dev { pp, dedos, cc_link, has_confidence, button_link })
        })
        .is_some()
}

/// um relatório do touchpad (na thread dedicada): atualiza os dedos encostados e vê se virou gesto
unsafe fn relatorio(st: &mut InputState, dev_key: isize, rep: &[u8]) {
    if PAUSED.load(Ordering::Relaxed) || jogo::vidro_pausado() {
        st.pinch.reset();
        return;
    }
    let Some(Some(d)) = st.devs.get(&dev_key) else { return };
    let pp = d.pp.as_ptr() as *const c_void;
    let agora = GetTickCount();
    if agora.wrapping_sub(st.ultimo) > 150 {
        st.pinch.reset();
        st.contatos.clear(); // ficou parado (ou um "soltou" se perdeu): começa do zero
        st.frame_contatos.clear();
        st.frame_rem = 0;
        st.swipe.reset();
        st.down_swipe.reset();
        if st.horiz_4.scrubbing {
            let vel = st.horiz_4.vel_x;
            st.horiz_4.reset();
            st.horiz_3.reset();
            st.tracker.reset();
            flush_slide_end(vel);
        } else if st.horiz_3.scrubbing {
            let vel = st.horiz_3.vel_x;
            st.horiz_3.reset();
            st.horiz_4.reset();
            st.tracker.reset();
            flush_slide_end(vel);
        } else if st.tracker.scrubbing {
            let vel = st.tracker.vel_y;
            st.tracker.reset();
            st.horiz_3.reset();
            st.horiz_4.reset();
            flush_scrub_end(vel);
        } else {
            st.tracker.reset();
            st.horiz_3.reset();
            st.horiz_4.reset();
            st.mc_swipe_fired = false;
        }
    }
    st.ultimo = agora;

    if let Some(blink) = d.button_link {
        let mut busos = [0u16; 8];
        let mut bn = busos.len() as u32;
        if HidP_GetUsages(HIDP_INPUT, PAG_BOTAO, blink, busos.as_mut_ptr(), &mut bn, pp, rep.as_ptr(), rep.len() as u32) == HIDP_OK && busos[..bn as usize].contains(&0x01) {
            st.pinch.reset();
            st.contatos.clear();
            st.frame_contatos.clear();
            st.frame_rem = 0;
            st.swipe.reset();
            st.down_swipe.reset();
            if st.horiz_4.scrubbing {
                let vel = st.horiz_4.vel_x;
                st.horiz_4.reset();
                st.horiz_3.reset();
                st.tracker.reset();
                flush_slide_end(vel);
            } else if st.horiz_3.scrubbing {
                let vel = st.horiz_3.vel_x;
                st.horiz_3.reset();
                st.horiz_4.reset();
                st.tracker.reset();
                flush_slide_end(vel);
            } else if st.tracker.scrubbing {
                let vel = st.tracker.vel_y;
                st.tracker.reset();
                st.horiz_3.reset();
                st.horiz_4.reset();
                flush_scrub_end(vel);
            } else {
                st.tracker.reset();
                st.horiz_3.reset();
                st.horiz_4.reset();
                st.mc_swipe_fired = false;
            }
            if !st.wnd.0.is_null() {
                let _ = KillTimer(st.wnd, T_SCRUB_END);
            }
            return;
        }
    }

    let mut used_cc = false;
    if let Some(cc_link) = d.cc_link {
        let mut cc = 0u32;
        if HidP_GetUsageValue(HIDP_INPUT, PAG_DIGITALIZADOR, cc_link, USO_CONTACT_COUNT, &mut cc, pp, rep.as_ptr(), rep.len() as u32) == HIDP_OK {
            used_cc = true;
            if cc > 0 {
                st.frame_contatos.clear();
                st.frame_rem = cc as usize;
            } else if st.frame_rem == 0 {
                st.frame_contatos.clear();
                st.contatos.clear();
            }
            if st.frame_rem > 0 {
                let take = st.frame_rem.min(d.dedos.len());
                for &(link, x0, x1, y0, y1) in &d.dedos[..take] {
                    let mut id = 0u32;
                    if HidP_GetUsageValue(HIDP_INPUT, PAG_DIGITALIZADOR, link, USO_CONTACT_ID, &mut id, pp, rep.as_ptr(), rep.len() as u32) != HIDP_OK {
                        continue;
                    }
                    let mut usos = [0u16; 16];
                    let mut n = usos.len() as u32;
                    let ok = HidP_GetUsages(HIDP_INPUT, PAG_DIGITALIZADOR, link, usos.as_mut_ptr(), &mut n, pp, rep.as_ptr(), rep.len() as u32) == HIDP_OK;
                    let slice = &usos[..n as usize];
                    let tip = ok && slice.contains(&USO_TIP);
                    let conf = !d.has_confidence || (ok && slice.contains(&USO_CONFIDENCE));
                    if !tip || !conf {
                        continue;
                    }
                    let (mut x, mut y) = (0u32, 0u32);
                    HidP_GetUsageValue(HIDP_INPUT, 1, link, 0x30, &mut x, pp, rep.as_ptr(), rep.len() as u32);
                    HidP_GetUsageValue(HIDP_INPUT, 1, link, 0x31, &mut y, pp, rep.as_ptr(), rep.len() as u32);
                    let fx = (x as i32 - x0) as f32 / (x1 - x0) as f32;
                    let fy = (y as i32 - y0) as f32 / (y1 - y0) as f32;
                    st.frame_contatos.insert(id, (fx, fy));
                }
                st.frame_rem -= take;
                if st.frame_rem > 0 {
                    return;
                }
                st.contatos = std::mem::take(&mut st.frame_contatos);
            }
        }
    }

    if !used_cc {
        let mut seen_active = Vec::with_capacity(d.dedos.len());
        for &(link, x0, x1, y0, y1) in &d.dedos {
            let mut id = 0u32;
            if HidP_GetUsageValue(HIDP_INPUT, PAG_DIGITALIZADOR, link, USO_CONTACT_ID, &mut id, pp, rep.as_ptr(), rep.len() as u32) != HIDP_OK {
                continue;
            }
            let mut usos = [0u16; 16];
            let mut n = usos.len() as u32;
            let ok = HidP_GetUsages(HIDP_INPUT, PAG_DIGITALIZADOR, link, usos.as_mut_ptr(), &mut n, pp, rep.as_ptr(), rep.len() as u32) == HIDP_OK;
            let slice = &usos[..n as usize];
            let tip = ok && slice.contains(&USO_TIP);
            let conf = !d.has_confidence || (ok && slice.contains(&USO_CONFIDENCE));
            if !tip || !conf {
                if !seen_active.contains(&id) {
                    st.contatos.remove(&id);
                }
                continue;
            }
            seen_active.push(id);
            let (mut x, mut y) = (0u32, 0u32);
            HidP_GetUsageValue(HIDP_INPUT, 1, link, 0x30, &mut x, pp, rep.as_ptr(), rep.len() as u32);
            HidP_GetUsageValue(HIDP_INPUT, 1, link, 0x31, &mut y, pp, rep.as_ptr(), rep.len() as u32);
            let fx = (x as i32 - x0) as f32 / (x1 - x0) as f32;
            let fy = (y as i32 - y0) as f32 / (y1 - y0) as f32;
            st.contatos.insert(id, (fx, fy));
        }
    }

    let n = st.contatos.len();
    if n < 4 {
        st.mc_swipe_fired = false;
    }
    let quer_3_horiz = CFG_3_HORIZ.load(Ordering::Acquire);
    let quer_scrub = CFG_SCRUB.load(Ordering::Acquire);
    let reduce_motion = CFG_REDUCE_MOTION.load(Ordering::Acquire);
    // Opt-in (espaco_slide): 1:1 Space/App slide. Off keeps the old instant swipe.
    let slide_on = !reduce_motion && CFG_SLIDE.load(Ordering::Acquire);
    let space_slide_on = slide_on && CFG_SPACE_ANIMS.load(Ordering::Acquire);
    let now_ms = anim::now();
    let (sx, sy) = st.contatos.values().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let c = if n > 0 { (sx / n as f32, sy / n as f32) } else { (0.0, 0.0) };
    let mc_open = missioncontrol::is_open();

    // Com o slide 1:1 ou a visão geral ativa, nem todo detector recebe o
    // quadro de soltura. Não deixe o Exposé bloquear a próxima pinça.
    if n == 0 {
        st.swipe.reset();
        st.down_swipe.reset();
    }

    // Antes do primeiro deslocamento do centro, dê à pinça a chance de
    // reservar o gesto. Nunca interrompa uma animação que já está em curso.
    if CFG_PINCH.load(Ordering::Acquire) && !mc_open
        && !st.horiz_4.scrubbing && !st.horiz_3.scrubbing && !st.tracker.scrubbing
        && !st.down_swipe.vert_done && !st.swipe.horiz_fired && !st.swipe.vert_done
    {
        let motion = st.pinch.update(&st.contatos);
        if motion != Motion::Pass {
            st.horiz_4.reset();
            st.horiz_3.reset();
            st.tracker.reset();
            st.swipe.reset();
            st.down_swipe.reset();
            if !st.wnd.0.is_null() {
                let _ = KillTimer(st.wnd, T_SCRUB_END);
            }
            if motion != Motion::Hold {
                shell::na_interface(Box::new(move || pinch_action(motion)));
            }
            return;
        }
    } else {
        st.pinch.reset();
    }

    // Priority 1: Active 4-finger Spaces 1:1 horizontal slide
    if st.horiz_4.scrubbing {
        let (_, dx, ended) = st.horiz_4.update(n, c.0, c.1, 4, now_ms);
        if n == 4 && !st.wnd.0.is_null() {
            let _ = SetTimer(st.wnd, T_SCRUB_END, 220, None);
        }
        if dx.abs() > 1e-5 {
            queue_slide_dx(dx);
        }
        if ended {
            if !st.wnd.0.is_null() {
                let _ = KillTimer(st.wnd, T_SCRUB_END);
            }
            let vel = st.horiz_4.vel_x;
            st.horiz_4.reset();
            st.horiz_3.reset();
            st.tracker.reset();
            st.swipe.reset();
            st.down_swipe.reset();
            flush_slide_end(vel);
        }
        return;
    }

    // Priority 2: Active 3-finger Apps 1:1 horizontal slide
    if st.horiz_3.scrubbing {
        let (_, dx, ended) = st.horiz_3.update(n, c.0, c.1, 3, now_ms);
        if n == 3 && !st.wnd.0.is_null() {
            let _ = SetTimer(st.wnd, T_SCRUB_END, 220, None);
        }
        if dx.abs() > 1e-5 {
            queue_slide_dx(dx);
        }
        if ended {
            if !st.wnd.0.is_null() {
                let _ = KillTimer(st.wnd, T_SCRUB_END);
            }
            let vel = st.horiz_3.vel_x;
            st.horiz_3.reset();
            st.horiz_4.reset();
            st.tracker.reset();
            st.swipe.reset();
            st.down_swipe.reset();
            flush_slide_end(vel);
        }
        return;
    }

    // Priority 3: Active Mission Control 1:1 vertical scrub
    if st.tracker.scrubbing {
        let target_fingers = CFG_TARGET_FINGERS.load(Ordering::Acquire);
        let (_, dy, ended) = st.tracker.update_dir(n, c.1, target_fingers, mc_open, now_ms);
        if n == target_fingers && !st.wnd.0.is_null() {
            let _ = SetTimer(st.wnd, T_SCRUB_END, 220, None);
        }
        if dy.abs() > 1e-5 {
            queue_scrub_dy(dy);
        }
        if ended {
            if !st.wnd.0.is_null() {
                let _ = KillTimer(st.wnd, T_SCRUB_END);
            }
            let vel = st.tracker.vel_y;
            st.tracker.reset();
            st.swipe.reset();
            st.down_swipe.reset();
            flush_scrub_end(vel);
        }
        return;
    }

    // Idle arbitration: 4-finger Spaces 1:1 horizontal slide (or live Mission Control switch when open)
    if space_slide_on {
        if !mc_open {
            let (start4, dx4, ended4) = st.horiz_4.update(n, c.0, c.1, 4, now_ms);
            if start4 {
                st.horiz_3.reset();
                st.tracker.reset();
                st.swipe.reset();
                st.down_swipe.reset();
                if !st.wnd.0.is_null() {
                    let _ = SetTimer(st.wnd, T_SCRUB_END, 220, None);
                }
                flush_slide_begin_and_dx(espaco_slide::SlideMode::Spaces, dx4);
                return;
            }
            if ended4 {
                st.horiz_4.reset();
            }
        } else if !st.mc_swipe_fired {
            let (start4, dx4, ended4) = st.horiz_4.update(n, c.0, c.1, 4, now_ms);
            if n == 4 && !st.wnd.0.is_null() {
                let _ = SetTimer(st.wnd, T_SCRUB_END, 220, None);
            }
            if start4 && dx4.abs() > 1e-4 {
                let dir = if dx4 < 0.0 { 1 } else { -1 };
                st.mc_swipe_fired = true;
                st.horiz_4.reset();
                st.horiz_3.reset();
                st.tracker.reset();
                st.swipe.reset();
                st.down_swipe.reset();
                shell::na_interface(Box::new(move || missioncontrol::switch_desk_delta(dir)));
                return;
            }
            if ended4 {
                st.horiz_4.reset();
            }
        }
    }

    // Idle arbitration: 3-finger Apps 1:1 horizontal slide (or instant SwipeDetector when the slide is off)
    if quer_3_horiz && !mc_open {
        if slide_on {
            let (start3, dx3, ended3) = st.horiz_3.update(n, c.0, c.1, 3, now_ms);
            if start3 {
                st.horiz_4.reset();
                st.tracker.reset();
                st.swipe.reset();
                st.down_swipe.reset();
                if !st.wnd.0.is_null() {
                    let _ = SetTimer(st.wnd, T_SCRUB_END, 220, None);
                }
                flush_slide_begin_and_dx(espaco_slide::SlideMode::Apps, dx3);
                return;
            }
            if ended3 {
                st.horiz_3.reset();
            }
        } else if quer_scrub {
            if let SwipeAction::Horiz(dir) = st.swipe.feed(n, c, false, now_ms) {
                st.tracker.reset();
                st.down_swipe.reset();
                if !st.wnd.0.is_null() {
                    let _ = KillTimer(st.wnd, T_SCRUB_END);
                }
                shell::na_interface(Box::new(move || troca(dir)));
                return;
            }
        }
    }

    let horiz_dom = if !slide_on {
        quer_3_horiz && n == 3 && !st.tracker.scrubbing && !mc_open && st.swipe.horiz_dominant(c)
    } else {
        !mc_open && ((n == 3 && quer_3_horiz && (st.horiz_3.is_horiz_leaning(c.0, c.1) || st.swipe.horiz_dominant(c))) || (n == 4 && space_slide_on && st.horiz_4.is_horiz_leaning(c.0, c.1)))
    };

    if quer_scrub {
        let target_fingers = CFG_TARGET_FINGERS.load(Ordering::Acquire);

        if !mc_open && !horiz_dom && !st.swipe.horiz_fired {
            if st.down_swipe.feed_down(n, target_fingers, c, now_ms) {
                st.tracker.reset();
                st.horiz_3.reset();
                st.horiz_4.reset();
                st.swipe.vert_done = true;
                if !st.wnd.0.is_null() {
                    let _ = KillTimer(st.wnd, T_SCRUB_END);
                }
                let baixo = shell::setting("gestos_baixo", "janelas");
                match baixo.as_str() {
                    "janelas" => shell::na_interface(Box::new(|| missioncontrol::toggle_front_app())),
                    "mesa" => shell::na_interface(Box::new(|| mesa::win_key('D' as u16))),
                    _ => {}
                }
                return;
            }
        }

        if !horiz_dom && !st.swipe.horiz_fired && !st.down_swipe.vert_done {
            let (start_scrub, dy, ended) = st.tracker.update_dir(n, c.1, target_fingers, mc_open, now_ms);
            if n == target_fingers && !st.wnd.0.is_null() {
                let _ = SetTimer(st.wnd, T_SCRUB_END, 220, None);
            }
            if start_scrub {
                st.down_swipe.reset();
                st.horiz_3.reset();
                st.horiz_4.reset();
                flush_scrub_begin_and_dy(dy);
            } else if ended {
                if !st.wnd.0.is_null() {
                    let _ = KillTimer(st.wnd, T_SCRUB_END);
                }
                st.tracker.reset();
                st.swipe.reset();
                st.down_swipe.reset();
            }
        }
        return;
    }

    if !quer_3_horiz {
        return;
    }
    if n == 3 && !st.wnd.0.is_null() {
        let _ = SetTimer(st.wnd, T_SCRUB_END, 220, None);
    } else if n == 0 && !st.wnd.0.is_null() {
        let _ = KillTimer(st.wnd, T_SCRUB_END);
    }
    if slide_on {
        if let SwipeAction::Vert(cima) = st.swipe.feed(n, c, true, now_ms) {
            shell::na_interface(Box::new(move || vertical(cima)));
        }
    } else {
        match st.swipe.feed(n, c, true, now_ms) {
            SwipeAction::Horiz(dir) if !mc_open => shell::na_interface(Box::new(move || troca(dir))),
            SwipeAction::Vert(cima) => shell::na_interface(Box::new(move || vertical(cima))),
            _ => {}
        }
    }
}

// Só a thread da interface pode consultar as janelas e executar estas ações.
fn pinch_action(motion: Motion) {
    if !CFG_PINCH.load(Ordering::Acquire) || PAUSED.load(Ordering::Relaxed) || jogo::vidro_pausado()
        || missioncontrol::is_open() || espaco_slide::is_active() {
        return;
    }
    let classic = launchpad::is_open();
    let apps = launchpad::usa_spotlight() && crate::spotlight::apps_open();
    match motion.action(classic || apps, mesa::desktop_shown()) {
        Some(Action::RestoreWindows) => {
            log!("gestos: pinça -> restaurar janelas");
            mesa::show_desktop_toggle();
        }
        Some(Action::OpenLaunchpad) => {
            if !launchpad::usa_spotlight() && crate::spotlight::is_open() {
                crate::spotlight::toggle();
            }
            log!("gestos: pinça -> Launchpad");
            launchpad::toggle();
        }
        Some(Action::CloseLaunchpad) => {
            log!("gestos: abrir quatro dedos -> fechar Launchpad");
            if classic {
                launchpad::toggle();
            } else {
                crate::spotlight::toggle();
            }
        }
        Some(Action::ShowDesktop) => {
            if crate::spotlight::is_open() {
                crate::spotlight::toggle();
            }
            log!("gestos: abrir quatro dedos -> mesa");
            mesa::show_desktop_toggle();
        }
        None => {}
    }
}

/// os apps com janela na ordem de uso (a mesma regra do seletor: os visíveis por Z-order, depois os minimizados)
pub(crate) fn ordem_de_uso() -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    if apps::list().is_empty() {
        apps::refresh();
    }
    unsafe {
        let me = comum::windows::Win32::System::Threading::GetCurrentProcessId();
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && pid != me {
                if let Some(a) = apps::of_window(h) {
                    if !a.wins.is_empty() && !v.contains(&a.id) {
                        v.push(a.id.clone());
                    }
                }
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    for a in apps::list().iter().filter(|a| !a.wins.is_empty()) {
        if !v.contains(&a.id) {
            v.push(a.id.clone());
        }
    }
    v
}
pub fn should_reset_sequence(elapsed_ms: u32, empty: bool, fg_matches: bool) -> bool {
    elapsed_ms > 3000 || empty || (elapsed_ms > 350 && !fg_matches)
}

pub(crate) fn activate_app_by_id(id: &str) {
    if let Some(a) = apps::find_by_id(id) {
        log!("gestos: três dedos -> {}", a.name);
        if launchpad::is_open() {
            launchpad::toggle();
        }
        shell::libera_frente();
        apps::activate(a);
    }
}

/// dir 1 = o próximo da lista (mais antigo), -1 = volta (com wrap-around nas pontas)
fn troca(dir: i32) {
    let st = troca_s();
    let agora = unsafe { GetTickCount() };
    let fg = unsafe { GetForegroundWindow() };
    let root = if fg.0.is_null() { HWND::default() } else { unsafe { GetAncestor(fg, GA_ROOTOWNER) } };
    let frente = apps::of_window(root).or_else(|| apps::of_window(fg)).map(|a| a.id.clone());
    // sequência nova: passou tempo, ou o usuário trocou de app por outro caminho no meio (com 350 ms de folga pro async)
    let elapsed = agora.wrapping_sub(st.ult_gesto);
    let nova = should_reset_sequence(elapsed, st.ordem.is_empty(), frente.as_ref() == st.ordem.get(st.pos));
    if nova {
        st.ordem = ordem_de_uso();
        st.pos = frente.as_ref().and_then(|f| st.ordem.iter().position(|x| x == f)).unwrap_or(0);
        if frente.is_none() && !st.ordem.is_empty() {
            st.pos = usize::MAX;
        }
    }
    st.ult_gesto = agora;
    let Some(alvo) = wrap_step(st.pos, dir, st.ordem.len()) else {
        log!("gestos: três dedos {} sem app para trocar", if dir > 0 { "esquerda" } else { "direita" });
        return;
    };
    st.pos = alvo;
    let id = st.ordem[st.pos].clone();
    if let Some(a) = apps::find_by_id(&id) {
        log!("gestos: três dedos -> {}", a.name);
        if launchpad::is_open() {
            launchpad::toggle();
        }
        shell::libera_frente();
        apps::activate(a);
    }
}
fn vertical(cima: bool) {
    if cima {
        log!("gestos: três dedos para cima -> Mission Control");
        missioncontrol::toggle();
        return;
    }
    unsafe {
        let fg = GetForegroundWindow();
        let root = if fg.0.is_null() { HWND::default() } else { GetAncestor(fg, GA_ROOTOWNER) };
        apps::refresh();
        if !root.0.is_null() && !apps::is_shell_window(root) {
            if let Some(a) = apps::of_window(root) {
                let (id, nome) = (apps::expose_id_of(&a.id, &a.exe), a.name.clone());
                log!("gestos: três dedos para baixo -> Exposé de {nome}");
                missioncontrol::toggle_app(&id, &nome);
            }
        }
    }
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_INPUT {
        let mut sz = 0u32;
        GetRawInputData(l.0, RID_INPUT, std::ptr::null_mut(), &mut sz, HEADER as u32);
        if sz as usize > HEADER + 8 && sz < 1 << 16 {
            let mut buf = vec![0u8; sz as usize];
            if GetRawInputData(l.0, RID_INPUT, buf.as_mut_ptr() as *mut c_void, &mut sz, HEADER as u32) != u32::MAX {
                let tipo = u32::from_ne_bytes(buf[0..4].try_into().unwrap());
                let dev = HANDLE(isize::from_ne_bytes(buf[8..16].try_into().unwrap()) as *mut c_void);
                if tipo == RIM_TYPEHID {
                    INP.with(|cell| {
                        let mut st = cell.borrow_mut();
                        if ensure_dev(&mut st, dev) {
                            // RAWHID: tamanho de cada relatório, quantos, e os relatórios em seguida
                            let cada = u32::from_ne_bytes(buf[HEADER..HEADER + 4].try_into().unwrap()) as usize;
                            let quantos = u32::from_ne_bytes(buf[HEADER + 4..HEADER + 8].try_into().unwrap()) as usize;
                            let dados = &buf[HEADER + 8..];
                            if cada > 0 {
                                for i in 0..quantos {
                                    if let Some(rep) = dados.get(i * cada..(i + 1) * cada) {
                                        relatorio(&mut st, dev.0 as isize, rep);
                                    }
                                }
                            }
                        }
                    });
                }
            }
        }
        return DefWindowProcW(h, m, w_, l); // o WM_INPUT precisa do DefWindowProc para o sistema limpar
    }
    if m == WM_TIMER && w_.0 == T_SCRUB_END {
        let _ = KillTimer(h, T_SCRUB_END);
        INP.with(|cell| {
            let mut st = cell.borrow_mut();
            st.contatos.clear();
            st.frame_contatos.clear();
            st.frame_rem = 0;
            st.swipe.reset();
            st.down_swipe.reset();
            if st.horiz_4.scrubbing {
                let vel = st.horiz_4.vel_x;
                st.horiz_4.reset();
                st.horiz_3.reset();
                st.tracker.reset();
                flush_slide_end(vel);
            } else if st.horiz_3.scrubbing {
                let vel = st.horiz_3.vel_x;
                st.horiz_3.reset();
                st.horiz_4.reset();
                st.tracker.reset();
                flush_slide_end(vel);
            } else if st.tracker.scrubbing {
                let vel = st.tracker.vel_y;
                st.tracker.reset();
                st.horiz_3.reset();
                st.horiz_4.reset();
                flush_scrub_end(vel);
            } else {
                st.tracker.reset();
                st.horiz_3.reset();
                st.horiz_4.reset();
                st.mc_swipe_fired = false;
            }
        });
        return LRESULT(0);
    }
    if m == WM_INPUT_DEVICE_CHANGE {
        INP.with(|cell| {
            let mut st = cell.borrow_mut();
            st.devs.clear();
            st.pinch.reset();
        });
    }
    DefWindowProcW(h, m, w_, l)
}

#[cfg(test)]
mod gestos_tests {
    use super::*;

    #[test]
    fn rubber_band_monotonic_and_bounded() {
        assert_eq!(missioncontrol::rubber_band(-0.2), 0.0);
        assert!((missioncontrol::rubber_band(0.6) - 0.6).abs() < 1e-6);
        let a = missioncontrol::rubber_band(1.2);
        let b = missioncontrol::rubber_band(1.8);
        assert!(a > 1.0 && b > a && b < 1.15);
    }

    #[test]
    fn settle_decision_combines_position_and_velocity() {
        assert!(missioncontrol::settle_should_open(0.6, 0.0));
        assert!(!missioncontrol::settle_should_open(0.2, 0.0));
        assert!(missioncontrol::settle_should_open(0.3, 1.5));
        assert!(!missioncontrol::settle_should_open(0.6, -2.0));
    }

    #[test]
    fn centroid_tracker_computes_vertical_delta_and_velocity() {
        let mut tr = CentroidTracker::default();
        assert_eq!(tr.update(3, 0.60, 3, 100.0), (false, 0.0, false));
        let (start, dy, ended) = tr.update(3, 0.55, 3, 120.0);
        assert!(start);
        assert!(dy > 0.1);
        assert!(!ended);
        assert!(tr.vel_y > 0.0);
        let (_, _, ended2) = tr.update(0, 0.0, 3, 140.0);
        assert!(ended2);
    }

    #[test]
    fn expose_does_not_consume_a_fast_upward_swipe() {
        let mut swipe = SwipeDetector::default();
        for n in [3, 4] {
            assert!(!swipe.feed_down(n, n, (0.50, 0.50), 100.0));
            assert!(!swipe.feed_down(n, n, (0.50, 0.46), 108.0));
            assert!(!swipe.vert_done);
            assert!(!swipe.feed_down(0, n, (0.0, 0.0), 116.0));
            assert!(!swipe.feed_down(n, n, (0.50, 0.50), 124.0));
            assert!(swipe.feed_down(n, n, (0.50, 0.54), 132.0));
            assert!(!swipe.feed_down(n, n, (0.50, 0.62), 140.0));
            assert!(!swipe.feed_down(0, n, (0.0, 0.0), 148.0));
            assert!(!swipe.vert_done);
        }
    }

    #[test]
    fn swipe_detector_fast_flick_and_lower_threshold() {
        let mut sw = SwipeDetector::default();
        assert_eq!(sw.feed(3, (0.50, 0.50), true, 100.0), SwipeAction::None);
        // Tiny 0.02 jitter should not trigger
        assert_eq!(sw.feed(3, (0.48, 0.50), true, 140.0), SwipeAction::None);
        // Reset and do a fast 0.04 flick left
        sw.reset();
        assert_eq!(sw.feed(3, (0.50, 0.50), true, 200.0), SwipeAction::None);
        assert_eq!(sw.feed(3, (0.46, 0.50), true, 210.0), SwipeAction::Horiz(1));
        // Slow 0.08 swipe right with slight 1.25x diagonal
        sw.reset();
        assert_eq!(sw.feed(3, (0.50, 0.50), true, 300.0), SwipeAction::None);
        assert_eq!(sw.feed(3, (0.58, 0.56), true, 600.0), SwipeAction::Horiz(-1));
    }

    #[test]
    fn swipe_detector_tolerates_brief_contact_flicker() {
        let mut sw = SwipeDetector::default();
        assert_eq!(sw.feed(3, (0.50, 0.50), true, 100.0), SwipeAction::None);
        assert_eq!(sw.feed(3, (0.47, 0.50), true, 200.0), SwipeAction::None);
        // Brief 2-finger drop for 20ms (< 45ms grace) keeps ini
        assert_eq!(sw.feed(2, (0.47, 0.50), true, 210.0), SwipeAction::None);
        assert_eq!(sw.feed(2, (0.47, 0.50), true, 220.0), SwipeAction::None);
        assert_eq!(sw.feed(3, (0.42, 0.50), true, 230.0), SwipeAction::Horiz(1));

        // Longer >50ms drop resets ini
        sw.reset();
        assert_eq!(sw.feed(3, (0.50, 0.50), true, 200.0), SwipeAction::None);
        assert_eq!(sw.feed(2, (0.45, 0.50), true, 210.0), SwipeAction::None);
        assert_eq!(sw.feed(2, (0.45, 0.50), true, 265.0), SwipeAction::None);
        assert!(sw.ini.is_none());
    }

    #[test]
    fn swipe_detector_continuous_multi_step_and_reset() {
        let mut sw = SwipeDetector::default();
        assert_eq!(sw.feed(3, (0.80, 0.50), true, 100.0), SwipeAction::None);
        assert_eq!(sw.feed(3, (0.72, 0.50), true, 200.0), SwipeAction::Horiz(1));
        // Inside 140ms cooldown should not double-fire
        assert_eq!(sw.feed(3, (0.60, 0.50), true, 280.0), SwipeAction::None);
        // After 140ms cooldown and >= 0.09 step, fires again without lifting
        assert_eq!(sw.feed(3, (0.50, 0.50), true, 360.0), SwipeAction::Horiz(1));
        // Clean reset on n == 0
        assert_eq!(sw.feed(0, (0.0, 0.0), true, 400.0), SwipeAction::None);
        assert!(sw.ini.is_none());
        assert!(!sw.horiz_fired);
    }

    #[test]
    fn centroid_tracker_flicker_grace_and_peel_off_filter() {
        let mut tr = CentroidTracker::default();
        assert_eq!(tr.update(3, 0.60, 3, 100.0), (false, 0.0, false));
        let (start, _, ended) = tr.update(3, 0.55, 3, 120.0);
        assert!(start);
        assert!(!ended);
        assert!(tr.vel_y > 0.0);
        // Tiny negative peel-off tick preserves positive vel_y
        let (_, _, ended_peel) = tr.update(3, 0.553, 3, 130.0);
        assert!(!ended_peel);
        assert!(tr.vel_y > 0.0);
        // Brief 2-finger drop within 20ms does NOT end scrub
        let (_, _, ended_flicker) = tr.update(2, 0.55, 3, 140.0);
        assert!(!ended_flicker);
        // Back to 3 fingers resumes
        let (_, _, ended_resume) = tr.update(3, 0.52, 3, 155.0);
        assert!(!ended_resume);
        // Sustained >50ms drop at 2 fingers ends scrub
        let (_, _, ended_hold) = tr.update(2, 0.52, 3, 165.0);
        assert!(!ended_hold);
        let (_, _, ended_timeout) = tr.update(2, 0.52, 3, 220.0);
        assert!(ended_timeout);
    }

    #[test]
    fn wrap_step_wraps_bidirectionally() {
        assert_eq!(wrap_step(0, -1, 3), Some(2));
        assert_eq!(wrap_step(2, 1, 3), Some(0));
        assert_eq!(wrap_step(0, 1, 1), None);
        assert_eq!(wrap_step(usize::MAX, -1, 3), Some(2));
        assert_eq!(wrap_step(usize::MAX, 1, 3), Some(0));
    }

    #[test]
    fn hidp_button_caps_size_is_72_bytes() {
        assert_eq!(std::mem::size_of::<HidpButtonCaps>(), 72);
    }

    #[test]
    fn centroid_tracker_blocks_downward_start_when_mc_closed() {
        let mut tr = CentroidTracker::default();
        assert_eq!(tr.update_dir(3, 0.50, 3, false, 100.0), (false, 0.0, false));
        // Small 0.025 downward wobble should NOT trigger scrub when MC is closed
        assert_eq!(tr.update_dir(3, 0.525, 3, false, 120.0), (false, 0.0, false));
        // Upward 0.025 SHOULD trigger scrub even when MC is closed
        let mut tr_up = CentroidTracker::default();
        assert_eq!(tr_up.update_dir(3, 0.50, 3, false, 100.0), (false, 0.0, false));
        assert!(tr_up.update_dir(3, 0.475, 3, false, 120.0).0);
        // When MC is open (allow_down_start = true), downward 0.025 SHOULD trigger scrub
        let mut tr_mc = CentroidTracker::default();
        assert_eq!(tr_mc.update_dir(3, 0.50, 3, true, 100.0), (false, 0.0, false));
        assert!(tr_mc.update_dir(3, 0.525, 3, true, 120.0).0);
    }

    #[test]
    fn should_reset_sequence_respects_async_activation_grace() {
        assert!(!should_reset_sequence(150, false, false));
        assert!(should_reset_sequence(400, false, false));
        assert!(should_reset_sequence(3500, false, true));
        assert!(should_reset_sequence(50, true, true));
    }

    #[test]
    fn horiz_tracker_locks_axis_tolerates_flicker_and_filters_peel_off() {
        let mut ht = HorizTracker::default();
        assert_eq!(ht.update(4, 0.50, 0.50, 4, 100.0), (false, 0.0, false));
        // Vertical move should not start horizontal slide
        assert_eq!(ht.update(4, 0.50, 0.53, 4, 115.0), (false, 0.0, false));
        ht.reset();
        assert_eq!(ht.update(4, 0.50, 0.50, 4, 200.0), (false, 0.0, false));
        let (start, dx, ended) = ht.update(4, 0.47, 0.50, 4, 215.0);
        assert!(start);
        assert!(dx < -0.04);
        assert!(!ended);
        assert!(ht.vel_x < 0.0);
        // Tiny positive peel-off tick preserves negative vel_x
        let (_, _, ended_peel) = ht.update(4, 0.473, 0.50, 4, 225.0);
        assert!(!ended_peel);
        assert!(ht.vel_x < 0.0);
        // Brief 3-finger flicker (<45ms) does not end slide
        assert_eq!(ht.update(3, 0.47, 0.50, 4, 235.0), (false, 0.0, false));
        assert!(!ht.update(4, 0.44, 0.50, 4, 245.0).2);
        // Lifting all fingers ends slide
        assert!(ht.update(0, 0.0, 0.0, 4, 260.0).2);
    }

    #[test]
    fn sync_config_leaves_4_finger_native_when_slide_off_and_enables_standalone_slide() {
        assert_eq!(sync_config(true, false, false, false, 3), (true, false, true));
        assert_eq!(sync_config(false, false, true, false, 3), (false, true, true));
        assert_eq!(sync_config(false, false, true, true, 3), (false, false, false));
        assert_eq!(sync_config(false, true, false, false, 4), (false, true, true));
        assert_eq!(sync_config(false, false, false, false, 3), (false, false, false));
    }

    #[test]
    fn swipe_detector_allows_vertical_when_slide_off() {
        let mut sd = SwipeDetector::default();
        assert_eq!(sd.feed(3, (0.50, 0.50), true, 100.0), SwipeAction::None);
        assert_eq!(sd.feed(3, (0.50, 0.35), true, 130.0), SwipeAction::Vert(true));
        sd.reset();
        assert_eq!(sd.feed(3, (0.50, 0.50), true, 200.0), SwipeAction::None);
        assert_eq!(sd.feed(3, (0.50, 0.65), true, 230.0), SwipeAction::Vert(false));
    }
}
