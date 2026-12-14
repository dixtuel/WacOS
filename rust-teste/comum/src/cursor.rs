//! Recoloring of Windows static `.cur` cursors to support separate pointer fill and outline colors
//! (Accessibility → Pointer → Pointer outline/fill color). Off by default (`ponteiro_cor_custom=0`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::ajustes;
use crate::util::{from_w, pc, wz};
use crate::windows::core::PCWSTR;
use crate::windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use crate::windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
    REG_EXPAND_SZ, REG_SZ,
};
use crate::windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETCURSORS,
};

pub const KEY_CUSTOM: &str = "ponteiro_cor_custom";
pub const KEY_FILL: &str = "ponteiro_cor_preenchimento";
pub const KEY_OUTLINE: &str = "ponteiro_cor_contorno";
pub const DEFAULT_FILL: u32 = 0x000000;
pub const DEFAULT_OUTLINE: u32 = 0xFFFFFF;

const CUR_REG_KEY: &str = "Control Panel\\Cursors";

/// Static cursor roles in `HKCU\Control Panel\Cursors` and their Windows fallback filenames.
/// (`AppStarting` and `Wait` are animated `.ani` cursors and are left untouched.)
const STATIC_CURSORS: &[(&str, &str)] = &[
    ("Arrow", "aero_arrow.cur"),
    ("Help", "aero_helpsel.cur"),
    ("Crosshair", "cross_r.cur"),
    ("IBeam", "beam_r.cur"),
    ("NWPen", "aero_pen.cur"),
    ("No", "aero_unavail.cur"),
    ("SizeNS", "aero_ns.cur"),
    ("SizeWE", "aero_ew.cur"),
    ("SizeNWSE", "aero_nwse.cur"),
    ("SizeNESW", "aero_nesw.cur"),
    ("SizeAll", "aero_move.cur"),
    ("UpArrow", "aero_up.cur"),
    ("Hand", "aero_link.cur"),
];

pub fn parse_hex_rgb(s: &str) -> Option<u32> {
    let hex = s.trim().strip_prefix('#').unwrap_or_else(|| s.trim());
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(|v| v & 0x00FF_FFFF)
}

pub fn format_hex_rgb(rgb: u32) -> String {
    format!("#{:06X}", rgb & 0x00FF_FFFF)
}

pub fn is_custom_enabled() -> bool {
    ajustes::setting(KEY_CUSTOM, "0") == "1"
}

pub fn fill_rgb() -> u32 {
    parse_hex_rgb(&ajustes::setting(KEY_FILL, "#000000")).unwrap_or(DEFAULT_FILL)
}

pub fn outline_rgb() -> u32 {
    parse_hex_rgb(&ajustes::setting(KEY_OUTLINE, "#FFFFFF")).unwrap_or(DEFAULT_OUTLINE)
}

#[inline]
fn rgb_parts(rgb: u32) -> (f32, f32, f32) {
    let r = ((rgb >> 16) & 0xFF) as f32;
    let g = ((rgb >> 8) & 0xFF) as f32;
    let b = (rgb & 0xFF) as f32;
    (r, g, b)
}

#[inline]
fn blend_rgb(fill: (f32, f32, f32), outline: (f32, f32, f32), t_outline: f32) -> (u8, u8, u8) {
    let t_outline = t_outline.clamp(0.0, 1.0);
    let t_fill = 1.0 - t_outline;
    let r = (fill.0 * t_fill + outline.0 * t_outline).round().clamp(0.0, 255.0) as u8;
    let g = (fill.1 * t_fill + outline.1 * t_outline).round().clamp(0.0, 255.0) as u8;
    let b = (fill.2 * t_fill + outline.2 * t_outline).round().clamp(0.0, 255.0) as u8;
    (r, g, b)
}

#[inline]
fn u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline]
fn u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[inline]
fn i32_le(b: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn detect_light_outline(pix: &[u8], w: usize, h: usize) -> bool {
    let mut sum = 0.0f32;
    let mut count = 0usize;
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let (b, g, r, a) = (pix[i], pix[i + 1], pix[i + 2], pix[i + 3]);
            if a < 160 {
                continue;
            }
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            if max_c - min_c > 30 {
                continue;
            }
            let on_edge = x == 0
                || y == 0
                || x + 1 == w
                || y + 1 == h
                || pix[((y * w + (x - 1)) * 4) + 3] < 128
                || pix[((y * w + (x + 1)) * 4) + 3] < 128
                || pix[(((y - 1) * w + x) * 4) + 3] < 128
                || pix[(((y + 1) * w + x) * 4) + 3] < 128;
            if on_edge {
                sum += 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
                count += 1;
            }
        }
    }
    count == 0 || (sum / count as f32) >= 128.0
}

