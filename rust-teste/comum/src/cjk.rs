//! Porte de src\comum\fonte_cjk.h: a reserva de fontes para coreano, japonês e chinês em todo formato de texto.

use windows::core::{Interface, PCWSTR};
use windows::Win32::Graphics::DirectWrite::*;

use crate::{pc, wz, Global};

static FALLBACK: Global<Option<Option<IDWriteFontFallback>>> = Global::new(None);

fn prefs() -> (String, String) {
    let m = crate::ajustes::ler_padrao();
    // código inteiro (não só 2 letras): zh-tw precisa se distinguir do zh (simplificado) na fonte
    let lang: String = m.get("idioma").map(|s| s.to_lowercase().replace('_', "-")).unwrap_or_default();
    let font = m.get("fonte_cjk").cloned().unwrap_or_default();
    (lang, font)
}

unsafe fn criar(f: &IDWriteFactory) -> Option<IDWriteFontFallback> {
    let f2: IDWriteFactory2 = f.cast().ok()?;
    let b = f2.CreateFontFallbackBuilder().ok()?;
    let (lang, font) = prefs();
    let zhtw = lang.starts_with("zh-tw") || lang.starts_with("zh-hk") || lang.starts_with("zh-mo") || lang.starts_with("zh-hant");
    let (ko, ja, zh) = (lang.starts_with("ko"), lang.starts_with("ja"), lang.starts_with("zh") && !zhtw);
    let chain = |v: &[&str], mine: bool| -> Vec<Vec<u16>> {
        let mut out: Vec<Vec<u16>> = Vec::new();
        if mine && !font.is_empty() {
            out.push(wz(&font));
        }
        out.extend(v.iter().map(|s| wz(s)));
        out
    };
    let kr = chain(&["Apple SD Gothic Neo", "Pretendard", "Pretendard Variable", "Noto Sans KR", "Malgun Gothic"], ko || (!ja && !zh && !zhtw));
    let jp = chain(&["Hiragino Sans", "Hiragino Kaku Gothic ProN", "Noto Sans JP", "Yu Gothic UI", "Meiryo UI"], ja);
    let cn = chain(&["PingFang SC", "Noto Sans SC", "Microsoft YaHei UI"], zh);
    let tw = chain(&["PingFang TC", "Noto Sans TC", "Microsoft JhengHei UI"], zhtw);
    let ptrs = |v: &Vec<Vec<u16>>| -> Vec<*const u16> { v.iter().map(|x| x.as_ptr()).collect() };
    let r = |a: u32, b: u32| DWRITE_UNICODE_RANGE { first: a, last: b };
    let hangul = [r(0x1100, 0x11FF), r(0x3130, 0x318F), r(0xA960, 0xA97F), r(0xAC00, 0xD7AF), r(0xD7B0, 0xD7FF), r(0xFFA0, 0xFFDC)];
    let kana = [r(0x3040, 0x30FF), r(0x31F0, 0x31FF), r(0xFF66, 0xFF9F)];
    let han = [r(0x3000, 0x303F), r(0x3400, 0x4DBF), r(0x4E00, 0x9FFF), r(0xF900, 0xFAFF), r(0xFF00, 0xFF65), r(0xFFE0, 0xFFEF)];
    // sem idioma no mapeamento (issue #234): o DirectWrite só usa um mapeamento com idioma quando o texto tem esse mesmo
    // idioma, e os formatos de texto são criados com "pt-br"/"": as listas daqui eram ignoradas em quase todas as janelas.
    // A escolha do idioma já foi feita acima (qual lista vai para o han).
    let _ = b.AddMapping(&hangul, &ptrs(&kr), None, PCWSTR::null(), PCWSTR::null(), 1.0);
    let _ = b.AddMapping(&kana, &ptrs(&jp), None, PCWSTR::null(), PCWSTR::null(), 1.0);
    if ko {
        let _ = b.AddMapping(&han, &ptrs(&kr), None, PCWSTR::null(), PCWSTR::null(), 1.0);
    } else if ja {
        let _ = b.AddMapping(&han, &ptrs(&jp), None, PCWSTR::null(), PCWSTR::null(), 1.0);
    } else if zh {
        let _ = b.AddMapping(&han, &ptrs(&cn), None, PCWSTR::null(), PCWSTR::null(), 1.0);
    } else if zhtw {
        let _ = b.AddMapping(&han, &ptrs(&tw), None, PCWSTR::null(), PCWSTR::null(), 1.0);
    }
    if let Ok(sys) = f2.GetSystemFontFallback() {
        let _ = b.AddMappings(&sys);
    }
    b.CreateFontFallback().ok()
}

pub fn reserva(f: &IDWriteFactory) -> Option<IDWriteFontFallback> {
    unsafe { FALLBACK.get().get_or_insert_with(|| criar(f)).clone() }
}

