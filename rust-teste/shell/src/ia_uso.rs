//! Uso de IA na barra de menus (ajuste `barra_ia`, desligado por padrão): quanto o Claude Code, o Codex e o
//! Antigravity estão gastando, lido dos logs deles no próprio PC.
//!
//! - Claude Code: `%USERPROFILE%\.claude\projects\**\*.jsonl`, uma linha por mensagem da API com `message.usage`. A
//!   mesma mensagem em vários blocos repete o uso: conta uma vez por `message.id` + `requestId`. Tokens = entrada +
//!   escrita no cache + saída (a leitura do cache é barata e encobriria o resto). O Claude Code não grava o limite, e
//!   nada aqui pergunta a ninguém: o Claude fica sem porcentagem, só com os tokens. Os blocos de 5 h seguem o ccusage:
//!   começam na hora da primeira mensagem e duram 5 h.
//! - Codex: `%USERPROFILE%\.codex\sessions\**\*.jsonl`, linhas `token_count` com o uso da vez e os limites do próprio
//!   servidor (`rate_limits`: porcentagem usada, janela, quando zera). Tokens = entrada fora do cache + saída.
//! - Antigravity: `%USERPROFILE%\.gemini\antigravity\brain\<id>\.system_generated\logs\transcript.jsonl`, linhas com
//!   `input_tokens` / `output_tokens` e `created_at`. Assim como o Claude Code, não grava limites nos logs locais e
//!   fica só com os tokens (sem consultar daemon nem credenciais).
//!
//! Uma thread relê a cada 10 s (30 s na bateria), só o que foi acrescentado desde a última vez (posição por arquivo), e só
//! com o ajuste ligado (desligado, a thread termina); guarda 7 dias de eventos e publica um `Resumo` que a barra e o
//! painel leem. Só arquivos locais são lidos: nada vai para a rede.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use comum::tr;
use serde_json::Value;

use crate::shell;

const GUARDA_S: i64 = 7 * 86400;
const BLOCO_S: i64 = 5 * 3600;
/// passadas entre duas varreduras completas das pastas de logs (entre elas só os logs recentes são relidos)
const VARRER_A_CADA: u32 = 6;

#[derive(Clone, Default)]
pub struct Limite {
    /// o nome em português ("Limite de 5 horas", "Limite semanal"…), traduzido ao desenhar; %1 vira `n`
    pub rotulo: &'static str,
    pub n: i64,
    pub usado: f64,
    /// segundos desde 1970; 0 = sem data
    pub zera_em: i64,
    /// pontos percentuais gastos nos últimos 5 / 30 minutos
    pub d5: f64,
    pub d30: f64,
}
impl Limite {
    pub fn nome(&self) -> String {
        tr(self.rotulo).replace("%1", &self.n.to_string())
    }
}

#[derive(Clone, Default)]
pub struct Provedor {
    pub nome: &'static str,
    /// segundos desde 1970 do evento mais novo
    pub ultimo: i64,
    /// tokens nos últimos 5 / 30 minutos
    pub tok5: u64,
    pub tok30: u64,
    pub hoje: u64,
    /// Claude: o bloco de 5 h atual (início, tokens)
    pub bloco: Option<(i64, u64)>,
    pub limites: Vec<Limite>,
    pub plano: Option<String>,
    /// tokens por hora, do mais antigo ao mais novo; o último é a hora atual
    pub por_hora: [u64; 24],
}
impl Provedor {
    pub fn taxa5(&self) -> f64 {
        self.tok5 as f64 / 300.0
    }
    pub fn taxa30(&self) -> f64 {
        self.tok30 as f64 / 1800.0
    }
    /// o limite mais perto de acabar
    pub fn pior(&self) -> Option<&Limite> {
        self.limites.iter().max_by(|a, b| a.usado.total_cmp(&b.usado))
    }
}

/// uma sessão de um agente (uma conversa do Claude Code com os subagentes dela, ou uma conversa do Codex)
#[derive(Clone, Default)]
pub struct Sessao {
    pub provedor: &'static str,
    /// o título dado pelo próprio agente, senão a pasta do projeto
    pub titulo: String,
    pub projeto: String,
    pub modelo: Option<String>,
    pub ramo: Option<String>,
    pub ultimo: i64,
    pub tok5: u64,
    pub tok30: u64,
    /// tokens dos últimos 7 dias
    pub total: u64,
}
impl Sessao {
    pub fn taxa5(&self) -> f64 {
        self.tok5 as f64 / 300.0
    }
}

