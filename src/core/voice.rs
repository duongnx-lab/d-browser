//! Tìm kiếm bằng giọng nói: bộ nhận tiếng Việt chạy ngay trên máy, tải về một lần khi người dùng đồng ý.
//! Việc nghe và nhận chữ nằm trong một tiến trình riêng (`D-Browser.exe --nghe`), trả kết quả từng dòng
//! qua stdout. Tiến trình đó kết thúc ngay khi nghe xong, không có âm thanh nào được ghi ra đĩa hay gửi đi.
use super::{net, tools};
use std::ffi::{c_char, c_void, CStr, CString};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const RATE: usize = 16_000;

/// sherpa-onnx 2.0.4 (Apache-2.0) do chính dự án k2-fsa phát hành trên PyPI; gói .whl là một file zip.
const ENGINE: (&str, &str) = (
    "https://files.pythonhosted.org/packages/17/1c/c257f40d17c228c627961f7d65fbb2aa4397c7393cb6779b99eeb32f9947/sherpa_onnx_core-2.0.4-py3-none-win_amd64.whl",
    "c4ae7a06bedc35b52f1278c2dbddd5d33758ae0573a11357bcf87577c8502574",
);
/// Mô hình tiếng Việt Zipformer 68M (zzasdf/viet_iter3_pseudo_label, Apache-2.0), bản int8 của k2-fsa.
const MODEL: (&str, &str) = (
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-zipformer-vi-int8-2025-04-20.tar.bz2",
    "48d0fdc9b3515eb9b00c4dfec2883207ee5ebe5c95b1959e7afce87fc3391938",
);
const ORT: &str = "onnxruntime.dll";
const API: &str = "sherpa-onnx-c-api.dll";
/// (tên trong gói, tên lưu lại, đúng số byte)
const ENGINE_FILES: [(&str, &str, u64); 2] = [(ORT, ORT, 17_799_168), (API, API, 5_864_960)];
const MODEL_FILES: [(&str, &str, u64); 4] = [
    ("encoder-epoch-12-avg-8.int8.onnx", "encoder.onnx", 70_876_129),
    ("decoder-epoch-12-avg-8.onnx", "decoder.onnx", 5_165_084),
    ("joiner-epoch-12-avg-8.int8.onnx", "joiner.onnx", 1_033_417),
    ("tokens.txt", "tokens.txt", 25_847),
];

pub fn dir() -> PathBuf {
    tools::dir().join("giong-noi")
}

fn has(d: &Path, files: &[(&str, &str, u64)]) -> bool {
    files.iter().all(|f| d.join(f.1).metadata().is_ok_and(|m| m.len() == f.2))
}
pub fn ready(d: &Path) -> bool {
    has(d, &ENGINE_FILES) && has(d, &MODEL_FILES)
}

/// Tải những phần còn thiếu. `on` nhận phần trăm chung của cả hai gói.
pub fn install(d: &Path, on: impl FnMut(u32)) -> Result<(), String> {
    let r = get(d, on);
    sweep(d);
    r
}

/// Dọn file tải dở.
fn sweep(d: &Path) {
    for p in std::fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "part")) {
        let _ = std::fs::remove_file(p);
    }
}

fn get(d: &Path, mut on: impl FnMut(u32)) -> Result<(), String> {
    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    let (e, m) = (!has(d, &ENGINE_FILES), !has(d, &MODEL_FILES));
    // hai gói nặng khoảng 18 và 60 MB
    let split = if e && m { 23 } else if e { 100 } else { 0 };
    if e {
        let f = fetch(d, ENGINE, |p| on(p * split / 100))?;
        let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
        for (name, to, size) in ENGINE_FILES {
            let i = (0..z.len()).find(|i| z.by_index(*i).is_ok_and(|x| x.name().ends_with(&format!("sherpa_onnx/lib/{name}")))).ok_or("gói tải về thiếu file")?;
            place(d, to, size, &mut z.by_index(i).map_err(|e| e.to_string())?)?;
        }
    }
    if m {
        let f = fetch(d, MODEL, |p| on(split + p * (100 - split) / 100))?;
        untar(bzip2::read::BzDecoder::new(std::io::BufReader::new(f)), |name, r| match MODEL_FILES.iter().find(|f| f.0 == name) {
            Some((_, to, size)) => place(d, to, *size, r),
            None => Ok(()),
        })?;
    }
    ready(d).then_some(()).ok_or_else(|| "gói tải về thiếu file".into())
}

