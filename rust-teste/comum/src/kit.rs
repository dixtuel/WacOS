//! Kit de componentes do WacOS: os controles que os apps desenhavam cada um do seu jeito (botão, interruptor,
//! caixa de seleção, barra de progresso, segmentos). Desenham no alvo do `app2d` e seguem o tema atual
//! (`tema::vidro()`: Tahoe e Golden Gate = vidro; Sequoia = chapado). O app só diz onde, o quê e em que estado;
//! guardar a área clicável continua com o app (cada um já tem a sua lista de `hits`).
//!
//! Para o app que já tem as suas cores (Forçar Encerrar, Relógio), `Papel::Cores` e `Botao::borda` mantêm o visual
//! que ele tinha; quem não tem usa `Papel::Normal`/`Principal`/`Perigo` e herda o tema.
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

use crate::app2d::{self, br, dark, fill, fmt_wa, rt, stroke_rect, text};
use crate::*;

/// o azul de destaque do sistema
pub fn destaque() -> Cor {
    rgb(0, 122, 255, 1.0)
}
/// o vermelho de ação destrutiva
pub fn perigo() -> Cor {
    rgb(255, 59, 48, 1.0)
}

#[derive(Clone, Copy)]
pub enum Papel {
    /// a ação principal: cor de destaque, texto branco
    Principal,
    /// a ação comum: vidro no Tahoe, cinza chapado nos outros temas
    Normal,
    /// a ação comum sem vidro: cápsula cinza translúcida (Tahoe) ou o botão branco com sombra fina (Sequoia)
    Plano,
    /// ação destrutiva: vermelho, texto branco
    Perigo,
    /// o app manda o fundo e o texto
    Cores { fundo: Cor, texto: Cor },
}

type Alvo<'a> = (&'a ID2D1RenderTarget, &'a ID2D1SolidColorBrush);

#[derive(Clone, Copy)]
pub struct Botao<'a> {
    pub r: RectF,
    pub texto: &'a str,
    pub papel: Papel,
    pub ativo: bool,
    /// o ponteiro está em cima
    pub hover: bool,
    /// contorno fino (só para `Papel::Cores` e `Normal` chapado)
    pub borda: Option<Cor>,
    /// raio dos cantos; None = cápsula no vidro e 6 nos outros temas
    pub raio: Option<f32>,
    pub tamanho: f32,
    /// para o app que desenha num alvo próprio (Finder, Ajustes): None = o alvo do app2d
    pub alvo: Option<Alvo<'a>>,
    /// a fonte do app (com a troca de fonte para CJK); None = a do app2d no `tamanho`
    pub formato: Option<&'a IDWriteTextFormat>,
    /// a cor de destaque do app (a escolhida nos Ajustes); None = o azul do sistema
    pub destaque: Option<Cor>,
    /// força escuro/claro e vidro/chapado (o app que já sabe); None = o do tema atual
    pub escuro: Option<bool>,
    pub vidro: Option<bool>,
}

impl<'a> Botao<'a> {
    pub fn novo(r: RectF, texto: &'a str, papel: Papel) -> Self {
        Botao { r, texto, papel, ativo: true, hover: false, borda: None, raio: None, tamanho: 13.0, alvo: None, formato: None, destaque: None, escuro: None, vidro: None }
    }
    pub fn ativo(mut self, v: bool) -> Self {
        self.ativo = v;
        self
    }
    pub fn hover(mut self, v: bool) -> Self {
        self.hover = v;
        self
    }
    pub fn borda(mut self, c: Cor) -> Self {
        self.borda = Some(c);
        self
    }
    pub fn raio(mut self, v: f32) -> Self {
        self.raio = Some(v);
        self
    }
    pub fn tamanho(mut self, v: f32) -> Self {
        self.tamanho = v;
        self
    }
    pub fn em(mut self, rt: &'a ID2D1RenderTarget, br: &'a ID2D1SolidColorBrush) -> Self {
        self.alvo = Some((rt, br));
        self
    }
    pub fn formato(mut self, f: &'a IDWriteTextFormat) -> Self {
        self.formato = Some(f);
        self
    }
    pub fn destaque(mut self, c: Cor) -> Self {
        self.destaque = Some(c);
        self
    }
    pub fn tema(mut self, escuro: bool, vidro: bool) -> Self {
        self.escuro = Some(escuro);
        self.vidro = Some(vidro);
        self
    }
    pub fn desenhar(self) {
        botao(self)
    }
}

