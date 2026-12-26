//! The settings window (Slint, see ui/settings.slint). It runs as its own short-lived process (`--settings`), so
//! the wallpaper itself stays small; every change is saved right away and the wallpaper is told to read it.
use crate::{config::{self, Config}, data::{self, Place}, lang::{self, Lang}, render, scenes, update};
use slint::{Color, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel};
use std::{cell::RefCell, rc::Rc, time::Duration};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::*};

slint::include_modules!();

const TINTS: [u32; 6] = [0xFFFFFF, 0x1D2A31, 0xE0946D, 0xF2C46B, 0x8FC1E8, 0x9CCBB0];

struct State {
    cfg: Config,
    /// The scene in the preview, and the one being loaded for it.
    shown: usize, loading: usize, look: Option<(f32, f32)>,
    places: Vec<Place>,
    /// Counts searches, so a slow answer to an older one is ignored.
    query: usize,
    release: Option<update::Release>,
}

fn tell(message: u32) {
    unsafe { if let Ok(h) = FindWindowW(w!("BehindTheRidge"), None) { let _ = PostMessageW(h, message, WPARAM(0), LPARAM(0)); } }
}
fn list<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> { ModelRc::new(VecModel::from(v)) }
fn color(c: [f32; 3], a: f32) -> Color { Color::from_argb_f32(a, c[0], c[1], c[2]) }

pub fn run() {
    unsafe {
        if let Ok(open) = FindWindowW(None, w!("Behind the Ridge settings")) { // only one at a time
            let _ = ShowWindow(open, SW_RESTORE);
            let _ = SetForegroundWindow(open);
            return;
        }
    }
    if let Err(e) = show() { config::log(&format!("settings window: {e}")) }
}

