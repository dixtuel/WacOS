// ---- o painel da Ilha, melhorias de 01/12/2026 (pedido com prints: chat cortado, memória em árvore, volume do Spotify,
// Copiados estreito, timer só com botões, Meu PC simples, Início vazio, animações duras). Incluído no fim do ilha.rs
// (include!), então usa tudo de lá. Aqui:
// - molas por chave (hover, rolagem, rodas do timer, entrada das bolhas e das seções), todas com um pouco de quique;
// - Conversa em bolhas com quebra de linha e rolagem, o "digitando" da IA com o mascote no teclado, letra a letra;
// - o campo de escrever com cursor, seleção, Ctrl+A/C/X/V, setas, Home/End e Delete;
// - Memória como neurônios (nós que flutuam, sinapses curvas com pulsos) e o texto inteiro no cartão;
// - Timer como o do app Relógio (rodas de horas/min/seg, recentes, anel, pausar/retomar/cancelar e o som);
// - Copiados na largura toda, Meu PC com GPU, discos (leitura/escrita), bateria e gráficos, e o Início com widgets.

#[derive(Default)]
struct MolaE {
    x: f32,
    v: f32,
    t: f32,
    at: f64,
    visto: f64,
}
#[derive(Default)]
struct Px {
    molas: HashMap<u64, MolaE>,
    // a conversa
    chat_alvo: f32,
    chat_max: f32,
    chat_seguir: bool,
    chat_n: Option<usize>,
    rev_at: f64,
    rev_i: usize,
    chat_txt: Vec<String>,
    chat_txt_orig: Vec<String>, // a resposta inteira (com as fontes), para os cartões
    copiado_i: i32,
    copiado_at: f64,
    // o campo de escrever
    cur: usize,
    ancora: Option<usize>,
    tecla_at: f64,
    // a memória
    mem_sel: i32,
    // os copiados
    clip_alvo: f32,
    clip_max: f32,
    // o timer: as rodas (o giro não volta ao zero: a mola anda sem pular de 59 para 0) e o arrasto (coluna, y0, giro0, atual, mexeu)
    giro: [i32; 3],
    giro_lido: bool,
    tique: [Option<i32>; 3],
    // a Central de Controle: as barras (na janela), o valor posto e quando, e a última leitura
    cc_barra: [RectF; 2],
    cc_v: [f32; 2],
    cc_at: [f64; 2],
    cc_lido: f64,
    voz_aviso_at: f64,
    voz_aviso_txt: String, // o texto do aviso (vazio: o da voz do Gemini sem cota)
    // a lista de conversas: a rolagem; os Ajustes: as barras de volume (na janela)
    conv_alvo: f32,
    conv_max: f32,
    aj_barra: [RectF; 2],
    // a ligação
    liga: bool,
    liga_at: f64,
    liga_mudo: bool,
    liga_erros: u32,
    arrasto: Option<(usize, f32, f32, f32, bool)>,
    // o volume do app: a barra (na janela) e o valor que a pessoa acabou de pôr
    vol_barra: RectF,
    vol_v: f32,
    vol_at: f64,
}
static PX: Global<Option<Px>> = Global::new(None);
fn px() -> &'static mut Px {
    PX.get().get_or_insert_with(|| Px { voz_aviso_at: -1e9, chat_seguir: true, mem_sel: -1, copiado_i: -1, rev_i: usize::MAX, giro: [0, 5, 0], ..Default::default() })
}

// ---- molas por chave
const K_CHAT: u64 = 0xA100_0000_0000_0001;
const K_CLIP: u64 = 0xA100_0000_0000_0002;
const K_LADO: u64 = 0xA100_0000_0000_0003;
const K_GIRO: u64 = 0xA100_0000_0000_0010;
const K_BOLHA: u64 = 0xA200_0000_0000_0000;
const K_ANEL: u64 = 0xA300_0000_0000_0000;
const K_VOL: u64 = 0xA100_0000_0000_0020;
fn chave(id: HitId, arg: i32) -> u64 {
    (1u64 << 60) | ((id as u64) << 32) | (arg as u32 as u64)
}
fn mola_k(k: u64, alvo: f32, resp: f32, damp: f32, eps: f32, nasce: Option<f32>) -> f32 {
    let now = anim::now();
    let fixo = s().foto.is_some() || anim::reduce_motion();
    let m = px().molas.entry(k).or_insert(MolaE { x: nasce.unwrap_or(alvo), v: 0.0, t: alvo, at: now, visto: now });
    m.t = alvo;
    m.visto = now;
    if fixo {
        (m.x, m.v, m.at) = (alvo, 0.0, now);
        return alvo;
    }
    let dt = (now - m.at).clamp(0.0, 64.0) as f32;
    m.at = now;
    let mut sp = Spr { x: m.x, v: m.v, t: alvo };
    let anda = sp.step(dt.max(0.01), resp, damp, eps);
    (m.x, m.v) = (sp.x, sp.v);
    if anda {
        start_frames();
    }
    m.x
}
/// 0..1 com quique (hover, entradas)
fn mola(k: u64, alvo: f32) -> f32 {
    mola_k(k, alvo, 0.36, 0.56, 0.002, None)
}
/// pixels (rolagem): um quique pequeno
fn mola_px(k: u64, alvo: f32) -> f32 {
    mola_k(k, alvo, 0.34, 0.82, 0.05, None)
}
/// nasce em 0 e vai a 1 com um pulinho (a bolha nova, o anel do timer)
fn surge(k: u64) -> f32 {
    mola_k(k, 1.0, 0.42, 0.55, 0.002, Some(0.0))
}
fn mola_poe(k: u64, x: f32) {
    let now = anim::now();
    let m = px().molas.entry(k).or_insert(MolaE { x, v: 0.0, t: x, at: now, visto: now });
    (m.x, m.v, m.t, m.at) = (x, 0.0, x, now);
}
/// alguma mola vista há pouco ainda se mexe (o frame() continua)
fn px_movendo() -> bool {
    let now = anim::now();
    PX.get().as_ref().is_some_and(|p| p.molas.values().any(|m| now - m.visto < 250.0 && (m.x != m.t || m.v != 0.0)))
}
/// o hover animado: 0..1 (passa do 1 um tiquinho ao entrar)
fn hq(id: HitId, arg: i32) -> f32 {
    mola(chave(id, arg), if hover(id, arg) { 1.0 } else { 0.0 })
}
/// apertado agora (para afundar o botão)
fn apertado(id: HitId, arg: i32) -> bool {
    let st = s();
    st.press_hit == id && st.press_arg == arg && hover(id, arg)
}
/// o retângulo do desenho escalado (painel) nas coordenadas da janela, como o add_hit
fn xf_rect(r: RectF) -> RectF {
    match ia().hitxf {
        Some(m) => {
            let t = |x: f32, y: f32| (x * m.M11 + y * m.M21 + m.M31, x * m.M12 + y * m.M22 + m.M32);
            let (a, b) = (t(r.left, r.top), t(r.right, r.bottom));
            rf(a.0, a.1, b.0, b.1)
        }
        None => r,
    }
}

// ---- texto
/// fonte com quebra de linha (o texto começa em cima)
fn fonte_q(tam: f32, peso: DWRITE_FONT_WEIGHT) -> IDWriteTextFormat {
    static F: Global<Option<HashMap<(u32, i32), IDWriteTextFormat>>> = Global::new(None);
    let m = F.get().get_or_insert_with(HashMap::new);
    m.entry(((tam * 10.0) as u32, peso.0))
        .or_insert_with(|| {
            let tf = ui::format(tam, peso, false, DWRITE_TEXT_ALIGNMENT_LEADING);
            unsafe {
                let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_WRAP);
                let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            }
            tf
        })
        .clone()
}
/// fonte de uma linha (com reticências) em qualquer alinhamento
fn fonte_n(tam: f32, peso: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT) -> IDWriteTextFormat {
    static F: Global<Option<HashMap<(u32, i32, i32), IDWriteTextFormat>>> = Global::new(None);
    let m = F.get().get_or_insert_with(HashMap::new);
    m.entry(((tam * 10.0) as u32, peso.0, al.0)).or_insert_with(|| fmt(tam, peso, al, false)).clone()
}
/// largura e altura do texto com quebra em `larg`
fn medir(t: &str, tf: &IDWriteTextFormat, larg: f32) -> (f32, f32) {
    if t.is_empty() {
        return (0.0, 0.0);
    }
    unsafe {
        if let Ok(lay) = ui::dw().CreateTextLayout(&w(t), tf, larg.max(10.0), 10000.0) {
            let mut m = DWRITE_TEXT_METRICS::default();
            if lay.GetMetrics(&mut m).is_ok() {
                return (m.widthIncludingTrailingWhitespace.min(larg), m.height);
            }
        }
    }
    (larg, 16.0)
}
const SIRI: [u32; 4] = [0xff8a3d, 0xff4fa3, 0x7a5cff, 0x3db8ff];
fn acc() -> Cor {
    let x = ui::accent();
    col(x.r, x.g, x.b, 1.0)
}
fn alfa(c: Cor, a: f32) -> Cor {
    col(c.r, c.g, c.b, a)
}

// ---- animações do mascote e da IA
/// os três pontinhos do "pensando": pulam em onda, nas cores da Siri, com brilho
unsafe fn pensando_pontos(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, x: f32, cy: f32, k: f32) {
    let t = (anim::now() / 1000.0) as f32;
    for i in 0..3 {
        let f = t * 6.0 - i as f32 * 0.7;
        let up = f.sin().max(0.0);
        let y = cy - up * 4.0 * k;
        let r = (2.3 + up * 0.8) * k;
        let c = hexcor(SIRI[(i + 1) % 4], 1.0);
        mancha(dc, pt(x + i as f32 * 8.5 * k, y), r * 3.2, r * 3.2, alfa(c, 0.18 + 0.3 * up));
        br.SetColor(&tinta(&clarear(c, 0.15 * up)));
        dc.FillEllipse(&ell(pt(x + i as f32 * 8.5 * k, y), r, r), br);
    }
}
/// partículas em órbita (o mascote pensando): três luzes com rastro numa elipse inclinada
unsafe fn orbita(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, c: Ponto, raio: f32) {
    if anim::reduce_motion() {
        return;
    }
    let t = (anim::now() / 1000.0) as f32;
    for i in 0..3 {
        let cor = hexcor(SIRI[i + 1], 1.0);
        for j in 0..7 {
            let a = t * 2.4 + i as f32 * 2.094 - j as f32 * 0.09;
            let p = pt(c.x + a.cos() * raio, c.y + a.sin() * raio * 0.42 - a.cos() * raio * 0.12);
            let k = 1.0 - j as f32 / 7.0;
            br.SetColor(&tinta(&alfa(clarear(cor, 0.2), 0.85 * k)));
            dc.FillEllipse(&ell(p, raio * 0.06 * k + 0.6, raio * 0.06 * k + 0.6), br);
            if j == 0 {
                mancha(dc, p, raio * 0.28, raio * 0.28, alfa(cor, 0.35));
            }
        }
    }
}
/// a resposta nova aparece letra a letra no painel
fn px_revelando() -> bool {
    let p = px();
    let a = ia();
    let a_hist = conversa();
    if p.rev_i >= a_hist.len() || s().foto.is_some() {
        return false;
    }
    let _ = &a;
    let n = sem_comandos(&a_hist[p.rev_i].1).chars().count();
    ((anim::now() - p.rev_at) / 1000.0 * 85.0) < n as f64
}
/// o humor do mascote no painel: digitando (a pessoa escreve ou a resposta chega), pensando, ouvindo, falando
fn px_humor() -> Option<(Humor, Adereco, f32)> {
    let a = ia();
    let p = px();
    let now = anim::now();
    let lv = a.bars[0].max(a.bars[2]).max(a.bars[4]);
    if a.fase == IaFase::Pensando && a.no_painel {
        return Some((Humor::Pensando, Adereco::Nada, 0.0));
    }
    if a.no_painel && a.fase == IaFase::Resposta && px_revelando() {
        return Some((Humor::Parado, Adereco::Teclado, 0.0));
    }
    if a.digitando && now - p.tecla_at < 1100.0 {
        return Some((Humor::Parado, Adereco::Teclado, 0.0));
    }
    if a.digitando {
        return Some((Humor::Ouvindo, Adereco::Nada, 0.0));
    }
    let _ = lv;
    None
}

// ---- o campo de escrever: cursor, seleção e atalhos
fn ed_len() -> usize {
    ia().escrito.chars().count()
}
fn byte_de(t: &str, ci: usize) -> usize {
    t.char_indices().nth(ci).map(|x| x.0).unwrap_or(t.len())
}
fn ed_norm() {
    let n = ed_len();
    let p = px();
    p.cur = p.cur.min(n);
    if let Some(a) = p.ancora {
        p.ancora = Some(a.min(n));
    }
}
fn ed_sel() -> Option<(usize, usize)> {
    ed_norm();
    let p = px();
    p.ancora.filter(|&a| a != p.cur).map(|a| (a.min(p.cur), a.max(p.cur)))
}
fn ed_apaga_sel() -> bool {
    let Some((a, b)) = ed_sel() else { return false };
    let t = &mut ia().escrito;
    let (ba, bb) = (byte_de(t, a), byte_de(t, b));
    t.replace_range(ba..bb, "");
    let p = px();
    p.cur = a;
    p.ancora = None;
    true
}
fn ed_insere(s_: &str) {
    ed_apaga_sel();
    ed_norm();
    let livre = 500usize.saturating_sub(ed_len());
    let novo: String = s_.chars().map(|c| if matches!(c, '\r' | '\n' | '\t') { ' ' } else { c }).filter(|c| *c >= ' ').take(livre).collect();
    let n = novo.chars().count();
    let t = &mut ia().escrito;
    let b = byte_de(t, px().cur);
    t.insert_str(b, &novo);
    px().cur += n;
    px().ancora = None;
}
fn ed_texto_sel() -> String {
    match ed_sel() {
        Some((a, b)) => ia().escrito.chars().skip(a).take(b - a).collect(),
        None => String::new(),
    }
}
fn ler_area_transf(h: HWND) -> String {
    let mut s_ = String::new();
    unsafe {
        if OpenClipboard(h).is_ok() {
            if let Ok(hh) = GetClipboardData(13) {
                let p = GlobalLock(HGLOBAL(hh.0)) as *const u16;
                if !p.is_null() {
                    let mut n = 0;
                    while *p.add(n) != 0 && n < 4000 {
                        n += 1;
                    }
                    s_ = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                    let _ = GlobalUnlock(HGLOBAL(hh.0));
                }
            }
            let _ = CloseClipboard();
        }
    }
    s_
}
/// WM_CHAR com o campo ativo: letras, Enter (manda), Esc (sai) e Backspace; os Ctrl+ ficam no px_tecla
fn px_char(c: u32) {
    let a = ia();
    px().tecla_at = anim::now();
    // o campo da busca de vozes: o Enter busca (não manda para o assistente)
    if c == 13 && vz_buscando() {
        let q = a.escrito.trim().to_string();
        escrita_fim();
        vz_busca_executa(q);
        start_frames();
        return;
    }
    match c {
        13 => {
            let q = a.escrito.trim().to_string();
            a.escrito.clear();
            (px().cur, px().ancora) = (0, None);
            escrita_fim();
            if !q.is_empty() {
                ia_escreve(q);
            }
        }
        27 => escrita_fim(),
        8 => {
            if !ed_apaga_sel() {
                ed_norm();
                let p = px();
                if p.cur > 0 {
                    let t = &mut a.escrito;
                    let (b0, b1) = (byte_de(t, p.cur - 1), byte_de(t, p.cur));
                    t.replace_range(b0..b1, "");
                    p.cur -= 1;
                }
            }
        }
        c if c >= 32 && c != 127 => {
            if let Some(ch) = char::from_u32(c) {
                ed_insere(&ch.to_string());
            }
        }
        _ => {}
    }
    a.escrito_at = anim::now();
}
/// WM_KEYDOWN com o campo ativo: Ctrl+A/C/X/V, setas (Shift seleciona), Home/End, Delete, Ctrl+Backspace
fn px_tecla(h: HWND, vk: u32) -> bool {
    if !ia().digitando {
        return false;
    }
    // Ctrl ou Alt (o "Cmd" do teclado de Mac no WacOS)
    let (ctrl, shift) = unsafe { (GetKeyState(VK_CONTROL.0 as i32) < 0 || GetKeyState(VK_MENU.0 as i32) < 0, GetKeyState(VK_SHIFT.0 as i32) < 0) };
    ed_norm();
    let n = ed_len();
    let p = px();
    let anda = |novo: usize| {
        let p = px();
        if shift {
            if p.ancora.is_none() {
                p.ancora = Some(p.cur);
            }
        } else {
            p.ancora = None;
        }
        p.cur = novo;
    };
    // o começo da palavra antes/depois do cursor (Ctrl+setas)
    let palavra = |dir: i32| -> usize {
        let cs: Vec<char> = ia().escrito.chars().collect();
        let mut i = px().cur;
        if dir < 0 {
            while i > 0 && cs[i - 1] == ' ' {
                i -= 1;
            }
            while i > 0 && cs[i - 1] != ' ' {
                i -= 1;
            }
        } else {
            while i < cs.len() && cs[i] != ' ' {
                i += 1;
            }
            while i < cs.len() && cs[i] == ' ' {
                i += 1;
            }
        }
        i
    };
    match vk {
        0x41 if ctrl => {
            p.ancora = Some(0);
            p.cur = n;
        }
        0x43 if ctrl => {
            let t = ed_texto_sel();
            if !t.is_empty() {
                copy_text(&t);
            }
        }
        0x58 if ctrl => {
            let t = ed_texto_sel();
            if !t.is_empty() {
                copy_text(&t);
                ed_apaga_sel();
            }
        }
        0x56 if ctrl => {
            let t = ler_area_transf(h);
            if !t.is_empty() {
                ed_insere(&t);
            }
        }
        0x08 if ctrl => {
            if !ed_apaga_sel() {
                let i = palavra(-1);
                let t = &mut ia().escrito;
                let (b0, b1) = (byte_de(t, i), byte_de(t, px().cur));
                t.replace_range(b0..b1, "");
                px().cur = i;
            }
        }
        x if x == VK_LEFT.0 as u32 => {
            let alvo = if ctrl { palavra(-1) } else if !shift && ed_sel().is_some() { ed_sel().unwrap().0 } else { p.cur.saturating_sub(1) };
            anda(alvo);
        }
        x if x == VK_RIGHT.0 as u32 => {
            let alvo = if ctrl { palavra(1) } else if !shift && ed_sel().is_some() { ed_sel().unwrap().1 } else { (p.cur + 1).min(n) };
            anda(alvo);
        }
        x if x == VK_HOME.0 as u32 => anda(0),
        x if x == VK_END.0 as u32 => anda(n),
        x if x == VK_DELETE.0 as u32 => {
            if !ed_apaga_sel() && p.cur < n {
                let t = &mut ia().escrito;
                let (b0, b1) = (byte_de(t, p.cur), byte_de(t, p.cur + 1));
                t.replace_range(b0..b1, "");
            }
        }
        _ => return false,
    }
    px().tecla_at = anim::now();
    ia().escrito_at = anim::now();
    true
}
/// o texto do campo: rola para o cursor ficar à vista, a seleção em cor de destaque e o cursor piscando
unsafe fn px_campo_texto(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, trr: RectF, cy: f32, t: &str, c: Cor) {
    let f = fonts();
    let a = ia();
    if !a.digitando {
        text(dc, br, t, &f.sub, trr, c);
        return;
    }
    ed_norm();
    let p = px();
    let larg = trr.right - trr.left - 4.0;
    let prefixo = |i: usize| largura_texto(&a.escrito.chars().take(i).collect::<String>(), &f.sub);
    let xc = prefixo(p.cur);
    let desl = (xc - larg).max(0.0);
    dc.PushAxisAlignedClip(&rf(trr.left - 2.0, trr.top, trr.right, trr.bottom), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    if let Some((s0, s1)) = ed_sel() {
        let (x0, x1) = (prefixo(s0) - desl, prefixo(s1) - desl);
        br.SetColor(&tinta(&alfa(acc(), 0.38)));
        dc.FillRoundedRectangle(&comum::rr(rf(trr.left + x0, cy - 9.0, trr.left + x1, cy + 9.0), 3.0, 3.0), br);
    }
    if !a.escrito.is_empty() {
        text(dc, br, &a.escrito.clone(), &f.sub, rf(trr.left - desl, trr.top, trr.left - desl + 6000.0, trr.bottom), WHITE);
    }
    dc.PopAxisAlignedClip();
    // o cursor fica aceso enquanto digita e pisca parado
    let pisca = anim::now() - p.tecla_at < 600.0 || ((anim::now() - a.escrito_at) / 530.0) % 2.0 < 1.0;
    if pisca && ed_sel().is_none() {
        let x = trr.left + xc - desl + 0.5;
        br.SetColor(&tinta(&acc()));
        dc.DrawLine(pt(x, cy - 8.0), pt(x, cy + 8.0), br, 1.6, None);
    }
}

// ---- a Conversa em bolhas
unsafe fn px_conversa(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, ca: RectF) {
    if px().liga {
        px_ligacao(dc, br, ca);
        return;
    }
    // a coluna das conversas à esquerda (como no Claude e no ChatGPT)
    let ca = if ca.right - ca.left > 480.0 {
        let lr = rf(ca.left, ca.top, ca.left + 170.0, ca.bottom);
        px_lista_conversas(dc, br, lr);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.07)));
        dc.DrawLine(pt(lr.right + 8.0, ca.top), pt(lr.right + 8.0, ca.bottom), br, 0.8, None);
        rf(lr.right + 18.0, ca.top, ca.right, ca.bottom)
    } else {
        ca
    };
    let a = ia();
    let f = fonts();
    let p = px();
    let ac = acc();
    let now = anim::now();
    let campo_h = 32.0;
    let mw = if a.mascote { 42.0 } else { 0.0 };
    let campo = rf(ca.left + mw, ca.bottom - campo_h, ca.right, ca.bottom);
    if a.on {
        draw_entrada(dc, br, campo);
    }
    let pensando = a.fase == IaFase::Pensando && a.no_painel;
    if a.mascote {
        // o mascote ao lado do campo: digita quando a pessoa escreve e quando a resposta chega, pensa com as luzes
        let c = pt(ca.left + 18.0, (campo.top + campo.bottom) / 2.0 + 2.0);
        let (hm, ad, lv) = px_humor().unwrap_or(match a.fase {
            IaFase::Ouvindo => (Humor::Ouvindo, Adereco::Nada, a.bars[0].max(a.bars[2])),
            IaFase::Resposta if a.erro => (Humor::Erro, Adereco::Nada, 0.0),
            IaFase::Resposta if crate::voz::falando() => (Humor::Falando, Adereco::Nada, a.bars[0].max(a.bars[2])),
            _ => (Humor::Parado, Adereco::Nada, 0.0),
        });
        mancha(dc, c, 26.0, 22.0, alfa(masc_cor(), 0.28));
        draw_mascote(dc, br, c, 30.0, hm, lv, ad, -1.0);
        if pensando {
            orbita(dc, br, pt(c.x, c.y - 2.0), 22.0);
        }
    }
    voz_aviso_etiqueta(dc, br, campo.left, campo.top - 26.0, campo.right - campo.left);
    // a IA e o modelo em uso, em cima (clicar abre a lista)
    px_seletor_ia(dc, br, rf(ca.left, ca.top, ca.right, ca.top + 24.0));
    let ca = rf(ca.left, ca.top + 32.0, ca.right, ca.bottom);
    let area = rf(ca.left, ca.top, ca.right, campo.top - if anim::now() - px().voz_aviso_at < 8000.0 { 32.0 } else { 10.0 });
    // as mensagens: (minha?, texto, erro)
    let mut msgs: Vec<(bool, String, bool)> = Vec::new();
    // a conversa guardada em disco (sobrevive ao reinício; 01/12/2026)
    let hist = conversa().clone();
    for (u, r) in &hist {
        msgs.push((true, u.clone(), false));
        msgs.push((false, sem_comandos(r), false));
    }
    if (pensando || (a.no_painel && a.fase == IaFase::Resposta && a.erro)) && !a.ouvido.is_empty() {
        msgs.push((true, a.ouvido.clone(), false));
    }
    if pensando && !a.resp.is_empty() {
        msgs.push((false, sem_comandos(&a.resp), false));
    }
    if a.no_painel && a.fase == IaFase::Resposta && a.erro && !a.resp.is_empty() {
        msgs.push((false, a.resp.clone(), true));
    }
    // a resposta nova: letra a letra
    let n = hist.len();
    match p.chat_n {
        Some(v) if n > v => {
            p.rev_at = now;
            p.rev_i = n - 1;
            p.chat_seguir = true;
        }
        Some(v) if n < v => p.rev_i = usize::MAX,
        _ => {}
    }
    p.chat_n = Some(n);
    if msgs.is_empty() && !pensando {
        let my = (area.top + area.bottom) / 2.0;
        sym(dc, br, "captions.bubble.fill", around((area.left + area.right) / 2.0, my - 22.0, 34.0, 30.0), col(1.0, 1.0, 1.0, 0.18));
        text(dc, br, &tr("Aperte Win+J e fale com a IA."), &fonte_n(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER), rf(area.left, my + 2.0, area.right, my + 20.0), GRAY);
        px_menu_ia(dc, br);
        return;
    }
    let tf = fonte_q(12.5, DWRITE_FONT_WEIGHT_NORMAL);
    let larg = area.right - area.left - 8.0;
    let maxw = (larg * 0.78).max(120.0);
    let (padx, pady, gap, rot) = (11.0, 7.0, 6.0, 15.0);
    // (minha, y, largura, altura, texto mostrado, erro, índice, rótulo, fontes)
    let mut blocos: Vec<(bool, f32, f32, f32, String, bool, usize, bool, Vec<(String, String)>)> = Vec::new();
    let mut y = 2.0;
    p.chat_txt.clear();
    p.chat_txt_orig.clear();
    for (i, (eu, t, erro)) in msgs.iter().enumerate() {
        let mut t = t.trim().to_string();
        // as fontes saem do balão (e da fala) e viram cartões embaixo
        let links = if *eu { Vec::new() } else {
            let (c, l) = fontes(&t);
            t = c;
            l
        };
        let corpo = t.clone();
        if t.is_empty() {
            t = "…".into();
        }
        // a última resposta guardada aparece aos poucos
        if !*eu && i % 2 == 1 && i / 2 == p.rev_i && i / 2 < hist.len() && s().foto.is_none() {
            let k = ((now - p.rev_at) / 1000.0 * 85.0) as usize + 1;
            if k < t.chars().count() {
                t = t.chars().take(k).collect();
            }
        }
        let rotulo = !*eu && (i == 0 || msgs[i - 1].0);
        if rotulo {
            y += rot;
        }
        let (tw, th) = medir(&t, &tf, maxw - 2.0 * padx);
        let (bw, bh) = ((tw + 2.0 * padx).max(34.0), th + 2.0 * pady);
        let tem_links = !links.is_empty();
        blocos.push((*eu, y, bw, bh, t, *erro, i, rotulo, links));
        p.chat_txt.push(corpo);
        p.chat_txt_orig.push(msgs[i].1.clone());
        y += bh + gap;
        if tem_links {
            y += CARTOES_H + 6.0;
        }
    }
    if pensando {
        y += rot + 30.0 + gap;
    }
    let vista = area.bottom - area.top;
    let max = (y - vista).max(0.0);
    p.chat_max = max;
    if p.chat_seguir {
        p.chat_alvo = max;
    }
    p.chat_alvo = p.chat_alvo.clamp(0.0, max);
    let off = mola_px(K_CHAT, p.chat_alvo).clamp(-30.0, max + 30.0);
    dc.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    // as bordas somem num degradê quando há mais para rolar
    let fade = max > 0.5;
    if fade {
        let h = vista.max(1.0);
        let (a0, a1) = (if off > 1.0 { 0.0 } else { 1.0 }, if off < max - 1.0 { 0.0 } else { 1.0 });
        if let Some(m) = degrade(dc, pt(0.0, area.top), pt(0.0, area.bottom), &[(0.0, col(1.0, 1.0, 1.0, a0)), (18.0 / h, WHITE), (1.0 - 18.0 / h, WHITE), (1.0, col(1.0, 1.0, 1.0, a1))]) {
            layer_op(dc, 1.0, None, Some(m.cast().unwrap()), area);
        }
    }
    let y0 = area.top - off;
    let direita = area.right - 8.0;
    for (eu, by, bw, bh, t, erro, i, rotulo, links) in &blocos {
        let r = if *eu { rf(direita - bw, y0 + by, direita, y0 + by + bh) } else { rf(area.left, y0 + by, area.left + bw, y0 + by + bh) };
        if r.bottom < area.top - 20.0 || r.top > area.bottom + 20.0 {
            continue;
        }
        if *rotulo {
            text(dc, br, &a.nome.clone(), &f.small, rf(r.left + 4.0, r.top - rot, r.left + 200.0, r.top - 2.0), ac);
        }
        // a bolha nova estoura com um pulinho a partir do canto de baixo
        let e = surge(K_BOLHA ^ ((*i as u64) << 20) ^ (t.len().min(8) as u64) ^ ((n as u64) << 40));
        let mut old = Default::default();
        dc.GetTransform(&mut old);
        let k = 0.55 + 0.45 * e;
        let canto = if *eu { pt(r.right, r.bottom) } else { pt(r.left, r.bottom) };
        dc.SetTransform(&mat::mul(&mat::scale(k, k, canto.x, canto.y), &old));
        let op = e.clamp(0.0, 1.0);
        if op < 0.999 {
            layer_op(dc, op, None, None, INF);
        }
        let rad = 14.0f32.min(bh / 2.0);
        let quente = hq(HitId::ChatMsg, *i as i32);
        if *eu {
            match degrade(dc, pt(r.left, r.top), pt(r.right, r.bottom), &[(0.0, clarear(ac, 0.12 + 0.08 * quente)), (1.0, col(ac.r * 0.78, ac.g * 0.78, ac.b * 0.78, 1.0))]) {
                Some(g) => dc.FillRoundedRectangle(&comum::rr(r, rad, rad), &g),
                None => {
                    br.SetColor(&tinta(&ac));
                    dc.FillRoundedRectangle(&comum::rr(r, rad, rad), br);
                }
            }
        } else {
            br.SetColor(&tinta(&if *erro { col(1.0, 0.55, 0.2, 0.16) } else { col(1.0, 1.0, 1.0, 0.075 + 0.04 * quente) }));
            dc.FillRoundedRectangle(&comum::rr(r, rad, rad), br);
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.08)));
            dc.DrawRoundedRectangle(&comum::rr(rf(r.left + 0.4, r.top + 0.4, r.right - 0.4, r.bottom - 0.4), rad, rad), br, 0.8, None);
        }
        // a bolha azul (minha) segura o texto branco também no tema Claro
        br.SetColor(&if *eu { WHITE } else { tinta(&if *erro { col(1.0, 0.78, 0.6, 1.0) } else { WHITE }) });
        dc.DrawText(&w(t), &tf, &rf(r.left + padx, r.top + pady - 0.5, r.right - padx + 4.0, r.bottom + 4.0), br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        if op < 0.999 {
            dc.PopLayer();
        }
        dc.SetTransform(&old);
        // clicar copia a mensagem
        if p.copiado_i == *i as i32 && now - p.copiado_at < 1300.0 {
            let cx = if *eu { r.left - 6.0 } else { r.right + 6.0 };
            let q = if *eu { rf(cx - 80.0, r.top, cx, r.top + 18.0) } else { rf(cx, r.top, cx + 80.0, r.top + 18.0) };
            text(dc, br, &tr("Copiado"), if *eu { &f.small_r } else { &f.small }, q, GREEN);
        }
        add_hit(HitId::ChatMsg, r, *i as i32);
        if !links.is_empty() {
            cartoes_fontes(dc, br, r.left, r.bottom + 6.0, (direita - r.left - 36.0).max(200.0), links, *i);
        }
        // Ouvir / Parar ao lado da resposta (aparece com o ponteiro em cima ou enquanto fala)
        if !*eu && !*erro {
            let fala_esta = OUVINDO.load(std::sync::atomic::Ordering::Relaxed) == *i as i32 && crate::voz::falando();
            if fala_esta || hover(HitId::ChatMsg, *i as i32) || hover(HitId::ChatOuvir, *i as i32) {
                let b = rf(r.right + 4.0, r.bottom - 26.0, r.right + 30.0, r.bottom);
                let qo = hq(HitId::ChatOuvir, *i as i32);
                br.SetColor(&tinta(&if fala_esta { alfa(ac, 0.85) } else { col(1.0, 1.0, 1.0, 0.08 + 0.10 * qo.min(1.0)) }));
                dc.FillEllipse(&ell(pt((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0), 12.0, 12.0), br);
                sym(dc, br, if fala_esta { "pause.fill" } else { "speaker.wave.2.fill" }, around((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0, 12.0, 11.0), WHITE);
                add_hit(HitId::ChatOuvir, rf(b.left - 4.0, b.top - 2.0, b.right + 6.0, b.bottom + 2.0), *i as i32);
                if fala_esta {
                    start_frames();
                }
            }
        }
    }
    if pensando {
        let ty = y0 + y - 30.0 - gap;
        text(dc, br, &a.nome.clone(), &f.small, rf(area.left + 4.0, ty - rot, area.left + 200.0, ty - 2.0), ac);
        let e = surge(K_BOLHA ^ 0xFFFF ^ ((n as u64) << 40));
        let r = rf(area.left, ty, area.left + 30.0 + 34.0 * e, ty + 30.0);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.075)));
        dc.FillRoundedRectangle(&comum::rr(r, 15.0, 15.0), br);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.08)));
        dc.DrawRoundedRectangle(&comum::rr(r, 15.0, 15.0), br, 0.8, None);
        pensando_pontos(dc, br, r.left + 16.0, ty + 16.0, 1.0);
    }
    if fade {
        dc.PopLayer();
    }
    dc.PopAxisAlignedClip();
    if max > 0.5 {
        // a barrinha de rolagem
        let th = (vista * vista / (vista + max)).max(18.0);
        let ty = area.top + (vista - th) * (off / max).clamp(0.0, 1.0);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.22)));
        dc.FillRoundedRectangle(&comum::rr(rf(area.right - 3.0, ty, area.right, ty + th), 1.5, 1.5), br);
    }
    px_menu_ia(dc, br);
}

