//! Importar do Google Chrome: os perfis (Local State), os favoritos (Bookmarks, JSON), o histórico (History, SQLite)
//! e as extensões (a pasta Extensions do perfil, que o motor carrega como estão). Senhas e cookies o Chrome cifra
//! para ele mesmo (criptografia "app-bound" desde o Chrome 127): não dá para ler de fora.
//! O vínculo (dados::Vinculo) guarda de qual perfil do Chrome este perfil do Safari puxa, para sincronizar.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::dados::{self, Link};

#[derive(Clone, Debug)]
pub struct PerfilChrome {
    /// a pasta dentro de "User Data" (Default, Profile 1...)
    pub pasta: String,
    pub nome: String,
    pub email: String,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Resumo {
    pub favoritos: usize,
    pub historico: usize,
    pub extensoes: usize,
}

/// %LOCALAPPDATA%\Google\Chrome\User Data
pub fn raiz() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let r = base.join("Google").join("Chrome").join("User Data");
    r.is_dir().then_some(r)
}

pub fn instalado() -> bool {
    raiz().is_some()
}

fn ler_json(p: &Path) -> Option<Value> {
    let b = std::fs::read(p).ok()?;
    serde_json::from_slice(&b).ok()
}

/// os perfis do Chrome, na ordem do Local State
pub fn perfis() -> Vec<PerfilChrome> {
    let Some(r) = raiz() else { return Vec::new() };
    let mut v = Vec::new();
    if let Some(js) = ler_json(&r.join("Local State")) {
        if let Some(cache) = js.pointer("/profile/info_cache").and_then(|x| x.as_object()) {
            for (pasta, info) in cache {
                if !r.join(pasta).is_dir() {
                    continue;
                }
                let nome = info.get("name").and_then(|x| x.as_str()).unwrap_or(pasta).to_string();
                let email = info.get("user_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                v.push(PerfilChrome { pasta: pasta.clone(), nome, email });
            }
        }
    }
    if v.is_empty() && r.join("Default").is_dir() {
        v.push(PerfilChrome { pasta: "Default".into(), nome: "Default".into(), email: String::new() });
    }
    // Default primeiro, depois Profile 1, 2...
    v.sort_by_key(|p| if p.pasta == "Default" { 0 } else { p.pasta.trim_start_matches("Profile ").parse::<u32>().unwrap_or(999) + 1 });
    v
}

// ---------------------------------------------------------------- favoritos
fn juntar_nos(n: &Value, out: &mut Vec<Link>, pasta: &str, nivel: u32) {
    match n.get("type").and_then(|x| x.as_str()) {
        Some("url") => {
            let url = n.get("url").and_then(|x| x.as_str()).unwrap_or("");
            if url.starts_with("http") {
                let titulo = n.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                out.push(Link { titulo: if titulo.is_empty() { dados::dominio(url) } else { titulo }, url: url.to_string(), quando: 0, pasta: pasta.to_string(), ..Default::default() });
            }
        }
        _ => {
            // pastas de 1 nível (as de dentro ficam com o nome da de cima, como o Safari mostra)
            let nome = n.get("name").and_then(|x| x.as_str()).unwrap_or("");
            let p = if nivel == 1 && pasta.is_empty() { nome.to_string() } else { pasta.to_string() };
            if let Some(f) = n.get("children").and_then(|x| x.as_array()) {
                for c in f {
                    juntar_nos(c, out, &p, nivel + 1);
                }
            }
        }
    }
}
/// a barra de favoritos primeiro, depois "Outros favoritos" e os do celular (pastas achatadas)
pub fn favoritos(p: &PerfilChrome) -> Vec<Link> {
    let Some(r) = raiz() else { return Vec::new() };
    let Some(js) = ler_json(&r.join(&p.pasta).join("Bookmarks")) else { return Vec::new() };
    let mut v = Vec::new();
    for raiz_ in ["bookmark_bar", "other", "synced"] {
        if let Some(n) = js.pointer(&format!("/roots/{raiz_}")) {
            // a barra vira a raiz dos Favoritos; "Outros" e "Celular" viram pastas com o nome que o Chrome dá
            let pasta = if raiz_ == "bookmark_bar" { String::new() } else { n.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string() };
            juntar_nos(n, &mut v, &pasta, if raiz_ == "bookmark_bar" { 0 } else { 2 });
        }
    }
    v
}

// ---------------------------------------------------------------- histórico
/// Chrome conta microssegundos desde 1601
fn de_chrome(t: i64) -> i64 {
    t / 1_000_000 - 11_644_473_600
}
fn para_chrome(unix: i64) -> i64 {
    (unix + 11_644_473_600) * 1_000_000
}
/// as visitas desde `desde` (unix; 0 = as últimas 3000). O arquivo fica aberto pelo Chrome: lê uma cópia.
pub fn historico(p: &PerfilChrome, desde: i64) -> Vec<Link> {
    let Some(r) = raiz() else { return Vec::new() };
    let orig = r.join(&p.pasta).join("History");
    let tmp = std::env::temp_dir().join(format!("wacos-safari-chrome-{}.db", std::process::id()));
    if std::fs::copy(&orig, &tmp).is_err() {
        return Vec::new();
    }
    let mut v = Vec::new();
    if let Ok(db) = rusqlite::Connection::open_with_flags(&tmp, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) {
        let sql = "SELECT url, title, last_visit_time FROM urls WHERE hidden = 0 AND last_visit_time > ?1 ORDER BY last_visit_time DESC LIMIT 3000";
        if let Ok(mut st) = db.prepare(sql) {
            let lim = if desde > 0 { para_chrome(desde) } else { 0 };
            if let Ok(linhas) = st.query_map([lim], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, i64>(2)?))) {
                for (url, titulo, t) in linhas.flatten() {
                    if url.starts_with("http") {
                        v.push(Link { titulo: titulo.unwrap_or_default(), url, quando: de_chrome(t), ..Default::default() });
                    }
                }
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    v
}

// ---------------------------------------------------------------- extensões
/// extensões que o Chrome põe sozinho em todo perfil (não são do usuário)
const DO_CHROME: &[&str] = &["nmmhkkegccagdldgiimedpiccmgmieda", "ghbmnnjooekpmoecnnnilnnbdlolhkhi", "pjkljhegncpnkpknbcohdijeoejaedia", "apdfllckaahabafndbhieahigkjlhalf", "blpcfgokakmgnkcojhhkbfbldkacnbeo", "aohghmighlieiainnegkcijnfilokake", "felcaaldnbdncclmgdcncolpebgiejap", "aapocclcgogkmnckokdopfmhonfmgoek"];

/// as pastas das extensões instaladas no perfil (a versão mais nova de cada; sem temas e sem as do próprio Chrome)
pub fn extensoes(p: &PerfilChrome) -> Vec<(String, PathBuf)> {
    let Some(r) = raiz() else { return Vec::new() };
    let base = r.join(&p.pasta).join("Extensions");
    let mut v = Vec::new();
    let Ok(rd) = std::fs::read_dir(&base) else { return v };
    for e in rd.flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        if id.len() != 32 || DO_CHROME.contains(&id.as_str()) {
            continue;
        }
        let mut versoes: Vec<PathBuf> = std::fs::read_dir(e.path()).map(|r| r.flatten().map(|x| x.path()).filter(|x| x.join("manifest.json").is_file()).collect()).unwrap_or_default();
        versoes.sort_by_key(|x| x.file_name().map(|n| n.to_string_lossy().split(['.', '_']).map(|k| k.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>()).unwrap_or_default());
        let Some(pasta) = versoes.pop() else { continue };
        let Some(m) = ler_json(&pasta.join("manifest.json")) else { continue };
        if m.get("theme").is_some() {
            continue;
        }
        v.push((id, pasta));
    }
    v
}

/// copia a pasta inteira (a extensão fica com o Safari mesmo que o Chrome a atualize ou apague)
pub fn copiar_pasta(de: &Path, para: &Path) -> bool {
    if std::fs::create_dir_all(para).is_err() {
        return false;
    }
    let Ok(rd) = std::fs::read_dir(de) else { return false };
    for e in rd.flatten() {
        // a assinatura da loja: uma extensão carregada de pasta não pode ter "_metadata"
        if e.file_name() == "_metadata" {
            continue;
        }
        let alvo = para.join(e.file_name());
        let ok = if e.path().is_dir() { copiar_pasta(&e.path(), &alvo) } else { std::fs::copy(e.path(), &alvo).is_ok() };
        if !ok {
            return false;
        }
    }
    true
}

/// importa o perfil do Chrome para o perfil `destino` do Safari. As extensões vão para a fila do perfil (o motor
/// só instala com o perfil aberto): a janela desse perfil instala ao abrir. Grava o vínculo para sincronizar.
pub fn importar(p: &PerfilChrome, destino: &str, favs: bool, hist: bool, exts: bool) -> Resumo {
    let mut r = Resumo::default();
    let fv = if favs { favoritos(p) } else { Vec::new() };
    let hv = if hist { historico(p, 0) } else { Vec::new() };
    let ev = if exts { extensoes(p) } else { Vec::new() };
    dados::com_perfil(destino, || {
        if favs {
            r.favoritos = dados::juntar_favoritos(&fv);
        }
        if hist {
            r.historico = dados::juntar_historico(&hv);
        }
        if exts {
            let ja: Vec<String> = crate::extensoes::ids_instalados();
            let mut pend = dados::extensoes_pendentes();
            for (id, pasta) in &ev {
                if ja.contains(id) {
                    continue;
                }
                let alvo = crate::extensoes::pasta_ext(destino).join(id);
                if alvo.join("manifest.json").is_file() || copiar_pasta(pasta, &alvo) {
                    let s = alvo.to_string_lossy().into_owned();
                    if !pend.contains(&s) {
                        pend.push(s);
                        r.extensoes += 1;
                    }
                }
            }
            dados::salvar_extensoes_pendentes(&pend);
        }
        let mut v = dados::vinculo();
        v.pasta = p.pasta.clone();
        v.nome = p.nome.clone();
        v.ultimo = dados::agora();
        v.favoritos = favs || v.favoritos;
        v.historico = hist || v.historico;
        v.extensoes = exts || v.extensoes;
        dados::salvar_vinculo(&v);
    });
    r
}

/// sincroniza o perfil atual com o perfil do Chrome vinculado: favoritos novos, visitas desde a última vez e
/// extensões novas. Nada é apagado no Safari.
pub fn sincronizar() -> Option<Resumo> {
    let v = dados::vinculo();
    if v.pasta.is_empty() {
        return None;
    }
    let p = perfis().into_iter().find(|x| x.pasta == v.pasta)?;
    let mut r = Resumo::default();
    if v.favoritos {
        r.favoritos = dados::juntar_favoritos(&favoritos(&p));
    }
    if v.historico {
        r.historico = dados::juntar_historico(&historico(&p, v.ultimo.saturating_sub(60)));
    }
    if v.extensoes {
        let ja: Vec<String> = crate::extensoes::ids_instalados();
        let mut pend = dados::extensoes_pendentes();
        let destino = dados::perfil_atual();
        for (id, pasta) in extensoes(&p) {
            if ja.contains(&id) {
                continue;
            }
            let alvo = crate::extensoes::pasta_ext(&destino).join(&id);
            let s = alvo.to_string_lossy().into_owned();
            if pend.contains(&s) {
                continue;
            }
            if alvo.join("manifest.json").is_file() || copiar_pasta(&pasta, &alvo) {
                pend.push(s);
                r.extensoes += 1;
            }
        }
        dados::salvar_extensoes_pendentes(&pend);
    }
    let mut v2 = v;
    v2.ultimo = dados::agora();
    dados::salvar_vinculo(&v2);
    Some(r)
}
