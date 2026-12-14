//! Direct2D weather backgrounds based on Open-Meteo conditions.

use crate::app2d::load_bitmap_bytes;
use crate::{ell, linear, pt, radial, rf, rgb, Cor, Ponto, RectF};
use windows::Win32::Foundation::BOOL;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

pub fn windows_reduces_motion() -> bool {
    let mut enabled = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION, 0, Some((&mut enabled as *mut BOOL).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    !enabled.as_bool()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sky {
    Clear,
    Clouds(u8),
    Fog,
    Rain(u8),
    Snow(u8),
    Storm,
    Unknown,
}

impl Sky {
    pub fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Clear,
            1..=3 => Self::Clouds(code as u8),
            45 | 48 => Self::Fog,
            51 | 53 | 55 | 56 | 57 => Self::Rain(1),
            61 | 63 | 66 | 80 | 81 => Self::Rain(2),
            65 | 67 | 82 => Self::Rain(3),
            71 | 77 | 85 => Self::Snow(1),
            73 | 75 | 86 => Self::Snow(2),
            95..=97 | 99 => Self::Storm,
            _ => Self::Unknown,
        }
    }

    pub fn moves(self, day: bool) -> bool {
        self != Self::Unknown && !(self == Self::Clear && day)
    }

    pub fn colors(self, day: bool) -> (Cor, Cor) {
        let (top, horizon) = match (self, day) {
            (Self::Clear | Self::Clouds(1..=2), true) => ((22, 81, 148), (50, 124, 165)),
            (Self::Clear | Self::Clouds(1..=2), false) => ((12, 19, 46), (40, 53, 95)),
            (Self::Clouds(_), true) => ((48, 66, 91), (81, 109, 133)),
            (Self::Clouds(_), false) => ((21, 29, 52), (53, 67, 91)),
            (Self::Fog, true) => ((44, 68, 77), (85, 116, 120)),
            (Self::Fog, false) => ((24, 38, 49), (55, 77, 83)),
            (Self::Rain(_), true) => ((31, 53, 77), (57, 85, 108)),
            (Self::Rain(_), false) => ((12, 23, 43), (37, 54, 73)),
            (Self::Snow(_), true) => ((47, 63, 94), (87, 113, 145)),
            (Self::Snow(_), false) => ((16, 28, 54), (54, 72, 105)),
            (Self::Storm, true) => ((26, 32, 56), (55, 66, 95)),
            (Self::Storm, false) => ((14, 17, 38), (39, 46, 73)),
            (Self::Unknown, _) => ((38, 57, 80), (65, 90, 112)),
        };
        (rgb(top.0, top.1, top.2, 1.0), rgb(horizon.0, horizon.1, horizon.2, 1.0))
    }

    fn photo(self, day: bool) -> Option<(Photo, f32, f32)> {
        let (photo, opacity_day, opacity_night, travel) = match self {
            Self::Clear if day => (Photo::Clear, 1.0, 1.0, 0.0),
            Self::Clear => (Photo::Night, 0.95, 0.95, 0.022),
            Self::Clouds(1) => (Photo::PartlyCloudy, 0.72, 0.23, 0.075),
            Self::Clouds(2) => (Photo::PartlyCloudy, 0.98, 0.28, 0.10),
            Self::Clouds(_) => (Photo::Overcast, 0.94, 0.38, 0.09),
            Self::Fog => (Photo::Overcast, 0.41, 0.22, 0.06),
            Self::Rain(_) | Self::Storm => (Photo::Rain, 0.96, 0.60, 0.10),
            Self::Snow(_) => (Photo::Snow, 0.94, 0.36, 0.06),
            Self::Unknown => return None,
        };
        Some((photo, if day { opacity_day } else { opacity_night }, travel))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Photo {
    Clear,
    PartlyCloudy,
    Overcast,
    Rain,
    Snow,
    Night,
}

impl Photo {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Clear => include_bytes!("../assets/sky/clear.jpg"),
            Self::PartlyCloudy => include_bytes!("../assets/sky/partly-cloudy.jpg"),
            Self::Overcast => include_bytes!("../assets/sky/overcast.jpg"),
            Self::Rain => include_bytes!("../assets/sky/rain.jpg"),
            Self::Snow => include_bytes!("../assets/sky/snow.jpg"),
            Self::Night => include_bytes!("../assets/sky/night.jpg"),
        }
    }
}

#[derive(Default)]
pub struct SkyPhotos {
    source: Option<(Photo, ID2D1RenderTarget)>,
    bitmap: Option<ID2D1Bitmap>,
}

impl SkyPhotos {
    fn bitmap(&mut self, target: &ID2D1RenderTarget, photo: Photo) -> Option<&ID2D1Bitmap> {
        if !self.source.as_ref().is_some_and(|(key, previous)| *key == photo && previous == target) {
            self.bitmap = load_bitmap_bytes(target, photo.bytes());
            self.source = Some((photo, target.clone()));
        }
        self.bitmap.as_ref()
    }