// ---- a Memória como neurônios
fn px_mem_clica(i: i32) {
    let p = px();
    p.mem_sel = if p.mem_sel == i { -1 } else { i };
}
/// um ponto da curva de Bézier quadrática
fn bez(p0: Ponto, c: Ponto, p1: Ponto, t: f32) -> Ponto {
    let u = 1.0 - t;
    pt(u * u * p0.x + 2.0 * u * t * c.x + t * t * p1.x, u * u * p0.y + 2.0 * u * t * c.y + t * t * p1.y)
}
unsafe fn sinapse(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, p0: Ponto, c: Ponto, p1: Ponto, cor: Cor, esp: f32) {
    let Ok(g) = ui::d2d().CreatePathGeometry() else { return };
    let Ok(sk) = g.Open() else { return };
    sk.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
    sk.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: c, point2: p1 });
    sk.EndFigure(D2D1_FIGURE_END_OPEN);
    let _ = sk.Close();
    br.SetColor(&tinta(&cor));
    dc.DrawGeometry(&g, br, esp, redondo().as_ref());
}
/// o controle da curva: o meio, empurrado para o lado e ondulando devagar
fn ctrl_curva(a: Ponto, b: Ponto, fase: f32, t: f32, amp: f32) -> Ponto {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let l = (dx * dx + dy * dy).sqrt().max(1.0);
    let k = (t * 0.9 + fase).sin() * amp + amp * 0.6;
    pt((a.x + b.x) / 2.0 - dy / l * k, (a.y + b.y) / 2.0 + dx / l * k)
}
unsafe fn px_memoria(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: RectF) {
    let f = fonts();
    let mem = &crate::assistente::dados().memoria;
    let st = s();
    let p = px();
    let t = (anim::now() / 1000.0) as f32;
    let pi = std::f32::consts::PI;
    let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0 - 8.0);
    add_hit(HitId::MemFundo, r, 0);
    // a poeira de fundo, devagar
    for i in 0..40 {
        let h1 = ((i as f32 * 12.9898).sin() * 43758.547).fract().abs();
        let h2 = ((i as f32 * 78.233).sin() * 12543.13).fract().abs();
        let x = r.left + ((h1 + t * 0.006 * (1.0 + h2)) % 1.0) * (r.right - r.left);
        let y = r.top + ((h2 + (t * 0.4 + i as f32).sin() * 0.01) % 1.0) * (r.bottom - r.top);
        let a = 0.05 + 0.10 * (0.5 + 0.5 * (t * (0.6 + h1) + i as f32).sin());
        br.SetColor(&tinta(&col(0.75, 0.8, 1.0, a)));
        dc.FillEllipse(&ell(pt(x, y), 0.9 + h2, 0.9 + h2), br);
    }
    let respira = 1.0 + 0.08 * (t * 1.6).sin();
    let nome = crate::assistente::primeiro_nome();
    let centro = pt(cx + (t * 0.5).sin() * 2.0, cy + (t * 0.37).cos() * 2.0);
    if mem.is_empty() {
        mancha(dc, centro, 60.0 * respira, 60.0 * respira, alfa(acc(), 0.25));
        br.SetColor(&tinta(&WHITE));
        dc.FillEllipse(&ell(centro, 7.0 * respira, 7.0 * respira), br);
        text(dc, br, &tr("Nada guardado. Diga: “lembra que eu prefiro respostas curtas”."), &f.small_c, rf(r.left, centro.y + 22.0, r.right, centro.y + 40.0), GRAY);
        return;
    }
    let n = mem.len().min(48);
    let cat: Vec<usize> = mem[..n].iter().map(|m| mem_cat(m)).collect();
    let mut usadas = [0usize; 6];
    for &k in &cat {
        usadas[k] += 1;
    }
    let cs: Vec<usize> = (0..6).filter(|&k| usadas[k] > 0).collect();
    let (rx, ry) = ((r.right - r.left) * 0.2, (r.bottom - r.top) * 0.22);
    let lr = (r.right - r.left).min(r.bottom - r.top) * 0.18;
    let deriva = |i: usize, amp: f32| pt((t * 0.62 + i as f32 * 1.37).sin() * amp + (t * 0.29 + i as f32 * 0.9).cos() * amp * 0.5, (t * 0.51 + i as f32 * 2.1).cos() * amp + (t * 0.23 + i as f32).sin() * amp * 0.4);
    let mut pc = [pt(0.0, 0.0); 6];
    let mut ang = [0.0f32; 6];
    for (j, &k) in cs.iter().enumerate() {
        let a = -pi / 2.0 + j as f32 / cs.len() as f32 * 2.0 * pi + if cs.len() > 1 { 0.35 } else { 0.0 };
        ang[k] = a;
        let d = deriva(100 + k, 4.0);
        pc[k] = pt(cx + a.cos() * rx + d.x, cy + a.sin() * ry + d.y);
    }
    let mut vistos = [0usize; 6];
    let pf: Vec<Ponto> = cat
        .iter()
        .enumerate()
        .map(|(i, &k)| {
            let (m, j) = (usadas[k], vistos[k]);
            vistos[k] += 1;
            let esp = (2.6 / m.max(1) as f32).min(0.6);
            let a = ang[k] + (j as f32 - (m as f32 - 1.0) / 2.0) * esp;
            let d = lr * (0.85 + 0.35 * (j % 2) as f32);
            let dd = deriva(i, 5.0);
            // dentro da área (as pontas não passam da borda nem entram na barra lateral)
            pt((pc[k].x + a.cos() * d * 1.35 + dd.x).clamp(r.left + 16.0, r.right - 16.0), (pc[k].y + a.sin() * d + dd.y).clamp(r.top + 10.0, r.bottom - 24.0))
        })
        .collect();
    dc.PushAxisAlignedClip(&rf(r.left - 4.0, r.top - 4.0, r.right + 4.0, r.bottom + 4.0), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    let hov = if st.hover_hit == HitId::IaItem && (st.hover_arg as usize) < n && st.hover_arg >= 0 { st.hover_arg } else { -1 };
    if p.mem_sel >= n as i32 {
        p.mem_sel = -1;
    }
    let foco = if hov >= 0 { hov } else { p.mem_sel };
    let foco_cat = if foco >= 0 { Some(cat[foco as usize]) } else { None };
    // as sinapses: do centro às categorias e delas às lembranças (a do foco acende)
    for &k in &cs {
        let c = MEM_CAT[k].1;
        let ctl = ctrl_curva(centro, pc[k], k as f32 * 1.3, t, 10.0);
        let aceso = foco_cat == Some(k);
        sinapse(dc, br, centro, ctl, pc[k], alfa(clarear(c, 0.3), if aceso { 0.75 } else { 0.28 }), if aceso { 2.0 } else { 1.3 });
    }
    for i in 0..n {
        let c = MEM_CAT[cat[i]].1;
        let ctl = ctrl_curva(pc[cat[i]], pf[i], i as f32 * 0.77, t, 7.0);
        let aceso = foco == i as i32;
        sinapse(dc, br, pc[cat[i]], ctl, pf[i], alfa(c, if aceso { 0.85 } else { 0.24 }), if aceso { 1.8 } else { 1.0 });
    }
    // os pulsos: sinais que saem do centro, passam pela categoria e chegam na lembrança, que brilha ao receber
    let mut brilho = vec![0.0f32; n];
    if !anim::reduce_motion() {
        for &k in &cs {
            let ph = (t * 0.42 + k as f32 * 0.173) % 1.0;
            let ctl = ctrl_curva(centro, pc[k], k as f32 * 1.3, t, 10.0);
            let q = bez(centro, ctl, pc[k], ph);
            let c = clarear(MEM_CAT[k].1, 0.4);
            mancha(dc, q, 9.0, 9.0, alfa(c, 0.55 * (ph * pi).sin()));
            br.SetColor(&tinta(&alfa(WHITE, 0.9 * (ph * pi).sin())));
            dc.FillEllipse(&ell(q, 1.6, 1.6), br);
        }
        for i in 0..n {
            let ciclo = 2.2 + (i % 5) as f32 * 0.35;
            let ph = (t * 0.55 + i as f32 * 0.311) % ciclo;
            if ph < 1.0 {
                let ctl = ctrl_curva(pc[cat[i]], pf[i], i as f32 * 0.77, t, 7.0);
                let q = bez(pc[cat[i]], ctl, pf[i], ph);
                let c = clarear(MEM_CAT[cat[i]].1, 0.45);
                mancha(dc, q, 7.0, 7.0, alfa(c, 0.5 * (ph * pi).sin()));
                br.SetColor(&tinta(&alfa(WHITE, 0.8 * (ph * pi).sin())));
                dc.FillEllipse(&ell(q, 1.3, 1.3), br);
            } else if ph < 1.6 {
                brilho[i] = 1.0 - (ph - 1.0) / 0.6;
            }
        }
    }
    // as lembranças: esferas com halo; o rótulo curto ao lado (o inteiro no cartão)
    let poucos = n <= 16;
    for i in 0..n {
        let c = MEM_CAT[cat[i]].1;
        let q = hq(HitId::IaItem, i as i32);
        let sel = p.mem_sel == i as i32;
        let rr = 3.4 + 2.2 * q + if sel { 1.5 } else { 0.0 } + brilho[i] * 1.2;
        mancha(dc, pf[i], rr * 3.6, rr * 3.6, alfa(c, 0.22 + 0.3 * brilho[i] + 0.25 * q));
        br.SetColor(&tinta(&clarear(c, 0.1 + 0.3 * brilho[i])));
        dc.FillEllipse(&ell(pf[i], rr, rr), br);
        br.SetColor(&tinta(&alfa(WHITE, 0.75)));
        dc.FillEllipse(&ell(pt(pf[i].x - rr * 0.3, pf[i].y - rr * 0.3), rr * 0.32, rr * 0.32), br);
        if sel {
            br.SetColor(&tinta(&alfa(c, 0.9)));
            dc.DrawEllipse(&ell(pf[i], rr + 3.5, rr + 3.5), br, 1.2, None);
        }
        if poucos && foco != i as i32 {
            let mut tx = mem_texto(&mem[i]);
            if tx.chars().count() > 20 {
                tx = format!("{}…", tx.chars().take(19).collect::<String>().trim_end());
            }
            // o rótulo do lado de fora (longe do centro); sem espaço, embaixo do nó
            let lw = largura_texto(&tx, &f.small) + 4.0;
            let cor_l = col(1.0, 1.0, 1.0, 0.5 + 0.3 * brilho[i]);
            if pf[i].x < cx && pf[i].x - 9.0 - lw > r.left {
                text(dc, br, &tx, &f.small_r, rf(pf[i].x - 9.0 - lw, pf[i].y - 7.0, pf[i].x - 9.0, pf[i].y + 7.0), cor_l);
            } else if pf[i].x >= cx && pf[i].x + 9.0 + lw < r.right {
                text(dc, br, &tx, &f.small, rf(pf[i].x + 9.0, pf[i].y - 7.0, pf[i].x + 9.0 + lw, pf[i].y + 7.0), cor_l);
            } else {
                let x0 = (pf[i].x - lw / 2.0).clamp(r.left, r.right - lw);
                text(dc, br, &tx, &f.small_c, rf(x0, pf[i].y + 7.0, x0 + lw, pf[i].y + 21.0), cor_l);
            }
        }
        add_hit(HitId::IaItem, rf(pf[i].x - 9.0, pf[i].y - 9.0, pf[i].x + 9.0, pf[i].y + 9.0), i as i32);
    }
    for &k in &cs {
        let c = MEM_CAT[k].1;
        let pul = 1.0 + 0.1 * (t * 2.0 + k as f32).sin();
        mancha(dc, pc[k], 22.0 * pul, 22.0 * pul, alfa(c, 0.35));
        br.SetColor(&tinta(&c));
        dc.FillEllipse(&ell(pc[k], 6.0 * pul, 6.0 * pul), br);
        br.SetColor(&tinta(&alfa(WHITE, 0.8)));
        dc.FillEllipse(&ell(pt(pc[k].x - 1.8, pc[k].y - 1.8), 1.8, 1.8), br);
        text(dc, br, &tr(MEM_CAT[k].0), &f.small_c, rf(pc[k].x - 70.0, pc[k].y + 9.0, pc[k].x + 70.0, pc[k].y + 23.0), WHITE);
    }
    mancha(dc, centro, 34.0 * respira, 34.0 * respira, alfa(acc(), 0.45));
    br.SetColor(&tinta(&WHITE));
    dc.FillEllipse(&ell(centro, 7.5 * respira, 7.5 * respira), br);
    text(dc, br, &if nome.is_empty() { tr("Você") } else { nome }, &f.small_c, rf(centro.x - 60.0, centro.y + 11.0, centro.x + 60.0, centro.y + 25.0), WHITE);
    dc.PopAxisAlignedClip();
    // o cartão com a lembrança inteira (passar o ponteiro ou clicar)
    if foco >= 0 {
        let i = foco as usize;
        let c = MEM_CAT[cat[i]].1;
        let tf = fonte_q(12.0, DWRITE_FONT_WEIGHT_NORMAL);
        let cw = 250.0f32.min((r.right - r.left) * 0.55);
        let (_, th) = medir(&mem_texto(&mem[i]), &tf, cw - 24.0);
        let ch = th + 44.0;
        let x = if pf[i].x < cx { pf[i].x + 16.0 } else { pf[i].x - 16.0 - cw };
        let x = x.clamp(r.left, r.right - cw);
        let y = (pf[i].y - ch / 2.0).clamp(r.top, r.bottom - ch);
        let e = surge(K_BOLHA ^ 0xC0DE ^ ((i as u64) << 24));
        let mut old = Default::default();
        dc.GetTransform(&mut old);
        let k = 0.85 + 0.15 * e;
        dc.SetTransform(&mat::mul(&mat::scale(k, k, pf[i].x, pf[i].y), &old));
        let card = rf(x, y, x + cw, y + ch);
        br.SetColor(&tinta(&col(0.07, 0.07, 0.1, 0.94)));
        dc.FillRoundedRectangle(&comum::rr(card, 12.0, 12.0), br);
        br.SetColor(&tinta(&alfa(c, 0.55)));
        dc.DrawRoundedRectangle(&comum::rr(rf(card.left + 0.5, card.top + 0.5, card.right - 0.5, card.bottom - 0.5), 12.0, 12.0), br, 1.0, None);
        br.SetColor(&tinta(&c));
        dc.FillEllipse(&ell(pt(card.left + 15.0, card.top + 15.0), 3.5, 3.5), br);
        text(dc, br, &tr(MEM_CAT[cat[i]].0).to_uppercase(), &fonte_n(9.5, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING), rf(card.left + 24.0, card.top + 7.0, card.right - 10.0, card.top + 23.0), clarear(c, 0.4));
        br.SetColor(&tinta(&WHITE));
        dc.DrawText(&w(&mem_texto(&mem[i])), &tf, &rf(card.left + 12.0, card.top + 28.0, card.right - 10.0, card.bottom), br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        dc.SetTransform(&old);
    }
    text(dc, br, &format!("{} {}", mem.len(), tr(if mem.len() == 1 { "lembrança" } else { "lembranças" })), &f.small_r, rf(r.right - 170.0, r.bottom - 14.0, r.right, r.bottom), GRAY);
}

// ---- o Timer como o do app Relógio
const SONS_TIMER: [&str; 10] = ["Glass", "Hero", "Ping", "Pop", "Purr", "Submarine", "Funk", "Tink", "Blow", "Sosumi"];
fn px_som_timer() -> String {
    let s_ = shell::setting("ilha_timer_som", "Glass");
    if SONS_TIMER.contains(&s_.as_str()) { s_ } else { "Glass".into() }
}
fn px_recentes() -> Vec<u32> {
    let v: Vec<u32> = shell::setting("ilha_timer_recentes", "").split(',').filter_map(|x| x.trim().parse().ok()).filter(|&x| x > 0 && x < 100 * 3600).collect();
    if v.is_empty() { vec![300, 600, 1500, 60, 180, 900] } else { v }
}
fn px_recente_add(secs: u32) {
    if s().foto.is_some() {
        return;
    }
    let mut v = px_recentes();
    v.retain(|&x| x != secs);
    v.insert(0, secs);
    v.truncate(6);
    shell::set_setting("ilha_timer_recentes", &v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
}
fn px_timer_inicia(secs: u32) {
    if secs == 0 {
        return;
    }
    px_recente_add(secs);
    timer_start(secs as f64 / 60.0);
}
fn dur_txt(secs: u32) -> String {
    let (h, m, s_) = (secs / 3600, secs / 60 % 60, secs % 60);
    let mut v = Vec::new();
    if h > 0 {
        v.push(format!("{h} h"));
    }
    if m > 0 {
        v.push(format!("{m} min"));
    }
    if s_ > 0 || v.is_empty() {
        v.push(format!("{s_} s"));
    }
    v.join(" ")
}
const RODA_N: [i32; 3] = [24, 60, 60];
fn px_giro_le() {
    let p = px();
    if p.giro_lido {
        return;
    }
    p.giro_lido = true;
    let v: Vec<i32> = shell::setting("ilha_timer_sel", "0,5,0").split(',').filter_map(|x| x.trim().parse().ok()).collect();
    if v.len() == 3 {
        p.giro = [v[0].rem_euclid(24), v[1].rem_euclid(60), v[2].rem_euclid(60)];
    }
}
fn px_sel() -> [u32; 3] {
    let g = px().giro;
    [g[0].rem_euclid(24) as u32, g[1].rem_euclid(60) as u32, g[2].rem_euclid(60) as u32]
}
fn px_sel_secs() -> u32 {
    let v = px_sel();
    v[0] * 3600 + v[1] * 60 + v[2]
}
fn px_gira(col_: usize, d: i32) {
    if col_ < 3 && d != 0 {
        px().giro[col_] += d;
    }
}
unsafe fn botao_redondo(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, c: Ponto, r: f32, fundo: Cor, txt: &str, cor_txt: Cor, id: HitId) {
    let q = hq(id, 0);
    let k = if apertado(id, 0) { 0.92 } else { 1.0 + 0.04 * q };
    let rr = r * k;
    br.SetColor(&tinta(&fundo));
    dc.FillEllipse(&ell(c, rr, rr), br);
    br.SetColor(&tinta(&alfa(fundo, (fundo.a * 1.6).min(1.0))));
    dc.DrawEllipse(&ell(c, rr - 3.0, rr - 3.0), br, 1.4, None);
    text(dc, br, txt, &fonte_n(12.5 * k, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER), rf(c.x - rr, c.y - 10.0, c.x + rr, c.y + 10.0), cor_txt);
    add_hit(id, around(c.x, c.y, r * 2.0, r * 2.0), 0);
}
unsafe fn px_timer(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, ca: RectF) {
    let st = s();
    let f = fonts();
    let p = px();
    px_giro_le();
    let verde = hexcor(0x30d158, 1.0);
    let laranja = hexcor(0xff9f0a, 1.0);
    // o som do fim, embaixo
    let som = px_som_timer();
    let sr = rf(ca.left, ca.bottom - 30.0, ca.left + 230.0, ca.bottom - 2.0);
    let q = hq(HitId::TSom, 0);
    chip(dc, br, sr, 14.0, q);
    sym(dc, br, "bell.badge.fill", around(sr.left + 17.0, (sr.top + sr.bottom) / 2.0, 13.0, 13.0), laranja);
    text(dc, br, &tr("Ao terminar"), &f.sub, rf(sr.left + 31.0, sr.top, sr.right - 90.0, sr.bottom), GRAY);
    text(dc, br, &som, &f.title, rf(sr.right - 92.0, sr.top, sr.right - 24.0, sr.bottom), WHITE);
    sym(dc, br, "chevron.right", around(sr.right - 14.0, (sr.top + sr.bottom) / 2.0, 6.0, 10.0), GRAY);
    add_hit(HitId::TSom, sr, 0);
    if !st.t_run {
        // as rodas de horas, minutos e segundos
        // os Recentes numa coluna de largura fixa à direita; as rodas centradas no espaço que sobra
        let col_w = 200.0f32.min((ca.right - ca.left) * 0.36);
        let rx = ca.right - col_w;
        let (rh, cw, gap) = (40.0, 100.0f32.min((rx - 24.0 - ca.left - 12.0) / 3.0), 6.0);
        let cy = ca.top + 6.0 + rh * 2.5;
        let x0 = ca.left + ((rx - 24.0 - ca.left) - (3.0 * cw + 2.0 * gap)).max(0.0) / 2.0;
        let faixa = rf(x0 - 2.0, cy - rh / 2.0, x0 + 3.0 * cw + 2.0 * gap + 2.0, cy + rh / 2.0);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.09)));
        dc.FillRoundedRectangle(&comum::rr(faixa, 10.0, 10.0), br);
        const ROT: [&str; 3] = ["horas", "min", "seg"];
        let fnum = fonte_n(26.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING);
        for c in 0..3 {
            let cl = x0 + c as f32 * (cw + gap);
            let g = match p.arrasto {
                Some((cc, _, _, atual, _)) if cc == c => {
                    mola_poe(K_GIRO + c as u64, atual);
                    atual
                }
                _ => mola_k(K_GIRO + c as u64, p.giro[c] as f32, 0.32, 0.72, 0.003, None),
            };
            // o tique do relógio a cada número que passa pela faixa (ilha_sons), como o seletor do iPhone
            let ni = g.round() as i32;
            if p.tique[c] != Some(ni) {
                if p.tique[c].is_some() {
                    px_tique();
                }
                p.tique[c] = Some(ni);
            }
            let base = g.floor();
            let fr = g - base;
            dc.PushAxisAlignedClip(&rf(cl, cy - rh * 2.5, cl + cw, cy + rh * 2.5), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            for k in -3..=3 {
                let val = (base as i32 + k).rem_euclid(RODA_N[c]);
                let y = cy + (k as f32 - fr) * rh;
                let dist = ((y - cy) / rh).abs();
                if dist > 2.7 {
                    continue;
                }
                let a = (1.0 - dist / 2.8).max(0.0).powf(1.2);
                let sy = (1.0 - dist * 0.16).max(0.4);
                let mut old = Default::default();
                dc.GetTransform(&mut old);
                dc.SetTransform(&mat::mul(&mat::scale(1.0, sy, cl, cy + (y - cy) * 0.92), &old));
                text(dc, br, &val.to_string(), &fnum, rf(cl, cy + (y - cy) * 0.92 - 17.0, cl + 48.0, cy + (y - cy) * 0.92 + 17.0), col(1.0, 1.0, 1.0, if dist < 0.5 { 1.0 } else { a * 0.6 }));
                dc.SetTransform(&old);
            }
            dc.PopAxisAlignedClip();
            text(dc, br, &tr(ROT[c]), &fonte_n(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING), rf(cl + 54.0, cy - 10.0, cl + cw, cy + 10.0), WHITE);
            add_hit(HitId::Roda, rf(cl, cy - rh * 2.5, cl + cw, cy + rh * 2.5), c as i32);
        }
        // iniciar (verde, como no iPhone) e o total
        let total = px_sel_secs();
        let by = cy + rh * 2.5 + 30.0;
        let bc = pt(x0 + 1.5 * cw + gap, by);
        botao_redondo(dc, br, bc, 30.0, if total > 0 { alfa(verde, 0.28) } else { col(1.0, 1.0, 1.0, 0.08) }, &tr("Iniciar"), if total > 0 { clarear(verde, 0.3) } else { GRAY2 }, HitId::TIniciar);
        // o total logo abaixo do botão, centrado (antes ficava solto ao lado)
        if total > 0 {
            text(dc, br, &dur_txt(total), &f.small_c, rf(bc.x - 80.0, by + 34.0, bc.x + 80.0, by + 48.0), GRAY);
        }
        // os recentes à direita
        {
            text(dc, br, &tr("Recentes"), &f.small, rf(rx, ca.top, ca.right, ca.top + 14.0), GRAY);
            let mut y = ca.top + 20.0;
            for secs in px_recentes() {
                if y + 32.0 > sr.top - 6.0 {
                    break;
                }
                let r = rf(rx, y, ca.right, y + 32.0);
                let q = hq(HitId::TRecente, secs as i32);
                cartao(dc, br, r, 12.0, q > 0.5);
                let k = 1.0 + 0.06 * q;
                let c = pt(r.left + 18.0, (r.top + r.bottom) / 2.0);
                br.SetColor(&tinta(&alfa(laranja, 0.22 + 0.15 * q)));
                dc.FillEllipse(&ell(c, 10.0 * k, 10.0 * k), br);
                sym(dc, br, "play.fill", around(c.x + 1.0, c.y, 8.0, 9.0), laranja);
                text(dc, br, &dur_txt(secs), &fonte_n(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING), rf(r.left + 36.0, r.top, r.right - 8.0, r.bottom), WHITE);
                add_hit(HitId::TRecente, r, secs as i32);
                y += 38.0;
            }
        }
        return;
    }
    // correndo: o anel grande, o tempo no meio e os botões
    let left = timer_left();
    let fr = if st.t_total > 0.0 { (left / st.t_total) as f32 } else { 0.0 };
    let e = surge(K_ANEL ^ (st.t_total as u64));
    let raio = ((sr.top - ca.top - 16.0) / 2.0).min(96.0);
    let c = pt(ca.left + raio + 8.0, ca.top + raio + 4.0);
    br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.10)));
    dc.DrawEllipse(&ell(c, raio, raio), br, 9.0, None);
    let fv = (fr * e.min(1.0)).clamp(0.0, 1.0);
    if fv > 0.001 {
        if let (Ok(g), Some(gr)) = (ui::d2d().CreatePathGeometry(), degrade(dc, pt(c.x, c.y - raio), pt(c.x, c.y + raio), &[(0.0, laranja), (1.0, hexcor(0xff4f6a, 1.0))])) {
            if let Ok(sk) = g.Open() {
                let a0 = -std::f32::consts::FRAC_PI_2;
                let a1 = a0 + std::f32::consts::TAU * fv.min(0.9999);
                sk.BeginFigure(pt(c.x + raio * a0.cos(), c.y + raio * a0.sin()), D2D1_FIGURE_BEGIN_HOLLOW);
                sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(c.x + raio * a1.cos(), c.y + raio * a1.sin()), size: D2D_SIZE_F { width: raio, height: raio }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: if fv > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL } });
                sk.EndFigure(D2D1_FIGURE_END_OPEN);
                let _ = sk.Close();
                dc.DrawGeometry(&g, &gr, 9.0, redondo().as_ref());
                let pp = pt(c.x + raio * a1.cos(), c.y + raio * a1.sin());
                if !st.t_paused {
                    mancha(dc, pp, 16.0, 16.0, alfa(laranja, 0.55 + 0.2 * ((anim::now() / 300.0) as f32).sin()));
                }
                br.SetColor(&tinta(&WHITE));
                dc.FillEllipse(&ell(pp, 3.0, 3.0), br);
            }
        }
    }
    let pausado = st.t_paused;
    text(dc, br, &clock(left / 1000.0), &fonte_n(if left >= 3600000.0 { 30.0 } else { 38.0 }, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER), rf(c.x - raio, c.y - 24.0, c.x + raio, c.y + 20.0), if pausado { GRAY } else { WHITE });
    let sub = if pausado { tr("Pausado") } else { chrono_local_hm(left) };
    if !pausado {
        sym(dc, br, "bell.badge.fill", around(c.x - largura_texto(&sub, &f.sub) / 2.0 - 9.0, c.y + 30.0, 11.0, 11.0), GRAY);
    }
    text(dc, br, &sub, &f.sub_c, rf(c.x - raio + 14.0, c.y + 22.0, c.x + raio + 14.0, c.y + 38.0), if pausado { laranja } else { GRAY });
    // os botões à direita: cancelar (cinza), pausar/retomar (laranja/verde) e +1 min
    let bx = c.x + raio + 70.0;
    let by = c.y - 10.0;
    botao_redondo(dc, br, pt(bx, by), 32.0, col(1.0, 1.0, 1.0, 0.13), &tr("Cancelar"), WHITE, HitId::TStop);
    let (fp, tp) = if pausado { (alfa(verde, 0.28), clarear(verde, 0.3)) } else { (alfa(laranja, 0.25), clarear(laranja, 0.25)) };
    botao_redondo(dc, br, pt(bx + 82.0, by), 32.0, fp, &tr(if pausado { "Retomar" } else { "Pausar" }), tp, HitId::TPause);
    let r1 = rf(bx - 30.0, by + 48.0, bx + 30.0, by + 74.0);
    chip(dc, br, r1, 13.0, hq(HitId::TPlus, 0));
    text(dc, br, "+1 min", &f.chip, r1, WHITE);
    add_hit(HitId::TPlus, r1, 0);
    let r2 = rf(bx + 52.0, by + 48.0, bx + 112.0, by + 74.0);
    chip(dc, br, r2, 13.0, hq(HitId::TMinus, 0));
    text(dc, br, "−1 min", &f.chip, r2, if left > 61000.0 { WHITE } else { GRAY });
    add_hit(HitId::TMinus, r2, 0);
}
/// a roda: clique numa linha acima/abaixo anda até ela
fn px_roda_clique(h: Hit, p: Ponto) {
    let rh = (h.r.bottom - h.r.top) / 5.0;
    if rh <= 0.0 {
        return;
    }
    let d = ((p.y - (h.r.top + h.r.bottom) / 2.0) / rh).round() as i32;
    px_gira(h.arg.max(0) as usize, d);
}