fn show() -> Result<(), slint::PlatformError> {
    let ui = SettingsWindow::new()?;
    let state = Rc::new(RefCell::new(State {
        cfg: config::load().unwrap_or_default(), shown: usize::MAX, loading: usize::MAX, look: None, places: vec![], query: 0, release: None,
    }));
    PLACES.with(|p| *p.borrow_mut() = Some(state.clone()));
    ui.set_tints(list(TINTS.iter().map(|c| color(scenes::hex(*c), 1.0)).collect()));
    ui.set_autostart(config::autostart());
    fill(&ui, &state.borrow().cfg);
    refresh(&ui, &state);

    // Sliders send many changes while you drag; save at most 12 times a second, and always the last one.
    let saver = Rc::new(Timer::default());
    let changed = {
        let (ui, state, saver) = (ui.as_weak(), state.clone(), saver.clone());
        Rc::new(move || {
            let Some(ui) = ui.upgrade() else { return };
            read(&ui, &mut state.borrow_mut().cfg);
            refresh(&ui, &state);
            if !saver.running() {
                let state = state.clone();
                saver.start(TimerMode::SingleShot, Duration::from_millis(80), move || store(&state.borrow().cfg));
            }
        })
    };
    ui.on_edited({ let c = changed.clone(); move || c() });
    ui.on_set_autostart({
        let ui = ui.as_weak();
        move |on| { config::set_autostart(on); if let Some(ui) = ui.upgrade() { ui.set_autostart(config::autostart()) } }
    });
    ui.on_set_language({
        let (weak, state) = (ui.as_weak(), state.clone());
        move |i| {
            let Some(ui) = weak.upgrade() else { return };
            state.borrow_mut().cfg.language = if i <= 0 { "auto" } else { lang::all().nth(i as usize - 1).map_or("auto", |l| l.0) }.into();
            fill(&ui, &state.borrow().cfg);
            refresh(&ui, &state);
            store(&state.borrow().cfg);
            if state.borrow().release.is_none() { look_for_update(&ui, &state) }
        }
    });
    ui.on_find_language({
        let (weak, state) = (ui.as_weak(), state.clone());
        move |text| {
            let Some(ui) = weak.upgrade() else { return };
            let system = lang::get(&state.borrow().cfg.language).t("system");
            // 0 is the language of Windows; it stays at the top of the full list.
            let mut v: Vec<Tongue> = vec![];
            if text.trim().is_empty() || lang::contains(system, &text) { v.push(Tongue { name: system.into(), index: 0 }) }
            v.extend(lang::all().enumerate().filter(|(_, (code, _))| lang::matches(code, &text)).map(|(i, (_, name))| Tongue { name: name.into(), index: i as i32 + 1 }));
            ui.set_tongues(list(v));
        }
    });
    ui.on_restore({
        let (weak, state) = (ui.as_weak(), state.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            state.borrow_mut().query += 1; // an answer that is still on its way is no longer wanted
            state.borrow_mut().places.clear();
            ui.set_found(list(vec![]));
            ui.set_note("".into());
            let s = state.borrow();
            ui.set_city(s.cfg.weather_city.as_str().into());
            ui.set_language_text(lang::all().find(|(code, _)| code.eq_ignore_ascii_case(&s.cfg.language)).map_or(lang::get(&s.cfg.language).t("system"), |f| f.1).into());
        }
    });
    ui.on_reset({
        let (weak, state) = (ui.as_weak(), state.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let c = state.borrow().cfg.clone();
            // The look goes back; the wallpaper, city, language and monitor choice are not a matter of taste.
            state.borrow_mut().cfg = Config {
                scene: c.scene, change_every_minutes: c.change_every_minutes, weather_city: c.weather_city, weather_position: c.weather_position, language: c.language, main_monitor_only: c.main_monitor_only, install_updates: c.install_updates,
                ..Default::default()
            };
            fill(&ui, &state.borrow().cfg);
            refresh(&ui, &state);
            store(&state.borrow().cfg);
        }
    });
    ui.on_open_folder(|| unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(config::dir().as_os_str()), None, None, SW_SHOWNORMAL); });
    ui.on_open_repo(|| unsafe { ShellExecuteW(None, w!("open"), w!("https://github.com/MTEIJ/behind-the-ridge"), None, None, SW_SHOWNORMAL); });
    look_for_update(&ui, &state);
    ui.on_update({
        let (weak, state) = (ui.as_weak(), state.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let Some(r) = state.borrow().release.clone() else { return look_for_update(&ui, &state) };
            let l = lang::get(&state.borrow().cfg.language);
            ui.set_updating(true);
            ui.set_update_note(l.t("downloading").into());
            let weak = weak.clone();
            std::thread::spawn(move || {
                // The wallpaper sees the new file and restarts itself; this window makes way for the new version.
                let done = update::install(&r);
                if let Err(e) = &done { config::log(&format!("update {}: {e}", r.version)) }
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.set_updating(false);
                    match done {
                        Ok(()) => { let _ = slint::quit_event_loop(); }
                        Err(_) => ui.set_update_note(l.t("failed").into()),
                    }
                });
            });
        }
    });
    ui.on_quit(|| { tell(WM_CLOSE); let _ = slint::quit_event_loop(); });

    // City search: half a second after the last key.
    let typing = Rc::new(Timer::default());
    ui.on_search({
        let (weak, state, typing) = (ui.as_weak(), state.clone(), typing.clone());
        move |text| {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_found(list(vec![]));
            ui.set_note("".into());
            state.borrow_mut().query += 1;
            let (query, text) = (state.borrow().query, text.trim().to_string());
            typing.stop();
            if text.chars().count() < 2 { return }
            let weak = weak.clone();
            typing.start(TimerMode::SingleShot, Duration::from_millis(450), move || {
                let (weak, text) = (weak.clone(), text.clone());
                std::thread::spawn(move || {
                    let answer = data::search(&text, 5);
                    let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_answered(query, answer));
                });
            });
        }
    });
    ui.on_place({
        let (weak, state, changed) = (ui.as_weak(), state.clone(), changed.clone());
        move |i| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(p) = state.borrow().places.get(i as usize).cloned() else { return };
            {
                let mut s = state.borrow_mut();
                (s.cfg.weather_city, s.cfg.weather_position) = (p.name.clone(), Some([p.lat, p.lon]));
            }
            ui.set_city(p.name.into());
            ui.set_found(list(vec![]));
            changed();
        }
    });
    // Keeps the preview's clock right.
    let minute = Timer::default();
    minute.start(TimerMode::Repeated, Duration::from_secs(1), {
        let (weak, state) = (ui.as_weak(), state.clone());
        let saver = saver.clone();
        let mut stamp = config::modified();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            // The wallpaper may have moved on to the next photo.
            if config::modified() != stamp && !saver.running() {
                stamp = config::modified();
                if let Some(c) = config::reload().filter(|c| c.scene != state.borrow().cfg.scene) {
                    ui.set_wall(scenes::index(&c.scene) as i32);
                    state.borrow_mut().cfg.scene = c.scene;
                }
            }
            refresh(&ui, &state)
        }
    });
    // Starting up takes more memory than the window needs afterwards.
    slint::Timer::single_shot(Duration::from_secs(4), || { config::free_memory(); });
    ui.run()?;
    if saver.running() { store(&state.borrow().cfg) }
    Ok(())
}
fn store(c: &Config) { config::save(c); tell(crate::RELOAD) }

