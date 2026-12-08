//! comum/vidro.h: a borda do Liquid Glass desenhada em D2D (borda escurecida + brilho especular nos cantos). O Shell
//! (shell/src/vidro.rs) e o menu de contexto usam a mesma.
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::*;

/// GitHub #3: força do contorno do Liquid Glass (vidro_contorno, 0 a 200 %; 100 = o desenho original), em bits de f32.
/// u32::MAX = ainda não lido: o primeiro uso lê o ajustes.txt; o Shell atualiza a cada ShellAjustesMudaram
/// (backdrop::reload) e o Ajustes quando o controle muda.
static CONTORNO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
fn contorno_de(v: &str) -> f32 {
    v.trim().trim_end_matches('%').parse::<f32>().unwrap_or(100.0).clamp(0.0, 200.0) / 100.0
}
/// o fator do contorno (0..2) que todo desenho do aro do Liquid Glass multiplica
pub fn contorno() -> f32 {
    let v = CONTORNO.load(std::sync::atomic::Ordering::Relaxed);
    if v != u32::MAX {
        return f32::from_bits(v);
    }
    let f = contorno_de(&crate::ajustes::setting("vidro_contorno", "100"));
    CONTORNO.store(f.to_bits(), std::sync::atomic::Ordering::Relaxed);
    f
}
/// novo valor de vidro_contorno ("0".."200")
pub fn set_contorno(v: &str) {
    CONTORNO.store(contorno_de(v).to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// clara: o vidro "clear" (Central, cartões, botões): sem a borda escura, fio branco em volta; senão o "regular".
/// spec: força do brilho dos cantos; lx, ly: a luz seguindo o ponteiro (0..1; < 0 = canto de cima à esquerda)
pub unsafe fn borda(rt: &ID2D1RenderTarget, r: RectF, rad: f32, px: f32, dark: bool, k: f32, clara: bool, spec: f32, lx: f32, ly: f32) {
    let k = k * contorno(); // vidro_contorno (GitHub #3)
    if r.right - r.left < 4.0 || r.bottom - r.top < 4.0 || k <= 0.001 {
        return;
    }
    let rrect = |inn: f32| rr(rf(r.left + inn, r.top + inn, r.right - inn, r.bottom - inn), (rad - inn).max(0.0), (rad - inn).max(0.0));
    if !clara {
        if let Ok(line) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, (if dark { 0.30 } else { 0.10 }) * k), None) {
            rt.DrawRoundedRectangle(&rrect(0.5 * px), &line, px, None); // borda escurecida
        }
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let span = w.min(h) * 0.5 + w.max(h) * 0.18; // até onde o brilho de cada canto chega
    let gain = (if dark { 0.75 } else { 0.95 }) * k;
    // Issue #304: a coleção de paradas do degradê (uma textura na placa de vídeo) era criada de novo a cada borda, duas
    // por peça e por quadro: com os ícones de vidro dos Ajustes a rolagem engasgava. Agora é uma só por alvo de desenho
    // (por thread), com alfa 1; a força de cada canto vai na opacidade do pincel.
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(ID2D1RenderTarget, ID2D1GradientStopCollection)>> = const { std::cell::RefCell::new(None) };
    }
    let sc = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.as_ref().map(|(r0, _)| r0 != rt).unwrap_or(true) {
            let st = [
                D2D1_GRADIENT_STOP { position: 0.0, color: col(1.0, 1.0, 1.0, 1.0) },
                D2D1_GRADIENT_STOP { position: 0.45, color: col(1.0, 1.0, 1.0, 0.28) },
                D2D1_GRADIENT_STOP { position: 1.0, color: col(1.0, 1.0, 1.0, 0.0) },
            ];
            *c = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok().map(|s| (rt.clone(), s));
        }
        c.as_ref().map(|(_, s)| s.clone())
    });
    let corner = |x0: f32, y0: f32, x1: f32, y1: f32, a: f32| -> Option<(ID2D1LinearGradientBrush, f32)> {
        let sc = sc.as_ref()?;
        let lp = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt(x0, y0), endPoint: pt(x1, y1) };
        rt.CreateLinearGradientBrush(&lp, None, sc).ok().map(|b| (b, a))
    };
    let d = span / std::f32::consts::SQRT_2;
    // de onde a luz vem: o canto de cima à esquerda, ou o lado do ponteiro (a de preenchimento fica no oposto)
    let (kx, ky, ux, uy);
    if lx >= 0.0 && ly >= 0.0 {
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        let (vx, vy) = ((lx - 0.5) * w, (ly - 0.5) * h);
        let len = (vx * vx + vy * vy).sqrt();
        if len > 0.5 {
            ux = -vx / len;
            uy = -vy / len;
        } else {
            ux = 0.70711;
            uy = 0.70711;
        }
        kx = cx - ux * (w / 2.0);
        ky = cy - uy * (h / 2.0);
    } else {
        ux = 0.70711;
        uy = 0.70711;
        kx = r.left;
        ky = r.top;
    }
    let lit = if spec > 0.001 { corner(kx, ky, kx + ux * d, ky + uy * d, 0.42 * gain * spec) } else { None };
    let (bx, by) = (2.0 * ((r.left + r.right) / 2.0) - kx, 2.0 * ((r.top + r.bottom) / 2.0) - ky);
    let back = if spec > 0.001 { corner(bx, by, bx - ux * d, by - uy * d, 0.20 * gain * spec) } else { None };
    // dois aros de 1 px: o fio nítido e um resto bem fraco do brilho
    for i in 0..2 {
        let inn = (1.0 + i as f32) * px;
        let a = if i == 0 { 0.85 } else { 0.10 };
        let rr_ = rrect(inn);
        if let Some((l, la)) = &lit {
            l.SetOpacity((a * la).min(1.0));
            rt.DrawRoundedRectangle(&rr_, l, px, None);
        }
        if let Some((b, ba)) = &back {
            b.SetOpacity((a * ba).min(1.0));
            rt.DrawRoundedRectangle(&rr_, b, px, None);
        }
    }
    // fio bem fraco em volta toda (o vidro nunca fica sem borda nos lados)
    let a = (if clara {
        if dark {
            0.24
        } else {
            0.42
        }
    } else if dark {
        0.16
    } else {
        0.22
    }) * k;
    if let Ok(amb) = rt.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, a), None) {
        rt.DrawRoundedRectangle(&rrect(px), &amb, px, None);
    }
}
