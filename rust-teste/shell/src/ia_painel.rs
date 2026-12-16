//! O painel do Uso de IA, aberto pelo item da barra de menus (`barra_ia`): a rapidez com que o Claude Code e o Codex
//! estão gastando tokens (5 / 30 min), as últimas 24 horas, as sessões ativas e os limites de cada provedor. Os dados
//! vêm do `ia_uso`. A janela é a mesma de vidro do menu Som (`som::make_glass`), com o tema claro ou escuro.
//! Medidas: 356 pt de largura, margens de 16 e 14; cartão por provedor, barras de limite coloridas pelo nível.

use std::sync::Arc;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::ia_uso::{self, compacto, nome_do_modelo, tempo, Limite, Provedor, Resumo, Sessao};
use crate::{anim, liquid, menubar, shell, som, ui};

type Rgb = (u8, u8, u8);
type Rgba = (u8, u8, u8, u8);

pub const CLAUDE: Rgb = (0xE8, 0x8A, 0x5E);
pub const CODEX: Rgb = (0x4C, 0xC9, 0xB0);
pub const ANTIGRAVITY: Rgb = (0x5B, 0x9B, 0xF5);
const VERDE: Rgb = (0x34, 0xC7, 0x59);
const AMBAR: Rgb = (0xFF, 0x9F, 0x0A);
const VERMELHO: Rgb = (0xFF, 0x45, 0x3A);
const CINZA: Rgb = (0x8E, 0x8E, 0x93);
const AZUL: Rgba = (0x0A, 0x84, 0xFF, 255);

const LARGURA: f32 = 356.0;
const MARGEM_X: f32 = 16.0;
const MARGEM_Y: f32 = 14.0;
const WM_IA_QUADRO: u32 = WM_APP + 94;
const T_ATUALIZA: usize = 1;

/// a cor da barra ou do anel para uma porcentagem usada
pub fn nivel(pct: f64) -> Rgb {
    if pct >= 90.0 {
        VERMELHO
    } else if pct >= 70.0 {
        AMBAR
    } else {
        VERDE
    }
}
fn a((r, g, b): Rgb, alfa: u8) -> Rgba {
    (r, g, b, alfa)
}
fn cor(c: Rgba) -> Cor {
    col(c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0, c.3 as f32 / 255.0)
}
fn taxa(r: f64) -> String {
    if r <= 0.0 {
        "0".into()
    } else if r < 10.0 {
        format!("{r:.1}")
    } else {
        compacto(r)
    }
}
/// a hora como se lê: "18:40" se for hoje, senão o dia e a hora ("sáb 2 dez 06:00")
fn quando(unix: i64) -> String {
    use comum::windows::Win32::Globalization::{GetDateFormatEx, ENUM_DATE_FORMATS_FLAGS};
    use comum::windows::Win32::System::SystemInformation::GetLocalTime;
    use comum::windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    unsafe {
        let ticks = ((unix + 11_644_473_600) as u64) * 10_000_000;
        let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        if FileTimeToSystemTime(&ft, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            return String::new();
        }
        let hoje = GetLocalTime();
        let hora = format!("{:02}:{:02}", local.wHour, local.wMinute);
        if (local.wYear, local.wMonth, local.wDay) == (hoje.wYear, hoje.wMonth, hoje.wDay) {
            return hora;
        }
        let loc = wz(idioma::locale());
        let mut buf = [0u16; 48];
        let n = GetDateFormatEx(pc(&loc), ENUM_DATE_FORMATS_FLAGS(0), Some(&local), w!("ddd d MMM"), Some(&mut buf), PCWSTR::null());
        if n > 1 {
            format!("{} {hora}", String::from_utf16_lossy(&buf[..n as usize - 1]))
        } else {
            hora
        }
    }
}
fn ha(seg: i64) -> String {
    if seg < 60 {
        tr("ativo agora")
    } else {
        tr("há %1").replace("%1", &tempo(seg))
    }
}
fn tok_s(r: f64) -> String {
    tr("%1 tok/s").replace("%1", &taxa(r))
}

