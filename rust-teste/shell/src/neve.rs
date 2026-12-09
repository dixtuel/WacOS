//! Neve (ajuste `neve`, desligado por padrão): flocos caindo pela faixa da barra de menus e sumindo logo abaixo dela,
//! e um monte de neve deitado na borda de cima do Dock, que o ponteiro empurra como um limpa-neve.
//!
//! - os flocos ficam numa janela em camadas só deles (por cima da barra, transparente para cliques, sem foco), numa
//!   thread própria: a barra de menus não é redesenhada por causa deles. 15 quadros por segundo numa faixa da altura da
//!   barra + 16 pt, um floco a cada ~45 pt de largura, desenhados à mão num bitmap (sem GPU);
//! - parado de verdade (janela escondida, só um relógio de 1 s conferindo) com o ajuste desligado, um jogo aberto, um
//!   app em tela cheia ou "Reduzir movimento";
//! - o monte do Dock só muda quando o ponteiro passa por ele: a neve empurrada vira um barranco à frente do ponteiro e,
//!   passando da ponta do Dock, cai dela em flocos. O desenho que o ponteiro deixa fica; por cima dele volta a nevar
//!   devagar e por igual (um relógio do Dock que se desliga quando não há mais vão).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::shell;

/// pt: a fita abaixo da barra onde os flocos somem
const FADE: f32 = 16.0;
/// ~15 quadros por segundo: os flocos andam menos de 1 pt por quadro, mais não muda nada
const QUADRO_MS: u32 = 66;
const T_QUADRO: usize = 1;
const T_ESTADO: usize = 2;

static JANELA: AtomicIsize = AtomicIsize::new(0);
static VIVA: AtomicBool = AtomicBool::new(false);

/// o ajuste `neve`: "0" desligada, "1" na barra de menus e no Dock, "barra" só na barra, "dock" só no Dock
fn ajuste() -> String {
    shell::setting("neve", "0")
}
/// a neve do Dock está ligada
pub fn ligada() -> bool {
    matches!(ajuste().as_str(), "1" | "dock")
}
/// os flocos da barra de menus estão ligados e nada pede para parar
fn pode_cair() -> bool {
    matches!(ajuste().as_str(), "1" | "barra") && !crate::jogo::ativo() && !crate::principal::tela_cheia() && shell::setting("reduzir_movimento", "0") != "1"
}

/// sobe a thread dos flocos (uma vez); ela mesma confere o ajuste a cada segundo
pub fn start() {
    if VIVA.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| unsafe { thread_flocos() });
}

