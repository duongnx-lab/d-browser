//! Tải video / âm thanh của trang đang mở bằng yt-dlp.
use super::{hide_console, tools, Bus, CoreEv};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default, Serialize)]
pub struct Info {
    pub title: String,
    pub uploader: String,
    pub duration: u64,
    pub live: bool,
    pub heights: Vec<u32>,
    pub audio: bool,
    /// Dung lượng ước tính (byte) theo từng độ phân giải, 0 nếu không rõ.
    pub sizes: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    Part { done: u64, total: u64, speed: u64 },
    /// Đang ghép hình và tiếng, chuyển định dạng...
    Post,
    Name(String),
    Done(String),
    Failed(String),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Want {
    /// "video" | "mp3" | "m4a"
    pub kind: String,
    /// 0 = cao nhất
    pub height: u32,
    pub subs: bool,
}

pub struct Tools {
    pub ytdlp: PathBuf,
    pub ffmpeg: Option<PathBuf>,
    pub deno: Option<PathBuf>,
    pub aria2: Option<PathBuf>,
}

pub fn locate() -> Option<Tools> {
    Some(Tools { ytdlp: tools::find("yt-dlp")?, ffmpeg: tools::find("ffmpeg"), deno: tools::find("deno"), aria2: tools::find("aria2") })
}

/// File cookie tạm chuẩn Netscape, tự xoá khi dùng xong.
pub struct CookieFile(PathBuf);
impl CookieFile {
    pub fn new(netscape: &str) -> Option<Self> {
        if netscape.is_empty() {
            return None;
        }
        let mut r = [0u8; 12];
        getrandom::fill(&mut r).ok()?;
        let name: String = r.iter().map(|b| format!("{b:02x}")).collect();
        let p = std::env::temp_dir().join(format!("db-{name}.txt"));
        std::fs::write(&p, format!("# Netscape HTTP Cookie File\n{netscape}")).ok()?;
        Some(CookieFile(p))
    }
}
impl Drop for CookieFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Tham số chung. Bỏ qua mọi file cấu hình/plugin bên ngoài để không bị cài lệnh lạ (--exec).
fn base(t: &Tools, cookies: Option<&CookieFile>, private: bool) -> Command {
    let mut c = Command::new(&t.ytdlp);
    c.args(["--ignore-config", "--no-plugin-dirs", "--no-playlist", "--no-colors", "--encoding", "utf-8", "--socket-timeout", "20"]);
    if private {
        c.arg("--no-cache-dir");
    }
    if let Some(f) = &t.ffmpeg {
        c.arg("--ffmpeg-location").arg(f);
    }
    if let Some(d) = &t.deno {
        c.arg("--js-runtimes").arg(format!("deno:{}", d.display()));
    }
    if let Some(p) = super::net::proxy() {
        c.args(["--proxy", p]);
    }
    if let Some(k) = cookies {
        c.arg("--cookies").arg(&k.0);
    }
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

pub fn parse_info(v: &Value) -> Info {
    let mut m: std::collections::BTreeMap<u32, u64> = Default::default();
    let mut audio = false;
    let mut best_audio = 0;
    let size = |f: &Value| f["filesize"].as_f64().or(f["filesize_approx"].as_f64()).unwrap_or(0.0) as u64;
    let empty = vec![];
    let fs = v["formats"].as_array().unwrap_or(&empty);
    for f in fs {
        let has = |k: &str| f[k].as_str().is_some_and(|s| s != "none");
        if has("acodec") {
            audio = true;
            if !has("vcodec") {
                best_audio = best_audio.max(size(f));
            }
        }
        if f["vcodec"].as_str() != Some("none") {
            if let Some(h) = f["height"].as_u64().filter(|h| *h >= 144) {
                let e = m.entry(h as u32).or_default();
                *e = (*e).max(size(f));
            }
        }
    }
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Info {
        title: s("title"),
        uploader: s("uploader"),
        duration: v["duration"].as_f64().unwrap_or(0.0) as u64,
        live: v["is_live"].as_bool().unwrap_or(false),
        audio: audio || fs.iter().all(|f| f["acodec"].is_null()),
        heights: m.keys().rev().copied().collect(),
        sizes: m.values().rev().map(|x| if *x > 0 { x + best_audio } else { 0 }).collect(),
    }
}

fn last_error(stderr: &str) -> String {
    let l = stderr.lines().rev().find_map(|l| l.strip_prefix("ERROR:")).unwrap_or("yt-dlp không xử lý được trang này").trim();
    let low = l.to_lowercase();
    if low.contains("unsupported url") {
        return "Không tìm thấy video nào mà yt-dlp hỗ trợ trên trang này".into();
    }
    if low.contains("drm") {
        return "Video này được bảo vệ bản quyền (DRM) nên không tải được".into();
    }
    if low.contains("sign in") || low.contains("log in") || low.contains("login") || low.contains("cookies") {
        return format!("Trang yêu cầu đăng nhập. Hãy đăng nhập rồi bật \"Dùng đăng nhập của tab này\". ({})", l.chars().take(140).collect::<String>());
    }
    l.chars().take(300).collect()
}

pub fn info(t: Tools, url: String, cookies: String, private: bool, bus: Bus) {
    std::thread::spawn(move || {
        let ck = CookieFile::new(&cookies);
        let result = (|| {
            let mut c = base(&t, ck.as_ref(), private);
            c.args(["-J", "--"]).arg(&url);
            let o = hide_console(&mut c).output().map_err(|e| e.to_string())?;
            if !o.status.success() {
                return Err(last_error(&String::from_utf8_lossy(&o.stderr)));
            }
            let v: Value = serde_json::from_slice(&o.stdout).map_err(|_| "yt-dlp trả về dữ liệu lạ")?;
            let v = v["entries"].get(0).cloned().unwrap_or(v);
            let i = parse_info(&v);
            if i.title.is_empty() && i.heights.is_empty() {
                return Err("Không tìm thấy video trên trang này".into());
            }
            Ok(i)
        })();
        drop(ck);
        bus.send(CoreEv::VideoInfo { url, result });
    });
}

/// YouTube bóp hoặc chặn các kết nối song song từ aria2, nên để yt-dlp tự tải theo khối.
fn use_aria2(url: &str) -> bool {
    let h = super::urls::host(url);
    !["youtube.com", "youtu.be", "youtube-nocookie.com"].iter().any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

pub fn download_args(t: &Tools, w: &Want, url: &str, dir: &Path) -> Vec<String> {
    let mut a: Vec<String> = [
        "--newline", "--progress", "--no-simulate", "--windows-filenames", "--no-mtime", "-N", "8",
        "--progress-template", "download:[DB]%(progress.downloaded_bytes)s|%(progress.total_bytes,progress.total_bytes_estimate)s|%(progress.speed)s",
        "--progress-template", "postprocess:[DBPOST]",
        "--print", "before_dl:[DBNAME]%(title)s", "--print", "after_move:[DBFILE]%(filepath)s",
        "-o", "%(title).150B [%(id).40B].%(ext)s",
    ]
    .map(String::from)
    .to_vec();
    a.extend(["-P".into(), dir.to_string_lossy().into_owned()]);
    let has_ff = t.ffmpeg.is_some();
    match w.kind.as_str() {
        "mp3" | "m4a" if has_ff => a.extend(["-f", "ba/b", "-x", "--audio-quality", "0", "--audio-format", if w.kind == "mp3" { "mp3" } else { "m4a" }].map(String::from)),
        "mp3" | "m4a" => a.extend(["-f", "ba[ext=m4a]/ba/b"].map(String::from)),
        _ => {
            let res = if w.height > 0 { format!("res:{},", w.height) } else { "res,".into() };
            // không có FFmpeg thì không ghép được hình + tiếng: lấy bản gộp sẵn
            a.extend(["-f".into(), if has_ff { "bv*+ba/b" } else { "b" }.into(), "-S".into(), format!("{res}vcodec:h264,acodec:aac")]);
            if has_ff {
                a.extend(["--merge-output-format", "mp4/mkv"].map(String::from));
            }
            if w.subs && has_ff {
                a.extend(["--embed-subs", "--sub-langs", "vi,en"].map(String::from));
            }
        }
    }
    if let (Some(p), true) = (&t.aria2, use_aria2(url) && super::net::aria2_ok()) {
        a.extend(["--downloader".into(), format!("http:{}", p.display())]);
        a.extend(["--downloader-args".into(), "aria2c:-x16 -s16 -k1M --file-allocation=none --check-certificate=true".into()]);
    }
    a.extend(["--".into(), url.into()]);
    a
}

pub fn parse_line(l: &str) -> Option<Progress> {
    if let Some(p) = l.strip_prefix("[DB]") {
        let mut n = p.split('|').map(|x| x.trim().parse::<f64>().unwrap_or(0.0) as u64);
        return Some(Progress::Part { done: n.next()?, total: n.next()?, speed: n.next().unwrap_or(0) });
    }
    if l.starts_with("[DBPOST]") {
        return Some(Progress::Post);
    }
    if let Some(n) = l.strip_prefix("[DBNAME]") {
        return Some(Progress::Name(n.trim().into()));
    }
    l.strip_prefix("[DBFILE]").map(|p| Progress::Done(p.trim().into()))
}

/// Tay nắm để huỷ một lượt tải (giết cả cây tiến trình con).
#[derive(Clone, Default)]
pub struct Handle(Arc<Mutex<Inner>>);
#[derive(Default)]
struct Inner {
    pid: u32,
    cancelled: bool,
    finished: bool,
}

impl Handle {
    pub fn cancel(&self) {
        let mut g = self.0.lock().unwrap();
        g.cancelled = true;
        if g.pid != 0 && !g.finished {
            kill_tree(g.pid);
        }
    }
}

fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let _ = hide_console(Command::new(format!("{sys}\\System32\\taskkill.exe")).args(["/F", "/T", "/PID", &pid.to_string()])).output();
    }
    #[cfg(not(windows))]
    let _ = Command::new("kill").arg(pid.to_string()).output();
}

#[allow(clippy::too_many_arguments)]
pub fn download(t: Tools, w: Want, url: String, cookies: String, dir: PathBuf, key: u32, private: bool, bus: Bus) -> Handle {
    let h = Handle::default();
    let h2 = h.clone();
    std::thread::spawn(move || {
        let ck = CookieFile::new(&cookies);
        let send = |ev| bus.send(CoreEv::Video { key, ev });
        let mut c = base(&t, ck.as_ref(), private);
        c.args(download_args(&t, &w, &url, &dir));
        let mut child: Child = {
            let mut g = h2.0.lock().unwrap();
            if g.cancelled {
                return;
            }
            match hide_console(&mut c).spawn() {
                Ok(ch) => {
                    g.pid = ch.id();
                    ch
                }
                Err(e) => return send(Progress::Failed(e.to_string())),
            }
        };
        let mut err = child.stderr.take().unwrap();
        let errs = std::thread::spawn(move || {
            let mut b = vec![];
            let _ = err.read_to_end(&mut b);
            String::from_utf8_lossy(&b).into_owned()
        });
        let mut file = None;
        let mut last = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let mut rd = BufReader::new(child.stdout.take().unwrap());
        let mut line = vec![];
        while rd.read_until(b'\n', &mut line).unwrap_or(0) > 0 {
            match parse_line(&String::from_utf8_lossy(&line)) {
                Some(Progress::Done(p)) => file = Some(p),
                Some(p @ Progress::Part { .. }) => {
                    if last.elapsed().as_millis() > 300 {
                        last = std::time::Instant::now();
                        send(p);
                    }
                }
                Some(p) => send(p),
                None => {}
            }
            line.clear();
        }
        let ok = child.wait().is_ok_and(|s| s.success());
        let cancelled = {
            let mut g = h2.0.lock().unwrap();
            g.finished = true;
            g.cancelled
        };
        drop(ck);
        if cancelled {
            return;
        }
        let errs = errs.join().unwrap_or_default();
        match file {
            Some(f) if ok => send(Progress::Done(f)),
            _ => send(Progress::Failed(last_error(&errs))),
        }
    });
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines() {
        assert_eq!(parse_line("[DB]1024|2048.0|NA\n"), Some(Progress::Part { done: 1024, total: 2048, speed: 0 }));
        assert_eq!(parse_line("[DB]10|NA|5.5"), Some(Progress::Part { done: 10, total: 0, speed: 5 }));
        assert_eq!(parse_line("[DBFILE]D:\\Tải\\a.mp4\r\n"), Some(Progress::Done("D:\\Tải\\a.mp4".into())));
        assert_eq!(parse_line("[youtube] x"), None);
        assert!(!use_aria2("https://www.youtube.com/watch?v=1") && !use_aria2("https://youtu.be/1") && use_aria2("https://notyoutube.com/1"));
        assert!(last_error("x\nERROR: Unsupported URL: http").contains("Không tìm thấy"));
    }

    #[test]
    fn info_json() {
        let v = serde_json::json!({"title":"T","duration":61.5,"formats":[
            {"vcodec":"none","acodec":"mp4a","filesize":100},
            {"vcodec":"avc1","acodec":"none","height":1080,"filesize":1000},
            {"vcodec":"vp9","acodec":"none","height":1080,"filesize":900},
            {"vcodec":"none","acodec":"none","height":90},
            {"vcodec":"avc1","acodec":"none","height":720}]});
        let i = parse_info(&v);
        assert_eq!((i.heights, i.sizes, i.audio, i.duration), (vec![1080, 720], vec![1100, 0], true, 61));
    }

    /// Chạy yt-dlp thật với một máy chủ web cục bộ (cần: pip install yt-dlp, ffmpeg, aria2c).
    #[test]
    #[ignore]
    fn real_ytdlp() {
        let tools = || Tools {
            ytdlp: PathBuf::from(std::env::var("YTDLP").unwrap()),
            ffmpeg: Some("/usr/bin/ffmpeg".into()),
            deno: None,
            aria2: std::env::var("ARIA").ok().map(PathBuf::from),
        };
        let url = std::env::var("URL").unwrap();
        let dir = std::env::temp_dir().join(format!("yt{}", std::process::id()));
        let (bus, rx) = Bus::new(|| {});
        info(tools(), url.clone(), "127.0.0.1\tFALSE\t/\tFALSE\t0\tsid\tabc\n".into(), true, bus.clone());
        match rx.recv().unwrap() {
            CoreEv::VideoInfo { result, .. } => eprintln!("{:?}", result.unwrap()),
            _ => panic!(),
        }
        for (k, kind) in ["video", "mp3"].iter().enumerate() {
            download(tools(), Want { kind: kind.to_string(), ..Default::default() }, url.clone(), String::new(), dir.clone(), k as u32, false, bus.clone());
            loop {
                if let CoreEv::Video { ev, .. } = rx.recv().unwrap() {
                    eprintln!("{ev:?}");
                    match ev {
                        Progress::Done(f) => {
                            assert!(std::fs::metadata(&f).unwrap().len() > 1000, "{f}");
                            break;
                        }
                        Progress::Failed(e) => panic!("{e}"),
                        _ => {}
                    }
                }
            }
        }
        info(tools(), "http://127.0.0.1:1/x".into(), String::new(), true, bus);
        assert!(matches!(rx.recv().unwrap(), CoreEv::VideoInfo { result: Err(_), .. }));
        assert!(!std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with("db-")));
        let _ = std::fs::remove_dir_all(dir);
    }
}
