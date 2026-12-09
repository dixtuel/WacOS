//! Os ícones da grade de Apps (o Launchpad do Tahoe e do Golden Gate). Cada um sai de uma thread já com o quadrado
//! cinza, o estilo e o tamanho exato da tela. Antes os PNGs de 256 a 512 px eram tratados na thread da interface durante
//! a abertura e reduzidos de novo, com o filtro mais caro, a cada quadro da rolagem (17 a 22 ms por quadro a 1080p).

use super::*;

/// o que define o desenho dos ícones agora. Lido na interface e levado dentro do pedido: a thread não lê o tema
#[derive(Clone)]
pub struct Medida {
    /// lado do ícone em pixels da tela
    pub lado: u32,
    estilo: String,
    escuro: bool,
    cela: bool,
    /// começo da chave de cada ícone no cache
    prefixo: String,
}
/// tempo do ícone que chegou com o painel já à mostra
const SURGE_MS: f64 = 120.0;

impl Medida {
    fn chave(&self, r: &Res) -> String {
        format!("{}{}", self.prefixo, r.target)
    }
}
/// a medida para a escala k; mudou (tamanho, estilo, cor), os ícones da medida antiga saem da memória
pub fn medida(k: f32) -> Medida {
    let cela = shell::setting("dock_icones_cinza", "1") == "1";
    let lado = (app_icon() * k).round().max(16.0) as u32;
    let m = Medida { lado, estilo: ui::icon_style(), escuro: ui::dark(), cela, prefixo: format!("grade:{lado}:{}:{}:", cela as i32, ui::icon_style_key()) };
    static ULTIMA: Global<String> = Global::new(String::new());
    if *ULTIMA.get() != m.prefixo {
        let fica = |c: &String| !c.starts_with("grade:") || c.starts_with(&m.prefixo);
        with_icons(|i| i.map.retain(|c, ic| ic.loading || fica(c)));
        s().bmps.retain(|c, _| fica(c));
        *ULTIMA.get() = m.prefixo.clone();
    }
    m
}
/// Os programas na pasta de um jogo da Steam. O atalho dela às vezes traz um .ico de 32 px, que o Windows amplia para 256
/// sem avisar (Blair Witch, Resident Evil 4), e o ícone bom está no próprio jogo
fn programas_da_steam(id: &str) -> Vec<(String, i32)> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Vec::new();
    }
    let mut b = [0u16; 520];
    let mut n = std::mem::size_of_val(&b) as u32;
    if unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), w!("SteamPath"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as *mut c_void), Some(&mut n)) }.is_err() {
        return Vec::new();
    }
    let campo = |t: &str, nome: &str| t.lines().filter_map(|l| Some(l.trim().strip_prefix(nome)?.trim().trim_matches('"').replace("\\\\", "\\"))).collect::<Vec<_>>();
    let raiz = std::path::PathBuf::from(from_w(&b));
    let bibliotecas = campo(&std::fs::read_to_string(raiz.join("steamapps\\libraryfolders.vdf")).unwrap_or_default(), "\"path\"");
    for bib in bibliotecas {
        let apps = std::path::Path::new(&bib).join("steamapps");
        let Ok(t) = std::fs::read_to_string(apps.join(format!("appmanifest_{id}.acf"))) else { continue };
        let Some(pasta) = campo(&t, "\"installdir\"").pop().filter(|p| !p.is_empty() && !p.contains("..")) else { continue };
        // a pasta do jogo e as de dentro dela (Bin32, bin...), no máximo 12 programas
        let jogo = apps.join("common").join(pasta);
        let ler = |d: &std::path::Path| std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.path()).take(400).collect::<Vec<_>>()).unwrap_or_default();
        let dentro = ler(&jogo);
        let pastas = dentro.iter().filter(|p| p.is_dir()).take(20).flat_map(|p| ler(p)).collect::<Vec<_>>();
        return dentro.iter().chain(&pastas).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe"))).take(12).map(|p| (p.to_string_lossy().to_string(), 0)).collect();
    }
    Vec::new()
}
/// O ícone bom de um jogo da Steam: o .ico do atalho, se for grande de verdade (o Windows às vezes entrega o de 48 dele);
/// o mesmo desenho num programa do jogo; ou o do programa que tem o nome do jogo, se não for o genérico da Unity
fn icone_da_steam(id: &str, nome: &str, pequeno: &ui::Img) -> Option<ui::Img> {
    let pronto = |mut i: ui::Img| {
        ui::trim_to_square(&mut i);
        Some(i).filter(|i| i.w >= 128)
    };
    for raiz in ["APPDATA", "ProgramData"] {
        let menu = std::path::PathBuf::from(std::env::var(raiz).unwrap_or_default()).join("Microsoft\\Windows\\Start Menu\\Programs");
        for atalho in [menu.join("Steam").join(format!("{nome}.url")), menu.join(format!("{nome}.url"))] {
            let t = std::fs::read(atalho).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
            if t.lines().any(|l| l.trim() == format!("URL=steam://rungameid/{id}")) {
                if let Some(i) = t.lines().find_map(|l| l.trim().strip_prefix("IconFile=")).and_then(|a| ui::icone_do_arquivo(a, 0)).and_then(pronto) {
                    return Some(i);
                }
            }
        }
    }
    let progs = programas_da_steam(id);
    if let Some(i) = ui::maior_igual(progs.clone(), nome, pequeno) {
        return Some(i);
    }
    let arquivo = |p: &str| std::path::Path::new(p).file_stem().map(|b| ui::so_letras(&b.to_string_lossy())).unwrap_or_default();
    let (do_jogo, _) = progs.iter().find(|(p, _)| arquivo(p) == ui::so_letras(nome))?;
    let i = pronto(ui::icone_do_arquivo(do_jogo, 0)?)?;
    let unity = progs.iter().find(|(p, _)| arquivo(p).starts_with("unitycrashhandler")).and_then(|(p, _)| ui::icone_do_arquivo(p, 0)).and_then(pronto);
    Some(i).filter(|i| !unity.is_some_and(|u| ui::parecidos(&u, i)))
}
/// o ícone pronto. App que só entrega um ícone pequeno: tenta o grande do próprio programa
pub fn prepara(r: &Res, m: &Medida) -> Option<ui::Img> {
    let (mut img, mut pequeno) = imagem_do_app(r, 256)?;
    if let Some(id) = r.target.strip_prefix("steam://rungameid/") {
        if let Some(g) = icone_da_steam(id, &r.name, &img) {
            (img, pequeno) = (g, false);
        }
    } else if img.w.max(img.h) <= 192 {
        // (192: o de 48 que o trim_to_square tira da moldura do Windows e amplia 4x)
        if let Some(g) = ui::icone_grande(&r.target, &img) {
            (img, pequeno) = (g, false);
        }
    }
    if img.w.max(img.h) < m.lado {
        log!("apps: {} só tem ícone de {} px ({})", r.name, img.w.max(img.h), r.target);
    }
    Some(monta(img, pequeno, m))
}
/// O lado do desenho dentro do ícone: 81%, a margem dos ícones do Mac (corpo de 824 num quadro de 1024). Os do pacote já
/// vinham com ela e os do Windows enchiam o quadro, então apareciam maiores que os outros
fn corpo(lado: u32) -> u32 {
    let c = (lado as f32 * 0.81).round() as u32;
    c - (lado - c) % 2 // margens iguais dos dois lados
}
/// a caixa do desenho (x, y, largura, altura), sem a margem nem a sombra
fn caixa(img: &ui::Img) -> (u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (img.w, img.h, 0, 0);
    for y in 0..img.h {
        for x in 0..img.w {
            if img.px[((y * img.w + x) * 4 + 3) as usize] > 128 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 > x0 { (x0, y0, x1 - x0, y1 - y0) } else { (0, 0, img.w, img.h) }
}
fn monta(mut img: ui::Img, pequeno: bool, m: &Medida) -> ui::Img {
    let alvo = corpo(m.lado);
    let vidro = m.estilo == "transparente" || m.estilo == "tingido";
    if pequeno || (m.cela && !dock::is_tile_shaped(img.w, img.h, &img.px)) {
        // o quadrado cinza já no tamanho final, com o desenho reduzido uma vez só; o vidro é calculado em 256
        img = dock::cela_em(if vidro { 256 } else { alvo }, img, m.estilo == "escuro");
    } else if m.cela {
        dock::arredonda_cantos(img.w, img.h, &mut img.px);
    }
    let (x, y, w, h) = caixa(&img); // antes do estilo: o transparente deixa tudo translúcido
    ui::style_icon_com(img.w, img.h, &mut img.px, &m.estilo, m.escuro);
    // o desenho no tamanho do corpo e no centro; a sombra do ícone do Mac vem junto, em volta
    let k = alvo as f32 / w.max(h) as f32;
    let (cx, cy) = ((x as f32 + w as f32 / 2.0) * k, (y as f32 + h as f32 / 2.0) * k);
    let lado = (img.w.max(img.h) as f32 * k).round() as u32;
    let i = if img.w.max(img.h) == lado { img } else { ui::reduz(img, lado) };
    let meio = m.lado as f32 / 2.0;
    let (ox, oy) = ((meio - cx).round() as i32, (meio - cy).round() as i32);
    let mut px = vec![0u8; (m.lado * m.lado * 4) as usize];
    let n = m.lado as i32;
    for y in 0..i.h as i32 {
        for x in 0..i.w as i32 {
            let (dx, dy) = (x + ox, y + oy);
            if (0..n).contains(&dx) && (0..n).contains(&dy) {
                let (o, d) = (((y * i.w as i32 + x) * 4) as usize, ((dy * n + dx) * 4) as usize);
                px[d..d + 4].copy_from_slice(&i.px[o..o + 4]);
            }
        }
    }
    ui::Img { w: m.lado, h: m.lado, px }
}
/// guarda o resultado; sem ícone nenhum, o draw_icon desenha a inicial (pela chave "app:")
pub fn guarda(r: &Res, chave: &str, sem_icone: &str, img: Option<ui::Img>) {
    with_icons(|i| {
        let ic = i.map.entry(chave.into()).or_default();
        ic.loading = false;
        match img {
            Some(g) => (ic.w, ic.h, ic.px) = (g.w, g.h, g.px),
            None => {
                ic.failed = true;
                i.map.entry(sem_icone.into()).or_default().failed = true;
                log!("apps: {} sem ícone", r.name);
            }
        }
    });
    post(WM_SP_ICON, 0, 0);
}
pub fn pede(r: &Res, m: &Medida) {
    let chave = m.chave(r);
    let tem = with_icons(|i| {
        let ic = i.map.entry(chave.clone()).or_default();
        let tem = ic.loading || !ic.px.is_empty() || ic.failed;
        ic.loading |= !tem;
        tem
    });
    if tem {
        return;
    }
    if shell::foto() {
        guarda(r, &chave, &icon_key(r), prepara(r, m));
        return;
    }
    enfileira(IconJob { r: r.clone(), key: chave, px: 256, grade: Some((m.clone(), icon_key(r))) });
}
/// o bitmap e a opacidade dele; None: pedido, ainda não chegou
fn bitmap(rt: &ID2D1RenderTarget, r: &Res, m: &Medida) -> Option<(ID2D1Bitmap, f32)> {
    confere_alvo(rt);
    let st = s();
    let chave = m.chave(r);
    if let Some(Some(b)) = st.bmps.get(&chave) {
        let op = st.chegou.get(&chave).map_or(1.0, |t| ((anim::now() - t) / SURGE_MS).clamp(0.0, 1.0) as f32);
        return Some((b.clone(), op));
    }
    // os pixels ficam guardados (~17 KB): a placa de vídeo trocou, o ícone volta sem reler nada
    let b = with_icons(|i| i.map.get(&chave).filter(|ic| !ic.px.is_empty()).and_then(|ic| ui::bitmap(rt, ic.w, ic.h, &ic.px)));
    let Some(b) = b else {
        st.falta.insert(chave);
        pede(r, m);
        // na foto o pedido já voltou pronto
        return if shell::foto() { with_icons(|i| i.map.get(&m.chave(r)).and_then(|ic| ui::bitmap(rt, ic.w, ic.h, &ic.px))).map(|b| (b, 1.0)) } else { None };
    };
    st.bmps.insert(chave.clone(), Some(b.clone()));
    if st.falta.remove(&chave) && !shell::foto() && !anim::reduce_motion() {
        st.chegou.insert(chave, anim::now());
        animate();
        return Some((b, 0.0));
    }
    Some((b, 1.0))
}
/// ainda tem ícone aparecendo?
pub fn surgindo(agora: f64) -> bool {
    let st = s();
    st.chegou.retain(|_, t| agora - *t < SURGE_MS);
    !st.chegou.is_empty()
}
/// desenha no centro de bx; parado, um pixel do ícone é um pixel da tela. `solto`: girando ou ampliado (organizar)
pub unsafe fn desenha(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: &Res, bx: RectF, p: &Pal, m: &Medida, k: f32, solto: bool, apertado: bool) {
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let Some((b, op)) = bitmap(&rt, r, m) else {
        if icon_state(r) == 2 {
            draw_icon(&rt, br, r, bx, p);
        }
        return;
    };
    let t = b.GetPixelSize();
    let (cx, cy) = ((bx.left + bx.right) / 2.0, (bx.top + bx.bottom) / 2.0);
    let e = (bx.right - bx.left) / m.lado as f32; // pixel do ícone em DIPs
    let (lw, lh) = (t.width as f32 * e, t.height as f32 * e);
    let mut d = rf(cx - lw / 2.0, cy - lh / 2.0, cx + lw / 2.0, cy + lh / 2.0);
    if !solto {
        let (x, y) = ((d.left * k).round() / k, (d.top * k).round() / k);
        d = rf(x, y, x + t.width as f32 / k, y + t.height as f32 / k);
    }
    dc.DrawBitmap(&b, Some(&d), op, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
    if apertado {
        // como no Mac: o ícone escurece enquanto o botão está apertado (a máscara pede o modo sem suavização)
        let antes = dc.GetAntialiasMode();
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
        rt.FillOpacityMask(&b, br, D2D1_OPACITY_MASK_CONTENT_GRAPHICS, Some(&d), None);
        dc.SetAntialiasMode(antes);
    }
}
/// prepara todos os ícones do painel numa thread de prioridade mínima, um por vez. Com jogo aberto ou memória apertada
/// não faz nada: aí eles são preparados ao abrir
pub fn aquece() {
    static RODANDO: AtomicBool = AtomicBool::new(false);
    if shell::foto() || !launchpad::usa_spotlight() || crate::jogo::ativo() || crate::memoria::level() > 0 || RODANDO.swap(true, Ordering::SeqCst) {
        return;
    }
    let m = medida(sc());
    let v: Vec<(Res, String)> = with_dados(|d| d.apps.iter().filter(|a| !launchpad::escondido(&a.name, &a.parsing)).map(|a| res(Kind::App, &a.name, &a.parsing, "", 0)).collect::<Vec<_>>()).into_iter().map(|r| (r.clone(), icon_key(&r))).collect();
    std::thread::spawn(move || {
        let t0 = anim::now();
        let mut n = 0;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
        }
        for (r, sem_icone) in &v {
            let chave = m.chave(r);
            let tem = with_icons(|i| {
                let ic = i.map.entry(chave.clone()).or_default();
                let tem = ic.loading || !ic.px.is_empty() || ic.failed;
                ic.loading |= !tem;
                tem
            });
            if !tem {
                guarda(r, &chave, sem_icone, prepara(r, &m));
                n += 1;
            }
        }
        unsafe { CoUninitialize() };
        RODANDO.store(false, Ordering::SeqCst);
        if n > 0 {
            log!("apps: {n} ícones da grade prontos em {:.0} ms ({} px)", anim::now() - t0, m.lado);
        }
    });
}

#[cfg(test)]
mod testes {
    use super::*;

    fn m(lado: u32, estilo: &str) -> Medida {
        Medida { lado, estilo: estilo.into(), escuro: true, cela: true, prefixo: String::new() }
    }
    /// um disco azul (fora do formato do Mac) ou um quadrado cheio
    fn img(n: u32, disco: bool) -> ui::Img {
        let c = n as f32 / 2.0;
        let px = (0..n * n).flat_map(|i| if disco && ((i % n) as f32 + 0.5 - c).hypot((i / n) as f32 + 0.5 - c) > c * 0.8 { [0; 4] } else { [200, 80, 40, 255] }).collect();
        ui::Img { w: n, h: n, px }
    }
    #[test]
    fn o_icone_sai_no_tamanho_da_tela() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        for estilo in ["padrao", "escuro", "transparente", "tingido"] {
            for lado in [54, 65, 81, 98] {
                for (n, disco, pequeno) in [(512, false, false), (256, true, false), (48, true, true), (48, false, false)] {
                    let i = monta(img(n, disco), pequeno, &m(lado, estilo));
                    assert_eq!((i.w, i.h, i.px.len()), (lado, lado, (lado * lado * 4) as usize), "{estilo} {lado} {n}");
                }
            }
        }
    }
    #[test]
    fn icone_pequeno_ganha_o_quadrado_inteiro() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let i = monta(img(48, true), true, &m(65, "escuro"));
        let a = |x: u32, y: u32| i.px[((y * 65 + x) * 4 + 3) as usize];
        // corpo de 53 no quadro de 65: de 6 a 58
        assert_eq!((a(32, 6), a(6, 32), a(58, 32), a(32, 58)), (255, 255, 255, 255)); // o quadrado vai até a margem
        assert_eq!((a(32, 5), a(59, 32), a(6, 6)), (0, 0, 0)); // com o canto redondo
        assert!(i.px[(32 * 65 + 32) * 4] > 180); // e o desenho no meio
    }
    /// um quadrado com a margem (e a sombra) do pacote do Mac e outro sem margem saem com o mesmo tamanho
    #[test]
    fn com_e_sem_margem_ficam_iguais() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let com_margem = |n: u32| {
            let (a, b) = (n / 10, n - n / 10);
            let px = (0..n * n).flat_map(|i| if (a..b).contains(&(i % n)) && (a..b).contains(&(i / n)) { [200, 80, 40, 255] } else if i / n >= b { [0, 0, 0, 40] } else { [0; 4] }).collect();
            ui::Img { w: n, h: n, px }
        };
        for lado in [54, 65, 77, 98, 116] {
            let esperado = corpo(lado) as i32;
            for i in [img(256, false), img(512, false), com_margem(512), com_margem(1024), img(48, true)] {
                let (x, y, w, h) = caixa(&monta(i, false, &m(lado, "padrao")));
                let perto = |v: u32, alvo: i32| (v as i32 - alvo).abs() <= 1;
                let borda = (lado as i32 - esperado) / 2;
                assert!(perto(w, esperado) && perto(h, esperado) && perto(x, borda) && perto(y, borda), "{lado}: {x},{y} {w}x{h}, corpo {esperado}");
            }
        }
    }
    #[test]
    fn um_clique_abre_o_app() {
        assert!(abre_ao_soltar(Kind::App, true, false));
        assert!(!abre_ao_soltar(Kind::App, false, true)); // soltou fora
        assert!(!abre_ao_soltar(Kind::Doc, true, false)); // arquivo: o primeiro clique seleciona
        assert!(abre_ao_soltar(Kind::Doc, true, true));
    }
}
