//! The built-in wallpapers. Each knows where its clock stands and which colours suit its sky.
use crate::{config::Config, render::CLOCKS};

pub struct Scene {
    pub id: &'static str,
    pub name: (&'static str, &'static str),
    pub photo: &'static [u8],
    /// White where something stands in front of the clock.
    pub mask: &'static [u8],
    pub small: &'static [u8],
    /// Which part stays in view when the screen is wider than the photo: 0 is the top, 0.5 the middle.
    pub anchor: f32,
    /// Middle and top of the clock in u (1% of the photo's width), and its size compared to the night scene.
    pub middle: f32,
    pub top: f32,
    pub scale: f32,
    /// Clock colours at the top and the bottom, and how strongly the opacity setting counts here.
    pub tint: u32,
    pub foot: u32,
    pub ink: f32,
    /// The small text.
    pub text: u32,
    /// The music light near the skyline and higher up.
    pub glow: (u32, u32),
    /// Height of a separate weather line; without it the weather follows the date.
    pub weather: Option<f32>,
}
macro_rules! files { ($n:literal) => { (
    include_bytes!(concat!("../assets/scenes/", $n, ".jpg")),
    include_bytes!(concat!("../assets/scenes/", $n, ".png")),
    include_bytes!(concat!("../assets/scenes/", $n, "_small.jpg")),
) } }
macro_rules! scene { ($id:literal, $en:literal, $nl:literal, $($k:ident: $v:expr),* $(,)?) => {{
    const F: (&[u8], &[u8], &[u8]) = files!($id);
    Scene { id: $id, name: ($en, $nl), photo: F.0, mask: F.1, small: F.2, $($k: $v),* }
}} }

pub static SCENES: &[Scene] = &[
    #[cfg(night)]
    scene!("night", "Mountain lake at night", "Bergmeer bij nacht", anchor: 0.5, middle: 50.0, top: 14.6, scale: 1.0,
        tint: 0xE4EEEA, foot: 0xDEB79F, ink: 1.0, text: 0xDFE9E6, glow: (0xD98A63, 0x6B8C87), weather: Some(44.2)),
    scene!("halfdome", "Half Dome under the stars", "Half Dome onder de sterren", anchor: 0.0, middle: 50.0, top: 6.0, scale: 0.92,
        tint: 0xDCE9F2, foot: 0xB9CBDA, ink: 1.0, text: 0xE6EFF5, glow: (0x9CC4E6, 0x4E7596), weather: None),
    scene!("dolomites", "Dolomites in the clouds", "Dolomieten in de wolken", anchor: 0.0, middle: 50.0, top: 6.0, scale: 0.92,
        tint: 0x35424D, foot: 0x5C5650, ink: 1.25, text: 0x2B363F, glow: (0xFFB877, 0xFFE0BD), weather: None),
    scene!("steppe", "Green plains", "Groene vlakte", anchor: 0.3, middle: 50.0, top: 9.0, scale: 1.0,
        tint: 0xFFFFFF, foot: 0xFFFFFF, ink: 1.35, text: 0xFFFFFF, glow: (0xFFE7A8, 0xFFFBEA), weather: None),
    scene!("valley", "Yosemite valley", "Yosemitevallei", anchor: 0.1, middle: 57.0, top: 11.5, scale: 0.72,
        tint: 0xFFFFFF, foot: 0xF6E3CB, ink: 1.35, text: 0xFFFFFF, glow: (0xFFC680, 0xD5DEE6), weather: None),
    scene!("tarn", "Autumn lake", "Herfstmeer", anchor: 0.0, middle: 36.0, top: 6.0, scale: 0.8,
        tint: 0x1F3E49, foot: 0x40535A, ink: 1.2, text: 0x18323B, glow: (0xFFB56B, 0xFFE3C2), weather: None),
];
pub fn index(id: &str) -> usize { SCENES.iter().position(|s| s.id == id).unwrap_or(0) }
pub fn hex(v: u32) -> [f32; 3] { [16, 8, 0].map(|s| ((v >> s) & 255) as f32 / 255.0) }

/// Where the clock goes, in u.
pub struct Layout { pub em: f32, pub top: f32, pub middle: f32, pub date: f32 }
impl Scene {
    /// `fit` is below 1 on screens too narrow for the full clock.
    pub fn layout(&self, cfg: &Config, fit: f32) -> Layout {
        let c = &CLOCKS[cfg.font];
        let full = c.size * self.scale * cfg.clock_size_percent / 100.0;
        // A smaller clock moves down, so that it still stands behind the ridge.
        let y = self.top - cfg.clock_height / 10.0 + (1.0 - fit) * 0.62 * full;
        Layout { em: full * fit, top: y + c.nudge * full * fit, middle: self.middle, date: y - 2.5 }
    }
    /// Clock colours: the scene's own, or the chosen one with a hint of the scene at the bottom.
    pub fn colors(&self, cfg: &Config) -> ([f32; 3], [f32; 3]) {
        let foot = hex(self.foot);
        match cfg.color() {
            Some(c) => (c, std::array::from_fn(|i| c[i] * 0.7 + foot[i] * 0.3)),
            None => (hex(self.tint), foot),
        }
    }
    pub fn opacity(&self, cfg: &Config) -> f32 { (cfg.clock_opacity_percent / 100.0 * self.ink).min(1.0) }
}
