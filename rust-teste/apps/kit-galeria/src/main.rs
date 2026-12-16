//! Galeria do kit de componentes (comum::kit): cada controle no tema atual, com o ponteiro e o clique funcionando.
//! Serve de teste visual (`--foto arquivo.png`) e de exemplo para quem for usar o kit num app novo.
#![windows_subsystem = "windows"]

use comum::app2d::{self, *};
use comum::kit::{self, Botao, Papel};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

#[derive(Default)]
struct St {
    ligado: bool,
    caixa: bool,
    seg: usize,
    prog: f32,
    hover: i32,
    segs: Vec<RectF>,
}
static A: Global<Option<St>> = Global::new(None);
fn a() -> &'static mut St {
    A.get().as_mut().unwrap()
}

const BTNS: [(&str, Papel); 4] = [("Principal", Papel::Principal), ("Normal", Papel::Normal), ("Perigo", Papel::Perigo), ("Cancelar", Papel::Normal)];
fn r_botao(i: usize) -> RectF {
    rf(24.0, 64.0 + i as f32 * 40.0, 164.0, 92.0 + i as f32 * 40.0)
}
fn r_interruptor() -> RectF {
    rf(220.0, 64.0, 258.0, 86.0)
}
fn r_caixa() -> Ponto {
    pt(230.0, 112.0)
}
fn r_seg() -> RectF {
    rf(204.0, 144.0, 404.0, 170.0)
}
fn r_prog() -> RectF {
    rf(204.0, 200.0, 404.0, 205.0)
}

fn paint() {
    if !begin_paint() {
        return;
    }
    let escuro = dark();
    let fundo = if escuro { rgb(30, 30, 32, 1.0) } else { rgb(246, 246, 247, 1.0) };
    let tinta = if escuro { rgb(255, 255, 255, 0.9) } else { rgb(0, 0, 0, 0.85) };
    clear(fundo);
    let t = fmt_wa(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    let n = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    text(&tr("Kit de componentes"), &fmt_wa(16.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING), rf(24.0, 18.0, 400.0, 44.0), tinta);
    for (i, (nome, papel)) in BTNS.iter().enumerate() {
        Botao::novo(r_botao(i), &tr(nome), *papel).hover(a().hover == i as i32).ativo(i != 3).desenhar();
    }
    text(&tr("Interruptor"), &n, rf(270.0, 62.0, 404.0, 88.0), tinta);
    kit::interruptor(r_interruptor(), a().ligado, true);
    kit::caixa(r_caixa(), a().caixa, true);
    text(&tr("Caixa de seleção"), &n, rf(246.0, 100.0, 404.0, 124.0), tinta);
    a().segs = kit::segmentos(1, r_seg(), &["Dia", "Semana", "Mês"], a().seg);
    text(&tr("Progresso (clique)"), &t, rf(204.0, 176.0, 404.0, 198.0), tinta);
    kit::progresso(r_prog(), a().prog);
    kit::campo_busca(rf(204.0, 216.0, 404.0, 242.0), "", &tr("Buscar"), false);
    kit::cartao(rf(24.0, 250.0, 404.0, 282.0), 10.0);
    end_paint();
}

fn alvo(x: f32, y: f32) -> i32 {
    for i in 0..BTNS.len() {
        if in_rect(&r_botao(i), x, y) {
            return i as i32;
        }
    }
    if in_rect(&r_interruptor(), x, y) {
        return 10;
    }
    if in_rect(&inflate(rf(r_caixa().x, r_caixa().y, r_caixa().x, r_caixa().y), 9.0), x, y) {
        return 11;
    }
    for (i, r) in a().segs.iter().enumerate() {
        if in_rect(r, x, y) {
            return 20 + i as i32;
        }
    }
    if in_rect(&inflate(r_prog(), 6.0), x, y) {
        return 30;
    }
    -1
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let s_ = sc();
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => on_size(l),
            WM_DPICHANGED => on_dpi(w_, l),
            WM_SETTINGCHANGE => invalidate(),
            WM_MOUSEMOVE => {
                let k = alvo(get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                if k != a().hover {
                    a().hover = k;
                    invalidate();
                }
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                match alvo(x, y) {
                    10 => a().ligado = !a().ligado,
                    11 => a().caixa = !a().caixa,
                    k @ 20..=29 => a().seg = (k - 20) as usize,
                    30 => a().prog = ((x - r_prog().left) / (r_prog().right - r_prog().left)).clamp(0.0, 1.0),
                    _ => {}
                }
                invalidate();
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    *A.get() = Some(St { ligado: true, prog: 0.6, hover: -1, ..Default::default() });
    let Some(h) = create_main("KitGaleriaJanela", &tr("Galeria do kit"), proc_, 430, 330) else { std::process::exit(1) };
    show(h, SW_SHOWNORMAL);
    std::process::exit(app2d::run());
}