// ================= desenho (a mesma rotina mede, sem contexto, e pinta)
/// formatos de texto por (tamanho em décimos, peso, com quebra de linha) e a altura da linha de cada um
static FORMATOS: Global<Vec<((u32, i32, bool), IDWriteTextFormat, f32)>> = Global::new(Vec::new());
fn formato(tam: f32, peso: i32, quebra: bool) -> (IDWriteTextFormat, f32) {
    let k = ((tam * 10.0).round() as u32, peso, quebra);
    if let Some(f) = FORMATOS.get().iter().find(|f| f.0 == k) {
        return (f.1.clone(), f.2);
    }
    let tf = ui::format(tam, DWRITE_FONT_WEIGHT(peso), false, DWRITE_TEXT_ALIGNMENT_LEADING);
    let mut lh = tam * 1.3;
    unsafe {
        if quebra {
            let _ = tf.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        } else {
            // texto longo demais termina em reticências
            let sinal = ui::dw().CreateEllipsisTrimmingSign(&tf).ok();
            let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = tf.SetTrimming(&t, sinal.as_ref());
        }
        if let Ok(l) = ui::dw().CreateTextLayout(&w("Ag"), &tf, 1000.0, 1000.0) {
            let mut m = DWRITE_TEXT_METRICS::default();
            if l.GetMetrics(&mut m).is_ok() && m.height > 0.0 {
                lh = m.height;
            }
        }
    }
    FORMATOS.get().push((k, tf.clone(), lh));
    (tf, lh)
}

