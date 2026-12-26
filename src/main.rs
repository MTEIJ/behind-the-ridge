//! Behind the Ridge: a live wallpaper with a clock that stands behind the mountains.
//!
//! `--settings` opens the settings window
//! `--replace` takes over from a running copy, even one of the same version
//! `--window`  shows it in a normal window instead of on the desktop
//! `--demo`    fills in sample weather and an artificial sound spectrum
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod audio;
mod config;
mod data;
mod desktop;
mod lang;
mod render;
mod scenes;
mod settings;
mod update;

use audio::BANDS;
use config::Config;
use render::{Frame, Photo, Renderer};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::{Direct2D::*, Gdi::*};
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, Power::*, RemoteDesktop::*, SystemInformation::GetLocalTime, SystemServices::GUID_CONSOLE_DISPLAY_STATE, Time::SystemTimeToFileTime};
use windows::Win32::UI::{Accessibility::*, Shell::*, WindowsAndMessaging::*};

const TRAY: u32 = WM_APP + 1;
/// Sent by the settings window after saving.
pub const RELOAD: u32 = WM_APP + 2;
static RELOADED: AtomicBool = AtomicBool::new(false);
static REBUILD: AtomicBool = AtomicBool::new(false);
static LEAVE: AtomicBool = AtomicBool::new(false);
static MENU: AtomicBool = AtomicBool::new(false);
/// Something about the windows on the screen has changed.
static LOOK: AtomicBool = AtomicBool::new(false);
static LOCKED: AtomicBool = AtomicBool::new(false);
static SCREEN_OFF: AtomicBool = AtomicBool::new(false);
static INSTALL_UPDATES: AtomicBool = AtomicBool::new(false);
static HOST: AtomicIsize = AtomicIsize::new(0);
static TASKBAR: AtomicU32 = AtomicU32::new(0);

/// Ends the main loop's sleep; called from the other threads.
pub fn wake() { unsafe { let _ = PostMessageW(HWND(HOST.load(Relaxed) as _), WM_NULL, WPARAM(0), LPARAM(0)); } }

unsafe extern "system" fn windows_changed(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) { LOOK.store(true, Relaxed) }

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        TRAY if lp.0 as u32 == WM_LBUTTONUP => open_settings(),
        TRAY if lp.0 as u32 == WM_RBUTTONUP => MENU.store(true, Relaxed),
        RELOAD => RELOADED.store(true, Relaxed),
        WM_DISPLAYCHANGE => LOOK.store(true, Relaxed),
        WM_WTSSESSION_CHANGE => match wp.0 as u32 {
            WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT => LOCKED.store(true, Relaxed),
            WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT => LOCKED.store(false, Relaxed),
            _ => {}
        },
        WM_POWERBROADCAST => {
            if wp.0 as u32 == PBT_POWERSETTINGCHANGE {
                let s = &*(lp.0 as *const POWERBROADCAST_SETTING);
                if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE { SCREEN_OFF.store(s.Data[0] == 0, Relaxed) }
            }
            return LRESULT(1);
        }
        // Explorer (re)started: the tray icon is gone. Lost windows are noticed in the main loop.
        m if m == TASKBAR.load(Relaxed) && m != 0 => tray(h, NIM_ADD),
        WM_CLOSE => LEAVE.store(true, Relaxed),
        WM_ENDSESSION if wp.0 != 0 => PostQuitMessage(0), // shutting down: no time for a goodbye
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => { let _ = ValidateRect(h, None); }
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    LRESULT(0)
}

unsafe fn tray(h: HWND, what: NOTIFY_ICON_MESSAGE) {
    let mut d = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: TRAY, ..Default::default()
    };
    if let Ok(m) = GetModuleHandleW(None) { d.hIcon = LoadIconW(HINSTANCE(m.0), PCWSTR(1 as _)).unwrap_or_default(); }
    for (a, b) in d.szTip.iter_mut().zip("Behind the Ridge".encode_utf16()) { *a = b }
    let _ = Shell_NotifyIconW(what, &d);
}

