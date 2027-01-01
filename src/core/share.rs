//! Gửi nhận file với điện thoại trong cùng mạng Wi-Fi. Máy tính mở một máy chủ web nhỏ, điện thoại quét
//! mã QR rồi dùng trình duyệt có sẵn, không cần cài ứng dụng. File đi thẳng giữa hai máy.
//!
//! An toàn: chỉ chạy khi người dùng bật; chỉ nghe ở một địa chỉ trong mạng nội bộ; mỗi lần bật có một mã
//! ngẫu nhiên mới trong đường dẫn, đoán sai nhiều lần thì bị chặn; điện thoại chỉ thấy các file đã chọn,
//! không duyệt được thư mục. Dữ liệu trong mạng đi bằng HTTP thường nên chỉ nên dùng ở mạng tin cậy.
use super::{aria, lang, urls};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Dải cổng cố định để luật tường lửa chỉ phải mở đúng chỗ này.
pub const PORTS: std::ops::RangeInclusive<u16> = 47800..=47809;
/// Không ai kết nối trong chừng này thì tự tắt.
pub const IDLE: Duration = Duration::from_secs(20 * 60);
const PAGE: &str = include_str!("../../ui/phone.html");
const MAX_CONNS: usize = 48;
const MAX_CHUNK: u64 = 64 << 20;
const MAX_TEXT: u64 = 64 << 10;
const MAX_LIST: usize = 2000;
const STRIKES: u32 = 30;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum InState {
    Active,
    Done,
    Error,
}

/// File máy tính gửi đi.
#[derive(Clone)]
pub struct Out {
    pub id: u32,
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    /// Vị trí xa nhất điện thoại đã tải tới trong lượt gần nhất.
    pub sent: u64,
    pub times: u32,
}

/// File nhận từ điện thoại.
#[derive(Clone)]
pub struct In {
    pub uid: String,
    pub name: String,
    pub size: u64,
    pub got: u64,
    /// Đang nhận thì là file tạm, xong thì là file cuối cùng.
    pub path: PathBuf,
    pub st: InState,
    busy: bool,
}

#[derive(Default)]
struct State {
    outs: Vec<Out>,
    ins: Vec<In>,
    /// (số thứ tự, nội dung)
    to_phone: Vec<(u32, String)>,
    from_phone: Vec<(u32, String)>,
    devices: HashMap<IpAddr, (&'static str, Instant)>,
    strikes: HashMap<IpAddr, u32>,
    last: Option<Instant>,
}

/// Số thứ tự dùng chung cho mọi lần bật, để mục của lần trước không trùng số với lần này.
fn next() -> u32 {
    static N: AtomicU32 = AtomicU32::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

struct Inner {
    st: Mutex<State>,
    stop: AtomicBool,
    conns: AtomicUsize,
    token: String,
    host: String,
    dir: PathBuf,
    pc: String,
    changed: Box<dyn Fn() + Send + Sync>,
}

pub struct Share {
    i: Arc<Inner>,
    pub addr: SocketAddr,
}

/// Mã ngắn để vẫn gõ tay được khi điện thoại không quét được QR. Bỏ các ký tự dễ nhầm.
fn token() -> Result<String, String> {
    const A: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut b = [0u8; 10];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(b.iter().map(|x| A[(x & 31) as usize] as char).collect())
}

/// Chỉ nhận kết nối từ mạng nội bộ.
pub fn local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || v.is_loopback() || (v.octets()[0] == 100 && v.octets()[1] & 0xc0 == 64),
        IpAddr::V6(v) => v.to_ipv4_mapped().is_some_and(|v| local(IpAddr::V4(v))),
    }
}

/// Mã QR dạng các dòng 0/1.
pub fn qr(text: &str) -> Vec<String> {
    let Ok(q) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium) else { return vec![] };
    (0..q.size()).map(|y| (0..q.size()).map(|x| if q.get_module(x, y) { '1' } else { '0' }).collect()).collect()
}

fn device(ua: &str) -> &'static str {
    match () {
        _ if ua.contains("iPhone") => "iPhone",
        _ if ua.contains("iPad") => "iPad",
        _ if ua.contains("Android") => "Android",
        _ => "",
    }
}

fn unique(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    (1..10_000).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|p| !p.exists()).unwrap_or(p)
}

/// Loại file chạy được hoặc chứa mã: đánh dấu để Windows kiểm tra trước khi mở.
pub fn risky(name: &str) -> bool {
    let e = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        e.as_str(),
        "exe" | "msi" | "msix" | "appx" | "bat" | "cmd" | "com" | "scr" | "pif" | "ps1" | "vbs" | "vbe" | "js" | "jse" | "wsf" | "hta" | "lnk" | "url" | "reg" | "jar" | "cpl" | "dll"
            | "iso" | "img" | "vhd" | "vhdx" | "zip" | "rar" | "7z" | "docm" | "xlsm" | "pptm" | "xlam" | "xll" | "lsp" | "fas" | "vlx" | "arx" | "html" | "htm" | "svg" | "chm"
    )
}

