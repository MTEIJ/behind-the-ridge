//! Draws one monitor with Direct2D. All sizes are in `u`: 1% of the width of the (cover-fitted) photo.
use crate::{audio::BANDS, config::Config, data, lang::Lang, scenes::{self, hex, Scene}};
use image::{imageops, GrayImage, RgbaImage};
use std::collections::HashMap;
use ttf_parser::{Face, GlyphId, OutlineBuilder};
use windows::core::{w, Interface, Result, HSTRING};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::{Direct2D::{Common::*, *}, Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM}};


pub struct ClockFont { pub data: &'static [u8], pub size: f32, pub digit: f32, pub colon: f32, pub nudge: f32, pub colon_up: f32 }
const fn cf(data: &'static [u8], size: f32, digit: f32, colon: f32, nudge: f32, colon_up: f32) -> ClockFont {
    ClockFont { data, size, digit, colon, nudge, colon_up }
}
pub static CLOCKS: [ClockFont; 5] = [
    cf(include_bytes!("../assets/fonts/clock-big-shoulders.ttf"), 26.5, 0.44, 0.23, -0.035, 0.16),
    cf(include_bytes!("../assets/fonts/clock-unbounded.ttf"), 15.5, 0.87, 0.36, 0.2, 0.0),
    cf(include_bytes!("../assets/fonts/clock-anton.ttf"), 20.5, 0.5, 0.26, 0.03, 0.0),
    cf(include_bytes!("../assets/fonts/clock-outfit.ttf"), 23.0, 0.6, 0.24, -0.02, 0.0),
    cf(include_bytes!("../assets/fonts/clock-limelight.ttf"), 20.0, 0.67, 0.3, 0.09, 0.0),
];
static LIGHT: &[u8] = include_bytes!("../assets/fonts/outfit-300.ttf");
pub static REGULAR: &[u8] = include_bytes!("../assets/fonts/outfit-400.ttf");
pub static MEDIUM: &[u8] = include_bytes!("../assets/fonts/outfit-500.ttf");

/// The whole picture, and which part of it stands in front of the clock; decoded once per (re)build of the windows.
pub struct Photo { pub scene: usize, pub sky: RgbaImage, /** 255 where the photo is in front. */ pub mask: GrayImage, /** The mask starts at this row. */ pub low: u32 }
impl Photo {
    /// Height in u.
    pub fn tall(&self) -> f32 { 100.0 * self.sky.height() as f32 / self.sky.width() as f32 }
    pub fn low_top(&self) -> f32 { 100.0 * self.low as f32 / self.sky.width() as f32 }
    pub fn decode(scene: usize) -> image::ImageResult<Photo> {
        let s = &scenes::all()[scene];
        let mut sky = image::load_from_memory(s.photo)?.into_rgba8();
        for p in sky.pixels_mut() { p.0.swap(0, 2) } // Direct2D wants BGRA
        // The front is the same photo seen through the mask. Without a clock in between, the two add up to exactly
        // the original picture, so no edge can show around the trees.
        let mask = image::load_from_memory(s.mask)?.into_luma8();
        let low = mask.rows().position(|mut r| r.any(|p| p[0] > 0)).unwrap_or(0) as u32;
        let mask = imageops::crop_imm(&mask, 0, low, mask.width(), mask.height() - low).to_image();
        Ok(Photo { scene, sky, mask, low })
    }
}

/// What to draw; everything that can change from frame to frame.
pub struct Frame<'a> {
    pub cfg: &'a Config, pub lang: &'a Lang, pub time: &'a str, pub date: &'a str,
    /// The previous time and date while the new ones are coming in, and how far that is (0..1).
    pub old: Option<(&'a str, &'a str, f32)>,
    /// Seconds since the entrance began (large when it is long over), or 0..1 progress of the exit.
    pub entered: f32, pub leaving: Option<f32>,
    /// The previous wallpaper is still fading out: 0..1.
    pub fading: Option<f32>,
    /// Only the sky has changed since the previous frame.
    pub sky_only: bool,
    /// Just the photo, for monitors without a clock.
    pub bare: bool,
    pub weather: Option<data::Weather>, pub levels: [f32; BANDS],
}
impl Frame<'_> {
    /// Presence 0..1 of the n-th element: they arrive one after another and leave together.
    fn presence(&self, n: f32) -> f32 {
        match self.leaving {
            Some(p) => 1.0 - ease(p),
            None => ease((self.entered - 0.3 - n * 0.13) / 1.3) // done after 2.3 s,
        }
    }
}
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Small text: outlines of the built-in font, or a Windows font for scripts that it doesn't have.
enum Text { Shape(ID2D1PathGeometry), Layout(IDWriteTextLayout, f32) }
struct Cell { ch: char, x: f32, shape: ID2D1PathGeometry }
struct Clock { key: String, em: f32, cells: Vec<Cell>, brush: ID2D1LinearGradientBrush }