fn fetch(d: &Path, (url, want): (&str, &str), mut on: impl FnMut(u32)) -> Result<std::fs::File, String> {
    let e = |e: std::io::Error| e.to_string();
    let part = d.join(format!("tai-{}.part", std::process::id()));
    let mut f = std::fs::File::options().read(true).write(true).create(true).truncate(true).open(&part).map_err(e)?;
    net::download(&net::https_agent(), url, &mut f, &mut on)?;
    f.flush().map_err(e)?;
    f.rewind().map_err(e)?;
    if tools::sha256(&mut f).map_err(e)? != want {
        drop(f);
        let _ = std::fs::remove_file(&part);
        return Err("SAI mã SHA-256, đã huỷ file vừa tải".into());
    }
    f.rewind().map_err(e)?;
    Ok(f)
}

/// Ghi ra tên đích cố định, đúng số byte mới được tính là xong.
fn place(d: &Path, to: &str, size: u64, r: &mut dyn Read) -> Result<(), String> {
    let tmp = d.join(format!("{to}.part"));
    let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let n = std::io::copy(&mut r.take(size + 1), &mut out).map_err(|e| e.to_string())?;
    drop(out);
    if n != size {
        return Err("gói tải về bị hỏng".into());
    }
    std::fs::rename(&tmp, d.join(to)).map_err(|e| e.to_string())
}

/// Đọc lần lượt các file trong một gói tar. Chỉ đưa ra tên file, không dùng đường dẫn trong gói.
fn untar(mut r: impl Read, mut each: impl FnMut(&str, &mut dyn Read) -> Result<(), String>) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let mut h = [0u8; 512];
    loop {
        r.read_exact(&mut h).map_err(e)?;
        if h.iter().all(|b| *b == 0) {
            return Ok(());
        }
        let text = |b: &[u8]| String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(&[])).trim().to_string();
        let size = u64::from_str_radix(&text(&h[124..136]), 8).map_err(|_| "gói tải về bị hỏng")?;
        let name = text(&h[..100]);
        let mut body = (&mut r).take(size);
        if matches!(h[156], 0 | b'0') {
            each(name.rsplit('/').next().unwrap_or(""), &mut body)?;
        }
        let left = body.limit() + (512 - size % 512) % 512;
        std::io::copy(&mut (&mut r).take(left), &mut std::io::sink()).map_err(e)?;
    }
}

/// Gỡ bộ nhận giọng nói. Chỉ xoá đúng những file đã tải về.
pub fn remove(d: &Path) -> Result<(), String> {
    for f in ENGINE_FILES.iter().chain(&MODEL_FILES) {
        let p = d.join(f.1);
        if p.exists() {
            std::fs::remove_file(p).map_err(|e| e.to_string())?;
        }
    }
    sweep(d);
    let _ = std::fs::remove_dir(d);
    Ok(())
}

// ---------------------------------------------------------------------- bộ nhận chữ

