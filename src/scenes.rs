//! The wallpapers. Each knows where its clock stands and which colours suit its sky.
use crate::{config::Config, render::CLOCKS};

#[derive(Clone)]
pub struct Scene {
    pub id: &'static str,
    pub name: &'static str,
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
    /// How strong the light has to be to show against this sky; 1 is right for a night sky.
    pub power: f32,
    /// Height of a separate weather line; without it the weather follows the date.
    pub weather: Option<f32>,
}
macro_rules! files { ($n:literal) => { (
    include_bytes!(concat!("../assets/scenes/", $n, ".jpg")),
    include_bytes!(concat!("../assets/scenes/", $n, ".png")),
    include_bytes!(concat!("../assets/scenes/", $n, "_small.jpg")),
) } }
macro_rules! scene { ($id:literal, $en:literal, $($k:ident: $v:expr),* $(,)?) => {{
    const F: (&[u8], &[u8], &[u8]) = files!($id);
    Scene { id: $id, name: $en, photo: F.0, mask: F.1, small: F.2, $($k: $v),* }
}} }

const NIGHT: Scene = Scene {
    id: "night", name: "Mountain lake at night", photo: &[], mask: &[], small: &[],
    anchor: 0.5, middle: 50.0, top: 14.6, scale: 1.0, tint: 0xE4EEEA, foot: 0xDEB79F, ink: 1.0, text: 0xDFE9E6,
    glow: (0xD98A63, 0x6B8C87), power: 1.0, weather: Some(44.2),
};
static BUILT_IN: &[Scene] = &[
    #[cfg(night)]
    Scene { photo: include_bytes!("../assets/scenes/night.jpg"), mask: include_bytes!("../assets/scenes/night.png"), small: include_bytes!("../assets/scenes/night_small.jpg"), ..NIGHT },
    scene!("halfdome", "Half Dome under the stars", anchor: 0.0, middle: 50.0, top: 6.0, scale: 0.92,
        tint: 0xDCE9F2, foot: 0xB9CBDA, ink: 1.0, text: 0xE6EFF5, glow: (0xA9D2FF, 0x6E9CCB), power: 1.2, weather: None),
    scene!("dolomites", "Dolomites in the clouds", anchor: 0.0, middle: 50.0, top: 6.0, scale: 0.92,
        tint: 0x35424D, foot: 0x5C5650, ink: 1.25, text: 0x2B363F, glow: (0xFF7A45, 0xFFAE8A), power: 1.5, weather: None),
    scene!("valley", "Yosemite valley", anchor: 0.1, middle: 57.0, top: 11.5, scale: 0.72,
        tint: 0xFFFFFF, foot: 0xF6E3CB, ink: 1.35, text: 0xFFFFFF, glow: (0xFFB45C, 0xFFDDB0), power: 1.5, weather: None),
    scene!("matterhorn", "Matterhorn", anchor: 0.2, middle: 50.0, top: 9.5, scale: 1.0,
        tint: 0xFFFFFF, foot: 0xFFFFFF, ink: 1.3, text: 0xFFFFFF, glow: (0xFF9A5C, 0xFFD9A8), power: 1.5, weather: None),
    scene!("seceda", "Seceda", anchor: 0.0, middle: 45.0, top: 9.5, scale: 1.0,
        tint: 0xF2F7FB, foot: 0xDCE8F0, ink: 1.2, text: 0xFFFFFF, glow: (0xFF9E6B, 0xFFD0B0), power: 1.5, weather: None),
    scene!("milkyway", "Milky Way", anchor: 0.0, middle: 50.0, top: 14.0, scale: 1.0,
        tint: 0xE6EAF2, foot: 0xD9D3E0, ink: 1.0, text: 0xE6EAF2, glow: (0x9DB4F0, 0x6D7FB5), power: 1.2, weather: None),
    scene!("layers", "Misty ridges", anchor: 0.0, middle: 50.0, top: 5.5, scale: 1.0,
        tint: 0xFFFFFF, foot: 0xFFF3D6, ink: 1.4, text: 0x5A3A3A, glow: (0xFF4F7B, 0xFF9A7A), power: 1.5, weather: None),
    scene!("fuji", "Mount Fuji", anchor: 0.2, middle: 50.0, top: 8.0, scale: 1.0,
        tint: 0xFFF0E4, foot: 0xFFD9BF, ink: 1.0, text: 0xFFF0E4, glow: (0xFF6A3D, 0xFFA07A), power: 1.5, weather: None),
    scene!("amadablam", "Ama Dablam", anchor: 0.0, middle: 50.0, top: 7.0, scale: 1.0,
        tint: 0xF4F9FF, foot: 0xDDEBFA, ink: 1.2, text: 0xFFFFFF, glow: (0xFFCF8A, 0xFFEFD2), power: 1.5, weather: None),
    scene!("gold", "Brauneck sunrise", anchor: 0.0, middle: 50.0, top: 4.0, scale: 0.85,
        tint: 0xFFF6DC, foot: 0xFFE9B0, ink: 1.35, text: 0x5E3500, glow: (0xFF4F24, 0xFF8433), power: 1.5, weather: None),
    scene!("kangchenjunga", "Kangchenjunga", anchor: 0.15, middle: 47.0, top: 7.5, scale: 1.0,
        tint: 0xFFFFFF, foot: 0xEAF3FB, ink: 1.3, text: 0xFFFFFF, glow: (0xFFCF85, 0xFFF0D6), power: 1.5, weather: None),
    scene!("dune", "Desert dune", anchor: 0.4, middle: 50.0, top: 17.0, scale: 1.0,
        tint: 0xFFFFFF, foot: 0xFFFFFF, ink: 1.4, text: 0x3A4A78, glow: (0xFF6E3A, 0xFF9FA0), power: 1.5, weather: None),
    scene!("sherburne", "Lake Sherburne", anchor: 0.0, middle: 64.0, top: 4.3, scale: 0.85,
        tint: 0xFFFFFF, foot: 0xFFFFFF, ink: 1.3, text: 0xFFFFFF, glow: (0xFF9466, 0xFFD3B8), power: 1.5, weather: None),
];
/// Where a photo that may not be in the public version is kept, so that an update doesn't lose it.
fn own(name: &str) -> std::path::PathBuf { crate::config::dir().join("wallpapers").join(name) }