#[derive(Clone, Default)]
pub struct Resumo {
    pub agora: i64,
    pub claude: Option<Provedor>,
    pub codex: Option<Provedor>,
    pub antigravity: Option<Provedor>,
    /// sessões com tokens nos últimos 30 minutos, a mais nova primeiro
    pub sessoes: Vec<Sessao>,
}
impl Resumo {
    pub fn provedores(&self) -> impl Iterator<Item = &Provedor> {
        self.claude.iter().chain(self.codex.iter()).chain(self.antigravity.iter())
    }
    pub fn taxa5(&self) -> f64 {
        self.provedores().map(|p| p.taxa5()).sum()
    }
    pub fn taxa30(&self) -> f64 {
        self.provedores().map(|p| p.taxa30()).sum()
    }
    /// a maior porcentagem usada entre todos os limites conhecidos
    pub fn pior_pct(&self) -> Option<f64> {
        self.provedores().filter_map(|p| p.pior().map(|l| l.usado)).reduce(f64::max)
    }
    /// o maior uso entre os limites com este nome (de qualquer provedor)
    pub fn cota(&self, rotulo: &str) -> Option<f64> {
        self.provedores().flat_map(|p| p.limites.iter()).filter(|l| l.rotulo == rotulo).map(|l| l.usado).reduce(f64::max)
    }
    /// o que a barra mostra só muda com isto
    fn chave(&self) -> (u64, u64, u64, i64, usize, bool) {
        let pct = self.pior_pct().map(|p| (p * 10.0) as u64).unwrap_or(u64::MAX);
        let hoje: u64 = self.provedores().map(|p| p.hoje).sum();
        (self.taxa5().round() as u64, pct, hoje, self.agora / 60, self.sessoes.len(), self.provedores().next().is_some())
    }
}

pub const ROT_5H: &str = "Limite de 5 horas";
pub const ROT_SEMANA: &str = "Limite semanal";

static RESUMO: Mutex<Option<Arc<Resumo>>> = Mutex::new(None);
static GERACAO: AtomicU64 = AtomicU64::new(0);
static VIVA: AtomicBool = AtomicBool::new(false);

pub fn ligado() -> bool {
    shell::setting("barra_ia", "0") == "1"
}
/// o último resumo (None antes da primeira leitura ou com o ajuste desligado)
pub fn resumo() -> Option<Arc<Resumo>> {
    if !ligado() {
        return None;
    }
    start();
    RESUMO.lock().unwrap().clone()
}
/// sobe a cada resumo publicado
pub fn geracao() -> u64 {
    GERACAO.load(Ordering::Relaxed)
}
/// sobe a thread (uma vez, na primeira vez que a barra pede o resumo com o ajuste ligado)
pub fn start() {
    if VIVA.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let mut e: Option<Estado> = None;
        let mut ultima = None;
        loop {
            if !ligado() {
                // desligado: nada é lido, a memória dos eventos é solta e a thread termina (a barra a sobe de novo
                // quando o ajuste voltar a ser ligado)
                *RESUMO.lock().unwrap() = None;
                VIVA.store(false, Ordering::SeqCst);
                return;
            } else if !crate::jogo::vidro_pausado() {
                let r = e.get_or_insert_with(Estado::novo).passada();
                let k = r.chave();
                *RESUMO.lock().unwrap() = Some(Arc::new(r));
                GERACAO.fetch_add(1, Ordering::Relaxed);
                if Some(k) != ultima {
                    ultima = Some(k);
                    crate::menubar::update_async();
                }
            }
            // na bateria, lê menos vezes
            std::thread::sleep(Duration::from_secs(if na_bateria() { 30 } else { 10 }));
        }
    });
}
fn na_bateria() -> bool {
    use comum::windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut ps = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut ps).is_ok() && ps.ACLineStatus == 0 }
}

