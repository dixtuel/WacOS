//! Ícones do macOS (.icns) como ícone próprio do Dock. O arquivo é uma lista de blocos (tipo de 4 letras + tamanho
//! big-endian). Lê todos os formatos que o macOS já usou:
//! - PNG e JPEG 2000 (ic04..ic14, icp4..icp6, icsb, sb24...): pelo WIC;
//! - ARGB com RLE (ic04/ic05 antigos);
//! - RGB de 24 bits com RLE (is32/il32/ih32/it32) + máscara de 8 bits (s8mk/l8mk/h8mk/t8mk) ou de 1 bit;
//! - 8 e 4 bits com a paleta do Mac (icl8/ics8/ich8/icm8, icl4/ics4/ich4/icm4) e 1 bit (ICN#/ics#/ich#/icm#);
//! - as variantes aninhadas (modo escuro, selecionado), que são um .icns inteiro dentro de um bloco.
//! Tenta da maior imagem para a menor: se uma não abrir (um JPEG 2000 sem codec no Windows), usa a seguinte.

use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Shell::SHCreateMemStream;

use crate::ui;

const PNG_SIG: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
const JP2_SIG: [u8; 12] = [0, 0, 0, 0x0C, 0x6A, 0x50, 0x20, 0x20, 0x0D, 0x0A, 0x87, 0x0A];
const J2K_SIG: [u8; 4] = [0xFF, 0x4F, 0xFF, 0x51];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fmt {
    Codificado, // PNG ou JPEG 2000: WIC
    Argb,
    Rgb,
    Idx8,
    Idx4,
    Bit1,
}

struct Cand<'a> {
    ty: [u8; 4],
    w: u32,
    h: u32,
    fmt: Fmt,
    data: &'a [u8],
    mask8: Option<&'a [u8]>,
    mask1: Option<&'a [u8]>,
}

/// lê o .icns e devolve a maior imagem que abrir, já em PBGRA e reduzida até max_side
pub fn load(path: &str, max_side: u32) -> Option<ui::Img> {
    // porte: um .icns de verdade tem poucos MB; nada de ler um arquivo gigante inteiro para a memória
    if std::fs::metadata(path).ok()?.len() > 64 << 20 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut img = best(&bytes)?;
    ui::downscale(&mut img, max_side);
    Some(img)
}

fn best(bytes: &[u8]) -> Option<ui::Img> {
    best_em(bytes, 0)
}
/// porte: as variantes aninhadas descem no máximo 4 níveis (um arquivo montado com milhares de níveis estourava a pilha)
const MAX_NIVEIS: u32 = 4;
fn best_em(bytes: &[u8], nivel: u32) -> Option<ui::Img> {
    let ch = chunks(bytes)?;
    for c in candidates(&ch) {
        let img = if c.fmt == Fmt::Codificado { decode_wic(c.data) } else { decode_raw(&c) };
        if img.is_some() {
            return img;
        }
    }
    // nada no nível de cima: as variantes aninhadas (o bloco é um .icns inteiro, sempre menor que o de fora)
    if nivel >= MAX_NIVEIS {
        return None;
    }
    ch.iter().filter(|(_, d)| d.starts_with(b"icns")).find_map(|(_, d)| best_em(d, nivel + 1))
}

/// os blocos do arquivo; um bloco cortado no fim encerra a lista com o que já foi lido
fn chunks(bytes: &[u8]) -> Option<Vec<([u8; 4], &[u8])>> {
    if bytes.get(..4)? != b"icns" {
        return None;
    }
    let be32 = |at: usize| -> Option<usize> {
        let b = bytes.get(at..at.checked_add(4)?)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let total = be32(4).unwrap_or(0);
    let end = if total >= 8 { total.min(bytes.len()) } else { bytes.len() };
    let mut out = Vec::new();
    let mut pos = 8usize;
    while end.saturating_sub(pos) >= 8 {
        let Some(len) = be32(pos + 4).filter(|l| *l >= 8) else { break }; // tamanho 0 daria laço infinito
        let Some(fim) = pos.checked_add(len).filter(|e| *e <= end) else { break };
        let ty = [bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]];
        out.push((ty, &bytes[pos + 8..fim]));
        pos = fim;
    }
    Some(out)
}