/// xorshift64*: basta para neve
fn aleatorio(s: &mut u64) -> f32 {
    *s ^= *s >> 12;
    *s ^= *s << 25;
    *s ^= *s >> 27;
    (s.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
}

struct Floco {
    x: f32,
    y: f32,
    r: f32,
    vel: f32,
    balanco: f32,
    fase: f32,
    alfa: f32,
}
struct Faixa {
    w: i32,
    h: i32,
    k: f32,
    bar: f32,
    x0: i32,
    y0: i32,
    flocos: Vec<Floco>,
    dc: HDC,
    dib: HBITMAP,
    bits: *mut u32,
    antes: Instant,
    nasceu: Instant,
    semente: u64,
}
impl Faixa {
    fn novo_floco(&mut self, em_qualquer_lugar: bool) -> Floco {
        let s = &mut self.semente;
        let larg = self.w as f32 / self.k;
        let r = 0.9 + aleatorio(s) * 1.5;
        Floco {
            x: aleatorio(s) * larg,
            y: if em_qualquer_lugar { aleatorio(s) * (self.bar + FADE) } else { -r - aleatorio(s) * 10.0 },
            r,
            // os flocos maiores estão mais perto, então caem um pouco mais rápido
            vel: 5.0 + r * 4.0 + aleatorio(s) * 4.0,
            balanco: 2.0 + aleatorio(s) * 5.0,
            fase: aleatorio(s) * std::f32::consts::TAU,
            alfa: 0.55 + aleatorio(s) * 0.4,
        }
    }
    /// mede a faixa no monitor principal (barra de menus + a fita), refaz o bitmap e os flocos
    unsafe fn medir(&mut self, h: HWND) {
        let hm = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(hm, &mut mi);
        self.k = crate::ui::scale_mon(hm);
        self.bar = crate::menubar::bar_pt();
        let (w, hh) = (mi.rcMonitor.right - mi.rcMonitor.left, ((self.bar + FADE) * self.k).ceil() as i32);
        if w == self.w && hh == self.h && !self.dib.is_invalid() {
            return;
        }
        (self.w, self.h, self.x0, self.y0) = (w, hh, mi.rcMonitor.left, mi.rcMonitor.top);
        if !self.dib.is_invalid() {
            let _ = DeleteObject(self.dib);
        }
        if self.dc.is_invalid() {
            self.dc = CreateCompatibleDC(None);
        }
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -hh, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { return };
        SelectObject(self.dc, dib);
        (self.dib, self.bits) = (dib, bits as *mut u32);
        let n = ((w as f32 / self.k) / 45.0).round() as usize;
        self.flocos.clear();
        for _ in 0..n {
            let f = self.novo_floco(true);
            self.flocos.push(f);
        }
        let _ = SetWindowPos(h, HWND_TOPMOST, self.x0, self.y0, w, hh, SWP_NOACTIVATE);
    }
    /// anda e desenha um quadro e manda à janela
    unsafe fn quadro(&mut self, h: HWND) {
        if self.bits.is_null() {
            return;
        }
        let dt = self.antes.elapsed().as_secs_f32().min(0.2);
        self.antes = Instant::now();
        let t = self.nasceu.elapsed().as_secs_f32();
        let fundo = self.bar + FADE;
        for i in 0..self.flocos.len() {
            let f = &mut self.flocos[i];
            f.y += f.vel * dt;
            if f.y - f.r > fundo {
                self.flocos[i] = self.novo_floco(false);
            }
        }
        let px = std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize);
        px.fill(0);
        let (k, bar, w, hh) = (self.k, self.bar, self.w, self.h);
        for f in &self.flocos {
            let x = f.x + (t * 0.6 + f.fase).sin() * f.balanco;
            // inteiro na barra, sumindo na fita abaixo dela
            let some = if f.y <= bar { 1.0 } else { (1.0 - (f.y - bar) / FADE).max(0.0) };
            let a = f.alfa * some;
            if a < 0.02 {
                continue;
            }
            // uma sombra leve deixa o floco branco visível num papel de parede claro
            bolinha(px, w, hh, x * k, (f.y + 0.5) * k, (f.r + 0.6) * k, 0.0, a * 40.0 / 255.0);
            bolinha(px, w, hh, x * k, f.y * k, f.r * k, 1.0, a);
        }
        let (pos, zero, size) = (POINT { x: self.x0, y: self.y0 }, POINT::default(), SIZE { cx: self.w, cy: self.h });
        let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        let _ = UpdateLayeredWindow(h, None, Some(&pos), Some(&size), self.dc, Some(&zero), COLORREF(0), Some(&bf), ULW_ALPHA);
    }
}
/// um círculo cinza (`v`: 0 preto, 1 branco) com borda suave, por cima do que já está no bitmap (pré-multiplicado)
fn bolinha(px: &mut [u32], w: i32, hh: i32, cx: f32, cy: f32, r: f32, v: f32, a: f32) {
    let (x0, x1) = (((cx - r - 1.0).floor() as i32).max(0), ((cx + r + 1.0).ceil() as i32).min(w - 1));
    let (y0, y1) = (((cy - r - 1.0).floor() as i32).max(0), ((cy + r + 1.0).ceil() as i32).min(hh - 1));
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let c = (r + 0.5 - d).clamp(0.0, 1.0) * a;
            if c <= 0.0 {
                continue;
            }
            let o = &mut px[(y * w + x) as usize];
            let fica = 1.0 - c;
            let canal = |s: u32| -> u32 { ((s & 0xFF) as f32 * fica + v * c * 255.0).round().min(255.0) as u32 };
            let al = (((*o >> 24) & 0xFF) as f32 * fica + c * 255.0).round().min(255.0) as u32;
            *o = al << 24 | canal(*o >> 16) << 16 | canal(*o >> 8) << 8 | canal(*o);
        }
    }
}
static mut FX: Option<Faixa> = None;
#[allow(static_mut_refs)]
unsafe fn fx() -> &'static mut Faixa {
    FX.get_or_insert_with(|| {
        let semente = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x9E37) | 1;
        Faixa { w: 0, h: 0, k: 1.0, bar: 24.0, x0: 0, y0: 0, flocos: Vec::new(), dc: HDC::default(), dib: HBITMAP::default(), bits: std::ptr::null_mut(), antes: Instant::now(), nasceu: Instant::now(), semente }
    })
}
unsafe extern "system" fn proc_flocos(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        WM_TIMER if w.0 == T_QUADRO => {
            fx().quadro(h);
            return LRESULT(0);
        }
        WM_TIMER if w.0 == T_ESTADO => {
            let quer = pode_cair();
            let rodando = IsWindowVisible(h).as_bool();
            if quer && !rodando {
                fx().medir(h);
                fx().antes = Instant::now();
                fx().quadro(h);
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                // por cima da barra de menus, que também fica no topo
                let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                SetTimer(h, T_QUADRO, QUADRO_MS, None);
            } else if !quer && rodando {
                let _ = KillTimer(h, T_QUADRO);
                let _ = ShowWindow(h, SW_HIDE);
            } else if quer {
                fx().medir(h); // a resolução ou a escala podem ter mudado
            }
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            fx().medir(h);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
unsafe fn thread_flocos() {
    let hi = shell::inst();
    let wc = WNDCLASSW { lpfnWndProc: Some(proc_flocos), hInstance: hi, lpszClassName: w!("ShellNeve"), ..Default::default() };
    RegisterClassW(&wc);
    let Ok(h) = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, w!("ShellNeve"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None) else {
        VIVA.store(false, Ordering::SeqCst);
        return;
    };
    JANELA.store(h.0 as isize, Ordering::SeqCst);
    SetTimer(h, T_ESTADO, 1000, None);
    let mut m = MSG::default();
    while GetMessageW(&mut m, None, 0, 0).as_bool() {
        DispatchMessageW(&m);
    }
}

// ---- o monte de neve no Dock (pt, nas coordenadas do Dock)

/// colunas ao longo do Dock, qualquer que seja a largura dele (o monte estica com a ampliação)
const COLS: usize = 240;
/// um passo do voltar a nevar, e quanto de um monte cheio cada passo junta (um vão limpo leva uns 4 minutos para fechar)
pub const CRESCE_MS: u32 = 1000;
const CRESCE: f32 = 0.004;
const MAX_FLOCOS: usize = 220;
/// pt por segundo ao quadrado: a neve é leve, desce flutuando em vez de despencar
const GRAVIDADE: f32 = 240.0;
/// a lâmina: o quanto o ponteiro precisa chegar perto do monte (pt)
const ALCANCE_X: f32 = 9.0;
const ALCANCE_Y: (f32, f32) = (14.0, 9.0);
/// a borda macia da lâmina (pt)
const MACIO: f32 = 6.0;
/// a altura máxima de um barranco empurrado, em montes cheios
const BARRANCO: f32 = 4.0;
/// a neve fofa se compacta a isto quando é empurrada, então um empurrão longo continua sendo um barranco
const COMPACTA: f32 = 0.4;

struct FlocoDock {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    r: f32,
}

/// o fundo do Dock como o monte o vê
#[derive(Clone, Copy)]
struct Placa {
    left: f32,
    top: f32,
    width: f32,
    radius: f32,
}
impl Placa {
    fn de(bg: RectF, rad: f32) -> Placa {
        Placa { left: bg.left, top: bg.top, width: bg.right - bg.left, radius: rad }
    }
    fn vao(&self) -> (f32, f32) {
        (self.left + self.radius * 0.22, self.left + self.width - self.radius * 0.22)
    }
    /// a borda de cima do Dock em x, acompanhando os cantos arredondados
    fn borda(&self, x: f32) -> f32 {
        let r = self.radius;
        let dx = (x - self.left).min(self.left + self.width - x);
        if dx >= r {
            self.top
        } else {
            let k = r - dx;
            self.top + r - (r * r - k * k).max(0.0).sqrt()
        }
    }
    fn afina(&self, x: f32) -> f32 {
        let (x0, x1) = self.vao();
        let d = ((x - x0).min(x1 - x) / (self.radius * 1.5)).clamp(0.0, 1.0);
        d.sqrt() * (2.0 - d).min(1.0)
    }
    /// a altura de um monte cheio em x: ondas lentas que ficam no lugar quando o Dock cresce
    fn altura(&self, x: f32) -> f32 {
        let u = x - self.left;
        (4.4 + 1.5 * (u * 0.043 + 1.3).sin() + 0.8 * (u * 0.11 + 0.4).sin() + 0.25 * (u * 0.31 + 2.1).sin()).max(2.2) * self.afina(x)
    }
    fn col_x(&self, i: usize) -> f32 {
        let (x0, x1) = self.vao();
        x0 + (x1 - x0) * i as f32 / (COLS - 1) as f32
    }
}

struct Monte {
    /// o quanto cada coluna está cheia, 0..=1 da altura de descanso (mais que 1 num barranco)
    cheio: Vec<f32>,
    /// colunas com neve já empurrada (compactada), que anda inteira quando empurrada de novo
    barranco: Vec<bool>,
    flocos: Vec<FlocoDock>,
    ultimo_ponteiro: Option<(f32, f32)>,
    ultimo_cresce: Instant,
    semente: u64,
}
static MONTE: Mutex<Option<Monte>> = Mutex::new(None);
fn com_monte<R>(f: impl FnOnce(&mut Monte) -> R) -> R {
    let mut g = MONTE.lock().unwrap();
    let m = g.get_or_insert_with(|| Monte { cheio: vec![1.0; COLS], barranco: vec![false; COLS], flocos: Vec::new(), ultimo_ponteiro: None, ultimo_cresce: Instant::now(), semente: 0x9E37_79B9_7F4A_7C15 });
    f(m)
}

impl Monte {
    fn caindo(&self) -> bool {
        !self.flocos.is_empty()
    }
    fn crescendo(&self) -> bool {
        self.cheio.iter().any(|&f| f < 1.0)
    }

    /// empurra a neve por onde o ponteiro passa, como um limpa-neve numa estrada: limpa o monte embaixo dele e empurra
    /// a neve à frente num barranco; o que passa de uma ponta do Dock cai dali. Um toque reto para baixo empurra para
    /// os dois lados. Devolve se algo mudou.
    fn varre(&mut self, mx: f32, my: f32, p: Placa) -> bool {
        let antes = self.ultimo_ponteiro.replace((mx, my));
        let Some((px, py)) = antes else { return false };
        if (mx - px).abs() + (my - py).abs() < 0.3 {
            return false; // um ponteiro parado não empurra
        }
        let perto = |x: f32, y: f32| y >= p.top - ALCANCE_Y.0 && y <= p.top + ALCANCE_Y.1 && x >= p.left - ALCANCE_X && x <= p.left + p.width + ALCANCE_X;
        if !perto(mx, my) && !perto(px, py) {
            return false;
        }
        let dx = mx - px;
        let dir = if dx > 0.4 { 1.0 } else if dx < -0.4 { -1.0 } else { 0.0 };
        // tudo entre a posição de antes e a de agora, para um movimento rápido não pular colunas; a frente da lâmina é
        // dura, a traseira é uma rampa macia
        let (lo, hi) = (px.min(mx), px.max(mx));
        let (a, b) = (lo - ALCANCE_X - if dir > 0.0 { MACIO } else { 0.0 }, hi + ALCANCE_X + if dir < 0.0 { MACIO } else { 0.0 });
        let mut carga = 0.0f32;
        for i in 0..COLS {
            let x = p.col_x(i);
            if x < a || x > b || self.cheio[i] <= 0.02 {
                continue;
            }
            // só onde o ponteiro passou na altura do monte
            let t = if dx.abs() > 0.01 { ((x - px) / dx).clamp(0.0, 1.0) } else { 1.0 };
            if !perto(x, py + (my - py) * t) {
                continue;
            }
            let atras = if dir > 0.0 { lo - x } else if dir < 0.0 { x - hi } else { 0.0 };
            let fica = ((atras - (ALCANCE_X - 2.0)) / (MACIO + 2.0)).clamp(0.0, 1.0);
            if self.cheio[i] > fica {
                // a neve fofa se compacta ao ser empurrada; o barranco já está compactado e anda inteiro
                let tira = self.cheio[i] - fica;
                carga += if self.barranco[i] { tira } else { tira * COMPACTA };
                self.cheio[i] = fica;
                self.barranco[i] = false;
            }
        }
        if carga <= 0.0 {
            return false;
        }
        // a carga vira um barranco logo à frente da lâmina
        let (x0, x1) = p.vao();
        let col = |x: f32| ((x - x0) / (x1 - x0) * (COLS - 1) as f32).round() as i32;
        if dir == 0.0 {
            self.amontoa(col(mx - ALCANCE_X - 1.0), -1, carga * 0.5, p);
            self.amontoa(col(mx + ALCANCE_X + 1.0), 1, carga * 0.5, p);
        } else {
            self.amontoa(col(mx + dir * (ALCANCE_X + 1.0)), dir as i32, carga, p);
        }
        self.ultimo_cresce = Instant::now(); // o trecho limpo fica limpo um instante antes de voltar a nevar
        true
    }

    /// junta `carga` (em colunas de monte cheio) a partir da coluna `de` na direção `dir`, até a altura de um barranco
    /// por coluna; o que passa da ponta do Dock cai dela
    fn amontoa(&mut self, de: i32, dir: i32, mut carga: f32, p: Placa) {
        let mut i = de;
        while carga > 0.001 {
            if i < 0 || i >= COLS as i32 {
                self.derrama(if i < 0 { 0 } else { COLS - 1 }, dir as f32, carga, p);
                break;
            }
            let c = i as usize;
            // o perfil do barranco: sobe a partir da lâmina, chega ao pico e vai baixando à frente
            let k = (i - de).unsigned_abs() as f32;
            let teto = (1.0 + (BARRANCO - 1.0) * ((k + 1.0) / 5.0).min(1.0) * (-(k - 5.0).max(0.0) / 22.0).exp()).max(1.2);
            let cabe = (teto - self.cheio[c]).max(0.0);
            let poe = cabe.min(carga);
            self.cheio[c] += poe;
            carga -= poe;
            i += dir;
        }
        // arredonda o monte só junto à lâmina (uma passada [1 2 1] move a neve entre vizinhas sem perder nada); alisar o
        // barranco inteiro a cada quadro de um empurrão o achataria
        let (s, e) = ((de - 2 * dir).min(de + 3 * dir).max(1), (de - 2 * dir).max(de + 3 * dir).min(COLS as i32 - 2));
        if e >= s {
            let f = self.cheio.clone();
            for c in s as usize..=e as usize {
                self.cheio[c] = (f[c - 1] + 2.0 * f[c] + f[c + 1]) / 4.0;
            }
        }
        let lo = de.min(i).min(de - 3 * dir.abs()).clamp(0, COLS as i32) as usize;
        let hi = (de.max(i) + 3).clamp(0, COLS as i32) as usize;
        for c in lo..hi {
            self.barranco[c] |= self.cheio[c] > 0.02;
        }
    }

    /// neve empurrada para fora da ponta do Dock na coluna `c`: rola pela borda e cai
    fn derrama(&mut self, c: usize, dir: f32, carga: f32, p: Placa) {
        let x = p.col_x(c);
        let topo = p.borda(x) - p.altura(x).max(3.0) * 1.2;
        let n = (carga * 3.0).ceil().min(14.0) as usize;
        for _ in 0..n {
            if self.flocos.len() >= MAX_FLOCOS {
                break;
            }
            let (j1, j2, j3) = (aleatorio(&mut self.semente), aleatorio(&mut self.semente), aleatorio(&mut self.semente));
            self.flocos.push(FlocoDock { x: x + dir * 2.0 * j1, y: topo + 4.0 * j2, vx: dir * (25.0 + 70.0 * j1), vy: -15.0 - 35.0 * j3, r: 0.8 + 1.1 * j3 });
        }
    }

    /// anda os flocos que caem e faz o monte voltar a crescer; devolve se algo desenhado mudou
    fn passo(&mut self, dt: f32, fundo: f32, agora: Instant) -> bool {
        let mut mudou = false;
        if !self.flocos.is_empty() {
            for f in &mut self.flocos {
                f.vy += GRAVIDADE * dt;
                f.vx *= (1.0 - 2.2 * dt).max(0.0);
                f.x += f.vx * dt;
                f.y += f.vy * dt;
            }
            self.flocos.retain(|f| f.y - f.r < fundo);
            mudou = true;
        }
        // volta a nevar por cima de tudo por igual, bem devagar: o desenho que o ponteiro deixou (vãos e barrancos) continua
        // o mesmo, só fica coberto por uma camada a mais; para quando não houver mais nenhum vão
        if self.crescendo() && agora.duration_since(self.ultimo_cresce) >= Duration::from_millis(CRESCE_MS as u64) {
            self.ultimo_cresce = agora;
            for c in self.cheio.iter_mut() {
                *c = (*c + CRESCE).min(BARRANCO);
            }
            mudou = true;
        }
        mudou
    }

    /// o monte como está agora e os pingentes de gelo embaixo das partes cheias
    unsafe fn caminhos(&self, f: &ID2D1Factory, p: Placa) -> Option<(ID2D1PathGeometry, Option<ID2D1PathGeometry>)> {
        if p.width < 4.0 * p.radius {
            return None;
        }
        let beira = |x: f32, cheio: f32| p.borda(x) + 2.2 * p.afina(x) * cheio.min(1.0).sqrt();
        // uma figura fechada por trecho de neve, para um vão limpo não deixar linha
        let g = f.CreatePathGeometry().ok()?;
        let sk = g.Open().ok()?;
        sk.SetFillMode(D2D1_FILL_MODE_WINDING);
        let mut alguma = false;
        let mut i = 0;
        while i < COLS {
            if self.cheio[i] <= 0.03 {
                i += 1;
                continue;
            }
            let s = i.saturating_sub(1);
            while i < COLS && self.cheio[i] > 0.03 {
                i += 1;
            }
            let e = i.min(COLS - 1);
            for k in s..=e {
                let x = p.col_x(k);
                let y = p.borda(x) - p.altura(x) * self.cheio[k] + 0.4;
                if k == s {
                    sk.BeginFigure(pt(x, y), D2D1_FIGURE_BEGIN_FILLED);
                } else {
                    sk.AddLine(pt(x, y));
                }
            }
            for k in (s..=e).rev() {
                let x = p.col_x(k);
                sk.AddLine(pt(x, beira(x, self.cheio[k])));
            }
            sk.EndFigure(D2D1_FIGURE_END_CLOSED);
            alguma = true;
        }
        let _ = sk.Close();
        if !alguma {
            return None;
        }
        // pingentes curtos na beira onde o monte está inteiro, com espaços e tamanhos desiguais
        let gp = f.CreatePathGeometry().ok()?;
        let sp = gp.Open().ok()?;
        let qb = |a: Ponto, b: Ponto| D2D1_QUADRATIC_BEZIER_SEGMENT { point1: a, point2: b };
        let (x0, x1) = p.vao();
        let mut x = x0 + p.radius * 1.8;
        let mut n = 0u32;
        let mut algum = false;
        while x < x1 - p.radius * 1.8 {
            let i = (((x - x0) / (x1 - x0)) * (COLS - 1) as f32).round() as usize;
            let cheio = self.cheio[i.min(COLS - 1)].min(1.0);
            if cheio > 0.6 {
                let v = (n as f32 * 1.7 + 0.3).sin() * 0.5 + 0.5;
                let (w, comp) = (1.3 + 0.9 * v, (2.4 + 3.2 * ((n as f32 * 2.9).sin() * 0.5 + 0.5)) * (cheio - 0.6) / 0.4);
                let y = beira(x, cheio) - 0.6;
                sp.BeginFigure(pt(x - w, y), D2D1_FIGURE_BEGIN_FILLED);
                sp.AddLine(pt(x + w, y));
                sp.AddQuadraticBezier(&qb(pt(x + w * 0.5, y + comp * 0.6), pt(x, y + comp)));
                sp.AddQuadraticBezier(&qb(pt(x - w * 0.5, y + comp * 0.6), pt(x - w, y)));
                sp.EndFigure(D2D1_FIGURE_END_CLOSED);
                algum = true;
            }
            x += 26.0 + 30.0 * ((n as f32 * 2.3 + 0.7).sin() * 0.5 + 0.5);
            n += 1;
        }
        let _ = sp.Close();
        Some((g, algum.then_some(gp)))
    }
}

/// o ponteiro se moveu no Dock em (x, y) (coordenadas do Dock): empurra a neve; devolve se é preciso redesenhar
pub fn dock_varre(x: f32, y: f32, bg: RectF, rad: f32) -> bool {
    if !ligada() || bg.right <= bg.left {
        return false;
    }
    com_monte(|m| m.varre(x, y, Placa::de(bg, rad)))
}
/// quanto o monte sobe acima da borda do Dock agora (pt; 0 sem neve): a janela do Dock, justa nele quando o ponteiro
/// não está em cima, guarda esse espaço para os barrancos não serem cortados
pub fn dock_altura(bg: RectF, rad: f32) -> f32 {
    if !ligada() || bg.right <= bg.left {
        return 0.0;
    }
    let p = Placa::de(bg, rad);
    com_monte(|m| (0..COLS).map(|i| p.altura(p.col_x(i)) * m.cheio[i]).fold(0.0, f32::max)) + 2.0
}
/// o ponteiro saiu do Dock: esquece onde estava, para a volta não varrer uma linha desde lá
pub fn dock_solta() {
    com_monte(|m| m.ultimo_ponteiro = None);
}
/// flocos caindo da ponta do Dock: ele precisa continuar desenhando
pub fn dock_caindo() -> bool {
    ligada() && com_monte(|m| m.caindo())
}
/// falta neve em algum trecho: o relógio de crescer do Dock continua ligado
pub fn dock_crescendo() -> bool {
    ligada() && com_monte(|m| m.crescendo())
}
/// um quadro do Dock (ou um passo do relógio de crescer): anda a neve; devolve se algo mudou
pub fn dock_passo(dt: f32, fundo: f32) -> bool {
    ligada() && com_monte(|m| m.passo(dt, fundo, Instant::now()))
}

/// desenha o monte na borda de cima do Dock e os flocos que caem dele (Dock embaixo). `claro`: o vidro atrás é
/// claro, então a neve ganha um tom frio e um contorno mais firme para continuar visível. `opacidade`: o quanto o Dock
/// está à mostra (ocultar automaticamente), para a neve sumir junto com ele e não ficar sozinha na borda da tela
pub unsafe fn dock_desenha(rt: &ID2D1RenderTarget, bg: RectF, rad: f32, claro: bool, fundo: f32, opacidade: f32) {
    if !ligada() || crate::jogo::ativo() || opacidade <= 0.01 {
        return;
    }
    let p = Placa::de(bg, rad);
    let Ok(fab) = rt.GetFactory() else { return };
    let Ok(br) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 0.0), None) else { return };
    br.SetOpacity(opacidade);
    // as cores em 0..255, como num editor de imagens
    let c8 = |r: u8, g: u8, b: u8, a: f32| col(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a);
    let tom_contorno = (0x30, 0x3C, 0x50);
    com_monte(|m| {
        if let Some((monte, pingentes)) = m.caminhos(&fab, p) {
            // uma sombra macia embaixo
            let mut antes = Default::default();
            rt.GetTransform(&mut antes);
            br.SetColor(&c8(0x08, 0x18, 0x30, if claro { 0x58 } else { 0x34 } as f32 / 255.0));
            rt.SetTransform(&(mat::trans(0.0, 0.9) * antes));
            rt.FillGeometry(&monte, &br, None);
            rt.SetTransform(&antes);
            // branco em cima, um cinza-azulado frio embaixo
            let baixo = if claro { (0xB8, 0xCC, 0xE2) } else { (0xE2, 0xEA, 0xF6) };
            let paradas = [
                D2D1_GRADIENT_STOP { position: 0.0, color: c8(0xFF, 0xFF, 0xFF, 0xFC as f32 / 255.0) },
                D2D1_GRADIENT_STOP { position: 1.0, color: c8(baixo.0, baixo.1, baixo.2, 0xF6 as f32 / 255.0) },
            ];
            let degrade = rt
                .CreateGradientStopCollection(&paradas, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .ok()
                .and_then(|gs| rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt(0.0, p.top - 6.0), endPoint: pt(0.0, p.top + 2.5) }, None, &gs).ok());
            if let Some(d) = &degrade {
                d.SetOpacity(opacidade);
            }
            let pinta = |g: &ID2D1PathGeometry| match &degrade {
                Some(d) => rt.FillGeometry(g, d, None),
                None => {
                    br.SetColor(&c8(0xFF, 0xFF, 0xFF, 0.97));
                    rt.FillGeometry(g, &br, None);
                }
            };
            pinta(&monte);
            if let Some(pg) = &pingentes {
                pinta(pg);
            }
            // um contorno para a neve branca aparecer num papel de parede branco
            br.SetColor(&c8(tom_contorno.0, tom_contorno.1, tom_contorno.2, if claro { 0x5C } else { 0x22 } as f32 / 255.0));
            let larg = if claro { 0.8 } else { 0.6 };
            rt.DrawGeometry(&monte, &br, larg, None);
            if let Some(pg) = &pingentes {
                rt.DrawGeometry(pg, &br, larg, None);
            }
        }
        // os flocos caindo, sumindo perto do fundo
        for f in &m.flocos {
            let a = ((fundo - f.y) / 18.0).clamp(0.0, 1.0);
            if a < 0.02 {
                continue;
            }
            let rr = f.r + if claro { 0.55 } else { 0.4 };
            br.SetColor(&c8(tom_contorno.0, tom_contorno.1, tom_contorno.2, if claro { 0x58 } else { 0x30 } as f32 / 255.0 * a));
            rt.FillEllipse(&ell(pt(f.x, f.y), rr, rr), &br);
            br.SetColor(&c8(0xFF, 0xFF, 0xFF, 0xF4 as f32 / 255.0 * a));
            rt.FillEllipse(&ell(pt(f.x, f.y), f.r, f.r), &br);
        }
    });
}