// ================= hora
pub fn agora() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
/// "2026-12-06T10:20:30.123Z" (ou com +03:00) em segundos desde 1970
fn iso(s: &str) -> Option<i64> {
    if s.len() < 19 {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let mut t = (era * 146097 + doe - 719468) * 86400 + h * 3600 + mi * 60 + se;
    if let Some(tz) = s.get(19..).map(|r| r.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit())) {
        if let (Some(sinal), Some(hh), Some(mm)) = (tz.chars().next(), tz.get(1..3), tz.get(4..6)) {
            if sinal == '+' || sinal == '-' {
                let off = hh.parse::<i64>().ok()? * 3600 + mm.parse::<i64>().ok()? * 60;
                t -= if sinal == '+' { off } else { -off };
            }
        }
    }
    Some(t)
}
/// segundos que o fuso local está à frente do UTC
fn fuso() -> i64 {
    use comum::windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tz = TIME_ZONE_INFORMATION::default();
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { tz.StandardBias };
    -(bias as i64) * 60
}

// ================= leitura
/// um relato de limite (do próprio Codex)
#[derive(Clone, Copy)]
struct Amostra {
    ts: i64,
    /// qual janela daquele provedor (0 = a principal, de 5 horas; 1 = a semanal…)
    vaga: u8,
    /// nome fixo; vazio = o nome sai da janela
    rotulo: &'static str,
    usado: f64,
    janela_min: i64,
    zera_em: i64,
}