/// Cấu hình của sherpa-onnx 2.0.4 (SherpaOnnxOfflineRecognizerConfig): chỉ đặt tên những ô cần dùng,
/// phần còn lại để 0. Vị trí các ô đã đối chiếu với file c-api.h của đúng bản này.
#[repr(C)]
struct Cfg {
    rate: i32,
    dim: i32,
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
    _a: [usize; 9],
    tokens: *const c_char,
    threads: i32,
    debug: i32,
    provider: *const c_char,
    _b: [usize; 52],
    method: *const c_char,
    paths: i32,
    _c: [usize; 10],
}
const _: () = {
    assert!(size_of::<Cfg>() == 640);
    assert!(std::mem::offset_of!(Cfg, tokens) == 104);
    assert!(std::mem::offset_of!(Cfg, provider) == 120);
    assert!(std::mem::offset_of!(Cfg, method) == 544);
};

type P = *const c_void;
pub struct Engine {
    rec: P,
    stream_new: unsafe extern "C" fn(P) -> P,
    stream_del: unsafe extern "C" fn(P),
    feed: unsafe extern "C" fn(P, i32, *const f32, i32),
    decode: unsafe extern "C" fn(P, P),
    result: unsafe extern "C" fn(P) -> *const *const c_char,
    result_del: unsafe extern "C" fn(*const *const c_char),
    rec_del: unsafe extern "C" fn(P),
    _lib: Vec<libloading::Library>,
}

fn open(p: &Path) -> Result<libloading::Library, String> {
    #[cfg(windows)]
    let l = {
        use libloading::os::windows::{Library, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};
        unsafe { Library::load_with_flags(p, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) }.map(Into::into)
    };
    #[cfg(not(windows))]
    let l = unsafe { libloading::Library::new(p) };
    l.map_err(|e| e.to_string())
}

impl Engine {
    pub fn load(d: &Path) -> Result<Engine, String> {
        // Windows có sẵn một onnxruntime.dll cũ hơn trong System32, nên phải nạp đúng bản đi kèm trước
        Self::with(vec![open(&d.join(ORT))?, open(&d.join(API))?], d)
    }

    fn with(lib: Vec<libloading::Library>, d: &Path) -> Result<Engine, String> {
        let l = lib.last().ok_or("?")?;
        macro_rules! f {
            ($n:literal) => {
                *unsafe { l.get(concat!("SherpaOnnx", $n, "\0").as_bytes()) }.map_err(|e| e.to_string())?
            };
        }
        let version: unsafe extern "C" fn() -> *const c_char = f!("GetVersionStr");
        if unsafe { CStr::from_ptr(version()) }.to_bytes() != b"2.0.4" {
            return Err("sai phiên bản sherpa-onnx".into());
        }
        let path = |n: &str| CString::new(d.join(n).to_string_lossy().as_bytes()).map_err(|e| e.to_string());
        let (e, c, j, t) = (path("encoder.onnx")?, path("decoder.onnx")?, path("joiner.onnx")?, path("tokens.txt")?);
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4) as i32;
        let cfg = Cfg {
            rate: RATE as i32, dim: 80, encoder: e.as_ptr(), decoder: c.as_ptr(), joiner: j.as_ptr(), _a: [0; 9], tokens: t.as_ptr(), threads, debug: 0,
            provider: c"cpu".as_ptr(), _b: [0; 52], method: c"greedy_search".as_ptr(), paths: 4, _c: [0; 10],
        };
        let make: unsafe extern "C" fn(*const Cfg) -> P = f!("CreateOfflineRecognizer");
        let rec = unsafe { make(&cfg) };
        if rec.is_null() {
            return Err("không nạp được mô hình".into());
        }
        Ok(Engine {
            rec,
            stream_new: f!("CreateOfflineStream"),
            stream_del: f!("DestroyOfflineStream"),
            feed: f!("AcceptWaveformOffline"),
            decode: f!("DecodeOfflineStream"),
            result: f!("GetOfflineStreamResult"),
            result_del: f!("DestroyOfflineRecognizerResult"),
            rec_del: f!("DestroyOfflineRecognizer"),
            _lib: lib,
        })
    }

    pub fn text(&self, pcm: &[f32]) -> String {
        if pcm.len() < RATE / 5 {
            return String::new();
        }
        // micro nhỏ tiếng: tăng âm trước khi nhận chữ
        let peak = pcm.iter().fold(0f32, |m, x| m.max(x.abs()));
        let gain = if peak > 0.0 { (0.5 / peak).clamp(1.0, 20.0) } else { 1.0 };
        let pcm: Vec<f32> = pcm.iter().map(|x| x * gain).collect();
        unsafe {
            let s = (self.stream_new)(self.rec);
            if s.is_null() {
                return String::new();
            }
            (self.feed)(s, RATE as i32, pcm.as_ptr(), pcm.len() as i32);
            (self.decode)(self.rec, s);
            let r = (self.result)(s);
            // ô đầu tiên của kết quả là chuỗi chữ
            let t = if r.is_null() || (*r).is_null() { String::new() } else { CStr::from_ptr(*r).to_string_lossy().into_owned() };
            if !r.is_null() {
                (self.result_del)(r);
            }
            (self.stream_del)(s);
            tidy(&t)
        }
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { (self.rec_del)(self.rec) }
    }
}

