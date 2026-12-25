//! Cài đặt công cụ mã nguồn mở đi kèm: aria2, yt-dlp, FFmpeg, Deno.
//! Chỉ tải từ trang phát hành chính thức trên GitHub qua HTTPS và luôn đối chiếu SHA-256.
use super::{config, net, Bus, CoreEv};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

pub struct Tool {
    pub name: &'static str,
    pub url: &'static str,
    /// Mã SHA-256 cố định, hoặc địa chỉ file mã băm do chính dự án công bố.
    pub sum: Sum,
    /// File cần lấy ra khỏi zip; rỗng nghĩa là tải về dùng luôn.
    pub files: &'static [&'static str],
    pub exe: &'static str,
}
pub enum Sum {
    Pinned(&'static str),
    Url(&'static str),
}

macro_rules! rel {
    ($r:literal, $f:literal) => {
        concat!("https://github.com/", $r, "/releases/latest/download/", $f)
    };
}

pub const TOOLS: [Tool; 4] = [
    Tool {
        name: "aria2",
        url: "https://github.com/aria2/aria2/releases/download/release-1.37.0/aria2-1.37.0-win-64bit-build1.zip",
        sum: Sum::Pinned("67d015301eef0b612191212d564c5bb0a14b5b9c4796b76454276a4d28d9b288"),
        files: &["aria2c.exe"],
        exe: "aria2c.exe",
    },
    Tool {
        name: "yt-dlp",
        url: rel!("yt-dlp/yt-dlp", "yt-dlp.exe"),
        sum: Sum::Url(rel!("yt-dlp/yt-dlp", "SHA2-256SUMS")),
        files: &[],
        exe: "yt-dlp.exe",
    },
    Tool {
        name: "ffmpeg",
        url: rel!("yt-dlp/FFmpeg-Builds", "ffmpeg-master-latest-win64-gpl.zip"),
        sum: Sum::Url(rel!("yt-dlp/FFmpeg-Builds", "checksums.sha256")),
        files: &["ffmpeg.exe", "ffprobe.exe"],
        exe: "ffmpeg.exe",
    },
    Tool {
        name: "deno",
        url: rel!("denoland/deno", "deno-x86_64-pc-windows-msvc.zip"),
        sum: Sum::Url(rel!("denoland/deno", "deno-x86_64-pc-windows-msvc.zip.sha256sum")),
        files: &["deno.exe"],
        exe: "deno.exe",
    },
];

pub fn dir() -> PathBuf {
    config::base().join("D-Browser").join("tools")
}

/// Ưu tiên bản trong hồ sơ người dùng (được cập nhật), sau đó tới thư mục `tools` cạnh file exe.
pub fn find(name: &str) -> Option<PathBuf> {
    let t = TOOLS.iter().find(|t| t.name == name)?;
    let p = dir().join(t.exe);
    if p.is_file() {
        return Some(p);
    }
    let p = std::env::current_exe().ok()?.parent()?.join("tools").join(t.exe);
    p.is_file().then_some(p)
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Đọc được cả định dạng `mã  tên-file` lẫn kiểu PowerShell `Hash : MÃ`.
pub fn find_sum(text: &str, file: &str) -> Option<String> {
    let hex = |l: &str| l.split_whitespace().map(|w| w.trim_start_matches('*')).find(|w| is_hex64(w)).map(str::to_lowercase);
    let named = text.lines().find(|l| l.split_whitespace().any(|w| w.trim_start_matches('*') == file)).and_then(hex);
    if named.is_some() {
        return named;
    }
    // chỉ chấp nhận mã không kèm tên khi cả file chỉ có đúng một mã
    let all: Vec<_> = text.lines().filter_map(hex).collect();
    (all.len() == 1).then(|| all[0].clone())
}

pub fn sha256(r: &mut impl Read) -> std::io::Result<String> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 << 10];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Bản đang cài, ghi trong tools/versions.json để biết khi nào có bản mới.
#[derive(Serialize, Deserialize, Default, Clone)]
struct Installed {
    sha: String,
    tag: String,
    time: u64,
}
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn record(dir: &Path) -> HashMap<String, Installed> {
    config::load(&dir.join("versions.json"))
}

pub fn version(name: &str) -> String {
    record(&dir()).remove(name).map(|i| i.tag).filter(|t| !t.is_empty()).unwrap_or_else(|| {
        // bản aria2 đi kèm được ghim cố định nên biết trước phiên bản
        TOOLS.iter().filter(|t| t.name == name && matches!(t.sum, Sum::Pinned(_))).map(|t| latest_tag(t.url)).next().unwrap_or_default()
    })
}

/// Những công cụ cần giữ cho mới. Bộ công cụ video chỉ được đụng tới khi người dùng đã từng cài yt-dlp;
/// khi đó phần nào thiếu cũng được bù vào.
pub fn wanted() -> Vec<&'static str> {
    let video = find("yt-dlp").is_some();
    TOOLS.iter().map(|t| t.name).filter(|n| *n == "aria2" || video).collect()
}

fn file_age_days(p: &Path) -> u64 {
    p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|d| d.as_secs() / 86_400).unwrap_or(0)
}