struct Pintor<'a> {
    dc: Option<&'a ID2D1DeviceContext>,
    br: Option<ID2D1SolidColorBrush>,
    /// largura do conteúdo (sem as margens)
    w: f32,
    escuro: bool,
    /// o link do rodapé (coordenadas da janela) e se o ponteiro está nele
    link: Option<RectF>,
    sobre_link: bool,
}
impl Pintor<'_> {
    /// a tinta do tema com esta opacidade: branco no escuro, preto no claro
    fn tinta(&self, alfa: u8) -> Rgba {
        if self.escuro {
            (255, 255, 255, alfa)
        } else {
            (0, 0, 0, (alfa as f32 * 0.88).round() as u8)
        }
    }
    fn pincel(&self, c: Rgba) -> Option<(&ID2D1DeviceContext, &ID2D1SolidColorBrush)> {
        let (dc, br) = (self.dc?, self.br.as_ref()?);
        unsafe { br.SetColor(&cor(c)) };
        Some((dc, br))
    }
    fn fill(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        if let Some((dc, br)) = self.pincel(c) {
            let q = rf(MARGEM_X + x, MARGEM_Y + y, MARGEM_X + x + w, MARGEM_Y + y + h);
            let r = r.min(w / 2.0).min(h / 2.0);
            unsafe { dc.FillRoundedRectangle(&rr(q, r, r), br) };
        }
    }
    fn circle(&self, cx: f32, cy: f32, r: f32, c: Rgba) {
        if let Some((dc, br)) = self.pincel(c) {
            unsafe { dc.FillEllipse(&ell(pt(MARGEM_X + cx, MARGEM_Y + cy), r, r), br) };
        }
    }
    fn text_w(&self, s: &str, tam: f32, peso: i32) -> f32 {
        ui::text_width(&formato(tam, peso, false).0, s)
    }
    fn line_h(&self, tam: f32, peso: i32) -> f32 {
        formato(tam, peso, false).1
    }
    /// texto com o topo em y; max_w 0 = sem limite; devolve a largura ocupada
    #[allow(clippy::too_many_arguments)]
    fn text(&self, x: f32, y: f32, s: &str, tam: f32, peso: i32, c: Rgba, max_w: f32) -> f32 {
        let (tf, lh) = formato(tam, peso, false);
        let tw = ui::text_width(&tf, s);
        let larg = if max_w > 0.0 { tw.min(max_w) } else { tw };
        if let Some((dc, br)) = self.pincel(c) {
            let q = rf(MARGEM_X + x, MARGEM_Y + y, MARGEM_X + x + if max_w > 0.0 { max_w } else { tw + 2.0 }, MARGEM_Y + y + lh);
            unsafe { dc.DrawText(&w(s), &tf, &q, br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL) };
        }
        larg
    }
    /// texto centrado na vertical em cy
    #[allow(clippy::too_many_arguments)]
    fn text_mid(&self, x: f32, cy: f32, s: &str, tam: f32, peso: i32, c: Rgba, max_w: f32) -> f32 {
        let lh = self.line_h(tam, peso);
        self.text(x, cy - lh / 2.0, s, tam, peso, c, max_w)
    }
    /// texto quebrado em linhas até max_w; devolve a altura
    #[allow(clippy::too_many_arguments)]
    fn text_wrap(&self, x: f32, y: f32, s: &str, tam: f32, peso: i32, c: Rgba, max_w: f32) -> f32 {
        let (tf, _) = formato(tam, peso, true);
        let Ok(l) = (unsafe { ui::dw().CreateTextLayout(&w(s), &tf, max_w.max(1.0), 10000.0) }) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
        }
        if let Some((dc, br)) = self.pincel(c) {
            unsafe { dc.DrawTextLayout(pt(MARGEM_X + x, MARGEM_Y + y), &l, br, D2D1_DRAW_TEXT_OPTIONS_NONE) };
        }
        m.height
    }

    fn desenhar(&mut self, s: Option<&Resumo>) -> f32 {
        let w = self.w;
        let titulo = tr("Uso de IA");
        let Some(s) = s else {
            self.text_mid(0.0, 10.0, &titulo, 13.5, 600, self.tinta(0xF2), 0.0);
            self.text(0.0, 32.0, &tr("Lendo os logs…"), 11.5, 400, self.tinta(0x80), 0.0);
            return 32.0 + self.line_h(11.5, 400);
        };
        let agora = ia_uso::agora();
        let r5 = s.taxa5();

        // título e a etiqueta de estado
        self.text_mid(0.0, 10.0, &titulo, 13.5, 600, self.tinta(0xF2), 0.0);
        let (etiqueta, tom) = if r5 > 0.0 { (tr("Intenso"), AMBAR) } else { (tr("Ocioso"), CINZA) };
        let cw = self.text_w(&etiqueta, 11.0, 600) + 16.0;
        self.fill(w - cw, 10.0 - 9.5, cw, 19.0, 9.0, a(tom, 0x26));
        self.text_mid(w - cw + 8.0, 9.5, &etiqueta, 11.0, 600, a(tom, 255), 0.0);
        let mut y = 30.0;

        // destaque: tokens por segundo somados, nos últimos 5 min
        let big_h = self.line_h(34.0, 600);
        let bw = self.text(0.0, y, &taxa(r5), 34.0, 600, self.tinta(255), 0.0);
        let small_h = self.line_h(15.0, 500);
        self.text(bw + 5.0, y + big_h - 7.0 - small_h, &tr("tok/s"), 15.0, 500, self.tinta(0x8C), 0.0);
        y += big_h - 3.0;
        let linha = tr("últimos 5 min  ·  média de 30 min: %1 tok/s").replace("%1", &taxa(s.taxa30()));
        self.text(0.0, y, &linha, 12.0, 400, self.tinta(0x99), w);
        y += self.line_h(12.0, 400) + 14.0;

        // as últimas 24 horas, empilhadas por hora
        let alt = 38.0;
        let horas: Vec<(u64, u64, u64)> = (0..24)
            .map(|i| {
                (
                    s.claude.as_ref().map_or(0, |p| p.por_hora[i]),
                    s.codex.as_ref().map_or(0, |p| p.por_hora[i]),
                    s.antigravity.as_ref().map_or(0, |p| p.por_hora[i]),
                )
            })
            .collect();
        let max = horas.iter().map(|(a, b, c)| a + b + c).max().unwrap_or(0).max(1) as f32;
        let bw = (w - 23.0 * 3.0) / 24.0;
        for (i, (cl, cx, ag)) in horas.iter().enumerate() {
            let x = i as f32 * (bw + 3.0);
            self.fill(x, y, bw, alt, 2.0, self.tinta(0x08));
            let h1 = alt * *cl as f32 / max;
            let h2 = alt * *cx as f32 / max;
            let h3 = alt * *ag as f32 / max;
            if h1 > 0.0 {
                self.fill(x, y + alt - h1, bw, h1.max(1.5), 2.0, a(CLAUDE, 0xE0));
            }
            if h2 > 0.0 {
                self.fill(x, y + alt - h1 - h2, bw, h2.max(1.5), 2.0, a(CODEX, 0xE0));
            }
            if h3 > 0.0 {
                self.fill(x, y + alt - h1 - h2 - h3, bw, h3.max(1.5), 2.0, a(ANTIGRAVITY, 0xE0));
            }
        }
        y += alt + 5.0;
        let lh = self.line_h(10.5, 400);
        self.text(0.0, y, &tr("há 24 h"), 10.5, 400, self.tinta(0x66), 0.0);
        let pico = tr("pico de %1 tok/h").replace("%1", &compacto(max as f64));
        let pw = self.text_w(&pico, 10.5, 400);
        self.text((w - pw) / 2.0, y, &pico, 10.5, 400, self.tinta(0x66), 0.0);
        let agora_t = tr("agora");
        let nw = self.text_w(&agora_t, 10.5, 400);
        self.text(w - nw, y, &agora_t, 10.5, 400, self.tinta(0x66), 0.0);
        y += lh + 12.0;

        // sessões com tokens nos últimos 30 minutos
        if !s.sessoes.is_empty() {
            y = self.sessoes(y, &s.sessoes, agora) + 12.0;
        }

        // um cartão por provedor
        let mut algum = false;
        if let Some(p) = &s.claude {
            y = self.provedor(y, p, CLAUDE, agora) + 8.0;
            algum = true;
        }
        if let Some(p) = &s.codex {
            y = self.provedor(y, p, CODEX, agora) + 8.0;
            algum = true;
        }
        if let Some(p) = &s.antigravity {
            y = self.provedor(y, p, ANTIGRAVITY, agora) + 8.0;
            algum = true;
        }
        if !algum {
            y += self.text_wrap(0.0, y, &tr("Nenhum log do Claude Code, Codex ou Antigravity nos últimos 7 dias."), 11.5, 400, self.tinta(0x80), w) + 8.0;
        }

        y - 8.0 // sem nota nem link embaixo: o painel termina no último cartão
    }

    fn provedor(&self, y: f32, p: &Provedor, tom: Rgb, agora: i64) -> f32 {
        let w = self.w;
        let x0 = 12.0;
        let iw = w - 24.0;
        let mut cy = y + 11.0;
        let titulo_h = self.line_h(13.0, 600);

        // mede primeiro (o cartão vai atrás) e depois pinta
        let lab_h = self.line_h(11.0, 500);
        let sub_h = self.line_h(10.5, 400);
        let val_h = self.line_h(16.0, 600);
        let limites_h: f32 = if p.limites.is_empty() {
            if p.bloco.is_some() {
                lab_h + 6.0
            } else {
                0.0
            }
        } else {
            p.limites.iter().map(|l| lab_h + 5.0 + 5.0 + 6.0 + if l.zera_em > agora { sub_h } else { 0.0 } + 10.0).sum()
        };
        let blocos_h = 7.0 + lab_h + 2.0 + val_h + 8.0;
        let cartao_h = 11.0 + titulo_h + 10.0 + limites_h + blocos_h + 12.0;
        self.fill(0.0, y, w, cartao_h, 12.0, self.tinta(0x0E));

        // linha do título
        self.circle(x0 + 4.0, cy + titulo_h / 2.0, 4.0, a(tom, 255));
        let tw = self.text(x0 + 14.0, cy, p.nome, 13.0, 600, self.tinta(0xF2), 0.0);
        if let Some(plano) = &p.plano {
            let mut chars = plano.chars();
            let plano_cap = match chars.next() {
                Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
                None => String::new(),
            };
            let pw = self.text_w(&plano_cap, 10.0, 600) + 12.0;
            let px = x0 + 14.0 + tw + 8.0;
            self.fill(px, cy + (titulo_h - 16.0) / 2.0, pw, 16.0, 8.0, self.tinta(0x14));
            self.text_mid(px + 6.0, cy + titulo_h / 2.0, &plano_cap, 10.0, 600, self.tinta(0xA0), 0.0);
        }
        let estado = if p.taxa5() > 0.0 {
            tr("ativo agora")
        } else if p.ultimo > 0 {
            ha(agora - p.ultimo)
        } else {
            String::new()
        };
        let sw = self.text_w(&estado, 11.0, 400);
        let sc = if p.taxa5() > 0.0 { a(VERDE, 255) } else { self.tinta(0x80) };
        self.text_mid(x0 + iw - sw, cy + titulo_h / 2.0, &estado, 11.0, 400, sc, 0.0);
        cy += titulo_h + 10.0;

        // limites
        if p.limites.is_empty() {
            if let Some((ini, tok)) = p.bloco {
                let t = tr("Bloco de 5 horas  ·  %1 tokens  ·  termina em %2").replace("%1", &compacto(tok as f64)).replace("%2", &tempo(ini + 5 * 3600 - agora));
                self.text(x0, cy, &t, 11.0, 500, self.tinta(0xB0), iw);
                cy += lab_h + 6.0;
            }
        }
        for l in &p.limites {
            cy = self.limite(x0, cy, iw, l, agora);
        }

        // blocos: 5 min, 30 min, hoje
        let gap = 6.0;
        let bw = (iw - gap * 2.0) / 3.0;
        let blocos = [(tr("5 min"), tok_s(p.taxa5())), (tr("30 min"), tok_s(p.taxa30())), (tr("Hoje"), tr("%1 tok").replace("%1", &compacto(p.hoje as f64)))];
        let th = blocos_h - 4.0;
        for (i, (lab, val)) in blocos.iter().enumerate() {
            let tx = x0 + i as f32 * (bw + gap);
            self.fill(tx, cy, bw, th, 9.0, self.tinta(0x0C));
            self.text(tx + 9.0, cy + 7.0, lab, 11.0, 500, self.tinta(0x90), bw - 14.0);
            self.text(tx + 9.0, cy + 7.0 + lab_h + 2.0, val, 14.0, 600, self.tinta(0xF2), bw - 12.0);
        }
        y + cartao_h
    }

    fn sessoes(&self, mut y: f32, lista: &[Sessao], agora: i64) -> f32 {
        const MAX: usize = 4;
        let w = self.w;
        let ocupadas = lista.iter().filter(|s| s.tok5 > 0).count();
        self.text(0.0, y, &tr("Sessões"), 12.0, 600, self.tinta(0xD0), 0.0);
        let em30 = tr("%1 em 30 min").replace("%1", &lista.len().to_string());
        let cab = if ocupadas > 0 { format!("{}  ·  {em30}", tr("%1 trabalhando").replace("%1", &ocupadas.to_string())) } else { em30 };
        let hw = self.text_w(&cab, 11.0, 400);
        self.text(w - hw, y + 1.0, &cab, 11.0, 400, self.tinta(0x80), 0.0);
        y += self.line_h(12.0, 600) + 6.0;
        let (t_h, s_h) = (self.line_h(12.5, 600), self.line_h(10.5, 400));
        let linha_h = 7.0 + t_h + 1.0 + s_h + 7.0;
        for (i, se) in lista.iter().take(MAX).enumerate() {
            let tom = match se.provedor {
                "Codex" => CODEX,
                "Antigravity" => ANTIGRAVITY,
                _ => CLAUDE,
            };
            self.fill(0.0, y, w, linha_h, 9.0, self.tinta(if i % 2 == 0 { 0x0E } else { 0x09 }));
            let cy = y + 7.0;
            // bolinha na cor do provedor, com um halo se gastou tokens nos últimos 5 minutos
            let (dx, dy) = (12.0, cy + t_h / 2.0);
            if se.tok5 > 0 {
                self.circle(dx, dy, 6.5, a(tom, 0x40));
            }
            self.circle(dx, dy, 4.0, a(tom, if se.tok5 > 0 { 255 } else { 0x90 }));
            let (rt, rc) = if se.tok5 > 0 { (tok_s(se.taxa5()), self.tinta(0xF2)) } else { (tr("ocioso há %1").replace("%1", &tempo(agora - se.ultimo)), self.tinta(0x70)) };
            let rw = self.text_w(&rt, 12.0, 600);
            self.text(w - 10.0 - rw, cy, &rt, 12.0, 600, rc, 0.0);
            self.text(24.0, cy, &se.titulo, 12.5, 600, self.tinta(0xEE), w - 24.0 - rw - 20.0);
            let mut sub = vec![];
            if !se.projeto.is_empty() && se.projeto != se.titulo {
                sub.push(se.projeto.clone());
            }
            if let Some(m) = &se.modelo {
                sub.push(nome_do_modelo(m));
            }
            if let Some(b) = &se.ramo {
                sub.push(b.clone());
            }
            sub.push(tr("%1 tok").replace("%1", &compacto(se.total as f64)));
            self.text(24.0, cy + t_h + 1.0, &sub.join("  ·  "), 10.5, 400, self.tinta(0x80), w - 34.0);
            y += linha_h + 4.0;
        }
        if lista.len() > MAX {
            let mais = tr("+%1 outras").replace("%1", &(lista.len() - MAX).to_string());
            self.text(24.0, y, &mais, 10.5, 400, self.tinta(0x70), 0.0);
            y += self.line_h(10.5, 400) + 2.0;
        }
        y - 4.0
    }

    fn limite(&self, x0: f32, mut cy: f32, iw: f32, l: &Limite, agora: i64) -> f32 {
        let lab_h = self.line_h(11.0, 500);
        let sub_h = self.line_h(10.5, 400);
        let c = nivel(l.usado);
        self.text(x0, cy, &l.nome(), 11.0, 500, self.tinta(0xB0), 0.0);
        let pct = ia_uso::pct(l.usado);
        let pw = self.text_w(&pct, 11.0, 600);
        self.text(x0 + iw - pw, cy, &pct, 11.0, 600, a(c, 255), 0.0);
        cy += lab_h + 5.0;
        self.fill(x0, cy, iw, 5.0, 2.5, self.tinta(0x14));
        let fw = (iw * (l.usado.clamp(0.0, 100.0) / 100.0) as f32).max(if l.usado > 0.0 { 5.0 } else { 0.0 });
        if fw > 0.0 {
            self.fill(x0, cy, fw, 5.0, 2.5, a(c, 255));
        }
        cy += 5.0 + 6.0;
        // só quando a janela zera (a hora, se for hoje; senão o dia e a hora)
        if l.zera_em > agora {
            self.text(x0, cy, &tr("Zera %1").replace("%1", &quando(l.zera_em)), 10.5, 400, self.tinta(0x80), iw);
            cy += sub_h;
        }
        cy + 10.0
    }
}

