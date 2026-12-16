//! siri_ondas.rs: o efeito visual da Siri. É o porte, para Rust e Direct2D, do "ios-siri-animation" (a Siri do iOS 27: o
//! corpo escuro que a mola infla e, dentro dele, quatro fitas coloridas em forma de fuso que se cruzam e brilham). No
//! original é um fragment shader GLSL (Three.js); aqui a mesma conta roda na CPU, num bitmap pequeno (só a faixa das ondas)
//! que o Direct2D desenha por cima do painel da Siri (siri.rs).
//!
//! Como entra no painel (siri.rs): quando a Siri pensa, escuta o microfone ou há uma pergunta sendo digitada, o próprio
//! painel vira o corpo do demo: a mola (rigidez 450, amortecimento 28, a do demo) o deixa preto, mais alto (ganha a faixa
//! de baixo, `ZONA`) e com os cantos mais redondos, e as ondas correm no meio da faixa. Ao terminar, ele volta a ser o
//! painel de vidro. Aqui ficam a conta das ondas e a mola; o preto, a altura e o texto são do siri.rs.
//!
//! Troca o brilho colorido que corria pela borda do painel (siri.rs: `brilho`), que continua no código: com
//! `siri_efeito=classico` no ajustes.txt o brilho antigo volta (padrão: `ondas`).
//!
//! O que veio do shader, com as mesmas contas e os mesmos números:
//! - o fuso: a altura de cada onda vai a zero nas duas pontas (`sin(nx·π)^2.8`) e as pontas somem suavemente (`edgeFade`);
//! - quatro ondas com frequência, amplitude, espessura e fase próprias, e uma respiração lenta na amplitude;
//! - o brilho de cada fita: `pow(espessura / (distância + 0.32·espessura), 1.5)`, somado (luz aditiva);
//! - a entrada em sequência: as ondas aparecem uma depois da outra, saindo de uma amplitude pequena;
//! - o núcleo quente (onde as ondas se cruzam e a densidade passa do limite, a luz vai ao branco);
//! - a paleta "Intelligence" (#002fff, #00ffde, #fa1f1f, #ff930d).
//! O que ficou de fora de propósito: a refração do fundo (no Direct2D não há como ler o que está atrás da janela).
//!
//! Tudo até a marca `// ---- Direct2D` é só `std` (a conta pura, que dá para rodar e testar fora do Windows).

use std::f32::consts::PI;

// ---------------------------------------------------------------- os números do shader (PARAMS de js/main.js)
/// paleta "Intelligence", em RGB 0..1
const CORES: [[f32; 3]; 4] = [[0.0, 0.1843, 1.0], [0.0, 1.0, 0.8706], [0.9804, 0.1216, 0.1216], [1.0, 0.5765, 0.0510]];
const AMP_PESO: [f32; 4] = [1.30, 0.70, 1.22, 0.72];
const ESP_PESO: [f32; 4] = [1.35, 0.72, 1.30, 0.75];
const FASE_PESO: [f32; 4] = [0.00, 0.38, 0.75, 1.15];
const X_SCALE: f32 = 1.6;
/// largura do fuso em relação à "largura atual" (spindleWidth)
const LARG_FUSO: f32 = 2.3;
/// pinTaper: quão afunilado é o fuso
const AFUNILA: f32 = 2.8;
/// edgeFade: as pontas somem nesta fração de cada lado
const BORDA_SUAVE: f32 = 0.42;
const BRILHO: f32 = 1.15;
const NUCLEO_LIMITE: f32 = 7.2;
const NUCLEO_FORCA: f32 = 3.2;
/// phaseDistance e speed
const DIST_FASE: f32 = -4.1;
const VELOCIDADE: f32 = -2.7;
/// introStartAmp: a amplitude de onde cada onda começa a crescer
const AMP_INICIAL: f32 = 0.20;
/// as ondas aparecem em FADE_S e depois crescem em INTRO_S (no demo 0,50 s e 0,65 s)
const FADE_S: f32 = 0.35;
const INTRO_S: f32 = 0.65;
/// a mola de abrir do demo: rigidez 450, amortecimento 28, massa 1
const MOLA_K: f32 = 450.0;
const MOLA_C: f32 = 28.0;