fn clarear(c: Cor, d: f32) -> Cor {
    col((c.r + d).min(1.0), (c.g + d).min(1.0), (c.b + d).min(1.0), c.a)
}
unsafe fn cheio(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, r: RectF, c: Cor, rad: f32) {
    br.SetColor(&c);
    rt.FillRoundedRectangle(&rr(r, rad, rad), br);
}
unsafe fn contorno(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, r: RectF, c: Cor, rad: f32, larg: f32) {
    br.SetColor(&c);
    rt.DrawRoundedRectangle(&rr(r, rad, rad), br, larg, None);
}

/// o botão redondo de vidro (sombra em três camadas, fundo claro/escuro, fio fino). Usado pelo `Botao` e por
/// `app2d::glass_button`.
pub unsafe fn vidro_botao(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, r: RectF, escuro: bool, hot: bool, rad: f32) {
    for k in (1..=3).rev() {
        let k = k as f32;
        cheio(rt, br, rf(r.left - k * 0.5, r.top + k * 0.6, r.right + k * 0.5, r.bottom + k * 1.1), col(0.0, 0.0, 0.0, if escuro { 0.10 } else { 0.035 }), rad + k);
    }
    let v = if hot { 0.95 } else { 0.985 };
    let mut c = if escuro { col(0.24, 0.24, 0.245, 1.0) } else { col(v, v, v, 1.0) };
    if escuro && hot {
        c = col(0.29, 0.29, 0.295, 1.0);
    }
    cheio(rt, br, r, c, rad);
    contorno(rt, br, rf(r.left + 0.25, r.top + 0.25, r.right - 0.25, r.bottom - 0.25), if escuro { col(1.0, 1.0, 1.0, 0.13) } else { col(0.0, 0.0, 0.0, 0.09) }, rad - 0.25, 0.5);
}