// ================= a janela
#[derive(Default)]
struct S {
    g: som::Glass,
    criado: bool,
    aberto: bool,
    aberto_em: f64,
    fechado_em: u32,
    /// altura da janela em pt (conteúdo mais as margens)
    altura: f32,
    resumo: Option<Arc<Resumo>>,
    link: Option<RectF>,
    sobre_link: bool,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}

/// a altura do conteúdo para o resumo atual (passa pelo desenho sem pintar)
fn medir() -> f32 {
    let st = s();
    let mut p = Pintor { dc: None, br: None, w: LARGURA - 2.0 * MARGEM_X, escuro: ui::dark(), link: None, sobre_link: false };
    (p.desenhar(st.resumo.as_deref()) + 2.0 * MARGEM_Y).ceil()
}
unsafe fn pintar_em(dc: &ID2D1DeviceContext, fade: f32) {
    let st = s();
    let (w_, h, r) = (LARGURA, st.altura, som::menu_r());
    let pal = som::colors();
    let escuro = ui::dark();
    let Ok(br) = dc.CreateSolidColorBrush(&pal.text, None) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let tudo = rf(0.0, 0.0, w_, h);
    som::layer(dc, fade, None);
    if !st.g.glass {
        br.SetColor(&if escuro { col(0.17, 0.17, 0.18, 0.80) } else { col(0.965, 0.965, 0.965, 0.80) });
        dc.FillRoundedRectangle(&rr(tudo, r, r), &br);
    }
    if liquid::on() {
        liquid::rim0(&rt, tudo, r, escuro);
    } else {
        // borda dos menus do Sequoia: escura por fora, clara por dentro
        br.SetColor(&if escuro { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, w_ - 0.5, h - 0.5), r, r), &br, 1.0, None);
        br.SetColor(&if escuro { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.5) });
        dc.DrawRoundedRectangle(&rr(rf(1.5, 1.5, w_ - 1.5, h - 1.5), r - 1.0, r - 1.0), &br, 1.0, None);
    }
    let mut p = Pintor { dc: Some(dc), br: Some(br), w: LARGURA - 2.0 * MARGEM_X, escuro, link: None, sobre_link: st.sobre_link };
    p.desenhar(st.resumo.as_deref());
    st.link = p.link;
    dc.PopLayer();
}
fn pintar() {
    let st = s();
    if !st.aberto {
        return;
    }
    let k = ui::scale(st.g.wnd);
    let (wpx, hpx) = ((LARGURA * k).round() as i32, (st.altura * k).round() as i32);
    // abre com a mesma animação curta dos outros painéis da barra (Wi-Fi, Bateria, Tempo). Ela tinha sido desligada
    // porque o painel parecia abrir, fechar e abrir de novo; a causa era a janela aparecer antes do primeiro quadro, e
    // isso já está resolvido: o primeiro quadro (transparente) é desenhado antes de a janela aparecer
    let mo = anim::panel_in(anim::now() - st.aberto_em);
    let Some(dc) = ui::gpu_begin(&mut st.g.s, wpx, hpx, k) else { return };
    unsafe { pintar_em(&dc, mo.fade) };
    ui::gpu_end(&mut st.g.s);
    ui::gpu_scale(&st.g.s, mo.scale, wpx as f32 / 2.0, 0.0);
    som::glass_shape(&st.g, wpx, hpx, som::menu_r() * k, som::colors().tint, mo.fade, mo.scale, wpx as f32 / 2.0, 0.0);
}
/// a cada 2 s: o resumo novo e, se a altura mudou, a janela acompanha
fn atualizar() {
    let st = s();
    if !ia_uso::ligado() {
        fechar();
        return;
    }
    st.resumo = ia_uso::resumo();
    let alt = medir();
    if alt != st.altura {
        st.altura = alt;
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(st.g.wnd, &mut wr);
        }
        let k = ui::scale(st.g.wnd);
        som::glass_place(&st.g, wr.left, wr.top, (LARGURA * k).round() as i32, (alt * k).round() as i32, false);
    }
    pintar();
}
fn fechar() {
    let st = s();
    if !st.aberto {
        return;
    }
    st.aberto = false;
    st.sobre_link = false;
    st.fechado_em = unsafe { GetTickCount() };
    unsafe {
        let _ = KillTimer(st.g.wnd, T_ATUALIZA);
    }
    ui::frame_clock(st.g.wnd, WM_IA_QUADRO, false);
    som::glass_hide(&st.g);
    st.resumo = None;
    menubar::redesenhar(); // o destaque do item sai
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    let k = ui::scale(h);
    let (px, py) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            pintar();
            LRESULT(0)
        }
        WM_IA_QUADRO => {
            ui::frame_ack(h, WM_IA_QUADRO);
            pintar();
            if anim::panel_in(anim::now() - st.aberto_em).done {
                ui::frame_clock(h, WM_IA_QUADRO, false);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if w_.0 == T_ATUALIZA && st.aberto {
                atualizar();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            let sobre = st.link.is_some_and(|r| in_rect(&r, px, py));
            if sobre != st.sobre_link {
                st.sobre_link = sobre;
                pintar();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.sobre_link {
                st.sobre_link = false;
                pintar();
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let _ = SetCursor(LoadCursorW(None, if st.sobre_link { IDC_HAND } else { IDC_ARROW }).unwrap_or_default());
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            if st.link.is_some_and(|r| in_rect(&r, px, py)) {
                fechar();
                shell::open_settings("central");
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if VIRTUAL_KEY(w_.0 as u16) == VK_ESCAPE {
                fechar();
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if loword(w_.0) == WA_INACTIVE {
                fechar();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}

// ================= API
pub fn is_open() -> bool {
    SS.get().as_ref().is_some_and(|s| s.aberto)
}
/// clique no item da barra: abre embaixo dele (em cima com a barra embaixo) ou fecha
pub fn toggle(icone: RECT) {
    let st = s();
    if st.aberto {
        fechar();
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(st.fechado_em) < 300 {
        return; // o clique no item acabou de fechar o painel (perdeu o foco)
    }
    if !st.criado {
        let hi = unsafe { HINSTANCE(comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).map(|x| x.0).unwrap_or_default()) };
        if !unsafe { som::make_glass(&mut st.g, hi, w!("ShellIaPainel"), Some(proc_), false, w!("Uso de IA")) } {
            return;
        }
        st.criado = true;
    }
    st.resumo = ia_uso::resumo();
    st.altura = medir();
    st.aberto = true;
    st.aberto_em = anim::now();
    st.sobre_link = false;
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: icone.left, y: icone.bottom }, MONITOR_DEFAULTTONEAREST), &mut mi);
    }
    let k = ui::scale_mon(unsafe { MonitorFromPoint(POINT { x: icone.left, y: icone.bottom }, MONITOR_DEFAULTTONEAREST) });
    let (w_, h) = ((LARGURA * k).round() as i32, (st.altura * k).round() as i32);
    let x = icone.left.min(mi.rcMonitor.right - w_ - (5.0 * k) as i32).max(mi.rcMonitor.left + (5.0 * k) as i32);
    let mut y = icone.bottom + ((if liquid::on() { 3.0 } else { 1.0 }) * k).round() as i32;
    if menubar::embaixo() {
        y = mi.rcMonitor.top.max(icone.top - h - (6.0 * k).round() as i32); // abre para cima
    }
    // o primeiro quadro é desenhado antes de a janela aparecer: ela guardava a imagem da última vez que esteve aberta,
    // que piscava por um instante antes do quadro novo
    unsafe {
        let _ = SetWindowPos(st.g.back, HWND_TOPMOST, x, y, w_, h, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.g.wnd, HWND_TOPMOST, x, y, w_, h, SWP_NOACTIVATE);
    }
    pintar();
    som::glass_place(&st.g, x, y, w_, h, true);
    unsafe {
        let _ = SetForegroundWindow(st.g.wnd);
        let _ = SetFocus(st.g.wnd);
        SetTimer(st.g.wnd, T_ATUALIZA, 2000, None);
    }
    ui::frame_clock(st.g.wnd, WM_IA_QUADRO, true); // a animação de abrir
    menubar::redesenhar(); // destaque do item
}
