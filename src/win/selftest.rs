//! Bản tự kiểm tra (cargo build --features selftest): tự lái trình duyệt qua các tính năng chính,
//! ghi kết quả vào thư mục `kiem-tra` cạnh file exe. Không có trong bản phát hành.
use super::app::{App, Kind, Show, St};
use super::*;
use crate::core::urls;
use serde_json::{json, Value};
use std::io::Write;
use std::time::{Duration, Instant};
use webview2_com::ExecuteScriptCompletedHandler;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn dir() -> std::path::PathBuf {
    std::env::current_exe().unwrap().parent().unwrap().join("kiem-tra")
}

pub fn log(s: &str) {
    let _ = std::fs::create_dir_all(dir());
    let name = if std::env::args().any(|a| a == "--private") { "an-danh-4.txt" } else { "ket-qua-4.txt" };
    if let Ok(mut f) = std::fs::File::options().create(true).append(true).open(dir().join(name)) {
        let _ = writeln!(f, "{s}");
    }
}

fn png(path: &std::path::Path, w: u32, h: u32, bgra: &[u8]) {
    let mut raw = Vec::with_capacity((w * h * 3 + h) as usize);
    for y in 0..h as usize {
        raw.push(0);
        for px in bgra[y * w as usize * 4..(y + 1) * w as usize * 4].chunks(4) {
            raw.extend([px[2], px[1], px[0]]);
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast());
    let _ = z.write_all(&raw);
    let idat = z.finish().unwrap_or_default();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |t: &[u8], d: &[u8]| {
        out.extend((d.len() as u32).to_be_bytes());
        let mut c = flate2::Crc::new();
        c.update(t);
        c.update(d);
        out.extend(t);
        out.extend(d);
        out.extend(c.sum().to_be_bytes());
    };
    let mut ihdr = vec![];
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &idat);
    chunk(b"IEND", &[]);
    let _ = std::fs::write(path, out);
}