fn compute_near_opaque(pix: &[u8], w: usize, h: usize) -> Vec<bool> {
    let mut near = vec![false; w * h];
    for y in 0..h {
        let y0 = y.saturating_sub(1);
        let y1 = (y + 1).min(h - 1);
        for x in 0..w {
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(w - 1);
            let mut found = false;
            'nbr: for ny in y0..=y1 {
                for nx in x0..=x1 {
                    if pix[((ny * w + nx) * 4) + 3] >= 160 {
                        found = true;
                        break 'nbr;
                    }
                }
            }
            near[y * w + x] = found;
        }
    }
    near
}

/// Recolors all uncompressed 32bpp DIB frames inside a Windows `.cur` file.
/// Returns `None` when the file is invalid or contains no recolorable 32bpp frames (e.g. 1bpp cursors).
pub fn recolor_cur_bytes(data: &[u8], fill_rgb: u32, outline_rgb: u32) -> Option<Vec<u8>> {
    if data.len() < 6 {
        return None;
    }
    let reserved = u16_le(data, 0);
    let id_type = u16_le(data, 2);
    let count = u16_le(data, 4) as usize;
    if reserved != 0 || id_type != 2 || count == 0 {
        return None;
    }
    let dir_end = 6usize.checked_add(count.checked_mul(16)?)?;
    if dir_end > data.len() {
        return None;
    }

    let mut out = data.to_vec();
    let fill = rgb_parts(fill_rgb);
    let outline = rgb_parts(outline_rgb);
    let mut changed = false;

    for i in 0..count {
        let entry = 6 + i * 16;
        let bytes_in_res = u32_le(&out, entry + 8) as usize;
        let off = u32_le(&out, entry + 12) as usize;
        let Some(frame_end) = off.checked_add(bytes_in_res) else {
            continue;
        };
        if frame_end > out.len() || bytes_in_res < 40 {
            continue;
        }
        if &out[off..off + 4] == b"\x89PNG" {
            continue;
        }

        let bi_size = u32_le(&out, off) as usize;
        let bi_width = i32_le(&out, off + 4);
        let bi_height = i32_le(&out, off + 8);
        let bi_bit_count = u16_le(&out, off + 14);
        let bi_compression = u32_le(&out, off + 16);
        let bi_clr_used = u32_le(&out, off + 32) as usize;
        if bi_size < 40 || bi_bit_count != 32 || bi_compression != 0 || bi_width <= 0 || bi_height == 0 {
            continue;
        }

        let w = bi_width as usize;
        let h = (bi_height.unsigned_abs() as usize) / 2;
        if w == 0 || h == 0 {
            continue;
        }
        let Some(pal_bytes) = bi_clr_used.checked_mul(4) else {
            continue;
        };
        let Some(pix_off) = off.checked_add(bi_size).and_then(|v| v.checked_add(pal_bytes)) else {
            continue;
        };
        let Some(pix_len) = w.checked_mul(h).and_then(|px| px.checked_mul(4)) else {
            continue;
        };
        let Some(pix_end) = pix_off.checked_add(pix_len) else {
            continue;
        };
        if pix_end > frame_end {
            continue;
        }

        let pix = &mut out[pix_off..pix_end];
        let light_is_outline = detect_light_outline(pix, w, h);
        let near_opaque = if light_is_outline {
            Vec::new()
        } else {
            compute_near_opaque(pix, w, h)
        };

        for idx in 0..(w * h) {
            let p = idx * 4;
            let (b, g, r, a) = (pix[p], pix[p + 1], pix[p + 2], pix[p + 3]);
            if a == 0 {
                continue;
            }
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            if max_c - min_c > 30 {
                continue;
            }

            let lum = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
            let (nr, ng, nb) = if a < 160 {
                if light_is_outline {
                    if lum < 0.38 {
                        continue; // preserve dark drop shadow
                    }
                    (outline.0.round() as u8, outline.1.round() as u8, outline.2.round() as u8)
                } else {
                    if !near_opaque[idx] && a < 140 && lum < 0.35 {
                        continue; // preserve detached soft shadow
                    }
                    if near_opaque[idx] {
                        blend_rgb(fill, outline, 1.0 - lum)
                    } else {
                        continue;
                    }
                }
            } else {
                let t_outline = if light_is_outline { lum } else { 1.0 - lum };
                blend_rgb(fill, outline, t_outline)
            };

            pix[p] = nb;
            pix[p + 1] = ng;
            pix[p + 2] = nr;
        }
        changed = true;
    }

    if changed {
        Some(out)
    } else {
        None
    }
}