/// Every wallpaper there is on this computer.
pub fn all() -> &'static [Scene] {
    static ALL: std::sync::OnceLock<Vec<Scene>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        #[allow(unused_mut)]
        let mut v: Vec<Scene> = BUILT_IN.to_vec();
        #[cfg(night)]
        for (name, data) in [("night.jpg", v[0].photo), ("night.png", v[0].mask), ("night_small.jpg", v[0].small)] {
            if !own(name).exists() { let _ = std::fs::create_dir_all(own("")); let _ = std::fs::write(own(name), data); }
        }
        #[cfg(not(night))]
        if let (Ok(photo), Ok(mask), Ok(small)) = (std::fs::read(own("night.jpg")), std::fs::read(own("night.png")), std::fs::read(own("night_small.jpg"))) {
            v.insert(0, Scene { photo: photo.leak(), mask: mask.leak(), small: small.leak(), ..NIGHT.clone() });
        }
        v
    })
}
impl Scene {
    /// Width and height of the photo in pixels.
    pub fn resolution(&self) -> (u32, u32) {
        image::ImageReader::new(std::io::Cursor::new(self.photo)).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok()).unwrap_or_default()
    }
    /// Photographer and licence.
    pub fn credit(&self) -> Option<String> {
        include_str!("../assets/scenes/credits.txt").lines().find_map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            (f[0] == self.id).then(|| format!("{}, {}", f[2], f[3]))
        })
    }
}
pub fn index(id: &str) -> usize { all().iter().position(|s| s.id == id).unwrap_or(0) }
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