    pub fn draw(&mut self, target: &ID2D1RenderTarget, area: RectF, sky: Sky, day: bool, seconds: f32, wind: f32) {
        if area.right <= area.left || area.bottom <= area.top {
            return;
        }
        let (top, horizon) = sky.colors(day);
        let stops = [(0.0, top), (0.65, horizon), (1.0, top)];
        gradient(target, area, &stops);
        let Some((photo, opacity, travel)) = sky.photo(day) else { return };
        unsafe { target.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED) };
        if let Some(bitmap) = self.bitmap(target, photo) {
            photo_background(target, bitmap, area, opacity, travel, seconds);
        }
        match sky {
            Sky::Fog => fog(target, area, seconds, day),
            Sky::Rain(level) => rain(target, area, seconds, level, wind),
            Sky::Snow(level) => snow(target, area, seconds, level, wind),
            Sky::Storm => {
                storm_light(target, area, seconds);
                rain(target, area, seconds, 3, wind);
            }
            _ => {}
        }
        // Soften the photo behind the weather data to keep the text readable.
        let stops = [
            (0.0, rgb(8, 18, 34, 0.10)),
            (0.28, rgb(8, 18, 34, 0.26)),
            (1.0, rgb(8, 18, 34, 0.36)),
        ];
        gradient(target, area, &stops);
        unsafe { target.PopAxisAlignedClip() };
    }
}

fn gradient(target: &ID2D1RenderTarget, area: RectF, stops: &[(f32, Cor)]) {
    unsafe {
        if let Some(brush) = linear(target, stops, pt(area.left, area.top), pt(area.left, area.bottom)) {
            target.FillRectangle(&area, &brush);
        } else if let Ok(brush) = target.CreateSolidColorBrush(&stops[0].1, None) {
            target.FillRectangle(&area, &brush);
        }
    }
}

fn photo_background(target: &ID2D1RenderTarget, bitmap: &ID2D1Bitmap, area: RectF, opacity: f32, travel: f32, seconds: f32) {
    let image = unsafe { bitmap.GetSize() };
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let scale = (image.width / width).min(image.height / height) / (1.0 + travel * 2.2);
    let (crop_w, crop_h) = (width * scale, height * scale);
    let spare = (image.width - crop_w) * 0.5;
    let x = spare + spare.min(image.width * travel) * (seconds * 0.039).sin();
    let y = (image.height - crop_h) * 0.5;
    let crop = rf(x, y, x + crop_w, y + crop_h);
    unsafe {
        target.DrawBitmap(bitmap, Some(&area), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, Some(&crop));
    }
}

fn noise(seed: u32) -> f32 {
    let seed = seed.wrapping_add(1).wrapping_mul(0x9e37_79b9);
    let seed = (seed ^ (seed >> 16)).wrapping_mul(0x85eb_ca6b);
    ((seed ^ (seed >> 13)) >> 8) as f32 / 16_777_216.0
}

fn soft_brush(target: &ID2D1RenderTarget, tint: Cor) -> Option<ID2D1RadialGradientBrush> {
    let fade = |a| Cor { a: tint.a * a, ..tint };
    let stops = [(0.0, tint), (0.38, fade(0.72)), (0.72, fade(0.24)), (1.0, fade(0.0))];
    unsafe { radial(target, &stops, pt(0.0, 0.0), pt(0.0, 0.0), 1.0, 1.0) }
}

fn glow(target: &ID2D1RenderTarget, brush: &ID2D1RadialGradientBrush, center: Ponto, rx: f32, ry: f32, opacity: f32) {
    unsafe {
        brush.SetCenter(center);
        brush.SetRadiusX(rx);
        brush.SetRadiusY(ry);
        brush.SetOpacity(opacity);
        target.FillEllipse(&ell(center, rx, ry), brush);
    }
}

fn fog(target: &ID2D1RenderTarget, area: RectF, seconds: f32, day: bool) {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let tint = if day { rgb(200, 222, 225, 0.40) } else { rgb(143, 175, 185, 0.34) };
    let Some(brush) = soft_brush(target, tint) else { return };
    for layer in 0..4 {
        let n = layer * 17 + 311;
        let radius = width * (0.35 + noise(n) * 0.42);
        let span = width + 2.0 * radius;
        for i in 0..3 {
            let phase = (i as f32 / 3.0 + noise(n + 1) + seconds * (2.0 + layer as f32 * 3.0) / span).rem_euclid(1.0);
            let x = area.left - radius + phase * span;
            let lift = (seconds * 0.062 + noise(n + 8 + i) * 6.0).sin() * 0.028;
            let y = area.top + height * (0.28 + layer as f32 * 0.17 + noise(n + 2 + i) * 0.17 + lift);
            glow(target, &brush, pt(x, y), radius, height * (0.09 + noise(n + 5 + i) * 0.17), 0.45 + noise(n + 2 + i) * 0.45);
        }
    }
}

