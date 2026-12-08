//! Terminal (src\terminal\main.cpp): o Terminal do macOS (perfil "Básico" escuro) rodando o PowerShell ou o cmd num
//! pseudoconsole (ConPTY). A saída VT (cores, cursor, apagar, rolar) vai para uma grade de células desenhada com
//! Direct2D. Barra de título do Mac com a pastinha azul e "Pasta — shell — 80×24" (a pasta vem do OSC 9;9).
//!   --cmd, --pasta X, --executar F.ps1 (como o C++)
//!   --foto saida.png: abre o shell sem mostrar a janela, roda um comando de exemplo, salva a foto e fecha.
#![windows_subsystem = "windows"]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;

use comum::app2d::{self, d2d, dw, message_box, salvar_png, screen_to_client, wheel_delta};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Console::*;
use comum::windows::Win32::System::Environment::{FreeEnvironmentStringsW, GetEnvironmentStringsW};
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::Pipes::CreatePipe;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const TITLE_H: f32 = 28.0;
const PAD_X: f32 = 5.0;
const PAD_Y: f32 = 4.0;
const FONT_PT: f32 = 12.0;
const SCROLLBACK: usize = 10000;
const WM_TERM_OUTPUT: u32 = WM_APP + 1;
const WM_TERM_EXIT: u32 = WM_APP + 2;
const WM_FOTO_CMD: u32 = WM_APP + 3;
/// --foto: a pasta e a sessão de exemplo (usuário "Alex"), nunca a pasta nem os arquivos de quem tira a foto
const FOTO_PASTA: &str = "C:\\Users\\Alex";
const FOTO_SESSAO: &str = concat!(
    "PS C:\\Users\\Alex> ls\r\n",
    "\r\n",
    "    Directory: C:\\Users\\Alex\r\n",
    "\r\n",
    "\x1b[32;1mMode                 LastWriteTime         Length Name\x1b[0m\r\n",
    "\x1b[32;1m----                 -------------         ------ ----\x1b[0m\r\n",
    "d-r---         12/7/2026   9:41 AM                Desktop\r\n",
    "d-r---         12/7/2026   9:41 AM                Documents\r\n",
    "d-r---         12/7/2026   9:41 AM                Downloads\r\n",
    "d-r---         12/7/2026   9:41 AM                Music\r\n",
    "d-r---         12/7/2026   9:41 AM                Pictures\r\n",
    "d-r---         12/7/2026   9:41 AM                Videos\r\n",
    "\r\n",
    "PS C:\\Users\\Alex> ",
);

// cores do perfil "Básico" escuro do Terminal (16 cores ANSI do macOS)
const ANSI: [u32; 16] = [0x000000, 0x990000, 0x00A600, 0x999900, 0x0000B2, 0xB200B2, 0x00A6B2, 0xBFBFBF, 0x666666, 0xE50000, 0x00D900, 0xE5E500, 0x0000FF, 0xE500E5, 0x00E5E5, 0xE5E5E5];
const DEF_FG: u32 = 0xF2F2F2;
const DEF_BG: u32 = 0x1E1E1E;
const F_DEFAULT: u32 = 0xFF000000;

const A_BOLD: u8 = 1;
const A_UNDER: u8 = 2;
const A_INV: u8 = 4;
const A_ITAL: u8 = 8;
const A_DIM: u8 = 16;
const A_WIDE2: u8 = 32;

#[derive(Clone, Copy, PartialEq)]
struct Cell {
    ch: char,
    fg: u32,
    bg: u32,
    attr: u8,
}
impl Default for Cell {
    fn default() -> Self {
        Cell { ch: ' ', fg: F_DEFAULT, bg: F_DEFAULT, attr: 0 }
    }
}
type Line = Vec<Cell>;

fn char_width(c: char) -> i32 {
    let c = c as u32;
    if (0x300..=0x36F).contains(&c) || c == 0x200B || c == 0x200D || (0xFE00..=0xFE0F).contains(&c) {
        return 0;
    }
    let largo = [(0x1100, 0x115F), (0x2E80, 0xA4CF), (0xAC00, 0xD7A3), (0xF900, 0xFAFF), (0xFE30, 0xFE4F), (0xFF00, 0xFF60), (0xFFE0, 0xFFE6), (0x1F300, 0x1FAFF), (0x20000, 0x3FFFD)];
    if largo.iter().any(|&(a, b)| (a..=b).contains(&c)) {
        2
    } else {
        1
    }
}

// ---------------------------------------------------------------------------
// tela (grade de células) e o intérprete VT
#[derive(Default)]
struct Screen {
    cols: i32,
    rows: i32,
    main: Vec<Line>,
    alt: Vec<Line>,
    use_alt: bool,
    history: VecDeque<Line>,
    cx: i32,
    cy: i32,
    saved_x: i32,
    saved_y: i32,
    pending_wrap: bool,
    cursor_visible: bool,
    auto_wrap: bool,
    app_cursor: bool,
    bracketed_paste: bool,
    top: i32,
    bottom: i32,
    pen: Cell,
    title: String,
    cwd: String,
}
impl Screen {
    fn buf(&mut self) -> &mut Vec<Line> {
        if self.use_alt {
            &mut self.alt
        } else {
            &mut self.main
        }
    }
    fn blank(&self) -> Line {
        vec![Cell { bg: self.pen.bg, ..Default::default() }; self.cols as usize]
    }
    fn init(&mut self, c: i32, r: i32) {
        self.cols = c;
        self.rows = r;
        self.main = vec![vec![Cell::default(); c as usize]; r as usize];
        self.alt = self.main.clone();
        self.top = 0;
        self.bottom = r - 1;
        self.cx = 0;
        self.cy = 0;
        self.cursor_visible = true;
        self.auto_wrap = true;
    }
    fn push(&mut self, l: Line) {
        self.history.push_back(l);
        if self.history.len() > SCROLLBACK {
            self.history.pop_front();
        }
    }
    fn resize(&mut self, c: i32, r: i32) {
        let (cu, ru) = (c as usize, r as usize);
        for l in self.history.iter_mut() {
            l.resize(cu, Cell::default());
        }
        for keep in [true, false] {
            let mut b = std::mem::take(if keep { &mut self.main } else { &mut self.alt });
            for l in b.iter_mut() {
                l.resize(cu, Cell::default());
            }
            if ru < b.len() {
                // encolheu: primeiro as vazias embaixo do cursor, depois as de cima vão para o histórico
                let mut drop = b.len() - ru;
                let below = (b.len() as i32 - 1 - self.cy).max(0) as usize;
                let from_bottom = drop.min(below);
                b.truncate(b.len() - from_bottom);
                drop -= from_bottom;
                for _ in 0..drop {
                    let l = b.remove(0);
                    if keep {
                        self.push(l);
                    }
                }
                if keep {
                    self.cy = (self.cy - drop as i32).max(0);
                }
            }
            while b.len() < ru {
                b.push(vec![Cell::default(); cu]);
            }
            if keep {
                self.main = b;
            } else {
                self.alt = b;
            }
        }
        self.cols = c;
        self.rows = r;
        self.top = 0;
        self.bottom = r - 1;
        self.cx = self.cx.min(c - 1);
        self.cy = self.cy.min(r - 1);
        self.pending_wrap = false;
    }
    fn scroll_up(&mut self, n: i32) {
        for _ in 0..n {
            let (t, b) = (self.top as usize, self.bottom as usize);
            if t == 0 && !self.use_alt {
                let l = self.main[t].clone();
                self.push(l);
            }
            let blank = self.blank();
            let buf = self.buf();
            buf.remove(t);
            buf.insert(b, blank);
        }
    }
    fn scroll_down(&mut self, n: i32) {
        for _ in 0..n {
            let (t, b) = (self.top as usize, self.bottom as usize);
            let blank = self.blank();
            let buf = self.buf();
            buf.remove(b);
            buf.insert(t, blank);
        }
    }
    fn line_feed(&mut self) {
        if self.cy == self.bottom {
            self.scroll_up(1);
        } else if self.cy < self.rows - 1 {
            self.cy += 1;
        }
    }
    fn put(&mut self, ch: char) {
        let w_ = char_width(ch);
        if w_ == 0 {
            return;
        }
        if self.pending_wrap && self.auto_wrap {
            self.cx = 0;
            self.line_feed();
            self.pending_wrap = false;
        }
        if w_ == 2 && self.cx == self.cols - 1 && self.auto_wrap {
            let (x, y, pen) = (self.cx as usize, self.cy as usize, self.pen);
            self.buf()[y][x] = Cell { ch: ' ', ..pen };
            self.cx = 0;
            self.line_feed();
        }
        let (x, y, pen, cols) = (self.cx as usize, self.cy as usize, self.pen, self.cols as usize);
        let l = &mut self.buf()[y];
        l[x] = Cell { ch, ..pen };
        if w_ == 2 && x + 1 < cols {
            l[x + 1] = Cell { ch: ' ', attr: pen.attr | A_WIDE2, ..pen };
        }
        self.cx += w_;
        if self.cx >= self.cols {
            self.cx = self.cols - 1;
            self.pending_wrap = true;
        }
    }
    fn erase_in_line(&mut self, mode: i32) {
        let (cx, cy, cols, bg) = (self.cx, self.cy as usize, self.cols, self.pen.bg);
        let (a, b) = (if mode == 0 { cx } else { 0 }, if mode == 1 { cx } else { cols - 1 });
        let l = &mut self.buf()[cy];
        for i in a..=b.min(cols - 1) {
            l[i as usize] = Cell { bg, ..Default::default() };
        }
    }
    fn erase_in_display(&mut self, mode: i32) {
        if mode == 3 {
            self.history.clear();
            return;
        }
        let blank = self.blank();
        let (cy, rows) = (self.cy as usize, self.rows as usize);
        match mode {
            0 => {
                self.erase_in_line(0);
                for y in cy + 1..rows {
                    self.buf()[y] = blank.clone();
                }
            }
            1 => {
                self.erase_in_line(1);
                for y in 0..cy {
                    self.buf()[y] = blank.clone();
                }
            }
            _ => {
                for y in 0..rows {
                    self.buf()[y] = blank.clone();
                }
            }
        }
    }
}