pub fn shot(hwnd: HWND, name: &str) {
    unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(hwnd, &mut r);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let sdc = GetDC(None);
        let dc = CreateCompatibleDC(Some(sdc));
        let bm = CreateCompatibleBitmap(sdc, w, h);
        let old = SelectObject(dc, bm.into());
        let ok = PrintWindow(hwnd, dc, PRINT_WINDOW_FLAGS(2)).as_bool();
        SelectObject(dc, old);
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        GetDIBits(dc, bm, 0, h as u32, Some(buf.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteObject(bm.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, sdc);
        let _ = std::fs::create_dir_all(dir());
        png(&dir().join(format!("{name}.png")), w as u32, h as u32, &buf);
        log(&format!("  [ảnh {name} {w}x{h} ok={ok}]"));
    }
}


pub struct Test {
    step: usize,
    at: Instant,
    entered: bool,
    n: usize,
}
impl Default for Test {
    fn default() -> Self {
        Test { step: 0, at: Instant::now(), entered: false, n: 0 }
    }
}

const SINTEL: &str = "magnet:?xt=urn:btih:08ada5a7a6183aae1e09d831df6748d566095a10&dn=Sintel";
const WIKI: &str = "https://vi.wikipedia.org/wiki/H%C3%A0_N%E1%BB%99i";
const PIN: &str = "2580";

impl App {
    fn t_ui(&mut self, v: Value) {
        self.on_ui(&v);
    }
    fn t_js(&self, label: &'static str, js: &str) {
        if let Some(wv) = self.cur().and_then(|t| t.wv.clone()) {
            unsafe {
                let _ = wv.ExecuteScript(
                    &hs(js),
                    &ExecuteScriptCompletedHandler::create(Box::new(move |_, r| {
                        log(&format!("  js {label}: {r}"));
                        Ok(())
                    })),
                );
            }
        }
    }
    fn t_eval(&self, label: &'static str, js: &str) {
        if let Some(wv) = self.cur().and_then(|t| t.wv.clone()) {
            view::eval(&wv, js, move |r| log(&format!("  eval {label}: {r}")));
        }
    }
    fn t_state(&self, label: &str) {
        let show = match self.cur().map(|t| &t.show) {
            Some(Show::Web) => "web".to_string(),
            Some(Show::NewTab) => "newtab".into(),
            Some(Show::HttpWarn(u)) => format!("httpwarn {u}"),
            Some(Show::Crash) => "crash".into(),
            None => "-".into(),
        };
        let t = self.cur();
        let b = self.sh.pages.borrow().get(&self.active).map(|p| (p.blocked, p.scripts.len(), p.generic));
        log(&format!(
            "{label}: show={show} url={:?} title={:?} loading={:?} icon={} tabs={} blocked/scripts/generic={b:?} panel={:?}",
            t.map(|t| &t.url), t.map(|t| &t.title), t.map(|t| t.loading), t.map(|t| t.icon.len()).unwrap_or(0), self.tabs.len(), self.panel
        ));
    }
    fn t_dls(&self, label: &str) {
        for d in &self.dls {
            let k = match d.kind { Kind::Aria { .. } => "aria", Kind::Native(_) => "native", Kind::Video(..) => "video", Kind::Torrent { .. } => "torrent" };
            let st = match d.st { St::Active => "active", St::Post => "post", St::Paused => "paused", St::Done => "done", St::Error => "error", St::Meta => "meta", St::Pick => "pick", St::Seed => "seed" };
            let real = std::fs::metadata(&d.path).map(|m| m.len()).unwrap_or(0);
            let motw = std::fs::read_to_string(format!("{}:Zone.Identifier", d.path)).unwrap_or_default().replace("\r\n", " ");
            log(&format!("{label}: {k} {st} {:?} {}/{} {}B/s conns={} map={} file={real} motw={motw:?} err={:?}", d.name, d.done, d.total, d.speed, d.conns, d.map.len(), d.error));
        }
    }
    fn t_nav(&mut self, u: &str) {
        self.t_ui(json!({"t":"nav","v":u}));
    }

    fn t_tabs(&self, label: &str) {
        let v: Vec<_> = self.tabs.iter().map(|t| (t.id, t.url.chars().take(60).collect::<String>(), t.pinned, t.muted, t.wv.is_some(), t.id == self.active)).collect();
        log(&format!("{label}: {} tab (id, url, ghim, tắt tiếng, đang nạp, đang xem) {v:?}", v.len()));
    }
    fn t_find(&self, part: &str) -> u32 {
        self.tabs.iter().find(|t| t.url.contains(part)).map(|t| t.id).unwrap_or(0)
    }
    fn t_reg(&self) -> String {
        let r = |k: &str, n: &str| windows_registry::CURRENT_USER.open(k).and_then(|k| k.get_string(n)).unwrap_or_else(|_| "không có".into());
        format!("RegisteredApplications={:?} https={:?} lệnh={:?}", r(r"Software\RegisteredApplications", "D-Browser"), r(r"Software\Clients\StartMenuInternet\D-Browser\Capabilities\URLAssociations", "https"), r(r"Software\Classes\DBrowserURL\shell\open\command", ""))
    }

    /// Gọi mỗi 500 ms từ tick(). Ba giai đoạn, giữa các giai đoạn D-Browser tự mở lại chính nó.
    pub fn selftest(&mut self) {
        let el = self.test.at.elapsed();
        let secs = |n: u64| el >= Duration::from_secs(n);
        let first = !self.test.entered;
        self.test.entered = true;
        let hwnd = self.sh.hwnd.get();
        let idle = self.cur().is_some_and(|t| !t.loading);
        let stage_file = dir().join("giai-doan.txt");
        let stage: u32 = std::fs::read_to_string(&stage_file).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(1);
        let set_stage = |n: u32| {
            let _ = std::fs::write(&stage_file, n.to_string());
        };
        let loaded = |n: u64| (secs(3) && idle) || secs(n);
        let mut next = false;
        match (stage, self.test.step) {
            (_, 0) => {
                let ready = self.ui_ready && self.sh.env.borrow().is_some() && self.sh.shield.borrow().is_some();
                if (ready && secs(2)) || secs(45) {
                    log(&format!("===== giai đoạn {stage}: ui_ready={} khoá={} số tab={} lần thử mở WebView2={} tham số={:?} sau {:?}", self.ui_ready, self.locked, self.tabs.len(), self.env_tries, self.launch.args, self.started.elapsed()));
                    self.cfg.download_dir = dir().join("tai").to_string_lossy().into();
                    if stage == 1 && self.locked {
                        self.t_ui(json!({"t":"unlock","pin":PIN}));
                    }
                    next = true;
                }
            }
            // ================================================= giai đoạn 1: đợt 2, 3, 4 và một phần đợt 5
            (1, 1) => {
                if first {
                    self.cfg.net_mode = "system".into();
                    self.cfg.lock.clear();
                    self.t_ui(json!({"t":"set","k":"bar","v":true}));
                    self.t_nav(WIKI);
                }
                if loaded(25) {
                    self.t_state("wiki");
                    self.t_ui(json!({"t":"open","url":"https://example.com/"}));
                    next = true;
                }
            }
            (1, 2) => {
                if loaded(20) {
                    self.t_state("example");
                    self.t_ui(json!({"t":"mark"}));
                    self.t_ui(json!({"t":"bmedit","url":"https://example.com/","title":"Trang ví dụ","folder":"Công việc / Thử"}));
                    log(&format!("dấu trang: {:?}", self.marks.iter().map(|m| (&m.title, &m.url, &m.folder)).collect::<Vec<_>>()));
                    self.t_ui(json!({"t":"bmexport"}));
                    let src: Vec<_> = crate::core::marks::sources(crate::core::config::base())
                        .into_iter()
                        .map(|(n, p)| (n, crate::core::marks::read_sources(&p).map(|v| v.len())))
                        .collect();
                    log(&format!("trình duyệt có dấu trang để nhập (chỉ đếm, không ghi nội dung): {src:?}"));
                    if let Some(h) = &self.hist {
                        log(&format!("lịch sử: tìm 'ha noi' = {:?}", h.search("ha noi", 0, 5).iter().map(|v| (&v.url, &v.title)).collect::<Vec<_>>()));
                        log(&format!("gợi ý 'exa' = {}", json!(h.suggest("exa", &[], &[], 5))));
                    }
                    self.t_ui(json!({"t":"panel","v":"history"}));
                    next = true;
                }
            }
            (1, 3) => {
                if secs(2) {
                    shot(hwnd, "d1-lichsu");
                    self.t_ui(json!({"t":"panel","v":""}));
                    let id = self.t_find("wikipedia");
                    self.t_ui(json!({"t":"select","id":id}));
                    self.t_ui(json!({"t":"capture","kind":"full"}));
                    next = true;
                }
            }
            (1, 4) | (1, 5) | (1, 6) => {
                let n = self.test.step - 3;
                if self.dls.len() >= n || secs(40) {
                    if let Some(d) = self.dls.last() {
                        log(&format!("chụp {n} sau {el:?}: {:?} {} byte", d.name, std::fs::metadata(&d.path).map(|m| m.len()).unwrap_or(0)));
                    }
                    match n {
                        1 => self.t_ui(json!({"t":"capture","kind":"view"})),
                        2 => self.t_ui(json!({"t":"capture","kind":"pdf"})),
                        _ => {
                            self.t_ui(json!({"t":"panel","v":""}));
                            self.t_ui(json!({"t":"translate","lang":"ja"}));
                        }
                    }
                    next = true;
                }
            }
            (1, 7) | (1, 8) => {
                if (secs(9) && idle) || secs(30) {
                    self.t_state(if self.test.step == 7 { "dịch tiếng Nhật" } else { "dịch tiếng Pháp" });
                    self.t_eval("đoạn đầu", "(document.querySelector('#mw-content-text p:not(.mw-empty-elt)')?.innerText||document.body.innerText).slice(0,120)");
                    shot(hwnd, &format!("d{}-dich", self.test.step));
                    self.t_ui(json!({"t":"translate","lang": if self.test.step == 7 { "fr" } else { "" }}));
                    next = true;
                }
            }
            (1, 9) => {
                if loaded(20) {
                    self.t_state("về trang gốc");
                    let (a, w) = (self.t_find("example"), self.t_find("wikipedia"));
                    self.set_pinned(w, true);
                    self.set_muted(a, true);
                    self.sleep_tab(a);
                    self.t_tabs("ghim wiki, tắt tiếng và cho example ngủ");
                    next = true;
                }
            }
            (1, 10) => {
                if first {
                    shot(hwnd, "d10-tab");
                    let a = self.t_find("example");
                    self.t_ui(json!({"t":"select","id":a}));
                }
                if loaded(15) {
                    self.t_tabs("đánh thức example");
                    self.t_state("example sau khi thức");
                    // chỉ thử từ chối vị trí; không bật camera, micro hay đọc nội dung đã sao chép trên máy
                    self.t_js("xin vị trí", "navigator.geolocation.getCurrentPosition(()=>window.g='được',e=>window.g='bị từ chối '+e.code);1");
                    next = true;
                }
            }
            (1, 11) => {
                if (secs(1) && !self.asks.is_empty()) || secs(10) {
                    log(&format!("hỏi quyền: {:?}", self.asks.iter().map(|a| (&a.host, a.kind)).collect::<Vec<_>>()));
                    self.push_state();
                    self.test.n += 1;
                    if self.test.n > 1 {
                        shot(hwnd, "d11-hoiquyen");
                        self.t_ui(json!({"t":"ask","v":"block"}));
                        next = true;
                    }
                }
            }
            (1, 12) => {
                if secs(1) {
                    self.t_eval("trang nhận được", "window.g");
                    log(&format!("  đã nhớ: {:?}", self.sh.perms.borrow()));
                    self.t_js("xin vị trí lần hai", "navigator.geolocation.getCurrentPosition(()=>window.g2='được',e=>window.g2='bị từ chối '+e.code);1");
                    self.t_js("xin gửi thông báo", "Notification.requestPermission().then(r=>window.nt=r);1");
                    next = true;
                }
            }
            (1, 13) => {
                if (secs(2) && !self.asks.is_empty()) || secs(8) {
                    log(&format!("  lần hai không hỏi lại; đang hỏi: {:?}", self.asks.iter().map(|a| a.kind).collect::<Vec<_>>()));
                    self.t_eval("vị trí lần hai", "window.g2");
                    self.t_ui(json!({"t":"ask","v":"once"}));
                    next = true;
                }
            }
            (1, 14) => {
                if secs(1) {
                    self.t_eval("thông báo", "String(window.nt)");
                    log(&format!("  đã nhớ (không có thongbao vì chọn Lần này): {:?}", self.sh.perms.borrow()));
                    self.t_ui(json!({"t":"open","url":"https://www.w3schools.com/html/mov_bbb.mp4"}));
                    next = true;
                }
            }
            (1, 15) => {
                if loaded(20) {
                    self.t_eval("video", "(v=>v&&[v.videoWidth,v.readyState,v.paused].join())(document.querySelector('video'))");
                    self.t_eval("nút trên video", "(()=>{const v=document.querySelector('video').getBoundingClientRect();v.x;const n=document.documentElement.children.length;document.dispatchEvent(new PointerEvent('pointermove',{clientX:v.x+v.width/2,clientY:v.y+v.height/2,bubbles:true}));return [v.width,v.height,document.documentElement.children.length-n].join()})()");
                    next = true;
                }
            }
            (1, 16) => {
                if first {
                    self.t_ui(json!({"t":"pip"}));
                }
                if secs(3) {
                    self.t_eval("video nổi đang bật", "!!document.pictureInPictureElement");
                    shot(hwnd, "d16-video");
                    self.t_ui(json!({"t":"pip"}));
                    log(&format!("đăng ký trước: {}", self.t_reg()));
                    log(&format!("đăng ký: {:?}", defaults::register().map_err(|e| e.message())));
                    log(&format!("  sau: {} mặc định={}", self.t_reg(), defaults::is_default()));
                    defaults::unregister();
                    log(&format!("  gỡ: {}", self.t_reg()));
                    next = true;
                }
            }
            (1, 17) => {
                if secs(1) {
                    self.t_ui(json!({"t":"pin","old":"","new":PIN}));
                    self.t_ui(json!({"t":"panel","v":"settings"}));
                    self.t_ui(json!({"t":"lock"}));
                    next = true;
                }
            }
            (1, 18) => {
                if secs(2) {
                    let vis = self.tabs.iter().any(|t| unsafe { IsWindowVisible(t.host).as_bool() });
                    log(&format!("khoá={} còn trang nào hiện={vis} mã lưu dạng băm={}", self.locked, self.cfg.lock.starts_with("$argon2id$")));
                    shot(hwnd, "d18-khoa");
                    let n = self.tabs.len();
                    self.t_ui(json!({"t":"newtab"}));
                    self.t_ui(json!({"t":"unlock","pin":"0000"}));
                    log(&format!("  mã sai: khoá={} mở tab lúc khoá bị bỏ qua={}", self.locked, self.tabs.len() == n));
                    self.t_ui(json!({"t":"unlock","pin":PIN}));
                    log(&format!("  mã đúng: khoá={}", self.locked));
                    self.t_ui(json!({"t":"net","mode":"doh","doh":"cloudflare"}));
                    self.t_tabs("trước khi mở lại");
                    set_stage(2);
                    self.t_ui(json!({"t":"restart"}));
                    next = true;
                }
            }
            // ================================================= giai đoạn 2: khoá lúc mở, khôi phục tab, DNS mã hoá
            (2, 1) => {
                if secs(1) {
                    shot(hwnd, "e1-khoa");
                    self.t_ui(json!({"t":"unlock","pin":PIN}));
                    next = true;
                }
            }
            (2, 2) => {
                if loaded(25) {
                    self.t_tabs("tab khôi phục");
                    self.t_state("tab đang xem");
                    self.t_nav("https://one.one.one.one/help/");
                    next = true;
                }
            }
            (2, 3) => {
                if secs(15) {
                    self.t_state("trang kiểm tra của Cloudflare");
                    self.t_eval("nội dung", "document.body.innerText.replace(/\\s+/g,' ').slice(0,700)");
                    shot(hwnd, "e3-dns");
                    self.t_ui(json!({"t":"adddl","url":"https://github.com/aria2/aria2/releases/download/release-1.37.0/aria2-1.37.0.tar.gz"}));
                    next = true;
                }
            }
            (2, 4) => {
                if self.dls.last().is_some_and(|d| matches!(d.st, St::Done | St::Error)) || secs(40) {
                    self.t_dls("tải file khi dùng DNS mã hoá");
                    self.t_ui(json!({"t":"open","url":"https://www.youtube.com/watch?v=jNQXAC9IVRw"}));
                    next = true;
                }
            }
            (2, 5) => {
                if (secs(10) && idle) || secs(30) {
                    self.t_state("YouTube qua DNS mã hoá");
                    self.t_eval("video", "(v=>v&&[v.videoWidth,v.readyState,v.currentTime].join())(document.querySelector('video'))");
                    shot(hwnd, "e5-youtube");
                    self.t_ui(json!({"t":"net","mode":"proxy","proxy":"http://127.0.0.1:9"}));
                    self.t_ui(json!({"t":"pin","old":PIN,"new":""}));
                    log(&format!("tắt khoá: {}", self.cfg.lock.is_empty()));
                    set_stage(3);
                    self.t_ui(json!({"t":"restart"}));
                    next = true;
                }
            }
            // ================================================= giai đoạn 3: proxy chết thì không được lén đi thẳng
            (3, 1) => {
                if first {
                    self.t_nav("https://example.org/");
                }
                if secs(8) {
                    self.t_state("proxy không chạy thì trang phải lỗi");
                    self.t_eval("nội dung", "document.body.innerText.slice(0,120)");
                    let n = self.dls.len();
                    self.t_nav(SINTEL);
                    log(&format!("torrent bị từ chối: {}", self.dls.len() == n));
                    self.t_ui(json!({"t":"net","mode":"system"}));
                    next = true;
                }
            }
            (3, 2) => {
                if secs(1) {
                    let _ = std::fs::remove_file(&stage_file);
                    log("===== xong");
                    self.on_close(true);
                    next = true;
                }
            }
            _ => {}
        }
        let _ = urls::host("");
        if next {
            self.test = Test { step: self.test.step + 1, ..Default::default() };
        }
    }
}