// ---------------------------------------------------------------- as medidas no painel (DIP)
/// amplitude de uma onda de peso 1 e espessura da fita no meio do fuso (no demo: 0.110 e 0.056 da meia largura da ilha;
/// aqui a faixa é bem mais baixa, então os números são os da proporção da altura)
const AMP_DIP: f32 = 6.5;
const ESP_DIP: f32 = 1.9;
/// meia altura da faixa que o bitmap cobre (acima e abaixo do eixo das ondas)
pub const MEIA_ALTURA: f32 = 26.0;
/// a faixa que o painel ganha embaixo, quando vira o corpo preto: as ondas correm no meio dela
pub const ZONA: f32 = 46.0;

#[inline]
fn ss(e0: f32, e1: f32, x: f32) -> f32 {
    // smoothstep do GLSL (também com e0 > e1, como o shader usa nas pontas)
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// uma coluna da faixa: o que cada onda vale naquele x (só depende de x e do tempo, não do y)
#[derive(Clone, Copy, Default)]
struct Coluna {
    viva: bool,
    /// deslocamento vertical do eixo de cada onda
    cy: [f32; 4],
    /// espessura da fita
    esp: [f32; 4],
    /// a máscara das pontas
    mascara: f32,
}

/// Pinta a faixa das ondas em `buf` (BGRA com alfa premultiplicado, `w`×`h` pixels, linhas seguidas).
/// A faixa tem `largura` DIP de largura e 2·`meia_alt` de altura, com o eixo das ondas no meio.
/// `p`: quanto o painel já virou o corpo preto (as ondas só aparecem com ele quase cheio); `ts`: segundos desde que o
/// corpo abriu; `forca`: 0..1 (a luz de tudo); `escuro`: o fundo é escuro (as ondas vão ao branco onde se cruzam; no claro
/// a cor se mantém).
#[allow(clippy::too_many_arguments)]
pub fn pinta(buf: &mut [u8], w: usize, h: usize, largura: f32, meia_alt: f32, p: f32, ts: f32, forca: f32, escuro: bool) {
    debug_assert!(buf.len() >= w * h * 4);
    buf[..w * h * 4].fill(0);
    if w == 0 || h == 0 || forca <= 0.0 {
        return;
    }
    let lw = largura / LARG_FUSO; // a "largura atual" do shader
    let aparece = ss(0.0, 1.0, ts / FADE_S) * ss(0.55, 0.95, p); // u_waveFade: depois que o corpo abre
    let intro = ((ts - FADE_S) / INTRO_S).clamp(0.0, 1.0); // u_waveIntro
    let tt = VELOCIDADE * ts; // u_time
    let luz = BRILHO * aparece * forca;
    if luz <= 0.0 {
        return;
    }
    // quanto cada onda já entrou (a entrada é escalonada: uma depois da outra)
    let mut prog = [0f32; 4];
    for (i, pr) in prog.iter_mut().enumerate() {
        let ini = i as f32 / 3.0 * 0.42;
        let raw = ((intro - ini) / 0.58).clamp(0.0, 1.0);
        *pr = raw * raw * (3.0 - 2.0 * raw);
    }
    let mut cols = vec![Coluna::default(); w];
    for (px, c) in cols.iter_mut().enumerate() {
        let x = ((px as f32 + 0.5) / w as f32 - 0.5) * largura;
        let nx = x / largura + 0.5;
        if nx <= 0.0 || nx >= 1.0 {
            continue;
        }
        let env = (nx * PI).sin().max(0.0).powf(AFUNILA);
        c.mascara = ss(0.0, BORDA_SUAVE, nx) * ss(1.0, 1.0 - BORDA_SUAVE, nx);
        if env < 1e-4 || c.mascara < 1e-4 {
            continue;
        }
        let ang = x / lw * X_SCALE; // baseAngle
        for i in 0..4 {
            let resp = 1.0 + 0.12 * (tt * 1.5 + i as f32 * 1.3).sin(); // dynamicHarmonic
            let amp = lerp(AMP_INICIAL, AMP_PESO[i] * resp, prog[i]) * AMP_DIP * env;
            let fase = DIST_FASE * FASE_PESO[i] * prog[i];
            c.cy[i] = (ang + tt + fase).sin() * amp;
            c.esp[i] = ESP_DIP * env * lerp(1.0, ESP_PESO[i], prog[i]);
        }
        c.viva = true;
    }
    for py in 0..h {
        let y = ((py as f32 + 0.5) / h as f32 - 0.5) * 2.0 * meia_alt;
        // as pontas de cima e de baixo da faixa apagam, para a luz não terminar numa linha reta
        let janela = 1.0 - ss(0.55 * meia_alt, meia_alt, y.abs());
        if janela <= 0.0 {
            continue;
        }
        let linha = &mut buf[py * w * 4..(py + 1) * w * 4];
        for (px, c) in cols.iter().enumerate() {
            if !c.viva {
                continue;
            }
            let (mut r, mut g, mut b) = (0f32, 0f32, 0f32);
            let (mut dens, mut cruza) = (0f32, 0f32);
            for i in 0..4 {
                let esp = c.esp[i];
                if esp < 1e-3 {
                    continue;
                }
                let dist = (y + c.cy[i]).abs();
                let v = (esp / (dist + esp * 0.32)).min(1.0);
                let wv = v * v.sqrt() * c.mascara; // pow(v, 1.5): glowFalloff
                r += wv * CORES[i][0];
                g += wv * CORES[i][1];
                b += wv * CORES[i][2];
                dens += wv;
                cruza += ss(esp * 2.2, 0.0, dist);
            }
            if dens > NUCLEO_LIMITE && cruza >= 2.6 {
                // o núcleo quente: onde as ondas se cruzam com densidade alta, a luz vai ao branco
                let f = ss(NUCLEO_LIMITE, NUCLEO_LIMITE + 3.0, dens) * 0.85;
                r = lerp(r, NUCLEO_FORCA, f);
                g = lerp(g, NUCLEO_FORCA, f);
                b = lerp(b, NUCLEO_FORCA, f);
            }
            let k = luz * janela;
            let (mut r, mut g, mut b) = (r * k, g * k, b * k);
            let m = r.max(g).max(b);
            if m <= 0.002 {
                continue;
            }
            if !escuro && m > 1.0 {
                r /= m;
                g /= m;
                b /= m;
            }
            let (r, g, b) = (r.min(1.0), g.min(1.0), b.min(1.0));
            let a = r.max(g).max(b); // alfa = a luz mais forte: sobre o escuro soma
            let o = &mut linha[px * 4..px * 4 + 4];
            o[0] = (b * 255.0 + 0.5) as u8;
            o[1] = (g * 255.0 + 0.5) as u8;
            o[2] = (r * 255.0 + 0.5) as u8;
            o[3] = (a * 255.0 + 0.5) as u8;
        }
    }
}

/// Um passo da mola (o SpringPhysics do demo: 4 subpassos, no máximo 33 ms por quadro). `p` e `v`: posição e velocidade;
/// `dt`: segundos desde o último passo.
pub fn mola(p: f32, v: f32, alvo: f32, dt: f32) -> (f32, f32) {
    let sub = dt.clamp(0.0, 0.033) / 4.0;
    let (mut p, mut v) = (p, v);
    for _ in 0..4 {
        let a = -MOLA_K * (p - alvo) - MOLA_C * v;
        v += a * sub;
        p += v * sub;
    }
    if v.abs() < 1e-4 && (p - alvo).abs() < 1e-4 {
        return (alvo, 0.0);
    }
    (p, v)
}

#[cfg(test)]
mod testes {
    use super::*;

    const W: usize = 420;
    const H: usize = 78;
    fn quadro(p: f32, ts: f32, forca: f32, escuro: bool) -> Vec<u8> {
        let mut b = vec![0xAAu8; W * H * 4]; // sujo de propósito: pinta() tem que limpar
        pinta(&mut b, W, H, 280.0, MEIA_ALTURA, p, ts, forca, escuro);
        b
    }
    fn soma_alfa(b: &[u8]) -> u64 {
        b.chunks(4).map(|p| p[3] as u64).sum()
    }

    #[test]
    fn sem_forca_nao_desenha_nada() {
        assert_eq!(soma_alfa(&quadro(1.0, 2.0, 0.0, true)), 0);
    }
    #[test]
    fn no_instante_zero_ou_com_o_corpo_fechado_nao_aparece_nada() {
        assert_eq!(soma_alfa(&quadro(1.0, 0.0, 1.0, true)), 0);
        assert_eq!(soma_alfa(&quadro(0.0, 3.0, 1.0, true)), 0);
        assert_eq!(soma_alfa(&quadro(0.5, 3.0, 1.0, true)), 0);
    }
    #[test]
    fn depois_de_um_tempo_aparece() {
        assert!(soma_alfa(&quadro(1.0, 2.0, 1.0, true)) > 20_000);
    }
    #[test]
    fn forca_menor_apaga_a_luz() {
        let (cheia, fraca) = (soma_alfa(&quadro(1.0, 2.0, 1.0, true)), soma_alfa(&quadro(1.0, 2.0, 0.3, true)));
        assert!(fraca < cheia / 2, "{fraca} vs {cheia}");
    }
    #[test]
    fn as_pontas_do_fuso_ficam_vazias() {
        let b = quadro(1.0, 2.0, 1.0, true);
        for py in 0..H {
            for px in [0usize, 1, W - 2, W - 1] {
                assert_eq!(b[(py * W + px) * 4 + 3], 0, "ponta ({px},{py})");
            }
        }
    }
    #[test]
    fn as_bordas_de_cima_e_de_baixo_da_faixa_ficam_vazias() {
        let b = quadro(1.0, 2.0, 1.0, true);
        for py in [0usize, H - 1] {
            assert!((0..W).all(|px| b[(py * W + px) * 4 + 3] <= 2), "linha {py}");
        }
    }
    #[test]
    fn premultiplicado_valido_e_sem_nan() {
        for escuro in [true, false] {
            for ts in [0.2f32, 0.6, 1.0, 2.5, 7.0] {
                for p in quadro(1.0, ts, 1.0, escuro).chunks(4) {
                    assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3], "cor acima do alfa: {p:?}");
                }
            }
        }
    }
    #[test]
    fn muda_com_o_tempo_e_o_buffer_maior_que_a_faixa_nao_estoura() {
        assert_ne!(quadro(1.0, 2.0, 1.0, true), quadro(1.0, 2.3, 1.0, true));
        let mut grande = vec![7u8; W * H * 4 + 64];
        pinta(&mut grande, W, H, 280.0, MEIA_ALTURA, 1.0, 2.0, 1.0, true);
        assert!(grande[W * H * 4..].iter().all(|&v| v == 7)); // não mexe no que sobra
    }
    #[test]
    fn a_mola_chega_ao_alvo_passando_um_pouco_e_para() {
        let (mut p, mut v, mut max) = (0f32, 0f32, 0f32);
        for _ in 0..240 {
            (p, v) = mola(p, v, 1.0, 1.0 / 120.0);
            max = max.max(p);
        }
        assert!(max > 1.0 && max < 1.2, "passou {max}");
        assert_eq!((p, v), (1.0, 0.0));
        // e volta a zero
        for _ in 0..240 {
            (p, v) = mola(p, v, 0.0, 1.0 / 120.0);
        }
        assert_eq!((p, v), (0.0, 0.0));
    }
}

