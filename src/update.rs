//! Updates from GitHub: looks for a newer release, checks it and puts it in place of this .exe. The running program then notices its new file and restarts itself.
use std::{ffi::OsString, fs, io::Write, os::windows::fs::OpenOptionsExt, path::{Path, PathBuf}, time::Duration};
use windows::core::{w, HSTRING};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};

const LATEST: &str = "https://api.github.com/repos/MTEIJ/behind-the-ridge/releases/latest";
const DOWNLOADS: &str = "https://github.com/MTEIJ/behind-the-ridge/releases/download/";
const FILE: &str = if cfg!(target_arch = "aarch64") { "behind-the-ridge-arm64.exe" } else { "behind-the-ridge-x64.exe" };
const SUMS: &str = "SHA256SUMS.txt";
const LIMIT: usize = 200_000_000;

/// A newer version, with the download addresses of the .exe and of SHA256SUMS.txt.
#[derive(Clone, Debug, PartialEq)]
pub struct Release { pub version: String, pub file: String, pub sums: String }

/// None means there is nothing newer for this processor.
pub fn check() -> Result<Option<Release>, String> {
    let Some(body) = get(LATEST)? else { return Ok(None) };
    let v = serde_json::from_slice(&body).map_err(|e| format!("GitHub sent something unexpected: {e}"))?;
    Ok(newer_release(&v, env!("CARGO_PKG_VERSION")))
}
fn newer_release(v: &serde_json::Value, current: &str) -> Option<Release> {
    let tag = v["tag_name"].as_str()?;
    if !newer(tag, current) { return None }
    let url = |name: &str| v["assets"].as_array()?.iter().find(|a| a["name"] == name)?["browser_download_url"].as_str().map(String::from);
    Some(Release { version: tag.trim_start_matches('v').into(), file: url(FILE)?, sums: url(SUMS)? })
}
/// Compares number by number, so 1.10 is newer than 1.9. A tag that isn't a plain version is never newer.
fn newer(tag: &str, current: &str) -> bool {
    let parts = |v: &str| -> Option<Vec<u64>> {
        let mut p = v.trim_start_matches('v').split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u64>>>()?;
        while p.last() == Some(&0) { p.pop(); } // 1.7 and 1.7.0 are the same
        Some(p)
    };
    matches!((parts(tag), parts(current)), (Some(a), Some(b)) if a > b)
}

/// Downloads, checks and swaps the files. Starts nothing.
pub fn install(r: &Release) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("can't find this program's own file: {e}"))?;
    if let Some(bad) = [&r.file, &r.sums].into_iter().find(|u| !ours(u)) { return Err(format!("not a download address of this program: {bad}")) }
    let download = |url: &str| get(url)?.ok_or_else(|| format!("{url} doesn't exist (404)"));
    let sums = download(&r.sums)?;
    let name = r.file.rsplit('/').next().unwrap_or_default();
    let expected = sum_for(&String::from_utf8_lossy(&sums), name).ok_or_else(|| format!("{SUMS} has no checksum for {name}"))?;
    let data = download(&r.file)?;
    if sha256(&data)? != expected { return Err("the download is damaged: its checksum is wrong".into()) }
    if !data.starts_with(b"MZ") { return Err("the download isn't a Windows program".into()) }
    let new = beside(&exe, ".new");
    if let Err(e) = write(&new, &data) {
        let _ = fs::remove_file(&new);
        return Err(format!("can't write {}: {e}", new.display()));
    }
    swap(&exe)
}
/// Only plain characters and no "..", so an address can't lead out of the folder it starts with.
fn ours(url: &str) -> bool {
    url.strip_prefix(DOWNLOADS).and_then(|rest| rest.split_once('/')).is_some_and(|(tag, file)| {
        [tag, file].iter().all(|s| !s.is_empty() && !s.contains("..") && *s != "." && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)))
    })
}
/// Finds a file in the output of sha256sum: "<hash>  <name>", or "<hash> *<name>".
fn sum_for(sums: &str, name: &str) -> Option<String> {
    sums.trim_start_matches('\u{feff}').lines().find_map(|l| {
        let (hash, file) = l.trim().split_once(' ')?;
        let file = file.strip_prefix([' ', '*']).unwrap_or(file);
        (file == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
    })
}
fn sha256(data: &[u8]) -> Result<String, String> {
    let mut hash = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }.ok().map_err(|e| format!("can't compute the checksum: {e}"))?;
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// The path of the .exe with something behind it.
fn beside(exe: &Path, end: &str) -> PathBuf {
    let mut p = OsString::from(exe);
    p.push(end);
    p.into()
}
/// Nobody else can open the file until it is complete, so two updates at once can't mix.
fn write(p: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(p)?;
    f.write_all(data)?;
    f.sync_all()
}
/// Windows doesn't let a running .exe be overwritten, but it can be renamed.
fn swap(exe: &Path) -> Result<(), String> {
    let new = beside(exe, ".new");
    // An older .old may still be running; then use .2.old and so on.
    let mut old = beside(exe, ".old");
    let mut moved = fs::rename(exe, &old);
    for n in 2..10 {
        if moved.is_ok() || !old.exists() { break }
        old = beside(exe, &format!(".{n}.old"));
        moved = fs::rename(exe, &old);
    }
    if let Err(e) = moved {
        let _ = fs::remove_file(&new);
        return Err(format!("can't rename the running program: {e}"));
    }
    if let Err(e) = rename(&new, exe) {
        rename(&old, exe).map_err(|b| format!("can't put the new version in place ({e}) or the old one back ({b}); the program is now {}", old.display()))?;
        let _ = fs::remove_file(&new);
        return Err(format!("can't put the new version in place: {e}"));
    }
    Ok(())
}
/// A virus scanner may hold a new file for a moment, so this tries for a second.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 0..5 {
        if fs::rename(from, to).is_ok() { return Ok(()) }
        std::thread::sleep(Duration::from_millis(200));
    }
    fs::rename(from, to)
}