/// The menu of the tray icon. Everything else is in the settings window.
unsafe fn menu(h: HWND, c: &Config) {
    let Ok(m) = CreatePopupMenu() else { return };
    let l = lang::get(&c.language);
    let (settings, quit) = (HSTRING::from(l.t("settings")), HSTRING::from(l.t("quit")));
    let _ = AppendMenuW(m, MF_STRING, 1, &settings);
    let _ = AppendMenuW(m, MF_STRING, 2, &quit);
    let _ = SetMenuDefaultItem(m, 1, 0);
    let mut p = POINT::default();
    let _ = GetCursorPos(&mut p);
    let _ = SetForegroundWindow(h); // otherwise the menu stays open when you click elsewhere
    match TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, h, None).0 {
        1 => open_settings(),
        2 => LEAVE.store(true, Relaxed),
        _ => {}
    }
    let _ = DestroyMenu(m);
}
fn open_settings() {
    if let Ok(exe) = std::env::current_exe() { let _ = std::process::Command::new(exe).arg("--settings").spawn(); }
}

/// Local time in minutes since 1601.
fn local_minutes() -> u64 {
    let mut f = FILETIME::default();
    unsafe { let _ = SystemTimeToFileTime(&GetLocalTime(), &mut f); }
    ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) / 600_000_000
}

pub fn clock(c: &Config, l: &lang::Lang) -> (String, String) {
    let t = unsafe { GetLocalTime() };
    let time = if c.hours_24 { format!("{:02}:{:02}", t.wHour, t.wMinute) } else { format!("{}:{:02}", (t.wHour + 11) % 12 + 1, t.wMinute) };
    (time, l.date())
}

/// `--window` or `--window=1080x1920`
fn window_size() -> RECT {
    let size = std::env::args().find_map(|a| { let (w, h) = a.strip_prefix("--window=")?.split_once('x')?; Some((w.parse().ok()?, h.parse().ok()?)) });
    let (right, bottom) = size.unwrap_or((1600, 900));
    RECT { left: 0, top: 0, right, bottom }
}

struct Screen { hwnd: HWND, rect: RECT, renderer: Renderer, stale: bool }

