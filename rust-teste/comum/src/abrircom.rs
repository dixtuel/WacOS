//! "Sempre Abrir Com" (issue #478): o app escolhido para uma extensão no Finder fica guardado pelo próprio WacOS
//! (%APPDATA%\Shell\abrir-com.txt, uma linha por extensão: ".mp4<TAB>nome do app no Windows") e vale em todo duplo
//! clique no Finder, sem depender do "Sempre" do Windows (que não ficava valendo para quem relatou).
use crate::{ajustes, data_path, from_w, pc, wz};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;

fn arquivo() -> std::path::PathBuf {
    data_path("abrir-com.txt")
}

pub fn versao() -> Option<std::time::SystemTime> {
    arquivo().metadata().ok()?.modified().ok()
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
/// Só um handler registrado para a extensão pode ser usado. Uma escolha
/// antiga de um programa desinstalado devolve o controle ao Windows.
fn handler(ext: &str) -> Option<IAssocHandler> {
    let nome = escolhido(ext)?;
    let ew = wz(ext);
    unsafe {
        let en = SHAssocEnumHandlers(pc(&ew), ASSOC_FILTER_NONE).ok()?;
        loop {
            let mut h = [None];
            let mut got = 0u32;
            if en.Next(&mut h, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(h) = h[0].take() else { break };
            if nome_de(&h).eq_ignore_ascii_case(&nome) {
                return Some(h);
            }
        }
    }
    None
}

pub fn abrir(owner: HWND, path: &str, ext: &str) -> bool {
    let Some(h) = handler(ext) else { return false };
    let Ok(d) = crate::ctxmenu::get_ui_object::<IDataObject>(owner, &[path.to_owned()]) else { return false };
    unsafe { h.Invoke(&d).is_ok() }
}

#[derive(Clone, Default)]
pub struct Associacao {
    pub nome: String,
    /// O ícone do app para uma escolha explícita ou um documento de texto.
    /// Nos demais casos, use o ícone do tipo de arquivo.
    pub icone: Option<String>,
}

pub fn consultar(ext: &str) -> Associacao {
    if !ext.starts_with('.') || ext.len() < 2 { return Associacao::default(); }
    // O Finder solicita centenas de miniaturas em várias threads. Guarde
    // só strings, nunca os objetos COM, e observe as trocas feitas pelo Finder.
    use std::{collections::HashMap, sync::{LazyLock, Mutex}, time::Instant};
    type Cache = HashMap<String, (Option<std::time::SystemTime>, Instant, Associacao)>;
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
    let version = versao();
    let key = ext.to_lowercase();
    if let Some((v, t, a)) = CACHE.lock().unwrap().get(&key) {
        if *v == version && t.elapsed().as_secs() < 30 { return a.clone(); }
    }
    let assoc = resolver(&key);
    let mut cache = CACHE.lock().unwrap();
    if cache.len() >= 512 { cache.clear(); }
    cache.insert(key, (version, Instant::now(), assoc.clone()));
    assoc
}

fn resolver(ext: &str) -> Associacao {
    unsafe {
        if let Some(h) = handler(ext) {
            let id = nome_de(&h);
            let nome = h.GetUIName().map(|p| {
                let s = from_w(p.as_wide());
                CoTaskMemFree(Some(p.0 as *const _));
                s
            }).unwrap_or_else(|_| id.clone());
            let icone = if std::path::Path::new(&id).is_absolute() {
                Some(id)
            } else if id.contains('!') {
                Some(format!("shell:AppsFolder\\{id}"))
            } else { None };
            return Associacao { nome, icone };
        }
        let ew = wz(ext);
        let query = |kind| {
            let mut buf = [0u16; 512];
            let mut n = buf.len() as u32;
            let hr = AssocQueryStringW(ASSOCF_INIT_IGNOREUNKNOWN, kind, pc(&ew), PCWSTR::null(), PWSTR(buf.as_mut_ptr()), &mut n);
            (hr.is_ok() && buf[0] != 0 && n <= buf.len() as u32).then(|| from_w(&buf))
        };
        let Some(nome) = query(ASSOCSTR_FRIENDLYAPPNAME) else { return Associacao::default() };
        // Muitos editores registram a mesma folha branca para todos os textos.
        let mut icone = None;
        if matches!(ext, ".txt" | ".log" | ".ini" | ".md" | ".json" | ".xml" | ".yaml" | ".yml" | ".cfg") {
            icone = query(ASSOCSTR_APPID).filter(|id| id.contains('!')).map(|id| format!("shell:AppsFolder\\{id}"))
                .or_else(|| query(ASSOCSTR_EXECUTABLE).filter(|exe| std::path::Path::new(exe).is_absolute()));
        }
        Associacao { nome, icone }
    }
}

/// Na grade, documentos devem identificar o editor mesmo quando existe
/// uma miniatura da primeira página. As prévias grandes continuam intactas.
pub fn icone_primeiro(ext: &str) -> bool {
    matches!(ext, "doc" | "docx" | "docm" | "dot" | "dotx" | "odt" | "rtf" | "txt" |
        "xls" | "xlsx" | "xlsm" | "xlsb" | "ods" | "csv" | "ppt" | "pptx" | "pptm" |
        "pps" | "ppsx" | "odp" | "pdf" | "rdp")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_grid_keeps_media_previews() {
        for ext in ["doc", "docx", "xls", "xlsx", "pptx", "pdf", "txt", "rdp", "csv"] {
            assert!(icone_primeiro(ext));
        }
        for ext in ["png", "jpg", "mp4", "webm", "unknown", ""] {
            assert!(!icone_primeiro(ext));
        }
        assert!(consultar("").nome.is_empty() && consultar(".").icone.is_none());
    }

    #[test]
    fn saved_handler_and_missing_app_fallback() {
        use std::{env, fs, process};
        let Some(root) = env::var_os("WACOS_TEST_ASSOC") else {
            let tmp = env::temp_dir().join(format!("wacos-assoc-{}", process::id()));
            fs::create_dir(&tmp).unwrap();
            let status = process::Command::new(env::current_exe().unwrap())
                .args(["--exact", "abrircom::tests::saved_handler_and_missing_app_fallback", "--nocapture"])
                .env("APPDATA", &tmp).env("WACOS_TEST_ASSOC", &tmp).status().unwrap();
            assert!(status.success());
            fs::remove_dir_all(tmp).unwrap();
            return;
        };
        assert_eq!(env::var_os("APPDATA").as_ref(), Some(&root));
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let original = consultar(".txt").nome;
            guardar(".TXT", "WacOS-test-missing-handler");
            assert_eq!(escolhido(".txt").as_deref(), Some("WacOS-test-missing-handler"));
            assert!(handler(".txt").is_none());
            assert_eq!(consultar(".txt").nome, original);
            // Procura um aplicativo de verdade sem abrir qualquer arquivo.
            if let Ok(en) = SHAssocEnumHandlers(pc(&wz(".txt")), ASSOC_FILTER_NONE) {
                let mut h = [None];
                let mut got = 0;
                let _ = en.Next(&mut h, Some(&mut got));
                if let Some(h) = h[0].take() {
                    let id = nome_de(&h);
                    if !id.is_empty() {
                        guardar(".txt", &id);
                        assert_eq!(nome_de(&handler(".txt").unwrap()), id);
                        assert!(!consultar(".TXT").nome.is_empty());
                    }
                }
            }
            esquecer(".txt");
            assert!(escolhido(".txt").is_none());
            assert_eq!(consultar(".txt").nome, original);
            CoUninitialize();
        }
    }
}
