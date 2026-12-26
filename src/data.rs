//! Weather from Open-Meteo, fetched in the background.
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Condvar, Mutex};
use std::time::Duration;
use serde::{Deserialize, Serialize};
use windows::core::{w, HSTRING};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Weather { pub temp: f32, pub code: i64, pub place: String }
#[derive(Clone)]
pub struct Place { pub name: String, pub region: String, pub lat: f64, pub lon: f64 }
type City = (String, Option<[f64; 2]>);

pub static WEATHER: Mutex<Option<Weather>> = Mutex::new(None);
pub static CHANGED: AtomicBool = AtomicBool::new(false);
static CITY: Mutex<Option<City>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();

/// None switches the weather off, and then nothing is sent anywhere.
pub fn set_city(c: Option<City>) {
    let mut g = CITY.lock().unwrap();
    if *g != c { *g = c; *WEATHER.lock().unwrap() = None; CHANGED.store(true, Relaxed); WAKE.notify_all(); }
}

/// The last known weather is kept in weather.json, so it is there at once after a restart.
#[derive(Serialize, Deserialize)]
struct Kept { city: City, at: u64, weather: Weather }
fn kept() -> std::path::PathBuf { crate::config::dir().join("weather.json") }
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

/// A small HTTPS GET through WinHTTP, which follows the proxy settings of Windows.
fn fetch(url: &str) -> windows::core::Result<Vec<u8>> {
    use windows::Win32::Networking::WinHttp::*;
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle { fn drop(&mut self) { unsafe { let _ = WinHttpCloseHandle(self.0); } } }
    let open = |h: *mut core::ffi::c_void| if h.is_null() { Err(windows::core::Error::from_win32()) } else { Ok(Handle(h)) };
    let (host, path) = url.trim_start_matches("https://").split_once('/').unwrap_or((url, ""));
    unsafe {
        let session = open(WinHttpOpen(w!("BehindTheRidge"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000)?;
        let connection = open(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = open(WinHttpOpenRequest(connection.0, w!("GET"), &HSTRING::from(format!("/{path}")), None, None, std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let mut body = vec![];
        loop {
            let (mut part, mut n) = ([0u8; 4096], 0u32);
            WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n)?;
            if n == 0 || body.len() > 1_000_000 { return Ok(body) }
            body.extend_from_slice(&part[..n as usize]);
        }
    }
}
fn get(url: &str) -> Option<serde_json::Value> {
    let host = url.split('/').nth(2).unwrap_or_default();
    match fetch(url) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| crate::config::log(&format!("{host} sent something unexpected: {e}"))).ok(),
        Err(e) => { crate::config::log(&format!("{host}: {e}")); None }
    }
}
fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// None means no connection; an empty list means no such place.
pub fn search(name: &str, count: u32) -> Option<Vec<Place>> {
    let v = get(&format!("https://geocoding-api.open-meteo.com/v1/search?count={count}&name={}", encode(name)))?;
    Some(v["results"].as_array().map(|r| r.iter().filter_map(|p| Some(Place {
        name: p["name"].as_str()?.into(),
        region: [&p["admin1"], &p["country"]].iter().filter_map(|t| t.as_str()).collect::<Vec<_>>().join(", "),
        lat: p["latitude"].as_f64()?, lon: p["longitude"].as_f64()?,
    })).collect()).unwrap_or_default())
}

const FRESH: u64 = 20 * 60;
pub fn run_weather() {
    let mut memory: Option<Kept> = std::fs::read_to_string(kept()).ok().and_then(|s| serde_json::from_str(&s).ok());
    let mut place: Option<(City, [f64; 2])> = None;
    let mut tries = 0u32;
    let mut city = CITY.lock().unwrap();
    loop {
        let mut wait = FRESH;
        if let Some(c) = city.clone().filter(|c| !c.0.trim().is_empty()) {
            let known = memory.as_ref().filter(|k| k.city == c).map(|k| (now().saturating_sub(k.at), k.weather.clone()));
            if let Some((_, w)) = known.as_ref().filter(|(age, _)| *age < 3 * 3600) { show(Some(w.clone())) }
            if let Some((age, _)) = known.filter(|(age, _)| *age < FRESH) {
                city = WAKE.wait_timeout(city, Duration::from_secs(FRESH - age + 1)).unwrap().0;
                continue;
            }
            drop(city);
            if place.as_ref().map(|p| &p.0) != Some(&c) {
                place = c.1.or_else(|| search(c.0.trim(), 1)?.first().map(|p| [p.lat, p.lon])).map(|at| (c.clone(), at));
            }
            let fresh = place.as_ref().and_then(|(c, at)| {
                let v = get(&format!("https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&current=temperature_2m,weather_code", at[0], at[1]))?;
                let v = &v["current"];
                Some(Weather { temp: v["temperature_2m"].as_f64()? as f32, code: v["weather_code"].as_i64()?, place: c.0.clone() })
            });
            city = CITY.lock().unwrap();
            if city.as_ref() != Some(&c) { continue } // changed while we were fetching
            if let Some(w) = fresh {
                show(Some(w.clone()));
                let k = Kept { city: c, at: now(), weather: w };
                let _ = crate::config::write_safely(kept(), &serde_json::to_string(&k).unwrap());
                memory = Some(k);
                tries = 0;
            } else {
                // Soon at first (at login the network is often a few seconds late), then less often.
                wait = [5, 15, 60, 300][tries.min(3) as usize];
                tries += 1;
            }
        }
        city = WAKE.wait_timeout(city, Duration::from_secs(wait)).unwrap().0;
    }
}
fn show(w: Option<Weather>) { *WEATHER.lock().unwrap() = w; CHANGED.store(true, Relaxed); crate::wake() }

pub fn describe(code: i64, nl: bool) -> &'static str {
    let (en, du) = match code {
        0 => ("Clear", "Helder"), 1 => ("Mostly clear", "Vrijwel helder"), 2 => ("Partly cloudy", "Half bewolkt"),
        3..=44 => ("Overcast", "Bewolkt"), 45..=50 => ("Fog", "Mist"), 51..=55 => ("Drizzle", "Motregen"),
        56..=60 => ("Freezing drizzle", "IJzelende motregen"), 61..=65 => ("Rain", "Regen"), 66..=70 => ("Freezing rain", "IJzel"),
        71..=76 => ("Snow", "Sneeuw"), 77..=79 => ("Snow grains", "Motsneeuw"), 80..=84 => ("Showers", "Buien"),
        85..=94 => ("Snow showers", "Sneeuwbuien"), _ => ("Thunderstorm", "Onweer"),
    };
    if nl { du } else { en }
}