// ---- os Copiados na área toda
unsafe fn px_copiados(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, ca: RectF) {
    let st = s();
    let f = fonts();
    let p = px();
    if st.clips.is_empty() {
        let my = (ca.top + ca.bottom) / 2.0;
        sym(dc, br, "paperclip", around((ca.left + ca.right) / 2.0, my - 22.0, 30.0, 32.0), col(1.0, 1.0, 1.0, 0.2));
        text(dc, br, &tr("O que você copiar aparece aqui"), &fonte_n(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER), rf(ca.left, my + 2.0, ca.right, my + 20.0), GRAY);
        return;
    }
    // o título e "Limpar" em cima; a lista embaixo
    sym(dc, br, "paperclip", around(ca.left + 8.0, ca.top + 11.0, 13.0, 14.0), acc());
    text(dc, br, &tr("Copiados"), &f.val, rf(ca.left + 22.0, ca.top - 1.0, ca.right - 90.0, ca.top + 23.0), WHITE);
    let lr = rf(ca.right - 74.0, ca.top, ca.right, ca.top + 22.0);
    chip(dc, br, lr, 11.0, hq(HitId::ClipClr, 0));
    text(dc, br, &tr("Limpar"), &f.small_c, lr, if hover(HitId::ClipClr, 0) { WHITE } else { GRAY });
    add_hit(HitId::ClipClr, lr, 0);
    let ca = rf(ca.left, ca.top + 32.0, ca.right, ca.bottom);
    let tf = fonte_q(12.0, DWRITE_FONT_WEIGHT_NORMAL);
    let (rh, gap) = (50.0, 6.0);
    let n = st.clips.len();
    let total = n as f32 * (rh + gap) - gap;
    let vista = ca.bottom - ca.top;
    let max = (total - vista).max(0.0);
    p.clip_max = max;
    p.clip_alvo = p.clip_alvo.clamp(0.0, max);
    let off = mola_px(K_CLIP, p.clip_alvo);
    dc.PushAxisAlignedClip(&ca, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    let larg = ca.right - ca.left - if max > 0.0 { 8.0 } else { 0.0 };
    for i in 0..n {
        let y = ca.top + i as f32 * (rh + gap) - off;
        if y + rh < ca.top || y > ca.bottom {
            continue;
        }
        let r = rf(ca.left, y, ca.left + larg, y + rh);
        let q = hq(HitId::Clip, i as i32);
        let k = if apertado(HitId::Clip, i as i32) { 0.98 } else { 1.0 };
        let mut old = Default::default();
        dc.GetTransform(&mut old);
        dc.SetTransform(&mat::mul(&mat::scale(k, k, (r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), &old));
        cartao(dc, br, r, 13.0, q > 0.4);
        if q > 0.01 {
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.04 * q)));
            dc.FillRoundedRectangle(&comum::rr(r, 13.0, 13.0), br);
        }
        let mut t = st.clips[i].clone();
        let arq = t.starts_with(CLIP_ARQS);
        if arq {
            t = t[1..].split('\n').map(|x| x.rsplit('\\').next().unwrap_or(x)).collect::<Vec<_>>().join(", ");
        }
        let t: String = t.chars().take(400).map(|c| if matches!(c, '\r' | '\n' | '\t') { ' ' } else { c }).collect();
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        let flash = st.flash_clip == i as i32 && anim::now() - st.flash_at < 1200.0;
        let ic = rf(r.left + 10.0, r.top + 10.0, r.left + 40.0, r.top + 40.0);
        quadradinho(dc, br, ic, if flash { (0x4fd88a, 0x1fae5c) } else if arq { (0x5aa9ff, 0x2f6bff) } else { (0x8e8e9a, 0x5b5b66) }, if flash { "checkmark" } else if arq { "folder.fill" } else { "note.text" });
        // o texto centrado na altura (uma ou duas linhas)
        let (_, th) = medir(&t, &tf, r.right - 64.0 - ic.right - 10.0);
        let ty = (r.top + r.bottom) / 2.0 - th.min(34.0) / 2.0 - 1.0;
        let tr_ = rf(ic.right + 10.0, ty.max(r.top + 5.0), r.right - 64.0, r.bottom - 5.0);
        if flash {
            text(dc, br, &tr("Copiado"), &f.title, rf(tr_.left, r.top, tr_.right, r.bottom), GREEN);
        } else {
            br.SetColor(&tinta(&WHITE));
            dc.DrawText(&w(&t), &tf, &tr_, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
        if q > 0.05 && !flash {
            let cr = rf(r.right - 56.0, r.top + 13.0, r.right - 10.0, r.bottom - 13.0);
            br.SetColor(&tinta(&alfa(acc(), 0.3 * q.min(1.0))));
            dc.FillRoundedRectangle(&comum::rr(cr, 12.0, 12.0), br);
            text(dc, br, &tr("Copiar"), &f.small_c, cr, alfa(WHITE, q.min(1.0)));
        }
        dc.SetTransform(&old);
        add_hit(HitId::Clip, r, i as i32);
    }
    dc.PopAxisAlignedClip();
    if max > 0.5 {
        let th = (vista * vista / (vista + max)).max(18.0);
        let ty = ca.top + (vista - th) * (off / max).clamp(0.0, 1.0);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.22)));
        dc.FillRoundedRectangle(&comum::rr(rf(ca.right - 3.0, ty, ca.right, ty + th), 1.5, 1.5), br);
    }
}