fn shell_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Shell"))
}

fn custom_dir() -> Option<PathBuf> {
    shell_dir().map(|d| d.join("cursor-cor"))
}

fn backup_path() -> Option<PathBuf> {
    shell_dir().map(|d| d.join("cursor-cor-antes.txt"))
}

fn state_path() -> Option<PathBuf> {
    custom_dir().map(|d| d.join("estado.txt"))
}

fn expand_env(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let mut buf = [0u16; 520];
    let n = unsafe { ExpandEnvironmentStringsW(pc(&wz(raw)), Some(&mut buf)) };
    if n == 0 || n as usize > buf.len() {
        raw.to_string()
    } else {
        from_w(&buf)
    }
}

fn read_reg_cur(name: Option<&str>) -> String {
    use crate::windows::Win32::System::Registry::{
        RegGetValueW, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    };
    let mut buf = [0u16; 520];
    let mut cb = (buf.len() * 2) as u32;
    let n = name.map(wz);
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            pc(&wz(CUR_REG_KEY)),
            n.as_ref().map(|x| pc(x)).unwrap_or(PCWSTR::null()),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut cb),
        )
        .is_ok()
    };
    if ok {
        from_w(&buf)
    } else {
        String::new()
    }
}

fn write_reg_cur(name: Option<&str>, val: &str, expand: bool) {
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, pc(&wz(CUR_REG_KEY)), 0, KEY_SET_VALUE, &mut k).is_err()
        {
            return;
        }
        let n = name.map(wz);
        let w = wz(val);
        let kind = if expand { REG_EXPAND_SZ } else { REG_SZ };
        let _ = RegSetValueExW(
            k,
            n.as_ref().map(|x| pc(x)).unwrap_or(PCWSTR::null()),
            0,
            kind,
            Some(std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2)),
        );
        let _ = RegCloseKey(k);
    }
}

fn broadcast_cursors() {
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETCURSORS,
            0,
            None,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        );
    }
}

/// Checks whether the active Windows cursor scheme currently points to generated cursors in `%APPDATA%\Shell\cursor-cor\`.
pub fn is_custom_active_in_registry() -> bool {
    let Some(dir) = custom_dir() else {
        return false;
    };
    let prefix = dir.to_string_lossy().to_lowercase();
    let arrow = expand_env(&read_reg_cur(Some("Arrow"))).to_lowercase();
    !arrow.is_empty() && arrow.starts_with(&prefix)
}

fn read_backup_map() -> Option<BTreeMap<String, String>> {
    let path = backup_path()?;
    ajustes::ler(&path).ok()
}

fn ensure_backup() -> Option<BTreeMap<String, String>> {
    let path = backup_path()?;
    if !is_custom_active_in_registry() || !path.is_file() {
        let mut map = BTreeMap::new();
        map.insert("(Default)".to_string(), read_reg_cur(None));
        for (reg, _) in STATIC_CURSORS {
            map.insert((*reg).to_string(), read_reg_cur(Some(reg)));
        }
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        ajustes::gravar(&path, &map).ok()?;
        return Some(map);
    }
    ajustes::ler(&path).ok()
}

fn resolve_source_path(base_val: &str, fallback: &str) -> String {
    let raw = if base_val.trim().is_empty() {
        format!("%SystemRoot%\\Cursors\\{fallback}")
    } else {
        base_val.to_string()
    };
    expand_env(&raw)
}