/// The glow is computed on a small grid that covers the photo down to GLOW_H u, and drawn enlarged.
const GLOW: (usize, usize) = (240, 115);
const GLOW_H: f32 = 48.0;

pub struct Renderer {
    factory: ID2D1Factory, rt: ID2D1HwndRenderTarget, brush: ID2D1SolidColorBrush,
    photo: Loaded, before: Option<Loaded>, write: IDWriteFactory, text: HashMap<(usize, u32, String), (Text, f32)>,
    clocks: Vec<Clock>, glow: ID2D1Bitmap, size: (f32, f32),
    /// Below 1 on narrow (portrait) screens, where the clock would not fit otherwise.
    fit: f32,
}
/// A photo on the graphics card, fitted to this screen.
struct Loaded { scene: &'static Scene, sky: ID2D1Bitmap, /** Paints the photo through the mask. */ front: ID2D1BitmapBrush, mask: ID2D1BitmapBrush, area: ID2D1RectangleGeometry, skyline: Vec<f32>, u: f32, tall: f32, origin: (f32, f32) }

fn color(c: [f32; 3], a: f32) -> D2D1_COLOR_F { D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a } }
fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t) }
fn pt(x: f32, y: f32) -> D2D_POINT_2F { D2D_POINT_2F { x, y } }
fn rect(l: f32, t: f32, w: f32, h: f32) -> D2D_RECT_F { D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h } }

struct Pen<'a> { sink: &'a ID2D1GeometrySink, x: f32, y: f32, k: f32 }
impl Pen<'_> { fn p(&self, x: f32, y: f32) -> D2D_POINT_2F { pt(self.x + x * self.k, self.y - y * self.k) } }
impl OutlineBuilder for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) { unsafe { self.sink.BeginFigure(self.p(x, y), D2D1_FIGURE_BEGIN_FILLED) } }
    fn line_to(&mut self, x: f32, y: f32) { unsafe { self.sink.AddLine(self.p(x, y)) } }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        unsafe { self.sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: self.p(a, b), point2: self.p(x, y) }) }
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        unsafe { self.sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: self.p(a, b), point2: self.p(c, d), point3: self.p(x, y) }) }
    }
    fn close(&mut self) { unsafe { self.sink.EndFigure(D2D1_FIGURE_END_CLOSED) } }
}

/// Glyphs with their pen positions as one filled shape; y = 0 is the baseline.
unsafe fn shape(f: &ID2D1Factory, face: &Face, size: f32, glyphs: &[(GlyphId, f32, f32)]) -> Result<ID2D1PathGeometry> {
    let g = f.CreatePathGeometry()?;
    let sink = g.Open()?;
    sink.SetFillMode(D2D1_FILL_MODE_WINDING);
    for &(id, x, y) in glyphs {
        face.outline_glyph(id, &mut Pen { sink: &sink, x, y, k: size / face.units_per_em() as f32 });
    }
    sink.Close()?;
    Ok(g)
}
/// Baseline offset inside a line box exactly one font size tall.
fn baseline(face: &Face, size: f32) -> f32 {
    let k = size / face.units_per_em() as f32;
    let (a, d) = (face.ascender() as f32 * k, -face.descender() as f32 * k);
    (size - a - d) / 2.0 + a
}

