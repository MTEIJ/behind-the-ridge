//! What the program keeps, in %APPDATA%\BehindTheRidge: settings.json with a backup, and log.txt. Also the "start with Windows" registry entry.
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::PathBuf, time::SystemTime};
use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::*;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// One of the ids in scenes.rs.
    pub scene: String,
    /// Minutes until the next wallpaper; 0 never, 60 on the hour, 1440 at midnight.
    pub change_every_minutes: u32,
    /// 0 Big Shoulders, 1 Unbounded, 2 Anton, 3 Outfit thin, 4 Limelight
    pub font: usize,
    pub clock_size_percent: f32,
    /// Positive moves the clock up, negative down.
    pub clock_height: f32,
    /// "auto" takes the colour that belongs to the wallpaper.
    pub clock_color: String,
    pub clock_opacity_percent: f32,
    pub hours_24: bool,
    pub equalizer: bool,
    pub equalizer_strength_percent: f32,
    pub weather: bool,
    pub weather_city: String,
    /// Latitude and longitude, when the city was picked from the search results.
    pub weather_position: Option<[f64; 2]>,
    /// Other monitors then show just the photo.
    pub main_monitor_only: bool,
    /// A code from ui/languages.txt, or "auto" for the language of Windows.
    pub language: String,
    pub install_updates: bool,
}
impl Default for Config {
    fn default() -> Self {
        Config {
            scene: "night".into(), change_every_minutes: 0, font: 0, clock_size_percent: 100.0, clock_height: 0.0, clock_color: "auto".into(), clock_opacity_percent: 40.0, hours_24: true,
            equalizer: true, equalizer_strength_percent: 50.0, weather: true, weather_city: "Amsterdam".into(), weather_position: None, main_monitor_only: false,
            language: "auto".into(), install_updates: false,
        }
    }
}
impl Config {
    fn sane(mut self) -> Self {
        self.font = self.font.min(4);
        self.change_every_minutes = self.change_every_minutes.min(7 * 1440);
        if self.clock_color.eq_ignore_ascii_case("#E4EEEA") { self.clock_color = "auto".into() } // the fixed colour of older versions
        self.clock_size_percent = self.clock_size_percent.clamp(40.0, 150.0);
        self.equalizer_strength_percent = self.equalizer_strength_percent.clamp(0.0, 100.0);
        self.clock_height = self.clock_height.clamp(-100.0, 100.0);
        self.clock_opacity_percent = self.clock_opacity_percent.clamp(5.0, 100.0);
        self
    }
    pub fn color(&self) -> Option<[f32; 3]> {
        u32::from_str_radix(self.clock_color.trim().strip_prefix('#')?, 16).ok().map(crate::scenes::hex)
    }
}

pub fn dir() -> PathBuf {
    let d = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("BehindTheRidge");
    let _ = fs::create_dir_all(&d);
    d
}
pub fn path() -> PathBuf { dir().join("settings.json") }
pub fn modified() -> Option<SystemTime> { fs::metadata(path()).ok()?.modified().ok() }

fn read(p: PathBuf) -> Option<Config> {
    let s = fs::read_to_string(p).ok()?;
    serde_json::from_str::<Config>(s.trim_start_matches('\u{feff}')).ok().map(Config::sane)
}
/// None when the file is missing or isn't valid (for example halfway through an edit by hand).
pub fn reload() -> Option<Config> { read(path()) }
/// At startup: a damaged file falls back to the backup.
pub fn load() -> Option<Config> {
    reload().or_else(|| {
        let c = read(backup())?;
        log("settings.json could not be read; using the backup");
        Some(c)
    })
}
fn backup() -> PathBuf { dir().join("settings.backup.json") }
pub fn save(c: &Config) {
    // The previous good version becomes the backup.
    if reload().is_some() { let _ = fs::copy(path(), backup()); }
    if let Err(e) = write_safely(path(), &serde_json::to_string_pretty(c).unwrap()) { log(&format!("saving settings: {e}")) }
}
/// Writes next to the file and then swaps, so a crash or power cut never leaves half a file.
pub fn write_safely(p: PathBuf, text: &str) -> std::io::Result<()> {
    let new = p.with_extension("new");
    let mut f = fs::File::create(&new)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    fs::rename(new, p)
}
/// Memory in MB: what the program holds, and how much of it is in RAM.
pub fn memory() -> (usize, usize) {
    use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
    let mut m = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    unsafe { let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut _, m.cb); }
    (m.PrivateUsage >> 20, m.WorkingSetSize >> 20)
}
/// Gives back the RAM that was only needed for starting up or for loading a photo.
pub fn free_memory() {
    use windows::Win32::System::{ProcessStatus::K32EmptyWorkingSet, Threading::GetCurrentProcess};
    unsafe { let _ = K32EmptyWorkingSet(GetCurrentProcess()); }
}
pub fn log(msg: &str) {
    let p = dir().join("log.txt");
    if fs::metadata(&p).map(|m| m.len() > 200_000).unwrap_or(false) { let _ = fs::remove_file(&p); }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) {
        let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "[{t}] {msg}");
    }
}

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("BehindTheRidge");

pub fn autostart() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, None, None, None).is_ok() }
}
/// Points the entry at wherever this .exe is now, so moving the file and running it once is enough.
pub fn set_autostart(on: bool) {
    unsafe {
        let r = if on {
            let Ok(exe) = std::env::current_exe() else { return };
            let v: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(v.as_ptr().cast()), (v.len() * 2) as u32)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME)
        };
        if r.is_err() { log(&format!("start with Windows: {r:?}")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_survive_damage_and_old_versions() {
        std::env::set_var("APPDATA", std::env::temp_dir().join("ridge-test"));
        let a = Config { font: 2, ..Default::default() };
        save(&a);
        save(&Config { font: 3, ..a.clone() });
        assert!(load().unwrap().font == 3);
        fs::write(path(), "{ \"font\": ").unwrap();
        assert!(reload().is_none());
        assert!(load().unwrap() == a, "backup");
        fs::write(path(), r#"{"font":1,"movement_percent":50,"cpu_and_ram":true,"clock_opacity_percent":900}"#).unwrap();
        let c = load().unwrap();
        assert!(c.font == 1 && c.clock_opacity_percent == 100.0 && c.weather_city == "Amsterdam");
    }
}