#[derive(Default, PartialEq, Clone, Copy)]
enum St {
    #[default]
    Ground,
    Esc,
    Csi,
    Osc,
    OscEsc,
    Charset,
}
#[derive(Default)]
struct Parser {
    st: St,
    params: String,
    privc: u8,
    osc: Vec<u8>,
    utf8: Vec<u8>,
    need: i32,
}

struct App {
    hwnd: HWND,
    scr: Screen,
    ps: Parser,
    reply: String,
    rt: Option<ID2D1RenderTarget>,
    hrt: Option<ID2D1HwndRenderTarget>,
    tf_mono: IDWriteTextFormat,
    tf_mono_b: IDWriteTextFormat,
    tf_title: IDWriteTextFormat,
    cw: f32,
    ch: f32,
    base: f32,
    active: bool,
    hover_lights: bool,
    shown: bool,
    view: i32,
    selecting: bool,
    has_sel: bool,
    sel_a: POINT,
    sel_b: POINT,
    is_cmd: bool,
    shell_name: String,
    run: String,
    pc: HPCON,
    in_write: HANDLE,
    proc_: HANDLE,
    high: u16,
    foto: Option<String>,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
static OUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static OUT_POSTED: AtomicBool = AtomicBool::new(false);
static JANELA: AtomicIsize = AtomicIsize::new(0);
// o próximo WM_CHAR é de um atalho Ctrl+letra que o Terminal já tratou (issue #300: o 0x16 do Ctrl+V ia ao PSReadLine,
// que colava de novo)
static COME_CHAR: AtomicBool = AtomicBool::new(false);
fn janela() -> HWND {
    HWND(JANELA.load(Ordering::SeqCst) as *mut c_void)
}

fn sgr(p: &[i32]) {
    let pen = &mut a().scr.pen;
    if p.is_empty() {
        *pen = Cell::default();
        return;
    }
    let mut i = 0;
    while i < p.len() {
        let v = p[i];
        match v {
            0 => {
                pen.fg = F_DEFAULT;
                pen.bg = F_DEFAULT;
                pen.attr = 0;
            }
            1 => pen.attr |= A_BOLD,
            2 => pen.attr |= A_DIM,
            3 => pen.attr |= A_ITAL,
            4 => pen.attr |= A_UNDER,
            7 => pen.attr |= A_INV,
            22 => pen.attr &= !(A_BOLD | A_DIM),
            23 => pen.attr &= !A_ITAL,
            24 => pen.attr &= !A_UNDER,
            27 => pen.attr &= !A_INV,
            30..=37 => pen.fg = (v - 30) as u32,
            90..=97 => pen.fg = (v - 90 + 8) as u32,
            39 => pen.fg = F_DEFAULT,
            40..=47 => pen.bg = (v - 40) as u32,
            100..=107 => pen.bg = (v - 100 + 8) as u32,
            49 => pen.bg = F_DEFAULT,
            38 | 48 if i + 1 < p.len() => {
                let mut c = F_DEFAULT;
                if p[i + 1] == 5 && i + 2 < p.len() {
                    c = 0x01000000 | p[i + 2] as u32 & 255; // paleta de 256 (marcada)
                    i += 2;
                } else if p[i + 1] == 2 && i + 4 < p.len() {
                    c = 0x02000000 | ((p[i + 2] as u32 & 255) << 16) | ((p[i + 3] as u32 & 255) << 8) | (p[i + 4] as u32 & 255);
                    i += 4;
                }
                if v == 38 {
                    pen.fg = c;
                } else {
                    pen.bg = c;
                }
            }
            _ => {}
        }
        i += 1;
    }
}
fn csi(fin: u8) {
    let mut p: Vec<i32> = Vec::new();
    {
        let mut cur = -1i32;
        for c in a().ps.params.bytes() {
            if c.is_ascii_digit() {
                cur = cur.max(0).saturating_mul(10).saturating_add((c - b'0') as i32);
            } else if c == b';' || c == b':' {
                p.push(cur.max(0));
                cur = -1;
            }
        }
        if cur >= 0 || !a().ps.params.is_empty() {
            p.push(cur.max(0));
        }
    }
    let pp = |i: usize, def: i32| if i < p.len() && p[i] > 0 { p[i] } else { def };
    let s = &mut a().scr;
    s.pending_wrap = s.pending_wrap && fin == b'm';
    let clamp = |s: &mut Screen| {
        s.cx = s.cx.clamp(0, s.cols - 1);
        s.cy = s.cy.clamp(0, s.rows - 1);
    };
    if a().ps.privc == b'?' {
        let on = fin == b'h';
        if fin != b'h' && fin != b'l' {
            return;
        }
        for &m in &p {
            match m {
                25 => s.cursor_visible = on,
                7 => s.auto_wrap = on,
                1 => s.app_cursor = on,
                2004 => s.bracketed_paste = on,
                1049 | 1047 | 47 => {
                    if on && !s.use_alt {
                        if m == 1049 {
                            s.saved_x = s.cx;
                            s.saved_y = s.cy;
                        }
                        s.use_alt = true;
                        let c = s.cols as usize;
                        for l in s.alt.iter_mut() {
                            *l = vec![Cell::default(); c];
                        }
                    } else if !on && s.use_alt {
                        s.use_alt = false;
                        if m == 1049 {
                            s.cx = s.saved_x;
                            s.cy = s.saved_y;
                        }
                    }
                }
                _ => {}
            }
        }
        return;
    }
    if a().ps.privc == b'>' || a().ps.privc == b'=' {
        if fin == b'c' {
            a().reply += "\x1b[>0;10;1c";
        }
        return;
    }
    let (cy, cx) = (s.cy as usize, s.cx as usize);
    match fin {
        b'A' => s.cy = (if s.cy == s.top { s.top } else { 0 }).max(s.cy - pp(0, 1)),
        b'B' | b'e' => s.cy = (s.rows - 1).min(s.cy + pp(0, 1)),
        b'C' | b'a' => s.cx = (s.cols - 1).min(s.cx + pp(0, 1)),
        b'D' => s.cx = (s.cx - pp(0, 1)).max(0),
        b'E' => {
            s.cx = 0;
            s.cy = (s.rows - 1).min(s.cy + pp(0, 1));
        }
        b'F' => {
            s.cx = 0;
            s.cy = (s.cy - pp(0, 1)).max(0);
        }
        b'G' | b'`' => {
            s.cx = pp(0, 1) - 1;
            clamp(s);
        }
        b'd' => {
            s.cy = pp(0, 1) - 1;
            clamp(s);
        }
        b'H' | b'f' => {
            s.cy = pp(0, 1) - 1;
            s.cx = pp(1, 1) - 1;
            clamp(s);
        }
        b'J' => s.erase_in_display(p.first().copied().unwrap_or(0)),
        b'K' => s.erase_in_line(p.first().copied().unwrap_or(0)),
        b'X' => {
            let (n, cols, bg) = (pp(0, 1) as usize, s.cols as usize, s.pen.bg);
            let l = &mut s.buf()[cy];
            for i in cx..(cx + n).min(cols) {
                l[i] = Cell { bg, ..Default::default() };
            }
        }
        b'@' => {
            let cols = s.cols as usize;
            let n = (pp(0, 1) as usize).min(cols - cx);
            let l = &mut s.buf()[cy];
            for _ in 0..n {
                l.insert(cx, Cell::default());
            }
            l.truncate(cols);
        }
        b'P' => {
            let cols = s.cols as usize;
            let n = (pp(0, 1) as usize).min(cols - cx);
            let l = &mut s.buf()[cy];
            l.drain(cx..cx + n);
            l.resize(cols, Cell::default());
        }
        b'L' | b'M' => {
            if s.cy >= s.top && s.cy <= s.bottom {
                let (b, n) = (s.bottom as usize, pp(0, 1));
                for _ in 0..n {
                    let blank = s.blank();
                    let buf = s.buf();
                    if fin == b'L' {
                        buf.remove(b);
                        buf.insert(cy, blank);
                    } else {
                        buf.remove(cy);
                        buf.insert(b, blank);
                    }
                }
            }
        }
        b'S' => s.scroll_up(pp(0, 1)),
        b'T' => s.scroll_down(pp(0, 1)),
        b'm' => sgr(&p),
        b'r' => {
            s.top = pp(0, 1) - 1;
            s.bottom = pp(1, s.rows) - 1;
            if s.top >= s.bottom || s.bottom >= s.rows {
                s.top = 0;
                s.bottom = s.rows - 1;
            }
            s.cx = 0;
            s.cy = 0;
        }
        b's' => {
            s.saved_x = s.cx;
            s.saved_y = s.cy;
        }
        b'u' => {
            s.cx = s.saved_x;
            s.cy = s.saved_y;
            clamp(s);
        }
        b'n' => {
            if pp(0, 0) == 6 {
                let r = format!("\x1b[{};{}R", s.cy + 1, s.cx + 1);
                a().reply += &r;
            } else if pp(0, 0) == 5 {
                a().reply += "\x1b[0n";
            }
        }
        b'c' => a().reply += "\x1b[?1;0c",
        _ => {} // t (janela), q (estilo do cursor) e o resto: ignorados
    }
}
fn osc() {
    let o = String::from_utf8_lossy(&a().ps.osc).to_string();
    let (num, arg) = o.split_once(';').unwrap_or((&o, ""));
    if num == "0" || num == "2" {
        a().scr.title = arg.to_string();
    } else if let Some(path) = arg.strip_prefix("9;").filter(|_| num == "9") {
        // pasta atual (marca do prompt)
        let path = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')).unwrap_or(path);
        a().scr.cwd = path.to_string();
    }
}
fn feed(data: &[u8]) {
    let mut i = 0;
    while i < data.len() {
        let c = data[i];
        let ps = &mut a().ps;
        match ps.st {
            St::Ground => {
                let s = &mut a().scr;
                if c == 0x1B {
                    ps.st = St::Esc;
                } else if c < 0x20 || c == 0x7F {
                    match c {
                        b'\r' => {
                            s.cx = 0;
                            s.pending_wrap = false;
                        }
                        b'\n' | 0x0B | 0x0C => {
                            s.line_feed();
                            s.pending_wrap = false;
                        }
                        0x08 => {
                            if s.cx > 0 {
                                s.cx -= 1;
                            }
                            s.pending_wrap = false;
                        }
                        b'\t' => s.cx = (s.cols - 1).min((s.cx / 8 + 1) * 8),
                        _ => {}
                    }
                } else if ps.need > 0 {
                    // UTF-8
                    ps.utf8.push(c);
                    ps.need -= 1;
                    if ps.need == 0 {
                        if let Some(ch) = std::str::from_utf8(&ps.utf8).ok().and_then(|t| t.chars().next()) {
                            s.put(ch);
                        }
                    }
                } else if c >= 0xC0 {
                    ps.utf8 = vec![c];
                    ps.need = if c >= 0xF0 {
                        3
                    } else if c >= 0xE0 {
                        2
                    } else {
                        1
                    };
                } else if c < 0x80 {
                    s.put(c as char);
                }
            }
            St::Esc => {
                ps.st = St::Ground;
                let s = &mut a().scr;
                match c {
                    b'[' => {
                        ps.st = St::Csi;
                        ps.params.clear();
                        ps.privc = 0;
                    }
                    b']' => {
                        ps.st = St::Osc;
                        ps.osc.clear();
                    }
                    b'(' | b')' => ps.st = St::Charset,
                    b'7' => {
                        s.saved_x = s.cx;
                        s.saved_y = s.cy;
                    }
                    b'8' => {
                        s.cx = s.saved_x;
                        s.cy = s.saved_y;
                    }
                    b'M' => {
                        if s.cy == s.top {
                            s.scroll_down(1);
                        } else if s.cy > 0 {
                            s.cy -= 1;
                        }
                    }
                    b'D' => s.line_feed(),
                    b'E' => {
                        s.cx = 0;
                        s.line_feed();
                    }
                    b'c' => {
                        let (c_, r_) = (s.cols, s.rows);
                        s.init(c_, r_);
                        s.pen = Cell::default();
                    }
                    _ => {}
                }
            }
            St::Charset => ps.st = St::Ground,
            St::Csi => {
                if (0x40..=0x7E).contains(&c) {
                    ps.st = St::Ground;
                    csi(c);
                } else if matches!(c, b'?' | b'>' | b'=' | b'<') {
                    ps.privc = c;
                } else if !(0x20..=0x2F).contains(&c) {
                    ps.params.push(c as char);
                }
            }
            St::Osc => {
                if c == 0x07 {
                    osc();
                    a().ps.st = St::Ground;
                } else if c == 0x1B {
                    ps.st = St::OscEsc;
                } else if ps.osc.len() < 4096 {
                    ps.osc.push(c);
                }
            }
            St::OscEsc => {
                osc();
                if c == b'\\' {
                    a().ps.st = St::Ground;
                } else {
                    a().ps.st = St::Esc;
                    continue; // o mesmo byte de novo, agora no estado ESC
                }
            }
        }
        i += 1;
    }
}

// ---------------------------------------------------------------------------
// pseudoconsole (ConPTY) e o shell
fn send(s: &[u8]) {
    let h = a().in_write;
    if !h.is_invalid() && !s.is_empty() {
        let mut n = 0;
        unsafe {
            let _ = WriteFile(h, Some(s), Some(&mut n), None);
        }
    }
}
fn start_shell(start_dir: &str, cols: i32, rows: i32) -> bool {
    unsafe {
        let (mut in_read, mut in_write, mut out_read, mut out_write) = (HANDLE::default(), HANDLE::default(), HANDLE::default(), HANDLE::default());
        if CreatePipe(&mut in_read, &mut in_write, None, 0).is_err() || CreatePipe(&mut out_read, &mut out_write, None, 0).is_err() {
            return false;
        }
        let Ok(hpc) = CreatePseudoConsole(COORD { X: cols as i16, Y: rows as i16 }, in_read, out_write, 0) else { return false };
        let _ = CloseHandle(in_read);
        let _ = CloseHandle(out_write);
        a().pc = hpc;
        a().in_write = in_write;
        let mut sz = 0usize;
        let _ = InitializeProcThreadAttributeList(LPPROC_THREAD_ATTRIBUTE_LIST::default(), 1, 0, &mut sz);
        let mut attrs = vec![0u8; sz];
        let lst = LPPROC_THREAD_ATTRIBUTE_LIST(attrs.as_mut_ptr() as *mut c_void);
        let _ = InitializeProcThreadAttributeList(lst, 1, 0, &mut sz);
        let _ = UpdateProcThreadAttribute(lst, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize, Some(hpc.0 as *const c_void), std::mem::size_of::<HPCON>(), None, None);
        // STARTF_USESTDHANDLES com nada: se este processo tiver a saída redirecionada (aberto de um script), o filho
        // herdaria esses canais em vez do pseudoconsole
        let si = STARTUPINFOEXW { StartupInfo: STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOEXW>() as u32, dwFlags: STARTF_USESTDHANDLES, ..Default::default() }, lpAttributeList: lst };
        // a marca da pasta atual (OSC 9;9) entra antes do prompt de sempre; o prompt do usuário continua igual
        let mut env: Vec<u16> = Vec::new();
        let cmd = if a().is_cmd {
            a().shell_name = "cmd".into();
            // ambiente do pai + PROMPT com a marca
            let e = GetEnvironmentStringsW();
            let mut p = e.0;
            while *p != 0 {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                let s = std::slice::from_raw_parts(p, n + 1);
                if !from_w(&s[..n]).to_uppercase().starts_with("PROMPT=") {
                    env.extend_from_slice(s);
                }
                p = p.add(n + 1);
            }
            let _ = FreeEnvironmentStringsW(e);
            env.extend(w("PROMPT=$E]9;9;$P$E\\$P$G"));
            env.extend([0, 0]);
            "cmd.exe".to_string()
        } else {
            a().shell_name = "powershell".into();
            let mut c = "powershell.exe -NoLogo -NoExit -Command \"$__p = $function:prompt; function global:prompt { $l = $executionContext.SessionState.Path.CurrentLocation; [char]27 + ']9;9;' + $l.ProviderPath + [char]27 + '\\' + (& $__p) }".to_string();
            if !a().run.is_empty() {
                // roda o script como o "Executar com o PowerShell" do Windows, mas aqui dentro
                c += &format!("; Set-ExecutionPolicy -Scope Process Bypass -Force; & '{}'", a().run.replace('\'', "''"));
            }
            c + "\""
        };
        let mut cmdw = wz(&cmd);
        let dir = wz(start_dir);
        let mut pi = PROCESS_INFORMATION::default();
        let flags = EXTENDED_STARTUPINFO_PRESENT | if env.is_empty() { PROCESS_CREATION_FLAGS(0) } else { CREATE_UNICODE_ENVIRONMENT };
        let ok = CreateProcessW(
            None,
            PWSTR(cmdw.as_mut_ptr()),
            None,
            None,
            FALSE,
            flags,
            if env.is_empty() { None } else { Some(env.as_ptr() as *const c_void) },
            if start_dir.is_empty() { PCWSTR::null() } else { pc(&dir) },
            &si.StartupInfo,
            &mut pi,
        );
        DeleteProcThreadAttributeList(lst);
        if ok.is_err() {
            return false;
        }
        a().proc_ = pi.hProcess;
        let _ = CloseHandle(pi.hThread);
        // leitura da saída: junta tudo num buffer e avisa a janela (uma mensagem por vez)
        let rd = out_read.0 as isize;
        std::thread::spawn(move || {
            let h = HANDLE(rd as *mut c_void);
            let mut buf = vec![0u8; 16384];
            loop {
                let mut n = 0u32;
                if ReadFile(h, Some(&mut buf), Some(&mut n), None).is_err() || n == 0 {
                    break;
                }
                OUT.lock().unwrap().extend_from_slice(&buf[..n as usize]);
                if !OUT_POSTED.swap(true, Ordering::SeqCst) {
                    let _ = PostMessageW(janela(), WM_TERM_OUTPUT, WPARAM(0), LPARAM(0));
                }
            }
        });
        let pr = pi.hProcess.0 as isize;
        std::thread::spawn(move || {
            WaitForSingleObject(HANDLE(pr as *mut c_void), INFINITE);
            let _ = PostMessageW(janela(), WM_TERM_EXIT, WPARAM(0), LPARAM(0));
        });
        true
    }
}