/// Mô hình trả chữ in hoa: đổi về chữ thường và ghép lại vài tên riêng hay bị tách rời.
pub fn tidy(s: &str) -> String {
    const FIX: [(&str, &str); 10] = [
        ("you tube", "youtube"), ("face book", "facebook"), ("g mail", "gmail"), ("tik tok", "tiktok"), ("za lo", "zalo"),
        ("goo gle", "google"), ("chat gbt", "chatgpt"), ("chat gpt", "chatgpt"), ("auto cad", "autocad"), ("vn express", "vnexpress"),
    ];
    let t = format!(" {} ", s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" "));
    FIX.iter().fold(t, |t, (a, b)| t.replace(&format!(" {a} "), &format!(" {b} "))).trim().to_string()
}

// ---------------------------------------------------------------------- nghe

/// Đo độ to so với tiếng ồn nền. Việc có phải lời nói hay không thì để bộ nhận chữ quyết định,
/// vì tiếng mic vừa bật, tiếng gõ bàn hay quạt cũng to như tiếng nói.
pub struct Ear {
    floor: f32,
    /// Số khung to, và số khung im lặng liên tiếp tính tới lúc này.
    loud: u32,
    quiet: u32,
    frames: u32,
    /// Độ to gần nhất, 0 đến 100, để vẽ nút mic.
    pub level: u32,
}
/// Mỗi khung 50 mili giây.
pub const FRAME: usize = RATE / 20;
const QUIET: u32 = 24;
/// Chưa có chữ nào sau chừng này thì thôi; đang có tiếng ồn thì cho thêm thời gian.
const GIVE_UP: u32 = 8 * 20;
const GIVE_UP_LOUD: u32 = 13 * 20;
const LONGEST: u32 = 25 * 20;

impl Default for Ear {
    fn default() -> Self {
        Ear { floor: 0.02, loud: 0, quiet: 0, frames: 0, level: 0 }
    }
}
impl Ear {
    pub fn push(&mut self, f: &[f32]) {
        let mean = f.iter().sum::<f32>() / f.len().max(1) as f32;
        let rms = (f.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / f.len().max(1) as f32).sqrt();
        self.frames += 1;
        self.quiet += 1;
        // micro vừa bật thường trả vài khung trống trơn: không lấy đó làm nền
        if rms < 0.00002 {
            self.level = 0;
            return;
        }
        // nền hạ xuống ngay, nhưng chỉ dâng lên từ từ để tiếng nói không bị coi là nền
        self.floor = if rms < self.floor { rms.max(0.0002) } else { (self.floor * 1.015).min(rms) };
        self.level = ((20.0 * rms.max(1e-5).log10() + 60.0) * 2.2).clamp(0.0, 100.0) as u32;
        if rms > (self.floor * 2.5).max(0.0012) {
            self.loud += 1;
            self.quiet = 0;
        }
    }
}

