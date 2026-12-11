//! Atalhos de palavra-chave do Spotlight (como no Fluent Search): "kl" + Tab encerra um processo pelo nome, "yt" + Tab
//! pesquisa no YouTube... A pessoa escolhe a palavra e a ação em Ajustes > Spotlight. A lista fica no ajustes.txt
//! (spotlight_atalhos) como "kl=kill|yt=youtube|doc=url:https://site/busca?q={q}"; o Shell e o Ajustes usam este formato.
use crate::tr_pick;

pub const CHAVE: &str = "spotlight_atalhos";
pub const PADRAO: &str = "kl=kill|gg=google|yt=youtube|wiki=wiki|run=run|ai=siri";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Acao {
    Kill,
    Google,
    Youtube,
    Wiki,
    Url,
    Run,
    Siri,
    Apps,
    Files,
    Settings,
    Clipboard,
}
pub const ACOES: [Acao; 11] = [Acao::Kill, Acao::Google, Acao::Youtube, Acao::Wiki, Acao::Url, Acao::Run, Acao::Siri, Acao::Apps, Acao::Files, Acao::Settings, Acao::Clipboard];

impl Acao {
    pub fn id(self) -> &'static str {
        match self {
            Acao::Kill => "kill",
            Acao::Google => "google",
            Acao::Youtube => "youtube",
            Acao::Wiki => "wiki",
            Acao::Url => "url",
            Acao::Run => "run",
            Acao::Siri => "siri",
            Acao::Apps => "apps",
            Acao::Files => "files",
            Acao::Settings => "settings",
            Acao::Clipboard => "clipboard",
        }
    }
    pub fn from_id(s: &str) -> Option<Acao> {
        ACOES.iter().copied().find(|a| a.id() == s)
    }
    pub fn nome(self) -> String {
        match self {
            Acao::Kill => tr_pick("Encerrar processo", "Kill process"),
            Acao::Google => tr_pick("Pesquisar no Google", "Search Google"),
            Acao::Youtube => tr_pick("Pesquisar no YouTube", "Search YouTube"),
            Acao::Wiki => tr_pick("Pesquisar na Wikipédia", "Search Wikipedia"),
            Acao::Url => tr_pick("Pesquisar num site", "Search a website"),
            Acao::Run => tr_pick("Executar (como Win+R)", "Run (like Win+R)"),
            Acao::Siri => tr_pick("Perguntar à Siri", "Ask Siri"),
            Acao::Apps => tr_pick("Só apps", "Apps only"),
            Acao::Files => tr_pick("Só arquivos", "Files only"),
            Acao::Settings => tr_pick("Só ajustes", "Settings only"),
            Acao::Clipboard => tr_pick("Histórico da área de transferência", "Clipboard history"),
        }
    }
    /// a ação espera o texto digitado depois do Tab; as outras rodam no próprio Tab
    pub fn usa_texto(self) -> bool {
        !matches!(self, Acao::Apps | Acao::Files | Acao::Settings | Acao::Clipboard)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Atalho {
    pub palavra: String,
    pub acao: Acao,
    /// Url: o endereço, com {q} onde entra o texto
    pub arg: String,
}

/// uma palavra só, sem os separadores do formato
pub fn palavra_valida(p: &str) -> bool {
    let n = p.chars().count();
    (1..=16).contains(&n) && !p.chars().any(|c| c.is_whitespace() || c == '=' || c == '|')
}

pub fn ler(v: &str) -> Vec<Atalho> {
    let mut l: Vec<Atalho> = Vec::new();
    for item in v.split('|') {
        let Some((p, spec)) = item.split_once('=') else { continue };
        let palavra = p.trim().to_lowercase();
        let spec = spec.trim();
        if !palavra_valida(&palavra) || l.iter().any(|a| a.palavra == palavra) {
            continue;
        }
        let (acao, arg) = match spec.strip_prefix("url:") {
            Some(u) if !u.trim().is_empty() => (Acao::Url, u.trim().to_string()),
            Some(_) => continue,
            None => match Acao::from_id(spec) {
                Some(Acao::Url) | None => continue,
                Some(a) => (a, String::new()),
            },
        };
        l.push(Atalho { palavra, acao, arg });
    }
    l
}

pub fn gravar(l: &[Atalho]) -> String {
    l.iter()
        .map(|a| match a.acao {
            Acao::Url => format!("{}=url:{}", a.palavra, a.arg.replace('|', "%7C")),
            _ => format!("{}={}", a.palavra, a.acao.id()),
        })
        .collect::<Vec<_>>()
        .join("|")
}

/// o atalho que o texto do campo chama, se for um
pub fn achar<'a>(l: &'a [Atalho], q: &str) -> Option<&'a Atalho> {
    let q = q.trim().to_lowercase();
    l.iter().find(|a| a.palavra == q)
}

/// o endereço a abrir para as ações de pesquisa (q já codificado para URL)
pub fn url_para(a: &Atalho, q: &str) -> Option<String> {
    Some(match a.acao {
        Acao::Google => format!("https://www.google.com/search?q={q}"),
        Acao::Youtube => format!("https://www.youtube.com/results?search_query={q}"),
        Acao::Wiki => format!("https://{}.wikipedia.org/w/index.php?search={q}", tr_pick("pt", "en")),
        Acao::Url => {
            let base = if a.arg.contains("://") { a.arg.clone() } else { format!("https://{}", a.arg) };
            if base.contains("{q}") {
                base.replace("{q}", q)
            } else {
                format!("{base}{q}")
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn padrao_tem_kl() {
        let l = ler(PADRAO);
        assert_eq!(achar(&l, " KL ").map(|a| a.acao), Some(Acao::Kill));
        assert_eq!(l.len(), 6);
    }
    #[test]
    fn ida_e_volta() {
        let l = ler("kl=kill|doc=url:docs.rs/releases/search?query={q}|x=nada|bad word=google|kl=google|e=url:");
        assert_eq!(l.len(), 2);
        assert_eq!(l[1].acao, Acao::Url);
        assert_eq!(ler(&gravar(&l)), l);
        assert_eq!(url_para(&l[1], "serde").unwrap(), "https://docs.rs/releases/search?query=serde");
    }
    #[test]
    fn vazio_e_vazio() {
        assert!(ler("").is_empty());
    }
}