/// Chỉ những loại này được xem thẳng trên điện thoại (để lưu vào Ảnh), còn lại luôn là tải về.
fn viewable(name: &str) -> Option<&'static str> {
    Some(match name.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

impl Share {
    /// Mở máy chủ ở `ip`. `changed` được gọi từ luồng nền mỗi khi có gì mới.
    pub fn start(ip: Ipv4Addr, dir: PathBuf, pc: String, changed: impl Fn() + Send + Sync + 'static) -> Result<Share, String> {
        if !local(ip.into()) {
            return Err("Địa chỉ này không thuộc mạng nội bộ".into());
        }
        let l = PORTS.clone().find_map(|p| TcpListener::bind((ip, p)).ok()).ok_or("Không mở được cổng để nhận kết nối")?;
        let addr = l.local_addr().map_err(|e| e.to_string())?;
        let i = Arc::new(Inner {
            st: Mutex::new(State { last: Some(Instant::now()), ..Default::default() }),
            stop: AtomicBool::new(false),
            conns: AtomicUsize::new(0),
            token: token()?,
            host: addr.to_string(),
            dir,
            pc,
            changed: Box::new(changed),
        });
        let i2 = i.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                if i2.stopped() {
                    break;
                }
                let Ok(s) = s else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                let Ok(peer) = s.peer_addr() else { continue };
                if !local(peer.ip()) || i2.conns.load(Ordering::Relaxed) >= MAX_CONNS {
                    continue;
                }
                i2.conns.fetch_add(1, Ordering::Relaxed);
                let i3 = i2.clone();
                std::thread::spawn(move || {
                    let _ = serve(&i3, s, peer.ip());
                    i3.conns.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        Ok(Share { i, addr })
    }

    pub fn url(&self) -> String {
        format!("http://{}/{}", self.i.host, self.i.token)
    }

    /// Thêm file để điện thoại tải. Trả về số file nhận được.
    pub fn add(&self, paths: &[PathBuf]) -> usize {
        let mut n = 0;
        let mut st = self.i.lock();
        for p in paths {
            let Ok(m) = std::fs::metadata(p) else { continue };
            if !m.is_file() || st.outs.len() >= MAX_LIST {
                continue;
            }
            n += 1;
            if let Some(o) = st.outs.iter_mut().find(|o| o.path == *p) {
                o.size = m.len();
                continue;
            }
            let (id, name) = (next(), urls::safe_name(&p.file_name().unwrap_or_default().to_string_lossy()));
            st.outs.push(Out { id, name, path: p.clone(), size: m.len(), sent: 0, times: 0 });
        }
        n
    }
    pub fn remove(&self, id: u32) {
        self.i.lock().outs.retain(|o| o.id != id);
    }
    pub fn send_text(&self, t: &str) {
        let t: String = t.trim().chars().take(20_000).collect();
        if t.is_empty() {
            return;
        }
        let mut st = self.i.lock();
        st.to_phone.push((next(), t));
        if st.to_phone.len() > 20 {
            st.to_phone.remove(0);
        }
    }
    pub fn outs(&self) -> Vec<Out> {
        self.i.lock().outs.clone()
    }
    pub fn ins(&self) -> Vec<In> {
        self.i.lock().ins.clone()
    }
    pub fn texts(&self) -> Vec<(u32, String)> {
        self.i.lock().from_phone.clone()
    }
    /// Điện thoại đang mở trang (trang tự hỏi thăm vài giây một lần).
    pub fn devices(&self) -> Vec<&'static str> {
        let mut v: Vec<_> = self.i.lock().devices.values().filter(|d| d.1.elapsed() < Duration::from_secs(12)).map(|d| d.0).collect();
        v.sort_unstable();
        v
    }
    /// Số file đang nhận dở.
    pub fn active(&self) -> usize {
        self.i.lock().ins.iter().filter(|x| x.st == InState::Active && x.busy).count()
    }
    pub fn idle(&self) -> Duration {
        self.i.lock().last.map(|t| t.elapsed()).unwrap_or_default()
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.i.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(300)); // đánh thức accept()
        let st = self.i.lock();
        for x in st.ins.iter().filter(|x| x.st != InState::Done) {
            let _ = std::fs::remove_file(&x.path);
        }
    }
}

struct Req {
    method: String,
    path: String,
    query: HashMap<String, String>,
    head: HashMap<String, String>,
    len: u64,
}

fn read_req(r: &mut BufReader<TcpStream>) -> Option<Req> {
    let (mut head, mut first, mut total) = (HashMap::new(), String::new(), 0);
    loop {
        let mut line = vec![];
        let n = r.by_ref().take(8193).read_until(b'\n', &mut line).ok()?;
        total += n;
        if n == 0 || line.last() != Some(&b'\n') || total > 32_768 {
            return None;
        }
        let line = String::from_utf8(line).ok()?;
        let line = line.trim_end();
        if first.is_empty() {
            if line.is_empty() {
                return None;
            }
            first = line.into();
        } else if line.is_empty() {
            break;
        } else {
            let (k, v) = line.split_once(':')?;
            head.insert(k.to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let mut p = first.split(' ');
    let (method, target, ver) = (p.next()?.to_string(), p.next()?, p.next()?);
    if !ver.starts_with("HTTP/1.") || !target.starts_with('/') || head.contains_key("transfer-encoding") {
        return None;
    }
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let len = match head.get("content-length") {
        Some(v) => v.parse().ok()?,
        None => 0,
    };
    Some(Req { method, path: path.into(), query: url::form_urlencoded::parse(q.as_bytes()).into_owned().collect(), len, head })
}

const COMMON: &str = "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nCross-Origin-Resource-Policy: same-origin\r\n";

fn reply(s: &mut TcpStream, code: &str, kind: &str, extra: &str, body: &[u8]) -> std::io::Result<()> {
    let mut v = format!("HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{COMMON}{extra}\r\n", body.len()).into_bytes();
    v.extend(body);
    s.write_all(&v)
}
fn json(s: &mut TcpStream, code: &str, v: serde_json::Value) -> std::io::Result<()> {
    reply(s, code, "application/json", "", v.to_string().as_bytes())
}

fn serve(i: &Inner, s: TcpStream, ip: IpAddr) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(30)))?;
    s.set_write_timeout(Some(Duration::from_secs(60)))?;
    s.set_nodelay(true)?;
    let mut w = s.try_clone()?;
    let mut r = BufReader::with_capacity(64 << 10, s);
    while !i.stopped() {
        let Some(q) = read_req(&mut r) else { return Ok(()) };
        if i.stopped() {
            return Ok(());
        }
        // Host phải đúng địa chỉ này: chặn trang web lạ trỏ tên miền của nó về máy tính (DNS rebinding)
        let host_ok = q.head.get("host").is_some_and(|h| *h == i.host);
        let origin_ok = q.head.get("origin").is_none_or(|o| o.strip_prefix("http://") == Some(&i.host));
        if !host_ok || !origin_ok {
            return reply(&mut w, "403 Forbidden", "text/plain", "Connection: close\r\n", b"");
        }
        if q.path == "/favicon.ico" || q.path.starts_with("/apple-touch-icon") {
            reply(&mut w, "404 Not Found", "text/plain", "", b"")?;
            continue;
        }
        let rest = q.path[1..].strip_prefix(i.token.as_str()).filter(|r| r.is_empty() || r.starts_with('/')).map(String::from);
        let blocked = {
            let mut st = i.lock();
            let k = st.strikes.entry(ip).or_default();
            if rest.is_none() {
                *k += 1;
            }
            let b = *k > STRIKES;
            if rest.is_some() && !b {
                let now = Instant::now();
                st.last = Some(now);
                let d = device(q.head.get("user-agent").map(String::as_str).unwrap_or(""));
                let new = st.devices.insert(ip, (d, now)).is_none_or(|p| p.1.elapsed() > Duration::from_secs(12));
                drop(st);
                if new {
                    (i.changed)();
                }
            }
            b
        };
        let Some(rest) = rest.filter(|_| !blocked) else {
            std::thread::sleep(Duration::from_millis(300));
            let m = if lang::english() { "This link is no longer valid. Scan the QR code on your computer again." } else { "Đường dẫn này không còn hiệu lực. Hãy quét lại mã QR trên máy tính." };
            return reply(&mut w, "404 Not Found", "text/plain; charset=utf-8", "Connection: close\r\n", m.as_bytes());
        };
        let get = q.method == "GET" || q.method == "HEAD";
        if q.head.get("expect").is_some_and(|e| e.eq_ignore_ascii_case("100-continue")) && q.len <= MAX_CHUNK {
            w.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
        }
        match (get, rest.trim_end_matches('/')) {
            (true, "") => {
                let mut b = [0u8; 16];
                let _ = getrandom::fill(&mut b);
                let nonce: String = b.iter().map(|x| format!("{x:02x}")).collect();
                let page = PAGE.replace("__NONCE__", &nonce).replace("__LANG__", if lang::english() { "en" } else { "vi" }).replace("__BASE__", &format!("/{}", i.token));
                let csp = format!("Content-Security-Policy: default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n");
                reply(&mut w, "200 OK", "text/html; charset=utf-8", &csp, page.as_bytes())?;
            }
            (true, "/s") => {
                let v = {
                    let st = i.lock();
                    serde_json::json!({
                        "pc": i.pc,
                        "files": st.outs.iter().map(|o| serde_json::json!({"id": o.id, "name": o.name, "size": o.size, "view": viewable(&o.name).is_some()})).collect::<Vec<_>>(),
                        "texts": st.to_phone.iter().rev().map(|t| serde_json::json!({"id": t.0, "t": t.1})).collect::<Vec<_>>(),
                    })
                };
                json(&mut w, "200 OK", v)?;
            }
            (true, p) if p.starts_with("/f/") => {
                if !send_file(i, &mut w, &q, p[3..].split('/').next().unwrap_or(""))? {
                    return Ok(());
                }
            }
            (true, p) if p.starts_with("/u/") => {
                let got = i.lock().ins.iter().find(|x| x.uid == p[3..]).map(|x| (x.got, x.st == InState::Done));
                match got {
                    Some((g, done)) => json(&mut w, "200 OK", serde_json::json!({"got": g, "done": done}))?,
                    None => json(&mut w, "200 OK", serde_json::json!({"got": 0, "done": false}))?,
                }
            }
            (false, "/t") if q.method == "POST" && q.len <= MAX_TEXT => {
                let mut b = vec![0; q.len as usize];
                r.read_exact(&mut b)?;
                let t: String = String::from_utf8_lossy(&b).trim().chars().take(20_000).collect();
                if !t.is_empty() {
                    let mut st = i.lock();
                    st.from_phone.push((next(), t));
                    if st.from_phone.len() > 20 {
                        st.from_phone.remove(0);
                    }
                    drop(st);
                    (i.changed)();
                }
                json(&mut w, "200 OK", serde_json::json!({"ok": true}))?;
            }
            (false, p) if q.method == "POST" && p.starts_with("/u/") => {
                if !receive(i, &mut r, &mut w, &q, &p[3..])? {
                    return Ok(());
                }
            }
            (false, p) if q.method == "POST" && p.starts_with("/x/") => {
                let gone = {
                    let mut st = i.lock();
                    let k = st.ins.iter().position(|x| x.uid == p[3..] && x.st != InState::Done && !x.busy);
                    k.map(|k| st.ins.remove(k))
                };
                if let Some(x) = gone {
                    let _ = std::fs::remove_file(x.path);
                    (i.changed)();
                }
                json(&mut w, "200 OK", serde_json::json!({"ok": true}))?;
            }
            _ => return reply(&mut w, "404 Not Found", "text/plain", "Connection: close\r\n", b""),
        }
    }
    Ok(())
}

/// `bytes=a-b`, `bytes=a-`, `bytes=-n` -> [a, b). None: dải không hợp lệ.
fn range(h: &str, size: u64) -> Option<(u64, u64)> {
    let (a, b) = h.strip_prefix("bytes=")?.split_once('-')?;
    let (a, b) = match (a.trim(), b.trim()) {
        ("", n) => (size.saturating_sub(n.parse().ok()?), size),
        (a, "") => (a.parse().ok()?, size),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.saturating_add(1).min(size)),
    };
    (a < b).then_some((a, b))
}