// ---- Meu PC: GPU e discos numa thread (contadores do Windows e, com placa NVIDIA, a temperatura pela NVML)
#[derive(Default, Clone)]
struct Disco {
    raiz: String,
    nome: String,
    livre: u64,
    total: u64,
    ler: f64,
    esc: f64,
    hist: VecDeque<f32>,
    fora: bool,
}
#[derive(Default, Clone)]
struct PcInfo {
    gpu: VecDeque<f32>,
    gpu_now: f32,
    temp: f32,
    gpu_nome: String,
    discos: Vec<Disco>,
    tem_gpu: bool,
}
static PCI: Mutex<Option<PcInfo>> = Mutex::new(None);
static PC_OLHA: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PC_RODA: AtomicBool = AtomicBool::new(false);
fn pc_info() -> PcInfo {
    PCI.lock().unwrap().clone().unwrap_or_default()
}
fn pc_olha() {
    if s().foto.is_some() {
        return;
    }
    PC_OLHA.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
    if !PC_RODA.swap(true, Ordering::SeqCst) {
        std::thread::spawn(pc_thread);
    }
}
type NvInit = unsafe extern "C" fn() -> i32;
type NvHandle = unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32;
type NvTemp = unsafe extern "C" fn(*mut std::ffi::c_void, i32, *mut u32) -> i32;
type NvUtil = unsafe extern "C" fn(*mut std::ffi::c_void, *mut [u32; 2]) -> i32;
type NvName = unsafe extern "C" fn(*mut std::ffi::c_void, *mut u8, u32) -> i32;
struct Nvml {
    dev: *mut std::ffi::c_void,
    temp: NvTemp,
    util: NvUtil,
    nome: String,
}
fn nvml_abre() -> Option<Nvml> {
    use comum::windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let lib = LoadLibraryW(w!("nvml.dll")).or_else(|_| LoadLibraryW(w!("C:\\Program Files\\NVIDIA Corporation\\NVSMI\\nvml.dll"))).ok()?;
        let init: NvInit = std::mem::transmute(GetProcAddress(lib, s!("nvmlInit_v2"))?);
        let handle: NvHandle = std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetHandleByIndex_v2"))?);
        let temp: NvTemp = std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetTemperature"))?);
        let util: NvUtil = std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetUtilizationRates"))?);
        let name: Option<NvName> = GetProcAddress(lib, s!("nvmlDeviceGetName")).map(|f| std::mem::transmute(f));
        if init() != 0 {
            return None;
        }
        let mut dev = std::ptr::null_mut();
        if handle(0, &mut dev) != 0 || dev.is_null() {
            return None;
        }
        let mut nome = String::new();
        if let Some(nf) = name {
            let mut b = [0u8; 96];
            if nf(dev, b.as_mut_ptr(), b.len() as u32) == 0 {
                let z = b.iter().position(|&x| x == 0).unwrap_or(b.len());
                nome = String::from_utf8_lossy(&b[..z]).replace("NVIDIA GeForce ", "").replace("NVIDIA ", "");
            }
        }
        Some(Nvml { dev, temp, util, nome })
    }
}
fn pc_discos(antes: &[Disco]) -> Vec<Disco> {
    let mut v = Vec::new();
    unsafe {
        let m = GetLogicalDrives();
        for i in 0..26u32 {
            if m & (1 << i) == 0 {
                continue;
            }
            let raiz = format!("{}:\\", (b'A' + i as u8) as char);
            let wr = wz(&raiz);
            let tipo = GetDriveTypeW(pc(&wr));
            if tipo != 3 && tipo != 2 {
                continue;
            }
            let (mut livre, mut total) = (0u64, 0u64);
            if GetDiskFreeSpaceExW(pc(&wr), Some(&mut livre), Some(&mut total), None).is_err() || total == 0 {
                continue;
            }
            let mut nome = [0u16; 64];
            let _ = GetVolumeInformationW(pc(&wr), Some(&mut nome), None, None, None, None);
            let r2 = raiz[..2].to_string();
            let h = antes.iter().find(|d| d.raiz == r2).map(|d| (d.hist.clone(), d.ler, d.esc)).unwrap_or_default();
            v.push(Disco { raiz: r2, nome: from_w(&nome), livre, total, hist: h.0, ler: h.1, esc: h.2, fora: tipo == 2 });
        }
    }
    v
}
fn pc_thread() {
    use comum::windows::Win32::System::Performance::*;
    let nv = nvml_abre();
    let (mut pq, mut c_gpu, mut c_ler, mut c_esc) = (0isize, 0isize, 0isize, 0isize);
    unsafe {
        if PdhOpenQueryW(PCWSTR::null(), 0, &mut pq) == 0 {
            let _ = PdhAddEnglishCounterW(pq, w!("\\GPU Engine(*engtype_3D)\\Utilization Percentage"), 0, &mut c_gpu);
            let _ = PdhAddEnglishCounterW(pq, w!("\\LogicalDisk(*)\\Disk Read Bytes/sec"), 0, &mut c_ler);
            let _ = PdhAddEnglishCounterW(pq, w!("\\LogicalDisk(*)\\Disk Write Bytes/sec"), 0, &mut c_esc);
            PdhCollectQueryData(pq);
        }
    }
    // os valores de um contador com curinga: (instância, valor)
    let le = |cn: isize| -> Vec<(String, f64)> {
        let mut out = Vec::new();
        if cn == 0 {
            return out;
        }
        unsafe {
            let (mut sz, mut n) = (0u32, 0u32);
            if PdhGetFormattedCounterArrayW(cn, PDH_FMT_DOUBLE, &mut sz, &mut n, None) == PDH_MORE_DATA && sz > 0 {
                let mut buf = vec![0u8; sz as usize];
                let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
                if PdhGetFormattedCounterArrayW(cn, PDH_FMT_DOUBLE, &mut sz, &mut n, Some(items)) == 0 {
                    for i in 0..n as usize {
                        let it = &*items.add(i);
                        let v = &it.FmtValue;
                        if v.CStatus == PDH_CSTATUS_VALID_DATA || v.CStatus == PDH_CSTATUS_NEW_DATA {
                            out.push((it.szName.to_string().unwrap_or_default(), v.Anonymous.doubleValue));
                        }
                    }
                }
            }
        }
        out
    };
    let mut discos = pc_discos(&[]);
    let mut volta = 0u32;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        volta += 1;
        if volta % 5 == 0 {
            discos = pc_discos(&discos);
        }
        let ok = pq != 0 && unsafe { PdhCollectQueryData(pq) } == 0;
        let (mut gpu, mut temp) = (-1.0f32, -1.0f32);
        let mut nome = String::new();
        if let Some(n) = &nv {
            let mut u = [0u32; 2];
            if unsafe { (n.util)(n.dev, &mut u) } == 0 {
                gpu = u[0] as f32 / 100.0;
            }
            let mut tt = 0u32;
            if unsafe { (n.temp)(n.dev, 0, &mut tt) } == 0 {
                temp = tt as f32;
            }
            nome = n.nome.clone();
        }
        if ok {
            if gpu < 0.0 && c_gpu != 0 {
                let soma: f64 = le(c_gpu).iter().map(|x| x.1).sum();
                gpu = (soma as f32 / 100.0).clamp(0.0, 1.0);
            }
            let (lr, es) = (le(c_ler), le(c_esc));
            for d in discos.iter_mut() {
                d.ler = lr.iter().find(|x| x.0.eq_ignore_ascii_case(&d.raiz)).map(|x| x.1).unwrap_or(0.0);
                d.esc = es.iter().find(|x| x.0.eq_ignore_ascii_case(&d.raiz)).map(|x| x.1).unwrap_or(0.0);
                d.hist.push_back((d.ler + d.esc) as f32);
                while d.hist.len() > 40 {
                    d.hist.pop_front();
                }
            }
        }
        {
            let mut g = PCI.lock().unwrap();
            let pi = g.get_or_insert_with(PcInfo::default);
            pi.tem_gpu = gpu >= 0.0;
            pi.gpu_now = gpu.max(0.0);
            pi.temp = temp;
            if !nome.is_empty() {
                pi.gpu_nome = nome;
            }
            if gpu >= 0.0 {
                pi.gpu.push_back(gpu);
                while pi.gpu.len() > 40 {
                    pi.gpu.pop_front();
                }
            }
            pi.discos = discos.clone();
        }
        post(WM_IL_PCINFO, 0, 0);
        if unsafe { GetTickCount64() }.saturating_sub(PC_OLHA.load(Ordering::Relaxed)) > 20_000 {
            PC_RODA.store(false, Ordering::SeqCst);
            if unsafe { GetTickCount64() }.saturating_sub(PC_OLHA.load(Ordering::Relaxed)) < 20_000 && !PC_RODA.swap(true, Ordering::SeqCst) {
                continue;
            }
            break;
        }
    }
}
const WM_IL_PCINFO: u32 = WM_APP + 77;
/// o gráfico vivo: linha suave com degradê embaixo e o ponto de agora brilhando
unsafe fn linha_viva(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, d: &VecDeque<f32>, r: RectF, mx: f32, c: Cor) {
    if d.len() < 2 {
        br.SetColor(&tinta(&alfa(c, 0.25)));
        dc.DrawLine(pt(r.left, r.bottom - 0.5), pt(r.right, r.bottom - 0.5), br, 1.0, None);
        return;
    }
    let step = (r.right - r.left) / 39.0;
    let x0 = r.right - step * (d.len() - 1) as f32;
    let y = |v: f32| r.bottom - (v / mx).clamp(0.0, 1.0) * (r.bottom - r.top);
    let pts: Vec<Ponto> = d.iter().enumerate().map(|(i, v)| pt(x0 + i as f32 * step, y(*v))).collect();
    let faz = |fechada: bool| -> Option<ID2D1PathGeometry> {
        let g = ui::d2d().CreatePathGeometry().ok()?;
        let sk = g.Open().ok()?;
        sk.BeginFigure(if fechada { pt(pts[0].x, r.bottom) } else { pts[0] }, if fechada { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
        if fechada {
            sk.AddLine(pts[0]);
        }
        for i in 1..pts.len() {
            let (a, b) = (pts[i - 1], pts[i]);
            let m = pt((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
            sk.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: a, point2: m });
        }
        sk.AddLine(*pts.last().unwrap());
        if fechada {
            sk.AddLine(pt(r.right, r.bottom));
        }
        sk.EndFigure(if fechada { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        sk.Close().ok()?;
        Some(g)
    };
    if let (Some(g), Some(gr)) = (faz(true), degrade(dc, pt(0.0, r.top), pt(0.0, r.bottom), &[(0.0, alfa(c, 0.38)), (1.0, alfa(c, 0.0))])) {
        dc.FillGeometry(&g, &gr, None);
    }
    if let Some(g) = faz(false) {
        br.SetColor(&tinta(&c));
        dc.DrawGeometry(&g, br, 1.6, redondo().as_ref());
    }
    let ult = *pts.last().unwrap();
    mancha(dc, ult, 8.0, 8.0, alfa(c, 0.6));
    br.SetColor(&tinta(&WHITE));
    dc.FillEllipse(&ell(ult, 2.0, 2.0), br);
}
fn bytes_txt(b: u64) -> String {
    let g = b as f64 / 1073741824.0;
    if g >= 1000.0 { format!("{:.1} TB", g / 1024.0) } else { format!("{} GB", g.round() as i64) }
}
unsafe fn px_pc(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, ca: RectF) {
    let st = s();
    let f = fonts();
    pc_olha();
    let pi = pc_info();
    let gap = 8.0;
    let cw = (ca.right - ca.left - 3.0 * gap) / 4.0;
    let chh = 112.0;
    let net_max = st.st.net.iter().fold(50e3f32, |a, v| a.max(*v)) * 1.1;
    let azul = col(0.35, 0.65, 1.0, 1.0);
    let roxo = hexcor(0xb18cff, 1.0);
    let temp = if pi.temp > 0.0 { format!("{} °C", pi.temp.round()) } else { String::new() };
    let cartoes: [(&str, &str, (u32, u32), String, String, &VecDeque<f32>, f32, Cor); 4] = [
        ("CPU", "chart.bar.fill", (0x5aa9ff, 0x2f6bff), format!("{}%", (st.st.cpu_now * 100.0).round()), String::new(), &st.st.cpu, 1.0, azul),
        ("Memória", "rectangle.split.3x1.fill", (0x4fd88a, 0x1fae5c), format!("{}%", (st.st.mem_now * 100.0).round()), String::new(), &st.st.mem, 1.0, GREEN),
        ("GPU", "display", (0xb18cff, 0x7a4dff), if pi.tem_gpu { format!("{}%", (pi.gpu_now * 100.0).round()) } else { "—".into() }, temp, &pi.gpu, 1.0, roxo),
        ("Rede", "network", (0xffcf4a, 0xff9d00), format!("↓ {}", rate(st.st.down)), format!("↑ {}", rate(st.st.up)), &st.st.net, net_max, ORANGE),
    ];
    for (i, (nome, simb, cores, val, sub, d, mx, c)) in cartoes.iter().enumerate() {
        let x = ca.left + i as f32 * (cw + gap);
        let r = rf(x, ca.top, x + cw, ca.top + chh);
        cartao(dc, br, r, 14.0, false);
        quadradinho(dc, br, rf(r.left + 10.0, r.top + 10.0, r.left + 28.0, r.top + 28.0), *cores, simb);
        text(dc, br, &tr(nome), &f.small, rf(r.left + 34.0, r.top + 10.0, r.right - 6.0, r.top + 28.0), GRAY);
        let grande = i < 3;
        text(dc, br, val, &fonte_n(if grande { 22.0 } else { 14.0 }, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING), rf(r.left + 10.0, r.top + 32.0, r.right - 6.0, r.top + if grande { 60.0 } else { 50.0 }), WHITE);
        if !sub.is_empty() {
            text(dc, br, sub, &f.small, rf(r.left + 10.0, r.top + if grande { 58.0 } else { 48.0 }, r.right - 6.0, r.top + if grande { 72.0 } else { 62.0 }), if i == 2 { ORANGE } else { GRAY });
        }
        linha_viva(dc, br, d, rf(r.left + 8.0, r.top + 74.0, r.right - 8.0, r.bottom - 8.0), *mx, *c);
    }
    if !pi.gpu_nome.is_empty() {
        let x = ca.left + 2.0 * (cw + gap);
        text(dc, br, &pi.gpu_nome, &fonte_n(8.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING), rf(x + 10.0, ca.top + 58.0, x + cw - 8.0, ca.top + 72.0), GRAY2);
    }
    // os discos
    let mut y = ca.top + chh + 14.0;
    text(dc, br, &tr("Discos"), &f.small, rf(ca.left + 2.0, y, ca.right, y + 14.0), GRAY);
    y += 18.0;
    let tem_bat = {
        let mut ps = SYSTEM_POWER_STATUS::default();
        GetSystemPowerStatus(&mut ps).is_ok() && ps.BatteryFlag & 128 == 0 && ps.BatteryLifePercent <= 100
    };
    let fim = ca.bottom - 30.0;
    // os discos só pela thread (GetVolumeInformation num disco externo dormindo pode levar segundos: nunca na interface)
    let discos: Vec<Disco> = pi.discos.clone();
    let io_max = discos.iter().flat_map(|d| d.hist.iter()).fold(1e6f32, |a, v| a.max(*v)) * 1.1;
    for d in &discos {
        if y + 40.0 > fim {
            break;
        }
        let r = rf(ca.left, y, ca.right, y + 40.0);
        cartao(dc, br, r, 12.0, false);
        sym(dc, br, if d.fora { "externaldrive.fill" } else { "internaldrive.fill" }, around(r.left + 18.0, r.top + 20.0, 18.0, 15.0), col(0.75, 0.78, 0.86, 1.0));
        let nome = if d.nome.is_empty() { d.raiz.clone() } else { format!("{} ({})", d.nome, d.raiz) };
        text(dc, br, &nome, &f.title, rf(r.left + 34.0, r.top + 4.0, r.left + 190.0, r.top + 20.0), WHITE);
        text(dc, br, &format!("{} {} {}", bytes_txt(d.livre), tr("livres de"), bytes_txt(d.total)), &f.small, rf(r.left + 34.0, r.top + 21.0, r.left + 200.0, r.top + 35.0), GRAY);
        let uso = 1.0 - d.livre as f32 / d.total.max(1) as f32;
        let bx = r.left + 206.0;
        let bw = (r.right - bx - 150.0).max(40.0);
        let barra = rf(bx, r.top + 17.0, bx + bw, r.top + 23.0);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.12)));
        dc.FillRoundedRectangle(&comum::rr(barra, 3.0, 3.0), br);
        let cu = if uso > 0.9 { RED } else if uso > 0.75 { ORANGE } else { azul };
        if let Some(g) = degrade(dc, pt(barra.left, 0.0), pt(barra.right, 0.0), &[(0.0, clarear(cu, 0.25)), (1.0, cu)]) {
            dc.FillRoundedRectangle(&comum::rr(rf(barra.left, barra.top, barra.left + bw * uso.clamp(0.02, 1.0), barra.bottom), 3.0, 3.0), &g);
        }
        let ix = r.right - 144.0;
        text(dc, br, &format!("↓ {}", rate(d.ler)), &f.small, rf(ix, r.top + 5.0, ix + 74.0, r.top + 19.0), GRAY);
        text(dc, br, &format!("↑ {}", rate(d.esc)), &f.small, rf(ix, r.top + 21.0, ix + 74.0, r.top + 35.0), GRAY);
        linha_viva(dc, br, &d.hist, rf(r.right - 66.0, r.top + 8.0, r.right - 10.0, r.bottom - 8.0), io_max, azul);
        y += 46.0;
    }
    // embaixo: a bateria (se houver) e o tempo ligado
    let mut x = ca.left;
    let linha = |x: &mut f32, simb: &str, c: Cor, t: String| {
        let wdt = largura_texto(&t, &f.sub) + 40.0;
        let r = rf(*x, ca.bottom - 26.0, *x + wdt, ca.bottom);
        chip(dc, br, r, 13.0, 0.0);
        sym(dc, br, simb, around(r.left + 15.0, (r.top + r.bottom) / 2.0, 13.0, 12.0), c);
        text(dc, br, &t, &f.sub, rf(r.left + 28.0, r.top, r.right - 6.0, r.bottom), WHITE);
        *x += wdt + 8.0;
    };
    if tem_bat {
        let mut ps = SYSTEM_POWER_STATUS::default();
        let _ = GetSystemPowerStatus(&mut ps);
        let carregando = ps.ACLineStatus == 1;
        let pct = ps.BatteryLifePercent as u32;
        let resta = if !carregando && ps.BatteryLifeTime != u32::MAX { format!(" · {} h {} min", ps.BatteryLifeTime / 3600, ps.BatteryLifeTime / 60 % 60) } else if carregando { format!(" · {}", tr("carregando")) } else { String::new() };
        let simb = if carregando { "battery.100percent.bolt" } else if pct > 85 { "battery.100percent" } else if pct > 60 { "battery.75percent" } else if pct > 35 { "battery.50percent" } else if pct > 10 { "battery.25percent" } else { "battery.0percent" };
        linha(&mut x, simb, if pct < 20 && !carregando { RED } else { GREEN }, format!("{} {pct}%{resta}", tr("Bateria")));
    }
    let up = GetTickCount64() / 60000;
    linha(&mut x, "hourglass", ORANGE, format!("{} {} h {} min", tr("Ligado há"), up / 60, up % 60));
    let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if GlobalMemoryStatusEx(&mut ms).is_ok() {
        let usado = (ms.ullTotalPhys - ms.ullAvailPhys) as f64 / 1073741824.0;
        linha(&mut x, "rectangle.split.3x1.fill", GREEN, format!("{usado:.1} {} {:.0} GB", tr("de"), ms.ullTotalPhys as f64 / 1073741824.0));
    }
}

// ---- o Início com widgets
/// uma nuvem simples (o tempo não tem símbolo de nuvem no pacote)
unsafe fn nuvem(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, c: Ponto, k: f32, cor: Cor) {
    br.SetColor(&tinta(&cor));
    dc.FillEllipse(&ell(pt(c.x - 5.0 * k, c.y + 2.0 * k), 6.0 * k, 5.0 * k), br);
    dc.FillEllipse(&ell(pt(c.x + 1.0 * k, c.y - 2.0 * k), 7.5 * k, 7.0 * k), br);
    dc.FillEllipse(&ell(pt(c.x + 7.0 * k, c.y + 2.5 * k), 5.5 * k, 4.5 * k), br);
    dc.FillRoundedRectangle(&comum::rr(rf(c.x - 10.0 * k, c.y + 1.0 * k, c.x + 12.0 * k, c.y + 7.0 * k), 3.0 * k, 3.0 * k), br);
}
/// o ícone do tempo, animado em laço suave (pedido de 01/12/2026): as nuvens andam devagar, o sol gira e pulsa, a chuva
/// e a neve caem, o raio pisca na tempestade, a névoa escorre e, à noite, a lua brilha com estrelinhas piscando.
/// Códigos WMO do Open-Meteo: 0 limpo, 1-2 poucas nuvens, 3 nublado, 45/48 névoa, 51-67 e 80-82 chuva, 71-77 e 85-86
/// neve, 95+ tempestade
unsafe fn icone_tempo(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, c: Ponto, code: i32, dia: bool) {
    let t = if anim::reduce_motion() || s().foto.is_some() { 1.3 } else { (anim::now() / 1000.0) as f32 };
    let pi = std::f32::consts::PI;
    let claro = code <= 2;
    let deriva = (t * 0.5).sin() * 2.2;
    // o astro (sol ou lua), sozinho ou atrás da nuvem
    let astro = |dx: f32, dy: f32, k: f32| {
        let p = pt(c.x + dx, c.y + dy);
        if dia {
            let pulso = 1.0 + 0.08 * (t * 1.8).sin();
            mancha(dc, p, 20.0 * k * pulso, 20.0 * k * pulso, hexcor(0xffcf4a, 0.45));
            let mut old = Default::default();
            dc.GetTransform(&mut old);
            dc.SetTransform(&mat::mul(&mat::rot(t * 14.0, p.x, p.y), &old));
            sym(dc, br, "sun.max.fill", around(p.x, p.y, 24.0 * k * pulso, 24.0 * k * pulso), hexcor(0xffcf4a, 1.0));
            dc.SetTransform(&old);
        } else {
            let brilho = 0.5 + 0.5 * (t * 1.2).sin();
            mancha(dc, p, 18.0 * k, 18.0 * k, hexcor(0xc8d0ff, 0.22 + 0.15 * brilho));
            sym(dc, br, "moon.fill", around(p.x, p.y, 19.0 * k, 19.0 * k), hexcor(0xe4e8ff, 1.0));
            // as estrelinhas piscando em volta
            for (i, (ex, ey)) in [(-13.0f32, -10.0f32), (12.0, -13.0), (15.0, 3.0), (-15.0, 6.0)].iter().enumerate() {
                let a = (0.5 + 0.5 * (t * (1.6 + i as f32 * 0.4) + i as f32 * 1.7).sin()).powf(2.0);
                br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.15 + 0.8 * a)));
                let q = pt(p.x + ex * k, p.y + ey * k);
                let r = (0.7 + 0.8 * a) * k;
                dc.FillEllipse(&ell(q, r, r), br);
            }
        }
    };
    if claro {
        if code == 0 {
            astro(0.0, 0.0, 1.0);
        } else {
            astro(-4.0, -4.0, 0.9);
            nuvem(dc, br, pt(c.x + 5.0 + deriva, c.y + 6.0), 0.85, col(0.92, 0.94, 0.98, 1.0));
        }
        return;
    }
    let neve = (71..=77).contains(&code) || (85..=86).contains(&code);
    let chuva = (51..=67).contains(&code) || (80..=82).contains(&code) || code >= 95;
    let nevoa = (45..=48).contains(&code);
    let tempestade = code >= 95;
    // tempestade: a nuvem fica mais escura e pisca com o raio
    let flash = if tempestade { let f = t % 3.2; if f < 0.08 || (0.18..0.24).contains(&f) { 1.0 } else { 0.0 } } else { 0.0 };
    if flash > 0.0 {
        mancha(dc, c, 26.0, 22.0, col(0.85, 0.9, 1.0, 0.45));
    }
    let tom = if tempestade { 0.62 + 0.35 * flash } else { 0.86 };
    nuvem(dc, br, pt(c.x - 5.0 + deriva * 0.6, c.y - 6.0), 0.7, col(tom * 0.82, tom * 0.85, tom * 0.92, 1.0));
    nuvem(dc, br, pt(c.x + deriva, c.y - 2.0), 1.0, col(tom, tom * 1.02, tom * 1.08, 1.0));
    if tempestade && (t % 3.2) < 0.32 {
        // o raio
        br.SetColor(&tinta(&hexcor(0xffd60a, 1.0)));
        let z = [pt(c.x + 1.0, c.y + 6.0), pt(c.x - 3.0, c.y + 12.0), pt(c.x + 1.0, c.y + 12.0), pt(c.x - 2.0, c.y + 19.0)];
        for w in z.windows(2) {
            dc.DrawLine(w[0], w[1], br, 1.8, redondo().as_ref());
        }
    }
    if chuva {
        br.SetColor(&tinta(&hexcor(0x5aa9ff, 1.0)));
        for i in 0..4 {
            let f = (t * 1.5 + i as f32 * 0.27) % 1.0;
            let x = c.x - 8.0 + i as f32 * 5.5 - f * 2.0;
            let y = c.y + 8.0 + f * 11.0;
            br.SetColor(&tinta(&hexcor(0x5aa9ff, (1.0 - f).min(f * 4.0).min(1.0))));
            dc.DrawLine(pt(x, y), pt(x - 1.4, y + 4.0), br, 1.5, redondo().as_ref());
        }
    } else if neve {
        for i in 0..4 {
            let f = (t * 0.55 + i as f32 * 0.29) % 1.0;
            let x = c.x - 8.0 + i as f32 * 5.5 + (t * 2.0 + i as f32).sin() * 1.6;
            let y = c.y + 8.0 + f * 12.0;
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, (1.0 - f).min(f * 4.0).min(1.0))));
            dc.FillEllipse(&ell(pt(x, y), 1.6, 1.6), br);
        }
    } else if nevoa {
        for i in 0..3 {
            let dx = ((t * 0.6 + i as f32 * 0.7) * pi).sin() * 3.0;
            br.SetColor(&tinta(&col(0.85, 0.88, 0.94, 0.55 - i as f32 * 0.12)));
            let y = c.y + 9.0 + i as f32 * 4.0;
            dc.DrawLine(pt(c.x - 10.0 + dx, y), pt(c.x + 10.0 + dx, y), br, 1.6, redondo().as_ref());
        }
    }
}
unsafe fn px_inicio(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, ca: RectF) {
    let st = s();
    let f = fonts();
    let a = ia();
    let ac = acc();
    let (l, r) = (ca.left, ca.right);
    let y = ca.top + 2.0;
    let t = (anim::now() / 1000.0) as f32;
    // o mascote com halo (respira), a data, a saudação e a frase do dia
    let mc = if a.mascote { masc_cor() } else { ac };
    // o mascote já mora no alto do painel: aqui só um brilho suave da cor dele atrás da saudação
    let resp = 1.0 + 0.05 * (t * 1.4).sin();
    mancha(dc, pt(l + 60.0, y + 30.0), 120.0 * resp, 50.0 * resp, alfa(mc, 0.22));
    let x = l + 2.0;
    let hoje = GetLocalTime();
    let pt_br = comum::idioma::pt();
    const DIAS: [&str; 7] = ["domingo", "segunda", "terça", "quarta", "quinta", "sexta", "sábado"];
    const DAYS: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
    const MESES: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
    const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let (dw, mm) = ((hoje.wDayOfWeek as usize).min(6), (hoje.wMonth as usize).clamp(1, 12) - 1);
    let data = if pt_br { format!("{}, {} de {}", DIAS[dw], hoje.wDay, MESES[mm]) } else { format!("{}, {} {}", DAYS[dw], MONTHS[mm], hoje.wDay) }.to_uppercase();
    text(dc, br, &data, &f.small, rf(x, y + 4.0, r, y + 18.0), clarear(mc, 0.35));
    let oi = if hoje.wHour < 12 { "Bom dia" } else if hoje.wHour < 18 { "Boa tarde" } else { "Boa noite" };
    let nome = crate::assistente::primeiro_nome();
    text(dc, br, &format!("{}{}.", tr(oi), if nome.is_empty() { String::new() } else { format!(", {nome}") }), &fonte_painel(25.0, DWRITE_FONT_WEIGHT_EXTRA_BOLD), rf(x, y + 18.0, r, y + 50.0), WHITE);
    let rs = crate::assistente::resumo();
    let tarefas = match rs.tarefas_abertas {
        0 => tr("Nenhuma tarefa aberta"),
        1 => tr("Você tem 1 tarefa aberta"),
        n => format!("{} {n} {}", tr("Você tem"), tr("tarefas abertas")),
    };
    let frase = if rs.proximo_evento.is_empty() { format!("{tarefas} {}", tr("e a agenda livre hoje.")) } else { format!("{tarefas} · {} {}.", tr("a seguir:"), rs.proximo_evento) };
    text(dc, br, &frase, &f.sub, rf(x, y + 50.0, r, y + 66.0), col(0.73, 0.73, 0.77, 1.0));
    draw_entrada(dc, br, rf(l, y + 80.0, r, y + 110.0));
    // as sugestões: uma linha, sem quebrar (o chip vazio era o texto quebrado e cortado)
    let fs = fonte_n(10.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
    let mut sx = l;
    for (i, s_) in SUGESTOES.iter().enumerate() {
        let tx = tr(s_);
        let wdt = largura_texto(&tx, &fs) + 26.0;
        if sx + wdt > r {
            break;
        }
        let q = rf(sx, y + 119.0, sx + wdt, y + 142.0);
        let quente = hq(HitId::Sugestao, i as i32);
        let k = if apertado(HitId::Sugestao, i as i32) { 0.95 } else { 1.0 + 0.04 * quente };
        let mut old = Default::default();
        dc.GetTransform(&mut old);
        dc.SetTransform(&mat::mul(&mat::scale(k, k, (q.left + q.right) / 2.0, (q.top + q.bottom) / 2.0), &old));
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.05 + 0.06 * quente)));
        dc.FillRoundedRectangle(&comum::rr(q, 11.5, 11.5), br);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.10 + 0.08 * quente)));
        dc.DrawRoundedRectangle(&comum::rr(rf(q.left + 0.4, q.top + 0.4, q.right - 0.4, q.bottom - 0.4), 11.5, 11.5), br, 0.8, None);
        text(dc, br, &tx, &fs, q, col(0.9, 0.9, 0.93, 1.0));
        dc.SetTransform(&old);
        if a.on {
            add_hit(HitId::Sugestao, q, i as i32);
        }
        sx += wdt + 6.0;
    }
    // os widgets: música (grande) e embaixo tempo/hábito e timer; à direita o próximo compromisso e as tarefas
    let (g0, g1) = (y + 154.0, ca.bottom);
    let mid = (l + r) / 2.0;
    let gap = 9.0;
    let hm_ = ((g1 - g0 - gap) * 0.54).max(90.0);
    let k1 = rf(l, g0, mid - gap / 2.0, g0 + hm_);
    px_card_musica(dc, br, k1);
    let lb = rf(l, k1.bottom + gap, mid - gap / 2.0, g1);
    let lm = (lb.left + lb.right) / 2.0;
    let wa = rf(lb.left, lb.top, lm - gap / 2.0, lb.bottom);
    let wb = rf(lm + gap / 2.0, lb.top, lb.right, lb.bottom);
    // o tempo (se o widget já buscou) ou o hábito
    match crate::widgets::clima_agora() {
        Some((tc, code, dia, hi, lo, cidade)) => {
            cartao(dc, br, wa, 13.0, false);
            icone_tempo(dc, br, pt(wa.left + 24.0, wa.top + 24.0), code, dia);
            text(dc, br, &format!("{}°", tc.round()), &fonte_n(22.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING), rf(wa.left + 40.0, wa.top + 8.0, wa.right - 10.0, wa.top + 36.0), WHITE);
            text(dc, br, &cidade, &fonte_n(11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING), rf(wa.left + 11.0, wa.bottom - 38.0, wa.right - 8.0, wa.bottom - 22.0), WHITE);
            text(dc, br, &format!("↑ {}°  ↓ {}°", hi.round(), lo.round()), &f.small, rf(wa.left + 11.0, wa.bottom - 22.0, wa.right - 8.0, wa.bottom - 8.0), GRAY);
        }
        None => {
            let d = crate::assistente::dados();
            let (hab, seq) = d.habitos.iter().map(|h| (h.nome.clone(), crate::assistente::sequencia(h))).max_by_key(|x| x.1).unwrap_or_default();
            let quente = hq(HitId::Painel, 5);
            cartao(dc, br, wa, 13.0, quente > 0.5);
            quadradinho(dc, br, rf(wa.left + 11.0, wa.top + 11.0, wa.left + 31.0, wa.top + 31.0), SECAO_COR[5], "calendar.badge.clock");
            let (v, rot) = if hab.is_empty() { (format!("{}/{}", rs.habitos_hoje, rs.habitos), tr("hábitos hoje")) } else { (format!("{seq} {}", tr(if seq == 1 { "dia" } else { "dias" })), hab) };
            text(dc, br, &v, &fonte_painel(17.0, DWRITE_FONT_WEIGHT_EXTRA_BOLD), rf(wa.left + 11.0, wa.bottom - 40.0, wa.right - 8.0, wa.bottom - 20.0), WHITE);
            text(dc, br, &rot, &f.small, rf(wa.left + 11.0, wa.bottom - 21.0, wa.right - 8.0, wa.bottom - 7.0), GRAY);
            add_hit(HitId::Painel, wa, 5);
        }
    }
    // o timer: correndo, o anel; parado, três atalhos
    cartao(dc, br, wb, 13.0, false);
    if st.t_run {
        let left = timer_left();
        let c = pt(wb.left + 26.0, (wb.top + wb.bottom) / 2.0);
        ring(dc, br, c, 15.0, if st.t_total > 0.0 { (left / st.t_total) as f32 } else { 0.0 }, 4.0);
        text(dc, br, &clock(left / 1000.0), &fonte_n(17.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING), rf(c.x + 22.0, c.y - 14.0, wb.right - 6.0, c.y + 6.0), if st.t_paused { GRAY } else { WHITE });
        text(dc, br, &tr(if st.t_paused { "Pausado" } else { "Timer" }), &f.small, rf(c.x + 22.0, c.y + 5.0, wb.right - 6.0, c.y + 18.0), ORANGE);
        add_hit(HitId::Painel, wb, 8);
    } else {
        quadradinho(dc, br, rf(wb.left + 11.0, wb.top + 11.0, wb.left + 31.0, wb.top + 31.0), SECAO_COR[8], "timer");
        text(dc, br, &tr("Timer"), &f.title, rf(wb.left + 37.0, wb.top + 11.0, wb.right - 6.0, wb.top + 31.0), WHITE);
        let qw = (wb.right - wb.left - 22.0 - 8.0) / 3.0;
        for (j, m) in [5, 10, 25].iter().enumerate() {
            let q = rf(wb.left + 11.0 + j as f32 * (qw + 4.0), wb.bottom - 32.0, wb.left + 11.0 + j as f32 * (qw + 4.0) + qw, wb.bottom - 10.0);
            let h = hq(HitId::Quick, *m);
            br.SetColor(&tinta(&col(1.0, 0.62, 0.04, 0.16 + 0.14 * h)));
            dc.FillRoundedRectangle(&comum::rr(q, 11.0, 11.0), br);
            text(dc, br, &m.to_string(), &fonte_n(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER), q, hexcor(0xffb340, 1.0));
            add_hit(HitId::Quick, q, *m);
        }
    }
    // à direita: o próximo compromisso e as tarefas
    let x2 = mid + gap / 2.0;
    let ev = rf(x2, g0, r, g0 + 56.0);
    let qe = hq(HitId::Painel, 99);
    cartao(dc, br, ev, 13.0, qe > 0.5);
    let qy = (ev.top + ev.bottom) / 2.0;
    quadradinho(dc, br, rf(ev.left + 11.0, qy - 10.5, ev.left + 32.0, qy + 10.5), SECAO_COR[1], "calendar");
    let (linha1, linha2) = if rs.proximo_evento.is_empty() {
        (tr("Agenda livre hoje"), tr("nenhum compromisso pela frente"))
    } else {
        let pe = rs.proximo_evento.clone();
        let (hora, titulo) = pe.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((String::new(), pe.clone()));
        let falta = match (hora.get(0..2).and_then(|x| x.parse::<i32>().ok()), hora.get(3..5).and_then(|x| x.parse::<i32>().ok())) {
            (Some(hh), Some(mi)) if hora.len() == 5 => {
                let m = hh * 60 + mi - (hoje.wHour as i32 * 60 + hoje.wMinute as i32);
                if m <= 0 { String::new() } else if m < 60 { format!(" · {} {m} min", tr("em")) } else { format!(" · {} {} h", tr("em"), (m + 30) / 60) }
            }
            _ => String::new(),
        };
        (format!("{} {titulo}", tr("A seguir:")), format!("{}, {hora}{falta}", tr("hoje")))
    };
    text(dc, br, &linha1, &f.title, rf(ev.left + 42.0, qy - 15.0, ev.right - 10.0, qy + 1.0), WHITE);
    text(dc, br, &linha2, &f.small, rf(ev.left + 42.0, qy + 1.0, ev.right - 10.0, qy + 15.0), col(0.66, 0.66, 0.71, 1.0));
    let tk = rf(x2, ev.bottom + gap, r, g1);
    cartao(dc, br, tk, 13.0, false);
    quadradinho(dc, br, rf(tk.left + 11.0, tk.top + 11.0, tk.left + 31.0, tk.top + 31.0), SECAO_COR[3], "checklist");
    text(dc, br, &tr("Tarefas"), &f.title, rf(tk.left + 38.0, tk.top + 11.0, tk.right - 40.0, tk.top + 31.0), WHITE);
    if rs.tarefas_abertas > 0 {
        let bb = rf(tk.right - 36.0, tk.top + 14.0, tk.right - 10.0, tk.top + 28.0);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.12)));
        dc.FillRoundedRectangle(&comum::rr(bb, 7.0, 7.0), br);
        text(dc, br, &rs.tarefas_abertas.to_string(), &f.small_c, bb, GRAY);
    }
    add_hit(HitId::Painel, rf(tk.left, tk.top, tk.right, tk.top + 36.0), 3);
    let d = crate::assistente::dados();
    let abertas: Vec<usize> = (0..d.tarefas.len()).filter(|&i| !d.tarefas[i].feita).collect();
    let mut yy = tk.top + 38.0;
    if abertas.is_empty() {
        sym(dc, br, "checkmark", around((tk.left + tk.right) / 2.0, (yy + tk.bottom) / 2.0 - 8.0, 16.0, 14.0), GREEN);
        text(dc, br, &tr("Nenhuma tarefa aberta"), &f.small_c, rf(tk.left, (yy + tk.bottom) / 2.0 + 2.0, tk.right, (yy + tk.bottom) / 2.0 + 16.0), GRAY);
    }
    for &i in &abertas {
        if yy + 22.0 > tk.bottom - 6.0 {
            break;
        }
        let rw = rf(tk.left + 6.0, yy, tk.right - 6.0, yy + 22.0);
        let q = hq(HitId::Tarefa, i as i32);
        if q > 0.01 {
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.06 * q.min(1.0))));
            dc.FillRoundedRectangle(&comum::rr(rw, 8.0, 8.0), br);
        }
        let cc = pt(rw.left + 11.0, (rw.top + rw.bottom) / 2.0);
        br.SetColor(&tinta(&if q > 0.5 { GREEN } else { GRAY }));
        dc.DrawEllipse(&ell(cc, 5.5 + 0.8 * q, 5.5 + 0.8 * q), br, 1.3, None);
        text(dc, br, &d.tarefas[i].texto.clone(), &f.sub, rf(rw.left + 24.0, rw.top, rw.right - 4.0, rw.bottom), WHITE);
        add_hit(HitId::Tarefa, rw, i as i32);
        yy += 23.0;
    }
}
/// o cartão da música do Início (tingido pela capa, com as barrinhas e o play)
unsafe fn px_card_musica(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, k1: RectF) {
    let st = s();
    let f = fonts();
    let tc = cor_da_capa_suave();
    let has = st.m.has;
    add_hit(HitId::Painel, k1, 7);
    let q = hq(HitId::Painel, 7);
    br.SetColor(&tinta(&if has { col(tc.r * 0.16 + 0.03, tc.g * 0.16 + 0.02, tc.b * 0.16 + 0.02, 1.0) } else { col(1.0, 1.0, 1.0, 0.045 + 0.02 * q) }));
    dc.FillRoundedRectangle(&comum::rr(k1, 15.0, 15.0), br);
    if has {
        dc.PushAxisAlignedClip(&k1, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        mancha(dc, pt(k1.left + (k1.right - k1.left) * 0.2, k1.top + (k1.bottom - k1.top) * 0.1), (k1.right - k1.left) * 0.9, (k1.bottom - k1.top) * 0.85, col(tc.r, tc.g, tc.b, 0.45 + 0.1 * q));
        dc.PopAxisAlignedClip();
    }
    let capa = rf(k1.left + 12.0, k1.top + 12.0, k1.left + 58.0, k1.top + 58.0);
    if has && st.art.is_some() {
        mancha(dc, pt((capa.left + capa.right) / 2.0, capa.bottom), 30.0, 12.0, col(tc.r, tc.g, tc.b, 0.5));
    }
    draw_art(dc, br, capa, 9.0);
    let tx = capa.right + 10.0;
    if has {
        text(dc, br, &format!("{} {}", tr("Tocando no"), nome_do_app_tocando()).to_uppercase(), &f.small, rf(tx, capa.top - 1.0, k1.right - 10.0, capa.top + 13.0), clarear(tc, 0.65));
        text(dc, br, &st.m.title.clone(), &f.title, rf(tx, capa.top + 14.0, k1.right - 10.0, capa.top + 31.0), WHITE);
        text(dc, br, &st.m.artist.clone(), &f.small, rf(tx, capa.top + 31.0, k1.right - 10.0, capa.top + 45.0), clarear(tc, 0.7));
    } else {
        text(dc, br, &tr("Nada tocando"), &f.title, rf(tx, capa.top + 14.0, k1.right - 10.0, capa.top + 31.0), GRAY);
    }
    let (bb, pr) = (k1.bottom - 12.0, 14.0);
    let mut bandas = [0.0f32; crate::espectro::N];
    let vivo = crate::espectro::bandas(&mut bandas);
    let t = (anim::now() / 1000.0) as f32;
    let nb = (((k1.right - k1.left) - 60.0) / 6.5).clamp(4.0, 24.0) as usize;
    for i in 0..nb {
        let v = if vivo { bandas[(i * 2 + 2).min(crate::espectro::N - 1)] } else if st.m.playing { st.bars[i % 4] * (0.6 + 0.4 * (t * 3.0 + i as f32).sin()) } else { 0.12 };
        let h = 4.0 + v.clamp(0.0, 1.0) * ((k1.bottom - capa.bottom) - 22.0).clamp(8.0, 30.0);
        let bx = k1.left + 12.0 + i as f32 * 6.5;
        br.SetColor(&tinta(&if i % 2 == 0 { clarear(tc, 0.35) } else { clarear(tc, 0.5) }));
        dc.FillRoundedRectangle(&comum::rr(rf(bx, bb - h, bx + 3.8, bb), 1.9, 1.9), br);
    }
    let pc_ = pt(k1.right - 12.0 - pr, bb - pr);
    let hp = hq(HitId::Play, 0);
    let rr = pr * if apertado(HitId::Play, 0) { 0.9 } else { 1.0 + 0.08 * hp };
    br.SetColor(&tinta(&if has { WHITE } else { col(1.0, 1.0, 1.0, 0.25) }));
    dc.FillEllipse(&ell(pc_, rr, rr), br);
    let escuro = col(tc.r * 0.15, tc.g * 0.1, tc.b * 0.1, 1.0);
    sym(dc, br, if st.m.playing { "pause.fill" } else { "play.fill" }, around(pc_.x + if st.m.playing { 0.0 } else { 1.0 }, pc_.y, 10.0, 12.0), escuro);
    if has {
        add_hit(HitId::Play, around(pc_.x, pc_.y, pr * 2.0, pr * 2.0), 0);
    }
}
fn px_tarefa(i: usize) {
    let d = crate::assistente::dados();
    if let Some(t) = d.tarefas.get_mut(i) {
        t.feita = !t.feita;
        if t.feita {
            crate::assistente::ganha_xp(10);
        }
        crate::assistente::salva();
    }
}

// ---- o volume do app (Música): o que a pessoa acabou de pôr fica na tela até o app confirmar
fn px_vol_mostra(lido: f32) -> f32 {
    let p = px();
    if anim::now() - p.vol_at < 1800.0 || s().press_hit == HitId::AppVol { p.vol_v } else { lido }
}
fn px_vol_pede(v: f32) {
    let p = px();
    p.vol_v = v.clamp(0.0, 1.0);
    p.vol_at = anim::now();
}
/// o ponto na barra (as coordenadas da janela): a fração exata, sem a folga da área de clique
fn px_vol_fracao(p: Ponto) -> Option<f32> {
    let b = px().vol_barra;
    (b.right - b.left > 1.0).then(|| ((p.x - b.left) / (b.right - b.left)).clamp(0.0, 1.0))
}

// ---- roda do mouse no painel: conversa, copiados, rodas do timer e o volume da música
fn px_roda(wp: WPARAM, l: LPARAM) -> bool {
    let st = s();
    if st.mode != Mode::Open || !ia().grande {
        return false;
    }
    let d = ((wp.0 >> 16) as u16 as i16) as f32 / 120.0;
    let mut q = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
    unsafe {
        let _ = comum::windows::Win32::Graphics::Gdi::ScreenToClient(st.wnd, &mut q);
    }
    let p = pt(q.x as f32 / sc(), q.y as f32 / sc());
    let h = hit_at(p);
    let a = ia();
    let feito = if st.tab == TAB_IA && a.sub == 0 && h.is_some_and(|h| matches!(h.id, HitId::ConvItem | HitId::ConvApaga | HitId::ConvNova)) {
        let x = px();
        x.conv_alvo = (x.conv_alvo - d * 48.0).clamp(0.0, x.conv_max);
        true
    } else if st.tab == TAB_IA && a.sub == 0 {
        let x = px();
        x.chat_alvo = (x.chat_alvo - d * 56.0).clamp(0.0, x.chat_max);
        x.chat_seguir = x.chat_alvo >= x.chat_max - 2.0;
        true
    } else if st.tab == TAB_IA && a.sub == SUB_VOZES {
        vz_rolar(d)
    } else if st.tab == TAB_IA && a.sub == SUB_AJUSTES {
        let r = AJ_ROL.get();
        r.0 = (r.0 - d * 56.0).clamp(0.0, r.1);
        true
    } else if st.tab == TAB_CLIP {
        let x = px();
        x.clip_alvo = (x.clip_alvo - d * 56.0).clamp(0.0, x.clip_max);
        true
    } else if st.tab == TAB_TIMER && !st.t_run && h.is_some_and(|h| h.id == HitId::Roda) {
        // roda para cima: o número de antes (como arrastar para baixo)
        let n = (d.abs().round() as i32).clamp(1, 5);
        px_gira(h.unwrap().arg.max(0) as usize, if d > 0.0 { -n } else { n });
        true
    } else if st.tab == TAB_HOME && h.is_some_and(|h| matches!(h.id, HitId::AppVol | HitId::AppMute)) {
        let atual = px_vol_mostra(if spotify_no_comando() { crate::spotify::volume().unwrap_or(0.5) } else { av().v });
        app_vol_poe((atual + d * 0.05).clamp(0.0, 1.0));
        true
    } else {
        false
    };
    if feito {
        start_frames();
    }
    feito
}
/// o arrasto das rodas do timer (true: o movimento é dele)
fn px_arrasta(p: Ponto) -> bool {
    let st = s();
    let x = px();
    let Some((c, y0, g0, _, mexeu)) = x.arrasto else { return false };
    let Some(h) = st.hits.iter().find(|h| h.id == HitId::Roda && h.arg == c as i32).copied() else { return false };
    let rh = ((h.r.bottom - h.r.top) / 5.0).max(1.0);
    let dy = p.y - y0;
    let atual = g0 - dy / rh;
    x.arrasto = Some((c, y0, g0, atual, mexeu || dy.abs() > 3.0));
    true
}
/// soltou: o arrasto das rodas assenta na linha mais perto (true: não é clique)
fn px_solta() -> bool {
    let x = px();
    match x.arrasto.take() {
        Some((c, _, _, atual, true)) => {
            mola_poe(K_GIRO + c as u64, atual);
            x.giro[c] = atual.round() as i32;
            true
        }
        _ => false,
    }
}

// ---- modo foto: o painel em cada seção, com dados de exemplo (nada é gravado)
fn px_foto(modo: &str) {
    // "painel-chat~grafite": o tema só na foto
    let modo = match modo.split_once('~') {
        Some((m, v)) => {
            *VISUAL_FOTO.get() = VISUAIS.iter().position(|x| x.0 == v).map(|i| i as u8);
            m
        }
        None => modo,
    };
    let st = s();
    let a = ia();
    st.m = Media { has: true, playing: true, can_shuffle: true, title: tr("Música de exemplo"), artist: tr("Artista"), tint: col(1.0, 0.55, 0.45, 1.0), pos: 74.0, len: 213.0, ..Default::default() };
    st.open_on = true;
    (a.grande, a.on, a.mascote, a.nome) = (true, true, true, "Jarvis".into());
    let exemplo_chat = || {
        let a = ia();
        a.hist.clear();
        a.hist.push_back(("lembre do preço do claude pra mim".into(), "Claro, Alex, mas qual valor devo guardar? Me diga o preço e o plano que eu anoto na sua memória.".into()));
        a.hist.push_back(("o valor max! anote na memoria".into(), "Anotado, Alex: Claude Max a 100 dólares por mês no nível 5x e 200 dólares no nível 20x. Quer que eu te lembre antes da renovação?".into()));
        a.hist.push_back(("obrigado! salvou na memoria?".into(), "Salvou sim, Alex. Está na sua memória: Claude Max a 100 dólares por mês (5x) ou 200 dólares (20x). É só perguntar quando precisar.".into()));
        if FOTO_FONTES.load(std::sync::atomic::Ordering::Relaxed) {
            a.hist.push_back(("quais as notícias de hoje?".into(), "Hoje o Brasil divulga o PIB do terceiro trimestre, num cenário de economia desacelerando e juros altos. Lá fora, os chanceleres da OTAN se reúnem em Bruxelas. Sources: • [Greve de 2 de dezembro](https://simula.pt/noticias/greve-2-dezembro-2026/) • [Infobae, 2 de dezembro de 2026](https://www.infobae.com/america/agencias/2026/12/02/miercoles/) • [Unitel, 2 de dezembro de 2026](https://unitel.bo/noticias/agencias/miercoles-2-de-diciembre/)".into()));
        }
    };
    match modo {
        "painel-chat-fontes" => {
            FOTO_FONTES.store(true, std::sync::atomic::Ordering::Relaxed);
            return px_foto("painel-chat");
        }
        "painel-chat" | "painel-chat-pensando" | "painel-chat-digitando" | "painel-chat-ia" | "painel-chat-modelo" => {
            menu_ia().qual = if modo == "painel-chat-ia" { 1 } else if modo == "painel-chat-modelo" { 2 } else { 0 };
            st.tab = TAB_IA;
            a.sub = 0;
            exemplo_chat();
            *conversa() = a.hist.iter().cloned().collect();
            {
                let (v, i) = convs();
                let ex = |t: &str, h: u64| Conv { id: h, titulo: t.into(), quando: agora_s().saturating_sub(h), msgs: vec![(t.into(), "…".into())] };
                v.insert(0, ex("Receita de bolo de cenoura", 3 * 86400));
                v.insert(0, ex("Ideias para o README do WacOS", 86400 + 3600));
                v.insert(0, ex("Quanto custa a RTX 5080?", 7200));
                *i = v.len() - 1;
                v[*i].titulo = "lembre do preço do claude pra mim".into();
            }
            px().chat_n = Some(a.hist.len());
            if modo == "painel-chat-pensando" {
                a.fase = IaFase::Pensando;
                a.no_painel = true;
                a.ouvido = "e quanto custa o Pro?".into();
            }
            if modo == "painel-chat-digitando" {
                a.digitando = true;
                a.escrito = "quanto custa o plano Pro por ano?".into();
                let p = px();
                p.cur = 13;
                p.ancora = Some(5);
                p.tecla_at = anim::now();
                a.escrito_at = anim::now();
            }
        }
        "painel-memoria" | "painel-memoria-foco" => {
            st.tab = TAB_IA;
            a.sub = SUB_MEMORIA;
            let d = crate::assistente::dados();
            d.memoria = vec![
                "[Other] O plano Claude Max custa 100 dólares por mês no nível 5x e 200 dólares no nível 20x".into(),
                "[People] A irmã do Alex se chama Bia e faz aniversário em março".into(),
                "[Work] Alex usa o WacOS todo dia".into(),
                "[Likes] Alex prefere respostas curtas e diretas".into(),
                "[Likes] Gosta de Trippie Redd e de playlists de foco".into(),
                "[Health] Treina na academia às terças e quintas".into(),
                "[Places] Mora em São Paulo".into(),
                "[Work] Reunião de equipe toda segunda às 10h".into(),
            ];
            if modo == "painel-memoria-foco" {
                px().mem_sel = 0;
            }
        }
        "painel-timer" => st.tab = TAB_TIMER,
        m if m.starts_with("painel-tempo-") => {
            st.tab = TAB_IA;
            a.sub = SUB_INICIO;
            let (code, dia) = match &m[13..] {
                "sol" => (0, true),
                "nuvem" => (2, true),
                "chuva" => (63, true),
                "neve" => (73, true),
                "raio" => (95, true),
                _ => (0, false),
            };
            crate::widgets::clima_exemplo(code, dia);
        }
        "painel-ligacao" => {
            st.tab = TAB_IA;
            a.sub = 0;
            let p = px();
            (p.liga, p.liga_at) = (true, anim::now() - 83000.0);
            a.fase = IaFase::Resposta;
            a.no_painel = true;
            a.resp = "Claro! O plano Pro custa 20 dólares por mês, ou 17 por mês no plano anual.".into();
        }
        "painel-ajustes" | "painel-ajustes-fim" => {
            st.tab = TAB_IA;
            a.sub = SUB_AJUSTES;
            if modo == "painel-ajustes-fim" {
                *AJ_ROL.get() = (250.0, 250.0, 0.0);
            }
        }
        m if m.starts_with("painel-guia") => {
            st.tab = TAB_IA;
            a.sub = SUB_GUIA;
            GUIA_PASSO.get().0 = m.trim_start_matches("painel-guia").trim_start_matches('-').parse::<usize>().unwrap_or(1).saturating_sub(1);
        }
        "painel-temas" => {
            st.tab = TAB_IA;
            a.sub = SUB_TEMAS;
        }
        "painel-vozes" => {
            st.tab = TAB_IA;
            a.sub = SUB_VOZES;
        }
        "painel-controle" => {
            st.tab = TAB_IA;
            a.sub = SUB_CONTROLE;
        }
        "painel-timer-correndo" => {
            st.tab = TAB_TIMER;
            st.t_run = true;
            st.t_paused = false;
            st.t_total = 25.0 * 60000.0;
            st.t_end = anim::now() + 17.0 * 60000.0 + 42000.0;
        }
        "painel-copiado" => {
            st.tab = TAB_CLIP;
            st.clips = [
                "// WacOS Discord bot for Cloudflare Workers: responde aos comandos /download, /issues e /changelog direto do GitHub",
                "**New goal: $200 a month to keep WacOS going** — every bit helps pay for the build machine and the test VMs.",
                "Help keep WacOS going",
                "**Help keep WacOS going** WacOS is free and open source. If it made your PC feel like a Mac, consider sponsoring.",
                "\u{1}C:\\Users\\Public\\Documents\\relatorio-final.pdf\nC:\\Users\\Public\\Pictures\\print.png",
            ]
            .iter()
            .map(|x| x.to_string())
            .collect();
        }
        "painel-pc" => {
            st.tab = TAB_STATS;
            for i in 0..40 {
                let x = i as f32 / 6.0;
                st.st.cpu.push_back(0.25 + 0.15 * x.sin());
                st.st.mem.push_back(0.72 + 0.03 * (x * 0.5).cos());
                st.st.net.push_back(120e3 * (1.0 + (x * 1.7).sin()));
            }
            (st.st.cpu_now, st.st.mem_now, st.st.down, st.st.up) = (0.31, 0.75, 180e3, 24e3);
            let mut pi = PcInfo { tem_gpu: true, gpu_now: 0.42, temp: 58.0, ..Default::default() };
            if let Some(n) = nvml_abre() {
                pi.gpu_nome = n.nome;
            }
            for i in 0..40 {
                pi.gpu.push_back(0.35 + 0.2 * (i as f32 / 4.0).sin().abs());
            }
            pi.discos = pc_discos(&[]);
            for (k, d) in pi.discos.iter_mut().enumerate() {
                for i in 0..40 {
                    d.hist.push_back(2e6 * (1.0 + ((i + k * 7) as f32 / 3.0).sin()));
                }
                (d.ler, d.esc) = (1.2e6 + k as f64 * 3e5, 3.4e5);
            }
            *PCI.lock().unwrap() = Some(pi);
        }
        _ => {
            st.tab = TAB_IA;
            a.sub = SUB_INICIO;
        }
    }
}

// ---- o trilho de seções no alto do painel (no lugar da barra lateral): ícones redondos num trilho de vidro; a escolhida
// vira uma pílula com o nome na cor da seção (a largura anda com mola); passar o ponteiro mostra o nome embaixo
const K_PILL: u64 = 0xA400_0000_0000_0000;
unsafe fn px_trilho(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, b: RectF, top: f32, x_min: f32) {
    let cur = secao_atual();
    let fl = fonte_n(11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    // os Ajustes da Ilha só aparecem no trilho quando abertos (pela engrenagem)
    let vis: Vec<usize> = (0..SECOES.len()).filter(|&i| secao_visivel(i) && !(SECOES[i].3 == SUB_AJUSTES && SECOES[i].2 == TAB_IA && cur != Some(i))).collect();
    let (h, gap) = (26.0f32, 2.0f32);
    let largura_max = b.right - 14.0 - x_min;
    let fixos = vis.len() as f32 * h + gap * (vis.len().saturating_sub(1)) as f32;
    let ws: Vec<f32> = vis
        .iter()
        .map(|&i| {
            let extra = if cur == Some(i) { (largura_texto(&tr(SECOES[i].0), &fl) + 14.0).min((largura_max - fixos).max(0.0)) } else { 0.0 };
            mola_k(K_PILL + i as u64, h + extra, 0.34, 0.66, 0.05, None).max(h * 0.8)
        })
        .collect();
    let total: f32 = ws.iter().sum::<f32>() + gap * (vis.len().saturating_sub(1)) as f32;
    let mut x = (b.right - 14.0 - total).max(x_min);
    let y0 = top + 4.0;
    let trilho = rf(x - 4.0, y0 - 4.0, x + total + 4.0, y0 + h + 4.0);
    let vis_t = visual_ilha();
    let rt_ = (h + 8.0) / 2.0;
    match vis_t {
        1 => {
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.045)));
            dc.FillRoundedRectangle(&comum::rr(trilho, rt_, rt_), br);
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.07)));
            dc.DrawRoundedRectangle(&comum::rr(rf(trilho.left + 0.4, trilho.top + 0.4, trilho.right - 0.4, trilho.bottom - 0.4), rt_, rt_), br, 0.8, None);
        }
        2 => {
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.14)));
            dc.DrawRoundedRectangle(&comum::rr(rf(trilho.left + 0.5, trilho.top + 0.5, trilho.right - 0.5, trilho.bottom - 0.5), rt_, rt_), br, 1.0, None);
        }
        3 => {
            br.SetColor(&tinta(&alfa(NAVY, 0.14)));
            dc.FillRoundedRectangle(&comum::rr(trilho, rt_, rt_), br);
        }
        _ => {
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.07)));
            dc.FillRoundedRectangle(&comum::rr(trilho, rt_, rt_), br);
        }
    }
    let mut dica: Option<(f32, usize, f32)> = None;
    for (j, &i) in vis.iter().enumerate() {
        let w = ws[j];
        let r = rf(x, y0, x + w, y0 + h);
        let on = cur == Some(i);
        let q = hq(HitId::Painel, i as i32);
        let cor = hexcor(SECAO_COR[i].0, 1.0);
        if on {
            match vis_t {
                1 => {
                    br.SetColor(&tinta(&alfa(cor, 0.24)));
                    dc.FillRoundedRectangle(&comum::rr(r, h / 2.0, h / 2.0), br);
                    br.SetColor(&tinta(&alfa(cor, 0.5)));
                    dc.DrawRoundedRectangle(&comum::rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), h / 2.0, h / 2.0), br, 1.0, None);
                }
                2 => {
                    br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.7)));
                    dc.DrawRoundedRectangle(&comum::rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), h / 2.0, h / 2.0), br, 1.0, None);
                }
                3 => {
                    br.SetColor(&tinta(&alfa(acc(), 0.9)));
                    dc.FillRoundedRectangle(&comum::rr(r, h / 2.0, h / 2.0), br);
                }
                _ => {
                    // (estilo Apple: a escolhida em cinza claro, como o controle segmentado)
                    br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.18)));
                    dc.FillRoundedRectangle(&comum::rr(r, h / 2.0, h / 2.0), br);
                }
            }
        } else if q > 0.01 {
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.08 * q.min(1.2))));
            dc.FillEllipse(&ell(pt(r.left + h / 2.0, y0 + h / 2.0), h / 2.0 * (0.8 + 0.2 * q.min(1.2)), h / 2.0 * (0.8 + 0.2 * q.min(1.2))), br);
        }
        let k = if apertado(HitId::Painel, i as i32) { 0.82 } else { 1.0 + 0.16 * q };
        sym(dc, br, SECOES[i].1, around(r.left + h / 2.0, y0 + h / 2.0, 14.0 * k, 14.0 * k), if on && vis_t == 1 { clarear(cor, 0.3) } else if on || q > 0.3 { WHITE } else { GRAY });
        if w > h + 6.0 {
            dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            text(dc, br, &tr(SECOES[i].0), &fl, rf(r.left + h - 3.0, y0, r.left + h + 300.0, y0 + h), WHITE);
            dc.PopAxisAlignedClip();
        }
        if !on && q > 0.4 {
            dica = Some((r.left + h / 2.0, i, q.min(1.0)));
        }
        add_hit(HitId::Painel, r, i as i32);
        x += w + gap;
    }
    // o nome do ícone sob o ponteiro, numa etiqueta escura logo abaixo
    if let Some((cx, i, q)) = dica {
        let nome = tr(SECOES[i].0);
        let f = fonts();
        let lw = largura_texto(&nome, &f.small) + 16.0;
        let x0 = (cx - lw / 2.0).min(b.right - 6.0 - lw);
        let r = rf(x0, y0 + h + 7.0, x0 + lw, y0 + h + 25.0);
        br.SetColor(&tinta(&col(0.1, 0.1, 0.13, 0.95 * q)));
        dc.FillRoundedRectangle(&comum::rr(r, 9.0, 9.0), br);
        text(dc, br, &nome, &f.small_c, r, alfa(WHITE, q));
    }
}