pub fn apply(f: &IDWriteFactory, tf: &IDWriteTextFormat) {
    unsafe {
        let fb = FALLBACK.get().get_or_insert_with(|| criar(f));
        if let Some(fb) = fb {
            if let Ok(t1) = tf.cast::<IDWriteTextFormat1>() {
                let _ = t1.SetFontFallback(&*fb);
            }
        }
    }
}

/// Issue #257: cada linha pegava a altura e a linha de base da fonte que desenha o texto (Hiragino/PingFang sobem mais
/// e têm espaço entre linhas que o SF não tem: a 13 px o japonês ficava ~2 px mais baixo que o latim ao lado). Nos
/// idiomas CJK, a altura e a linha de base de todo formato vêm da fonte do próprio formato. Nos outros, como antes.
unsafe fn uniforme(tf: &IDWriteTextFormat, family: &str, weight: DWRITE_FONT_WEIGHT, style: DWRITE_FONT_STYLE, size: f32) {
    static LANG: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let lang = LANG.get_or_init(|| prefs().0);
    if !lang.starts_with("ko") && !lang.starts_with("ja") && !lang.starts_with("zh") {
        return;
    }
    let Ok(col) = tf.GetFontCollection() else { return };
    let fam = wz(family);
    let (mut idx, mut existe) = (0u32, windows::Win32::Foundation::BOOL(0));
    if col.FindFamilyName(pc(&fam), &mut idx, &mut existe).is_err() || !existe.as_bool() {
        return;
    }
    let Ok(ff) = col.GetFontFamily(idx) else { return };
    let Ok(font) = ff.GetFirstMatchingFont(weight, DWRITE_FONT_STRETCH_NORMAL, style) else { return };
    let mut m = DWRITE_FONT_METRICS::default();
    font.GetMetrics(&mut m);
    if m.designUnitsPerEm == 0 {
        return;
    }
    let em = size / m.designUnitsPerEm as f32;
    let _ = tf.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, (m.ascent as f32 + m.descent as f32 + m.lineGap as f32) * em, m.ascent as f32 * em);
}

/// factory->CreateTextFormat(...) com a reserva CJK. Em árabe (idioma::rtl) o formato sai da direita para a esquerda:
/// a ordem das palavras, a pontuação e os números/nomes em latim no meio da frase seguem o bidi do árabe. O layout das
/// telas não é espelhado: o texto fica no mesmo lugar (alinhamento padrão "fim" = esquerda em RTL, e o alinhar() troca
/// início <-> fim), só a frase dentro dele corre da direita para a esquerda.
pub fn format(f: &IDWriteFactory, family: &str, weight: DWRITE_FONT_WEIGHT, style: DWRITE_FONT_STYLE, size: f32, locale: &str) -> Option<IDWriteTextFormat> {
    format_dir(f, family, weight, style, size, locale, crate::idioma::rtl())
}
/// o mesmo, sempre da esquerda para a direita (conteúdo que o usuário digita: Terminal, editor do Notas, TextEdit)
pub fn format_ltr(f: &IDWriteFactory, family: &str, weight: DWRITE_FONT_WEIGHT, style: DWRITE_FONT_STYLE, size: f32, locale: &str) -> Option<IDWriteTextFormat> {
    format_dir(f, family, weight, style, size, locale, false)
}
fn format_dir(f: &IDWriteFactory, family: &str, weight: DWRITE_FONT_WEIGHT, style: DWRITE_FONT_STYLE, size: f32, locale: &str, rtl: bool) -> Option<IDWriteTextFormat> {
    let fam = wz(family);
    // árabe: o locale do formato também, para a escolha de glifos e o fallback (a SF Pro não tem árabe: Segoe UI)
    let locale = if rtl && (locale.is_empty() || locale.eq_ignore_ascii_case("pt-br")) { crate::idioma::locale() } else { locale };
    let loc = wz(locale);
    unsafe {
        let tf = f.CreateTextFormat(pc(&fam), None, weight, style, DWRITE_FONT_STRETCH_NORMAL, size, pc(&loc)).ok()?;
        apply(f, &tf);
        uniforme(&tf, family, weight, style, size);
        if rtl {
            let _ = tf.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
            let _ = tf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING); // o "início" visual de antes (esquerda)
        }
        Some(tf)
    }
}