/// Trả về false nếu phải đóng kết nối.
fn send_file(i: &Inner, w: &mut TcpStream, q: &Req, id: &str) -> std::io::Result<bool> {
    let o = id.parse::<u32>().ok().and_then(|id| i.lock().outs.iter().find(|o| o.id == id).cloned());
    let Some((o, mut f)) = o.and_then(|o| File::open(&o.path).ok().map(|f| (o, f))) else {
        reply(w, "404 Not Found", "text/plain", "", b"")?;
        return Ok(true);
    };
    let size = f.metadata()?.len();
    let rh = q.head.get("range").filter(|r| !r.contains(','));
    let (a, b, code) = match rh.map(|r| range(r, size)) {
        None => (0, size, "200 OK"),
        Some(Some((a, b))) => (a, b, "206 Partial Content"),
        Some(None) => {
            reply(w, "416 Range Not Satisfiable", "text/plain", &format!("Content-Range: bytes */{size}\r\n"), b"")?;
            return Ok(true);
        }
    };
    let view = q.query.contains_key("v").then(|| viewable(&o.name)).flatten();
    let enc: String = o.name.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect();
    let mut h = format!(
        "HTTP/1.1 {code}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nContent-Security-Policy: sandbox; default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'\r\n{COMMON}Content-Disposition: {}; filename*=UTF-8''{enc}\r\n",
        view.unwrap_or("application/octet-stream"),
        b - a,
        if view.is_some() { "inline" } else { "attachment" },
    );
    if code.starts_with("206") {
        h += &format!("Content-Range: bytes {a}-{}/{size}\r\n", b - 1);
    }
    w.write_all((h + "\r\n").as_bytes())?;
    if q.method == "HEAD" {
        return Ok(true);
    }
    f.seek(SeekFrom::Start(a))?;
    let (mut at, mut buf, mut told) = (a, vec![0u8; 256 << 10], Instant::now());
    let mark = |at: u64, end: bool| {
        if let Some(x) = i.lock().outs.iter_mut().find(|x| x.id == o.id) {
            x.sent = at;
            // trình phát video hay hỏi thử vài byte đầu, đừng tính là đã tải
            if end && at >= size && (a == 0 || b - a > 64 << 10) {
                x.times += 1;
            }
        }
        i.lock().last = Some(Instant::now());
        (i.changed)();
    };
    while at < b {
        if i.stopped() {
            return Ok(false);
        }
        let n = f.read(&mut buf[..((b - at) as usize).min(256 << 10)])?;
        if n == 0 {
            return Ok(false); // file vừa bị cắt ngắn
        }
        w.write_all(&buf[..n])?;
        at += n as u64;
        if told.elapsed() > Duration::from_millis(250) {
            told = Instant::now();
            mark(at, false);
        }
    }
    mark(at, true);
    Ok(true)
}

