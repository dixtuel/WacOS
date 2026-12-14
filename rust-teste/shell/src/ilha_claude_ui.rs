// ---- o Claude na Ilha (ajuste ilha_claude, desligado por padrão; incluído no ilha.rs). Enquanto o Claude Code trabalha,
// a ilha fechada vira uma atividade como o timer: a estrela do Claude girando à esquerda e os tokens da sessão à direita
// (com música tocando, a estrela entra no lugar das barrinhas). Aberta, a aba Claude mostra o uso: a sessão, a janela de
// 5 horas e o dia, com o custo estimado pelo preço da API. Os números vêm do ilha_claude.rs (só arquivos locais).

const CLAUDE_COR: Cor = Cor { r: 0.851, g: 0.467, b: 0.341, a: 1.0 };
// o 149 é o TM_SOME (ilha.rs), que vem antes no proc_: o timer da estrela era morto no primeiro tique
const TM_CLAUDE: usize = 150;
// o WM_APP + 32 é o WM_IL_LETRA (ilha.rs), que vem antes no proc_: os avisos do Claude nunca chegavam
const WM_IL_CLAUDE: u32 = WM_APP + 12;
/// o período armado do TM_CLAUDE (0 = desligado); re-armar a cada update_timers adiaria o disparo
static RITMO_CLAUDE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn claude_on() -> bool {
    s().claude_on
}
fn claude_ativo() -> bool {
    let st = s();
    st.claude_on && st.cl.ativo
}
/// chamado pela thread de leitura do ilha_claude quando o que aparece mudou
fn claude_aviso() {
    post(WM_IL_CLAUDE, 0, 0);
}
/// liga/desliga a leitura conforme os ajustes (no reload)
fn claude_liga() {
    let st = s();
    let on = st.claude_on && st.on && st.foto.is_none();
    crate::ilha_claude::liga(on, claude_aviso);
    if !on {
        st.cl = Default::default();
    }
    if !st.claude_on && st.tab == TAB_CLAUDE {
        st.tab = TAB_HOME;
    }
}
/// chegou um estado novo da leitura
fn claude_chegou() {
    let st = s();
    st.cl = if st.claude_on { crate::ilha_claude::estado() } else { Default::default() };
    update();
    if st.shown && !st.running && matches!(st.mode, Mode::Claude | Mode::Media | Mode::Open) {
        paint();
    }
}
/// a estrela anda: atividade fechada, as barrinhas trocadas pela estrela na música, ou a aba aberta com ele trabalhando
fn claude_anima() -> bool {
    let st = s();
    st.shown && claude_ativo() && (st.mode == Mode::Claude || (st.mode == Mode::Media && !st.t_run) || (st.mode == Mode::Open && st.tab == TAB_CLAUDE))
}
fn claude_timers() {
    let st = s();
    let ms = if claude_anima() && !crate::leve::tela_apagada() && !anim::reduce_motion() {
        if crate::leve::economia() { 100 } else { 50 }
    } else {
        0
    };
    if RITMO_CLAUDE.swap(ms, Ordering::Relaxed) != ms {
        unsafe {
            if ms > 0 {
                SetTimer(st.wnd, TM_CLAUDE, ms, None);
            } else {
                let _ = KillTimer(st.wnd, TM_CLAUDE);
            }
        }
    }
}
fn claude_tempo() -> Option<f64> {
    if claude_anima() && !anim::reduce_motion() { Some(anim::now()) } else { None }
}