/// (largura, altura, formato, máscara de 8 bits, máscara de 1 bit) de cada tipo conhecido
fn info(ty: &[u8; 4]) -> Option<(u32, u32, Fmt, Option<&'static [u8; 4]>, Option<&'static [u8; 4]>)> {
    use Fmt::*;
    Some(match ty {
        b"icp4" | b"ic04" => (16, 16, Codificado, None, None),
        b"icsb" => (18, 18, Codificado, None, None),
        b"sb24" => (24, 24, Codificado, None, None),
        b"icp5" | b"ic05" | b"ic11" => (32, 32, Codificado, None, None),
        b"icsB" => (36, 36, Codificado, None, None),
        b"SB24" => (48, 48, Codificado, None, None),
        b"icp6" | b"ic12" => (64, 64, Codificado, None, None),
        b"ic07" => (128, 128, Codificado, None, None),
        b"ic08" | b"ic13" => (256, 256, Codificado, None, None),
        b"ic09" | b"ic14" => (512, 512, Codificado, None, None),
        b"ic10" => (1024, 1024, Codificado, None, None),
        b"is32" => (16, 16, Rgb, Some(b"s8mk"), Some(b"ics#")),
        b"il32" => (32, 32, Rgb, Some(b"l8mk"), Some(b"ICN#")),
        b"ih32" => (48, 48, Rgb, Some(b"h8mk"), Some(b"ich#")),
        b"it32" => (128, 128, Rgb, Some(b"t8mk"), None),
        b"icm8" => (16, 12, Idx8, None, Some(b"icm#")),
        b"ics8" => (16, 16, Idx8, None, Some(b"ics#")),
        b"icl8" => (32, 32, Idx8, None, Some(b"ICN#")),
        b"ich8" => (48, 48, Idx8, None, Some(b"ich#")),
        b"icm4" => (16, 12, Idx4, None, Some(b"icm#")),
        b"ics4" => (16, 16, Idx4, None, Some(b"ics#")),
        b"icl4" => (32, 32, Idx4, None, Some(b"ICN#")),
        b"ich4" => (48, 48, Idx4, None, Some(b"ich#")),
        b"icm#" => (16, 12, Bit1, None, Some(b"icm#")),
        b"ics#" => (16, 16, Bit1, None, Some(b"ics#")),
        b"ICN#" => (32, 32, Bit1, None, Some(b"ICN#")),
        b"ich#" => (48, 48, Bit1, None, Some(b"ich#")),
        _ => return None,
    })
}

fn rank(f: Fmt) -> u8 {
    match f {
        Fmt::Codificado | Fmt::Argb => 5,
        Fmt::Rgb => 4,
        Fmt::Idx8 => 3,
        Fmt::Idx4 => 2,
        Fmt::Bit1 => 1,
    }
}

/// as imagens do arquivo, da maior para a menor (no mesmo tamanho, a de mais cores primeiro)
fn candidates<'a>(ch: &[([u8; 4], &'a [u8])]) -> Vec<Cand<'a>> {
    let find = |t: Option<&[u8; 4]>| t.and_then(|t| ch.iter().find(|(ty, _)| ty == t).map(|(_, d)| *d));
    let mut out = Vec::new();
    for (ty, d) in ch {
        let inf = info(ty);
        let codificado = d.starts_with(&PNG_SIG) || d.starts_with(&JP2_SIG) || d.starts_with(&J2K_SIG);
        let c = |w, h, fmt, m8, m1| Cand { ty: *ty, w, h, fmt, data: d, mask8: m8, mask1: m1 };
        if codificado {
            // o PNG diz o próprio tamanho (o IHDR, no byte 16); o JPEG 2000 fica com o do tipo
            let ihdr = d.starts_with(&PNG_SIG).then(|| d.get(16..24)).flatten().map(|b| {
                (u32::from_be_bytes([b[0], b[1], b[2], b[3]]), u32::from_be_bytes([b[4], b[5], b[6], b[7]]))
            });
            let wh = ihdr.filter(|(w, h)| *w > 0 && *h > 0).or(inf.map(|i| (i.0, i.1)));
            // tipo desconhecido com PNG dentro também vale (tipos novos da Apple); sem tamanho conta como 0
            let (w, h) = wh.unwrap_or((0, 0));
            out.push(c(w, h, Fmt::Codificado, None, None));
        } else if let Some((w, h, fmt, m8, m1)) = inf {
            if d.starts_with(b"ARGB") {
                out.push(c(w, h, Fmt::Argb, None, None));
            } else if fmt == Fmt::Codificado {
                out.push(c(w, h, Fmt::Rgb, None, None)); // icp4/icp5 antigos guardavam RGB com RLE
            } else {
                out.push(c(w, h, fmt, find(m8), find(m1)));
            }
        }
    }
    out.sort_by_key(|c| std::cmp::Reverse((c.w as u64 * c.h as u64, rank(c.fmt))));
    out
}