unsafe fn build(factory: &ID2D1Factory, windowed: bool, scene: usize) -> Option<Vec<Screen>> {
    let photo = Photo::decode(scene).map_err(|e| config::log(&format!("pictures: {e}"))).ok()?;
    let inst = HINSTANCE(GetModuleHandleW(None).ok()?.0);
    let rects = if windowed { vec![window_size()] } else { desktop::monitors() };
    let mut out = vec![];
    for r in rects {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let ex = if windowed { WINDOW_EX_STYLE(0) } else { WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE };
        let hwnd = CreateWindowExW(ex, w!("BehindTheRidge"), w!("Behind the Ridge"), WS_POPUP, r.left, r.top, w, h, None, None, inst, None).ok()?;
        if windowed { let _ = ShowWindow(hwnd, SW_SHOW); } else if !desktop::attach(hwnd, r) {
            let _ = DestroyWindow(hwnd);
            destroy(out);
            return None;
        }
        match Renderer::new(factory, hwnd, w as u32, h as u32, &photo) {
            Ok(renderer) => out.push(Screen { hwnd, rect: r, renderer, stale: true }),
            Err(e) => {
                config::log(&format!("graphics: {e}"));
                let _ = DestroyWindow(hwnd);
                destroy(out);
                return None;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}
unsafe fn destroy(s: Vec<Screen>) { for s in s { drop(s.renderer); let _ = DestroyWindow(s.hwnd); } }

fn main() {
    std::panic::set_hook(Box::new(|p| config::log(&format!("crash: {p}"))));
    if let Err(e) = unsafe { run() } { config::log(&format!("stopped: {e}")) }
}

unsafe fn run() -> windows::core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (windowed, demo) = (args.iter().any(|a| a.starts_with("--window")), args.iter().any(|a| a == "--demo"));
    if args.iter().any(|a| a == "--settings") { settings::run(); return Ok(()) }
    // Started again: show the settings if this version is already running, and take over from any other version.
    let version = env!("CARGO_PKG_VERSION").split('.').fold(0, |n, p| n * 1000 + p.parse::<isize>().unwrap_or(0));
    if let Ok(old) = FindWindowW(w!("BehindTheRidge"), None) {
        if GetPropW(old, w!("version")).0 as isize == version && !args.iter().any(|a| a == "--replace") { settings::run(); return Ok(()) }
    }
    for _ in 0..100 {
        let Ok(old) = FindWindowW(w!("BehindTheRidge"), None) else { break };
        let _ = PostMessageW(old, WM_CLOSE, WPARAM(0), LPARAM(0));
        std::thread::sleep(Duration::from_millis(50));
    }

    let mut cfg = config::load().unwrap_or_default();
    if !windowed {
        // First start: switch on "Start with Windows". Later: keep the path right, but respect "off".
        if config::modified().is_none() || config::autostart() { config::set_autostart(true) }
    }
    if config::modified().is_none() { config::save(&cfg) }
    let mut stamp: Option<SystemTime> = config::modified();

    let inst = HINSTANCE(GetModuleHandleW(None)?.0);
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: w!("BehindTheRidge"), hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
    TASKBAR.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
    let host = CreateWindowExW(WS_EX_TOOLWINDOW, w!("BehindTheRidge"), w!("Behind the Ridge"), WS_POPUP, 0, 0, 0, 0, None, None, inst, None)?;
    tray(host, NIM_ADD);
    let _ = SetPropW(host, w!("version"), HANDLE(version as _));
    HOST.store(host.0 as isize, Relaxed);
    let _ = WTSRegisterSessionNotification(host, NOTIFY_FOR_THIS_SESSION);
    let _ = RegisterPowerSettingNotification(HANDLE(host.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
    // Switching, moving, minimising and restoring windows: react at once instead of at the next check.
    let _hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, None, Some(windows_changed), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);

    if !demo {
        std::thread::spawn(audio::run);
        std::thread::spawn(data::run_weather);
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(20)); // the copy that this one replaces has closed by now
            update::tidy();
            loop {
                if INSTALL_UPDATES.load(Relaxed) {
                    match update::check() {
                        Ok(Some(r)) => match update::install(&r) {
                            Ok(()) => config::log(&format!("installed version {}", r.version)),
                            Err(e) => config::log(&format!("update {}: {e}", r.version)),
                        },
                        Ok(None) => {}
                        Err(e) => config::log(&format!("looking for updates: {e}")),
                    }
                    std::thread::sleep(Duration::from_secs(24 * 3600));
                }
                std::thread::sleep(Duration::from_secs(60));
            }
        });
    }
    let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
    let mut screens: Vec<Screen> = vec![];
    let start = Instant::now();
    let mut entered: Option<Instant> = None;
    let mut leaving: Option<Instant> = None;
    // Another wallpaper: the clock leaves, the photos cross-fade, the clock comes back.
    let mut scene = 0;
    let mut switch: Option<(Instant, std::sync::mpsc::Receiver<Option<Photo>>)> = None;
    let mut fading: Option<Instant> = None;
    let mut turn: Option<(u32, u64)> = None;
    let (mut tidy_at, mut tell_at, mut before) = (None::<Instant>, None::<Instant>, None);
    let mut change: Option<(String, String, Instant)> = None;
    // Updating: when this .exe is replaced by a new version, start that one. It then closes this one.
    let exe = std::env::current_exe().ok();
    let version_of = |p: &std::path::PathBuf| std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()));
    let mut mine = exe.as_ref().and_then(version_of);
    let mut seen = mine;
    let (mut second, mut try_at) = (Instant::now(), Instant::now());
    let mut shown = (String::new(), String::new());
    let mut words = (cfg.language.clone(), lang::get(&cfg.language));
    let (mut minute, mut h24) = (99u16, cfg.hours_24);
    let (mut hidden, mut dirty): (Vec<bool>, bool) = (vec![], true);
    let (mut next, mut was_playing, mut saver) = (Instant::now(), false, false);

    loop {
        let mut m = MSG::default();
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            if m.message == WM_QUIT { tray(host, NIM_DELETE); destroy(screens); return Ok(()) }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if MENU.swap(false, Relaxed) {
            menu(host, &cfg);
        }
        if RELOADED.swap(false, Relaxed) { if let Some(c) = config::reload() { cfg = c; stamp = config::modified(); dirty = true } }
        // The next wallpaper, when its time has come. The last period is kept in a file, so that a daily change also
        // happens when the computer was off at midnight.
        if cfg.change_every_minutes > 0 && leaving.is_none() {
            let now = (cfg.change_every_minutes, scenes::period(local_minutes(), cfg.change_every_minutes));
            if turn != Some(now) {
                let before = turn.or_else(|| {
                    let s = std::fs::read_to_string(config::dir().join("rotation.txt")).ok()?;
                    let (a, b) = s.trim().split_once(' ')?;
                    Some((a.parse().ok()?, b.parse().ok()?))
                });
                // A new setting starts with the wallpaper that is on now.
                if before.is_some_and(|b| b.0 == now.0 && b.1 != now.1) {
                    if let Some(c) = config::reload() { cfg = c }
                    cfg.scene = scenes::next(&cfg.scene).into();
                    config::save(&cfg);
                    stamp = config::modified();
                }
                let _ = config::write_safely(config::dir().join("rotation.txt"), &format!("{} {}", now.0, now.1));
                turn = Some(now);
            }
        }
        // Nobody can see it: no drawing, and no listening to the sound either.
        let asleep = LOCKED.load(Relaxed) || SCREEN_OFF.load(Relaxed) || !hidden.is_empty() && hidden.iter().all(|h| *h);
        let glow = cfg.equalizer && cfg.equalizer_strength_percent > 0.0 && !saver;
        audio::ENABLED.store(glow && !asleep, Relaxed);
        INSTALL_UPDATES.store(cfg.install_updates, Relaxed);
        data::set_city(cfg.weather.then(|| (cfg.weather_city.clone(), cfg.weather_position)));

        if REBUILD.swap(false, Relaxed) || screens.iter().any(|s| !IsWindow(s.hwnd).as_bool()) {
            destroy(std::mem::take(&mut screens));
            try_at = Instant::now() + Duration::from_millis(500); // let Windows finish what it's doing
        }
        if screens.is_empty() {
            if Instant::now() >= try_at {
                try_at = Instant::now() + Duration::from_secs(2);
                if let Some(s) = build(&factory, windowed, scenes::index(&cfg.scene)) { screens = s; scene = scenes::index(&cfg.scene); switch = None; hidden = vec![false; screens.len()]; dirty = true; entered.get_or_insert(Instant::now()); }
            }
            if screens.is_empty() && LEAVE.load(Relaxed) { PostQuitMessage(0); continue }
            if screens.is_empty() { std::thread::sleep(Duration::from_millis(100)); continue }
        }

        // Once a second: settings file and covered monitors.
        if second.elapsed() >= Duration::from_secs(1) {
            second = Instant::now();
            let t = config::modified();
            if t != stamp { stamp = t; if let Some(c) = config::reload() { cfg = c; dirty = true } }
            if let Some(p) = &exe {
                let v = version_of(p);
                // Only once the new file has stopped changing, so never halfway through a copy.
                if v.is_some() && v != mine && v == seen && leaving.is_none() {
                    match std::process::Command::new(p).args(&args).arg("--replace").spawn() {
                        Ok(_) => config::log("a new version was put in place; starting it"),
                        Err(e) => config::log(&format!("new version did not start: {e}")),
                    }
                    mine = v; // try each version once
                }
                seen = v;
            }
            let mut power = SYSTEM_POWER_STATUS::default();
            saver = GetSystemPowerStatus(&mut power).is_ok() && power.SystemStatusFlag == 1; // battery saver
        }
        // Which monitors are there, and which are covered: when windows change, and otherwise once a second.
        if !windowed && (LOOK.swap(false, Relaxed) || second.elapsed() < Duration::from_millis(5)) {
            let (here, had) = (desktop::monitors(), screens.iter().map(|s| s.rect).collect::<Vec<_>>());
            if !here.is_empty() && here != had {
                config::log(&format!("monitors changed: {} -> {}", had.len(), here.len()));
                REBUILD.store(true, Relaxed);
                continue;
            }
            hidden = desktop::covered(&had);
        }
        // The date only has to be worked out when the minute or the language changes.
        if words.0 != cfg.language { words = (cfg.language.clone(), lang::get(&cfg.language)); minute = 99 }
        let m = GetLocalTime().wMinute;
        let now = if m != minute || cfg.hours_24 != h24 { (minute, h24) = (m, cfg.hours_24); clock(&cfg, &words.1) } else { shown.clone() };
        if now != shown {
            let old = std::mem::replace(&mut shown, now);
            if !old.0.is_empty() { change = Some((old.0, old.1, Instant::now())) }
            dirty = true;
        }
        dirty |= data::CHANGED.swap(false, Relaxed);

        let mut levels = *audio::LEVELS.lock().unwrap();
        let seconds = (start.elapsed().as_secs_f64() % 6283.0) as f32;
        if demo {
            levels = std::array::from_fn(|i| {
                let x = i as f32 / BANDS as f32;
                ((0.95 - 0.6 * x) * (0.6 + 0.28 * (seconds * 3.0 + i as f32 * 0.6).sin() + 0.12 * (seconds * 5.0 + i as f32 * 2.1).sin())).clamp(0.0, 1.0)
            });
        }
        let playing = glow && levels.iter().any(|v| *v > 0.0);

        // Animations. They only cost anything while they run.
        const CHANGE: f32 = 1.4;
        const LEAVING: f32 = 1.1;
        const FADING: f32 = 1.2;
        let since = |t: Instant| t.elapsed().as_secs_f32();
        if LEAVE.load(Relaxed) && leaving.is_none() { leaving = Some(Instant::now()) }
        if leaving.is_some_and(|t| since(t) > LEAVING + 0.05 || hidden.iter().all(|h| *h)) { PostQuitMessage(0); continue }
        if change.as_ref().is_some_and(|c| since(c.2) > CHANGE) { change = None; dirty = true }
        if fading.is_some_and(|t| since(t) > FADING) { fading = None; dirty = true; for s in &mut screens { s.renderer.done() } }
        let wanted = scenes::index(&cfg.scene);
        if wanted != scene && switch.is_none() && fading.is_none() && leaving.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || { let _ = tx.send(Photo::decode(wanted).ok()); wake() });
            switch = Some((Instant::now(), rx));
        }
        if switch.as_ref().is_some_and(|s| asleep || since(s.0) > LEAVING) {
            if let Ok(photo) = switch.as_ref().unwrap().1.try_recv() {
                switch = None;
                if let Some(p) = photo {
                    for s in &mut screens { if let Err(e) = s.renderer.show(&p) { config::log(&format!("wallpaper: {e}")); REBUILD.store(true, Relaxed) } }
                    scene = p.scene;
                    fading = Some(Instant::now());
                    entered = Some(Instant::now() + Duration::from_millis(500));
                    dirty = true;
                }
            }
        }
        let entry = entered.map_or(99.0, |t| Instant::now().saturating_duration_since(t).as_secs_f32());
        if (2.8..3.2).contains(&entry) { dirty = true } // the last frame of the entrance
        let moving = switch.is_some() || fading.is_some() || change.is_some() || leaving.is_some() || entry < 2.8;
        // Something to draw besides the light: also once more after an animation or the sound ends.
        let full = std::mem::take(&mut dirty) || moving;
        let sky = playing || std::mem::replace(&mut was_playing, playing);
        let mut lost = false;
        for (s, hidden) in screens.iter_mut().zip(&hidden) {
            s.stale |= full && (!moving || fading.is_some() || !cfg.main_monitor_only || (s.rect.left, s.rect.top) == (0, 0));
            // Covered monitors only remember that they are out of date, and catch up when they can be seen.
            if *hidden || asleep { s.stale |= sky; continue }
            let bare = cfg.main_monitor_only && (s.rect.left, s.rect.top) != (0, 0); // the main monitor is at 0,0
            if s.stale || sky && !bare {
                let f = Frame {
                    cfg: &cfg, lang: &words.1, time: &shown.0, date: &shown.1, levels, entered: entry, leaving: leaving.map(|t| since(t) / LEAVING).or(switch.as_ref().map(|s| since(s.0) / LEAVING)),
                    fading: fading.map(|t| since(t) / FADING),
                    old: change.as_ref().map(|c| (c.0.as_str(), c.1.as_str(), since(c.2) / CHANGE)), sky_only: !s.stale, bare,
                    weather: if demo { Some(data::Weather { temp: 4.0, code: 61, place: "Amsterdam".into() }) } else { data::WEATHER.lock().unwrap().clone() },
                };
                s.stale = false;
                if let Err(e) = s.renderer.draw(&f) { config::log(&format!("drawing: {e}")); lost = true }
            }
        }
        if lost { REBUILD.store(true, Relaxed) }
        // Loading photos takes far more memory than showing them: give it back once things are quiet.
        if moving { tidy_at = Some(Instant::now() + Duration::from_secs(5)) }
        if tidy_at.is_some_and(|t| Instant::now() >= t) {
            tidy_at = None;
            if before.is_none() { before = Some(config::memory().1); tell_at = Some(Instant::now() + Duration::from_secs(20)) }
            config::free_memory();
        }

        if tell_at.is_some_and(|t| Instant::now() >= t) {
            tell_at = None;
            let (held, ram) = config::memory();
            config::log(&format!("memory: {ram} MB in RAM ({} MB while starting), {held} MB held", before.unwrap_or(0)));
        }

        // 60 frames a second for animations, 30 for the slow light, and otherwise sleep until something happens.
        let step = if asleep { None } else if moving { Some(16_667) } else if playing || was_playing { Some(33_333) } else { None };
        if let Some(us) = step {
            next = (next + Duration::from_micros(us)).max(Instant::now());
            std::thread::sleep(next - Instant::now().min(next));
        } else {
            let minute = 60_000 - { let t = GetLocalTime(); t.wSecond as u32 * 1000 + t.wMilliseconds as u32 };
            MsgWaitForMultipleObjects(None, false, minute.min(1000) + 1, QS_ALLINPUT);
        }
    }
}