/// a estrela do Claude: oito raios redondos; com `t` (ms) eles pulsam um atrás do outro e ela gira devagar
unsafe fn claude_spark(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, c: Ponto, r: f32, cor: Cor, t: Option<f64>) {
    use std::f32::consts::TAU;
    let giro = t.map(|t| ((t / 7000.0) % 1.0) as f32 * TAU).unwrap_or(0.0);
    br.SetColor(&tinta(&cor));
    let traco = redondo();
    let w = (r * 0.30).max(1.3);
    for i in 0..8 {
        let a = giro + i as f32 / 8.0 * TAU;
        let k = match t {
            Some(t) => 0.55 + 0.45 * (0.5 + 0.5 * ((t / 1000.0 * 4.0) as f32 - i as f32 * TAU / 8.0).sin()),
            None => if i % 2 == 0 { 1.0 } else { 0.72 },
        };
        let (sn, cs) = a.sin_cos();
        dc.DrawLine(pt(c.x + cs * r * 0.12, c.y + sn * r * 0.12), pt(c.x + cs * r * k, c.y + sn * r * k), br, w, traco.as_ref());
    }
}
/// o mascote do Claude Code, em pixels como na tela de boas-vindas dele: o corpo com os dois olhos vazados, os bracinhos
/// e quatro perninhas. Grade de 18 x 5 (pixels de terminal: o dobro de altos que largos); `x`, `y` = canto de cima à
/// esquerda do corpo inteiro (bracinhos incluídos), `w` = largura (bracinho a bracinho)
unsafe fn claude_mascote(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32, cor: Cor) {
    // (linha, primeira coluna, última coluna); colunas 1 a 16 são as usadas
    const PIX: [(u8, u8, u8); 10] = [
        (0, 3, 14),
        (1, 3, 4), // o olho esquerdo é a coluna 5
        (1, 6, 11),
        (1, 13, 14), // o direito, a 12
        (2, 1, 16), // os bracinhos
        (3, 3, 14),
        (4, 4, 4), // as perninhas
        (4, 6, 6),
        (4, 11, 11),
        (4, 13, 13),
    ];
    let p = w / 16.0;
    br.SetColor(&tinta(&cor));
    for &(ln, a, b) in PIX.iter() {
        let (x0, y0) = (x + (a as f32 - 1.0) * p, y + ln as f32 * 2.0 * p);
        // um tiquinho a mais para as linhas não deixarem frestas entre si
        dc.FillRectangle(&rf(x0, y0, x0 + (b - a + 1) as f32 * p + 0.3, y0 + 2.0 * p + 0.3), br);
    }
}
/// "45s", "2m 13s", "1h 05m"
fn claude_dur(ms: i64) -> String {
    let s_ = (ms.max(0) / 1000) as i64;
    if s_ < 60 {
        format!("{s_}s")
    } else if s_ < 3600 {
        format!("{}m {:02}s", s_ / 60, s_ % 60)
    } else {
        format!("{}h {:02}m", s_ / 3600, s_ / 60 % 60)
    }
}
fn claude_agora_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// fechada: a estrela à esquerda e os tokens da sessão à direita (com duas ou mais trabalhando, "×2" junto da estrela)
unsafe fn draw_claude_fechada(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, wing_l: f32, wing_r: f32, cy: f32, closed_h: f32) {
    let st = s();
    let f = fonts();
    let r = (closed_h * 0.34).clamp(5.0, 7.5);
    claude_spark(dc, br, pt(wing_l + 9.0, cy), r, CLAUDE_COR, claude_tempo());
    if st.cl.n_ativos > 1 {
        text(dc, br, &format!("×{}", st.cl.n_ativos), &f.small, rf(wing_l + 19.0, cy - 7.0, wing_l + 44.0, cy + 7.0), GRAY);
    }
    let t = crate::ilha_claude::curto(st.cl.sessao.total());
    text(dc, br, &t, &f.wing_r, rf(wing_r - 60.0, cy - 8.0, wing_r, cy + 8.0), CLAUDE_COR);
}

