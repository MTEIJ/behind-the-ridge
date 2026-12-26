//! Listens to what the PC is playing (WASAPI loopback) and turns it into 32 frequency bands.
//! Nothing is recorded or stored. The capture stream is only open while there is sound, because an
//! open audio stream can stop Windows from going to sleep.
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Mutex};
use std::{thread::sleep, time::{Duration, Instant}};
use windows::core::Result;
use windows::Win32::Media::Audio::{Endpoints::IAudioMeterInformation, *};
use windows::Win32::System::Com::*;

pub const BANDS: usize = 32;
const N: usize = 4096;
pub static ENABLED: AtomicBool = AtomicBool::new(false);
pub static LEVELS: Mutex<[f32; BANDS]> = Mutex::new([0.0; BANDS]);

pub struct Analyzer { window: Vec<f32>, reference: f32, last: Instant }
impl Analyzer {
    pub fn new() -> Self {
        let window = (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).collect();
        Analyzer { window, reference: -40.0, last: Instant::now() }
    }
    /// Band heights 0..1 for the newest N mono samples.
    pub fn bands(&mut self, samples: &[f32], rate: f32) -> [f32; BANDS] {
        let mut re: Vec<f32> = samples.iter().zip(&self.window).map(|(s, w)| s * w).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im);
        let mag: Vec<f32> = (0..N / 2).map(|k| re[k].hypot(im[k]) / (N as f32 / 4.0)).collect();
        let (lo, hi) = (40f32, 14000f32.min(rate * 0.45));
        let edge = |i: usize| lo * (hi / lo).powf(i as f32 / BANDS as f32);
        let mut db = [0f32; BANDS];
        for (i, d) in db.iter_mut().enumerate() {
            let (a, b) = (edge(i) * N as f32 / rate, edge(i + 1) * N as f32 / rate);
            let (c, k) = ((a + b) / 2.0, ((a + b) / 2.0) as usize);
            let mid = mag[k] + (mag[k + 1] - mag[k]) * c.fract();
            let peak = mag[a.ceil() as usize..=(b as usize).max(a.ceil() as usize)].iter().fold(mid, |m, v| m.max(*v));
            // Music has less energy up high; lift it 3 dB per octave so the whole range moves.
            *d = 20.0 * peak.max(1e-6).log10() + 3.0 * (edge(i) / lo).log2();
        }
        let top = db.iter().fold(-120f32, |m, v| m.max(*v));
        let dt = self.last.elapsed().as_secs_f32().min(0.1);
        self.last = Instant::now();
        // Automatic gain: follow loud passages at once, relax slowly, never amplify near-silence.
        self.reference = top.max(self.reference - 4.0 * dt).max(-45.0);
        db.map(|d| ((d - self.reference + 34.0) / 34.0).clamp(0.0, 1.0).powf(1.4))
    }
}

fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i { re.swap(i, j); im.swap(i, j); }
    }
    let mut len = 2;
    while len <= n {
        let step = -std::f32::consts::TAU / len as f32;
        for k in 0..len / 2 {
            let (s, c) = (step * k as f32).sin_cos();
            for a in (k..n).step_by(len) {
                let b = a + len / 2;
                let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - x; im[b] = im[a] - y;
                re[a] += x; im[a] += y;
            }
        }
        len *= 2;
    }
}

fn publish(target: [f32; BANDS], dt: f32) {
    let mut l = LEVELS.lock().unwrap();
    for (v, t) in l.iter_mut().zip(target) {
        let speed = if t > *v { 11.0 } else { 2.6 };
        *v += (t - *v) * (1.0 - (-speed * dt).exp());
        if *v < 0.004 { *v = 0.0 }
    }
}

pub fn run() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        loop {
            if ENABLED.load(Relaxed) { let _ = listen(); }
            publish([0.0; BANDS], 1.0);
            sleep(Duration::from_millis(1000));
        }
    }
}