// ---- Direct2D: o que liga a conta ao painel
use std::cell::{Cell, RefCell};

use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::*;

use crate::shell;

/// o efeito novo está ligado? (siri_efeito=classico volta ao brilho da borda; lido uma vez por troca de ajustes)
pub fn ativo() -> bool {
    thread_local! {
        static C: Cell<(u64, bool)> = const { Cell::new((u64::MAX, true)) };
    }
    let g = shell::geracao();
    C.with(|c| {
        let (cg, v) = c.get();
        if cg == g {
            return v;
        }
        let v = shell::setting("siri_efeito", "ondas") != "classico";
        c.set((g, v));
        v
    })
}

/// o estado da mola que abre o corpo: posição (0 = painel de vidro, 1 = corpo preto), velocidade e a hora do último passo
#[derive(Clone, Copy, Default)]
struct Estado {
    p: f32,
    v: f32,
    ultimo: f64,
}
thread_local! {
    static M: Cell<Estado> = const { Cell::new(Estado { p: 0.0, v: 0.0, ultimo: 0.0 }) };
}

/// Anda a mola até `agora` (ms) e devolve onde ela está: 0 = painel de vidro, 1 = corpo preto (passa um pouco de 1
/// enquanto assenta). Chamar duas vezes no mesmo quadro é seguro.
pub fn passo(aberto: bool, agora: f64) -> f32 {
    M.with(|m| {
        let mut e = m.get();
        if agora - e.ultimo > 400.0 {
            e = Estado { p: e.p, v: 0.0, ultimo: agora }; // ficou parada: recomeça daqui, sem um salto de tempo
        }
        let dt = ((agora - e.ultimo) / 1000.0) as f32;
        (e.p, e.v) = mola(e.p, e.v, if aberto { 1.0 } else { 0.0 }, dt);
        e.ultimo = agora;
        m.set(e);
        e.p
    })
}