/// Tiếng ậm ừ: bộ nhận hay trả về khi chỉ có tiếng động.
fn filler(w: &str) -> bool {
    "ừ ừm ờ ờm à ạ ơ ồ ô hả hử hừ hừm".split(' ').any(|x| x == w)
}
/// Bỏ tiếng ậm ừ ở đầu câu; câu chỉ toàn ậm ừ thì coi như chưa nói gì.
pub fn meant(t: &str) -> String {
    t.split_whitespace().skip_while(|w| filler(w)).collect::<Vec<_>>().join(" ")
}

/// Một lần nghe trọn vẹn. `next` đưa thêm âm thanh (None: hết nguồn), `stop`: người dùng bấm xong,
/// `say` nhận các dòng gửi về trình duyệt.
pub fn listen(d: &Path, next: impl FnMut() -> Option<Vec<f32>>, stop: impl Fn() -> bool, say: impl FnMut(serde_json::Value)) {
    let dir = d.to_path_buf();
    hear(move || Engine::load(&dir), next, stop, say)
}

fn hear(load: impl FnOnce() -> Result<Engine, String> + Send + 'static, mut next: impl FnMut() -> Option<Vec<f32>>, stop: impl Fn() -> bool, mut say: impl FnMut(serde_json::Value)) {
    use serde_json::json;
    let (tx, rx) = std::sync::mpsc::channel();
    // mô hình mất một hai giây để nạp: nghe luôn trong lúc đó, không bắt người dùng chờ
    std::thread::spawn(move || tx.send(load().map(|e| SendBox(Box::new(e)))));
    let (mut ear, mut pcm, mut used) = (Ear::default(), Vec::<f32>::new(), 0);
    let mut eng: Option<Box<Engine>> = None;
    // `from`: phần âm thanh trước đó đã biết chắc là không có lời nói
    let (mut last, mut from, mut any) = (String::new(), 0, false);
    let (mut same, mut due) = (Instant::now(), Instant::now());
    say(json!({"s": "on"}));
    let why = loop {
        let chunk = next();
        let over = chunk.is_none();
        let chunk = chunk.unwrap_or_default();
        any |= chunk.iter().any(|x| *x != 0.0);
        pcm.extend(chunk);
        let fresh = used + FRAME <= pcm.len();
        while used + FRAME <= pcm.len() {
            ear.push(&pcm[used..used + FRAME]);
            used += FRAME;
        }
        if fresh {
            say(json!({"s": "lv", "v": ear.level}));
        }
        if over || stop() || ear.frames >= LONGEST {
            break "";
        }
        if eng.is_none() {
            match rx.try_recv() {
                Ok(Ok(SendBox(e))) => eng = Some(e),
                Ok(Err(e)) => return say(json!({"s": "err", "e": "load", "m": e})),
                Err(_) => {}
            }
        }
        let Some(e) = eng.as_ref().filter(|_| Instant::now() >= due) else { continue };
        let t0 = Instant::now();
        let t = meant(&e.text(&pcm[from..]));
        due = Instant::now() + (t0.elapsed() * 3).max(Duration::from_millis(300));
        let paused = ear.quiet >= QUIET;
        if t.is_empty() {
            if paused {
                // im lặng hoặc chỉ có tiếng động: bỏ đi, giữ lại một giây cuối
                from = from.max(pcm.len().saturating_sub(RATE));
            }
            if ear.frames >= if paused { GIVE_UP } else { GIVE_UP_LOUD } {
                break if ear.loud > 8 { "unclear" } else { "silent" };
            }
        }
        if t != last {
            (last, same) = (t, Instant::now());
            say(json!({"s": "part", "v": last}));
        } else if !last.is_empty() {
            // nói xong: đã im hơn một giây, hoặc phòng ồn mà chữ không đổi nữa
            let still = same.elapsed();
            if paused && still > Duration::from_millis(600) || still > Duration::from_millis(2500) {
                break "";
            }
        }
    };
    if !any {
        return say(json!({"s": "err", "e": "mute"}));
    }
    if !why.is_empty() {
        return say(json!({"s": "err", "e": why}));
    }
    say(json!({"s": "wait"}));
    let e = match eng {
        Some(e) => e,
        None => match rx.recv() {
            Ok(Ok(SendBox(e))) => e,
            Ok(Err(m)) => return say(json!({"s": "err", "e": "load", "m": m})),
            Err(_) => return say(json!({"s": "err", "e": "load", "m": ""})),
        },
    };
    let mut v = pcm.split_off(from);
    v.extend(std::iter::repeat_n(0.0, RATE / 2));
    let t = meant(&e.text(&v));
    say(if t.is_empty() { json!({"s": "err", "e": if ear.loud > 8 { "unclear" } else { "silent" }}) } else { json!({"s": "end", "v": t}) });
}
struct SendBox(Box<Engine>);
// Bộ nhận chỉ được dùng ở một luồng mỗi lúc: luồng nạp giao hẳn lại cho luồng nghe.
unsafe impl Send for SendBox {}