pub fn outdated(a: &ureq::Agent, name: &str) -> Result<bool, String> {
    let t = TOOLS.iter().find(|t| t.name == name).ok_or("?")?;
    let Some(exe) = find(name) else { return Ok(true) };
    let rec = record(&dir()).remove(name);
    let Sum::Url(u) = t.sum else { return Ok(false) }; // aria2: ghim đúng một bản, chỉ bù khi thiếu
    if name == "ffmpeg" {
        // FFmpeg được build lại mỗi ngày và nặng hơn 200 MB, 30 ngày cập nhật một lần là đủ
        return Ok(file_age_days(&exe) >= 30);
    }
    let latest = find_sum(&net::get_text(a, u)?, t.url.rsplit('/').next().unwrap()).ok_or("không đọc được mã SHA-256 công bố")?;
    let have = match rec {
        Some(r) => r.sha,
        // cài từ bản D-Browser cũ chưa ghi sổ: yt-dlp là file đơn nên tự tính được
        None if t.files.is_empty() => std::fs::File::open(&exe).and_then(|mut f| sha256(&mut f)).map_err(|e| e.to_string())?,
        None => String::new(),
    };
    if have == latest && version(name).is_empty() {
        let mut r = record(&dir());
        r.insert(name.into(), Installed { sha: have, tag: latest_tag(t.url), time: super::shield::now() });
        let _ = config::save(&dir().join("versions.json"), &r);
        return Ok(false);
    }
    Ok(have != latest)
}

pub fn install_named(name: &str, on: impl FnMut(u32)) -> Result<(), String> {
    let t = TOOLS.iter().find(|t| t.name == name).ok_or("không có công cụ này")?;
    install_to(t, &dir(), on)
}

/// Tên bản phát hành mới nhất, đọc từ chuyển hướng .../latest/download/x -> .../download/<bản>/x
/// của GitHub (không tốn hạn mức API).
pub fn latest_tag(url: &str) -> String {
    let to = if url.contains("/releases/latest/") { net::redirect_target(url) } else { Some(url.to_string()) };
    to.as_deref()
        .and_then(|l| l.split_once("/releases/download/"))
        .and_then(|(_, r)| r.split('/').next())
        .map(|t| t.trim_start_matches("release-").trim_start_matches('v').to_string())
        .filter(|t| t.len() < 30 && t != "latest")
        .unwrap_or_default()
}