thread_local! { static PLACES: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) }; }
impl SettingsWindow {
    /// An answer from the search thread arrives on the window's own thread.
    fn invoke_answered(&self, query: usize, answer: Option<Vec<Place>>) {
        let Some(state) = PLACES.with(|p| p.borrow().clone()) else { return };
        if state.borrow().query != query { return }
        let l = lang::get(&state.borrow().cfg.language);
        self.set_note(match &answer {
            None => l.t("offline"),
            Some(p) if p.is_empty() => l.t("not_found"),
            _ => "",
        }.into());
        let places = answer.unwrap_or_default();
        self.set_found(list(places.iter().map(|p| Found { name: p.name.as_str().into(), region: p.region.as_str().into() }).collect()));
        state.borrow_mut().places = places;
    }
}

fn texts(l: &Lang) -> Texts {
    let t = |k| slint::SharedString::from(l.t(k));
    Texts {
        clock: t("clock"),
        size: t("size"),
        opacity: t("opacity"),
        height: t("height"),
        colour: t("colour"),
        auto: t("auto"),
        h24: t("h24"),
        glow: t("glow"),
        strength: t("strength"),
        weather: t("weather"),
        city: t("city"),
        search: t("search"),
        language: t("language"),
        show_on: t("show_on"),
        all_monitors: t("all_monitors"),
        main_monitor: t("main_monitor"),
        autostart: t("autostart"),
        reset: t("reset"),
        folder: t("folder"),
        quit: t("quit"),
        version: t("version"),
        check: t("check"),
        current: t("current"),
        downloading: t("downloading"),
        auto_update: t("auto_update"),
        made_by: t("made_by"),
        rotate: t("rotate"),
        off: t("off"),
        hourly: t("hourly"),
        daily: t("daily"),
        custom: t("custom"),
    }
}
/// Asks GitHub for a newer version, in the background.
fn look_for_update(ui: &SettingsWindow, state: &Rc<RefCell<State>>) {
    let l = lang::get(&state.borrow().cfg.language);
    ui.set_update_button(l.t("check").into());
    ui.set_updating(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let found = update::check();
        if let Err(e) = &found { config::log(&format!("looking for updates: {e}")) }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let Some(state) = PLACES.with(|p| p.borrow().clone()) else { return };
            ui.set_updating(false);
            match found {
                Ok(Some(r)) => {
                    ui.set_update_note("".into());
                    ui.set_update_button(l.t("update").replace("{}", &r.version).into());
                    state.borrow_mut().release = Some(r);
                }
                Ok(None) => ui.set_update_note(l.t("current").into()),
                Err(_) => ui.set_update_note("".into()),
            }
        });
    });
}

/// Settings to window.
fn fill(ui: &SettingsWindow, c: &Config) {
    let l = lang::get(&c.language);
    ui.set_t(texts(&l));
    ui.set_version(format!("Behind the Ridge {}", env!("CARGO_PKG_VERSION")).into());
    ui.set_language_text(lang::all().find(|(code, _)| code.eq_ignore_ascii_case(&c.language)).map_or(l.t("system"), |f| f.1).into());
    ui.set_install_updates(c.install_updates);
    ui.set_walls(list(scenes::all().iter().map(|s| {
        let (w, h) = s.resolution();
        let credit = s.credit().map(|c| format!("  ·  {c}")).unwrap_or_default();
        Wall { name: s.name.into(), note: format!("{w} × {h}{credit}").into(), picture: small(s) }
    }).collect()));
    ui.set_wall(scenes::index(&c.scene) as i32);
    ui.set_rotate(match c.change_every_minutes { 0 => 0, 60 => 1, 1440 => 2, _ => 3 });
    if ui.get_rotate() == 3 { ui.set_rotate_minutes(c.change_every_minutes as i32) }
    ui.set_font(c.font as i32);
    ui.set_clock_size(c.clock_size_percent);
    ui.set_opacity_percent(c.clock_opacity_percent);
    ui.set_clock_height(c.clock_height);
    // -1: a colour of your own in the settings file; it stays until you pick another here.
    ui.set_tint(match c.color() {
        None => 0,
        Some(v) => TINTS.iter().position(|t| scenes::hex(*t) == v).map_or(-1, |i| i as i32 + 1),
    });
    ui.set_hours24(c.hours_24);
    ui.set_glow(c.equalizer);
    ui.set_strength(c.equalizer_strength_percent);
    ui.set_weather(c.weather);
    ui.set_city(c.weather_city.as_str().into());
    ui.set_main_only(c.main_monitor_only);
}
/// Window to settings. The city only changes when a search result is picked.
fn read(ui: &SettingsWindow, c: &mut Config) {
    c.scene = scenes::all()[ui.get_wall() as usize].id.into();
    c.change_every_minutes = match ui.get_rotate() { 1 => 60, 2 => 1440, 3 => ui.get_rotate_minutes().max(1) as u32, _ => 0 };
    c.font = ui.get_font() as usize;
    c.clock_size_percent = ui.get_clock_size().round();
    c.clock_opacity_percent = ui.get_opacity_percent().round();
    c.clock_height = ui.get_clock_height().round();
    match ui.get_tint() {
        0 => c.clock_color = "auto".into(),
        i if i > 0 => c.clock_color = format!("#{:06X}", TINTS[i as usize - 1]),
        _ => {}
    }
    c.hours_24 = ui.get_hours24();
    c.equalizer = ui.get_glow();
    c.equalizer_strength_percent = ui.get_strength().round();
    c.weather = ui.get_weather();
    c.main_monitor_only = ui.get_main_only();
    c.install_updates = ui.get_install_updates();
}