// ---- os sons da Ilha (ajuste ilha_sons, ligado por padrão): o tique das rodas do timer, a resposta do assistente e as
// notificações
fn px_sons() -> bool {
    shell::setting("ilha_sons", "1") != "0"
}
/// o volume dos sons da Ilha (ilha_sons_volume 0..100; 0 = sem som)
/// toca um WAV da memória (o buffer é estático, nunca apagado) numa thread: o PlaySound pode esperar o dispositivo de
/// áudio (a voz tocando) e a interface nunca espera por ele
fn toca_memoria(p: usize) {
    std::thread::spawn(move || unsafe {
        use comum::windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        let _ = PlaySoundW(PCWSTR(p as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    });
}
fn px_sons_volume() -> f32 {
    shell::setting("ilha_sons_volume", "80").parse::<f32>().unwrap_or(80.0).clamp(0.0, 100.0) / 100.0
}
/// toca sons\mac\<nome>.wav no volume dos sons da Ilha (lido uma vez e guardado já no volume; tocado da memória)
fn px_toca(nome: &str) {
    let vol = px_sons_volume();
    if !px_sons() || s().foto.is_some() || vol <= 0.001 {
        return;
    }
    // um buffer por (som, volume), nunca trocado nem apagado: o PlaySound assíncrono lê dele enquanto toca
    static CACHE: Global<Option<HashMap<(String, u32), Vec<u8>>>> = Global::new(None);
    let m = CACHE.get().get_or_insert_with(HashMap::new);
    let vk = (vol * 20.0).round() as u32; // passos de 5%
    let k = (nome.to_string(), vk);
    if !m.contains_key(&k) {
        let p = comum::install_dir().join("sons").join("mac").join(format!("{nome}.wav"));
        let Ok(mut b) = std::fs::read(&p) else { return };
        escala_wav(&mut b, vk as f32 / 20.0);
        m.insert(k.clone(), b);
    }
    if let Some(b) = m.get(&k) {
        toca_memoria(b.as_ptr() as usize);
    }
}
/// um WAV PCM de 16 bits no volume k (o bloco "data")
fn escala_wav(b: &mut [u8], k: f32) {
    if b.len() < 44 || &b[0..4] != b"RIFF" || u16::from_le_bytes([b[34], b[35]]) != 16 {
        return;
    }
    let mut i = 12usize;
    while i + 8 <= b.len() {
        let tam = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        if &b[i..i + 4] == b"data" {
            let fim = (i + 8 + tam).min(b.len());
            crate::voz::escala_pcm(&mut b[i + 8..fim], k);
            return;
        }
        i += 8 + tam + (tam & 1);
    }
}
/// o tique: um clique curto (25 ms) feito aqui, tocado da memória; um tique novo corta o anterior, como no relógio
fn px_tique() {
    if !px_sons() || s().foto.is_some() {
        return;
    }
    static ONDA: Global<Vec<u8>> = Global::new(Vec::new());
    static ULT: Global<f64> = Global::new(0.0);
    let agora = anim::now();
    if agora - *ULT.get() < 28.0 {
        return; // rodando muito rápido: um tique a cada ~30 ms basta
    }
    *ULT.get() = agora;
    let w = ONDA.get();
    if w.is_empty() {
        let (taxa, n) = (44100u32, 44100 * 25 / 1000);
        let mut dados: Vec<u8> = Vec::with_capacity(n as usize * 2);
        let mut ruido = 0x1234_5678u32;
        for i in 0..n {
            let t = i as f32 / taxa as f32;
            ruido ^= ruido << 13;
            ruido ^= ruido >> 17;
            ruido ^= ruido << 5;
            let r = (ruido as f32 / u32::MAX as f32) * 2.0 - 1.0;
            let env = (-t * 260.0).exp();
            let v = ((t * 2.0 * std::f32::consts::PI * 2900.0).sin() * 0.55 + r * 0.45) * env * 0.32;
            dados.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
        let mut h = Vec::new();
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + dados.len() as u32).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&taxa.to_le_bytes());
        h.extend_from_slice(&(taxa * 2).to_le_bytes());
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&(dados.len() as u32).to_le_bytes());
        h.extend_from_slice(&dados);
        *w = h;
    }
    // no volume dos sons: um buffer por passo de 5%, guardado (nunca trocado enquanto toca)
    let vk = (px_sons_volume() * 20.0).round() as u32;
    if vk == 0 {
        return;
    }
    static POR_VOL: Global<Option<HashMap<u32, Vec<u8>>>> = Global::new(None);
    let m = POR_VOL.get().get_or_insert_with(HashMap::new);
    let b = m.entry(vk).or_insert_with(|| {
        let mut c = w.clone();
        escala_wav(&mut c, vk as f32 / 20.0);
        c
    });
    toca_memoria(b.as_ptr() as usize);
}