/// Height of the mountains and trees in every glow column, in u from the top, read from the pictures
/// themselves and softened so that single treetops don't cut into the light.
fn skyline(photo: &Photo) -> Vec<f32> {
    let i = &photo.mask;
    let raw: Vec<f32> = (0..GLOW.0).map(|c| {
        let x = ((c as f32 + 0.5) / GLOW.0 as f32 * i.width() as f32) as u32;
        let y = (0..i.height()).find(|y| i.get_pixel(x, *y)[0] > 128).unwrap_or(i.height());
        photo.low_top() + y as f32 / i.width() as f32 * 100.0
    }).collect();
    soften(&raw, 4)
}
fn soften(v: &[f32], r: usize) -> Vec<f32> {
    let pass = |v: &[f32]| -> Vec<f32> {
        (0..v.len()).map(|i| { let s = &v[i.saturating_sub(r)..(i + r + 1).min(v.len())]; s.iter().sum::<f32>() / s.len() as f32 }).collect()
    };
    pass(&pass(v))
}

unsafe fn load(factory: &ID2D1Factory, rt: &ID2D1HwndRenderTarget, photo: &Photo, (w, h): (f32, f32)) -> Result<Loaded> {
    let (scene, tall) = (&scenes::all()[photo.scene], photo.tall());
    // Cover the screen, like the "Fill" setting of a normal wallpaper.
    let u = w.max(h * 100.0 / tall) / 100.0;
    let k = 100.0 * u / photo.sky.width() as f32;
    let fit = |n: u32| (n as f32 * k).round() as u32;
    let bitmap = |px: &[u8], w: u32, h: u32, bytes: u32, format: DXGI_FORMAT| rt.CreateBitmap(
        D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr().cast()), w * bytes,
        &D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 });
    let sky = {
        let small;
        let i = if k < 0.99 { small = imageops::resize(&photo.sky, fit(photo.sky.width()), fit(photo.sky.height()), imageops::FilterType::CatmullRom); &small } else { &photo.sky };
        bitmap(i, i.width(), i.height(), 4, DXGI_FORMAT_B8G8R8A8_UNORM)?
    };
    let mask = {
        let small;
        let i = if k < 0.99 { small = imageops::resize(&photo.mask, fit(photo.mask.width()), fit(photo.mask.height()), imageops::FilterType::CatmullRom); &small } else { &photo.mask };
        bitmap(i, i.width(), i.height(), 1, DXGI_FORMAT_A8_UNORM)?
    };
    // The brushes repeat their edges, so nothing changes where the picture ends.
    let brush = |b: &ID2D1Bitmap, top: f32, tall: f32| -> Result<ID2D1BitmapBrush> {
        let size = b.GetSize();
        rt.CreateBitmapBrush(b, Some(&D2D1_BITMAP_BRUSH_PROPERTIES {
            extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
        }), Some(&D2D1_BRUSH_PROPERTIES {
            opacity: 1.0, transform: Matrix3x2 { M11: 100.0 * u / size.width, M12: 0.0, M21: 0.0, M22: tall * u / size.height, M31: 0.0, M32: top * u },
        }))
    };
    let low = photo.low_top();
    let (front, mask) = (brush(&sky, 0.0, tall)?, brush(&mask, low, tall - low)?);
    let area = factory.CreateRectangleGeometry(&rect(0.0, low * u, 100.0 * u, (tall - low) * u))?;
    // Very wide screens keep the date in view, and narrow ones the clock.
    let origin = ((w / 2.0 - scene.middle * u).clamp(w - 100.0 * u, 0.0), -((tall * u - h) * scene.anchor).min((scene.top - 4.5) * u).max(0.0));
    let origin = (origin.0.round(), origin.1.round()); // on whole pixels the photo stays as sharp as it is
    Ok(Loaded { scene, sky, front, mask, area, skyline: skyline(photo), u, tall, origin })
}

