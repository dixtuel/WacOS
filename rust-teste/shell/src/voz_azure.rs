// ---- a voz do Azure Speech (Microsoft), incluída no voz.rs (01/12/2026: o usuário quis as vozes neurais da Microsoft,
// Francisca/Antonio/Thalita, de graça: o plano F0 do Azure dá 500 mil caracteres por mês). A API oficial de texto para
// fala: um POST com SSML em <região>.tts.speech.microsoft.com, a resposta em PCM de 24 kHz e 16 bits chegando aos
// pedaços, tocada assim que chega (o mesmo waveOut do Gemini). A chave fica cifrada pelo Windows (DPAPI) como as da
// Siri, no índice CHAVE_AZURE; a região e a voz ficam nos ajustes ilha_ia_azure_regiao e ilha_ia_voz_azure.

/// o índice da chave do Azure no cofre de chaves da Siri (siri-chave-100.bin); fora da lista de serviços de IA
pub const CHAVE_AZURE: usize = 100;
pub const AZURE_VOZ_PADRAO: &str = "pt-BR-FranciscaNeural";

/// o texto seguro dentro do SSML
fn xml_escapa(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// fala pelo Azure; true = falou (mesmo que só uma parte)
fn fala_azure(texto: &str, nome_voz: &str, gen: i32) -> bool {
    let chave = siri::le_chave(CHAVE_AZURE);
    if chave.is_empty() {
        log!("voz: azure sem a chave (cole a chave do recurso de Fala em Ajustes > Ilha Dinâmica > Voz)");
        return false;
    }
    let regiao: String = shell::setting("ilha_ia_azure_regiao", "eastus").chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let voz = if nome_voz.is_empty() { AZURE_VOZ_PADRAO.to_string() } else { nome_voz.to_string() };
    // o idioma do SSML vem do nome da voz ("pt-BR-FranciscaNeural" -> "pt-BR")
    let lingua: String = voz.splitn(3, '-').take(2).collect::<Vec<_>>().join("-");
    let ssml = format!(
        "<speak version='1.0' xml:lang='{lingua}'><voice name='{}'>{}</voice></speak>",
        xml_escapa(&voz),
        xml_escapa(texto)
    );
    let cab = format!(
        "Ocp-Apim-Subscription-Key: {chave}\r\nContent-Type: application/ssml+xml\r\nX-Microsoft-OutputFormat: raw-24khz-16bit-mono-pcm\r\nUser-Agent: WacOS\r\n"
    );
    drop(chave);
    let host = format!("{regiao}.tts.speech.microsoft.com");
    let t0 = agora();
    let mut pend: Vec<u8> = Vec::new();
    let mut tocou = false;
    let mut parar = false;
    let mut erro = Vec::new();
    let solta = |pend: &mut Vec<u8>, fim: bool, tocou: &mut bool, parar: &mut bool| {
        // o primeiro pedaço com ~0,15 s (começar logo), os outros com ~0,4 s
        let min = if *tocou { 19200 } else { 7200 };
        if pend.len() < 2 || (!fim && pend.len() < min) {
            return;
        }
        let n = pend.len() & !1;
        if !wo_toca(&pend[..n], gen) {
            *parar = true;
            return;
        }
        if !*tocou {
            log!("voz: azure ({voz}) começou a falar em {} ms", agora() - t0);
        }
        *tocou = true;
        pend.drain(..n);
        let fim_wo = WO.lock().unwrap().fim;
        FALA_FIM.store(fim_wo.max(agora() + 30000), Ordering::SeqCst);
    };
    let st = http_aos_pedacos_em(&host, 443, "/cognitiveservices/v1", &cab, ssml.as_bytes(), &mut |d: &[u8]| {
        pend.extend_from_slice(d);
        solta(&mut pend, false, &mut tocou, &mut parar);
        !parar && gen == FALA_GEN.load(Ordering::SeqCst)
    }, &mut erro);
    drop(cab);
    if gen != FALA_GEN.load(Ordering::SeqCst) {
        return true;
    }
    solta(&mut pend, true, &mut tocou, &mut parar);
    if !tocou {
        let e = String::from_utf8_lossy(&erro).chars().take(160).collect::<String>();
        let motivo = match st {
            0 => tr("sem conexão"),
            401 => tr("a chave não vale nesta região (confira a chave e a região do recurso)"),
            429 => tr("limite de pedidos do plano grátis"),
            _ => format!("HTTP {st} {e}"),
        };
        log!("voz: azure não falou ({motivo})");
        return false;
    }
    FALA_FIM.store(WO.lock().unwrap().fim + 250, Ordering::SeqCst);
    log!("voz: azure terminou de receber em {} ms", agora() - t0);
    true
}