unsafe fn id(d: &IMMDevice) -> Result<String> {
    let p = d.GetId()?;
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    Ok(s)
}

unsafe fn listen() -> Result<()> {
    let list: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let device = list.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
    let name = id(&device)?;
    let meter: IAudioMeterInformation = device.Activate(CLSCTX_ALL, None)?;
    let mut analyzer = Analyzer::new();
    let mut n = 0u32;
    while ENABLED.load(Relaxed) {
        if meter.GetPeakValue()? > 1e-4 { capture(&list, &device, &name, &mut analyzer)?; }
        sleep(Duration::from_millis(150));
        n += 1;
        if n % 10 == 0 && id(&list.GetDefaultAudioEndpoint(eRender, eMultimedia)?)? != name { break }
    }
    Ok(())
}

unsafe fn capture(list: &IMMDeviceEnumerator, device: &IMMDevice, name: &str, an: &mut Analyzer) -> Result<()> {
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
    let fmt = client.GetMixFormat()?;
    let (rate, ch, bits) = ((*fmt).nSamplesPerSec, (*fmt).nChannels as usize, (*fmt).wBitsPerSample);
    let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, fmt, None);
    CoTaskMemFree(Some(fmt as _));
    init?;
    let cap: IAudioCaptureClient = client.GetService()?;
    client.Start()?;
    let mut ring = vec![0f32; N];
    let (mut heard, mut packet, mut tick, mut checked) = (Instant::now(), Instant::now(), Instant::now(), Instant::now());
    let result = (|| -> Result<()> {
        while ENABLED.load(Relaxed) && heard.elapsed().as_secs() < 3 {
            sleep(Duration::from_millis(30));
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                cap.GetBuffer(&mut p, &mut frames, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                for f in 0..frames as usize {
                    let mut s = 0.0;
                    if !silent {
                        for c in 0..ch {
                            s += match bits { // Windows mixes in 32-bit float; 16-bit is only a fallback
                                32 => *(p as *const f32).add(f * ch + c),
                                16 => *(p as *const i16).add(f * ch + c) as f32 / 32768.0,
                                _ => 0.0,
                            };
                        }
                    }
                    ring.push(s / ch as f32);
                }
                cap.ReleaseBuffer(frames)?;
                packet = Instant::now();
            }
            let cut = ring.len() - N;
            ring.drain(..cut);
            let playing = packet.elapsed().as_millis() < 120 && ring[N - 1024..].iter().any(|s| s.abs() > 1e-4);
            if playing { heard = Instant::now() }
            let target = if playing { an.bands(&ring, rate as f32) } else { [0.0; BANDS] };
            publish(target, tick.elapsed().as_secs_f32());
            if playing { crate::wake() }
            tick = Instant::now();
            if checked.elapsed().as_secs() >= 2 {
                checked = Instant::now();
                if id(&list.GetDefaultAudioEndpoint(eRender, eMultimedia)?)? != name { break }
            }
        }
        Ok(())
    })();
    let _ = client.Stop();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(f: f32) -> usize {
        let s: Vec<f32> = (0..N).map(|i| 0.5 * (std::f32::consts::TAU * f * i as f32 / 48000.0).sin()).collect();
        let b = Analyzer::new().bands(&s, 48000.0);
        (0..BANDS).max_by(|x, y| b[*x].total_cmp(&b[*y])).unwrap()
    }
    #[test]
    fn tones_land_in_the_right_band() {
        for f in [60.0f32, 200.0, 1000.0, 5000.0, 12000.0] {
            let want = ((f / 40.0).ln() / (14000f32 / 40.0).ln() * BANDS as f32) as i32;
            assert!((tone(f) as i32 - want).abs() <= 1, "{f} Hz -> {} want {want}", tone(f));
        }
    }
    #[test]
    fn silence_is_flat() { assert!(Analyzer::new().bands(&vec![0.0; N], 48000.0).iter().all(|v| *v == 0.0)) }
}