#[derive(Default)]
struct EstSessao {
    titulo: Option<String>,
    /// renomeada pela pessoa (o título dela vale mais que o do agente)
    proprio: bool,
    cwd: Option<String>,
    modelo: Option<String>,
    ramo: Option<String>,
    /// (ts, tokens) dos últimos 30 minutos
    recentes: Vec<(i64, u64)>,
    /// (ts, tokens) para o total de 7 dias
    total: Vec<(i64, u64)>,
    ultimo: i64,
}
impl EstSessao {
    fn soma(&mut self, ts: i64, tok: u64) {
        self.recentes.push((ts, tok));
        self.total.push((ts, tok));
        self.ultimo = self.ultimo.max(ts);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fonte {
    Claude,
    Codex,
    Antigravity,
}

struct Estado {
    casa: PathBuf,
    /// chave "c:<sessionId>" (Claude) / "x:<id da conversa>" (Codex) / "a:<id da conversa>" (Antigravity)
    sessoes: HashMap<String, EstSessao>,
    /// arquivo do Codex -> o id da conversa (da linha session_meta)
    codex_ids: HashMap<PathBuf, String>,
    codex_titulos: HashMap<String, String>,
    pos: HashMap<PathBuf, u64>,
    claude: Vec<(i64, u64)>,
    claude_ids: HashSet<String>,
    codex: Vec<(i64, u64)>,
    /// o último total de cada arquivo do Codex, para não contar a mesma linha repetida
    codex_total: HashMap<PathBuf, u64>,
    antigravity: Vec<(i64, u64)>,
    rl: Vec<Amostra>,
    codex_plano: Option<String>,
    /// passadas desde a última varredura completa
    desde_varrer: u32,
    /// logs escritos na hora antes da última varredura, relidos a cada passada até a próxima
    quentes: Vec<(PathBuf, Fonte)>,
}
impl Estado {
    fn novo() -> Estado {
        Estado {
            casa: std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default(),
            sessoes: HashMap::new(),
            codex_ids: HashMap::new(),
            codex_titulos: HashMap::new(),
            pos: HashMap::new(),
            claude: Vec::new(),
            claude_ids: HashSet::new(),
            codex: Vec::new(),
            codex_total: HashMap::new(),
            antigravity: Vec::new(),
            rl: Vec::new(),
            codex_plano: None,
            desde_varrer: u32::MAX,
            quentes: Vec::new(),
        }
    }
    fn passada(&mut self) -> Resumo {
        let agora = agora();
        let desde = SystemTime::now() - Duration::from_secs(GUARDA_S as u64);
        let dir_claude = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| self.casa.join(".claude")).join("projects");
        let dir_codex = std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| self.casa.join(".codex")).join("sessions");
        let dir_agy = self.casa.join(".gemini").join("antigravity").join("brain");
        let (tem_claude, tem_codex, tem_agy) = (dir_claude.is_dir(), dir_codex.is_dir(), dir_agy.is_dir());
        // varrer as pastas (centenas de projetos, quase todos só com memory/) custa caro: a varredura completa, que
        // acha os logs novos, roda a cada VARRER_A_CADA passadas; entre elas só os logs escritos há pouco são relidos
        self.desde_varrer = self.desde_varrer.saturating_add(1);
        let indice = dir_codex.with_file_name("session_index.jsonl");
        if self.desde_varrer >= VARRER_A_CADA {
            self.desde_varrer = 0;
            self.quentes.clear();
            let recente = SystemTime::now() - Duration::from_secs(3600);
            let mut vivos: HashSet<PathBuf> = HashSet::new();
            for (dir, fonte) in [(&dir_claude, Fonte::Claude), (&dir_codex, Fonte::Codex)] {
                let mut v = Vec::new();
                andar(dir, desde, &mut v);
                for (p, t) in v {
                    self.ler(&p, fonte);
                    if t >= recente {
                        self.quentes.push((p.clone(), fonte));
                    }
                    vivos.insert(p);
                }
            }
            if tem_agy {
                let mut v = Vec::new();
                andar_antigravity(&dir_agy, desde, &mut v);
                for (p, t) in v {
                    self.ler(&p, Fonte::Antigravity);
                    if t >= recente {
                        self.quentes.push((p.clone(), Fonte::Antigravity));
                    }
                    vivos.insert(p);
                }
            }
            // logs parados antes da janela guardada não têm mais nada contado: esquecê-los (se voltarem a ser
            // escritos, são lidos do começo e as linhas velhas ficam fora da janela)
            self.pos.retain(|p, _| vivos.contains(p) || *p == indice);
            self.codex_total.retain(|p, _| vivos.contains(p));
            self.codex_ids.retain(|p, _| vivos.contains(p));
        } else {
            for (p, fonte) in std::mem::take(&mut self.quentes) {
                self.ler(&p, fonte);
                self.quentes.push((p, fonte));
            }
        }
        self.ler_titulos_codex(&indice);

        let corte = agora - GUARDA_S;
        self.claude.retain(|e| e.0 >= corte);
        self.codex.retain(|e| e.0 >= corte);
        self.antigravity.retain(|e| e.0 >= corte);
        self.rl.retain(|e| e.ts >= corte);
        if self.claude_ids.len() > 200_000 {
            self.claude_ids.clear(); // os ids velhos só serviriam para linhas relidas, e as posições já evitam isso
        }
        self.claude.sort_unstable_by_key(|e| e.0);
        self.codex.sort_unstable_by_key(|e| e.0);
        self.antigravity.sort_unstable_by_key(|e| e.0);
        self.rl.sort_unstable_by_key(|e| e.ts);

        let off = fuso();
        let mut r = Resumo { agora, ..Default::default() };
        self.sessoes.retain(|_, st| st.ultimo >= corte || st.ultimo == 0);
        for (chave, st) in self.sessoes.iter_mut() {
            st.recentes.retain(|e| e.0 >= agora - 1800);
            st.total.retain(|e| e.0 >= corte);
            if st.recentes.is_empty() {
                continue;
            }
            let (provedor_nome, titulo) = if let Some(id) = chave.strip_prefix("x:") {
                ("Codex", self.codex_titulos.get(id).cloned())
            } else if chave.starts_with("a:") {
                ("Antigravity", st.titulo.clone())
            } else {
                ("Claude Code", st.titulo.clone())
            };
            let projeto = st.cwd.as_deref().map(nome_da_pasta).unwrap_or_default();
            r.sessoes.push(Sessao {
                provedor: provedor_nome,
                titulo: titulo.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| if projeto.is_empty() { tr("Sessão") } else { projeto.clone() }),
                projeto,
                modelo: st.modelo.clone(),
                ramo: st.ramo.clone(),
                ultimo: st.ultimo,
                tok5: st.recentes.iter().filter(|e| e.0 >= agora - 300).map(|e| e.1).sum(),
                tok30: st.recentes.iter().map(|e| e.1).sum(),
                total: st.total.iter().map(|e| e.1).sum(),
            });
        }
        r.sessoes.sort_by(|a, b| b.ultimo.cmp(&a.ultimo));
        if tem_claude && !self.claude.is_empty() {
            // sem o bloco de 5 horas: só os registros deste PC entram na conta (a mesma conta usada em outro lugar
            // não aparece), então o "termina em" saía errado. Ficam 5 min, 30 min e hoje, que são deste PC mesmo
            r.claude = Some(provedor("Claude Code", &self.claude, agora, off));
        }
        if tem_codex && (!self.codex.is_empty() || !self.rl.is_empty()) {
            let mut p = provedor("Codex", &self.codex, agora, off);
            p.limites = limites(&self.rl, agora);
            p.plano = self.codex_plano.clone();
            r.codex = Some(p);
        }
        if tem_agy && !self.antigravity.is_empty() {
            let mut p = provedor("Antigravity", &self.antigravity, agora, off);
            p.bloco = bloco_atual(&self.antigravity, agora);
            r.antigravity = Some(p);
        }
        r
    }
    fn ler(&mut self, p: &Path, fonte: Fonte) {
        let Ok(mut f) = std::fs::File::open(p) else { return };
        let tam = f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut ini = *self.pos.get(p).unwrap_or(&0);
        if tam < ini {
            ini = 0; // reescrito
        }
        if tam == ini || f.seek(SeekFrom::Start(ini)).is_err() {
            return;
        }
        let mut r = BufReader::with_capacity(1 << 16, (&mut f).take(tam - ini));
        let (mut linha, mut lido) = (Vec::new(), 0u64);
        loop {
            linha.clear();
            match r.read_until(b'\n', &mut linha) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if linha.last() != Some(&b'\n') {
                        break; // pela metade: na próxima passada
                    }
                    lido += n as u64;
                    if let Ok(s) = std::str::from_utf8(&linha) {
                        match fonte {
                            Fonte::Claude => self.linha_claude(s),
                            Fonte::Codex => self.linha_codex(s, p),
                            Fonte::Antigravity => self.linha_antigravity(s, p),
                        }
                    }
                }
            }
        }
        self.pos.insert(p.to_path_buf(), ini + lido);
    }
    fn linha_claude(&mut self, s: &str) {
        if s.contains("\"type\":\"ai-title\"") || s.contains("\"type\":\"custom-title\"") {
            if let Ok(v) = serde_json::from_str::<Value>(s) {
                let proprio = v["type"] == "custom-title";
                let t = if proprio { v["customTitle"].as_str() } else { v["aiTitle"].as_str() };
                if let (Some(id), Some(t)) = (v["sessionId"].as_str(), t) {
                    let st = self.sessoes.entry(format!("c:{id}")).or_default();
                    if proprio || !st.proprio {
                        st.titulo = Some(t.to_string());
                        st.proprio |= proprio;
                    }
                }
            }
            return;
        }
        if !s.contains("\"type\":\"assistant\"") || !s.contains("\"usage\"") {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(s) else { return };
        let m = &v["message"];
        let u = &m["usage"];
        if v["type"] != "assistant" || !u.is_object() {
            return;
        }
        let Some(ts) = v["timestamp"].as_str().and_then(iso) else { return };
        if let Some(id) = m["id"].as_str() {
            if !self.claude_ids.insert(format!("{id}:{}", v["requestId"].as_str().unwrap_or(""))) {
                return;
            }
        }
        let g = |k: &str| u[k].as_u64().unwrap_or(0);
        let tok = g("input_tokens") + g("cache_creation_input_tokens") + g("output_tokens");
        if tok == 0 {
            return;
        }
        self.claude.push((ts, tok));
        if let Some(id) = v["sessionId"].as_str() {
            let st = self.sessoes.entry(format!("c:{id}")).or_default();
            st.soma(ts, tok);
            // as linhas dos subagentes trazem o id da sessão principal: fica a pasta e o modelo da conversa principal
            if v["isSidechain"] != true || st.cwd.is_none() {
                if let Some(c) = v["cwd"].as_str() {
                    st.cwd = Some(c.to_string());
                }
                if let Some(md) = m["model"].as_str().filter(|md| !md.starts_with('<')) {
                    st.modelo = Some(md.to_string());
                }
                st.ramo = v["gitBranch"].as_str().filter(|b| !b.is_empty() && *b != "HEAD").map(String::from);
            }
        }
    }
    fn linha_codex(&mut self, s: &str, p: &Path) {
        if s.contains("\"type\":\"session_meta\"") || s.contains("\"type\":\"turn_context\"") {
            if let Ok(v) = serde_json::from_str::<Value>(s) {
                let pl = &v["payload"];
                if v["type"] == "session_meta" {
                    if let Some(id) = pl["id"].as_str() {
                        self.codex_ids.insert(p.to_path_buf(), id.to_string());
                        let st = self.sessoes.entry(format!("x:{id}")).or_default();
                        st.cwd = pl["cwd"].as_str().map(String::from);
                        st.ramo = pl["git"]["branch"].as_str().map(String::from);
                    }
                } else if let Some(id) = self.codex_ids.get(p) {
                    let st = self.sessoes.entry(format!("x:{id}")).or_default();
                    if let Some(md) = pl["model"].as_str() {
                        st.modelo = Some(md.to_string());
                    }
                    if let Some(c) = pl["cwd"].as_str() {
                        st.cwd = Some(c.to_string());
                    }
                }
            }
            return;
        }
        if !s.contains("\"token_count\"") {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(s) else { return };
        let pl = &v["payload"];
        if pl["type"] != "token_count" {
            return;
        }
        let Some(ts) = v["timestamp"].as_str().and_then(iso) else { return };
        let info = &pl["info"];
        if let Some(total) = info["total_token_usage"]["total_tokens"].as_u64() {
            // a mesma linha repetida (o total não mudou) não conta de novo
            if self.codex_total.insert(p.to_path_buf(), total) != Some(total) {
                let u = &info["last_token_usage"];
                let g = |k: &str| u[k].as_u64().unwrap_or(0);
                let tok = g("input_tokens").saturating_sub(g("cached_input_tokens")) + g("output_tokens");
                if tok > 0 {
                    self.codex.push((ts, tok));
                    if let Some(id) = self.codex_ids.get(p) {
                        self.sessoes.entry(format!("x:{id}")).or_default().soma(ts, tok);
                    }
                }
            }
        }
        let rl = &pl["rate_limits"];
        if let Some(plano) = rl["plan_type"].as_str() {
            self.codex_plano = Some(plano.to_string());
        }
        for (chave, vaga) in [("primary", 0u8), ("secondary", 1)] {
            let w = &rl[chave];
            if let Some(usado) = w["used_percent"].as_f64() {
                self.rl.push(Amostra { ts, vaga, rotulo: "", usado, janela_min: w["window_minutes"].as_i64().unwrap_or(0), zera_em: w["resets_at"].as_i64().unwrap_or(0) });
            }
        }
    }
    /// ~/.gemini/antigravity/brain/<id>/.system_generated/logs/transcript.jsonl
    fn linha_antigravity(&mut self, s: &str, p: &Path) {
        let conv_id = p
            .parent()
            .and_then(|d| d.parent())
            .and_then(|d| d.parent())
            .and_then(|d| d.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if s.contains("\"USER_INPUT\"") {
            if !conv_id.is_empty() {
                let chave = format!("a:{conv_id}");
                if self.sessoes.get(&chave).and_then(|st| st.titulo.as_ref()).is_none() {
                    if let Ok(v) = serde_json::from_str::<Value>(s) {
                        if let Some(c) = v["content"].as_str() {
                            if let Some(t) = titulo_antigravity(c) {
                                self.sessoes.entry(chave).or_default().titulo = Some(t);
                            }
                        }
                    }
                }
            }
            return;
        }
        if !s.contains("\"input_tokens\"") && !s.contains("\"output_tokens\"") {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(s) else { return };
        let Some(ts) = v["created_at"].as_str().and_then(iso) else { return };
        let tok = v["input_tokens"].as_u64().unwrap_or(0) + v["output_tokens"].as_u64().unwrap_or(0);
        if tok == 0 {
            return;
        }
        self.antigravity.push((ts, tok));
        if !conv_id.is_empty() {
            let st = self.sessoes.entry(format!("a:{conv_id}")).or_default();
            st.soma(ts, tok);
            if let Some(md) = v["model"].as_str().filter(|m| !m.is_empty()) {
                st.modelo = Some(md.to_string());
            }
        }
    }
    /// ~/.codex/session_index.jsonl: {"id", "thread_name", "updated_at"} por linha, acrescentada a cada nome novo
    fn ler_titulos_codex(&mut self, p: &Path) {
        let Ok(mut f) = std::fs::File::open(p) else { return };
        let tam = f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut ini = *self.pos.get(p).unwrap_or(&0);
        if tam < ini {
            ini = 0;
        }
        if tam == ini || f.seek(SeekFrom::Start(ini)).is_err() {
            return;
        }
        let mut buf = String::new();
        if (&mut f).take(tam - ini).read_to_string(&mut buf).is_err() {
            return;
        }
        let feito = buf.rfind('\n').map(|i| i + 1).unwrap_or(0);
        self.pos.insert(p.to_path_buf(), ini + feito as u64);
        for linha in buf[..feito].lines() {
            if let Ok(v) = serde_json::from_str::<Value>(linha) {
                if let (Some(id), Some(t)) = (v["id"].as_str(), v["thread_name"].as_str()) {
                    self.codex_titulos.insert(id.to_string(), t.to_string());
                }
            }
        }
    }
}
/// o último pedaço de um caminho ("D:\\Projetos\\WacOS" -> "WacOS")
fn nome_da_pasta(p: &str) -> String {
    let t = p.trim_end_matches(['\\', '/']);
    t.rsplit(['\\', '/']).next().unwrap_or(t).to_string()
}
/// "claude-opus-5-5" -> "Opus 5.5", "claude-sonnet-4-5-20250929" -> "Sonnet 4.5"; os outros ficam como estão
pub fn nome_do_modelo(m: &str) -> String {
    let Some(resto) = m.strip_prefix("claude-") else { return m.to_string() };
    let partes: Vec<&str> = resto.split('-').filter(|p| !(p.len() == 8 && p.bytes().all(|b| b.is_ascii_digit()))).collect();
    let Some((nome, versao)) = partes.split_first() else { return m.to_string() };
    let mut n = nome.to_string();
    if let Some(c) = n.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    if versao.is_empty() {
        n
    } else {
        format!("{n} {}", versao.join("."))
    }
}
/// extrai a primeira linha útil dentro de `<USER_REQUEST>...</USER_REQUEST>` para usar como título da sessão
fn titulo_antigravity(content: &str) -> Option<String> {
    let body = content
        .split_once("<USER_REQUEST>")
        .map(|(_, rest)| rest.split("</USER_REQUEST>").next().unwrap_or(rest))
        .unwrap_or(content);
    let line = body.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut out = String::new();
    for ch in line.chars().take(60) {
        out.push(ch);
    }
    if out.is_empty() { None } else { Some(out) }
}
/// cada pasta em `~/.gemini/antigravity/brain/<id>` tem `.system_generated/logs/transcript.jsonl`
fn andar_antigravity(dir: &Path, desde: SystemTime, out: &mut Vec<(PathBuf, SystemTime)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if !e.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
            continue;
        }
        let p = e.path().join(".system_generated").join("logs").join("transcript.jsonl");
        if let Some(t) = std::fs::metadata(&p).and_then(|m| m.modified()).ok().filter(|t| *t >= desde) {
            out.push((p, t));
        }
    }
}
/// os *.jsonl dentro de `dir` mudados desde `desde`, com a hora da mudança
fn andar(dir: &Path, desde: SystemTime, out: &mut Vec<(PathBuf, SystemTime)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            // sem logs nessas (memória, saídas de ferramentas guardadas): pular corta a varredura pela metade
            let n = e.file_name();
            if n != "memory" && n != "tool-results" {
                andar(&e.path(), desde, out);
            }
            continue;
        }
        let p = e.path();
        if p.extension().is_some_and(|x| x == "jsonl") {
            if let Some(t) = e.metadata().and_then(|m| m.modified()).ok().filter(|t| *t >= desde) {
                out.push((p, t));
            }
        }
    }
}
fn provedor(nome: &'static str, ev: &[(i64, u64)], agora: i64, off: i64) -> Provedor {
    let dia = (agora + off).div_euclid(86400) * 86400 - off;
    let hora = agora.div_euclid(3600) * 3600;
    let mut p = Provedor { nome, ultimo: ev.last().map(|e| e.0).unwrap_or(0), ..Default::default() };
    for &(ts, tok) in ev {
        if ts >= agora - 300 {
            p.tok5 += tok;
        }
        if ts >= agora - 1800 {
            p.tok30 += tok;
        }
        if ts >= dia {
            p.hoje += tok;
        }
        let h = (hora - ts.div_euclid(3600) * 3600) / 3600;
        if (0..24).contains(&h) {
            p.por_hora[23 - h as usize] += tok;
        }
    }
    p
}
/// blocos de 5 h como o ccusage: um começa na hora da primeira mensagem depois do fim do anterior
fn bloco_atual(ev: &[(i64, u64)], agora: i64) -> Option<(i64, u64)> {
    let mut cur: Option<(i64, u64)> = None;
    for &(ts, tok) in ev {
        match cur {
            Some((ini, ref mut t)) if ts < ini + BLOCO_S => *t += tok,
            _ => cur = Some((ts.div_euclid(3600) * 3600, tok)),
        }
    }
    cur.filter(|(ini, _)| agora < ini + BLOCO_S)
}
/// o nome de uma janela pelos minutos dela
fn rotulo_da_janela(min: i64) -> (&'static str, i64) {
    match min {
        300 => (ROT_5H, 0),
        10080 => (ROT_SEMANA, 0),
        43200 => ("Limite de 30 dias", 0),
        m if m > 0 && m % 1440 == 0 => ("Limite de %1 dias", m / 1440),
        m if m > 0 && m % 60 == 0 => ("Limite de %1 horas", m / 60),
        m if m > 0 => ("Limite de %1 min", m),
        _ => ("Limite", 0),
    }
}
/// o último relato de cada janela, mais quantos pontos ela andou nos últimos 5 / 30 minutos
fn limites(rl: &[Amostra], agora: i64) -> Vec<Limite> {
    // a mesma janela pode trazer horas de zerar com alguns segundos de diferença entre um relato e outro
    let mesma = |a: i64, b: i64| a == 0 || b == 0 || (a - b).abs() < 120;
    let mut out = Vec::new();
    for vaga in 0..8u8 {
        let s: Vec<&Amostra> = rl.iter().filter(|r| r.vaga == vaga).collect();
        let Some(ult) = s.last() else { continue };
        let (rotulo, n) = if ult.rotulo.is_empty() { rotulo_da_janela(ult.janela_min) } else { (ult.rotulo, 0) };
        if ult.zera_em > 0 && ult.zera_em <= agora {
            // a janela virou desde o último relato: recomeça do zero
            out.push(Limite { rotulo, n, ..Default::default() });
            continue;
        }
        // o valor no instante t: o relato mais novo até t na mesma janela (uma virada no meio conta do zero)
        let em = |t: i64| -> f64 {
            match s.iter().rev().find(|r| r.ts <= t) {
                Some(r) if mesma(r.zera_em, ult.zera_em) => r.usado,
                Some(_) => 0.0,
                None => s.first().filter(|r| mesma(r.zera_em, ult.zera_em)).map(|r| r.usado).unwrap_or(0.0),
            }
        };
        let d = |seg: i64| (ult.usado - em(agora - seg)).max(0.0);
        out.push(Limite { rotulo, n, usado: ult.usado, zera_em: ult.zera_em, d5: d(300), d30: d(1800) });
    }
    out
}