/// Đọc file WAV 16 bit một kênh, 16 kHz (chỉ dùng khi kiểm thử).
#[cfg(any(test, feature = "selftest"))]
pub fn wav(p: &Path) -> Option<Vec<f32>> {
    let b = std::fs::read(p).ok()?;
    let i = b.windows(4).position(|w| w == b"data")? + 8;
    (u32::from_le_bytes(b[24..28].try_into().ok()?) as usize == RATE).then(|| b[i..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, a: f32) -> Vec<f32> {
        (0..n * FRAME).map(|i| a * (i as f32 * 0.17).sin() + 0.0004 * ((i * 7919 % 101) as f32 / 50.0 - 1.0)).collect()
    }

    #[test]
    fn ear() {
        let run = |v: Vec<f32>| {
            let mut e = Ear::default();
            v.chunks_exact(FRAME).for_each(|f| e.push(f));
            (e.loud, e.quiet)
        };
        let (l, q) = run([vec![0.0; 5 * FRAME], tone(20, 0.0), tone(40, 0.1), tone(30, 0.0)].concat());
        assert!((39..=42).contains(&l) && q == 30, "{l} {q}");
        // micro nhỏ tiếng
        let (l, q) = run([tone(20, 0.0), tone(40, 0.004), tone(30, 0.0)].concat());
        assert!(l >= 35 && q == 30, "{l} {q}");
        assert_eq!(run(tone(200, 0.0)).0, 0);
    }

    #[test]
    fn mumble() {
        assert_eq!(meant("ừ"), "");
        assert_eq!(meant("ờ ừm giá thép à"), "giá thép à");
        assert_eq!(meant("ở hải dương"), "ở hải dương");
        assert_eq!(meant(""), "");
    }

    #[test]
    fn words() {
        assert_eq!(tidy("  GIÁ THÉP  HÔM NAY "), "giá thép hôm nay");
        assert_eq!(tidy("MỞ YOU TUBE"), "mở youtube");
        assert_eq!(tidy("TIK TOK"), "tiktok");
        assert_eq!(tidy("ĐỒNG MAIL"), "đồng mail");
    }

    #[test]
    fn tar() {
        let mut t = vec![];
        for (n, b) in [("a/b/mot.txt", &b"xin chao"[..]), ("a/hai", &[7u8; 700][..])] {
            let mut h = [0u8; 512];
            h[..n.len()].copy_from_slice(n.as_bytes());
            h[124..135].copy_from_slice(format!("{:011o}", b.len()).as_bytes());
            h[156] = b'0';
            t.extend(h);
            t.extend(b);
            t.resize(t.len().div_ceil(512) * 512, 0);
        }
        t.extend([0; 1024]);
        let mut got = vec![];
        untar(&t[..], |n, r| {
            // bỏ dở giữa chừng vẫn phải nhảy đúng sang file sau
            let mut b = vec![0; 3];
            r.read_exact(&mut b).unwrap();
            got.push((n.to_string(), b));
            Ok(())
        })
        .unwrap();
        assert_eq!(got, [("mot.txt".to_string(), b"xin".to_vec()), ("hai".into(), vec![7; 3])]);
        assert!(untar(&t[..700], |_, _| Ok(())).is_err());
    }

    /// Tải thật từ mạng:  cargo test voice_install -- --ignored --nocapture
    #[test]
    #[ignore]
    fn voice_install() {
        let d = std::env::temp_dir().join("dbvoice");
        let mut seen = vec![];
        install(&d, |p| seen.push(p)).unwrap();
        assert!(ready(&d) && seen.windows(2).all(|w| w[0] <= w[1]) && seen.last().is_some_and(|p| *p >= 95), "{seen:?}");
        assert!(std::fs::read_dir(&d).unwrap().count() == 6);
    }

    /// Cả quá trình nghe, theo thời gian thật, với các file WAV trong DB_WAV và thư viện Linux
    /// trong DB_LIB (cùng bản 2.0.4).  DB_GAIN chỉnh nhỏ tiếng, DB_LEAD là số giây im trước khi nói.
    #[test]
    #[ignore]
    fn voice_listen() {
        let num = |k: &str, d: f32| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        let (gain, lead) = (num("DB_GAIN", 1.0), num("DB_LEAD", 0.3));
        let mut v: Vec<_> = std::fs::read_dir(std::env::var("DB_WAV").unwrap()).unwrap().flatten().map(|f| f.path()).collect();
        v.sort();
        let jobs: Vec<_> = v
            .into_iter()
            .map(|p| {
                let name = p.file_stem().unwrap().to_string_lossy().into_owned();
                let hiss = |n: usize| (0..n).map(|i| 0.0006 * ((i * 7919 % 101) as f32 / 50.0 - 1.0)).collect::<Vec<f32>>();
                // tiếng "bụp" lúc mic vừa bật
                let pop: Vec<f32> = (0..RATE / 5).map(|i| 0.3 * (i as f32 * 0.05).sin() * (-(i as f32) / 700.0).exp()).collect();
                let pcm: Vec<f32> = wav(&p).unwrap_or_default().iter().map(|x| x * gain).collect();
                let speech = pop.len() + (lead * RATE as f32) as usize + pcm.len();
                let all = [pop, hiss((lead * RATE as f32) as usize), pcm, hiss(RATE * 15)].concat();
                let (t0, mut at) = (Instant::now(), 0);
                let next = move || {
                    std::thread::sleep(Duration::from_millis(15));
                    let to = ((t0.elapsed().as_secs_f64() * RATE as f64) as usize).min(all.len());
                    let r = all[at..to].to_vec();
                    at = to;
                    Some(r)
                };
                let load = || {
                    let lib = PathBuf::from(std::env::var("DB_LIB").unwrap());
                    Engine::with(vec![open(&lib.join("libonnxruntime.so"))?, open(&lib.join("libsherpa-onnx-c-api.so"))?], &std::env::temp_dir().join("dbvoice"))
                };
                let (mut parts, mut end) = (0, String::new());
                hear(load, next, || false, |v| match v["s"].as_str() {
                    Some("part") => parts += 1,
                    Some("end" | "err") => end = v.to_string(),
                    _ => {}
                });
                format!("{name} | {end} | {parts} lần hiện chữ | xong sau khi dứt lời {:.1}s", t0.elapsed().as_secs_f64() - speech as f64 / RATE as f64)
            })
            .collect();
        eprintln!("{}", jobs.join("\n"));
    }
}