// ---- a Central de Controle na Ilha (página do painel): Wi-Fi, Bluetooth, Foco e Modo Escuro em botões redondos, e o
// brilho e o volume do sistema em barras grossas como no macOS (o mesmo estado e as mesmas ações da Central, central.rs)
const SUB_CONTROLE: usize = 8;
const WM_IL_CC: u32 = WM_APP + 78;
fn px_cc_valor(k: usize, lido: f32) -> f32 {
    let p = px();
    let segura = anim::now() - p.cc_at[k] < 1600.0 || s().press_hit == if k == 0 { HitId::CcBrilho } else { HitId::CcVolume };
    if segura { p.cc_v[k] } else { lido }
}
fn px_cc_ponto(id: HitId, q: Ponto) {
    let k = if id == HitId::CcBrilho { 0 } else { 1 };
    let b = px().cc_barra[k];
    if b.right - b.left < 1.0 {
        return;
    }
    let v = ((q.x - b.left) / (b.right - b.left)).clamp(0.0, 1.0);
    let p = px();
    if (v - p.cc_v[k]).abs() < 0.004 && anim::now() - p.cc_at[k] < 1600.0 {
        return;
    }
    (p.cc_v[k], p.cc_at[k]) = (v, anim::now());
    if k == 0 {
        crate::central::ilha_brilho(v);
    } else {
        crate::central::ilha_volume(v);
    }
}
fn px_cc_clique(id: HitId, q: Ponto) {
    let e = crate::central::ilha_estado();
    match id {
        HitId::CcWifi => crate::central::ilha_radio(0, e.radio[0] != 1),
        HitId::CcBt => crate::central::ilha_radio(1, e.radio[1] != 1),
        HitId::CcFoco => crate::central::ilha_foco(),
        HitId::CcEscuro => crate::central::ilha_escuro(),
        HitId::CcMudo => {
            // o alto-falante: zera e volta ao volume de antes
            static ANTES: Global<f32> = Global::new(0.5);
            let v = if e.volume > 0.005 && !e.mute {
                *ANTES.get() = e.volume;
                0.0
            } else {
                ANTES.get().max(0.1)
            };
            (px().cc_v[1], px().cc_at[1]) = (v, anim::now());
            crate::central::ilha_volume(v);
        }
        HitId::CcBrilho | HitId::CcVolume => px_cc_ponto(id, q),
        _ => {}
    }
    start_frames();
}
/// um módulo de vidro do Tahoe: claro e translúcido, com o brilho em cima e a borda fina mais clara no alto
unsafe fn vidro_mod(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: RectF, rad: f32, quente: f32) {
    br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.085 + 0.035 * quente.clamp(0.0, 1.0))));
    dc.FillRoundedRectangle(&comum::rr(r, rad, rad), br);
    if let Some(g) = degrade(dc, pt(0.0, r.top), pt(0.0, r.top + (r.bottom - r.top) * 0.6), &[(0.0, col(1.0, 1.0, 1.0, 0.10)), (1.0, col(1.0, 1.0, 1.0, 0.0))]) {
        dc.FillRoundedRectangle(&comum::rr(r, rad, rad), &g);
    }
    if let Some(g) = degrade(dc, pt(0.0, r.top), pt(0.0, r.bottom), &[(0.0, col(1.0, 1.0, 1.0, 0.34)), (0.5, col(1.0, 1.0, 1.0, 0.08)), (1.0, col(1.0, 1.0, 1.0, 0.16))]) {
        dc.DrawRoundedRectangle(&comum::rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), rad, rad), &g, 1.0, None);
    }
}
/// o botão redondo do Tahoe (38 pt): azul quando ligado, vidro quando não; o nome e o estado ao lado
unsafe fn cc_redondo(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, c: Ponto, id: HitId, simb: &str, liga: i32, cor_on: Cor) {
    let q = hq(id, 0);
    let k = if apertado(id, 0) { 0.86 } else { 1.0 + 0.08 * q };
    let on = mola(chave(id, 1000), if liga == 1 { 1.0 } else { 0.0 }).clamp(0.0, 1.0);
    let r = 19.0 * k;
    if on > 0.02 {
        mancha(dc, c, r * 1.7, r * 1.7, alfa(cor_on, 0.38 * on));
    }
    br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.16 * (1.0 - on))));
    dc.FillEllipse(&ell(c, r, r), br);
    br.SetColor(&tinta(&alfa(cor_on, on)));
    dc.FillEllipse(&ell(c, r, r), br);
    sym(dc, br, simb, around(c.x, c.y, 17.0 * k, 17.0 * k), if liga < 0 { GRAY2 } else { WHITE });
}
/// a faixa de Tela/Som do Tahoe (canto 18): o nome em cima e o trilho branco de ~4 pt (a bolinha só ao arrastar)
unsafe fn cc_faixa(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, tile: RectF, k: usize, titulo: &str, v: f32, simb: &str, ativo: bool) {
    let f = fonts();
    let id = if k == 0 { HitId::CcBrilho } else { HitId::CcVolume };
    let q = hq(id, 0);
    vidro_mod(dc, br, tile, 18.0, q);
    text(dc, br, titulo, &f.title, rf(tile.left + 16.0, tile.top + 10.0, tile.right - 60.0, tile.top + 28.0), WHITE);
    let cy = tile.top + 46.0;
    let ic = around(tile.left + 24.0, cy, 15.0, 15.0);
    sym(dc, br, simb, ic, if ativo { WHITE } else { GRAY2 });
    let b = rf(tile.left + 42.0, cy - 2.0, tile.right - 18.0, cy + 2.0);
    px().cc_barra[k] = xf_rect(b);
    let vv = mola_k(K_VOL + 10 + k as u64, v, 0.26, 0.8, 0.002, None).clamp(0.0, 1.0);
    let esp = 2.0 + 2.5 * q.clamp(0.0, 1.0);
    let b = rf(b.left, cy - esp, b.right, cy + esp);
    br.SetColor(&tinta(&col(1.0, 1.0, 1.0, if ativo { 0.22 } else { 0.08 })));
    dc.FillRoundedRectangle(&comum::rr(b, esp, esp), br);
    if ativo {
        let kx = b.left + (b.right - b.left) * vv;
        br.SetColor(&tinta(&WHITE));
        dc.FillRoundedRectangle(&comum::rr(rf(b.left, b.top, kx.max(b.left + 2.0 * esp), b.bottom), esp, esp), br);
        if s().press_hit == id || q > 0.5 {
            dc.FillEllipse(&ell(pt(kx, cy), 7.0, 7.0), br);
        }
        add_hit(id, rf(tile.left + 36.0, tile.top + 30.0, tile.right - 8.0, tile.bottom - 4.0), 0);
        if k == 1 {
            add_hit(HitId::CcMudo, around(ic.left + 7.5, cy, 24.0, 24.0), 0);
        }
    }
}
fn cc_oculto(chave_: &str) -> bool {
    shell::setting("ilha_cc_ocultos", "").split(',').any(|x| x.trim() == chave_)
}
const CC_MODS: [(&str, &str); 7] = [("wifi", "Wi-Fi"), ("bt", "Bluetooth"), ("foco", "Foco"), ("escuro", "Modo Escuro"), ("tela", "Tela"), ("som", "Som"), ("musica", "Tocando Agora")];
/// a Central de Controle no estilo do Tahoe / Golden Gate (MEDIDAS.md): módulos soltos de vidro numa grade de células
/// (64 pt e 12 entre elas no Mac, aqui esticadas na largura do painel): conectividade e Tocando Agora em cima, Foco e
/// Modo Escuro no meio, as faixas de Tela e Som embaixo
unsafe fn px_controle(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, ca: RectF) {
    let p = px();
    let f = fonts();
    if anim::now() - p.cc_lido > 2000.0 {
        p.cc_lido = anim::now();
        crate::central::ilha_atualiza(s().wnd.0 as isize, WM_IL_CC);
    }
    let e = crate::central::ilha_estado();
    let azul = hexcor(0x0a84ff, 1.0);
    let gap = 12.0;
    let cw = (ca.right - ca.left - 3.0 * gap) / 4.0;
    let rh = ((ca.bottom - ca.top - 3.0 * gap) / 4.0).min(74.0);
    let cel = |c: usize, r: usize, w: usize, h: usize| rf(ca.left + c as f32 * (cw + gap), ca.top + r as f32 * (rh + gap), ca.left + (c + w) as f32 * (cw + gap) - gap, ca.top + (r + h) as f32 * (rh + gap) - gap);
    // conectividade (2x2): Wi-Fi e Bluetooth com o nome e o estado
    let estado_radio = |v: i32, on_txt: String| match v {
        1 => on_txt,
        0 => tr("Desligado"),
        -2 => "…".into(),
        _ => tr("Indisponível"),
    };
    let con = cel(0, 0, 2, 2);
    let (vw, vb) = (!cc_oculto("wifi"), !cc_oculto("bt"));
    if vw || vb {
        vidro_mod(dc, br, con, 27.0, 0.0);
        let mut linhas: Vec<(HitId, &str, String, String, i32)> = Vec::new();
        if vw {
            let wifi_txt = if e.radio[0] == 1 && !e.ssid.is_empty() { e.ssid.clone() } else if e.radio[0] == 1 { tr("Não conectado") } else { estado_radio(e.radio[0], String::new()) };
            linhas.push((HitId::CcWifi, if e.radio[0] == 0 { "wifi.slash" } else { "wifi" }, "Wi-Fi".into(), wifi_txt, e.radio[0]));
        }
        if vb {
            linhas.push((HitId::CcBt, "dot.radiowaves.left.and.right", tr("Bluetooth"), estado_radio(e.radio[1], tr("Ligado")), e.radio[1]));
        }
        let lh = (con.bottom - con.top - 16.0) / linhas.len() as f32;
        for (i, (id, simb, nome, est, liga)) in linhas.iter().enumerate() {
            let y0 = con.top + 8.0 + i as f32 * lh;
            let r = rf(con.left + 6.0, y0, con.right - 6.0, y0 + lh);
            let cy = (r.top + r.bottom) / 2.0;
            cc_redondo(dc, br, pt(r.left + 30.0, cy), *id, simb, *liga, azul);
            text(dc, br, nome, &f.title, rf(r.left + 58.0, cy - 17.0, r.right - 8.0, cy + 1.0), WHITE);
            text(dc, br, est, &f.small, rf(r.left + 58.0, cy + 1.0, r.right - 8.0, cy + 16.0), GRAY);
            add_hit(*id, r, 0);
        }
    }
    // Tocando Agora (2x2, canto 28)
    let tp = cel(2, 0, 2, 2);
    if !cc_oculto("musica") {
        let st = s();
        vidro_mod(dc, br, tp, 28.0, hq(HitId::Painel, 7));
        add_hit(HitId::Painel, tp, 7);
        let capa = rf(tp.left + 16.0, tp.top + 16.0, tp.left + 70.0, tp.top + 70.0);
        draw_art(dc, br, capa, 12.0);
        if st.m.has {
            text(dc, br, &st.m.title.clone(), &f.title, rf(capa.right + 12.0, capa.top + 8.0, tp.right - 12.0, capa.top + 26.0), WHITE);
            text(dc, br, &st.m.artist.clone(), &f.small, rf(capa.right + 12.0, capa.top + 27.0, tp.right - 12.0, capa.top + 42.0), GRAY);
        } else {
            text(dc, br, &tr("Nada tocando"), &f.title, rf(capa.right + 12.0, capa.top + 16.0, tp.right - 12.0, capa.top + 34.0), GRAY);
        }
        let cy = (capa.bottom + tp.bottom) / 2.0 + 2.0;
        let cx = (tp.left + tp.right) / 2.0;
        for (id, dx, simb) in [(HitId::Prev, -52.0f32, "forward.fill"), (HitId::Play, 0.0, if st.m.playing { "pause.fill" } else { "play.fill" }), (HitId::Next, 52.0, "forward.fill")] {
            let q = hq(id, 0);
            let k = if apertado(id, 0) { 0.85 } else { 1.0 + 0.1 * q };
            let c = pt(cx + dx, cy);
            if q > 0.01 {
                br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.12 * q.min(1.0))));
                dc.FillEllipse(&ell(c, 18.0, 18.0), br);
            }
            let (w_, h_) = if id == HitId::Play { (16.0 * k, 18.0 * k) } else { (22.0 * k, 13.0 * k) };
            let cor = if st.m.has { WHITE } else { GRAY2 };
            if id == HitId::Prev {
                let mut old = Default::default();
                dc.GetTransform(&mut old);
                dc.SetTransform(&mat::mul(&mat::scale(-1.0, 1.0, c.x, c.y), &old));
                sym(dc, br, simb, around(c.x, c.y, w_, h_), cor);
                dc.SetTransform(&old);
            } else {
                sym(dc, br, simb, around(c.x, c.y, w_, h_), cor);
            }
            if st.m.has {
                add_hit(id, around(c.x, c.y, 36.0, 36.0), 0);
            }
        }
    }
    // Foco (cápsula larga) e Modo Escuro (quadrado)
    let fo = cel(0, 2, 2, 1);
    if !cc_oculto("foco") {
        let q = hq(HitId::CcFoco, 0);
        vidro_mod(dc, br, fo, 27.0, q);
        let cy = (fo.top + fo.bottom) / 2.0;
        cc_redondo(dc, br, pt(fo.left + 34.0, cy), HitId::CcFoco, "moon.fill", e.focus as i32, hexcor(0x5e5ce6, 1.0));
        text(dc, br, &tr("Foco"), &f.title, rf(fo.left + 62.0, cy - 17.0, fo.right - 10.0, cy + 1.0), WHITE);
        text(dc, br, &tr(if e.focus { "Ligado" } else { "Desligado" }), &f.small, rf(fo.left + 62.0, cy + 1.0, fo.right - 10.0, cy + 16.0), GRAY);
        add_hit(HitId::CcFoco, fo, 0);
    }
    let de = cel(2, 2, 1, 1);
    if !cc_oculto("escuro") {
        let q = hq(HitId::CcEscuro, 0);
        vidro_mod(dc, br, de, 27.0, q);
        cc_redondo(dc, br, pt((de.left + de.right) / 2.0, de.top + (de.bottom - de.top) * 0.42), HitId::CcEscuro, "circle.lefthalf.filled", e.escuro as i32, hexcor(0x8e8e9a, 1.0));
        text(dc, br, &tr("Modo Escuro"), &f.small_c, rf(de.left + 4.0, de.bottom - 20.0, de.right - 4.0, de.bottom - 5.0), WHITE);
        add_hit(HitId::CcEscuro, de, 0);
    }
    // o atalho para os Ajustes da Ilha
    let aj = cel(3, 2, 1, 1);
    let q = hq(HitId::Gear, 1);
    vidro_mod(dc, br, aj, 27.0, q);
    let k = 1.0 + 0.12 * q;
    sym(dc, br, "gearshape.fill", around((aj.left + aj.right) / 2.0, aj.top + (aj.bottom - aj.top) * 0.42, 22.0 * k, 22.0 * k), WHITE);
    text(dc, br, &tr("Ajustes da Ilha"), &f.small_c, rf(aj.left + 4.0, aj.bottom - 20.0, aj.right - 4.0, aj.bottom - 5.0), WHITE);
    add_hit(HitId::Gear, aj, 1);
    // Tela e Som
    if !cc_oculto("tela") {
        let t1 = cel(0, 3, 2, 1);
        let tem = e.bright >= 0.0;
        cc_faixa(dc, br, t1, 0, &tr("Tela"), px_cc_valor(0, e.bright.max(0.0)), "sun.max.fill", tem);
        if !tem {
            text(dc, br, &tr("Indisponível"), &f.small_r, rf(t1.left, t1.top + 10.0, t1.right - 16.0, t1.top + 28.0), GRAY);
        }
    }
    if !cc_oculto("som") {
        let t2 = cel(2, 3, 2, 1);
        let vol = px_cc_valor(1, if e.mute { 0.0 } else { e.volume });
        let sv = if vol < 0.01 { "speaker.slash.fill" } else if vol < 0.34 { "speaker.wave.1.fill" } else if vol < 0.67 { "speaker.wave.2.fill" } else { "speaker.wave.3.fill" };
        cc_faixa(dc, br, t2, 1, &tr("Som"), vol, sv, true);
        text(dc, br, &format!("{}%", (vol * 100.0).round()), &f.small_r, rf(t2.left, t2.top + 10.0, t2.right - 16.0, t2.top + 28.0), GRAY);
    }
}