// ================= formatação
/// 950 → "950", 12 300 → "12k", 4 500 000 → "4.5M"
pub fn compacto(n: f64) -> String {
    let a = n.abs();
    if a >= 1e9 {
        format!("{:.1}B", n / 1e9)
    } else if a >= 1e6 {
        format!("{:.1}M", n / 1e6)
    } else if a >= 1e4 {
        format!("{:.0}k", n / 1e3)
    } else if a >= 1e3 {
        format!("{:.1}k", n / 1e3)
    } else {
        format!("{n:.0}")
    }
}
/// segundos → "2 h 05 min", "5 min", "3 d 4 h"
pub fn tempo(seg: i64) -> String {
    let s = seg.max(0);
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        tr("%1 d %2 h").replace("%1", &d.to_string()).replace("%2", &h.to_string())
    } else if h > 0 {
        tr("%1 h %2 min").replace("%1", &h.to_string()).replace("%2", &format!("{m:02}"))
    } else {
        let m = m.max(if s > 0 { 1 } else { 0 });
        tr("%1 min").replace("%1", &m.to_string())
    }
}
/// uma porcentagem como se lê no idioma (no turco o sinal vem antes: %34)
pub fn pct(v: f64) -> String {
    if comum::idioma::code() == "tr" {
        format!("%{v:.0}")
    } else {
        format!("{v:.0}%")
    }
}