/// desenha um botão (o texto centralizado, o fundo conforme o papel e o estado)
pub fn botao(b: Botao) {
    let escuro = b.escuro.unwrap_or_else(dark);
    let vidro = b.vidro.unwrap_or_else(crate::tema::vidro);
    let (rt_, br_) = b.alvo.unwrap_or_else(|| (rt(), br()));
    let r = b.r;
    let alt = r.bottom - r.top;
    let rad = b.raio.unwrap_or(if vidro || alt < 14.0 { alt / 2.0 } else { 6.0 });
    let mut cor_texto = if escuro { rgb(255, 255, 255, 1.0) } else { rgb(0, 0, 0, 0.85) };
    let azul = b.destaque.unwrap_or_else(destaque);
    unsafe {
        let preenchido = |c: Cor| cheio(rt_, br_, r, if b.hover { clarear(c, 0.06) } else { c }, rad);
        match b.papel {
            Papel::Principal | Papel::Perigo if b.ativo => {
                preenchido(if matches!(b.papel, Papel::Perigo) { perigo() } else { azul });
                if vidro && b.destaque.is_none() {
                    // um brilho fino no alto, como o botão de destaque do Tahoe
                    contorno(rt_, br_, rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), col(1.0, 1.0, 1.0, 0.28), (rad - 0.5).max(0.0), 0.7);
                }
                cor_texto = rgb(255, 255, 255, 1.0);
            }
            Papel::Cores { fundo, texto } => {
                preenchido(fundo);
                cor_texto = texto;
            }
            Papel::Principal | Papel::Perigo => {
                // desligado: o destaque apagado
                cheio(rt_, br_, r, Cor { a: 0.5, ..if matches!(b.papel, Papel::Perigo) { perigo() } else { azul } }, rad);
                cor_texto = col(1.0, 1.0, 1.0, 0.5);
            }
            Papel::Plano if !vidro => {
                // Sequoia: branco com a sombra fina embaixo, ou o cinza claro no escuro
                if escuro {
                    cheio(rt_, br_, r, col(1.0, 1.0, 1.0, if b.hover { 0.22 } else { 0.17 }), rad);
                    br_.SetColor(&col(1.0, 1.0, 1.0, 0.06));
                    rt_.DrawLine(pt(r.left + 4.0, r.top + 0.5), pt(r.right - 4.0, r.top + 0.5), br_, 0.8, None);
                } else {
                    cheio(rt_, br_, rf(r.left, r.top + 0.5, r.right, r.bottom + 0.8), col(0.0, 0.0, 0.0, 0.1), rad);
                    cheio(rt_, br_, r, if b.hover { col(0.93, 0.93, 0.94, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) }, rad);
                    contorno(rt_, br_, r, col(0.0, 0.0, 0.0, 0.08), rad, 0.6);
                }
            }
            Papel::Plano => {
                // Tahoe: a cápsula cinza translúcida, sem sombra nem borda
                let base = if escuro { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.07) };
                cheio(rt_, br_, r, Cor { a: base.a + if b.hover && b.ativo { 0.05 } else { 0.0 }, ..base }, rad);
            }
            Papel::Normal => {
                if vidro && b.borda.is_none() {
                    vidro_botao(rt_, br_, r, escuro, b.hover && b.ativo, rad);
                } else {
                    let base = if escuro { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.07) };
                    cheio(rt_, br_, r, if b.hover && b.ativo { Cor { a: (base.a + 0.05).min(1.0), ..base } } else { base }, rad);
                }
            }
        }
        if let Some(c) = b.borda {
            contorno(rt_, br_, rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), c, rad, 1.0);
        }
        if !b.ativo && !matches!(b.papel, Papel::Principal | Papel::Perigo) {
            cor_texto = Cor { a: cor_texto.a * 0.45, ..cor_texto };
        }
        if b.texto.is_empty() {
            return;
        }
        let padrao;
        let f = match b.formato {
            Some(f) => f,
            None => {
                padrao = fmt_wa(b.tamanho, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER);
                &padrao
            }
        };
        br_.SetColor(&cor_texto);
        rt_.DrawText(&crate::util::w(b.texto), f, &r, br_, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
    }
}

/// o interruptor (38 x 22): trilho verde ligado, cinza desligado, bolinha branca
pub fn interruptor(r: RectF, ligado: bool, ativo: bool) {
    let escuro = dark();
    let rad = (r.bottom - r.top) / 2.0;
    let a = if ativo { 1.0 } else { 0.4 };
    let trilho = if ligado {
        rgb(52, 199, 89, a)
    } else if escuro {
        col(1.0, 1.0, 1.0, 0.16 * a)
    } else {
        col(0.0, 0.0, 0.0, 0.12 * a)
    };
    fill(r, trilho, rad);
    let d = (r.bottom - r.top) - 4.0;
    let x = if ligado { r.right - 2.0 - d } else { r.left + 2.0 };
    unsafe {
        br().SetColor(&col(0.0, 0.0, 0.0, 0.18 * a));
        rt().FillEllipse(&ell(pt(x + d / 2.0, r.top + 2.0 + d / 2.0 + 0.8), d / 2.0, d / 2.0), br());
        br().SetColor(&col(1.0, 1.0, 1.0, a));
        rt().FillEllipse(&ell(pt(x + d / 2.0, r.top + 2.0 + d / 2.0), d / 2.0, d / 2.0), br());
    }
}