/// SetTextAlignment que respeita o formato RTL (árabe): início e fim trocam, para o texto ficar no mesmo lado da tela
/// que nos outros idiomas (o layout não é espelhado). Formatos da esquerda para a direita: igual ao SetTextAlignment.
/// Aceita IDWriteTextFormat e IDWriteTextLayout.
pub fn alinhar<T: Interface>(f: &T, a: DWRITE_TEXT_ALIGNMENT) -> windows::core::Result<()> {
    let tf: IDWriteTextFormat = f.cast()?;
    unsafe {
        let a = if tf.GetReadingDirection() == DWRITE_READING_DIRECTION_RIGHT_TO_LEFT {
            match a {
                // parágrafo (o código pediu quebra de linha): em árabe, alinhado à direita
                DWRITE_TEXT_ALIGNMENT_LEADING | DWRITE_TEXT_ALIGNMENT_TRAILING if e_paragrafo(&tf) => DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_TEXT_ALIGNMENT_LEADING => DWRITE_TEXT_ALIGNMENT_TRAILING,
                DWRITE_TEXT_ALIGNMENT_TRAILING => DWRITE_TEXT_ALIGNMENT_LEADING,
                o => o,
            }
        } else {
            a
        };
        tf.SetTextAlignment(a)
    }
}

/// Formatos em que o código pediu quebra de linha (parágrafos), pelo endereço do objeto COM. O DirectWrite já quebra
/// por padrão, então só a chamada explícita (quebrar) diz que o texto é um parágrafo e não um rótulo de uma linha.
static PARAGRAFOS: Global<Option<std::collections::HashSet<usize>>> = Global::new(None);
fn e_paragrafo(tf: &IDWriteTextFormat) -> bool {
    PARAGRAFOS.get().as_ref().is_some_and(|s| s.contains(&(tf.as_raw() as usize)))
}
/// SetWordWrapping que, num formato RTL (árabe), deixa os parágrafos alinhados à direita, como um texto árabe corrido.
/// Formatos da esquerda para a direita: igual ao SetWordWrapping. Aceita IDWriteTextFormat e IDWriteTextLayout.
pub fn quebrar<T: Interface>(f: &T, w: DWRITE_WORD_WRAPPING) -> windows::core::Result<()> {
    let tf: IDWriteTextFormat = f.cast()?;
    unsafe {
        tf.SetWordWrapping(w)?;
        if tf.GetReadingDirection() == DWRITE_READING_DIRECTION_RIGHT_TO_LEFT {
            let k = tf.as_raw() as usize;
            let s = PARAGRAFOS.get().get_or_insert_with(Default::default);
            if w == DWRITE_WORD_WRAPPING_NO_WRAP {
                s.remove(&k);
            } else {
                s.insert(k);
                if tf.GetTextAlignment() == DWRITE_TEXT_ALIGNMENT_TRAILING {
                    let _ = tf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                }
            }
        }
        Ok(())
    }
}

/// Discord (paralax.y): no Windows 10 não existe a Segoe Fluent Icons; os menus pediam por ela e cada ícone virava um
/// quadrado. A família de ícones que existe nesta máquina: a Fluent (Windows 11) ou a MDL2 Assets (Windows 10)
pub fn icon_family(f: &IDWriteFactory) -> &'static str {
    if tem_familia(f, "Segoe Fluent Icons") {
        "Segoe Fluent Icons"
    } else {
        "Segoe MDL2 Assets"
    }
}
fn tem_familia(f: &IDWriteFactory, nome: &str) -> bool {
    unsafe {
        let mut c: Option<IDWriteFontCollection> = None;
        if f.GetSystemFontCollection(&mut c, false).is_err() {
            return false;
        }
        let Some(c) = c else { return false };
        let (mut i, mut ex) = (0u32, windows::Win32::Foundation::BOOL(0));
        let _ = c.FindFamilyName(pc(&wz(nome)), &mut i, &mut ex);
        ex.as_bool()
    }
}
/// o glifo existe na família de ícones desta máquina? A MDL2 Assets não tem parte dos símbolos da Fluent: sem ele o
/// item fica sem ícone em vez de mostrar um quadrado. Guarda a resposta por glifo
pub fn icon_glyph_ok(f: &IDWriteFactory, ch: u16) -> bool {
    static CACHE: Global<Option<std::collections::HashMap<u16, bool>>> = Global::new(None);
    let m = CACHE.get().get_or_insert_with(Default::default);
    if let Some(&r) = m.get(&ch) {
        return r;
    }
    let fam = icon_family(f);
    let r = unsafe {
        (|| -> Option<bool> {
            let mut c: Option<IDWriteFontCollection> = None;
            f.GetSystemFontCollection(&mut c, false).ok()?;
            let c = c?;
            let (mut i, mut ex) = (0u32, windows::Win32::Foundation::BOOL(0));
            c.FindFamilyName(pc(&wz(fam)), &mut i, &mut ex).ok()?;
            if !ex.as_bool() {
                return Some(false);
            }
            let font = c.GetFontFamily(i).ok()?.GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL).ok()?;
            Some(font.HasCharacter(ch as u32).map(|b| b.as_bool()).unwrap_or(false))
        })()
        .unwrap_or(true)
    };
    m.insert(ch, r);
    r
}