impl Renderer {
    pub unsafe fn new(factory: &ID2D1Factory, hwnd: HWND, w: u32, h: u32, photo: &Photo) -> Result<Renderer> {
        let bgra = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
        let rt = factory.CreateHwndRenderTarget(
            &D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { alphaMode: D2D1_ALPHA_MODE_IGNORE, ..bgra }, dpiX: 96.0, dpiY: 96.0, ..Default::default()
            },
            &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd, pixelSize: D2D_SIZE_U { width: w, height: h },
                presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY | D2D1_PRESENT_OPTIONS_RETAIN_CONTENTS,
            },
        )?;
        let size = (w as f32, h as f32);
        let photo = load(factory, &rt, photo, size)?;
        let glow = rt.CreateBitmap(D2D_SIZE_U { width: GLOW.0 as u32, height: GLOW.1 as u32 }, None, 0,
            &D2D1_BITMAP_PROPERTIES { pixelFormat: bgra, dpiX: 96.0, dpiY: 96.0 })?;
        let brush = rt.CreateSolidColorBrush(&color([1.0; 3], 1.0), None)?;
        let fit = (size.0 / photo.u / 60.0).min(1.0);
        Ok(Renderer { factory: factory.clone(), write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?, rt, brush, photo, before: None, text: HashMap::new(), clocks: vec![], glow, size, fit })
    }
    /// Shows another wallpaper; the old one stays until `done` so it can fade out.
    pub unsafe fn show(&mut self, photo: &Photo) -> Result<()> {
        let new = load(&self.factory, &self.rt, photo, self.size)?;
        self.fit = (self.size.0 / new.u / 60.0).min(1.0);
        self.before = Some(std::mem::replace(&mut self.photo, new));
        self.text.clear();
        self.clocks.clear();
        Ok(())
    }
    pub fn done(&mut self) { self.before = None }

    unsafe fn picture(&self, p: &Loaded, front: bool, alpha: f32) {
        if front {
            self.rt.FillGeometry(&p.area, &p.front, &p.mask);
        } else {
            self.rt.DrawBitmap(&p.sky, Some(&rect(0.0, 0.0, 100.0 * p.u, p.tall * p.u)), alpha, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
    }
    /// Prepares small text and returns its width in u.
    unsafe fn measure(&mut self, font: &'static [u8], s: &str, size: f32, spacing: f32) -> Result<f32> {
        let px = size * self.photo.u;
        let key = (font.as_ptr() as usize, px.to_bits(), s.to_string());
        if let Some((_, w)) = self.text.get(&key) { return Ok(w / self.photo.u) }
        if self.text.len() > 80 { self.text.clear() }
        let face = Face::parse(font, 0).expect("built-in font");
        let k = px / face.units_per_em() as f32;
        let ids: Option<Vec<GlyphId>> = s.chars().map(|c| face.glyph_index(c)).collect();
        let made = if let Some(ids) = ids {
            let (mut pen, mut glyphs) = (0.0, vec![]);
            for id in ids {
                glyphs.push((id, pen, 0.0));
                pen += face.glyph_hor_advance(id).unwrap_or(0) as f32 * k + spacing * px;
            }
            (Text::Shape(shape(&self.factory, &face, px, &glyphs)?), pen)
        } else {
            let weight = if std::ptr::eq(font, MEDIUM) { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let format = self.write.CreateTextFormat(w!("Segoe UI"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, px * 0.96, w!(""))?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let layout = self.write.CreateTextLayout(&HSTRING::from(s).as_wide(), &format, 10_000.0, px * 2.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            if s.chars().any(|c| ('\u{590}'..='\u{8ff}').contains(&c)) {
                // Hebrew, Arabic and Persian run from right to left, numbers included in the right order.
                layout.SetMaxWidth(m.widthIncludingTrailingWhitespace.ceil())?;
                layout.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)?;
            }
            (Text::Layout(layout, (px - m.height) / 2.0), m.widthIncludingTrailingWhitespace)
        };
        let w = made.1;
        self.text.insert(key, made);
        Ok(w / self.photo.u)
    }
    /// Small text. x is the left edge, centre or right edge for align 0, 0.5 or 1; top is the top of the
    /// line box. x, top and size are in u.
    unsafe fn label(&mut self, font: &'static [u8], s: &str, x: f32, top: f32, size: f32, spacing: f32, align: f32, c: [f32; 3], a: f32) -> Result<()> {
        let u = self.photo.u;
        let x = x * u - self.measure(font, s, size, spacing)? * u * align;
        self.brush.SetColor(&color(c, a));
        match &self.text[&(font.as_ptr() as usize, (size * u).to_bits(), s.to_string())].0 {
            Text::Shape(g) => {
                let mut old = Matrix3x2::default();
                self.rt.GetTransform(&mut old);
                let line = baseline(&Face::parse(font, 0).expect("built-in font"), size * u);
                self.rt.SetTransform(&Matrix3x2 { M31: old.M31 + x, M32: old.M32 + top * u + line, ..old });
                self.rt.FillGeometry(g, &self.brush, None);
                self.rt.SetTransform(&old);
            }
            Text::Layout(l, down) => self.rt.DrawTextLayout(pt(x, top * u + down), l, &self.brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT),
        }
        Ok(())
    }

    /// Finds or builds the shapes for a time; keeps the last two for the change animation.
    unsafe fn cells(&mut self, time: &str, cfg: &Config) -> Result<usize> {
        let key = format!("{time} {} {} {} {}", cfg.font, cfg.clock_size_percent, cfg.clock_height, cfg.clock_color);
        if let Some(i) = self.clocks.iter().position(|c| c.key == key) { return Ok(i) }
        let (u, c, l) = (self.photo.u, &CLOCKS[cfg.font], self.photo.scene.layout(cfg, self.fit));
        let face = Face::parse(c.data, 0).expect("built-in font");
        let (em, top) = (l.em * u, l.top * u);
        let k = em / face.units_per_em() as f32;
        let wide = |ch: char| if ch == ':' { c.colon * em } else { c.digit * em };
        let mut x = l.middle * u - time.chars().map(wide).sum::<f32>() / 2.0;
        let mut cells = vec![];
        for ch in time.chars() {
            // Fixed-width cells, so the clock doesn't jump sideways when a digit changes.
            if let Some(id) = face.glyph_index(ch) {
                let w = face.glyph_hor_advance(id).unwrap_or(0) as f32 * k;
                let up = if ch == ':' { c.colon_up * em } else { 0.0 };
                let at = (id, x + (wide(ch) - w) / 2.0, top + baseline(&face, em) - up);
                cells.push(Cell { ch, x, shape: shape(&self.factory, &face, em, &[at])? });
            }
            x += wide(ch);
        }
        let (head, foot) = self.photo.scene.colors(cfg);
        let stops = self.rt.CreateGradientStopCollection(&[
            D2D1_GRADIENT_STOP { position: 0.25, color: color(head, 1.0) },
            D2D1_GRADIENT_STOP { position: 0.88, color: color(foot, 1.0) },
        ], D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let brush = self.rt.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt(0.0, top), endPoint: pt(0.0, top + em) }, None, &stops)?;
        if self.clocks.len() > 1 { self.clocks.remove(0); }
        self.clocks.push(Clock { key, em, cells, brush });
        Ok(self.clocks.len() - 1)
    }
    /// One digit, shifted down by `drop` em.
    unsafe fn digit(&self, c: &Clock, cell: &Cell, drop: f32, alpha: f32) {
        if alpha <= 0.002 { return }
        self.base(drop * c.em);
        c.brush.SetOpacity(alpha);
        self.rt.FillGeometry(&cell.shape, &c.brush, None);
    }
    unsafe fn clock(&mut self, f: &Frame) -> Result<()> {
        if let Some((time, _, _)) = f.old { self.cells(time, f.cfg)?; }
        let now = self.cells(f.time, f.cfg)?;
        let opacity = self.photo.scene.opacity(f.cfg);
        let was = match f.old { Some((time, _, p)) => Some((self.cells(time, f.cfg)?, p)), None => None };
        let new = &self.clocks[now];
        let same = |a: &Cell, b: &Cell| a.ch == b.ch && (a.x - b.x).abs() < 0.5;
        for (i, cell) in new.cells.iter().enumerate() {
            // The clock comes up from behind the mountains, and goes down there again.
            let here = f.presence(i as f32);
            let mut drop = (1.0 - here) * 0.42;
            let mut alpha = opacity * here;
            if let Some((w, p)) = was {
                if !self.clocks[w].cells.iter().any(|o| same(o, cell)) {
                    let p = ease((p - 0.25) / 0.75);
                    drop += (1.0 - p) * 0.1;
                    alpha *= p;
                }
            }
            self.digit(new, cell, drop, alpha);
        }
        if let Some((w, p)) = was {
            let (old, p) = (&self.clocks[w], ease(p / 0.75));
            for (i, cell) in old.cells.iter().enumerate().filter(|(_, o)| !new.cells.iter().any(|n| same(n, o))) {
                self.digit(old, cell, -0.07 * p, opacity * f.presence(i as f32) * (1.0 - p));
            }
        }
        self.base(0.0);
        Ok(())
    }

    /// The equalizer: a soft light that rises behind the skyline, bass on the left, treble on the right.
    unsafe fn glow(&self, f: &Frame) -> Result<()> {
        let strength = f.cfg.equalizer_strength_percent / 100.0;
        if !f.cfg.equalizer || strength <= 0.0 || f.levels.iter().all(|v| *v < 0.004) { return Ok(()) }
        let (w, h) = GLOW;
        let level: Vec<f32> = (0..w).map(|x| {
            let b = ((x as f32 + 0.5) / w as f32 * BANDS as f32 - 0.5).clamp(0.0, BANDS as f32 - 1.0);
            let (i, t) = (b as usize, b.fract());
            f.levels[i] + (f.levels[(i + 1).min(BANDS - 1)] - f.levels[i]) * t
        }).collect();
        let level = soften(&level, 3);
        let here = f.presence(0.0);
        let (near, far) = (hex(self.photo.scene.glow.0), hex(self.photo.scene.glow.1));
        let mut px = vec![0u8; w * h * 4];
        for x in 0..w {
            let v = level[x];
            let reach = (1.2 + 7.5 * v) * (0.75 + 0.5 * strength);
            let light = (v * (0.16 + 0.5 * strength) * self.photo.scene.power).min(0.95) * here;
            for y in 0..h {
                let up = (self.photo.skyline[x] - (y as f32 + 0.5) / h as f32 * GLOW_H).max(0.0) / reach;
                // Where the skyline drops below the grid, the light thins out instead of ending in a line.
                let edge = ease((h - y) as f32 / h as f32 * GLOW_H / 10.0);
                let a = light * edge * (-up * up * 0.9 - up * 0.7).exp();
                // Warm at the horizon, cooler as it thins out, like the light that is already in the photo.
                let c = mix(near, far, (up * 0.6).min(1.0));
                let p = (y * w + x) * 4;
                for (k, i) in [2, 1, 0].into_iter().enumerate() { px[p + k] = (c[i] * a * 255.0 + 0.5) as u8 }
                px[p + 3] = (a * 255.0 + 0.5) as u8;
            }
        }
        self.glow.CopyFromMemory(None, px.as_ptr().cast(), w as u32 * 4)?;
        self.rt.DrawBitmap(&self.glow, Some(&rect(0.0, 0.0, 100.0 * self.photo.u, GLOW_H * self.photo.u)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        Ok(())
    }
    /// The drawing origin, optionally moved down.
    unsafe fn base(&self, down: f32) {
        self.rt.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: self.photo.origin.0, M32: self.photo.origin.1 + down });
    }

    /// The date, followed by the weather unless that has a place of its own.
    unsafe fn heading(&mut self, f: &Frame) -> Result<()> {
        let (s, l) = (self.photo.scene, self.photo.scene.layout(f.cfg, self.fit));
        let (ink, a) = (hex(s.text), f.presence(3.0) * (0.25 + 0.55 * s.opacity(f.cfg)));
        let extra = match &f.weather {
            Some(w) if f.cfg.weather && s.weather.is_none() => format!("     {}°  {}", w.temp.round() as i32, f.lang.weather(w.code)),
            _ => String::new(),
        };
        let p = f.old.filter(|o| o.1 != f.date).map(|o| (o.1, ease(o.2)));
        if let Some((old, p)) = p { self.label(MEDIUM, &format!("{old}{extra}"), l.middle, l.date, 1.15, 0.02, 0.5, ink, a * (1.0 - p))? }
        self.label(MEDIUM, &format!("{}{extra}", f.date), l.middle, l.date, 1.15, 0.02, 0.5, ink, a * p.map_or(1.0, |p| p.1))
    }
    /// The weather as a group of its own, for scenes with a calm place for it.
    unsafe fn weather(&mut self, f: &Frame) -> Result<()> {
        let (Some(w), Some(mid), true) = (&f.weather, self.photo.scene.weather, f.cfg.weather) else { return Ok(()) };
        let (bright, soft, a) = (hex(0xEEF4F1), hex(0x93A5A0), 0.85 * f.presence(5.0));
        let (temp, sky) = (format!("{}°", w.temp.round() as i32), f.lang.weather(w.code));
        let left = self.measure(LIGHT, &temp, 2.5, 0.0)? + 0.8;
        let x = self.photo.scene.middle - (left + self.measure(MEDIUM, sky, 0.92, 0.0)?.max(self.measure(REGULAR, &w.place, 0.82, 0.0)?)) / 2.0;
        self.label(LIGHT, &temp, x, mid - 1.25, 2.5, 0.0, 0.0, bright, a)?;
        self.label(MEDIUM, sky, x + left, mid - 1.05, 0.92, 0.0, 0.0, bright, a)?;
        self.label(REGULAR, &w.place, x + left, mid + 0.18, 0.82, 0.0, 0.0, soft, a)
    }

    unsafe fn fade(&self, f: &Frame) -> Result<()> {
        if let (Some(old), Some(p)) = (&self.before, f.fading) {
            self.rt.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: old.origin.0, M32: old.origin.1 });
            self.picture(old, false, 1.0 - ease(p));
        }
        Ok(())
    }

    /// An error means the graphics device was lost; throw the renderer away and make a new one.
    pub unsafe fn draw(&mut self, f: &Frame) -> Result<()> {
        self.rt.BeginDraw();
        let drawn = (|| -> Result<()> {
            self.base(0.0);
            if f.sky_only { self.rt.PushAxisAlignedClip(&rect(0.0, 0.0, 100.0 * self.photo.u, GLOW_H * self.photo.u), D2D1_ANTIALIAS_MODE_ALIASED) }
            self.picture(&self.photo, false, 1.0);
            if f.bare { return self.fade(f) }
            self.glow(f)?;
            self.heading(f)?;
            self.clock(f)?;
            self.picture(&self.photo, true, 1.0);
            self.weather(f)?; // may lie partly inside the clip, so always
            self.fade(f)
        })();
        if f.sky_only { self.rt.PopAxisAlignedClip() }
        let end = self.rt.cast::<ID2D1RenderTarget>()?.EndDraw(None, None);
        drawn.and(end)
    }
}