/// a caixa de seleção (16 x 16) com o centro em `c`
pub fn caixa(c: Ponto, ligada: bool, ativa: bool) {
    let escuro = dark();
    let a = if ativa { 1.0 } else { 0.4 };
    let r = rf(c.x - 8.0, c.y - 8.0, c.x + 8.0, c.y + 8.0);
    if ligada {
        fill(r, Cor { a, ..destaque() }, 4.0);
        app2d::polyline(&[pt(c.x - 4.0, c.y), pt(c.x - 1.0, c.y + 3.0), pt(c.x + 4.5, c.y - 3.5)], col(1.0, 1.0, 1.0, a), 1.8, false);
    } else {
        fill(r, if escuro { col(1.0, 1.0, 1.0, 0.10 * a) } else { col(1.0, 1.0, 1.0, a) }, 4.0);
        stroke_rect(inflate(r, -0.5), if escuro { col(1.0, 1.0, 1.0, 0.30 * a) } else { col(0.0, 0.0, 0.0, 0.25 * a) }, 4.0, 1.0);
    }
}

/// a barra de progresso (altura qualquer; 4 a 6 é o normal), `frac` de 0 a 1
pub fn progresso(r: RectF, frac: f32) {
    let escuro = dark();
    let rad = (r.bottom - r.top) / 2.0;
    fill(r, if escuro { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.10) }, rad);
    let f = frac.clamp(0.0, 1.0);
    if f > 0.0 {
        let w = ((r.right - r.left) * f).max(r.bottom - r.top);
        fill(rf(r.left, r.top, r.left + w, r.bottom), destaque(), rad);
    }
}

// ---- animação do destaque dos segmentos e das abas
struct Anim {
    de: RectF,
    para: RectF,
    t0: std::time::Instant,
}
thread_local! {
    static ANIMS: std::cell::RefCell<std::collections::HashMap<u64, Anim>> = std::cell::RefCell::new(std::collections::HashMap::new());
    static ANIMANDO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
const DURACAO_MS: f32 = 320.0;
const TIMER_ANIM: usize = 0x4B17;

fn suave(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}
/// o retângulo do destaque agora: a borda que vai na frente chega primeiro e a de trás vem atrás, então a pílula
/// se estica no caminho e se recolhe no fim (o "líquido" do Liquid Glass)
fn entre(de: RectF, para: RectF, t: f32) -> RectF {
    let (frente, atras) = (suave(t * 1.35), suave(t * 0.85));
    let direita = para.left >= de.left;
    let (el, er) = if direita { (atras, frente) } else { (frente, atras) };
    let l = |a: f32, b: f32, k: f32| a + (b - a) * k;
    RectF { left: l(de.left, para.left, el), right: l(de.right, para.right, er), top: l(de.top, para.top, t), bottom: l(de.bottom, para.bottom, t) }
}
unsafe extern "system" fn tick_anim(_: windows::Win32::Foundation::HWND, _: u32, _: usize, _: u32) {
    use windows::Win32::UI::WindowsAndMessaging::KillTimer;
    if !ANIMANDO.with(|a| a.get()) {
        let _ = KillTimer(app2d::wnd(), TIMER_ANIM);
    }
    app2d::invalidate();
}

/// o destaque que desliza até o item selecionado. `id` separa uma tira da outra (qualquer número fixo por tira);
/// `alvo` é o retângulo do item selecionado agora. A primeira vez aparece parado; depois, cada troca anima sozinha
/// (o kit agenda os redesenhos). Chame antes de desenhar o texto dos itens.
pub fn destaque_animado(id: u64, alvo: RectF, cor: Cor, raio: f32) {
    let agora = std::time::Instant::now();
    let r = ANIMS.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.entry(id).or_insert(Anim { de: alvo, para: alvo, t0: agora - std::time::Duration::from_millis(DURACAO_MS as u64 + 1) });
        let t = (agora - e.t0).as_secs_f32() * 1000.0 / DURACAO_MS;
        let atual = if t >= 1.0 { e.para } else { entre(e.de, e.para, t) };
        let mudou = (alvo.left - e.para.left).abs() > 0.5 || (alvo.right - e.para.right).abs() > 0.5 || (alvo.top - e.para.top).abs() > 0.5 || (alvo.bottom - e.para.bottom).abs() > 0.5;
        if mudou {
            e.de = atual;
            e.para = alvo;
            e.t0 = agora;
            return entre(e.de, e.para, 0.0);
        }
        atual
    });
    let ainda = ANIMS.with(|m| m.borrow().get(&id).map(|e| (agora - e.t0).as_secs_f32() * 1000.0 < DURACAO_MS).unwrap_or(false));
    fill(r, cor, raio);
    if ainda {
        ANIMANDO.with(|a| a.set(true));
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::SetTimer;
            if !app2d::wnd().0.is_null() {
                SetTimer(app2d::wnd(), TIMER_ANIM, 16, Some(tick_anim));
            }
        }
    } else {
        ANIMANDO.with(|a| a.set(false));
    }
}