/// Generates recolored `.cur` files under `%APPDATA%\Shell\cursor-cor\`, updates `HKCU\Control Panel\Cursors`,
/// and applies them via `SPI_SETCURSORS`.
pub fn apply_colors(fill_rgb: u32, outline_rgb: u32) -> bool {
    let Some(dir) = custom_dir() else {
        return false;
    };
    let Some(base) = ensure_backup() else {
        return false;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }

    let mut applied = 0usize;
    for (reg, fallback) in STATIC_CURSORS {
        let base_val = base.get(*reg).map(String::as_str).unwrap_or("");
        let src = resolve_source_path(base_val, fallback);
        if src.to_ascii_lowercase().ends_with(".ani") {
            continue;
        }
        let recolored = std::fs::read(&src)
            .ok()
            .and_then(|bytes| recolor_cur_bytes(&bytes, fill_rgb, outline_rgb));
        if let Some(bytes) = recolored {
            let dst = dir.join(format!("{reg}.cur"));
            if std::fs::write(&dst, &bytes).is_ok() {
                write_reg_cur(Some(reg), &dst.to_string_lossy(), true);
                applied += 1;
                continue;
            }
        }
        write_reg_cur(Some(reg), base_val, true);
    }

    if let Some(sp) = state_path() {
        let stamp = format!("{}|{}", format_hex_rgb(fill_rgb), format_hex_rgb(outline_rgb));
        let _ = std::fs::write(sp, stamp.as_bytes());
    }
    if applied > 0 {
        broadcast_cursors();
    }
    applied > 0
}

/// Restores the original cursor scheme from `%APPDATA%\Shell\cursor-cor-antes.txt` and cleans up generated files.
pub fn restore_original() -> bool {
    let Some(map) = read_backup_map() else {
        if let Some(dir) = custom_dir() {
            let _ = std::fs::remove_dir_all(dir);
        }
        return false;
    };

    if is_custom_active_in_registry() {
        for (k, v) in &map {
            if k == "(Default)" {
                write_reg_cur(None, v, false);
            } else {
                write_reg_cur(Some(k), v, true);
            }
        }
        broadcast_cursors();
    }

    if let Some(bp) = backup_path() {
        let _ = std::fs::remove_file(bp);
    }
    if let Some(dir) = custom_dir() {
        let _ = std::fs::remove_dir_all(dir);
    }
    true
}