/// Nhận một khúc của file. Mỗi khúc nói rõ vị trí bắt đầu nên rớt mạng giữa chừng thì gửi tiếp được.
fn receive(i: &Inner, r: &mut BufReader<TcpStream>, w: &mut TcpStream, q: &Req, uid: &str) -> std::io::Result<bool> {
    let bad = |w: &mut TcpStream, code: &str, e: &str| reply(w, code, "application/json", "Connection: close\r\n", serde_json::json!({ "e": e }).to_string().as_bytes()).map(|_| false);
    let num = |k: &str| q.query.get(k).and_then(|v| v.parse::<u64>().ok());
    let (Some(size), Some(at), Some(name)) = (num("size"), num("at"), q.query.get("name")) else { return bad(w, "400 Bad Request", "bad") };
    if uid.len() != 16 || !uid.bytes().all(|b| b.is_ascii_hexdigit()) || q.len > MAX_CHUNK || at.checked_add(q.len).is_none_or(|e| e > size) {
        return bad(w, "400 Bad Request", "bad");
    }
    let (path, name) = {
        let mut st = i.lock();
        let k = match st.ins.iter().position(|x| x.uid == uid) {
            Some(k) => k,
            None => {
                if st.ins.len() >= MAX_LIST {
                    drop(st);
                    return bad(w, "507 Insufficient Storage", "full");
                }
                if std::fs::create_dir_all(&i.dir).is_err() || free(&i.dir).is_some_and(|f| f < size.saturating_add(64 << 20)) {
                    drop(st);
                    return bad(w, "507 Insufficient Storage", "full");
                }
                let name = urls::safe_name(name);
                let path = i.dir.join(format!("{}.{uid}.part", name.chars().take(80).collect::<String>().trim_end_matches(['.', ' '])));
                st.ins.push(In { uid: uid.into(), name, size, got: 0, path, st: InState::Active, busy: false });
                st.ins.len() - 1
            }
        };
        let x = &mut st.ins[k];
        // khúc trước còn đang xử lý, hoặc điện thoại nhớ sai vị trí: báo lại vị trí đúng
        if x.busy || x.st == InState::Done || x.got != at || x.size != size {
            let v = serde_json::json!({"got": x.got, "done": x.st == InState::Done, "busy": x.busy});
            drop(st);
            return reply(w, "409 Conflict", "application/json", "Connection: close\r\n", v.to_string().as_bytes()).map(|_| false);
        }
        x.busy = true;
        x.st = InState::Active;
        (x.path.clone(), x.name.clone())
    };
    let set = |f: &mut dyn FnMut(&mut In)| {
        let mut st = i.lock();
        st.last = Some(Instant::now());
        if let Some(x) = st.ins.iter_mut().find(|x| x.uid == uid) {
            f(x);
        }
        drop(st);
        (i.changed)();
    };
    // (số byte đã ghi, lỗi khi ghi, kết nối còn tốt)
    let mut got = at;
    let mut disk = None;
    let mut alive = true;
    match OpenOptions::new().create(true).truncate(false).write(true).open(&path).and_then(|mut f| f.set_len(at).and_then(|_| f.seek(SeekFrom::Start(at))).map(|_| f)) {
        Err(e) => disk = Some(e),
        Ok(mut f) => {
            let (mut left, mut buf, mut told) = (q.len, vec![0u8; 256 << 10], Instant::now());
            while left > 0 {
                if i.stopped() {
                    alive = false;
                    break;
                }
                let want = (left as usize).min(buf.len());
                match r.read(&mut buf[..want]) {
                    Ok(n) if n > 0 => {
                        if let Err(e) = f.write_all(&buf[..n]) {
                            disk = Some(e);
                            break;
                        }
                        got += n as u64;
                        left -= n as u64;
                    }
                    _ => {
                        alive = false;
                        break;
                    }
                }
                if told.elapsed() > Duration::from_millis(250) {
                    told = Instant::now();
                    set(&mut |x| x.got = got);
                }
            }
        }
    }
    if i.stopped() {
        let _ = std::fs::remove_file(&path);
        return Ok(false);
    }
    if let Some(e) = disk {
        set(&mut |x| (x.got, x.busy, x.st) = (got, false, InState::Error));
        let full = matches!(e.raw_os_error(), Some(28 | 112));
        return bad(w, "507 Insufficient Storage", if full { "full" } else { "disk" });
    }
    if got < size || !alive {
        set(&mut |x| (x.got, x.busy) = (got, false));
        if !alive {
            return Ok(false);
        }
        json(w, "200 OK", serde_json::json!({"got": got, "done": false}))?;
        return Ok(true);
    }
    let end = {
        let _one = i.lock(); // hai file trùng tên xong cùng lúc không được đè nhau
        let to = unique(&i.dir, &name);
        std::fs::rename(&path, &to).map(|_| to)
    };
    match end {
        Ok(to) => {
            if risky(&name) {
                aria::mark_of_the_web(&to.to_string_lossy(), None);
            }
            set(&mut |x| {
                (x.got, x.busy, x.st) = (got, false, InState::Done);
                x.name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
                x.path = to.clone();
            });
            json(w, "200 OK", serde_json::json!({"got": got, "done": true}))?;
            Ok(true)
        }
        Err(_) => {
            set(&mut |x| (x.busy, x.st) = (false, InState::Error));
            bad(w, "507 Insufficient Storage", "disk")
        }
    }
}