// ---- os Ajustes da Ilha (a engrenagem do painel): sons, fundo animado, as páginas do trilho e os módulos dos Controles
const SUB_AJUSTES: usize = 9;
fn px_fundo_animado() -> bool {
    shell::setting("ilha_fundo_animado", "1") != "0"
}
/// a página i do trilho está escondida (o Início, a Música e os Ajustes nunca)
fn px_pagina_oculta(i: usize) -> bool {
    let (nome, _, tab, sub) = SECOES[i];
    if tab == TAB_HOME || (tab == TAB_IA && matches!(sub, SUB_INICIO | SUB_AJUSTES)) {
        return false;
    }
    shell::setting("ilha_ocultas", "").split('|').any(|x| x == nome)
}
fn lista_alterna(chave_: &str, sep: char, item: &str) {
    let mut v: Vec<String> = shell::setting(chave_, "").split(sep).filter(|x| !x.is_empty()).map(|x| x.to_string()).collect();
    if let Some(i) = v.iter().position(|x| x == item) {
        v.remove(i);
    } else {
        v.push(item.to_string());
    }
    shell::set_setting(chave_, &v.join(&sep.to_string()));
}
/// (nome, ajuste, símbolo, padrão)
const AJ_TOGGLES: [(&str, &str, &str, &str); 3] = [("Sons da Ilha", "ilha_sons", "speaker.wave.2.fill", "1"), ("Fundo animado", "ilha_fundo_animado", "sparkles", "1"), ("Fundo de vidro", "ilha_vidro", "rectangle.on.rectangle", "0")];
fn px_aj_clique(id: HitId, arg: i32) {
    if s().foto.is_some() {
        return;
    }
    match id {
        HitId::AjToggle => {
            if let Some((_, k, _, d)) = AJ_TOGGLES.get(arg.max(0) as usize) {
                let on = shell::setting(k, d) == "1";
                shell::set_setting(k, if on { "0" } else { "1" });
                if *k == "ilha_vidro" {
                    reload(); // o vidro liga/desliga na hora
                }
            }
        }
        HitId::AjPagina => {
            if let Some(s_) = SECOES.get(arg.max(0) as usize) {
                lista_alterna("ilha_ocultas", '|', s_.0);
            }
        }
        HitId::AjCc => {
            if let Some((k, _)) = CC_MODS.get(arg.max(0) as usize) {
                lista_alterna("ilha_cc_ocultos", ',', k);
            }
        }
        _ => {}
    }
    update_timers();
    start_frames();
}
/// o interruptor do iOS: verde ligado, a bolinha anda com mola
unsafe fn interruptor(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: RectF, on: bool, k: u64) {
    let v = mola(k, if on { 1.0 } else { 0.0 });
    let verde = hexcor(0x34c759, 1.0);
    let rad = (r.bottom - r.top) / 2.0;
    br.SetColor(&tinta(&col(1.0 + (verde.r - 1.0) * v.clamp(0.0, 1.0), 1.0 + (verde.g - 1.0) * v.clamp(0.0, 1.0), 1.0 + (verde.b - 1.0) * v.clamp(0.0, 1.0), 0.2 + 0.8 * v.clamp(0.0, 1.0))));
    dc.FillRoundedRectangle(&comum::rr(r, rad, rad), br);
    let x = r.left + rad + (r.right - r.left - 2.0 * rad) * v;
    br.SetColor(&tinta(&WHITE));
    dc.FillEllipse(&ell(pt(x, (r.top + r.bottom) / 2.0), rad - 2.0, rad - 2.0), br);
}
/// uma ficha que liga/desliga (as páginas e os módulos): o símbolo e o nome, acesa quando ligada
unsafe fn ficha(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: RectF, simb: &str, nome: &str, on: bool, id: HitId, arg: i32, cor: Cor) {
    let f = fonts();
    let q = hq(id, arg);
    let k = if apertado(id, arg) { 0.95 } else { 1.0 + 0.03 * q };
    let mut old = Default::default();
    dc.GetTransform(&mut old);
    dc.SetTransform(&mat::mul(&mat::scale(k, k, (r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), &old));
    let rad = (r.bottom - r.top) / 2.0;
    let vf = visual_ilha();
    br.SetColor(&tinta(&match (vf, on) {
        (1, true) => alfa(cor, 0.22 + 0.08 * q),
        (2, _) => col(1.0, 1.0, 1.0, 0.02 + 0.03 * q),
        (3, true) => alfa(acc(), 0.8 + 0.1 * q),
        (3, false) => alfa(NAVY, 0.10 + 0.05 * q),
        (_, true) => col(1.0, 1.0, 1.0, 0.16 + 0.05 * q),
        _ => col(1.0, 1.0, 1.0, 0.05 + 0.04 * q),
    }));
    dc.FillRoundedRectangle(&comum::rr(r, rad, rad), br);
    br.SetColor(&tinta(&match (vf, on) {
        (1, true) => alfa(cor, 0.55),
        (1, false) => col(1.0, 1.0, 1.0, 0.10),
        (2, true) => col(1.0, 1.0, 1.0, 0.75),
        (2, false) => col(1.0, 1.0, 1.0, 0.14),
        _ => col(0.0, 0.0, 0.0, 0.0),
    }));
    dc.DrawRoundedRectangle(&comum::rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), rad, rad), br, 0.9, None);
    sym(dc, br, simb, around(r.left + 16.0, (r.top + r.bottom) / 2.0, 13.0, 13.0), if on && vf == 1 { clarear(cor, 0.3) } else if on { WHITE } else { GRAY2 });
    text(dc, br, nome, &f.sub, rf(r.left + 30.0, r.top, r.right - 6.0, r.bottom), if on { WHITE } else { GRAY });
    dc.SetTransform(&old);
    add_hit(id, r, arg);
}
unsafe fn px_ajustes(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, ca: RectF) {
    // (02/12/2026) a página rola: o bloco "Entender a fala" entrou embaixo
    let vista = ca.bottom - ca.top;
    let rol = AJ_ROL.get();
    rol.0 = rol.0.clamp(0.0, rol.1);
    let off = mola_px(K_VOL + 77, rol.0);
    dc.PushAxisAlignedClip(&rf(ca.left - 4.0, ca.top, ca.right + 4.0, ca.bottom), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    *HIT_CLIP.get() = Some(ca);
    let topo = ca.top - off;
    px_ajustes_corpo(dc, br, rf(ca.left, topo, ca.right, ca.bottom - off), topo);
    *HIT_CLIP.get() = None;
    dc.PopAxisAlignedClip();
    let total = AJ_ROL.get().2;
    let max = (total - vista).max(0.0);
    AJ_ROL.get().1 = max;
    if max > 0.5 {
        let th = (vista * vista / (vista + max)).max(18.0);
        let ty = ca.top + (vista - th) * (off / max).clamp(0.0, 1.0);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.22)));
        dc.FillRoundedRectangle(&comum::rr(rf(ca.right + 1.0, ty, ca.right + 4.0, ty + th), 1.5, 1.5), br);
    }
}
/// (alvo da rolagem, máximo, altura do conteúdo)
static AJ_ROL: Global<(f32, f32, f32)> = Global::new((0.0, 0.0, 0.0));
unsafe fn px_ajustes_corpo(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, ca: RectF, topo: f32) {
    let f = fonts();
    let mut y = ca.top;
    sym(dc, br, "gearshape.fill", around(ca.left + 8.0, y + 11.0, 15.0, 15.0), acc());
    text(dc, br, &tr("Ajustes da Ilha"), &f.val, rf(ca.left + 24.0, y - 1.0, ca.right - 200.0, y + 23.0), WHITE);
    let mais = tr("Abrir Ajustes");
    let mw = largura_texto(&mais, &f.small) + 26.0;
    let mr = rf(ca.right - mw, y, ca.right, y + 22.0);
    chip(dc, br, mr, 11.0, hq(HitId::AjMais, 0));
    text(dc, br, &mais, &f.small_c, mr, WHITE);
    add_hit(HitId::AjMais, mr, 0);
    y += 34.0;
    // os interruptores
    let gw = (ca.right - ca.left - 10.0) / 2.0;
    let gw3 = (ca.right - ca.left - 20.0) / 3.0;
    for (i, (nome, k, simb, d)) in AJ_TOGGLES.iter().enumerate() {
        let r = rf(ca.left + i as f32 * (gw3 + 10.0), y, ca.left + i as f32 * (gw3 + 10.0) + gw3, y + 44.0);
        let q = hq(HitId::AjToggle, i as i32);
        cartao(dc, br, r, 14.0, q > 0.5);
        quadradinho(dc, br, rf(r.left + 10.0, r.top + 11.0, r.left + 32.0, r.top + 33.0), [(0xff7ab8, 0xe0438f), (0x5aa9ff, 0x2f6bff), (0x8e8e9a, 0x5b5b66)][i.min(2)], simb);
        text(dc, br, &tr(nome), &f.title, rf(r.left + 42.0, r.top, r.right - 56.0, r.bottom), WHITE);
        interruptor(dc, br, rf(r.right - 50.0, r.top + 12.0, r.right - 12.0, r.top + 32.0), shell::setting(k, d) == "1", chave(HitId::AjToggle, 100 + i as i32));
        add_hit(HitId::AjToggle, r, i as i32);
    }
    y += 54.0;
    // os volumes: a voz do assistente e os sons da Ilha (0 = sem som)
    for (k, (nome, chave_, def, simb)) in [("Volume da voz", "ilha_ia_volume", 100.0f32, "waveform"), ("Volume dos sons", "ilha_sons_volume", 80.0, "speaker.wave.2.fill")].iter().enumerate() {
        let r = rf(ca.left + k as f32 * (gw + 10.0), y, ca.left + k as f32 * (gw + 10.0) + gw, y + 52.0);
        let q = hq(HitId::AjSlider, k as i32);
        cartao(dc, br, r, 14.0, q > 0.5);
        let v = shell::setting(chave_, &def.to_string()).parse::<f32>().unwrap_or(*def).clamp(0.0, 100.0) / 100.0;
        text(dc, br, &tr(nome), &f.title, rf(r.left + 12.0, r.top + 6.0, r.right - 60.0, r.top + 24.0), WHITE);
        text(dc, br, &if v <= 0.001 { tr("Desligado") } else { format!("{}%", (v * 100.0).round()) }, &f.small_r, rf(r.right - 90.0, r.top + 6.0, r.right - 12.0, r.top + 24.0), GRAY);
        let cy = r.top + 37.0;
        sym(dc, br, if v <= 0.001 { "speaker.slash.fill" } else { simb }, around(r.left + 20.0, cy, 13.0, 13.0), if v <= 0.001 { GRAY2 } else { WHITE });
        let b = rf(r.left + 36.0, cy - 2.0, r.right - 16.0, cy + 2.0);
        px().aj_barra[k] = xf_rect(b);
        let vv = mola_k(K_VOL + 20 + k as u64, v, 0.26, 0.8, 0.002, None).clamp(0.0, 1.0);
        let esp = 2.0 + 2.0 * q.clamp(0.0, 1.0);
        let b = rf(b.left, cy - esp, b.right, cy + esp);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.2)));
        dc.FillRoundedRectangle(&comum::rr(b, esp, esp), br);
        let kx = b.left + (b.right - b.left) * vv;
        br.SetColor(&tinta(&WHITE));
        dc.FillRoundedRectangle(&comum::rr(rf(b.left, b.top, kx.max(b.left + 2.0 * esp), b.bottom), esp, esp), br);
        dc.FillEllipse(&ell(pt(kx, cy), 5.0 + 2.0 * q.clamp(0.0, 1.0), 5.0 + 2.0 * q.clamp(0.0, 1.0)), br);
        add_hit(HitId::AjSlider, rf(r.left + 28.0, r.top + 26.0, r.right - 8.0, r.bottom), k as i32);
    }
    y += 62.0;
    // as páginas do trilho
    text(dc, br, &tr("Páginas"), &f.small, rf(ca.left + 2.0, y, ca.right, y + 14.0), GRAY);
    y += 20.0;
    let (fh, fg) = (28.0, 6.0);
    let mut x = ca.left;
    for i in 0..SECOES.len() {
        let (nome, simb, tab, sub) = SECOES[i];
        if tab == TAB_HOME || (tab == TAB_IA && matches!(sub, SUB_INICIO | SUB_AJUSTES)) {
            continue;
        }
        let w = largura_texto(&tr(nome), &f.sub) + 42.0;
        if x + w > ca.right {
            x = ca.left;
            y += fh + fg;
        }
        ficha(dc, br, rf(x, y, x + w, y + fh), simb, &tr(nome), !px_pagina_oculta(i), HitId::AjPagina, i as i32, hexcor(SECAO_COR[i].0, 1.0));
        x += w + fg;
    }
    y += fh + 16.0;
    // os módulos dos Controles
    text(dc, br, &tr("Controles"), &f.small, rf(ca.left + 2.0, y, ca.right, y + 14.0), GRAY);
    y += 20.0;
    x = ca.left;
    const SIMB: [&str; 7] = ["wifi", "dot.radiowaves.left.and.right", "moon.fill", "circle.lefthalf.filled", "sun.max.fill", "speaker.wave.2.fill", "music.note"];
    for (i, (k, nome)) in CC_MODS.iter().enumerate() {
        let nm = if *nome == "Wi-Fi" { nome.to_string() } else { tr(nome) };
        let w = largura_texto(&nm, &f.sub) + 42.0;
        if x + w > ca.right {
            x = ca.left;
            y += fh + fg;
        }
        ficha(dc, br, rf(x, y, x + w, y + fh), SIMB[i], &nm, !cc_oculto(k), HitId::AjCc, i as i32, hexcor(0x0a84ff, 1.0));
        x += w + fg;
    }
    y += fh + 16.0;
    y = aj_ouvir(dc, br, ca, y);
    AJ_ROL.get().2 = y - topo + 8.0;
}
include!("ilha_aj_ouvir.rs");

// ---- a voz do Gemini sem cota: aviso curto (01/12/2026: "a voz do Jarvis não fixa"; era o limite do plano grátis)
pub fn voz_reserva(motivo: &str) {
    let p = px();
    let agora = anim::now();
    log!("ilha: aviso de voz reserva ({motivo})");
    let primeira = agora - p.voz_aviso_at > 10.0 * 60000.0;
    p.voz_aviso_at = agora;
    p.voz_aviso_txt.clear();
    let st = s();
    if primeira && !(ia().grande && st.mode == Mode::Open) && st.on {
        show_peek(Peek { title: tr("Voz do Gemini sem cota agora"), sub: tr("Esta resposta fica só em texto; o Gemini tenta de novo na próxima."), glyph: 0xE767, color: ORANGE, ..Default::default() }, 4500);
    } else if !st.running {
        start_frames();
    }
}
/// a voz escolhida não falou (02/12/2026): "Fish Audio não falou · sem crédito na conta · Esta resposta fica só em texto."
pub fn voz_aviso(nome: &str, motivo: &str) {
    let p = px();
    let agora = anim::now();
    log!("ilha: aviso de voz ({nome}: {motivo})");
    let primeira = agora - p.voz_aviso_at > 10.0 * 60000.0;
    p.voz_aviso_at = agora;
    let titulo = format!("{nome} {}", tr("não falou"));
    let sub = if motivo.is_empty() { tr("Esta resposta fica só em texto.") } else { format!("{motivo} · {}", tr("Esta resposta fica só em texto.")) };
    p.voz_aviso_txt = format!("{titulo} · {sub}");
    let st = s();
    if primeira && !(ia().grande && st.mode == Mode::Open) && st.on {
        show_peek(Peek { title: titulo, sub, glyph: 0xE767, color: ORANGE, ..Default::default() }, 4500);
    } else if !st.running {
        start_frames();
    }
}
/// a transcrição caiu para a reserva (02/12/2026): "Fala entendida pelo Groq · Whisper (no PC): o modelo não está baixado"
pub fn ouvir_aviso(de: &str, para: &str, motivo: &str) {
    let p = px();
    let agora = anim::now();
    log!("ilha: aviso de transcrição reserva ({de} -> {para}: {motivo})");
    let primeira = agora - p.voz_aviso_at > 10.0 * 60000.0;
    p.voz_aviso_at = agora;
    let titulo = format!("{} {para}", tr("Fala entendida pelo"));
    let sub = format!("{de}: {motivo}");
    p.voz_aviso_txt = format!("{titulo} · {sub}");
    let st = s();
    if primeira && !(ia().grande && st.mode == Mode::Open) && st.on {
        show_peek(Peek { title: titulo, sub, glyph: 0xE720, color: ORANGE, ..Default::default() }, 4000);
    } else if !st.running {
        start_frames();
    }
}
/// a etiqueta do aviso no painel (8 s)
unsafe fn voz_aviso_etiqueta(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, x: f32, y: f32, larg: f32) {
    let d = anim::now() - px().voz_aviso_at;
    if !(0.0..8000.0).contains(&d) {
        return;
    }
    let f = fonts();
    let a = (d / 300.0).min((8000.0 - d) / 400.0).clamp(0.0, 1.0) as f32;
    let t = if px().voz_aviso_txt.is_empty() { format!("{} · {}", tr("Voz do Gemini sem cota agora"), tr("Esta resposta fica só em texto; o Gemini tenta de novo na próxima.")) } else { px().voz_aviso_txt.clone() };
    let w = (largura_texto(&t, &f.small) + 34.0).min(larg);
    let r = rf(x, y, x + w, y + 20.0);
    br.SetColor(&tinta(&col(1.0, 0.62, 0.04, 0.18 * a)));
    dc.FillRoundedRectangle(&comum::rr(r, 10.0, 10.0), br);
    sym(dc, br, "info.circle.fill", around(r.left + 13.0, y + 10.0, 11.0, 11.0), alfa(ORANGE, a));
    text(dc, br, &t, &f.small, rf(r.left + 24.0, r.top, r.right - 8.0, r.bottom), alfa(WHITE, a));
}