/// o RLE do .icns (PackBits da Apple): n < 128 copia n+1 bytes; n >= 128 repete o próximo byte n-125 vezes
fn unpack(src: &[u8], out_len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(out_len);
    let mut i = 0;
    while out.len() < out_len {
        let n = *src.get(i)? as usize;
        i += 1;
        if n < 0x80 {
            out.extend_from_slice(src.get(i..i + n + 1)?);
            i += n + 1;
        } else {
            let v = *src.get(i)?;
            i += 1;
            out.resize(out.len() + n - 125, v);
        }
    }
    out.truncate(out_len);
    Some(out)
}

/// a paleta de 8 bits do Mac: o cubo 6x6x6 (sem o preto), as rampas de vermelho, verde, azul e cinza, e o preto
fn mac8(i: u8) -> [u8; 3] {
    const CUBO: [u8; 6] = [0xFF, 0xCC, 0x99, 0x66, 0x33, 0x00];
    const RAMPA: [u8; 10] = [0xEE, 0xDD, 0xBB, 0xAA, 0x88, 0x77, 0x55, 0x44, 0x22, 0x11];
    let i = i as usize;
    if i < 215 {
        return [CUBO[i / 36], CUBO[i / 6 % 6], CUBO[i % 6]];
    }
    if i == 255 {
        return [0, 0, 0];
    }
    let v = RAMPA[(i - 215) % 10];
    match (i - 215) / 10 {
        0 => [v, 0, 0],
        1 => [0, v, 0],
        2 => [0, 0, v],
        _ => [v, v, v],
    }
}

const MAC4: [[u8; 3]; 16] = [
    [0xFF, 0xFF, 0xFF], [0xFC, 0xF3, 0x05], [0xFF, 0x64, 0x02], [0xDD, 0x08, 0x06],
    [0xF2, 0x08, 0x84], [0x46, 0x00, 0xA5], [0x00, 0x00, 0xD4], [0x02, 0xAB, 0xEA],
    [0x1F, 0xB7, 0x14], [0x00, 0x64, 0x11], [0x56, 0x2C, 0x05], [0x90, 0x71, 0x3A],
    [0xC0, 0xC0, 0xC0], [0x80, 0x80, 0x80], [0x40, 0x40, 0x40], [0x00, 0x00, 0x00],
];

fn bit(bits: &[u8], i: usize) -> bool {
    bits.get(i / 8).is_some_and(|b| b & (0x80 >> (i % 8)) != 0)
}

/// os formatos sem codec (ARGB, RGB, paleta, 1 bit) direto para PBGRA
fn decode_raw(c: &Cand) -> Option<ui::Img> {
    let n = (c.w * c.h) as usize;
    if n == 0 {
        return None;
    }
    let mut rgb = vec![[0u8; 3]; n];
    let mut alpha: Option<Vec<u8>> = None;
    match c.fmt {
        Fmt::Argb => {
            let p = unpack(c.data.get(4..)?, n * 4)?;
            for (i, px) in rgb.iter_mut().enumerate() {
                *px = [p[n + i], p[2 * n + i], p[3 * n + i]];
            }
            alpha = Some(p[..n].to_vec());
        }
        Fmt::Rgb => {
            let d = if &c.ty == b"it32" { c.data.get(4..)? } else { c.data }; // o it32 começa com 4 zeros
            if d.len() == n * 4 {
                for (i, px) in rgb.iter_mut().enumerate() {
                    *px = [d[i * 4 + 1], d[i * 4 + 2], d[i * 4 + 3]]; // sem compressão: xRGB
                }
            } else {
                let p = unpack(d, n * 3)?;
                for (i, px) in rgb.iter_mut().enumerate() {
                    *px = [p[i], p[n + i], p[2 * n + i]];
                }
            }
        }
        Fmt::Idx8 => {
            let d = c.data.get(..n)?;
            for (px, &v) in rgb.iter_mut().zip(d) {
                *px = mac8(v);
            }
        }
        Fmt::Idx4 => {
            let d = c.data.get(..n.div_ceil(2))?;
            for (i, px) in rgb.iter_mut().enumerate() {
                let b = d[i / 2];
                *px = MAC4[(if i % 2 == 0 { b >> 4 } else { b & 15 }) as usize];
            }
        }
        Fmt::Bit1 => {
            let d = c.data.get(..n.div_ceil(8))?;
            for (i, px) in rgb.iter_mut().enumerate() {
                *px = if bit(d, i) { [0, 0, 0] } else { [0xFF, 0xFF, 0xFF] };
            }
        }
        Fmt::Codificado => return None,
    }
    if alpha.is_none() {
        // a máscara de 8 bits; senão a de 1 bit (a segunda metade do bloco #); senão opaco
        alpha = c.mask8.filter(|m| m.len() >= n).map(|m| m[..n].to_vec()).or_else(|| {
            let m1 = c.mask1?.get(n.div_ceil(8)..)?;
            (m1.len() >= n.div_ceil(8)).then(|| (0..n).map(|i| if bit(m1, i) { 255 } else { 0 }).collect())
        });
    }
    let mut px = vec![0u8; n * 4];
    for i in 0..n {
        let a = alpha.as_ref().map_or(255, |m| m[i]) as u32;
        let [r, g, b] = rgb[i];
        let pm = |v: u8| (v as u32 * a / 255) as u8;
        px[i * 4..i * 4 + 4].copy_from_slice(&[pm(b), pm(g), pm(r), a as u8]);
    }
    Some(ui::Img { w: c.w, h: c.h, px })
}

