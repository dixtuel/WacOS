//! main.cpp (modo escolher): a janela de Abrir/Salvar. Botões no rodapé (Cancelar, Abrir/Salvar), "Salvar como:",
//! o formato; lembra a última pasta de cada programa em %APPDATA%\Arquivos\escolher.txt; devolve o resultado num
//! arquivo (--resultado) e pelo código de saída. Diferença do C++: sem o modo embutido (MacDialogo.dll) nem o nativo.
#![allow(dead_code)]

use comum::ctxmenu::Item;
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::{IsWindowEnabled, SetCapture};
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::System::Diagnostics::Debug::MessageBeep;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::base::*;
use crate::desenho::*;
use crate::estado::*;
use crate::pasta::*;

pub fn picker_shows(dir: bool, name: &str) -> bool {
    let p = &s().pick;
    if !p.on || dir {
        return true;
    }
    if p.mode == 2 {
        return false; // escolher pasta: só pastas
    }
    if p.types.is_empty() {
        return true;
    }
    let spec = p.types[(p.type_.max(0) as usize).min(p.types.len() - 1)].1.clone();
    if spec.is_empty() || spec == "*.*" || spec == "*" {
        return true;
    }
    // "*.txt;*.md" ou "*.png *.jpg": cada padrão (o PathMatchSpecEx devolve S_FALSE, que o windows-rs trata como sucesso)
    let n = wz(name);
    padroes_do_tipo(&spec).iter().any(|p| {
        let pw = wz(p);
        unsafe { PathMatchSpecW(pc(&n), pc(&pw)).as_bool() }
    })
}
/// issue #212: os padrões de um tipo ("*.png;*.jpg", "*.bmp *.tga *.png" ou "*.png, *.jpg"). O COMDLG_FILTERSPEC
/// separa com ';', mas muitos programas mandam com espaço (e alguns com vírgula); só o ';' deixava a lista vazia
pub fn padroes_do_tipo(spec: &str) -> Vec<String> {
    spec.split([';', ',', ' ', '\t']).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect()
}
fn ok_rect() -> RectF {
    let (w_, h) = client_dip();
    let y = h - s().lay.status_h / 2.0;
    if s().tahoe {
        rf(w_ - 110.0, y - 15.0, w_ - 16.0, y + 15.0) // cápsula do Tahoe
    } else {
        rf(w_ - 104.0, y - 14.0, w_ - 16.0, y + 14.0)
    }
}
fn cancel_rect() -> RectF {
    let o = ok_rect();
    let bw = if s().tahoe { 104.0 } else { 98.0 };
    rf(o.left - bw, o.top, o.left - 10.0, o.bottom)
}
fn type_rect() -> RectF {
    let (_, h) = client_dip();
    let y = h - s().lay.status_h / 2.0;
    let left = s().lay.sidebar_w + 16.0 + if s().pick.mode == 1 { 330.0 } else { 0.0 };
    rf(left, y - 13.0, (left + 260.0).min(cancel_rect().left - 16.0), y + 13.0)
}
fn name_rect() -> RectF {
    let (_, h) = client_dip();
    let y = h - s().lay.status_h / 2.0;
    rf(s().lay.sidebar_w + 98.0, y - 13.0, s().lay.sidebar_w + 330.0, y + 13.0)
}
unsafe fn button(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, pal: &Palette, r: RectF, label: &str, primary: bool) {
    let dark = s().dark;
    let bb = br(b);
    if s().tahoe {
        // Tahoe: cápsula; o principal é a cor de destaque com um brilho no alto, o outro é vidro
        let rad = (r.bottom - r.top) / 2.0;
        if primary {
            fill_rr(rt, b, rf(r.left, r.top + 1.0, r.right, r.bottom + 1.2), rad, col(0.0, 0.0, 0.0, if dark { 0.25 } else { 0.10 }));
            fill_rr(rt, b, r, rad, pal.accent);
            if let Some(g) = gradient(rt, &[(0.0, col(1.0, 1.0, 1.0, 0.22)), (1.0, col(1.0, 1.0, 1.0, 0.0))], pt(0.0, r.top), pt(0.0, (r.top + r.bottom) / 2.0)) {
                rt.FillRoundedRectangle(&rr(r, rad, rad), &g);
            }
            stroke_rr(rt, b, inflate(r, -0.5), rad - 0.5, col(1.0, 1.0, 1.0, 0.28), 0.7);
        } else {
            capsule(rt, b, r, dark);
            if dark {
                fill_rr(rt, b, r, rad, col(1.0, 1.0, 1.0, 0.07));
            }
        }
    } else {
        fill_rr(rt, b, r, 6.0, if primary { pal.accent } else if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.07) });
    }
    b.SetColor(&if primary { col(1.0, 1.0, 1.0, 1.0) } else { pal.text });
    text(rt, label, &s().f.ql_button.clone(), r, &bb);
}
pub unsafe fn draw_picker(rt: &ID2D1RenderTarget, pal: &Palette, b: &ID2D1SolidColorBrush) {
    let bb = br(b);
    let tfs = s().f.status.clone();
    if s().pick.mode == 1 {
        // Salvar como: [nome]
        let (_, h) = client_dip();
        let y = h - s().lay.status_h / 2.0;
        b.SetColor(&pal.text2);
        text(rt, &tr("Salvar como:"), &tfs, rf(s().lay.sidebar_w + 12.0, y - 13.0, s().lay.sidebar_w + 96.0, y + 13.0), &bb);
        let nr = name_rect();
        let fr = if s().tahoe { (nr.bottom - nr.top) / 2.0 } else { 6.0 };
        fill_rr(rt, b, nr, fr, pal.field);
        if s().pick_name_focus {
            stroke_rr(rt, b, inflate(nr, 1.5), fr + 1.5, col(pal.accent.r, pal.accent.g, pal.accent.b, 0.55), 3.0);
        }
        if let (Ok(sel), Ok(txt)) = (rt.CreateSolidColorBrush(&col(pal.accent.r, pal.accent.g, pal.accent.b, 0.30), None), rt.CreateSolidColorBrush(&pal.text, None)) {
            let pad = if s().tahoe { 12.0 } else { 8.0 };
            let (sb, tb): (ID2D1Brush, ID2D1Brush) = (br(&sel), br(&txt));
            let caret = s().pick_name_focus && s().caret_on;
            let tf = s().f.search.clone();
            s().pick_name.draw(rt, app2d::dw(), &tf, rf(nr.left + pad, nr.top, nr.right - pad, nr.bottom), &tb, &sb, &tb, caret, false);
        }
    }
    if !s().pick.types.is_empty() && s().pick.mode != 2 {
        // Formato ⌄
        let mut tr_ = type_rect();
        let t = s().pick.types[(s().pick.type_.max(0) as usize).min(s().pick.types.len() - 1)].0.clone();
        let mut cx = tr_.right - 14.0;
        let cy = (tr_.top + tr_.bottom) / 2.0;
        let tfl = s().f.row.clone();
        if s().tahoe {
            tr_.top -= 2.0;
            tr_.bottom += 2.0;
            capsule(rt, b, tr_, s().dark);
            if s().dark {
                fill_rr(rt, b, tr_, (tr_.bottom - tr_.top) / 2.0, col(1.0, 1.0, 1.0, 0.07));
            }
            b.SetColor(&pal.text);
            text(rt, &t, &tfl, rf(tr_.left + 14.0, tr_.top, tr_.right - 28.0, tr_.bottom), &bb);
            polyline(rt, &bb, &[pt(cx - 3.0, cy - 2.0), pt(cx, cy - 5.0), pt(cx + 3.0, cy - 2.0)], 1.3, false); // ⌃
            polyline(rt, &bb, &[pt(cx - 3.0, cy + 2.0), pt(cx, cy + 5.0), pt(cx + 3.0, cy + 2.0)], 1.3, false); // ⌄
        } else {
            fill_rr(rt, b, tr_, 6.0, if s().dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.06) });
            b.SetColor(&pal.text);
            text(rt, &t, &tfl, rf(tr_.left + 10.0, tr_.top, tr_.right - 22.0, tr_.bottom), &bb);
            cx = tr_.right - 12.0;
            polyline(rt, &bb, &[pt(cx - 3.5, cy - 1.5), pt(cx, cy + 2.0), pt(cx + 3.5, cy - 1.5)], 1.3, false);
        }
    }
    button(rt, b, pal, cancel_rect(), &tr("Cancelar"), false);
    let ok = if !s().pick.ok.is_empty() { s().pick.ok.clone() } else if s().pick.mode == 1 { tr("Salvar") } else { tr("Abrir") };
    button(rt, b, pal, ok_rect(), &ok, true);
}
// ---- a última pasta de cada programa
fn owner_exe() -> String {
    unsafe {
        let o = s().pick.owner;
        let mut pid = 0u32;
        if o.0.is_null() || GetWindowThreadProcessId(o, Some(&mut pid)) == 0 {
            return String::new();
        }
        let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 260];
        let mut n = 260u32;
        let r = if QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() { file_name(&from_w(&buf[..n as usize])).to_lowercase() } else { String::new() };
        let _ = CloseHandle(hp);
        r
    }
}
fn memory_file() -> std::path::PathBuf {
    std::path::PathBuf::from(known_folder(&FOLDERID_RoamingAppData)).join("Arquivos").join("escolher.txt")
}
fn memory() -> Vec<(String, String)> {
    app2d::read_lines(&memory_file()).into_iter().filter_map(|l| l.split_once('=').map(|(a, b)| (a.to_string(), b.to_string()))).collect()
}
fn remember() {
    let exe = owner_exe();
    if exe.is_empty() || s().folder.is_empty() || crate::modo_foto() {
        return;
    }
    let mut m = memory();
    match m.iter_mut().find(|(k, _)| *k == exe) {
        Some(x) => x.1 = s().folder.clone(),
        None => m.push((exe, s().folder.clone())),
    }
    let l: Vec<String> = m.iter().map(|(k, v)| format!("{k}={v}")).collect();
    app2d::write_lines(&memory_file(), &l);
}
/// abre na última pasta usada por este programa e na visão que o Abrir/Salvar usava
pub fn picker_recall(start: &mut String) {
    if !s().pick.on {
        return;
    }
    if s().pick_view >= 0 {
        s().view = crate::opcoes::view_from(s().pick_view);
    }
    let exe = owner_exe();
    // Discord (Ren!, 06/12): a pasta pedida pelo programa (a do projeto no FL Studio) ganha da lembrada
    if exe.is_empty() || s().pick.fixed {
        return;
    }
    for (k, v) in memory() {
        if k == exe && is_dir(&v) {
            *start = v;
        }
    }
}
/// antes de fechar: o foco volta para o programa que pediu (o diálogo original dele, se ainda está aberto)
fn hand_back() {
    let owner = s().pick.owner;
    unsafe {
        if owner.0.is_null() || !IsWindow(owner).as_bool() {
            return;
        }
        struct F {
            owner: HWND,
            dlg: HWND,
        }
        let mut f = F { owner, dlg: HWND::default() };
        unsafe extern "system" fn cb(w: HWND, l: LPARAM) -> BOOL {
            let f = &mut *(l.0 as *mut F);
            if GetWindow(w, GW_OWNER).unwrap_or_default() != f.owner || !IsWindowEnabled(w).as_bool() {
                return TRUE;
            }
            let mut cls = [0u16; 16];
            let n = GetClassNameW(w, &mut cls);
            if String::from_utf16_lossy(&cls[..n as usize]) != "#32770" {
                return TRUE;
            }
            f.dlg = w;
            FALSE
        }
        let _ = EnumWindows(Some(cb), LPARAM(&mut f as *mut F as isize));
        let target = if f.dlg.0.is_null() { owner } else { f.dlg };
        let _ = SetForegroundWindow(target); // primeiro o foco (ainda somos a janela da frente)...
        let _ = ShowWindow(s().hwnd, SW_HIDE); // ...depois some, sem outra janela pular na frente
    }
}
fn close() {
    unsafe {
        let _ = DestroyWindow(s().hwnd);
    }
}
fn finish(paths: &[String]) {
    if !s().pick.result.is_empty() {
        let mut l: Vec<String> = paths.to_vec();
        l.push(format!("tipo={}", s().pick.type_));
        app2d::write_lines(std::path::Path::new(&s().pick.result), &l);
    }
    s().exit_code = 0;
    remember();
    crate::opcoes::save_options();
    hand_back();
    close();
}
pub fn picker_cancel() {
    s().exit_code = 1;
    crate::opcoes::save_options();
    hand_back();
    close();
}
fn beep() {
    unsafe {
        let _ = MessageBeep(MB_ICONWARNING);
    }
}
/// Um caminho digitado ou colado no campo do nome (issue #450), como na barra de endereço do Windows:
///  - pasta que existe: vai para ela (o nome que estava no campo fica);
///  - salvar com "pasta\nome": vai para a pasta e o nome fica só "nome" (`aceitar`: já salva);
///  - abrir um arquivo que existe: abre ele.
/// Devolve false quando o texto não é um caminho (aí é só um nome).
pub fn vai_para_caminho(texto: &str, aceitar: bool) -> bool {
    let mut t = texto.trim().to_string();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t = t[1..t.len() - 1].to_string();
    }
    let parece = t.contains('\\') || t.contains('/') || t.starts_with('%') || t.starts_with('~') || (t.len() >= 2 && t.as_bytes()[1] == b':');
    if t.is_empty() || t.contains('\n') || t.len() > 1024 || !parece {
        return false;
    }
    t = crate::painel::go_expand(&t);
    // relativo: a partir da pasta aberta
    if !(t.len() >= 2 && t.as_bytes()[1] == b':') && !t.starts_with("\\\\") && !s().folder.is_empty() {
        t = join(&s().folder, t.trim_start_matches('\\'));
    }
    while t.chars().count() > 3 && t.ends_with('\\') {
        t.pop();
    }
    let p = std::path::Path::new(&t);
    if p.is_dir() {
        let nome = s().pick_name.string();
        navigate(&if t.len() == 2 { format!("{t}\\") } else { t.clone() }, true, "", false);
        // o nome volta para o campo, sem o caminho (se o campo era o próprio caminho, fica vazio)
        let resto = if nome.trim() == texto.trim() { String::new() } else { nome };
        s().pick_name.set_text(&resto, true);
        return true;
    }
    let k = t.rfind('\\').unwrap_or(0);
    let mut dir = t[..k].to_string();
    if dir.len() == 2 {
        dir.push('\\');
    }
    let leaf = t[k + 1..].to_string();
    if k == 0 || !std::path::Path::new(&dir).is_dir() || leaf.is_empty() {
        return false; // pasta que não existe: fica como nome (o Salvar avisa)
    }
    if s().pick.mode == 1 {
        navigate(&dir, true, "", false);
        s().pick_name.set_text(&leaf, false);
        if aceitar {
            picker_accept(-1);
        }
        return true;
    }
    if p.exists() && s().pick.mode == 0 {
        navigate(&dir, true, &leaf, false);
        if aceitar {
            finish(&[t]);
        }
        return true;
    }
    false
}
pub fn picker_accept(clicked: i32) {
    let mut out = Vec::new();
    if s().pick.mode == 1 {
        // salvar
        let mut name = s().pick_name.string().trim_end().to_string();
        if name.is_empty() || s().folder.is_empty() {
            beep();
            return;
        }
        // A extensão vem do tipo escolhido (como no Windows). O Ableton manda a extensão padrão "alp" até ao exportar WAV
        // ou salvar o .als: o arquivo virava "Nome.alp" e o Ableton ainda somava ".wav" ("Nome.alp.wav"). A extensão
        // padrão só vale com tipo sem extensão única.
        let padroes: Vec<String> = if s().pick.types.is_empty() {
            Vec::new()
        } else {
            let i = (s().pick.type_.max(0) as usize).min(s().pick.types.len() - 1);
            padroes_do_tipo(&s().pick.types[i].1)
        };
        let tipo_ext = padroes.iter().find(|p| p.len() > 2 && p.starts_with("*.") && !p[2..].contains(['*', '?'])).map(|p| p[2..].to_string()).unwrap_or_default();
        let padrao = s().pick.ext.clone();
        let quer = if tipo_ext.is_empty() { padrao.clone() } else { tipo_ext.clone() };
        // a extensão digitada (como o PathFindExtension do Windows: depois do último ponto do nome)
        let atual = name.rfind('.').filter(|&i| !name[i..].contains(['\\', '/', ' '])).map(|i| name[i..].to_string()).unwrap_or_default();
        let do_tipo = |e: &str| e.len() >= 2 && padroes.iter().any(|p| p == "*.*" || p == "*" || (p.len() > 2 && p[1..].eq_ignore_ascii_case(e)));
        if !quer.is_empty() {
            if !tipo_ext.is_empty() && !atual.is_empty() && !padrao.is_empty() && atual[1..].eq_ignore_ascii_case(&padrao) && !do_tipo(&atual) {
                name = format!("{}.{tipo_ext}", &name[..name.len() - atual.len()]); // "Nome.alp" com o tipo WAV: "Nome.wav"
            } else if atual.is_empty() || (!tipo_ext.is_empty() && !do_tipo(&atual)) {
                name = format!("{name}.{quer}");
            }
        }
        let path = join(&s().folder, &name);
        if s().pick.overwrite && std::path::Path::new(&path).exists() {
            let q = format!("“{name}{}", tr("” já existe. Deseja substituí-lo?"));
            if app2d::message_box(&q, &tr("Salvar"), MB_YESNO | MB_ICONWARNING) != IDYES {
                return;
            }
        }
        out.push(path);
    } else if clicked >= 0 {
        let e = s().items[clicked as usize].clone();
        if e.dir && s().pick.mode != 2 {
            navigate(&e.path, true, "", false);
            return;
        }
        // issue #173: duplo clique (ou Ctrl+O / Ctrl+↓, que abrem a seleção um por um e o 1º já fechava a janela) num
        // dos arquivos selecionados devolve todos eles, como no Windows; antes só voltava o clicado
        if s().pick.multi && e.sel {
            out = s().items.iter().filter(|x| x.sel && !x.dir).map(|x| x.path.clone()).collect();
        }
        if out.is_empty() {
            out.push(e.path);
        }
    } else {
        let m2 = s().pick.mode == 2;
        out = s().items.iter().filter(|e| e.sel && (if m2 { e.dir } else { !e.dir })).map(|e| e.path.clone()).collect();
        if out.is_empty() {
            let f = s().focus;
            if m2 && !s().folder.is_empty() {
                out.push(s().folder.clone()); // a pasta aberta
            } else if f >= 0 && s().items[f as usize].dir {
                let p = s().items[f as usize].path.clone();
                navigate(&p, true, "", false); // Enter numa pasta entra nela
                return;
            } else {
                beep();
                return;
            }
        }
        if !s().pick.multi {
            out.truncate(1);
        }
    }
    finish(&out);
}
/// duplo clique no campo de nome do Salvar: seleciona a palavra (não fecha o diálogo)
pub fn picker_name_dblclick(p: Ponto) -> bool {
    if !s().pick.on || s().pick.mode != 1 || !s().pick_name_focus || !inr(&name_rect(), p) {
        return false;
    }
    let tf = s().f.search.clone();
    s().pick_name.select_word(app2d::dw(), &tf, p);
    crate::invalidate();
    true
}
pub fn picker_click(p: Ponto) -> bool {
    if !s().pick.on {
        return false;
    }
    let (_, h) = client_dip();
    if p.y < h - s().lay.status_h || p.x < s().lay.sidebar_w {
        if s().pick_name_focus {
            s().pick_name_focus = false;
            crate::invalidate();
        }
        return false;
    }
    if inr(&ok_rect(), p) {
        picker_accept(-1);
    } else if inr(&cancel_rect(), p) {
        picker_cancel();
    } else if s().pick.mode == 1 && inr(&name_rect(), p) {
        s().pick_name_focus = true;
        s().search_focus = false;
        s().caret_on = true;
        crate::set_timer(crate::T_CARET, 530);
        let tf = s().f.search.clone();
        s().pick_name.click(app2d::dw(), &tf, p, false);
        unsafe { SetCapture(s().hwnd) }; // arrastar para selecionar texto no nome
        crate::invalidate();
    } else if !s().pick.types.is_empty() && s().pick.mode != 2 && inr(&type_rect(), p) {
        let items: Vec<Item> = s().pick.types.iter().enumerate().map(|(i, (a, b))| Item::new(format!("{a}  ({b})"), i as i32 + 1).checked(i as i32 == s().pick.type_)).collect();
        let tr_ = type_rect();
        let pt_ = app2d::to_screen(s().hwnd, (tr_.left * s().scale) as i32, (tr_.bottom * s().scale) as i32);
        let id = ctxmenu::show_items(s().hwnd, pt_, &items);
        if id > 0 {
            s().pick.type_ = id - 1;
            reload();
        }
    }
    true
}
/// ao clicar num arquivo no modo salvar, o nome vai para o campo (como no Mac)
pub fn picker_selection_changed() {
    let f = s().focus;
    if !s().pick.on || s().pick.mode != 1 || f < 0 || f as usize >= s().items.len() || s().items[f as usize].dir {
        return;
    }
    let n = s().items[f as usize].name.clone();
    s().pick_name.set_text(&n, false);
}

#[cfg(test)]
mod testes {
    use super::padroes_do_tipo;
    #[test]
    fn padroes_separados_por_ponto_e_virgula_espaco_e_virgula() {
        assert_eq!(padroes_do_tipo("*.png;*.jpg"), ["*.png", "*.jpg"]);
        assert_eq!(padroes_do_tipo("*.bmp *.tga  *.png"), ["*.bmp", "*.tga", "*.png"]);
        assert_eq!(padroes_do_tipo(" *.png , *.jpg ;*.gif"), ["*.png", "*.jpg", "*.gif"]);
        assert_eq!(padroes_do_tipo("*.*"), ["*.*"]);
        assert!(padroes_do_tipo(" ; ").is_empty());
    }
}