/// At startup: removes what earlier updates left behind. What is still in use stays until next time.
pub fn tidy() {
    let Ok(exe) = std::env::current_exe() else { return };
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name().and_then(|n| n.to_str())) else { return };
    let Ok(files) = fs::read_dir(dir) else { return };
    let files = files.flatten().filter(|f| f.file_type().is_ok_and(|t| t.is_file())).filter_map(|f| f.file_name().into_string().ok());
    for f in files.filter(|f| leftover(name, f)) { let _ = fs::remove_file(dir.join(f)); }
}
fn leftover(exe: &str, file: &str) -> bool {
    !exe.is_empty() && file.strip_prefix(exe).is_some_and(|end| end == ".new" || end.ends_with(".old"))
}

/// An HTTPS GET through WinHTTP, which follows the proxy settings of Windows, and redirects as long as they stay on https. None means 404.
fn get(url: &str) -> Result<Option<Vec<u8>>, String> {
    let (host, path) = url.strip_prefix("https://").and_then(|u| u.split_once('/')).ok_or_else(|| format!("not an https address: {url}"))?;
    match unsafe { request(host, path) }.map_err(|e| format!("{host}: {}", explain(&e)))? {
        (200, Some(body)) => Ok(Some(body)),
        (200, None) => Err(format!("{host}: the file is too big")),
        (404, _) => Ok(None),
        (status, _) => Err(format!("{host} answered with status {status}")),
    }
}
/// The status, and with status 200 also the body, unless that is over the limit.
unsafe fn request(host: &str, path: &str) -> windows::core::Result<(u32, Option<Vec<u8>>)> {
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle { fn drop(&mut self) { unsafe { let _ = WinHttpCloseHandle(self.0); } } }
    let open = |h: *mut core::ffi::c_void| if h.is_null() { Err(windows::core::Error::from_win32()) } else { Ok(Handle(h)) };
    let session = open(WinHttpOpen(w!("BehindTheRidge"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
    WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 60_000)?;
    let connection = open(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
    let request = open(WinHttpOpenRequest(connection.0, w!("GET"), &HSTRING::from(format!("/{path}")), None, None, std::ptr::null(), WINHTTP_FLAG_SECURE))?;
    WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
    WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
    let (mut status, mut size) = (0u32, 4u32);
    WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, None, Some((&mut status as *mut u32).cast()), &mut size, std::ptr::null_mut())?;
    if status != 200 { return Ok((status, None)) }
    let (mut body, mut part) = (vec![], vec![0u8; 65536]);
    loop {
        let mut n = 0u32;
        WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n)?;
        if n == 0 { return Ok((status, Some(body))) }
        if body.len() + n as usize > LIMIT { return Ok((status, None)) }
        body.extend_from_slice(&part[..n as usize]);
    }
}
/// Windows has no text of its own for WinHTTP's errors, only a number.
fn explain(e: &windows::core::Error) -> String {
    let text = match e.code().0 as u32 & 0xFFFF {
        12002 => "no answer in time",
        12007 => "address not found; is there an internet connection?",
        12029 => "can't connect",
        12030 | 12152 => "the connection was broken off",
        12175 => "no secure connection possible",
        _ => return e.to_string(),
    };
    format!("{text} (Windows error {})", e.code().0 as u32 & 0xFFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        for (tag, current) in [("v1.7.0", "1.6.0"), ("1.10.0", "1.9.9"), ("v2.0.0", "1.99.99"), ("v1.6.0.1", "1.6.0"), ("v1.6.1", "1.6")] { assert!(newer(tag, current), "{tag} > {current}") }
        for (tag, current) in [("v1.6.0", "1.6.0"), ("v1.6", "1.6.0"), ("v1.5.9", "1.6.0"), ("v1.9.0", "1.10.0"), ("nightly", "1.6.0"), ("v1.7.0-beta", "1.6.0"), ("", "1.6.0")] { assert!(!newer(tag, current), "{tag} <= {current}") }
    }
    #[test]
    fn release_needs_both_files() {
        let asset = |n: &str| serde_json::json!({ "name": n, "browser_download_url": format!("{DOWNLOADS}v1.7.0/{n}") });
        let release = |a: Vec<serde_json::Value>| serde_json::json!({ "tag_name": "v1.7.0", "assets": a });
        let all = release(vec![asset("other.zip"), asset(FILE), asset(SUMS)]);
        let r = newer_release(&all, "1.6.0").unwrap();
        assert_eq!(r, Release { version: "1.7.0".into(), file: format!("{DOWNLOADS}v1.7.0/{FILE}"), sums: format!("{DOWNLOADS}v1.7.0/{SUMS}") });
        assert!(ours(&r.file) && ours(&r.sums));
        assert!(newer_release(&all, "1.7.0").is_none());
        assert!(newer_release(&release(vec![asset("behind-the-ridge-mips.exe"), asset(SUMS)]), "1.6.0").is_none());
        assert!(newer_release(&release(vec![asset(FILE)]), "1.6.0").is_none());
        assert!(newer_release(&serde_json::json!({ "message": "?" }), "1.6.0").is_none());
    }
    #[test]
    fn sums_are_read() {
        let (a, b) = ("a1".repeat(32), "B2".repeat(32));
        let s = format!("\u{feff}{a}  one.exe\r\n{b} *two.exe\r\nshort  three.exe\n\n{a}  my one.exe.old\n");
        assert_eq!(sum_for(&s, "one.exe"), Some(a));
        assert_eq!(sum_for(&s, "two.exe"), Some(b.to_lowercase()));
        for n in ["three.exe", "four.exe", "exe", ""] { assert_eq!(sum_for(&s, n), None, "{n}") }
    }
    #[test]
    fn sha256_is_right() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256(b"").unwrap(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }
    #[test]
    fn only_our_own_downloads() {
        assert!(ours("https://github.com/MTEIJ/behind-the-ridge/releases/download/v1.7.0/behind-the-ridge-x64.exe"));
        for u in [
            "http://github.com/MTEIJ/behind-the-ridge/releases/download/v1/a.exe", "https://github.com.evil.com/MTEIJ/behind-the-ridge/releases/download/v1/a.exe",
            "https://github.com/other/behind-the-ridge/releases/download/v1/a.exe", "https://evil.com/?https://github.com/MTEIJ/behind-the-ridge/releases/download/v1/a.exe",
            "https://github.com/MTEIJ/behind-the-ridge/releases/download/../../../../other/a.exe", "https://github.com/MTEIJ/behind-the-ridge/releases/download/../a.exe",
            "https://github.com/MTEIJ/behind-the-ridge/releases/download/%2e%2e/a.exe", "https://github.com/MTEIJ/behind-the-ridge/releases/download/v1/a.exe?x",
            "https://github.com/MTEIJ/behind-the-ridge/releases/download/v1/", "https://github.com/MTEIJ/behind-the-ridge/releases/download/a.exe", "",
        ] { assert!(!ours(u), "{u}") }
    }
    #[test]
    fn tidy_only_takes_leftovers() {
        let exe = "ridge.exe";
        for f in ["ridge.exe.old", "ridge.exe.2.old", "ridge.exe.new"] { assert!(leftover(exe, f), "{f}") }
        for f in ["ridge.exe", "ridge.old", "ridge.new", "other.exe.old", "my ridge.exe.old", "ridge.exe.2.new", "ridge.exe.old.txt", "ridge.exe.newer", "settings.new", ""] { assert!(!leftover(exe, f), "{f}") }
        assert!(!leftover("", "anything.old"));
    }
    #[test]
    fn swapping_keeps_a_working_program() {
        let dir = std::env::temp_dir().join(format!("ridge-update-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("ridge.exe");
        let is = |end: &str, text: &str| assert_eq!(fs::read_to_string(beside(&exe, end)).unwrap(), text, "{end}");
        fs::write(&exe, "one").unwrap();
        // No new file: the old one comes back.
        assert!(swap(&exe).is_err());
        is("", "one");
        assert!(!beside(&exe, ".old").exists());
        write(&beside(&exe, ".new"), b"two").unwrap();
        swap(&exe).unwrap();
        is("", "two");
        is(".old", "one");
        // The .old file is in use.
        let busy = fs::OpenOptions::new().read(true).share_mode(1).open(beside(&exe, ".old")).unwrap();
        write(&beside(&exe, ".new"), b"three").unwrap();
        swap(&exe).unwrap();
        is("", "three");
        is(".old", "one");
        is(".2.old", "two");
        drop(busy);
        assert!(!beside(&exe, ".new").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