/// PNG e JPEG 2000 pelo WIC (o JPEG 2000 só abre se houver um codec instalado; senão vale a próxima imagem)
fn decode_wic(b: &[u8]) -> Option<ui::Img> {
    unsafe {
        let st = SHCreateMemStream(Some(b))?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut w, mut h) = (0, 0);
        cv.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w as u64 * h as u64 > 80_000_000 {
            return None;
        }
        let mut px = vec![0u8; (w * h * 4) as usize];
        cv.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
        Some(ui::Img { w, h, px })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icns(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (ty, data) in chunks {
            body.extend_from_slice(*ty);
            body.extend_from_slice(&((data.len() as u32) + 8).to_be_bytes());
            body.extend_from_slice(data);
        }
        let mut out = b"icns".to_vec();
        out.extend_from_slice(&((body.len() as u32) + 8).to_be_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn png(w: u32) -> Vec<u8> {
        let mut v = PNG_SIG.to_vec();
        v.extend_from_slice(&13u32.to_be_bytes());
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&w.to_be_bytes());
        v
    }

    /// RLE de n bytes iguais a v (repetições de até 130)
    fn rle(v: u8, mut n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while n >= 3 {
            let k = n.min(130);
            out.extend_from_slice(&[(k + 125) as u8, v]);
            n -= k;
        }
        if n > 0 {
            out.push((n - 1) as u8);
            out.extend(std::iter::repeat(v).take(n));
        }
        out
    }

    fn cands(d: &[u8]) -> Vec<Cand<'_>> {
        candidates(&chunks(d).unwrap()).into_iter().collect()
    }

    /// o primeiro pixel (B, G, R, A já pré-multiplicados) da melhor imagem sem codec
    fn px0(d: &[u8]) -> (u32, [u8; 4]) {
        let img = best(d).unwrap();
        (img.w, [img.px[0], img.px[1], img.px[2], img.px[3]])
    }

    #[test]
    fn rle_copia_e_repete() {
        assert_eq!(unpack(&[0x02, 1, 2, 3, 0x80, 9], 6), Some(vec![1, 2, 3, 9, 9, 9]));
        assert_eq!(unpack(&[0x05, 1], 6), None); // cortado
    }

    #[test]
    fn pega_o_png_mais_largo() {
        let d = icns(&[(b"ic07", png(128)), (b"TOC ", vec![1, 2, 3, 4]), (b"ic10", png(1024)), (b"ic08", png(256))]);
        assert_eq!(cands(&d)[0].data, png(1024).as_slice());
    }

    #[test]
    fn rgb_com_mascara_de_8_bits() {
        let mut rgb = rle(200, 256);
        rgb.extend(rle(100, 256));
        rgb.extend(rle(50, 256));
        let d = icns(&[(b"is32", rgb), (b"s8mk", vec![255; 256])]);
        assert_eq!(px0(&d), (16, [50, 100, 200, 255]));
    }

    #[test]
    fn it32_pula_os_4_zeros_e_usa_a_mascara() {
        let mut rgb = vec![0, 0, 0, 0];
        for v in [255, 0, 0] {
            rgb.extend(rle(v, 128 * 128));
        }
        let d = icns(&[(b"it32", rgb), (b"t8mk", vec![128; 128 * 128])]);
        assert_eq!(px0(&d), (128, [0, 0, 128, 128]));
    }

    #[test]
    fn argb_com_rle() {
        let mut a = b"ARGB".to_vec();
        for v in [255, 10, 20, 30] {
            a.extend(rle(v, 256));
        }
        assert_eq!(px0(&icns(&[(b"ic04", a)])), (16, [30, 20, 10, 255]));
    }

    #[test]
    fn paleta_de_8_bits_e_mascara_de_1_bit() {
        assert_eq!(mac8(0), [0xFF, 0xFF, 0xFF]);
        assert_eq!(mac8(214), [0, 0, 0x33]);
        assert_eq!(mac8(215), [0xEE, 0, 0]);
        assert_eq!(mac8(254), [0x11, 0x11, 0x11]);
        assert_eq!(mac8(255), [0, 0, 0]);
        let mut icn = vec![0u8; 128]; // imagem de 1 bit: tudo branco
        icn.extend(vec![0xFFu8; 128]); // máscara: tudo visível
        let d = icns(&[(b"ICN#", icn), (b"icl8", vec![215; 1024])]);
        assert_eq!(px0(&d), (32, [0, 0, 0xEE, 255])); // o icl8 ganha do ICN# no mesmo tamanho
    }

    #[test]
    fn so_1_bit_com_mascara() {
        let mut icn = vec![0xFFu8; 128]; // tudo preto
        icn.extend(vec![0u8; 128]); // máscara: tudo transparente
        assert_eq!(px0(&icns(&[(b"ICN#", icn)])), (32, [0, 0, 0, 0]));
    }

    #[test]
    fn maior_ganha_e_mais_cores_desempata() {
        let mut rgb16 = Vec::new();
        for _ in 0..3 {
            rgb16.extend(rle(1, 256));
        }
        let d = icns(&[(b"is32", rgb16), (b"icl4", vec![0; 512]), (b"ICN#", vec![0; 256])]);
        let c = cands(&d);
        assert_eq!((c[0].fmt, c[1].fmt, c[2].fmt), (Fmt::Idx4, Fmt::Bit1, Fmt::Rgb));
    }

    #[test]
    fn variante_aninhada_quando_nao_ha_outra() {
        let mut rgb = Vec::new();
        for v in [9, 8, 7] {
            rgb.extend(rle(v, 256));
        }
        let dentro = icns(&[(b"is32", rgb)]);
        let d = icns(&[(&[0xFD, 0xD9, 0x2F, 0xA8], dentro), (b"TOC ", vec![0; 8])]);
        assert_eq!(px0(&d), (16, [7, 8, 9, 255]));
    }

    #[test]
    fn aninhamento_profundo_nao_estoura_a_pilha() {
        // 10 000 níveis de "icns" dentro de "icns", sem imagem nenhuma: devolve None sem recursão sem fim
        let mut d: Vec<u8> = Vec::new();
        for _ in 0..10_000 {
            let mut f = b"icns".to_vec();
            f.extend_from_slice(&((d.len() + 8) as u32).to_be_bytes());
            f.extend_from_slice(&d);
            d = f;
        }
        assert!(best(&d).is_none());
    }

    #[test]
    fn bloco_cortado_no_fim_nao_perde_o_resto() {
        let mut d = icns(&[(b"ICN#", vec![0; 256])]);
        d.extend_from_slice(b"ic07");
        d.extend_from_slice(&999u32.to_be_bytes());
        let n = d.len() as u32;
        d[4..8].copy_from_slice(&n.to_be_bytes());
        assert_eq!(best(&d).map(|i| i.w), Some(32));
    }

    #[test]
    fn recusa_lixo_sem_travar() {
        let mut zero = b"icns".to_vec();
        zero.extend_from_slice(&16u32.to_be_bytes());
        zero.extend_from_slice(b"ic07");
        zero.extend_from_slice(&0u32.to_be_bytes());
        assert!(best(&zero).is_none());
        assert!(best(b"icns\0\0\0").is_none());
        let mut outro = icns(&[(b"ICN#", vec![0; 256])]);
        outro[0] = b'x';
        assert!(best(&outro).is_none());
        assert!(best(&icns(&[(b"it32", vec![0, 0, 0, 0, 0x7F])])).is_none()); // RLE cortado
    }
}