fn small(s: &scenes::Scene) -> Image {
    let i = image::load_from_memory(s.small).expect("built-in photo").into_rgba8();
    Image::from_rgba8(SharedPixelBuffer::clone_from_slice(&i, i.width(), i.height()))
}
type Pixels = SharedPixelBuffer<Rgba8Pixel>;
fn pixels(i: &image::RgbaImage) -> Pixels {
    let mut i = image::imageops::resize(i, 1400, 1400 * i.height() / i.width(), image::imageops::FilterType::Triangle);
    for p in i.pixels_mut() { p.0.swap(0, 2) } // the wallpaper keeps them as BGRA
    SharedPixelBuffer::clone_from_slice(&i, i.width(), i.height())
}
/// The part of the (small) photo that stands in front of the clock.
fn front(sky: &Pixels, p: &render::Photo) -> Pixels {
    let (w, tall) = (sky.width(), 1400 * p.mask.height() / p.mask.width());
    let mask = image::imageops::resize(&p.mask, w, tall, image::imageops::FilterType::Triangle);
    let skip = ((sky.height() - tall.min(sky.height())) * w) as usize;
    let mut out = Pixels::new(w, tall);
    for ((o, s), m) in out.make_mut_slice().iter_mut().zip(&sky.as_slice()[skip..]).zip(mask.pixels()) {
        let k = |v: u8| ((v as u32 * m[0] as u32 + 127) / 255) as u8;
        *o = Rgba8Pixel { r: k(s.r), g: k(s.g), b: k(s.b), a: m[0] };
    }
    out
}

/// Brings the preview up to date with the settings.
fn refresh(ui: &SettingsWindow, state: &Rc<RefCell<State>>) {
    let wanted = scenes::index(&state.borrow().cfg.scene);
    if state.borrow().shown != wanted && state.borrow().loading != wanted {
        state.borrow_mut().loading = wanted;
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let Ok(p) = render::Photo::decode(wanted) else { return };
            let sky = pixels(&p.sky);
            let (front, tall, low) = (front(&sky, &p), p.tall(), p.low_top());
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let Some(state) = PLACES.with(|p| p.borrow().clone()) else { return };
                if state.borrow().loading != wanted { return } // another one was picked meanwhile
                ui.set_sky(Image::from_rgba8_premultiplied(sky));
                ui.set_front(Image::from_rgba8_premultiplied(front));
                let mut s = state.borrow_mut();
                (s.shown, s.look) = (wanted, Some((tall, low)));
                drop(s);
                refresh(&ui, &state);
            });
        });
    }
    let s = state.borrow();
    let (Some((tall, low)), c) = (s.look, &s.cfg) else { return };
    let scene = &scenes::all()[s.shown];
    ui.set_tall(tall);
    ui.set_low(low);
    ui.set_shift((tall - 56.25) * scene.anchor);
    let (font, l) = (&render::CLOCKS[c.font], scene.layout(c, 1.0));
    let (time, date) = crate::clock(c, &lang::get(&c.language));
    let wide = |ch: char| if ch == ':' { font.colon * l.em } else { font.digit * l.em };
    let mut x = l.middle - time.chars().map(wide).sum::<f32>() / 2.0;
    ui.set_cells(list(time.chars().map(|ch| {
        let lift = if ch == ':' { font.colon_up * l.em } else { 0.0 };
        let cell = Cell { ch: ch.to_string().into(), x: x + wide(ch) / 2.0, y: l.top + l.em / 2.0 - lift };
        x += wide(ch);
        cell
    }).collect()));
    let ((head, foot), opacity) = (scene.colors(c), scene.opacity(c));
    ui.set_em(l.em);
    ui.set_ink(color(std::array::from_fn(|i| (head[i] + foot[i]) / 2.0), opacity).into());
    ui.set_date(date.into());
    ui.set_date_x(l.middle);
    ui.set_date_y(l.date);
    ui.set_date_ink(color(scenes::hex(scene.text), 0.25 + 0.55 * opacity).into());
}