fn storm_light(target: &ID2D1RenderTarget, area: RectF, seconds: f32) {
    let strength = (1.0 - (seconds.rem_euclid(15.0) - 9.0).abs() / 0.53).max(0.0).powi(2);
    if strength > 0.0 {
        if let Some(brush) = soft_brush(target, rgb(184, 194, 240, 0.33)) {
            let (width, height) = (area.right - area.left, area.bottom - area.top);
            glow(target, &brush, pt(area.left + width * 0.81, area.top + height * 0.16), width * 0.4, height * 0.35, strength);
        }
    }
}

fn rain(target: &ID2D1RenderTarget, area: RectF, seconds: f32, level: u8, wind: f32) {
    let width = area.right - area.left;
    let height = area.bottom - area.top;
    let count = ((width / 5.0) as u32).clamp(28, 190) * u32::from(level) / 2;
    let slope = 0.14 + wind.max(0.0).min(90.0) * 0.007;
    let Ok(brush) = (unsafe { target.CreateSolidColorBrush(&rgb(187, 216, 248, 1.0), None) }) else { return };
    for i in 0..count {
        let k = i * 7 + 101;
        let depth = 0.20 + noise(k) * 0.80;
        let length = (5.0 + f32::from(level) * 8.0) * depth;
        let dx = length * slope;
        let fall = seconds * (160.0 + 320.0 * depth);
        let y = area.top - length + (noise(k + 1) * height + fall).rem_euclid(height + 2.0 * length);
        let x = area.left - length + (noise(k + 2) * width - fall * slope).rem_euclid(width + 2.0 * length);
        let weight = 0.35 + depth * 0.72;
        let mid = pt(x - dx * 0.44, y + length * 0.44);
        unsafe {
            brush.SetOpacity(0.055 + depth * 0.10);
            target.DrawLine(pt(x, y), mid, &brush, weight, None);
            brush.SetOpacity(0.08 + depth * 0.24);
            target.DrawLine(mid, pt(x - dx, y + length), &brush, weight, None);
        }
    }
}

fn snow(target: &ID2D1RenderTarget, area: RectF, seconds: f32, level: u8, wind: f32) {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let count = (((width * height).sqrt() / 12.0) as u32).clamp(14, 76) * u32::from(level);
    let breeze = 4.0 + wind.max(0.0).min(85.0) * 0.48;
    let Ok(brush) = (unsafe { target.CreateSolidColorBrush(&rgb(232, 244, 255, 1.0), None) }) else { return };
    let blur = soft_brush(target, rgb(232, 244, 255, 0.70));
    // Nearby flakes cross the screen faster and appear slightly out of focus.
    for i in 0..count {
        let k = i * 9 + 201;
        let depth = noise(k);
        let sway = (seconds * (0.56 + depth * 0.54) + noise(k + 1) * std::f32::consts::TAU).sin();
        let drift = sway * (3.0 + depth * 17.0);
        let x = area.left - 28.0 + (noise(k + 2) * width + seconds * breeze * (0.35 + depth)).rem_euclid(width + 56.0) + drift;
        let y = area.top - 8.0 + (noise(k + 3) * height + seconds * (10.0 + 46.0 * depth)).rem_euclid(height + 16.0);
        let radius = 0.48 + depth * depth * (1.45 + noise(k + 4) * 2.05);
        let aspect = 0.75 + sway * 0.18;
        if let Some(brush) = blur.as_ref().filter(|_| depth > 0.82) {
            glow(target, brush, pt(x, y), radius * 1.7, radius * (1.2 + aspect * 0.3), 0.68);
        }
        unsafe {
            brush.SetOpacity(0.20 + depth * 0.59);
            target.FillEllipse(&ell(pt(x, y), radius, radius * aspect), &brush);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Photo, Sky};

    #[test]
    fn classifies_weather_effects_and_motion() {
        for (code, sky) in [
            (0, Sky::Clear), (1, Sky::Clouds(1)), (3, Sky::Clouds(3)), (48, Sky::Fog),
            (55, Sky::Rain(1)), (63, Sky::Rain(2)), (82, Sky::Rain(3)), (77, Sky::Snow(1)),
            (86, Sky::Snow(2)), (97, Sky::Storm), (-1, Sky::Unknown),
        ] {
            assert_eq!(Sky::from_code(code), sky);
        }
        assert!(!Sky::Clear.moves(true));
        assert!(Sky::Clear.moves(false));
        assert!(Sky::Fog.moves(false));
        assert!(!Sky::Unknown.moves(true));
    }

    #[test]
    fn all_snow_codes_use_the_winter_photo_and_animate() {
        for code in [71, 73, 75, 77, 85, 86] {
            let sky = Sky::from_code(code);
            for day in [true, false] {
                assert!(sky.moves(day));
                assert!(sky.photo(day).is_some_and(|(photo, _, _)| photo == Photo::Snow));
            }
        }
    }
}