/// Synchronizes the system cursor scheme with `ajustes.txt` without redundant rewrites when unchanged.
pub fn sync() {
    if is_custom_enabled() {
        let fill = fill_rgb();
        let outline = outline_rgb();
        let desired = format!("{}|{}", format_hex_rgb(fill), format_hex_rgb(outline));
        let same_stamp = state_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .is_some_and(|cur| cur.trim() == desired);
        if is_custom_active_in_registry() && same_stamp {
            return;
        }
        let _ = apply_colors(fill, outline);
    } else if is_custom_active_in_registry() {
        let _ = restore_original();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_cur_32bpp(w: u8, h: u8, hx: u16, hy: u16, pixels_bgra: &[[u8; 4]]) -> Vec<u8> {
        let w_us = w as usize;
        let h_us = h as usize;
        assert_eq!(pixels_bgra.len(), w_us * h_us);
        let and_row_bytes = ((w_us + 31) / 32) * 4;
        let and_bytes = and_row_bytes * h_us;
        let img_bytes = 40 + w_us * h_us * 4 + and_bytes;
        let off = 6 + 16;

        let mut out = Vec::with_capacity(off + img_bytes);
        // ICONDIR
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        // ICONDIRENTRY
        out.push(w);
        out.push(h);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&hx.to_le_bytes());
        out.extend_from_slice(&hy.to_le_bytes());
        out.extend_from_slice(&(img_bytes as u32).to_le_bytes());
        out.extend_from_slice(&(off as u32).to_le_bytes());
        // BITMAPINFOHEADER
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&(w as i32).to_le_bytes());
        out.extend_from_slice(&((h as i32) * 2).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&((w_us * h_us * 4 + and_bytes) as u32).to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        for p in pixels_bgra {
            out.extend_from_slice(p);
        }
        out.resize(off + img_bytes, 0);
        out
    }

    fn read_px(cur: &[u8], idx: usize) -> [u8; 4] {
        let off = u32_le(cur, 6 + 12) as usize + 40 + idx * 4;
        [cur[off], cur[off + 1], cur[off + 2], cur[off + 3]]
    }

    #[test]
    fn hex_rgb_parse_and_format() {
        assert_eq!(parse_hex_rgb("#FF3B30"), Some(0xFF3B30));
        assert_eq!(parse_hex_rgb("  007aff "), Some(0x007AFF));
        assert_eq!(parse_hex_rgb("#12345"), None);
        assert_eq!(parse_hex_rgb("#ZZZZZZ"), None);
        assert_eq!(format_hex_rgb(0x12AB04), "#12AB04");
    }

    #[test]
    fn recolor_macos_arrow_fill_outline_shadow_and_chromatic() {
        // 5x5 cursor:
        // row 0: transparent
        // row 1: white outline ring around black core + red chromatic corner
        // row 4: semi-transparent dark drop shadow
        #[rustfmt::skip]
        let mut px = vec![[0u8, 0, 0, 0]; 25];
        for y in 1..=3 {
            for x in 1..=3 {
                px[y * 5 + x] = if x == 2 && y == 2 {
                    [0, 0, 0, 255] // black fill interior
                } else {
                    [255, 255, 255, 255] // white outline
                };
            }
        }
        px[0] = [0, 0, 0, 90]; // semi-transparent dark drop shadow
        px[20] = [10, 20, 240, 255]; // chromatic red pixel (BGR)
        px[4] = [255, 255, 255, 120]; // semi-transparent white AA on outer border

        let src = make_cur_32bpp(5, 5, 2, 3, &px);
        let fill = 0x112233;
        let outline = 0xAABBCC;
        let dst = recolor_cur_bytes(&src, fill, outline).expect("should recolor 32bpp cur");

        // Hotspot must stay preserved
        assert_eq!(u16_le(&dst, 6 + 4), 2);
        assert_eq!(u16_le(&dst, 6 + 6), 3);

        // Interior gets fill_rgb (BGRA: 0x33, 0x22, 0x11, 255)
        assert_eq!(read_px(&dst, 2 * 5 + 2), [0x33, 0x22, 0x11, 255]);
        // White outline gets outline_rgb (BGRA: 0xCC, 0xBB, 0xAA, 255)
        assert_eq!(read_px(&dst, 1 * 5 + 1), [0xCC, 0xBB, 0xAA, 255]);
        // Semi-transparent dark shadow untouched
        assert_eq!(read_px(&dst, 0), [0, 0, 0, 90]);
        // Chromatic pixel untouched
        assert_eq!(read_px(&dst, 20), [10, 20, 240, 255]);
        // Semi-transparent white AA gets outline_rgb with original alpha
        assert_eq!(read_px(&dst, 4), [0xCC, 0xBB, 0xAA, 120]);
    }

    #[test]
    fn recolor_aero_arrow_dark_outline_polarity() {
        // 5x5 Windows Aero cursor: black outline around white interior
        let mut px = vec![[0u8, 0, 0, 0]; 25];
        for y in 1..=3 {
            for x in 1..=3 {
                px[y * 5 + x] = if x == 2 && y == 2 {
                    [255, 255, 255, 255] // white interior
                } else {
                    [0, 0, 0, 255] // black outline
                };
            }
        }
        let src = make_cur_32bpp(5, 5, 1, 1, &px);
        let fill = 0xFF5500;
        let outline = 0x00AA44;
        let dst = recolor_cur_bytes(&src, fill, outline).expect("should recolor Aero cur");

        // White interior gets fill_rgb (BGRA: 0x00, 0x55, 0xFF, 255)
        assert_eq!(read_px(&dst, 2 * 5 + 2), [0x00, 0x55, 0xFF, 255]);
        // Black outline gets outline_rgb (BGRA: 0x44, 0xAA, 0x00, 255)
        assert_eq!(read_px(&dst, 1 * 5 + 1), [0x44, 0xAA, 0x00, 255]);
    }

    #[test]
    fn recolor_ignores_1bpp_cursor() {
        let mut cur = vec![0u8; 6 + 16 + 40 + 8 + 4 + 4];
        cur[2] = 2; // CUR
        cur[4] = 1; // count = 1
        cur[6] = 1; // w
        cur[7] = 1; // h
        let img_bytes = 40u32 + 8 + 8;
        let off = 22u32;
        cur[14..18].copy_from_slice(&img_bytes.to_le_bytes());
        cur[18..22].copy_from_slice(&off.to_le_bytes());
        cur[22..26].copy_from_slice(&40u32.to_le_bytes());
        cur[26..30].copy_from_slice(&1i32.to_le_bytes());
        cur[30..34].copy_from_slice(&2i32.to_le_bytes());
        cur[34..36].copy_from_slice(&1u16.to_le_bytes());
        cur[36..38].copy_from_slice(&1u16.to_le_bytes()); // 1bpp
        assert!(recolor_cur_bytes(&cur, 0xFF0000, 0x00FF00).is_none());
    }
}