/// aberta, a aba Claude (300 x 106 pt; no painel grande, ampliada pelo `aba`)
unsafe fn draw_claude(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, b: RectF, y0: f32) {
    let st = s();
    let f = fonts();
    let cl = st.cl.clone();
    let (l, r) = (b.left + 14.0, b.right - 14.0);
    // a linha de cima: a estrela, "Claude Code" e o estado
    // aberta, o mascote do Claude Code (a estrela girando fica só na ilha fechada)
    claude_mascote(dc, br, l, y0 + 2.0, 22.0, CLAUDE_COR);
    text(dc, br, "Claude Code", &f.title, rf(l + 28.0, y0 + 1.0, r - 110.0, y0 + 18.0), WHITE);
    let (estado, cor) = if !cl.pronto {
        (tr("Lendo…"), GRAY)
    } else if cl.ativo {
        let d = if cl.desde_ms > 0 { format!(" · {}", claude_dur(claude_agora_ms() - cl.desde_ms)) } else { String::new() };
        (format!("{}{d}", tr("Trabalhando")), CLAUDE_COR)
    } else {
        (tr("Em espera"), GRAY)
    };
    text(dc, br, &estado, &f.small_r, rf(r - 140.0, y0 + 3.0, r, y0 + 17.0), cor);
    // a sessão: o nome que o Claude Code deu e a pasta
    let mut quem = cl.nome.clone();
    if !cl.projeto.is_empty() {
        if !quem.is_empty() {
            quem.push_str(" · ");
        }
        quem.push_str(&cl.projeto);
    }
    if quem.is_empty() {
        quem = tr("Nenhuma sessão hoje");
    }
    text(dc, br, &quem, &f.sub, rf(l, y0 + 20.0, r, y0 + 35.0), GRAY);
    // três colunas: sessão, janela de 5 h e hoje. Com uma leitura recente dos limites do plano (ilha_claude::limites),
    // a janela ganha o "% usado" de verdade; sem ela, só as estimativas
    let cw = (r - l) / 3.0;
    let agora = claude_agora_ms();
    let cols: [(String, &crate::ilha_claude::Uso); 3] = [(tr("Esta sessão"), &cl.sessao), (tr("Janela de 5 h"), &cl.janela), (tr("Hoje"), &cl.hoje)];
    let yc = y0 + 42.0;
    for (i, (nome, u)) in cols.iter().enumerate() {
        let x = l + cw * i as f32;
        let caixa = |dy: f32| rf(x, yc + dy, x + cw - 8.0, yc + dy + 13.0);
        if i > 0 {
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.10)));
            dc.FillRectangle(&rf(x - 6.0, yc + 2.0, x - 5.0, yc + 50.0), br);
        }
        text(dc, br, nome, &f.small, caixa(0.0), GRAY2);
        text(dc, br, &format!("{} tok", crate::ilha_claude::curto(u.total())), &f.title, rf(x, yc + 13.0, x + cw - 8.0, yc + 30.0), WHITE);
        let custo = if u.total() == 0 { String::new() } else { format!("≈ {}{}", crate::ilha_claude::dolar(u.custo), if u.sem_preco { "+" } else { "" }) };
        match i {
            1 => {
                // "31% · ≈ $12.05" e, embaixo, quando zera
                let mut seg: Vec<(String, Cor)> = Vec::new();
                if let Some(lim) = cl.limite_5h {
                    seg.push((format!("{}%", lim.pct), claude_nivel(lim.pct)));
                    if !custo.is_empty() {
                        seg.push((format!(" · {custo}"), GRAY));
                    }
                } else if !custo.is_empty() {
                    seg.push((custo, GRAY));
                }
                claude_trechos(dc, br, &seg, caixa(30.0));
                let falta = cl.janela_fim_ms - agora;
                if cl.janela_fim_ms > 0 && falta > 0 {
                    text(dc, br, &format!("{} {}", tr("zera em"), claude_falta(falta)), &f.small, caixa(42.0), CLAUDE_COR);
                } else {
                    text(dc, br, &tr("nenhuma aberta"), &f.small, caixa(42.0), GRAY2);
                }
            }
            _ => text(dc, br, &custo, &f.small, caixa(30.0), GRAY),
        }
    }
}
/// a cor do quanto do limite já foi: normal, laranja a partir de 70 %, vermelho a partir de 90 %
fn claude_nivel(pct: u8) -> Cor {
    if pct >= 90 {
        RED
    } else if pct >= 70 {
        ORANGE
    } else {
        WHITE
    }
}
/// quanto falta para zerar, em minutos cheios: "12m", "1h 04m", "3d 4h"
fn claude_falta(ms: i64) -> String {
    let m = (ms.max(0) + 59_999) / 60_000;
    if m < 60 {
        format!("{m}m")
    } else if m < 24 * 60 {
        format!("{}h {:02}m", m / 60, m % 60)
    } else {
        format!("{}d {}h", m / (24 * 60), m / 60 % 24)
    }
}
/// uma linha em pedaços de cores diferentes, um depois do outro (cortada no fim da caixa)
unsafe fn claude_trechos(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, seg: &[(String, Cor)], caixa: RectF) {
    let f = fonts();
    let mut x = caixa.left;
    for (t, c) in seg {
        if x >= caixa.right {
            break;
        }
        text(dc, br, t, &f.small, rf(x, caixa.top, caixa.right, caixa.bottom), *c);
        x += largura_texto(t, &f.small);
    }
}
