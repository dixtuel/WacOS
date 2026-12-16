//! Porte de src\comum\simbolos.h: SF Symbols (icones\simbolos\*.svg, um caminho só com M L Q Z e Y invertido)
//! viram ID2D1PathGeometry (com cache) e são preenchidos na cor do pincel, centralizados na caixa.

use std::collections::HashMap;
use std::path::PathBuf;

use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::{mat, pt, Global, RectF};

struct Sym {
    geo: ID2D1PathGeometry,
}

static DIR: Global<Option<PathBuf>> = Global::new(None);
static CACHE: Global<Option<HashMap<(usize, String), Option<Sym>>>> = Global::new(None);

/// pasta com os .svg (padrão: icones\simbolos da instalação)
pub fn dir() -> PathBuf {
    DIR.get().get_or_insert_with(|| crate::install_dir().join("icones").join("simbolos")).clone()
}
pub fn set_dir(p: PathBuf) {
    *DIR.get() = Some(p);
}

fn attr(t: &str, chave: &str) -> f32 {
    t.find(chave)
        .map(|p| {
            let s = &t[p + chave.len()..];
            let fim = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(s.len());
            s[..fim].parse().unwrap_or(0.0)
        })
        .unwrap_or(0.0)
}

unsafe fn carregar(f: &ID2D1Factory, nome: &str) -> Option<Sym> {
    carregar_parte(f, nome, &[], None)
}

/// `secundarias`: índices das figuras (cada "M") que formam a camada secundária do símbolo. `parte`: None = tudo,
/// Some(false) = só a camada principal, Some(true) = só a secundária. Os furos ficam na mesma camada da forma deles.
unsafe fn carregar_parte(f: &ID2D1Factory, nome: &str, secundarias: &[usize], parte: Option<bool>) -> Option<Sym> {
    let t = std::fs::read_to_string(dir().join(format!("{nome}.svg"))).ok()?;
    let w = attr(&t, "width='");
    let h = attr(&t, "height='");
    let d = t.find(" d='")?;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let fim = t[d + 4..].find('\'')? + d + 4;
    let path = &t[d + 4..fim];
    let geo = f.CreatePathGeometry().ok()?;
    let sink = geo.Open().ok()?;
    sink.SetFillMode(D2D1_FILL_MODE_WINDING);
    let b = path.as_bytes();
    let mut i = 0usize;
    let num = |i: &mut usize| -> f32 {
        while *i < b.len() && matches!(b[*i], b' ' | b',' | b'\n' | b'\r' | b'\t') {
            *i += 1;
        }
        let ini = *i;
        if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') {
            *i += 1;
        }
        while *i < b.len() && (b[*i].is_ascii_digit() || b[*i] == b'.' || b[*i] == b'e' || b[*i] == b'E') {
            *i += 1;
        }
        path[ini..*i].parse().unwrap_or(0.0)
    };
    let ponto = |i: &mut usize| {
        let x = num(i);
        let y = num(i);
        pt(x, h - y)
    };
    let mut aberto = false;
    // figura atual (-1 antes do primeiro M) e se ela entra nesta parte; as fora pulam os números (o `_` anda um a um)
    let mut fig: i32 = -1;
    let mut usa = true;
    while i < b.len() {
        match b[i] {
            b'M' => {
                i += 1;
                if aberto {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    aberto = false;
                }
                fig += 1;
                usa = parte.map_or(true, |s| secundarias.contains(&(fig as usize)) == s);
                if usa {
                    sink.BeginFigure(ponto(&mut i), D2D1_FIGURE_BEGIN_FILLED);
                    aberto = true;
                }
            }
            b'L' | b'Q' if !usa => i += 1,
            b'L' => {
                i += 1;
                sink.AddLine(ponto(&mut i));
            }
            b'Q' => {
                i += 1;
                let a = ponto(&mut i);
                let c = ponto(&mut i);
                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: a, point2: c });
            }
            b'Z' => {
                i += 1;
                if aberto {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                }
                aberto = false;
            }
            _ => i += 1,
        }
    }
    if aberto {
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
    }
    sink.Close().ok()?;
    Some(Sym { geo })
}

/// Desenha o símbolo centralizado em `caixa` (mantendo a proporção). false se o .svg não existir.
/// a largura do símbolo que o `draw` desenha com a altura `h` (a caixa justa, sem sobra dos lados); None sem o .svg
pub unsafe fn largura(f: &ID2D1Factory, nome: &str, h: f32) -> Option<f32> {
    let chave = (f.as_raw() as usize, nome.to_string());
    let cache = CACHE.get().get_or_insert_with(HashMap::new);
    let s = cache.entry(chave).or_insert_with(|| carregar(f, nome));
    let g = s.as_ref()?.geo.GetBounds(None).ok()?;
    Some((g.right - g.left).max(1.0) * h / (g.bottom - g.top).max(1.0))
}
pub unsafe fn draw(rt: &ID2D1RenderTarget, nome: &str, caixa: RectF, b: &ID2D1Brush) -> bool {
    if nome.is_empty() {
        return false;
    }
    let Ok(f) = rt.GetFactory() else { return false };
    // uma geometria por fábrica (geometria de uma fábrica não serve em outra)
    let chave = (f.as_raw() as usize, nome.to_string());
    let cache = CACHE.get().get_or_insert_with(HashMap::new);
    let s = cache.entry(chave).or_insert_with(|| carregar(&f, nome));
    let Some(s) = s else { return false };
    let Ok(g) = s.geo.GetBounds(None) else { return false };
    let gw = (g.right - g.left).max(1.0);
    let gh = (g.bottom - g.top).max(1.0);
    let bw = caixa.right - caixa.left;
    let bh = caixa.bottom - caixa.top;
    let k = (bw / gw).min(bh / gh);
    let x = caixa.left + (bw - gw * k) / 2.0 - g.left * k;
    let y = caixa.top + (bh - gh * k) / 2.0 - g.top * k;
    let mut old = mat::ident();
    rt.GetTransform(&mut old);
    let m = mat::mul(&mat::mul(&mat::scale(k, k, 0.0, 0.0), &mat::trans(x, y)), &old);
    rt.SetTransform(&m);
    rt.FillGeometry(&s.geo, b, None);
    rt.DrawGeometry(&s.geo, b, 1.0, None);
    rt.SetTransform(&old);
    true
}