// ---- a conversa do painel guardada em disco (pedido de 01/12/2026: "deixar as mensagens salvas no chat"): as últimas
// 60 trocas em %APPDATA%\Shell\ilha-conversa.txt ("U\t..." e "R\t..." por linha, com \n e \t escapados). O contexto que
// vai para a IA continua sendo só as trocas dos últimos 5 minutos (a.hist)
struct Conv {
    id: u64,
    titulo: String,
    quando: u64,
    msgs: Vec<(String, String)>,
}
/// as conversas (a escolhida é a do índice) em %APPDATA%\Shell\ilha-conversas.txt: "C\t<id>\t<quando>\t<título>" e as
/// trocas dela ("U\t..." / "R\t..."); a ilha-conversa.txt de antes vira a primeira conversa
static CONVS: Global<Option<(Vec<Conv>, usize)>> = Global::new(None);
fn agora_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
fn convs_arq() -> String {
    menubar::known_folder(&FOLDERID_RoamingAppData) + "\\Shell\\ilha-conversas.txt"
}
fn convs() -> &'static mut (Vec<Conv>, usize) {
    CONVS.get().get_or_insert_with(|| {
        let mut v: Vec<Conv> = Vec::new();
        if s().foto.is_none() {
            let txt = std::fs::read_to_string(convs_arq()).unwrap_or_default();
            let mut u: Option<String> = None;
            for l in txt.lines() {
                if let Some(x) = l.strip_prefix("C\t") {
                    let p: Vec<&str> = x.splitn(3, '\t').collect();
                    v.push(Conv { id: p.first().and_then(|y| y.parse().ok()).unwrap_or(0), quando: p.get(1).and_then(|y| y.parse().ok()).unwrap_or(0), titulo: desesc(p.get(2).unwrap_or(&"")), msgs: Vec::new() });
                } else if let Some(x) = l.strip_prefix("U\t") {
                    u = Some(desesc(x));
                } else if let (Some(x), Some(q), Some(c)) = (l.strip_prefix("R\t"), u.take(), v.last_mut()) {
                    c.msgs.push((q, desesc(x)));
                }
            }
            if v.is_empty() {
                // a conversa única de antes
                let mut msgs = Vec::new();
                let mut u: Option<String> = None;
                for l in std::fs::read_to_string(conversa_arq()).unwrap_or_default().lines() {
                    if let Some(x) = l.strip_prefix("U\t") {
                        u = Some(desesc(x));
                    } else if let (Some(x), Some(q)) = (l.strip_prefix("R\t"), u.take()) {
                        msgs.push((q, desesc(x)));
                    }
                }
                if !msgs.is_empty() {
                    let titulo: String = msgs[0].0.chars().take(48).collect();
                    v.push(Conv { id: 1, titulo, quando: agora_s(), msgs });
                }
            }
        }
        if v.is_empty() {
            v.push(Conv { id: agora_s(), titulo: String::new(), quando: agora_s(), msgs: Vec::new() });
        }
        // abre na mais recente
        let cur = (0..v.len()).max_by_key(|&i| v[i].quando).unwrap_or(0);
        (v, cur)
    })
}
fn conversa() -> &'static mut Vec<(String, String)> {
    let c = convs();
    let i = c.1.min(c.0.len() - 1);
    &mut c.0[i].msgs
}
pub(crate) fn antigravity_conversation_id() -> String {
    let (v, i) = convs();
    v.get(*i).map(|c| c.id.to_string()).unwrap_or_else(|| "default".into())
}
fn conversa_arq() -> String {
    menubar::known_folder(&FOLDERID_RoamingAppData) + "\\Shell\\ilha-conversa.txt"
}
fn esc(t: &str) -> String {
    t.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "").replace('\t', "\\t")
}
fn desesc(t: &str) -> String {
    let mut o = String::new();
    let mut it = t.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => o.push('\n'),
                Some('t') => o.push('\t'),
                Some(x) => o.push(x),
                None => {}
            }
        } else {
            o.push(c);
        }
    }
    o
}
fn conversa_grava() {
    if s().foto.is_none() {
        let (v, _) = convs();
        let mut t = String::new();
        for c in v.iter().filter(|c| !c.msgs.is_empty()) {
            t += &format!("C\t{}\t{}\t{}\n", c.id, c.quando, esc(&c.titulo));
            for (u, r) in &c.msgs {
                t += &format!("U\t{}\nR\t{}\n", esc(u), esc(r));
            }
        }
        let _ = std::fs::write(convs_arq(), t);
    }
}
/// uma troca nova (a pergunta e a resposta bruta, com as linhas @ que a tela esconde)
fn conversa_poe(u: &str, r: &str) {
    let c = conversa();
    c.push((u.to_string(), r.to_string()));
    while c.len() > 60 {
        c.remove(0);
    }
    let (v, i) = convs();
    let cv = &mut v[*i];
    cv.quando = agora_s();
    if cv.titulo.is_empty() {
        let t = u.split_whitespace().collect::<Vec<_>>().join(" ");
        cv.titulo = if t.chars().count() > 48 { format!("{}…", t.chars().take(47).collect::<String>()) } else { t };
    }
    // no máximo 50 conversas: as mais velhas saem
    while v.len() > 50 {
        let velha = (0..v.len()).filter(|&k| k != *i).min_by_key(|&k| v[k].quando).unwrap_or(0);
        v.remove(velha);
        if velha < *i {
            *i -= 1;
        }
    }
    conversa_grava();
}
/// uma conversa nova (como o "Nova conversa" do Claude e do ChatGPT): a IA esquece o contexto
fn conversa_nova() {
    let (v, i) = convs();
    if v[*i].msgs.is_empty() {
        return;
    }
    if let Some(k) = v.iter().position(|c| c.msgs.is_empty()) {
        v.remove(k);
        if k < *i {
            *i -= 1;
        }
    }
    v.push(Conv { id: agora_s().max(v.iter().map(|c| c.id + 1).max().unwrap_or(0)), titulo: String::new(), quando: agora_s(), msgs: Vec::new() });
    *i = v.len() - 1;
    ia().hist.clear();
    let p = px();
    (p.chat_n, p.rev_i, p.chat_alvo, p.chat_seguir) = (Some(0), usize::MAX, 0.0, true);
}
/// abre uma conversa da lista: as últimas trocas viram o contexto da IA (continua de onde parou)
fn conversa_abre(k: usize) {
    let (v, i) = convs();
    if k >= v.len() {
        return;
    }
    if v[*i].msgs.is_empty() && *i != k {
        v.remove(*i);
        let k = if *i < k { k - 1 } else { k };
        *i = k;
    } else {
        *i = k;
    }
    let a = ia();
    a.hist = v[*i].msgs.iter().rev().take(6).rev().cloned().collect();
    a.hist_at = unsafe { GetTickCount64() };
    let p = px();
    (p.chat_n, p.rev_i, p.chat_seguir) = (Some(v[*i].msgs.len()), usize::MAX, true);
}
fn conversa_apaga(k: usize) {
    let (v, i) = convs();
    if k >= v.len() {
        return;
    }
    v.remove(k);
    if v.is_empty() {
        v.push(Conv { id: agora_s(), titulo: String::new(), quando: agora_s(), msgs: Vec::new() });
    }
    if k == *i {
        *i = (0..v.len()).max_by_key(|&j| v[j].quando).unwrap_or(0);
        ia().hist.clear();
        let p = px();
        (p.chat_n, p.rev_i) = (Some(v[*i].msgs.len()), usize::MAX);
    } else if k < *i {
        *i -= 1;
    }
    conversa_grava();
}
/// a data curta da conversa: "hoje 14:32", "ontem", ou "dd/mm"
fn quando_txt(t: u64) -> String {
    let d = agora_s().saturating_sub(t);
    let hoje = unsafe { GetLocalTime() };
    let seg_hoje = hoje.wHour as u64 * 3600 + hoje.wMinute as u64 * 60 + hoje.wSecond as u64;
    if d <= seg_hoje {
        let h = (seg_hoje - d) / 60;
        format!("{} {:02}:{:02}", tr("hoje"), h / 60, h % 60)
    } else if d <= seg_hoje + 86400 {
        tr("ontem")
    } else {
        format!("{} {}", d / 86400, tr("dias"))
    }
}
/// a coluna das conversas, à esquerda da Conversa
unsafe fn px_lista_conversas(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: RectF) {
    let f = fonts();
    let (v, cur) = convs();
    let cur = *cur;
    // "Nova conversa"
    let nr = rf(r.left, r.top, r.right, r.top + 30.0);
    let q = hq(HitId::ConvNova, 0);
    let k = if apertado(HitId::ConvNova, 0) { 0.96 } else { 1.0 };
    let mut old = Default::default();
    dc.GetTransform(&mut old);
    dc.SetTransform(&mat::mul(&mat::scale(k, k, (nr.left + nr.right) / 2.0, (nr.top + nr.bottom) / 2.0), &old));
    br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.075 + 0.05 * q.min(1.0))));
    dc.FillRoundedRectangle(&comum::rr(nr, 10.0, 10.0), br);
    sym(dc, br, "square.and.pencil", around(nr.left + 16.0, (nr.top + nr.bottom) / 2.0, 13.0, 13.0), acc());
    text(dc, br, &tr("Nova conversa"), &f.title, rf(nr.left + 30.0, nr.top, nr.right - 6.0, nr.bottom), WHITE);
    dc.SetTransform(&old);
    add_hit(HitId::ConvNova, nr, 0);
    // "Conversa por voz": a ligação
    let lr = rf(r.left, nr.bottom + 6.0, r.right, nr.bottom + 36.0);
    let ql = hq(HitId::LigaIni, 0);
    let kl = if apertado(HitId::LigaIni, 0) { 0.96 } else { 1.0 };
    dc.SetTransform(&mat::mul(&mat::scale(kl, kl, (lr.left + lr.right) / 2.0, (lr.top + lr.bottom) / 2.0), &old));
    br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.075 + 0.05 * ql.min(1.0))));
    dc.FillRoundedRectangle(&comum::rr(lr, 10.0, 10.0), br);
    sym(dc, br, "waveform", around(lr.left + 16.0, (lr.top + lr.bottom) / 2.0, 14.0, 13.0), acc());
    text(dc, br, &tr("Conversa por voz"), &f.title, rf(lr.left + 30.0, lr.top, lr.right - 6.0, lr.bottom), WHITE);
    dc.SetTransform(&old);
    add_hit(HitId::LigaIni, lr, 0);
    let nr = lr;
    text(dc, br, &tr("Conversas"), &f.small, rf(r.left + 4.0, nr.bottom + 8.0, r.right, nr.bottom + 22.0), GRAY);
    // as conversas, as mais novas em cima (rola com a roda)
    let lista = rf(r.left, nr.bottom + 26.0, r.right, r.bottom);
    let mut ordem: Vec<usize> = (0..v.len()).filter(|&i| !v[i].msgs.is_empty() || i == cur).collect();
    ordem.sort_by_key(|&i| std::cmp::Reverse(v[i].quando));
    let rh = 40.0;
    let total = ordem.len() as f32 * rh;
    let max = (total - (lista.bottom - lista.top)).max(0.0);
    let p = px();
    p.conv_max = max;
    p.conv_alvo = p.conv_alvo.clamp(0.0, max);
    let off = mola_px(K_CONV, p.conv_alvo);
    dc.PushAxisAlignedClip(&lista, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    for (j, &i) in ordem.iter().enumerate() {
        let y = lista.top + j as f32 * rh - off;
        if y + rh < lista.top || y > lista.bottom {
            continue;
        }
        let rw = rf(r.left, y, r.right, y + rh - 3.0);
        let q = hq(HitId::ConvItem, i as i32);
        let on = i == cur;
        if on || q > 0.01 {
            br.SetColor(&tinta(&col(1.0, 1.0, 1.0, if on { 0.10 } else { 0.06 * q.min(1.0) })));
            dc.FillRoundedRectangle(&comum::rr(rw, 9.0, 9.0), br);
        }
        let titulo = if v[i].titulo.is_empty() { tr("Nova conversa") } else { v[i].titulo.clone() };
        let dir = if q > 0.3 || on { 26.0 } else { 6.0 };
        text(dc, br, &titulo, &f.sub, rf(rw.left + 10.0, rw.top + 3.0, rw.right - dir, rw.top + 20.0), if on { WHITE } else { col(0.86, 0.86, 0.9, 1.0) });
        text(dc, br, &quando_txt(v[i].quando), &f.small, rf(rw.left + 10.0, rw.top + 19.0, rw.right - dir, rw.bottom - 2.0), GRAY);
        add_hit(HitId::ConvItem, rw, i as i32);
        if (q > 0.3 || on) && !v[i].msgs.is_empty() {
            let lx = around(rw.right - 14.0, (rw.top + rw.bottom) / 2.0, 20.0, 20.0);
            let qa = hq(HitId::ConvApaga, i as i32);
            if qa > 0.01 {
                br.SetColor(&tinta(&col(1.0, 0.3, 0.3, 0.22 * qa.min(1.0))));
                dc.FillEllipse(&ell(pt((lx.left + lx.right) / 2.0, (lx.top + lx.bottom) / 2.0), 10.0, 10.0), br);
            }
            sym(dc, br, "trash", around((lx.left + lx.right) / 2.0, (lx.top + lx.bottom) / 2.0, 11.0, 12.0), if qa > 0.3 { RED } else { GRAY });
            add_hit(HitId::ConvApaga, lx, i as i32);
        }
    }
    dc.PopAxisAlignedClip();
}
const K_CONV: u64 = 0xA100_0000_0000_0030;
fn conversa_limpa() {
    conversa().clear();
    px().chat_n = Some(0);
    conversa_grava();
}
/// arrastar/clicar nas barras de volume dos Ajustes da Ilha (0 voz, 1 sons)
fn px_aj_ponto(k: i32, q: Ponto) {
    let k = k.clamp(0, 1) as usize;
    let b = px().aj_barra[k];
    if b.right - b.left < 1.0 || s().foto.is_some() {
        return;
    }
    let v = (((q.x - b.left) / (b.right - b.left)).clamp(0.0, 1.0) * 100.0).round() as i32;
    let chave_ = if k == 0 { "ilha_ia_volume" } else { "ilha_sons_volume" };
    if shell::setting(chave_, "") != v.to_string() {
        shell::set_setting(chave_, &v.to_string());
    }
}

// ---- a conversa por voz em tempo real, como uma ligação (pedido de 01/12/2026): ouve, responde falando e volta a ouvir
// sozinha; mudo, encerrar e tocar no mascote para interromper. O painel não fecha enquanto a ligação está aberta
const TM_LIGA: usize = 141;
fn px_liga_comeca() {
    let a = ia();
    if !a.on {
        return;
    }
    escrita_fim();
    let p = px();
    (p.liga, p.liga_at, p.liga_mudo, p.liga_erros) = (true, anim::now(), false, 0);
    log!("ilha: ligação começou");
    px_toca("Hero");
    px_liga_ouvir();
}
/// volta a ouvir (sem o "tink"), se a ligação continua e não está no mudo
fn px_liga_ouvir() {
    let p = px();
    if !p.liga || p.liga_mudo {
        return;
    }
    let a = ia();
    a.fase = IaFase::Nada;
    a.no_painel = true;
    ia_comeca();
}
fn px_liga_proxima(ms: u32) {
    unsafe {
        SetTimer(s().wnd, TM_LIGA, ms, None);
    }
}
fn px_liga_erro(txt: String) {
    let p = px();
    p.liga_erros += 1;
    log!("ilha: ligação, erro ao ouvir ({}): {txt}", p.liga_erros);
    if p.liga_erros >= 3 {
        px_liga_encerra();
        ia_resposta(txt, true, false);
    } else {
        px_liga_proxima(1200);
    }
}
fn px_liga_encerra() {
    if !px().liga {
        return;
    }
    px().liga = false;
    unsafe {
        let _ = KillTimer(s().wnd, TM_LIGA);
    }
    log!("ilha: ligação encerrada ({} s)", ((anim::now() - px().liga_at) / 1000.0) as i64);
    px_toca("Pop");
    let a = ia();
    if a.fase != IaFase::Nada {
        ia_fecha();
    }
    start_frames();
}
/// a IA fechou por outro caminho (o X, Esc, Win+J): a ligação acaba junto
fn px_liga_acabou() {
    if px().liga {
        px().liga = false;
        unsafe {
            let _ = KillTimer(s().wnd, TM_LIGA);
        }
        log!("ilha: ligação encerrada junto com a IA");
    }
}
fn px_liga_mudo() {
    let p = px();
    p.liga_mudo = !p.liga_mudo;
    if p.liga_mudo {
        let a = ia();
        if a.fase == IaFase::Ouvindo {
            a.num += 1;
            crate::voz::parar();
            a.fase = IaFase::Nada;
        }
    } else if ia().fase == IaFase::Nada {
        px_liga_ouvir();
    }
    start_frames();
}
/// tocar no mascote: corta a fala (ou o "pensando") e volta a ouvir
fn px_liga_interrompe() {
    let a = ia();
    if matches!(a.fase, IaFase::Resposta | IaFase::Pensando) {
        a.num += 1;
        crate::voz::calar();
        px().liga_mudo = false;
        px_liga_ouvir();
    }
}
/// a tela da ligação: o mascote grande no meio com anéis que seguem a voz, o tempo, o que ouviu / o que responde e os
/// botões de mudo e encerrar
unsafe fn px_ligacao(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, ca: RectF) {
    let f = fonts();
    let a = ia();
    let p = px();
    let t = (anim::now() / 1000.0) as f32;
    let cx = (ca.left + ca.right) / 2.0;
    let falando = a.fase == IaFase::Resposta && crate::voz::falando();
    let (cor, estado) = if p.liga_mudo {
        (col(0.6, 0.6, 0.66, 1.0), tr("Mudo"))
    } else {
        match a.fase {
            IaFase::Ouvindo => (hexcor(0x3db8ff, 1.0), tr("Ouvindo")),
            IaFase::Pensando => (hexcor(0xb18cff, 1.0), tr("Pensando")),
            IaFase::Resposta => (hexcor(0x5fe08a, 1.0), tr("Falando")),
            _ => (hexcor(0x3db8ff, 1.0), tr("Ouvindo")),
        }
    };
    let lv = a.bars[0].max(a.bars[2]).max(a.bars[4]).clamp(0.0, 1.0);
    // em cima: o nome e o tempo de ligação
    let secs = ((anim::now() - p.liga_at) / 1000.0).max(0.0) as i64;
    text(dc, br, &a.nome.clone(), &fonte_n(20.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER), rf(ca.left, ca.top, ca.right, ca.top + 26.0), WHITE);
    text(dc, br, &format!("{} · {:02}:{:02}", tr("Em ligação"), secs / 60, secs % 60), &f.sub_c, rf(ca.left, ca.top + 26.0, ca.right, ca.top + 42.0), GRAY);
    // o mascote com os anéis
    let c = pt(cx, ca.top + 128.0);
    let k = mola(K_ANEL ^ 0x11, lv);
    mancha(dc, c, 120.0 + 40.0 * k, 110.0 + 40.0 * k, alfa(cor, 0.22 + 0.2 * k));
    for i in 0..3 {
        let fz = (t * 0.6 + i as f32 / 3.0) % 1.0;
        let r = 58.0 + fz * 46.0 + k * 10.0;
        br.SetColor(&tinta(&alfa(cor, (1.0 - fz) * (0.25 + 0.4 * k))));
        dc.DrawEllipse(&ell(c, r, r), br, 1.6, None);
    }
    let (hm, ad) = match a.fase {
        _ if p.liga_mudo => (Humor::Parado, Adereco::Nada),
        IaFase::Ouvindo => (Humor::Ouvindo, Adereco::Nada),
        IaFase::Pensando => (Humor::Pensando, Adereco::Nada),
        IaFase::Resposta if falando => (Humor::Falando, Adereco::Nada),
        _ => (Humor::Feliz, Adereco::Nada),
    };
    if a.mascote {
        draw_mascote(dc, br, c, 96.0, hm, lv, ad, -1.0);
    } else {
        sym(dc, br, "waveform", around(c.x, c.y, 56.0, 50.0), WHITE);
    }
    if a.fase == IaFase::Pensando {
        orbita(dc, br, pt(c.x, c.y - 4.0), 62.0);
    }
    add_hit(HitId::LigaToque, around(c.x, c.y, 120.0, 120.0), 0);
    // o estado e as barrinhas da voz
    let ey = ca.top + 200.0;
    text(dc, br, &estado, &fonte_n(14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER), rf(ca.left, ey, ca.right, ey + 20.0), clarear(cor, 0.25));
    // o que ouviu (ouvindo/pensando) ou o que responde (falando), em até 3 linhas
    let frase = match a.fase {
        IaFase::Ouvindo | IaFase::Pensando => a.ouvido.clone(),
        IaFase::Resposta => a.resp.clone(),
        _ => String::new(),
    };
    if !frase.is_empty() {
        let tf = fonte_q(12.5, DWRITE_FONT_WEIGHT_NORMAL);
        let lw = (ca.right - ca.left) * 0.8;
        let (_, th) = medir(&frase, &tf, lw);
        let tr_ = rf(cx - lw / 2.0, ey + 24.0, cx + lw / 2.0, ey + 24.0 + th.min(52.0));
        let _ = comum::cjk::alinhar(&tf, DWRITE_TEXT_ALIGNMENT_CENTER);
        br.SetColor(&tinta(&col(1.0, 1.0, 1.0, 0.85)));
        dc.DrawText(&w(&frase), &tf, &tr_, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        let _ = comum::cjk::alinhar(&tf, DWRITE_TEXT_ALIGNMENT_LEADING);
    } else if falando || a.fase == IaFase::Pensando {
        text(dc, br, &tr("Toque para interromper"), &f.small_c, rf(ca.left, ey + 24.0, ca.right, ey + 38.0), GRAY2);
    }
    // os botões: mudo e encerrar
    let by = ca.bottom - 34.0;
    for (i, (id, dx)) in [(HitId::LigaMudo, -60.0f32), (HitId::LigaFim, 60.0)].iter().enumerate() {
        let bc = pt(cx + dx, by);
        let q = hq(*id, 0);
        let kk = if apertado(*id, 0) { 0.88 } else { 1.0 + 0.08 * q };
        let r = 27.0 * kk;
        if i == 0 {
            br.SetColor(&tinta(&if p.liga_mudo { col(1.0, 1.0, 1.0, 0.92) } else { col(1.0, 1.0, 1.0, 0.16 + 0.06 * q) }));
            dc.FillEllipse(&ell(bc, r, r), br);
            sym(dc, br, "microphone.fill", around(bc.x, bc.y, 18.0 * kk, 18.0 * kk), if p.liga_mudo { col(0.1, 0.1, 0.12, 1.0) } else { WHITE });
            if p.liga_mudo {
                br.SetColor(&tinta(&col(0.1, 0.1, 0.12, 1.0)));
                dc.DrawLine(pt(bc.x - 9.0, bc.y - 9.0), pt(bc.x + 9.0, bc.y + 9.0), br, 2.2, redondo().as_ref());
            }
            text(dc, br, &tr("Mudo"), &f.small_c, rf(bc.x - 50.0, by + 30.0, bc.x + 50.0, by + 44.0), GRAY);
        } else {
            mancha(dc, bc, r * 1.6, r * 1.6, col(1.0, 0.23, 0.19, 0.25 * q.clamp(0.0, 1.0)));
            br.SetColor(&tinta(&hexcor(0xff3b30, 1.0)));
            dc.FillEllipse(&ell(bc, r, r), br);
            // o telefone no gancho: um arco grosso branco
            let mut old = Default::default();
            dc.GetTransform(&mut old);
            dc.SetTransform(&mat::mul(&mat::rot(135.0, bc.x, bc.y), &old));
            br.SetColor(&tinta(&WHITE));
            dc.FillRoundedRectangle(&comum::rr(around(bc.x, bc.y, 7.0 * kk, 22.0 * kk), 3.0, 3.0), br);
            dc.FillRoundedRectangle(&comum::rr(rf(bc.x - 3.5 * kk, bc.y - 11.0 * kk, bc.x + 5.5 * kk, bc.y - 5.0 * kk), 2.5, 2.5), br);
            dc.FillRoundedRectangle(&comum::rr(rf(bc.x - 3.5 * kk, bc.y + 5.0 * kk, bc.x + 5.5 * kk, bc.y + 11.0 * kk), 2.5, 2.5), br);
            dc.SetTransform(&old);
            text(dc, br, &tr("Encerrar ligação"), &f.small_c, rf(bc.x - 50.0, by + 30.0, bc.x + 50.0, by + 44.0), GRAY);
        }
        add_hit(*id, around(bc.x, bc.y, 56.0, 56.0), 0);
    }
}

include!("ilha_ia_seletor.rs");
include!("ilha_vozes.rs");
include!("ilha_temas.rs");
include!("ilha_guia.rs");
include!("ilha_fontes.rs");
static FOTO_FONTES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// a resposta que está sendo lida pelo Ouvir (-1 = nenhuma)
static OUVINDO: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
/// Ouvir / Parar uma resposta do chat (com a voz escolhida; uma atualização da tela não repete a fala)
fn px_ouvir(i: i32) {
    use std::sync::atomic::Ordering;
    if s().foto.is_some() {
        return;
    }
    if OUVINDO.load(Ordering::Relaxed) == i && crate::voz::falando() {
        crate::voz::calar();
        OUVINDO.store(-1, Ordering::Relaxed);
    } else if let Some(t) = px().chat_txt.get(i.max(0) as usize).cloned() {
        let a = ia();
        crate::voz::falar(&t, &a.motor, &a.voz_nome);
        OUVINDO.store(i, Ordering::Relaxed);
    }
    start_frames();
}