/// os segmentos: uma tira com um rótulo por parte, o selecionado destacado (o destaque desliza ao trocar).
/// Devolve a área de cada segmento para o app guardar nos cliques.
pub fn segmentos(id: u64, r: RectF, rotulos: &[&str], sel: usize) -> Vec<RectF> {
    let escuro = dark();
    let rad = (r.bottom - r.top) / 2.0;
    let radius = if crate::tema::vidro() { rad } else { 6.0 };
    fill(r, if escuro { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.06) }, radius);
    let n = rotulos.len().max(1) as f32;
    let w = (r.right - r.left - 4.0) / n;
    let areas: Vec<RectF> = (0..rotulos.len()).map(|i| rf(r.left + 2.0 + w * i as f32, r.top + 2.0, r.left + 2.0 + w * (i as f32 + 1.0), r.bottom - 2.0)).collect();
    if let Some(a) = areas.get(sel) {
        destaque_animado(id, *a, if escuro { col(1.0, 1.0, 1.0, 0.20) } else { col(1.0, 1.0, 1.0, 1.0) }, (radius - 2.0).max(4.0));
    }
    let f = fmt_wa(12.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER);
    for (t, s) in rotulos.iter().zip(&areas) {
        text(t, &f, *s, if escuro { rgb(255, 255, 255, 1.0) } else { rgb(0, 0, 0, 0.85) });
    }
    areas
}

/// o campo de busca (lupa + texto ou o aviso em cinza). `foco` desenha o anel de destaque. O texto digitado
/// continua com o app (ou com `app2d::field_open`).
pub fn campo_busca(r: RectF, texto: &str, aviso: &str, foco: bool) {
    let escuro = dark();
    app2d::glass_field(r, escuro);
    let rad = if crate::tema::vidro() { (r.bottom - r.top) / 2.0 } else { 6.0 };
    if foco {
        stroke_rect(inflate(r, -0.5), Cor { a: 0.8, ..destaque() }, rad, 2.0);
    }
    let cy = (r.top + r.bottom) / 2.0;
    app2d::icon_search(pt(r.left + 14.0, cy), if escuro { col(1.0, 1.0, 1.0, 0.55) } else { col(0.0, 0.0, 0.0, 0.5) }, 1.0);
    let f = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    let (t, c) = if texto.is_empty() {
        (aviso, if escuro { col(1.0, 1.0, 1.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.40) })
    } else {
        (texto, if escuro { rgb(255, 255, 255, 0.9) } else { rgb(0, 0, 0, 0.85) })
    };
    text(t, &f, rf(r.left + 28.0, r.top, r.right - 10.0, r.bottom), c);
}

/// o cartão: um painel de cantos redondos (vidro claro no Tahoe, chapado nos outros temas)
pub fn cartao(r: RectF, raio: f32) {
    let escuro = dark();
    if crate::tema::vidro() {
        app2d::glass_field(r, escuro);
        fill(r, if escuro { col(1.0, 1.0, 1.0, 0.04) } else { col(1.0, 1.0, 1.0, 0.5) }, raio);
    } else {
        fill(r, if escuro { col(1.0, 1.0, 1.0, 0.06) } else { col(1.0, 1.0, 1.0, 0.8) }, raio);
    }
    stroke_rect(inflate(r, -0.5), if escuro { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.08) }, raio, 1.0);
}