/// (fábrica, nome, camada secundária?, quais figuras são secundárias): o ícone do volume muda as figuras apagadas
static CACHE_PARTES: Global<Option<HashMap<(usize, String, bool, Vec<usize>), Option<Sym>>>> = Global::new(None);

/// Como `draw`, mas em camadas, como a renderização "hierárquica" dos SF Symbols: as figuras de `secundarias` saem com
/// `opacidade2` (o resto, cheio). Centraliza pelo símbolo inteiro, para não mudar de lugar em relação ao `draw`.
/// Pedido no Discord (Central de Controle): no Mac os símbolos têm partes mais apagadas (timer, ondas do som...).
/// como `draw`, com o contorno engrossado `peso` px (na tela) de cada lado: deixa um símbolo regular semibold
pub unsafe fn draw_peso(rt: &ID2D1RenderTarget, nome: &str, caixa: RectF, b: &ID2D1Brush, peso: f32) -> bool {
    if nome.is_empty() {
        return false;
    }
    let Ok(f) = rt.GetFactory() else { return false };
    let chave = (f.as_raw() as usize, nome.to_string());
    let cache = CACHE.get().get_or_insert_with(HashMap::new);
    let s = cache.entry(chave).or_insert_with(|| carregar(&f, nome));
    let Some(s) = s else { return false };
    let Ok(g) = s.geo.GetBounds(None) else { return false };
    let gw = (g.right - g.left).max(1.0);
    let gh = (g.bottom - g.top).max(1.0);
    let bw = caixa.right - caixa.left;
    let bh = caixa.bottom - caixa.top;
    let k = (bw / gw).min(bh / gh);
    let x = caixa.left + (bw - gw * k) / 2.0 - g.left * k;
    let y = caixa.top + (bh - gh * k) / 2.0 - g.top * k;
    let mut old = mat::ident();
    rt.GetTransform(&mut old);
    let m = mat::mul(&mat::mul(&mat::scale(k, k, 0.0, 0.0), &mat::trans(x, y)), &old);
    rt.SetTransform(&m);
    rt.FillGeometry(&s.geo, b, None);
    // a largura do traço está nas unidades do SVG: 2 * peso / k dá `peso` px de cada lado na tela
    rt.DrawGeometry(&s.geo, b, 1.0 + 2.0 * peso / k, None);
    rt.SetTransform(&old);
    true
}
pub unsafe fn draw_camadas(rt: &ID2D1RenderTarget, nome: &str, caixa: RectF, b: &ID2D1Brush, secundarias: &[usize], opacidade2: f32) -> bool {
    if secundarias.is_empty() || nome.is_empty() {
        return draw(rt, nome, caixa, b);
    }
    let Ok(f) = rt.GetFactory() else { return false };
    let fab = f.as_raw() as usize;
    let cache = CACHE.get().get_or_insert_with(HashMap::new);
    let todo = cache.entry((fab, nome.to_string())).or_insert_with(|| carregar(&f, nome));
    let Some(todo) = todo else { return false };
    let Ok(g) = todo.geo.GetBounds(None) else { return false };
    let gw = (g.right - g.left).max(1.0);
    let gh = (g.bottom - g.top).max(1.0);
    let bw = caixa.right - caixa.left;
    let bh = caixa.bottom - caixa.top;
    let k = (bw / gw).min(bh / gh);
    let x = caixa.left + (bw - gw * k) / 2.0 - g.left * k;
    let y = caixa.top + (bh - gh * k) / 2.0 - g.top * k;
    let partes = CACHE_PARTES.get().get_or_insert_with(HashMap::new);
    let mut old = mat::ident();
    rt.GetTransform(&mut old);
    let m = mat::mul(&mat::mul(&mat::scale(k, k, 0.0, 0.0), &mat::trans(x, y)), &old);
    rt.SetTransform(&m);
    let op0 = b.GetOpacity();
    for sec in [false, true] {
        let p = partes.entry((fab, nome.to_string(), sec, secundarias.to_vec())).or_insert_with(|| carregar_parte(&f, nome, secundarias, Some(sec)));
        if let Some(p) = p {
            b.SetOpacity(op0 * if sec { opacidade2 } else { 1.0 });
            rt.FillGeometry(&p.geo, b, None);
            rt.DrawGeometry(&p.geo, b, 1.0, None);
        }
    }
    b.SetOpacity(op0);
    rt.SetTransform(&old);
    true
}