/// A mola volta ao painel de vidro, parada (cada vez que o painel abre)
pub fn reinicia() {
    M.with(|m| m.set(Estado::default()));
}

/// A mola ainda está andando (ou não chegou ao alvo)? Aí o painel precisa ser redesenhado inteiro, porque a altura muda.
pub fn andando(aberto: bool) -> bool {
    let e = M.with(|m| m.get());
    e.v != 0.0 || e.p != if aberto { 1.0 } else { 0.0 }
}

thread_local! {
    static PIXELS: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Desenha as ondas no meio da faixa de baixo do painel `bx` (DIP, no sistema de coordenadas atual de `dc`).
/// `p`: onde está a mola (as ondas só aparecem com o corpo quase cheio); `t_ms`: tempo desde que o corpo abriu;
/// `escala`: DIP -> pixels da tela (a resolução do bitmap).
pub unsafe fn desenha(dc: &ID2D1DeviceContext, bx: RectF, t_ms: f64, p: f32, escala: f32) {
    if p <= 0.55 {
        return; // o corpo ainda não abriu: sem ondas
    }
    let larg_painel = bx.right - bx.left;
    // o fuso ocupa o meio do painel (metade da largura, entre 200 e 300 DIP), sem passar das bordas
    let largura = (larg_painel * 0.5).clamp(200.0, 300.0).min((larg_painel - 40.0).max(60.0));
    let (cx, yc) = ((bx.left + bx.right) / 2.0, bx.bottom - 1.0 - ZONA / 2.0);
    let dens = escala.clamp(1.0, 1.5); // a luz é macia: mais que 1,5 px por DIP não aparece
    let (w, h) = ((largura * dens).ceil() as usize, (2.0 * MEIA_ALTURA * dens).ceil() as usize);
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    PIXELS.with(|px| {
        let mut px = px.borrow_mut();
        if px.len() < w * h * 4 {
            px.resize(w * h * 4, 0);
        }
        // o fundo é sempre o preto do corpo: as ondas vão ao branco onde se cruzam, como no demo
        pinta(&mut px, w, h, largura, MEIA_ALTURA, p, (t_ms / 1000.0) as f32, 1.0, true);
        if let Ok(bmp) = dc.CreateBitmap(D2D_SIZE_U { width: w as u32, height: h as u32 }, Some(px.as_ptr() as *const _), (w * 4) as u32, &props) {
            let dest = rf(cx - largura / 2.0, yc - MEIA_ALTURA, cx + largura / 2.0, yc + MEIA_ALTURA);
            dc.DrawBitmap(&bmp, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
    });
}