pub fn install_to(t: &Tool, dir: &Path, mut on: impl FnMut(u32)) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(dir).map_err(e)?;
    let a = net::https_agent();
    let want = match t.sum {
        Sum::Pinned(s) => s.to_string(),
        Sum::Url(u) => find_sum(&net::get_text(&a, u)?, t.url.rsplit('/').next().unwrap()).ok_or("không tìm thấy mã SHA-256 công bố")?,
    };
    let _one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tag = latest_tag(t.url);
    let part = dir.join(format!("{}-{}.part", t.name, std::process::id()));
    let res: Result<(), String> = (|| {
        let mut f = std::fs::File::options().read(true).write(true).create(true).truncate(true).open(&part).map_err(e)?;
        net::download(&a, t.url, &mut f, &mut on)?;
        f.flush().map_err(e)?;
        f.rewind().map_err(e)?;
        if sha256(&mut f).map_err(e)? != want {
            return Err("SAI mã SHA-256, đã huỷ file vừa tải".to_string());
        }
        if t.files.is_empty() {
            drop(f);
            return put(&part, &dir.join(t.exe));
        }
        f.rewind().map_err(e)?;
        let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
        for file in t.files {
            let i = (0..z.len())
                .find(|i| z.by_index(*i).is_ok_and(|x| x.name().rsplit('/').next() == Some(file)))
                .ok_or(format!("gói tải về thiếu {file}"))?;
            // tên file đích là hằng số trong mã nguồn, không lấy đường dẫn từ zip
            let tmp = dir.join(format!("{file}.new"));
            let mut out = std::fs::File::create(&tmp).map_err(e)?;
            std::io::copy(&mut z.by_index(i).map_err(|e| e.to_string())?, &mut out).map_err(e)?;
            drop(out);
            put(&tmp, &dir.join(file))?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&part);
    if res.is_ok() {
        let mut r = record(dir);
        r.insert(t.name.into(), Installed { sha: want, tag, time: super::shield::now() });
        let _ = config::save(&dir.join("versions.json"), &r);
    }
    res
}

/// Thay file cũ; nếu file cũ đang chạy thì Windows vẫn cho đổi tên nó đi.
fn put(from: &Path, to: &Path) -> Result<(), String> {
    let old = to.with_extension("old");
    let _ = std::fs::remove_file(&old);
    if to.exists() {
        std::fs::rename(to, &old).map_err(|e| e.to_string())?;
    }
    std::fs::rename(from, to).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&old);
    Ok(())
}

pub fn install(names: Vec<String>, bus: Bus) {
    std::thread::spawn(move || {
        for n in names {
            let Some(t) = TOOLS.iter().find(|t| t.name == n) else { continue };
            let b = bus.clone();
            bus.send(CoreEv::Tool { name: n.clone(), pct: 0, done: false, error: None, quiet: false });
            let r = install_to(t, &dir(), |pct| b.send(CoreEv::Tool { name: t.name.into(), pct, done: false, error: None, quiet: false }));
            bus.send(CoreEv::Tool { name: n, pct: 100, done: true, error: r.err(), quiet: false });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        assert_eq!(find_sum(&format!("{a}  yt-dlp\n{b}  yt-dlp.exe\n"), "yt-dlp.exe").unwrap(), "b".repeat(64));
        assert_eq!(find_sum(&format!("\r\nAlgorithm : SHA256\r\nHash      : {b}\r\nPath : C:\\x\\d.zip"), "d.zip").unwrap(), "b".repeat(64));
        assert!(find_sum(&format!("{a}  x\n{b}  y\n"), "z").is_none());
    }
    /// Tải thật cả 4 công cụ và kiểm mã băm:  cargo test install_all -- --ignored
    #[test]
    #[ignore]
    fn install_all() {
        let d = std::env::temp_dir().join("dbtools");
        for t in &TOOLS {
            install_to(t, &d, |_| {}).unwrap_or_else(|e| panic!("{}: {e}", t.name));
            for f in t.files.iter().chain([&t.exe]) {
                let b = std::fs::read(d.join(f)).unwrap();
                assert_eq!(&b[..2], b"MZ");
                eprintln!("{f} {} MB", b.len() >> 20);
            }
        }
        assert!(!std::fs::read_dir(&d).unwrap().flatten().any(|f| f.file_name().to_string_lossy().ends_with(".part")));
        let r = record(&d);
        eprintln!("{:?}", r.iter().map(|(k, v)| (k, &v.tag, &v.sha[..8])).collect::<Vec<_>>());
        assert_eq!(r.len(), 4);
    }
}