// ---------------------------------------------------------------------------
// janela e desenho
fn scale() -> f32 {
    if a().foto.is_some() {
        2.0
    } else {
        unsafe { GetDpiForWindow(a().hwnd) as f32 / 96.0 }
    }
}
fn client() -> (f32, f32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(a().hwnd, &mut r);
    }
    if a().foto.is_some() {
        return (r.right as f32 / unsafe { GetDpiForWindow(a().hwnd) as f32 / 96.0 }, r.bottom as f32 / unsafe { GetDpiForWindow(a().hwnd) as f32 / 96.0 });
    }
    let s = scale();
    (r.right as f32 / s, r.bottom as f32 / s)
}
fn hexc(v: u32, al: f32) -> Cor {
    rgb(((v >> 16) & 255) as i32, ((v >> 8) & 255) as i32, (v & 255) as i32, al)
}
fn palette256(i: u32) -> u32 {
    if i < 16 {
        return ANSI[i as usize];
    }
    if i < 232 {
        let i = i - 16;
        let f = |x: u32| if x > 0 { 55 + x * 40 } else { 0 };
        return (f(i / 36) << 16) | (f((i / 6) % 6) << 8) | f(i % 6);
    }
    let v = 8 + (i - 232) * 10;
    (v << 16) | (v << 8) | v
}
fn resolve(c: u32, fg: bool) -> u32 {
    if c == F_DEFAULT {
        return if fg { DEF_FG } else { DEF_BG };
    }
    match c & 0xFF000000 {
        0x02000000 => c & 0xFFFFFF,
        0x01000000 => palette256(c & 255),
        _ => ANSI[(c & 15) as usize],
    }
}
fn cols_for(wd: f32) -> i32 {
    20.max(((wd - 2.0 * PAD_X - 6.0) / a().cw) as i32)
}
fn rows_for(h: f32) -> i32 {
    5.max(((h - TITLE_H - 2.0 * PAD_Y) / a().ch) as i32)
}
fn title_text() -> String {
    let mut dir = a().scr.cwd.clone();
    while dir.chars().count() > 3 && (dir.ends_with('\\') || dir.ends_with('/')) {
        dir.pop();
    }
    let name = if dir.is_empty() {
        String::new()
    } else if dir.chars().count() <= 3 {
        dir.clone()
    } else {
        dir.rsplit(['\\', '/']).next().unwrap_or("").to_string()
    };
    format!("{}{} — {}×{}", if name.is_empty() { String::new() } else { name + " — " }, a().shell_name, a().scr.cols, a().scr.rows)
}
fn hist_count() -> i32 {
    if a().scr.use_alt {
        0
    } else {
        a().scr.history.len() as i32
    }
}
/// linha absoluta (histórico + tela atual)
fn line_at(abs: i32) -> Option<&'static Line> {
    let h = hist_count();
    let s = &a().scr;
    if abs < 0 {
        return None;
    }
    if abs < h {
        return s.history.get(abs as usize);
    }
    let r = abs - h;
    let b = if s.use_alt { &s.alt } else { &s.main };
    if r < s.rows {
        b.get(r as usize)
    } else {
        None
    }
}
fn selected(row: i32, c: i32) -> bool {
    if !a().has_sel {
        return false;
    }
    let (mut p, mut q) = (a().sel_a, a().sel_b);
    if p.y > q.y || (p.y == q.y && p.x > q.x) {
        std::mem::swap(&mut p, &mut q);
    }
    !(row < p.y || row > q.y || (row == p.y && c < p.x) || (row == q.y && c >= q.x))
}
fn fg_of(d: &Cell) -> u32 {
    let mut f = if d.attr & A_INV != 0 { resolve(d.bg, false) } else { resolve(d.fg, true) };
    if d.attr & A_BOLD != 0 && d.fg != F_DEFAULT && d.fg & 0xFF000000 == 0 && d.fg < 8 {
        f = ANSI[(d.fg + 8) as usize]; // negrito clareia, como no Mac
    }
    f
}
fn bg_of(d: &Cell) -> u32 {
    if d.attr & A_INV != 0 {
        resolve(d.fg, true)
    } else {
        resolve(d.bg, false)
    }
}
fn ln(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, x1: f32, y1: f32, x2: f32, y2: f32, wd: f32) {
    unsafe { rt.DrawLine(pt(x1, y1), pt(x2, y2), b, wd, None) }
}
fn push_char(s: &mut Vec<u16>, ch: char) {
    let mut b = [0u16; 2];
    s.extend_from_slice(ch.encode_utf16(&mut b));
}
unsafe fn render_into(rt: &ID2D1RenderTarget) {
    let (sw, sh) = client();
    rt.Clear(Some(&hexc(DEF_BG, 1.0)));
    let Ok(br) = rt.CreateSolidColorBrush(&hexc(DEF_FG, 1.0), None) else { return };
    let (cw, chh, base) = (a().cw, a().ch, a().base);
    // ---- texto
    let hist = hist_count();
    let first = hist - a().view;
    let (x0, y0) = (PAD_X, TITLE_H + PAD_Y);
    rt.PushAxisAlignedClip(&rf(0.0, TITLE_H, sw, sh), D2D1_ANTIALIAS_MODE_ALIASED);
    let (rows, cols) = (a().scr.rows, a().scr.cols);
    for r in 0..rows {
        let Some(l) = line_at(first + r) else { continue };
        let y = y0 + r as f32 * chh;
        let n = (l.len() as i32).min(cols) as usize;
        // fundos (corridas da mesma cor) e seleção
        let mut c = 0;
        while c < n {
            let sel = selected(first + r, c as i32);
            let bg = bg_of(&l[c]);
            let mut e = c + 1;
            while e < n && bg_of(&l[e]) == bg && selected(first + r, e as i32) == sel {
                e += 1;
            }
            let q = rf(x0 + c as f32 * cw, y, x0 + e as f32 * cw, y + chh);
            if sel {
                br.SetColor(&if a().active { col(0.30, 0.45, 0.75, 0.85) } else { col(1.0, 1.0, 1.0, 0.20) });
                rt.FillRectangle(&q, &br);
            } else if bg != DEF_BG {
                br.SetColor(&hexc(bg, 1.0));
                rt.FillRectangle(&q, &br);
            }
            c = e;
        }
        // texto (corridas com os mesmos atributos)
        let mut c = 0;
        while c < n {
            if l[c].attr & A_WIDE2 != 0 {
                c += 1;
                continue;
            }
            let fg = fg_of(&l[c]);
            let at = l[c].attr & (A_BOLD | A_UNDER | A_DIM | A_ITAL);
            let mut run: Vec<u16> = Vec::new();
            let mut e = c;
            while e < n {
                let d = &l[e];
                if d.attr & A_WIDE2 != 0 {
                    e += 1;
                    continue;
                }
                if fg_of(d) != fg || d.attr & (A_BOLD | A_UNDER | A_DIM | A_ITAL) != at {
                    break;
                }
                let largo = char_width(d.ch) == 2;
                if largo && e > c {
                    break; // largos sozinhos (posição exata)
                }
                push_char(&mut run, d.ch);
                e += 1;
                if largo {
                    break;
                }
            }
            if run.iter().any(|&u| u != b' ' as u16) {
                br.SetColor(&hexc(fg, if at & A_DIM != 0 { 0.6 } else { 1.0 }));
                let tf = if at & A_BOLD != 0 { &a().tf_mono_b } else { &a().tf_mono };
                rt.DrawText(&run, tf, &rf(x0 + c as f32 * cw, y, x0 + (e + 2) as f32 * cw, y + chh), &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            }
            if at & A_UNDER != 0 {
                br.SetColor(&hexc(fg, 1.0));
                ln(rt, &br, x0 + c as f32 * cw, y + base + 1.5, x0 + e as f32 * cw, y + base + 1.5, 1.0);
            }
            c = e.max(c + 1);
        }
    }
    // cursor: bloco cinza (vazado quando a janela não está ativa), só na tela de baixo
    if a().scr.cursor_visible && a().view == 0 {
        let (cx, cy) = (x0 + a().scr.cx as f32 * cw, y0 + a().scr.cy as f32 * chh);
        let cr = rf(cx, cy, cx + cw, cy + chh);
        br.SetColor(&col(0.62, 0.62, 0.62, 1.0));
        if a().active {
            rt.FillRectangle(&cr, &br);
            // a letra embaixo do cursor fica escura
            if let Some(l) = line_at(hist + a().scr.cy) {
                if let Some(cell) = l.get(a().scr.cx as usize) {
                    if cell.ch != ' ' {
                        let mut t = Vec::new();
                        push_char(&mut t, cell.ch);
                        br.SetColor(&hexc(DEF_BG, 1.0));
                        rt.DrawText(&t, &a().tf_mono, &rf(cx, cy, cx + cw * 2.0, cy + chh), &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
            }
        } else {
            rt.DrawRectangle(&rf(cr.left + 0.5, cr.top + 0.5, cr.right - 0.5, cr.bottom - 0.5), &br, 1.0, None);
        }
    }
    // barra de rolagem fina enquanto olha o histórico
    if a().view > 0 && hist > 0 {
        let h = sh - TITLE_H;
        let total = (hist + rows) as f32;
        let th = (h * rows as f32 / total).max(24.0);
        let ty = TITLE_H + (h - th) * (1.0 - a().view as f32 / hist as f32);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.35));
        rt.FillRoundedRectangle(&rr(rf(sw - 9.0, ty + 2.0, sw - 3.0, ty + th - 2.0), 3.0, 3.0), &br);
    }
    rt.PopAxisAlignedClip();

    // ---- barra de título do Mac
    let active = a().active;
    br.SetColor(&if active { col(0.22, 0.22, 0.23, 1.0) } else { col(0.17, 0.17, 0.175, 1.0) });
    rt.FillRectangle(&rf(0.0, 0.0, sw, TITLE_H), &br);
    br.SetColor(&col(0.0, 0.0, 0.0, 0.55));
    ln(rt, &br, 0.0, TITLE_H - 0.5, sw, TITLE_H - 0.5, 1.0);
    let fill = semaforo::pick([col(1.0, 0.373, 0.345, 1.0), col(0.996, 0.737, 0.180, 1.0), col(0.157, 0.784, 0.251, 1.0)], semaforo::Kind::Fill);
    let ring = semaforo::pick([col(0.886, 0.275, 0.247, 1.0), col(0.882, 0.631, 0.086, 1.0), col(0.071, 0.675, 0.157, 1.0)], semaforo::Kind::Ring);
    let glyph = semaforo::pick([col(0.302, 0.0, 0.0, 1.0), col(0.6, 0.341, 0.0, 1.0), col(0.0, 0.396, 0.0, 1.0)], semaforo::Kind::Glyph);
    let lit = active || a().hover_lights;
    for k in 0..3 {
        // padrão do projeto: 14 pt, 23 entre centros; barra fina: o primeiro em 19
        let c = pt(19.0 + k as f32 * 23.0, TITLE_H / 2.0);
        br.SetColor(&if lit { fill[k] } else { col(0.30, 0.30, 0.31, 1.0) });
        rt.FillEllipse(&ell(c, 7.0, 7.0), &br);
        semaforo::gloss(rt, c, 7.0, &br);
        br.SetColor(&if lit { ring[k] } else { col(0.0, 0.0, 0.0, 0.3) });
        rt.DrawEllipse(&ell(c, 6.75, 6.75), &br, 0.5, None);
        if !a().hover_lights {
            continue;
        }
        br.SetColor(&glyph[k]);
        match k {
            0 => {
                ln(rt, &br, c.x - 2.5, c.y - 2.5, c.x + 2.5, c.y + 2.5, 1.1);
                ln(rt, &br, c.x - 2.5, c.y + 2.5, c.x + 2.5, c.y - 2.5, 1.1);
            }
            1 => ln(rt, &br, c.x - 3.3, c.y, c.x + 3.3, c.y, 1.2),
            _ => {
                ln(rt, &br, c.x - 3.0, c.y, c.x + 3.0, c.y, 1.2);
                ln(rt, &br, c.x, c.y - 3.0, c.x, c.y + 3.0, 1.2);
            }
        }
    }
    // título centrado com a pastinha azul antes
    let t = title_text();
    let mut tw = 0.0;
    if let Ok(tl) = dw().CreateTextLayout(&w(&t), &a().tf_title, 4000.0, TITLE_H) {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = tl.GetMetrics(&mut m);
        tw = m.widthIncludingTrailingWhitespace;
    }
    let folder = !a().scr.cwd.is_empty();
    let total = tw + if folder { 22.0 } else { 0.0 };
    let mut tx = ((sw - total) / 2.0).max(84.0);
    if folder {
        // pasta do Finder em miniatura
        let (fx, fy) = (tx, TITLE_H / 2.0 - 7.0);
        br.SetColor(&col(0.20, 0.56, 0.90, 1.0));
        rt.FillRoundedRectangle(&rr(rf(fx, fy, fx + 7.0, fy + 4.0), 1.2, 1.2), &br);
        br.SetColor(&col(0.33, 0.69, 0.97, 1.0));
        rt.FillRoundedRectangle(&rr(rf(fx, fy + 2.2, fx + 16.0, fy + 13.5), 1.8, 1.8), &br);
        br.SetColor(&col(0.18, 0.48, 0.80, 1.0));
        rt.DrawEllipse(&ell(pt(fx + 8.0, fy + 8.2), 2.4, 2.4), &br, 1.0, None);
        tx += 22.0;
    }
    br.SetColor(&col(1.0, 1.0, 1.0, if active { 0.72 } else { 0.40 }));
    rt.DrawText(&w(&t), &a().tf_title, &rf(tx, 0.0, sw - 10.0, TITLE_H), &br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
fn render() {
    unsafe {
        let h = a().hwnd;
        if a().rt.is_none() {
            let mut rc = RECT::default();
            let _ = GetClientRect(h, &mut rc);
            let dpi = GetDpiForWindow(h) as f32;
            let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: dpi, dpiY: dpi, ..Default::default() };
            let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: h, pixelSize: D2D_SIZE_U { width: rc.right as u32, height: rc.bottom as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            let Ok(r) = d2d().CreateHwndRenderTarget(&props, &hp) else { return };
            r.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            a().rt = r.cast().ok();
            a().hrt = Some(r);
        }
        let Some(rt) = a().rt.clone() else { return };
        rt.BeginDraw();
        render_into(&rt);
        if cantos_win10() > 0 {
            let (sw, sh) = client();
            if let Ok(br) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) {
                comum::tahoe::sequoia_rim(&rt, &br, sw, sh, 10.0, true);
            }
        }
        if let Err(e) = rt.EndDraw(None, None) {
            if e.code() == D2DERR_RECREATE_TARGET {
                a().rt = None;
                a().hrt = None;
            }
        }
        if !a().shown {
            a().shown = true;
            ampliacao::revelar(h); // abrir animado (o Shell mostra no fim) ou já
            if !comum::squircle::win11() && a().foto.is_none() {
                let mut sh = comum::tahoe::Shadow::create(h);
                sh.set_radius(10.0);
                *SOMBRA.get() = Some(sh);
                sombra_update();
            }
        }
    }
}
fn invalidate() {
    unsafe {
        let _ = InvalidateRect(a().hwnd, None, FALSE);
    }
}
fn set_title() {
    let t = wz(&title_text());
    unsafe {
        let _ = SetWindowTextW(a().hwnd, pc(&t));
    }
}
fn apply_size() {
    let (wd, h) = client();
    let (c, r) = (cols_for(wd), rows_for(h));
    if c == a().scr.cols && r == a().scr.rows {
        return;
    }
    a().scr.resize(c, r);
    if !a().pc.is_invalid() {
        unsafe {
            let _ = ResizePseudoConsole(a().pc, COORD { X: c as i16, Y: r as i16 });
        }
    }
    set_title();
}

// ---- seleção, copiar e colar
fn cell_at(px: i32, py: i32) -> POINT {
    let s = scale();
    let (x, y) = (px as f32 / s - PAD_X, py as f32 / s - TITLE_H - PAD_Y);
    let c = ((x / a().cw).round() as i32).clamp(0, a().scr.cols);
    let r = ((y / a().ch).floor() as i32).clamp(0, a().scr.rows - 1);
    POINT { x: c, y: hist_count() - a().view + r }
}
fn selection_text() -> String {
    let (mut p, mut q) = (a().sel_a, a().sel_b);
    if p.y > q.y || (p.y == q.y && p.x > q.x) {
        std::mem::swap(&mut p, &mut q);
    }
    let mut out = String::new();
    for r in p.y..=q.y {
        let Some(l) = line_at(r) else { continue };
        let from = if r == p.y { p.x } else { 0 } as usize;
        let to = if r == q.y { q.x as usize } else { l.len() };
        let mut line: String = l.iter().take(to.min(l.len())).skip(from).filter(|c| c.attr & A_WIDE2 == 0).map(|c| c.ch).collect();
        if r != q.y {
            line.truncate(line.trim_end_matches(' ').len());
        }
        out += &line;
        if r != q.y {
            out += "\r\n";
        }
    }
    out
}
fn copy_selection() {
    if !a().has_sel {
        return;
    }
    let t = selection_text();
    if !t.is_empty() {
        clipboard_set_text(a().hwnd, &t);
    }
}
fn paste() {
    let Some(t) = clipboard_get_text(a().hwnd) else { return };
    if t.is_empty() {
        return;
    }
    // \r\n -> \r (Enter), como num teclado
    let mut u = t.replace("\r\n", "\r").replace('\n', "\r").into_bytes();
    if a().scr.bracketed_paste {
        let mut v = b"\x1b[200~".to_vec();
        v.extend(u);
        v.extend(b"\x1b[201~");
        u = v;
    }
    send(&u);
    a().view = 0;
}
fn new_window(cmd: bool) {
    let exe = std::env::current_exe().unwrap_or_default();
    let mut args = if cmd { "--cmd".to_string() } else { String::new() };
    if !a().scr.cwd.is_empty() {
        args += &format!(" --pasta \"{}\"", a().scr.cwd);
    }
    shell_open(&exe.to_string_lossy(), Some(&args));
}
fn select_all() {
    a().has_sel = true;
    a().sel_a = POINT { x: 0, y: 0 };
    a().sel_b = POINT { x: a().scr.cols, y: hist_count() + a().scr.rows - 1 };
}
fn context_menu(screen: POINT) {
    use ctxmenu::Item;
    let id = ctxmenu::show_items(
        a().hwnd,
        screen,
        &[
            Item::new(tr("Copiar"), 1).shortcut("Ctrl+Shift+C").disabled(!a().has_sel),
            Item::new(tr("Colar"), 2).shortcut("Ctrl+Shift+V"),
            Item::new(tr("Selecionar Tudo"), 3).shortcut("Ctrl+Shift+A"),
            Item::sep(),
            Item::new(tr("Limpar Rolagem"), 4).shortcut("Ctrl+K"),
            Item::sep(),
            Item::new(tr("Nova Janela com o PowerShell"), 5),
            Item::new(tr("Nova Janela com o Prompt de Comando"), 6),
            Item::sep(),
            Item::new(tr("Abrir Pasta no Finder"), 7).disabled(a().scr.cwd.is_empty()),
        ],
    );
    match id {
        1 => copy_selection(),
        2 => paste(),
        3 => select_all(),
        4 => {
            a().scr.history.clear();
            a().view = 0;
        }
        5 => new_window(false),
        6 => new_window(true),
        7 => {
            let finder = exe_dir().join("WacOSFinder.exe");
            let alvo = format!("\"{}\"", a().scr.cwd);
            if finder.exists() {
                shell_open(&finder.to_string_lossy(), Some(&alvo));
            } else {
                shell_open("explorer.exe", Some(&alvo));
            }
        }
        _ => {}
    }
    invalidate();
}

// ---- teclado: teclas especiais viram sequências VT; letras chegam pelo WM_CHAR
fn special_key(vk: u16) -> bool {
    let kd = app2d::key_down;
    let (ctrl, shift, alt) = (kd(VK_CONTROL.0), kd(VK_SHIFT.0), kd(VK_MENU.0));
    let m = 1 + shift as i32 + if alt { 2 } else { 0 } + if ctrl { 4 } else { 0 };
    let csi_ = |base: &str, fin: char| {
        if m > 1 {
            send(format!("\x1b[1;{m}{fin}").as_bytes());
        } else {
            send(base.as_bytes());
        }
    };
    let tilde = |n: i32| {
        if m > 1 {
            send(format!("\x1b[{n};{m}~").as_bytes());
        } else {
            send(format!("\x1b[{n}~").as_bytes());
        }
    };
    // atalhos do Terminal (Ctrl+Shift no lugar do Cmd)
    if ctrl && shift {
        match vk {
            0x43 => {
                copy_selection();
                return true;
            }
            0x56 => {
                paste();
                return true;
            }
            0x41 => {
                select_all();
                invalidate();
                return true;
            }
            0x4E => {
                new_window(a().is_cmd);
                return true;
            }
            0x57 => {
                unsafe {
                    let _ = PostMessageW(a().hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                return true;
            }
            _ => {}
        }
    }
    if ctrl && !shift && vk == 0x56 {
        paste(); // Ctrl+V cola (como Cmd+V)
        return true;
    }
    if ctrl && !shift && vk == 0x43 && a().has_sel {
        copy_selection(); // com seleção: copia
        a().has_sel = false;
        invalidate();
        return true;
    }
    if ctrl && !shift && vk == 0x4B {
        a().scr.history.clear(); // Cmd+K: limpa a rolagem
        a().view = 0;
        send(b"\x0c");
        return true;
    }
    if shift && (vk == VK_PRIOR.0 || vk == VK_NEXT.0) {
        let d = if vk == VK_PRIOR.0 { a().scr.rows - 1 } else { -(a().scr.rows - 1) };
        a().view = (a().view + d).clamp(0, hist_count());
        invalidate();
        return true;
    }
    let ac = a().scr.app_cursor && m == 1;
    let v = VIRTUAL_KEY(vk);
    match v {
        VK_UP | VK_DOWN | VK_RIGHT | VK_LEFT => {
            let f = match v {
                VK_UP => 'A',
                VK_DOWN => 'B',
                VK_RIGHT => 'C',
                _ => 'D',
            };
            if ac {
                send(format!("\x1bO{f}").as_bytes());
            } else {
                csi_(&format!("\x1b[{f}"), f);
            }
        }
        VK_HOME => csi_("\x1b[H", 'H'),
        VK_END => csi_("\x1b[F", 'F'),
        VK_INSERT => tilde(2),
        VK_DELETE => tilde(3),
        VK_PRIOR => tilde(5),
        VK_NEXT => tilde(6),
        VK_F1 => csi_("\x1bOP", 'P'),
        VK_F2 => csi_("\x1bOQ", 'Q'),
        VK_F3 => csi_("\x1bOR", 'R'),
        VK_F4 => csi_("\x1bOS", 'S'),
        VK_F5 => tilde(15),
        VK_F6 => tilde(17),
        VK_F7 => tilde(18),
        VK_F8 => tilde(19),
        VK_F9 => tilde(20),
        VK_F10 => tilde(21),
        VK_F11 => tilde(23),
        VK_F12 => tilde(24),
        VK_TAB if shift => send(b"\x1b[Z"),
        VK_SPACE if ctrl => send(&[0]),
        _ => return false,
    }
    true
}

fn hit_test_nc(h: HWND, l: LPARAM) -> LRESULT {
    let p = screen_to_client(h, l);
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut rc);
    }
    let s = scale();
    unsafe {
        if !IsZoomed(h).as_bool() {
            let b = (6.0 * s) as i32;
            let (l_, r_, t_, b_) = (p.x < b, p.x >= rc.right - b, p.y < b, p.y >= rc.bottom - b);
            let ht = match (t_, b_, l_, r_) {
                (true, _, true, _) => HTTOPLEFT,
                (true, _, _, true) => HTTOPRIGHT,
                (_, true, true, _) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (_, _, true, _) => HTLEFT,
                (_, _, _, true) => HTRIGHT,
                (true, _, _, _) => HTTOP,
                (_, true, _, _) => HTBOTTOM,
                _ => 0,
            };
            if ht != 0 {
                return LRESULT(ht as isize);
            }
        }
    }
    if p.y as f32 / s < TITLE_H && p.x as f32 / s >= 84.0 {
        return LRESULT(HTCAPTION as isize);
    }
    LRESULT(HTCLIENT as isize)
}

/// --foto: desenha num bitmap a 2x e salva
fn foto_salvar(p: &str) {
    let (cw, ch) = client();
    let r = (|| -> Result<()> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bmp = wic.CreateBitmap((cw * 2.0) as u32, (ch * 2.0) as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 192.0, dpiY: 192.0, ..Default::default() };
            let rt = d2d().CreateWicBitmapRenderTarget(&bmp, &props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.BeginDraw();
            render_into(&rt);
            rt.EndDraw(None, None)?;
            salvar_png(&bmp, p)
        }
    })();
    println!("foto: {p} {r:?}");
}

/// Windows 10: o DWMWCP_ROUND não existe e a janela ficava com cantos retos e sem o contorno do Mac. O raio do recorte
/// em px (10 pt; 0 = sem recorte: Windows 11, maximizada, minimizada)
fn cantos_win10() -> i32 {
    let h = a().hwnd;
    if comum::squircle::win11() || h.0.is_null() || unsafe { IsZoomed(h).as_bool() || IsIconic(h).as_bool() } {
        return 0;
    }
    (10.0 * scale()).round() as i32
}
static CANTOS: Global<(i32, i32, i32)> = Global::new((0, 0, 0));
/// Windows 10: com o recorte o DWM tira a sombra da janela; a sombra própria do Mac (a mesma do Finder) no lugar dela
static SOMBRA: Global<Option<comum::tahoe::Shadow>> = Global::new(None);
fn sombra_update() {
    if let Some(sh) = SOMBRA.get().as_mut() {
        sh.set_active(a().active);
        sh.update();
    }
}

extern "system" fn wnd_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if A.get().is_none() || a().hwnd.0.is_null() {
            return DefWindowProcW(h, m, w_, l);
        }
        match m {
            WM_NCCALCSIZE if w_.0 != 0 => {
                if IsZoomed(h).as_bool() {
                    let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                    let dpi = GetDpiForWindow(h);
                    let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    p.rgrc[0].left += fx;
                    p.rgrc[0].right -= fx;
                    p.rgrc[0].top += fy;
                    p.rgrc[0].bottom -= fy;
                }
                return LRESULT(0);
            }
            // Windows 10 com o recorte de cantos (cantos_win10): sem o quadro do DWM o Windows pintava por cima, no
            // arrastar e ao ativar, a barra clássica (os três botões do Windows 95)
            // o tema do Windows desenha a barra clássica por estas duas (WM_NCUAHDRAWCAPTION/FRAME, sem documentação)
            // quando a janela está sem o quadro do DWM: também no arrastar, por fora do WM_NCPAINT
            0x00AE | 0x00AF if CANTOS.get().2 != 0 => return LRESULT(0),
            WM_NCPAINT if CANTOS.get().2 != 0 => return LRESULT(0),
            WM_NCACTIVATE if CANTOS.get().2 != 0 => return DefWindowProcW(h, m, w_, LPARAM(-1)),
            WM_NCHITTEST => return hit_test_nc(h, l),
            WM_NCLBUTTONDBLCLK if w_.0 == HTCAPTION as usize => ampliacao::alternar(h), // a mesma animação do botão verde
            WM_GETMINMAXINFO => {
                let s = scale();
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (320.0 * s) as i32, y: (160.0 * s) as i32 };
            }
            WM_SIZE => {
                if let Some(r) = &a().hrt {
                    let _ = r.Resize(&D2D_SIZE_U { width: loword(l.0 as usize), height: hiword(l.0 as usize) });
                }
                comum::squircle::recorte_win10(h, cantos_win10(), &mut *CANTOS.get());
                if a().scr.cols > 0 {
                    apply_size();
                }
                invalidate();
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                a().rt = None;
                a().hrt = None;
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(h, &mut ps);
                if a().foto.is_none() {
                    render();
                }
                let _ = EndPaint(h, &ps);
            }
            WM_ACTIVATE => {
                a().active = loword(w_.0) != WA_INACTIVE || a().foto.is_some();
                invalidate();
                sombra_update();
            }
            WM_WINDOWPOSCHANGED => {
                sombra_update();
                return DefWindowProcW(h, m, w_, l); // WM_SIZE e WM_MOVE
            }
            WM_TERM_OUTPUT => {
                let chunk = {
                    let mut o = OUT.lock().unwrap();
                    OUT_POSTED.store(false, Ordering::SeqCst);
                    std::mem::take(&mut *o)
                };
                let before = a().scr.cwd.clone();
                let hb = a().scr.history.len();
                feed(&chunk);
                if !a().reply.is_empty() {
                    let r = std::mem::take(&mut a().reply);
                    send(r.as_bytes());
                }
                if a().view > 0 {
                    // olhando o histórico: fica parado
                    a().view = hist_count().min(a().view + (a().scr.history.len() as i32 - hb as i32));
                }
                if a().scr.cwd != before {
                    set_title();
                }
                invalidate();
            }
            WM_TERM_EXIT => {
                let _ = DestroyWindow(h); // como no Mac: fecha se o shell saiu bem
            }
            WM_FOTO_CMD => {
                feed(FOTO_SESSAO.as_bytes());
                a().reply.clear();
                set_title();
                invalidate();
                SetTimer(h, 9, 300, None);
            }
            WM_TIMER if w_.0 == 9 => {
                let _ = KillTimer(h, 9);
                let p = a().foto.clone().unwrap();
                foto_salvar(&p);
                let _ = DestroyWindow(h);
            }
            WM_CHAR => {
                let c = w_.0 as u16;
                if COME_CHAR.swap(false, Ordering::Relaxed) && c < 32 {
                    return LRESULT(0);
                }
                if app2d::key_down(VK_CONTROL.0) && app2d::key_down(VK_SHIFT.0) && c < 32 {
                    return LRESULT(0); // atalhos já tratados
                }
                a().has_sel = false;
                a().view = 0;
                if (0xD800..=0xDBFF).contains(&c) {
                    a().high = c;
                    return LRESULT(0);
                }
                let s = if (0xDC00..=0xDFFF).contains(&c) && a().high != 0 {
                    let hi = std::mem::take(&mut a().high);
                    String::from_utf16_lossy(&[hi, c])
                } else if c == 0x08 {
                    send(b"\x7f"); // Backspace
                    invalidate();
                    return LRESULT(0);
                } else {
                    String::from_utf16_lossy(&[c])
                };
                send(s.as_bytes());
                invalidate();
            }
            WM_SYSCHAR => {
                let s = String::from_utf16_lossy(&[w_.0 as u16]);
                send(format!("\x1b{s}").as_bytes()); // Alt+tecla
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = w_.0 as u16;
                if vk == VK_F4.0 && app2d::key_down(VK_MENU.0) {
                    return DefWindowProcW(h, m, w_, l);
                }
                COME_CHAR.store(false, Ordering::Relaxed);
                if special_key(vk) {
                    if (0x41..=0x5A).contains(&vk) && app2d::key_down(VK_CONTROL.0) {
                        COME_CHAR.store(true, Ordering::Relaxed); // o WM_CHAR desse atalho não vai ao shell
                    }
                    if vk != VK_PRIOR.0 && vk != VK_NEXT.0 {
                        a().view = 0;
                    }
                    invalidate();
                    return LRESULT(0);
                }
                return DefWindowProcW(h, m, w_, l);
            }
            WM_MOUSEWHEEL => {
                let lines = (wheel_delta(w_) / 120.0) as i32 * 3;
                if a().scr.use_alt {
                    let up = lines > 0;
                    let seq: &[u8] = match (up, a().scr.app_cursor) {
                        (true, true) => b"\x1bOA",
                        (true, false) => b"\x1b[A",
                        (false, true) => b"\x1bOB",
                        (false, false) => b"\x1b[B",
                    };
                    for _ in 0..lines.abs() {
                        send(seq);
                    }
                    return LRESULT(0);
                }
                a().view = (a().view + lines).clamp(0, hist_count());
                invalidate();
            }
            WM_LBUTTONDOWN => {
                let s = scale();
                let (x, y) = (get_x_lparam(l) as f32 / s, get_y_lparam(l) as f32 / s);
                if y < TITLE_H {
                    for k in 0..3 {
                        if (x - (19.0 + k as f32 * 23.0)).abs() <= 9.0 && (y - TITLE_H / 2.0).abs() <= 9.0 {
                            match k {
                                0 => {
                                    let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                                }
                                1 => {
                                    let _ = ShowWindow(h, SW_MINIMIZE);
                                }
                                _ => ampliacao::alternar(h),
                            }
                            return LRESULT(0);
                        }
                    }
                    return LRESULT(0);
                }
                let c = cell_at(get_x_lparam(l), get_y_lparam(l));
                a().sel_a = c;
                a().sel_b = c;
                a().selecting = true;
                a().has_sel = false;
                SetCapture(h);
                invalidate();
            }
            WM_LBUTTONDBLCLK => {
                // duas vezes: seleciona a palavra
                let p = cell_at(get_x_lparam(l), get_y_lparam(l));
                let Some(ln_) = line_at(p.y) else { return LRESULT(0) };
                let word = |c: i32| c >= 0 && (c as usize) < ln_.len() && !matches!(ln_[c as usize].ch, ' ' | '"' | '\'' | '(' | ')');
                let mut x1 = p.x.min(ln_.len() as i32 - 1);
                let mut x2 = x1;
                if !word(x1) {
                    return LRESULT(0);
                }
                while word(x1 - 1) {
                    x1 -= 1;
                }
                while word(x2 + 1) {
                    x2 += 1;
                }
                a().sel_a = POINT { x: x1, y: p.y };
                a().sel_b = POINT { x: x2 + 1, y: p.y };
                a().has_sel = true;
                invalidate();
            }
            WM_MOUSEMOVE => {
                let s = scale();
                let (x, y) = (get_x_lparam(l) as f32 / s, get_y_lparam(l) as f32 / s);
                let hl = y < TITLE_H && x < 84.0;
                ampliacao::verde(h, hl && (58.0..81.0).contains(&x));
                if hl != a().hover_lights {
                    a().hover_lights = hl;
                    invalidate();
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                if a().selecting {
                    a().sel_b = cell_at(get_x_lparam(l), get_y_lparam(l));
                    a().has_sel = a().sel_a.x != a().sel_b.x || a().sel_a.y != a().sel_b.y;
                    invalidate();
                }
            }
            WM_MOUSELEAVE => {
                ampliacao::verde(h, false);
                if a().hover_lights {
                    a().hover_lights = false;
                    invalidate();
                }
            }
            WM_LBUTTONUP => {
                if a().selecting {
                    a().selecting = false;
                    let _ = ReleaseCapture();
                }
            }
            WM_RBUTTONUP => context_menu(to_screen_pt(h, get_x_lparam(l), get_y_lparam(l))),
            WM_SETCURSOR => {
                if loword(l.0 as usize) == HTCLIENT {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let _ = ScreenToClient(h, &mut p);
                    SetCursor(LoadCursorW(None, if p.y as f32 / scale() >= TITLE_H { IDC_IBEAM } else { IDC_ARROW }).unwrap_or_default());
                    return LRESULT(1);
                }
                return DefWindowProcW(h, m, w_, l);
            }
            WM_DESTROY => {
                if !a().pc.is_invalid() {
                    ClosePseudoConsole(a().pc);
                    a().pc = HPCON::default();
                }
                if !a().proc_.is_invalid() {
                    let _ = TerminateProcess(a().proc_, 0);
                }
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}
fn to_screen_pt(h: HWND, x: i32, y: i32) -> POINT {
    let mut p = POINT { x, y };
    unsafe {
        let _ = ClientToScreen(h, &mut p);
    }
    p
}

/// ícone da janela a partir do PNG (como o PackIcon do C++)
fn pack_icon(png: &std::path::Path, px: u32) -> HICON {
    (|| -> Result<HICON> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let p = wz(&png.to_string_lossy());
            let dec = wic.CreateDecoderFromFilename(pc(&p), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let fr = dec.GetFrame(0)?;
            let scl = wic.CreateBitmapScaler()?;
            scl.Initialize(&fr, px, px, WICBitmapInterpolationModeFant)?;
            let cv = wic.CreateFormatConverter()?;
            cv.Initialize(&scl, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let mut bits = vec![0u8; (px * px * 4) as usize];
            cv.CopyPixels(std::ptr::null(), px * 4, &mut bits)?;
            let color = CreateBitmap(px as i32, px as i32, 1, 32, Some(bits.as_ptr() as *const c_void));
            let mask = CreateBitmap(px as i32, px as i32, 1, 1, None);
            let ii = ICONINFO { fIcon: TRUE, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
            let ic = CreateIconIndirect(&ii);
            let _ = DeleteObject(mask);
            let _ = DeleteObject(color);
            ic
        }
    })()
    .unwrap_or_default()
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    let foto = arg_valor("--foto");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut is_cmd, mut start, mut run) = (false, String::new(), String::new());
    let mut i = 0;
    while i < args.len() {
        let x = args[i].to_lowercase();
        if x == "--cmd" {
            is_cmd = true;
        } else if x == "--pasta" && i + 1 < args.len() {
            i += 1;
            start = args[i].clone();
        } else if x == "--executar" && i + 1 < args.len() {
            i += 1;
            run = args[i].clone();
        } else if x == "--foto" {
            i += 1;
        } else if !x.starts_with('-') {
            start = args[i].clone();
        }
        i += 1;
    }
    while start.ends_with('"') {
        start.pop();
    }
    if start.is_empty() {
        start = std::env::var("USERPROFILE").unwrap_or_default();
    }
    // fontes: a do Mac se houver; célula = largura do "M" e altura da linha
    let pick = |nomes: &[&str], def: &str| nomes.iter().find(|n| app2d::has_font(n)).map(|n| n.to_string()).unwrap_or(def.to_string());
    let mono = pick(&["SF Mono", "Menlo", "Cascadia Mono", "Consolas"], "Consolas");
    let ui = pick(&["SF Pro Text", "Inter", "Segoe UI Variable Text"], "Segoe UI");
    let mk = |fam: &str, sz: f32, wt: DWRITE_FONT_WEIGHT| {
        let f = cjk::format_ltr(dw(), fam, wt, DWRITE_FONT_STYLE_NORMAL, sz, "pt-br").expect("fonte"); // terminal: sempre da esquerda para a direita
        unsafe {
            let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        f
    };
    let px = FONT_PT * 96.0 / 72.0;
    let tf_mono = mk(&mono, px, DWRITE_FONT_WEIGHT_NORMAL);
    let tf_title = mk(&ui, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    unsafe {
        let _ = tf_title.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    }
    let (mut cw, mut chh, mut base) = (7.0, 15.0, 12.0);
    unsafe {
        if let Ok(l) = dw().CreateTextLayout(&w("MMMMMMMMMM"), &tf_mono, 1000.0, 100.0) {
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            cw = m.widthIncludingTrailingWhitespace / 10.0;
            chh = m.height.ceil();
            let mut lm = [DWRITE_LINE_METRICS::default()];
            let mut n = 0;
            if l.GetLineMetrics(Some(&mut lm), &mut n).is_ok() {
                base = lm[0].baseline;
            }
        }
    }
    *A.get() = Some(App {
        hwnd: HWND::default(),
        scr: Screen { cwd: start.clone(), ..Default::default() },
        ps: Parser::default(),
        reply: String::new(),
        rt: None,
        hrt: None,
        tf_mono_b: mk(&mono, px, DWRITE_FONT_WEIGHT_BOLD),
        tf_mono,
        tf_title,
        cw,
        ch: chh,
        base,
        active: true,
        hover_lights: false,
        shown: false,
        view: 0,
        selecting: false,
        has_sel: false,
        sel_a: POINT::default(),
        sel_b: POINT::default(),
        is_cmd,
        shell_name: "powershell".into(),
        run,
        pc: HPCON::default(),
        in_write: HANDLE::default(),
        proc_: HANDLE::default(),
        high: 0,
        foto: foto.clone(),
    });
    unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let png = install_dir().join("icones").join("sequoia").join("Terminal.png");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hi,
            hCursor: LoadCursorW(None, IDC_IBEAM).unwrap_or_default(),
            hIcon: pack_icon(&png, 48),
            hIconSm: pack_icon(&png, 16),
            lpszClassName: w!("TerminalMacJanela"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        // 80×24, como o Terminal abre, em cascata se já houver outra janela
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let sc = dx as f32 / 96.0;
        let ww = ((80.0 * cw + 2.0 * PAD_X + 6.0) * sc).ceil() as i32;
        let hh = ((24.0 * chh + TITLE_H + 2.0 * PAD_Y) * sc).ceil() as i32;
        let mut x = (mi.rcWork.left + mi.rcWork.right - ww) / 2;
        let mut y = mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top - hh) / 3;
        let mut outras = 0;
        let mut o = FindWindowW(w!("TerminalMacJanela"), None).unwrap_or_default();
        while !o.0.is_null() {
            outras += 1;
            o = FindWindowExW(None, o, w!("TerminalMacJanela"), None).unwrap_or_default();
        }
        x += outras * (22.0 * sc) as i32;
        y += outras * (22.0 * sc) as i32;
        a().scr.init(80, 24);
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("TerminalMacJanela"), w!("Terminal"), WS_OVERLAPPEDWINDOW, x, y, ww, hh, None, None, hi, None) else { std::process::exit(1) };
        a().hwnd = h;
        app2d::s().wnd = h;
        JANELA.store(h.0 as isize, Ordering::SeqCst);
        if foto.is_none() {
            ampliacao::janela(h); // abrir e fechar animados (o Shell anima)
            let cloak = BOOL(1);
            let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &cloak as *const _ as *const c_void, 4);
        }
        let dm = BOOL(1);
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &dm as *const _ as *const c_void, 4);
        let border = app2d::colorref(88, 88, 92);
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &border as *const _ as *const c_void, 4);
        let mg = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 };
        let _ = DwmExtendFrameIntoClientArea(h, &mg);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        apply_size();
        if foto.is_some() {
            // a foto não abre shell nenhum (nada de histórico gravado, nada da pasta da pessoa): só a sessão de exemplo
            a().scr.cwd = FOTO_PASTA.into();
        } else if !start_shell(&start, a().scr.cols, a().scr.rows) {
            message_box(&tr("Não foi possível abrir o shell."), &tr("Terminal"), MB_ICONERROR);
            std::process::exit(1);
        }
        set_title();
        if foto.is_some() {
            // teste: a janela não aparece; a sessão de exemplo entra logo depois
            let _ = SetTimer(h, 8, 300, Some(foto_cmd));
        } else {
            let _ = ShowWindow(h, SW_SHOWNORMAL);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
extern "system" fn foto_cmd(h: HWND, _: u32, id: usize, _: u32) {
    unsafe {
        let _ = KillTimer(h, id);
        let _ = PostMessageW(h, WM_FOTO_CMD, WPARAM(0), LPARAM(0));
    }
}