#[cfg(windows)]
fn free(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut n = 0u64;
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(windows::core::PCWSTR(w.as_ptr()), Some(&mut n), None, None).ok()? };
    Some(n)
}
#[cfg(not(windows))]
fn free(_: &Path) -> Option<u64> {
    None
}

/// Tường lửa Windows đang đối xử với chương trình thế nào.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fw {
    Open,
    Missing,
    Blocked,
}

/// Đọc các luật ở HKLM\...\FirewallPolicy\FirewallRules, mỗi luật là một chuỗi `v2.30|Action=Allow|Dir=In|...`.
pub fn firewall<'a>(rules: impl Iterator<Item = &'a str>, exe: &str) -> Fw {
    let mut r = Fw::Missing;
    for s in rules {
        let mut m: HashMap<&str, Vec<&str>> = HashMap::new();
        for (k, v) in s.split('|').filter_map(|p| p.split_once('=')) {
            m.entry(k).or_default().push(v);
        }
        let is = |k: &str, v: &str| m.get(k).is_some_and(|x| x.iter().any(|y| y.eq_ignore_ascii_case(v)));
        if !is("App", exe) || !is("Dir", "In") || !is("Active", "TRUE") || m.get("Protocol").is_some_and(|p| !p.contains(&"6")) {
            continue;
        }
        if is("Action", "Block") {
            return Fw::Blocked;
        }
        // Wi-Fi ở nhà hay bị Windows xếp loại "Công cộng": luật chỉ cho mạng "Riêng" là chưa đủ
        if is("Action", "Allow") && (!m.contains_key("Profile") || (is("Profile", "Public") && is("Profile", "Private"))) {
            r = Fw::Open;
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dbshare-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn raw(a: SocketAddr, req: &[u8]) -> (String, Vec<u8>) {
        let mut s = TcpStream::connect(a).unwrap();
        s.write_all(req).unwrap();
        let mut r = BufReader::new(s);
        let (mut h, mut len) = (String::new(), 0);
        loop {
            let mut l = String::new();
            if r.read_line(&mut l).unwrap() == 0 || l == "\r\n" {
                break;
            }
            if let Some(v) = l.strip_prefix("Content-Length: ") {
                len = v.trim().parse().unwrap();
            }
            h += &l;
        }
        let mut b = vec![0; len];
        if !req.starts_with(b"HEAD") {
            r.read_exact(&mut b).unwrap();
        }
        (h, b)
    }
    fn get(s: &Share, p: &str, extra: &str) -> (String, Vec<u8>) {
        raw(s.addr, format!("GET /{}{p} HTTP/1.1\r\nHost: {}\r\n{extra}\r\n", s.i.token, s.addr).as_bytes())
    }
    fn post(s: &Share, p: &str, body: &[u8]) -> (String, Vec<u8>) {
        let mut v = format!("POST /{}{p} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n\r\n", s.i.token, s.addr, body.len()).into_bytes();
        v.extend(body);
        raw(s.addr, &v)
    }
    fn js(b: &[u8]) -> serde_json::Value {
        serde_json::from_slice(b).unwrap()
    }
    fn start(d: &Path) -> Share {
        Share::start(Ipv4Addr::LOCALHOST, d.into(), "PC".into(), || {}).unwrap()
    }

    #[test]
    fn receive_and_resume() {
        let d = tmp("up");
        let s = start(&d);
        let data: Vec<u8> = (0..700_000u32).map(|x| (x * 7 % 251) as u8).collect();
        let u = "/u/00112233aabbccdd?size=700000&name=%E1%BA%A2nh%20c%C6%B0%E1%BB%9Bi.jpg&at=";
        let (h, b) = post(&s, &format!("{u}0"), &data[..300_000]);
        assert!(h.starts_with("HTTP/1.1 200"), "{h}");
        assert_eq!(js(&b)["got"], 300_000);
        // rớt mạng giữa chừng: phần đã tới vẫn được giữ
        {
            let mut c = TcpStream::connect(s.addr).unwrap();
            c.write_all(format!("POST /{}{u}300000 HTTP/1.1\r\nHost: {}\r\nContent-Length: 400000\r\n\r\n", s.i.token, s.addr).as_bytes()).unwrap();
            c.write_all(&data[300_000..350_000]).unwrap();
        }
        let mut got = 0;
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(40));
            got = js(&get(&s, "/u/00112233aabbccdd", "").1)["got"].as_u64().unwrap();
            if got == 350_000 && !s.ins()[0].busy {
                break;
            }
        }
        assert_eq!(got, 350_000);
        // vị trí sai thì được báo vị trí đúng, không ghi bậy
        let (h, b) = post(&s, &format!("{u}300000"), &data[300_000..310_000]);
        assert!(h.starts_with("HTTP/1.1 409"));
        assert_eq!(js(&b)["got"], 350_000);
        let (_, b) = post(&s, &format!("{u}350000"), &data[350_000..]);
        assert_eq!(js(&b)["done"], true);
        assert_eq!(std::fs::read(d.join("Ảnh cưới.jpg")).unwrap(), data);
        // trùng tên thì đánh số, file rỗng vẫn nhận
        let (_, b) = post(&s, "/u/ffffffffffffffff?size=0&name=%E1%BA%A2nh%20c%C6%B0%E1%BB%9Bi.jpg&at=0", b"");
        assert_eq!(js(&b)["done"], true);
        assert!(d.join("Ảnh cưới (1).jpg").exists());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        // tắt giữa chừng thì xoá file dở
        post(&s, "/u/1111111111111111?size=10&name=a.txt&at=0", b"abc");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 3);
        drop(s);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn hostile_names() {
        let d = tmp("bad");
        let inner = d.join("nhan");
        let s = start(&inner);
        for (k, n) in ["..%2F..%2Fx.txt", "C%3A%5CWindows%5Cy.dll", "%2Fetc%2Fpasswd", "..", "", "CON"].iter().enumerate() {
            let (_, b) = post(&s, &format!("/u/{k:016x}?size=1&name={n}&at=0"), b"1");
            assert_eq!(js(&b)["done"], true, "{n}");
        }
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(&inner).unwrap().count(), 6);
        // mã phiên sai kiểu, độ dài quá lớn, vượt kích thước đã báo
        for u in ["/u/../../x?size=1&name=a&at=0", "/u/zz?size=1&name=a&at=0", "/u/00000000000000aa?size=0&name=a&at=0", "/u/00000000000000aa?size=18446744073709551615&name=a&at=18446744073709551615"] {
            assert!(!post(&s, u, b"1").0.starts_with("HTTP/1.1 200"), "{u}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn download() {
        let d = tmp("down");
        let data: Vec<u8> = (0..500_000u32).map(|x| (x % 253) as u8).collect();
        std::fs::write(d.join("Bản vẽ.pdf"), &data).unwrap();
        std::fs::write(d.join("x.html"), "<script>").unwrap();
        std::fs::write(d.join("bi-mat.txt"), "bí mật").unwrap();
        let s = start(&d.join("nhan"));
        assert_eq!(s.add(&[d.join("Bản vẽ.pdf"), d.join("x.html"), d.clone(), d.join("khong-co")]), 2);
        assert_eq!(s.add(&[d.join("x.html")]), 1);
        let (f1, f2) = (s.outs()[0].id, s.outs()[1].id);
        let v = js(&get(&s, "/s", "").1);
        assert_eq!(v["files"].as_array().unwrap().len(), 2);
        assert!(v.to_string().find("bi-mat").is_none() && v.to_string().find("dbshare").is_none());
        let (h, b) = get(&s, &format!("/f/{f1}"), "");
        assert!(h.contains("attachment; filename*=UTF-8''B%E1%BA%A3n%20v%E1%BA%BD.pdf"), "{h}");
        assert_eq!(b, data);
        let (h, b) = get(&s, &format!("/f/{f1}"), "Range: bytes=499990-\r\n");
        assert!(h.starts_with("HTTP/1.1 206") && h.contains("Content-Range: bytes 499990-499999/500000"));
        assert_eq!(b, data[499_990..]);
        assert_eq!(get(&s, &format!("/f/{f1}"), "Range: bytes=-5\r\n").1, data[499_995..]);
        assert!(get(&s, &format!("/f/{f1}"), "Range: bytes=600000-\r\n").0.starts_with("HTTP/1.1 416"));
        // trang HTML không bao giờ được mở thẳng, kể cả khi đòi xem
        assert!(get(&s, &format!("/f/{f2}?v=1"), "").0.contains("attachment"));
        assert!(get(&s, &format!("/f/{f1}?v=1"), "").0.contains("inline"));
        for p in ["/f/999999", "/f/../bi-mat.txt", "/f/%2e%2e", "/bi-mat.txt"] {
            assert!(get(&s, p, "").0.starts_with("HTTP/1.1 404"), "{p}");
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(s.outs()[0].times, 2); // tải đủ một lần, xem một lần
        s.remove(f1);
        assert!(get(&s, &format!("/f/{f1}"), "").0.starts_with("HTTP/1.1 404"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn gate() {
        let d = tmp("gate");
        let s = start(&d);
        let a = s.addr;
        // sai Host (trang lạ trỏ tên miền về máy này) hoặc sai nguồn gốc
        assert!(raw(a, format!("GET /{} HTTP/1.1\r\nHost: evil.example\r\n\r\n", s.i.token).as_bytes()).0.starts_with("HTTP/1.1 403"));
        assert!(get(&s, "", "Origin: http://evil.example\r\n").0.starts_with("HTTP/1.1 403"));
        let (h, b) = get(&s, "", "");
        assert!(h.starts_with("HTTP/1.1 200") && h.contains("nonce-"));
        let page = String::from_utf8(b).unwrap();
        assert!(!page.contains("__NONCE__") && !page.contains("__BASE__") && !page.contains("__LANG__"));
        s.send_text("  https://example.com  ");
        assert_eq!(js(&get(&s, "/s", "").1)["texts"][0]["t"], "https://example.com");
        post(&s, "/t", "xin chào".as_bytes());
        assert_eq!(s.texts()[0].1, "xin chào");
        assert!(post(&s, "/t", &vec![b'a'; 70_000]).0.starts_with("HTTP/1.1 404"));
        // đoán mã: sau một số lần sai thì đúng mã cũng không vào được
        let b = a;
        let t: Vec<_> = (0..STRIKES + 1).map(|k| std::thread::spawn(move || raw(b, format!("GET /doan{k} HTTP/1.1\r\nHost: {b}\r\n\r\n").as_bytes()).0)).collect();
        for x in t {
            assert!(x.join().unwrap().starts_with("HTTP/1.1 404"));
        }
        assert!(get(&s, "", "").0.starts_with("HTTP/1.1 404"));
        // tắt là tắt hẳn
        drop(s);
        std::thread::sleep(Duration::from_millis(100));
        assert!(TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_err());
        assert!(Share::start(Ipv4Addr::new(8, 8, 8, 8), d.clone(), String::new(), || {}).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn rules() {
        let e = r"C:\Users\A\AppData\Local\Programs\D-Browser\D-Browser.exe";
        let f = |r: &[&str]| firewall(r.iter().copied(), e);
        let ours = r"v2.30|Action=Allow|Active=TRUE|Dir=In|Protocol=6|LPort2_10=47800-47809|App=C:\users\a\appdata\local\programs\d-browser\d-browser.exe|Name=D-Browser|RA4=LocalSubnet|";
        let private = ours.replace("Protocol=6|", "Protocol=6|Profile=Private|");
        let block = ours.replace("Allow", "Block");
        assert_eq!(f(&[]), Fw::Missing);
        assert_eq!(f(&[ours]), Fw::Open);
        assert_eq!(f(&[&private]), Fw::Missing);
        assert_eq!(f(&[ours, &block]), Fw::Blocked);
        assert_eq!(f(&[ours, &block.replace("Protocol=6", "Protocol=17")]), Fw::Open);
        assert_eq!(f(&[&ours.replace("d-browser.exe", "khac.exe")]), Fw::Missing);
        assert_eq!(f(&[&ours.replace("TRUE", "FALSE")]), Fw::Missing);
    }

    #[test]
    fn small_things() {
        assert_eq!(range("bytes=0-0", 10), Some((0, 1)));
        assert_eq!(range("bytes=5-100", 10), Some((5, 10)));
        assert_eq!(range("bytes=10-", 10), None);
        assert_eq!(range("bytes=7-3", 10), None);
        assert!(local("192.168.1.9".parse().unwrap()) && !local("1.1.1.1".parse().unwrap()));
        let q = qr("http://192.168.1.10:47800/abcdefghij");
        assert!(q.len() >= 25 && q.iter().all(|r| r.len() == q.len()) && q[0].starts_with("1111111"));
        assert_ne!(token().unwrap(), token().unwrap());
    }

    /// Chạy tay để thử trang điện thoại bằng trình duyệt thật.
    #[test]
    #[ignore]
    fn share_live() {
        let d = PathBuf::from("/tmp/share-live");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        lang::set(&std::env::var("DB_LANG").unwrap_or_default());
        let s = Share::start(Ipv4Addr::LOCALHOST, d.join("nhan"), "MAY-TINH".into(), || {}).unwrap();
        std::fs::write(d.join("Bản vẽ mặt bằng.pdf"), vec![1u8; 3_400_000]).unwrap();
        std::fs::copy("assets/icon.png", d.join("Ảnh hiện trường.png")).ok();
        s.add(&[d.join("Bản vẽ mặt bằng.pdf"), d.join("Ảnh hiện trường.png")]);
        s.send_text("https://thuvienphapluat.vn");
        std::fs::write(d.join("url"), s.url()).unwrap();
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(120) && !d.join("stop").exists() {
            std::thread::sleep(Duration::from_millis(200));
        }
        for x in s.ins() {
            println!("{} {}/{} {:?}", x.name, x.got, x.size, x.st);
        }
        println!("{:?}", s.texts());
    }
}
