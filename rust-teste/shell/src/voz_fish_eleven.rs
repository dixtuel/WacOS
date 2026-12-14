// ---- Fish Audio e ElevenLabs (pedido de 02/12/2026: "outras vozes mais realistas", "Fish Audio com API"), incluído no
// voz.rs. As duas pelas APIs oficiais, com a chave colada nos Ajustes (cifrada pelo Windows, índices 102 e 103) e o áudio
// em PCM 16 bits mono 24 kHz chegando aos pedaços e tocando na hora (o mesmo waveOut do Azure e do Gemini).
//   Fish Audio: POST api.fish.audio/v1/tts {text, reference_id (a voz escolhida no site), format: pcm, sample_rate}
//   ElevenLabs: POST api.elevenlabs.io/v1/text-to-speech/<voz>/stream?output_format=pcm_24000 {text, model_id}
// A voz de cada uma fica em ilha_ia_voz_fish / ilha_ia_voz_eleven (o ID); sem voz no Fish, ele usa a padrão dele.

pub const CHAVE_FISH: usize = 102;
pub const CHAVE_ELEVEN: usize = 103;
/// o motivo da última falha de cada voz da nuvem (para o aviso dizer qual falhou e por quê)
static MOTIVOS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
fn nao_falou(motor: &str, motivo: &str) {
    let mut g = MOTIVOS.lock().unwrap();
    g.retain(|x| x.0 != motor);
    g.push((motor.to_string(), motivo.to_string()));
}
fn motivo_de(motor: &str) -> String {
    MOTIVOS.lock().unwrap().iter().find(|x| x.0 == motor).map(|x| x.1.clone()).unwrap_or_default()
}
/// o nome de cada voz da nuvem
fn nome_motor(m: &str) -> &'static str {
    match m {
        "fish" => "Fish Audio",
        "eleven" => "ElevenLabs",
        "azure" => "Azure",
        "gemini" => "Gemini",
        "openai" => "OpenAI",
        "piper" => "Piper",
        _ => "Windows",
    }
}
/// o Fish recusou por falta de crédito: daqui em diante usa o modelo grátis de desenvolvedor
static FISH_GRATIS: AtomicBool = AtomicBool::new(false);
/// o teste sem conversa: --teste-falar=<motor> fala uma frase curta com a voz guardada e grava o resultado em
/// %TEMP%\wacos-teste-falar.txt
pub fn teste_falar(motor: &str) -> i32 {
    let gen = FALA_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let voz = shell::setting(&format!("ilha_ia_voz_{motor}"), "");
    let t0 = agora();
    let ok = fala_nuvem("Olá, Alex! Este é um teste da voz do WacOS.", motor, &voz, gen);
    // espera tocar até o fim
    while agora() < FALA_FIM.load(Ordering::SeqCst) && agora() - t0 < 20000 {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let r = format!("{motor}: {} em {} ms {} | modelo grátis: {} | 402: {}", if ok { "falou" } else { "NÃO falou" }, agora() - t0, motivo_de(motor), FISH_GRATIS.load(Ordering::SeqCst), motivo_de("fish-402"));
    let _ = std::fs::write(std::env::temp_dir().join("wacos-teste-falar.txt"), r);
    if ok { 0 } else { 1 }
}

/// recebe PCM aos pedaços de um POST e toca; true = falou. Um cabeçalho WAV no começo é pulado
fn fala_pcm_stream(nome: &str, host: &str, caminho: &str, cab: &str, corpo: &[u8], gen: i32, taxa: u32) -> std::result::Result<bool, (u32, String)> {
    let t0 = agora();
    let mut pend: Vec<u8> = Vec::new();
    let (mut tocou, mut parar, mut cabecalho_visto) = (false, false, false);
    let mut erro = Vec::new();
    let solta = |pend: &mut Vec<u8>, fim: bool, tocou: &mut bool, parar: &mut bool| {
        let min = if *tocou { taxa as usize * 2 * 4 / 10 } else { taxa as usize * 2 * 15 / 100 };
        if pend.len() < 2 || (!fim && pend.len() < min) {
            return;
        }
        let n = pend.len() & !1;
        if !wo_toca_taxa(&pend[..n], gen, taxa) {
            *parar = true;
            return;
        }
        if !*tocou {
            log!("voz: {nome} começou a falar em {} ms", agora() - t0);
        }
        *tocou = true;
        pend.drain(..n);
        let fim_wo = WO.lock().unwrap().fim;
        FALA_FIM.store(fim_wo.max(agora() + 30000), Ordering::SeqCst);
    };
    let st = http_aos_pedacos_em(host, 443, caminho, cab, corpo, &mut |d: &[u8]| {
        pend.extend_from_slice(d);
        if !cabecalho_visto && pend.len() >= 44 {
            cabecalho_visto = true;
            if pend.starts_with(b"RIFF") {
                if let Some(k) = pend.windows(4).position(|w| w == b"data") {
                    pend.drain(..(k + 8).min(pend.len()));
                }
            }
        }
        if cabecalho_visto {
            solta(&mut pend, false, &mut tocou, &mut parar);
        }
        !parar && gen == FALA_GEN.load(Ordering::SeqCst)
    }, &mut erro);
    if gen != FALA_GEN.load(Ordering::SeqCst) {
        return Ok(true);
    }
    solta(&mut pend, true, &mut tocou, &mut parar);
    if !tocou {
        return Err((st, String::from_utf8_lossy(&erro).chars().take(200).collect()));
    }
    FALA_FIM.store(WO.lock().unwrap().fim + 250, Ordering::SeqCst);
    log!("voz: {nome} terminou de receber em {} ms", agora() - t0);
    Ok(true)
}
fn motivo_http(st: u32, corpo: &str) -> String {
    match st {
        0 => tr("sem conexão"),
        401 => tr("a chave não vale"),
        402 => tr("sem crédito na conta"),
        429 => tr("limite de pedidos"),
        _ => format!("HTTP {st} {}", siri::erro_do_servico(corpo).chars().take(140).collect::<String>()),
    }
}
fn fala_fish(texto: &str, voz: &str, gen: i32) -> bool {
    let chave = siri::le_chave(CHAVE_FISH);
    if chave.is_empty() {
        log!("voz: fish sem a chave (cole em Ajustes > Ilha Dinâmica > Voz)");
        return false;
    }
    let voz: String = voz.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let mut corpo = format!("{{\"text\":{},\"format\":\"pcm\",\"sample_rate\":24000,\"latency\":\"balanced\",\"normalize\":true", siri::jstr(texto));
    if !voz.is_empty() {
        corpo += &format!(",\"reference_id\":\"{voz}\"");
    }
    corpo.push('}');
    for tentativa in 0..2 {
        let gratis = FISH_GRATIS.load(Ordering::SeqCst);
        let cab = format!("Authorization: Bearer {chave}\r\nContent-Type: application/json\r\nUser-Agent: WacOS\r\n{}", if gratis { "model: s2.1-pro-free\r\n" } else { "" });
        match fala_pcm_stream(if gratis { "fish (grátis)" } else { "fish" }, "api.fish.audio", "/v1/tts", &cab, corpo.as_bytes(), gen, 24000) {
            Ok(b) => return b,
            Err((402, e)) if !gratis && tentativa == 0 => {
                // sem crédito: o modelo grátis de desenvolvedor do Fish (s2.1-pro-free) daqui em diante
                log!("voz: fish sem crédito na conta ({}); tenta o modelo grátis (s2.1-pro-free)", e.chars().take(200).collect::<String>());
                nao_falou("fish-402", &e.chars().take(300).collect::<String>());
                FISH_GRATIS.store(true, Ordering::SeqCst);
            }
            Err((st, e)) => {
                let m = motivo_http(st, &e);
                log!("voz: fish não falou ({m})");
                nao_falou("fish", &m);
                return false;
            }
        }
    }
    false
}
fn fala_eleven(texto: &str, voz: &str, gen: i32) -> bool {
    let chave = siri::le_chave(CHAVE_ELEVEN);
    if chave.is_empty() {
        log!("voz: elevenlabs sem a chave (cole em Ajustes > Ilha Dinâmica > Voz)");
        return false;
    }
    let mut voz: String = voz.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if voz.is_empty() {
        // a primeira da conta (guardada pelos Ajustes ao colar a chave)
        voz = shell::setting("ilha_ia_eleven_vozes", "").split(';').next().and_then(|x| x.split('|').next()).unwrap_or("").to_string();
    }
    if voz.is_empty() {
        log!("voz: elevenlabs sem voz escolhida");
        return false;
    }
    let modelo = shell::setting("ilha_ia_eleven_modelo", "eleven_flash_v2_5");
    let modelo: String = modelo.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    let corpo = format!("{{\"text\":{},\"model_id\":\"{modelo}\"}}", siri::jstr(texto));
    let cab = format!("xi-api-key: {chave}\r\nContent-Type: application/json\r\nUser-Agent: WacOS\r\n");
    drop(chave);
    match fala_pcm_stream("elevenlabs", "api.elevenlabs.io", &format!("/v1/text-to-speech/{voz}/stream?output_format=pcm_24000"), &cab, corpo.as_bytes(), gen, 24000) {
        Ok(b) => b,
        Err((st, e)) => {
            let m = motivo_http(st, &e);
            log!("voz: elevenlabs não falou ({m})");
            nao_falou("eleven", &m);
            false
        }
    }
}
