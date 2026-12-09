//! "Sempre Abrir Com" (issue #478): o app escolhido para uma extensão no Finder fica guardado pelo próprio WacOS
//! (%APPDATA%\Shell\abrir-com.txt, uma linha por extensão: ".mp4<TAB>nome do app no Windows") e vale em todo duplo
//! clique no Finder, sem depender do "Sempre" do Windows (que não ficava valendo para quem relatou).
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Shell::*;
use comum::*;

fn arquivo() -> std::path::PathBuf {
    let d = std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Shell");
    let _ = std::fs::create_dir_all(&d);
    d.join("abrir-com.txt")
}
fn ler() -> Vec<(String, String)> {
    std::fs::read_to_string(arquivo())
        .unwrap_or_default()
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|l| l.split_once('\t').map(|(e, n)| (e.trim().to_lowercase(), n.trim().to_string())))
        .filter(|(e, n)| !e.is_empty() && !n.is_empty())
        .collect()
}
fn gravar(v: &[(String, String)]) {
    let s: String = v.iter().map(|(e, n)| format!("{e}\t{n}\n")).collect();
    let a = arquivo();
    let _ = ajustes::gravar_texto_atomico(&a, format!("\u{feff}{s}").as_bytes());
}
/// o app guardado para a extensão (".mp4"), se houver
pub fn escolhido(ext: &str) -> Option<String> {
    let e = ext.to_lowercase();
    ler().into_iter().find(|(x, _)| *x == e).map(|(_, n)| n)
}
pub fn guardar(ext: &str, nome: &str) {
    let _ = ajustes::com_trava(|| {
        let e = ext.to_lowercase();
        let mut v = ler();
        v.retain(|(x, _)| *x != e);
        v.push((e, nome.to_string()));
        gravar(&v);
    });
}
pub fn esquecer(ext: &str) {
    let _ = ajustes::com_trava(|| {
        let e = ext.to_lowercase();
        let mut v = ler();
        v.retain(|(x, _)| *x != e);
        gravar(&v);
    });
}
/// o "nome" de um app do Abrir Com (o caminho do .exe nos programas comuns, o AUMID nos da Loja): o que fica guardado
pub fn nome_de(h: &IAssocHandler) -> String {
    unsafe {
        let Ok(n) = h.GetName() else { return String::new() };
        let s = from_w(n.as_wide());
        CoTaskMemFree(Some(n.0 as *const _));
        s
    }
}
/// abre `path` com o app guardado para a extensão dele; false = não há escolha (ou o app não existe mais): o padrão
pub fn abrir(owner: HWND, path: &str, ext: &str) -> bool {
    let Some(nome) = escolhido(ext) else { return false };
    let ew = wz(ext);
    unsafe {
        let Ok(en) = SHAssocEnumHandlers(pc(&ew), ASSOC_FILTER_NONE) else { return false };
        loop {
            let mut h = [None];
            let mut got = 0u32;
            if en.Next(&mut h, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(h) = h[0].take() else { break };
            if nome_de(&h).eq_ignore_ascii_case(&nome) {
                if let Ok(d) = crate::shellmenu::get_ui_object::<comum::windows::Win32::System::Com::IDataObject>(owner, &[path.to_string()]) {
                    return h.Invoke(&d).is_ok();
                }
                return false;
            }
        }
    }
    false
}
