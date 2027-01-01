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
    let name = if std::env::args().any(|a| a == "--private") { "an-danh-6.txt" } else { "ket-qua-21.txt" };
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


/// Cửa sổ con mà Chromium dùng để vẽ trang và nhận chuột.
fn find_render(host: HWND) -> HWND {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let mut b = [0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut b) } as usize;
        if String::from_utf16_lossy(&b[..n]) == "Chrome_RenderWidgetHostHWND" {
            unsafe { *(l.0 as *mut HWND) = h };
            return false.into();
        }
        true.into()
    }
    let mut out = HWND::default();
    unsafe {
        let _ = EnumChildWindows(Some(host), Some(each), LPARAM(&mut out as *mut HWND as isize));
    }
    out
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
    /// Bấm một nút trong khung giao diện, đúng đường người dùng đi.
    fn t_click(&self, sel: &str) {
        if let Some((_, w)) = &self.ui {
            view::eval(w, &format!("(e=>(e?.click(),!!e))(document.querySelector({sel:?}))"), |r| log(&format!("  bấm được: {r}")));
        }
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
            Some(Show::Scam(u)) => format!("lừa đảo {u}"),
            Some(Show::Crash) => "crash".into(),
            None => "-".into(),
        };
        let t = self.cur();
        let b = self.sh.pages.borrow().get(&self.active).map(|p| (p.blocked, p.scripts.len(), p.generic.any()));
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

    /// Vị trí thật của một cửa sổ con so với cửa sổ chính: (trái, trên, rộng, cao, đang hiện).
    fn t_rect(&self, h: HWND) -> (i32, i32, i32, i32, bool) {
        let (mut r, mut w) = (RECT::default(), RECT::default());
        unsafe {
            let _ = GetWindowRect(h, &mut r);
            let _ = GetWindowRect(self.sh.hwnd.get(), &mut w);
            (r.left - w.left, r.top - w.top, r.right - r.left, r.bottom - r.top, IsWindowVisible(h).as_bool())
        }
    }
    fn t_split(&self, label: &str) {
        let v: Vec<_> = self.tabs.iter().map(|t| (t.id, t.url.chars().take(40).collect::<String>(), t.wv.is_some(), self.t_rect(t.host))).collect();
        log(&format!("{label}: cặp {:?} đang dùng {} các tab (id, url, đã nạp, vị trí) {v:?}", self.pairs, self.active));
    }

    /// Bấm chuột thật (qua giao thức gỡ lỗi, trang nhận là cú bấm của người dùng) vào giữa trang, có giữ Alt.
    fn t_alt_click(&self) {
        let Some(wv) = self.cur().and_then(|t| t.wv.clone()) else { return };
        for k in ["mousePressed", "mouseReleased"] {
            unsafe {
                let _ = wv.CallDevToolsProtocolMethod(&hs("Input.dispatchMouseEvent"), &hs(&json!({"type": k, "x": 300, "y": 300, "button": "left", "buttons": 1, "clickCount": 1, "modifiers": 1}).to_string()), None::<&ICoreWebView2CallDevToolsProtocolMethodCompletedHandler>);
            }
        }
    }
    fn t_right_click(&self) {
        let Some(wv) = self.cur().and_then(|t| t.wv.clone()) else { return };
        for k in ["mousePressed", "mouseReleased"] {
            unsafe {
                let _ = wv.CallDevToolsProtocolMethod(&hs("Input.dispatchMouseEvent"), &hs(&json!({"type": k, "x": 200, "y": 60, "button": "right", "buttons": 2, "clickCount": 1}).to_string()), None::<&ICoreWebView2CallDevToolsProtocolMethodCompletedHandler>);
            }
        }
    }
    fn t_trans(&self, label: &str) {
        let (h, open, shown, web, _) = self.trans_test();
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(h, &mut r);
        }
        log(&format!("{label}: mở={open} hiện={} trang đã nạp={shown} vị trí=({}, {}) cỡ={}x{} địa chỉ={:?}", unsafe { IsWindowVisible(h).as_bool() }, r.left, r.top, r.right - r.left, r.bottom - r.top, web.map(|w| gs(|p| unsafe { w.Source(p) }))));
    }
    fn t_wx(&self, label: &str) {
        let (p, d) = (&self.cfg.place, &self.wx.data);
        log(&format!("{label}: nơi={:?}/{:?} định vị={} | đúng nơi={} lúc {} hiện tại={:?} | {} giờ từ {:?} | {} ngày: {:?}", p.name, p.prov, p.gps, d.of(p), d.at, d.now, d.hours.len(), d.hours.first(), d.days.len(), d.days.last()));
    }
    fn t_peek(&self, label: &str) {
        log(&format!("{label}: khung={:?} vị trí khung={:?} trang dưới hiện={:?} số tab={}", self.peek.as_ref().map(|p| (&p.tab.url, &p.tab.title, p.tab.loading)), self.peek.as_ref().map(|p| self.t_rect(p.tab.host)), self.cur().map(|t| self.t_rect(t.host).4), self.tabs.len()));
    }
    fn t_dev(&self) -> Vec<bool> {
        self.all_tabs().filter_map(|t| t.wv.as_ref()).map(|w| gb(|p| unsafe { w.Settings().and_then(|s| s.AreDevToolsEnabled(p)) })).collect()
    }

    /// Gọi mỗi 500 ms từ tick(). Ba giai đoạn, giữa các giai đoạn D-Browser tự mở lại chính nó.
    pub fn selftest(&mut self) {
        let el = self.test.at.elapsed();
        let secs = |n: u64| el >= Duration::from_secs(n);
        let first = !self.test.entered;
        self.test.entered = true;
        let hwnd = self.sh.hwnd.get();
        if std::fs::read_to_string(dir().join("ket-qua-21.txt")).is_ok_and(|s| s.contains("===== xong")) {
            if self.test.step < 900 {
                self.test.step = 900;
                self.on_close(true);
            }
            return;
        }
        let idle = self.cur().is_some_and(|t| !t.loading);
        let stage_file = dir().join("giai-doan-21.txt");
        let stage: u32 = std::fs::read_to_string(&stage_file).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(12);
        let set_stage = |n: u32| {
            let _ = std::fs::write(&stage_file, n.to_string());
        };
        let loaded = |n: u64| (secs(3) && idle) || secs(n);
        let mut next = false;
        let zf = |a: &App| a.cur().and_then(|t| t.ctl.as_ref()).map(|c| { let mut f = 0.0; unsafe { let _ = c.ZoomFactor(&mut f); } f }).unwrap_or(0.0);
        match (stage, self.test.step) {
            (_, 0) => {
                if (self.ui_ready && self.sh.env.borrow().is_some() && self.sh.shield.borrow().is_some() && secs(2)) || secs(45) {
                    log(&format!("===== giai đoạn {stage}, bản {}: tab={} mở WebView2 thử {} lần, engine={} startup={} ngôn ngữ={}", env!("CARGO_PKG_VERSION"), self.tabs.len(), self.env_tries, self.cfg.engine, self.cfg.startup, self.launch.lang()));
                    if stage == 1 {
                        for (k, v) in [("startup", json!("restore")), ("theme", json!("system")), ("ui", json!("vi")), ("bg", json!("auto")), ("zoom", json!(100))] {
                            self.t_ui(json!({"t":"set","k":k,"v":v}));
                        }
                        self.t_ui(json!({"t":"zoomclear"}));
                    }
                    next = true;
                }
            }
            (1, 1) => {
                if first {
                    self.new_tab(None, false);
                }
                if secs(3) {
                    shot(hwnd, "g1-khoidong");
                    self.t_ui(json!({"t":"panel","v":"start"}));
                    next = true;
                }
            }
            (1, 2) => {
                if secs(2) {
                    shot(hwnd, "g2-tuychinh");
                    self.t_ui(json!({"t":"set","k":"bg","v":"ruong-bac-thang"}));
                    self.t_ui(json!({"t":"set","k":"theme","v":"dark"}));
                    next = true;
                }
            }
            (1, 3) => {
                if secs(2) {
                    shot(hwnd, "g3-toi");
                    self.t_ui(json!({"t":"panel","v":""}));
                    self.t_ui(json!({"t":"bmsave","url":"","title":"","new":"github.com"}));
                    self.t_ui(json!({"t":"bmsave","url":"","title":"x","new":"không phải địa chỉ"}));
                    log(&format!("dấu trang sau khi thêm: {:?}", self.marks.iter().map(|m| (&m.title, &m.url)).collect::<Vec<_>>()));
                    self.t_nav("https://github.com/");
                    next = true;
                }
            }
            (1, 4) => {
                if loaded(25) {
                    self.t_state("github");
                    self.t_eval("trang web thấy giao diện tối", "matchMedia('(prefers-color-scheme:dark)').matches");
                    log(&format!("  mức phóng ban đầu {} biểu tượng đã nhớ {:?}", zf(self), self.favs.keys().collect::<Vec<_>>()));
                    self.zoom_step(1);
                    self.zoom_step(1);
                    log(&format!("  sau hai nấc: {} (cần 1.25)", zf(self)));
                    self.t_ui(json!({"t":"set","k":"theme","v":"light"}));
                    next = true;
                }
            }
            (1, 5) => {
                if secs(2) {
                    self.t_eval("đổi sang sáng, còn tối?", "matchMedia('(prefers-color-scheme:dark)').matches");
                    shot(hwnd, "g5-phong");
                    // giả làm người dùng lăn chuột cùng Ctrl
                    if let Some(c) = self.cur().and_then(|t| t.ctl.clone()) {
                        unsafe {
                            let _ = c.SetZoomFactor(1.5);
                        }
                    }
                    next = true;
                }
            }
            (1, 6) => {
                if secs(1) {
                    log(&format!("  lăn chuột được ghi nhớ: {} (cần 1.5)", self.zooms.get("github.com", 1.0)));
                    self.t_nav("https://example.com/");
                    next = true;
                }
            }
            (1, 7) => {
                if loaded(20) {
                    log(&format!("  sang example.com: {} (cần 1)", zf(self)));
                    self.t_ui(json!({"t":"back"}));
                    next = true;
                }
            }
            (1, 8) => {
                if loaded(20) {
                    log(&format!("  quay lại github: {} (cần 1.5) url={:?}", zf(self), self.cur().map(|t| t.url.clone())));
                    self.t_ui(json!({"t":"home"}));
                    log(&format!("trang chủ: đang ở trang khởi động={} giữ trang bên dưới={}", self.cur().is_some_and(|t| t.show == Show::NewTab), self.cur().is_some_and(|t| t.parked)));
                    next = true;
                }
            }
            (1, 9) => {
                if secs(3) {
                    shot(hwnd, "g9-trangchu");
                    log(&format!("  sau 3 giây vẫn ở trang khởi động={}", self.cur().is_some_and(|t| t.show == Show::NewTab)));
                    self.t_ui(json!({"t":"back"}));
                    log(&format!("  quay lại: {:?} {:?}", self.cur().map(|t| t.url.clone()), self.cur().map(|t| t.title.clone())));
                    self.t_ui(json!({"t":"homeurl","v":"example.org"}));
                    self.t_ui(json!({"t":"set","k":"startup","v":"home"}));
                    self.t_ui(json!({"t":"panel","v":"settings"}));
                    self.t_ui(json!({"t":"set","k":"ui","v":"en"}));
                    next = true;
                }
            }
            (1, 10) => {
                if (self.ui_ready && secs(3)) || secs(12) {
                    let mut b = [0u16; 256];
                    let n = unsafe { GetWindowTextW(hwnd, &mut b) } as usize;
                    log(&format!("đổi sang tiếng Anh: giao diện nạp lại={} tab={} tiêu đề={:?} menu tab={:?}", self.ui_ready, self.tabs.len(), String::from_utf16_lossy(&b[..n]), self.tab_menu(self.active, 0).iter().flatten().map(|m| m.0.to_string()).collect::<Vec<_>>()));
                    shot(hwnd, "g10-tienganh");
                    set_stage(2);
                    self.t_ui(json!({"t":"restart"}));
                    next = true;
                }
            }
            (2, 1) => {
                if loaded(25) {
                    self.t_state("mở trang chủ khi khởi động (cần example.org)");
                    self.t_eval("ngôn ngữ của trang", "navigator.language");
                    shot(hwnd, "h1-trangchu");
                    self.t_ui(json!({"t":"set","k":"ui","v":"vi"}));
                    next = true;
                }
            }
            (2, 2) => {
                if self.ui_ready && secs(4) {
                    let a = self.active;
                    self.t_ui(json!({"t":"open","url":"https://example.com/"}));
                    let b = self.active;
                    self.t_ui(json!({"t":"open","url":WIKI}));
                    self.tab_cmd(a, 100);
                    let g = self.gedit;
                    self.t_ui(json!({"t":"gset","g":g,"name":"Dự toán","color":4}));
                    self.tab_cmd(b, 1000 + g as usize);
                    log(&format!("nhóm: {:?} các tab (id, nhóm) {:?}", self.groups, self.tabs.iter().map(|t| (t.id, t.group)).collect::<Vec<_>>()));
                    next = true;
                }
            }
            (2, 3) => {
                if loaded(25) {
                    shot(hwnd, "k3-nhom");
                    let g = self.gedit;
                    self.t_ui(json!({"t":"gfold","g":g}));
                    self.t_ui(json!({"t":"panel","v":""}));
                    self.t_ui(json!({"t":"set","k":"tabsat","v":"side"}));
                    next = true;
                }
            }
            (2, 4) => {
                if secs(2) {
                    let r = self.cur().map(|t| { let mut r = windows::Win32::Foundation::RECT::default(); unsafe { let _ = GetWindowRect(t.host, &mut r); } let mut w = r; unsafe { let _ = GetWindowRect(hwnd, &mut w); } (r.left - w.left, r.top - w.top, r.right - r.left) });
                    log(&format!("tab dọc: vùng trang (trái, trên, rộng) = {r:?}, gập={}", self.groups.first().is_some_and(|g| g.fold)));
                    shot(hwnd, "k4-doc");
                    log(&format!("trang Wikipedia đọc được: {}", self.cur().is_some_and(|t| t.readable)));
                    self.t_ui(json!({"t":"set","k":"tabsat","v":"icons"}));
                    self.t_ui(json!({"t":"reader"}));
                    next = true;
                }
            }
            (2, 5) => {
                if secs(4) {
                    log(&format!("chế độ đọc bật: {}", self.cur().is_some_and(|t| t.reader)));
                    self.t_eval("trang gốc đã ẩn, chiều cao bài", "[getComputedStyle(document.body).display,document.documentElement.scrollHeight].join()");
                    shot(hwnd, "k5-doc");
                    self.t_ui(json!({"t":"rlook","k":"theme","v":"sepia"}));
                    self.t_ui(json!({"t":"rlook","k":"size","v":24}));
                    self.t_ui(json!({"t":"panel","v":"reader"}));
                    next = true;
                }
            }
            (2, 6) => {
                if secs(2) {
                    shot(hwnd, "k6-nau");
                    self.t_ui(json!({"t":"reader"}));
                    self.t_ui(json!({"t":"set","k":"tabsat","v":"top"}));
                    self.t_nav("wiki Hải Phòng");
                    next = true;
                }
            }
            (2, 7) => {
                if loaded(25) {
                    self.t_state("từ khoá wiki");
                    self.t_nav("tv định mức xây dựng");
                    next = true;
                }
            }
            (2, 8) => {
                if loaded(25) {
                    self.t_state("từ khoá tv");
                    shot(hwnd, "k8-tv");
                    for f in std::fs::read_dir(self.dl_dir()).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().ends_with(".dbbak")) {
                        let _ = std::fs::remove_file(f.path());
                    }
                    self.t_ui(json!({"t":"set","k":"theme","v":"dark"}));
                    self.t_ui(json!({"t":"backup","pw":"mat khau thu","day":"2026-01-01"}));
                    next = true;
                }
            }
            (2, 9) => {
                let f = self.dl_dir().join("D-Browser-sao-luu-2026-01-01.dbbak");
                if (f.exists() && secs(1)) || secs(15) {
                    log(&format!("file sao lưu: {:?} byte", std::fs::metadata(&f).map(|m| m.len()).ok()));
                    self.bk_file = std::fs::read(&f).ok();
                    self.t_ui(json!({"t":"set","k":"theme","v":"light"}));
                    self.t_ui(json!({"t":"unmark","url":"https://github.com/"}));
                    self.t_ui(json!({"t":"bkopen","pw":"mat khau thu"}));
                    next = true;
                }
            }
            (2, 10) => {
                if self.bk.is_some() || secs(15) {
                    log(&format!("  mở lại được file: {}", self.bk.is_some()));
                    self.t_ui(json!({"t":"bkapply","replace":false}));
                    log(&format!("  khôi phục: giao diện={} có lại github={}", self.cfg.theme, self.marks.iter().any(|m| m.url == "https://github.com/")));
                    next = true;
                }
            }
            // ---- 1.5: chống lừa đảo, gỡ mã theo dõi, chia đôi, thanh bên
            (2, 11) => {
                if (self.ui_ready && secs(3)) || secs(12) {
                    self.t_ui(json!({"t":"set","k":"theme","v":"system"}));
                    log(&format!("danh sách lừa đảo: {:?} trang", self.sh.scam.borrow().as_ref().map(|l| l.len())));
                    self.t_nav("https://trangbaotuoitre.com/dang-nhap");
                    next = true;
                }
            }
            (2, 12) => {
                if secs(3) {
                    self.t_state("trang lừa đảo");
                    shot(hwnd, "m12-luadao");
                    self.t_ui(json!({"t":"httpback"}));
                    self.t_state("  quay lại");
                    self.t_nav("https://example.org/?id=5&utm_source=zalo&fbclid=abc#muc");
                    next = true;
                }
            }
            (2, 13) => {
                if loaded(20) {
                    self.t_state("gỡ mã theo dõi (phải còn id=5#muc)");
                    self.t_eval("địa chỉ trang tự thấy", "location.href");
                    self.t_nav("https://www.theguardian.com/international");
                    next = true;
                }
            }
            (2, 14) => {
                if loaded(25) && secs(8) {
                    self.t_state("trang có bảng hỏi cookie");
                    shot(hwnd, "m14-cookie");
                    self.t_nav("https://example.com/");
                    next = true;
                }
            }
            (2, 15) => {
                if loaded(20) {
                    self.t_ui(json!({"t":"split"}));
                    self.t_split("mở nửa bên phải");
                    next = true;
                }
            }
            (2, 16) => {
                if secs(2) {
                    shot(hwnd, "m16-chon");
                    self.t_nav(WIKI);
                    next = true;
                }
            }
            (2, 17) => {
                if loaded(25) {
                    self.t_split("hai trang cạnh nhau");
                    shot(hwnd, "m17-chiadoi");
                    let l = self.pairs.first().map(|p| p.l).unwrap_or(0);
                    // giả lập việc bấm vào nửa trái: đưa con trỏ nhập vào đó
                    if let Some(c) = self.tab(l).and_then(|t| t.ctl.clone()) {
                        unsafe {
                            let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                        }
                    }
                    next = true;
                }
            }
            (2, 18) => {
                if secs(1) {
                    log(&format!("  sau khi bấm nửa trái: đang dùng nửa trái = {}", self.pairs.first().is_some_and(|p| p.l == self.active)));
                    self.t_ui(json!({"t":"splitat","v":0.3}));
                    self.t_split("  kéo vạch về 30%");
                    self.tab_cmd(self.active, 111);
                    self.t_split("  đổi bên");
                    self.t_ui(json!({"t":"side","url":"https://chat.zalo.me/"}));
                    next = true;
                }
            }
            (2, 19) => {
                if secs(12) {
                    let v: Vec<_> = self.side.iter().map(|s| (s.key.clone(), s.wv.as_ref().map(|w| gs(|p| unsafe { w.Source(p) })), self.t_rect(s.host))).collect();
                    log(&format!("thanh bên (trang, địa chỉ thật, vị trí) {v:?}"));
                    self.t_split("  cùng lúc với chia đôi");
                    shot(hwnd, "m19-zalo");
                    self.t_ui(json!({"t":"side","url":"https://web.telegram.org/"}));
                    next = true;
                }
            }
            (2, 20) => {
                if secs(12) {
                    shot(hwnd, "m20-telegram");
                    self.t_ui(json!({"t":"side","url":"https://web.telegram.org/"}));
                    self.t_ui(json!({"t":"sidefree","url":"https://web.telegram.org/"}));
                    self.t_split("đóng thanh bên");
                    log(&format!("  còn chạy ngầm: {:?}", self.side.iter().map(|s| s.key.clone()).collect::<Vec<_>>()));
                    next = true;
                }
            }
            (2, 21) => {
                if secs(2) {
                    self.t_ui(json!({"t":"set","k":"startup","v":"restore"}));
                    self.set_zoom(1.0);
                    set_stage(3);
                    // mở lại thật sự, để thử khôi phục nhóm tab và cặp chia đôi
                    window::RELAUNCH.with(|r| r.set(true));
                    self.on_close(true);
                    next = true;
                }
            }
            (3, 1) => {
                if secs(10) {
                    log(&format!("sau khi mở lại: nhóm {:?} các tab (nhóm, url) {:?}", self.groups, self.tabs.iter().map(|t| (t.group, t.url.chars().take(40).collect::<String>())).collect::<Vec<_>>()));
                    self.t_split("  cặp chia đôi được mở lại, cả hai nửa phải đã nạp");
                    shot(hwnd, "n1-khoiphuc");
                    let _ = std::fs::remove_file(&stage_file);
                    log("===== xong");
                    self.on_close(true);
                    next = true;
                }
            }
            // ---- vòng 9: kiểm lại các chỗ nghi ngờ ở vòng 8
            (4, 1) => {
                self.t_ui(json!({"t":"set","k":"adblock","v":true}));
                self.t_ui(json!({"t":"open","url":"https://thuvienphapluat.vn/page/tim-van-ban.aspx?keyword=dinh%20muc&match=True&area=0"}));
                next = true;
            }
            (4, 2) => {
                let ok = self.cur().is_some_and(|t| !t.loading && !t.title.is_empty() && !t.title.contains("moment") && !t.title.starts_with("thuvienphapluat.vn"));
                if (ok && secs(6)) || secs(45) {
                    self.t_state(&format!("Thư viện Pháp luật, qua bước kiểm tra = {ok} sau {} giây", el.as_secs()));
                    shot(hwnd, "q2-tvpl");
                    self.t_nav("https://vnexpress.net/");
                    next = true;
                }
            }
            (4, 3) | (4, 4) => {
                if loaded(30) && secs(10) {
                    self.t_state("trang có quảng cáo");
                    shot(hwnd, if self.test.step == 3 { "q3-vnexpress" } else { "q4-24h" });
                    self.t_nav(if self.test.step == 3 { "https://www.24h.com.vn/" } else { "https://example.com/" });
                    next = true;
                }
            }
            (4, 5) => {
                if loaded(15) {
                    self.t_eval("gắn bảng cookie mẫu", "(()=>{for(const [k,v] of [['id','onetrust-consent-sdk'],['id','CybotCookiebotDialog'],['class','cc-window'],['id','binh-thuong']]){const d=document.createElement('div');d.setAttribute(k,v);d.textContent=v;document.body.append(d)}return 1})()");
                    let a = self.active;
                    self.sh.push(Ev::Collect(a));
                    next = true;
                }
            }
            (4, 6) => {
                if secs(2) {
                    self.t_eval("kiểu hiển thị (3 bảng cookie phải là none, cái cuối là block)", "['#onetrust-consent-sdk','#CybotCookiebotDialog','.cc-window','#binh-thuong'].map(q=>getComputedStyle(document.querySelector(q)).display).join()");
                    self.t_nav("https://github.com/");
                    next = true;
                }
            }
            (4, 7) => {
                if loaded(20) && secs(5) {
                    self.t_state("trước cảnh báo");
                    self.t_nav("https://trangbaotuoitre.com/");
                    next = true;
                }
            }
            (4, 8) => {
                if secs(2) {
                    self.t_state("  cảnh báo");
                    self.t_ui(json!({"t":"httpback"}));
                    next = true;
                }
            }
            (4, 9) => {
                if secs(2) {
                    self.t_state("  quay lại (cần đúng tiêu đề GitHub, có icon)");
                    self.t_ui(json!({"t":"home"}));
                    next = true;
                }
            }
            (4, 10) => {
                if secs(1) {
                    self.t_ui(json!({"t":"back"}));
                    next = true;
                }
            }
            (4, 11) => {
                if secs(2) {
                    self.t_state("  về trang chủ rồi quay lại (cần có icon)");
                    self.set_zoom(1.0);
                    next = true;
                }
            }
            (4, 12) => {
                if secs(2) {
                    // lăn chuột kèm Ctrl thật: gửi thẳng cho cửa sổ vẽ trang của Chromium
                    let w = self.cur().map(|t| find_render(t.host)).unwrap_or_default();
                    let mut r = RECT::default();
                    unsafe {
                        let _ = GetWindowRect(w, &mut r);
                        for _ in 0..2 {
                            let _ = PostMessageW(Some(w), WM_MOUSEWHEEL, WPARAM((120usize << 16) | 0x0008), LPARAM((((r.top + 200) << 16) | ((r.left + 200) & 0xffff)) as isize));
                        }
                    }
                    log(&format!("lăn chuột kèm Ctrl: tìm thấy cửa sổ vẽ trang = {}", !w.is_invalid()));
                    next = true;
                }
            }
            (4, 13) => {
                if secs(2) {
                    log(&format!("  mức phóng thật {} và mức đã nhớ {} (cần bằng nhau, lớn hơn 1)", zf(self), self.zooms.get("github.com", 1.0)));
                    self.set_zoom(1.0);
                    self.t_ui(json!({"t":"set","k":"theme","v":"dark"}));
                    self.t_ui(json!({"t":"panel","v":"settings"}));
                    next = true;
                }
            }
            (4, 14) => {
                if secs(2) {
                    shot(hwnd, "q14-toi");
                    self.t_ui(json!({"t":"set","k":"theme","v":"system"}));
                    self.t_ui(json!({"t":"side","url":"https://chat.zalo.me/"}));
                    next = true;
                }
            }
            (4, 15) => {
                if secs(14) {
                    let v: Vec<_> = self.side.iter().map(|s| { let mut f = 0.0; if let Some(c) = &s.ctl { unsafe { let _ = c.ZoomFactor(&mut f); } } (s.key.clone(), f) }).collect();
                    log(&format!("Zalo tự co cho vừa cột: {v:?}"));
                    if let Some(w) = self.side.first().and_then(|s| s.wv.clone()) {
                        view::eval(&w, "[document.scrollingElement.scrollWidth,document.scrollingElement.clientWidth].join()", |r| log(&format!("  rộng trang, rộng khung: {r}")));
                    }
                    shot(hwnd, "q15-zalo");
                    next = true;
                }
            }
            (4, 16) => {
                if secs(2) {
                    let _ = std::fs::remove_file(&stage_file);
                    log("===== xong");
                    self.on_close(true);
                    next = true;
                }
            }
            // ---- vòng 10: hồ sơ mới tinh, không có tiện ích nào, xem chặn quảng cáo có tự chạy không
            (5, 1) => {
                log(&format!("tiện ích trong hồ sơ: {:?} chặn quảng cáo={} danh sách lừa đảo={:?}", self.sh.ext_ids.borrow(), self.cfg.adblock, self.sh.scam.borrow().as_ref().map(|l| l.len())));
                self.t_nav("https://vnexpress.net/");
                next = true;
            }
            (5, 2) | (5, 3) | (5, 4) => {
                if loaded(30) && secs(12) {
                    let i = self.test.step;
                    self.t_state("trang có quảng cáo (số chặn phải lớn hơn 0)");
                    self.t_eval("khung quảng cáo còn hiện", "[...document.querySelectorAll('iframe,ins,[id*=ads],[class*=banner]')].filter(e=>{const r=e.getBoundingClientRect();return r.width>100&&r.height>50&&getComputedStyle(e).visibility!=='hidden'}).map(e=>e.tagName+'#'+e.id+'.'+(e.className||'')+' '+(e.src||'').slice(0,60)).slice(0,8).join(' | ')");
                    shot(hwnd, ["r2-vnexpress", "r3-youtube", "r4-24h"][i - 2]);
                    self.t_nav(["https://www.youtube.com/watch?v=jNQXAC9IVRw", "https://www.24h.com.vn/", "https://example.com/"][i - 2]);
                    next = true;
                }
            }
            (5, 5) => {
                if loaded(15) {
                    self.t_eval("gắn bảng cookie mẫu", "(()=>{for(const [k,v] of [['id','onetrust-consent-sdk'],['id','cookie-banner'],['id','cookie-notice-bar'],['id','binh-thuong']]){const d=document.createElement('div');d.setAttribute(k,v);d.textContent=v;document.body.append(d)}return 1})()");
                    let a = self.active;
                    self.sh.push(Ev::Collect(a));
                    next = true;
                }
            }
            (5, 6) => {
                if secs(2) {
                    self.t_eval("kiểu hiển thị (cái cuối phải là block)", "['#onetrust-consent-sdk','#cookie-banner','#cookie-notice-bar','#binh-thuong'].map(q=>getComputedStyle(document.querySelector(q)).display).join()");
                    self.sh.hide_cookies.set(false);
                    self.t_ui(json!({"t":"reload"}));
                    next = true;
                }
            }
            (5, 7) => {
                if secs(4) {
                    log(&format!("tổng đã chặn: {}", self.sh.blocked_total.get()));
                    log("===== xong");
                    self.on_close(true);
                    next = true;
                }
            }
            // ---- vòng 11: gửi nhận với điện thoại (chỉ dùng 127.0.0.1 nên Windows không hỏi tường lửa)
            (6, 1) => {
                log(&format!("mạng tìm thấy: {:?}", super::share::nets()));
                log(&format!("tường lửa với bản thử này: {:?} (cần Missing)", super::share::firewall()));
                // không đụng tới thư mục Tải xuống thật
                self.cfg.download_dir = dir().join("tai-ve").display().to_string();
                self.t_nav("https://example.com/");
                self.t_ui(json!({"t":"panel","v":"share"}));
                next = true;
            }
            (6, 2) => {
                if secs(4) {
                    log(&format!("bảng lần đầu: mạng={:?} tường lửa={:?} đã mở máy chủ={} (cần false)", self.phone.nets, self.phone.fw, self.phone.srv.is_some()));
                    shot(hwnd, "s2-lan-dau");
                    self.phone.nets = vec![("Thử".into(), std::net::Ipv4Addr::LOCALHOST)];
                    self.phone.ip = Some(std::net::Ipv4Addr::LOCALHOST);
                    self.phone_start();
                    self.push_phone();
                    let f = dir().join("Bản vẽ thử.pdf");
                    let _ = std::fs::write(&f, vec![7u8; 3_000_000]);
                    self.phone_send(vec![f, dir()]);
                    self.t_ui(json!({"t":"shpage"}));
                    self.t_ui(json!({"t":"shtext","v":"Chữ từ máy tính"}));
                    let Some(s) = &self.phone.srv else { log("KHÔNG mở được máy chủ"); next = true; return };
                    log(&format!("máy chủ: {} file đang gửi: {:?}", s.url(), s.outs().iter().map(|o| (&o.name, o.size)).collect::<Vec<_>>()));
                    let (addr, tok) = (s.addr, s.url().rsplit('/').next().unwrap_or("").to_string());
                    std::thread::spawn(move || {
                        use std::io::Read;
                        let post = |uid: &str, name: &str, size: usize, at: usize, body: &[u8]| -> String {
                            let q: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
                            let run = || -> std::io::Result<String> {
                                let mut c = std::net::TcpStream::connect(addr)?;
                                write!(c, "POST /{tok}/u/{uid}?name={q}&size={size}&at={at} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\n\r\n", body.len())?;
                                c.write_all(body)?;
                                c.shutdown(std::net::Shutdown::Write)?;
                                let mut s = String::new();
                                c.read_to_string(&mut s)?;
                                Ok(s)
                            };
                            run().map(|s| format!("{} {}", s.lines().next().unwrap_or(""), s.lines().last().unwrap_or(""))).unwrap_or_else(|e| e.to_string())
                        };
                        let big: Vec<u8> = (0..40_000_000u32).map(|x| (x % 251) as u8).collect();
                        let t = Instant::now();
                        for k in 0..5 {
                            log(&format!("  khúc {k}: {}", post("00000000000000a1", "Ảnh công trường.jpg", big.len(), k * 8_000_000, &big[k * 8_000_000..(k + 1) * 8_000_000])));
                        }
                        log(&format!("  40 MB trong {} ms", t.elapsed().as_millis()));
                        log(&format!("  trùng tên: {}", post("00000000000000a2", "Ảnh công trường.jpg", 3, 0, b"abc")));
                        log(&format!("  tên thiết bị Windows: {}", post("00000000000000a3", "CON.txt", 3, 0, b"abc")));
                        log(&format!("  file chạy được: {}", post("00000000000000a4", "cai-dat.exe", 3, 0, b"abc")));
                        log(&format!("  đường dẫn lạ: {}", post("00000000000000a5", "..\\..\\x:y.txt", 3, 0, b"abc")));
                        log(&format!("  file dở dang: {}", post("00000000000000a6", "do-dang.bin", 9_000_000, 0, &big[..6_000_000])));
                    });
                    next = true;
                }
            }
            (6, 3) => {
                if secs(6) {
                    let d = self.phone_dir();
                    let mut v: Vec<_> = std::fs::read_dir(&d).map(|r| r.flatten().map(|f| (f.file_name().to_string_lossy().into_owned(), f.metadata().map(|m| m.len()).unwrap_or(0))).collect()).unwrap_or_default();
                    v.sort();
                    log(&format!("thư mục nhận {}: {v:?}", d.display()));
                    let ok = std::fs::read(d.join("Ảnh công trường.jpg")).map(|b| b.len() == 40_000_000 && b.iter().enumerate().all(|(i, x)| *x == (i % 251) as u8)).unwrap_or(false);
                    log(&format!("  nội dung file 40 MB khớp: {ok}"));
                    log(&format!("  dấu tải từ Internet ở file .exe: {:?}, ở ảnh: {:?}", std::fs::read_to_string(format!("{}:Zone.Identifier", d.join("cai-dat.exe").display())).is_ok(), std::fs::read_to_string(format!("{}:Zone.Identifier", d.join("Ảnh công trường.jpg").display())).is_ok()));
                    shot(hwnd, "s3-dang-noi");
                    if let Some(u) = self.phone.srv.as_ref().map(|s| s.url()) {
                        self.t_nav(&u);
                    }
                    next = true;
                }
            }
            (6, 4) => {
                if secs(4) {
                    self.t_state("trang dành cho điện thoại");
                    self.t_eval("  nội dung", "document.body.innerText.replace(/\\s+/g,' ').slice(0,400)");
                    self.t_eval("  gửi chữ", "(()=>{document.getElementById('tx').value='Chữ từ điện thoại';document.getElementById('ts').click();return 1})()");
                    next = true;
                }
            }
            (6, 5) => {
                if secs(2) {
                    log(&format!("chữ nhận được: {:?}, thiết bị: {:?}", self.phone.srv.as_ref().map(|s| s.texts()), self.phone.srv.as_ref().map(|s| s.devices())));
                    shot(hwnd, "s5-trang-dien-thoai");
                    self.t_eval("  bấm tải về", "(()=>{document.querySelector('#files a[download]').click();return 1})()");
                    next = true;
                }
            }
            (6, 6) => {
                if secs(5) {
                    log(&format!("số lần đã tải: {:?}", self.phone.srv.as_ref().map(|s| s.outs().iter().map(|o| o.times).collect::<Vec<_>>())));
                    log(&format!("danh sách tải: {:?}", self.dls.iter().map(|d| (&d.name, d.done, d.total)).collect::<Vec<_>>()));
                    self.t_ui(json!({"t":"shstop"}));
                    next = true;
                }
            }
            (6, 7) => {
                if secs(2) {
                    let v: Vec<_> = std::fs::read_dir(self.phone_dir()).map(|r| r.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".part")).collect()).unwrap_or_default();
                    log(&format!("đã tắt: máy chủ còn mở={} file dở còn lại={v:?} (cần false và rỗng)", self.phone.srv.is_some()));
                    self.t_ui(json!({"t":"panel","v":"share"}));
                    next = true;
                }
            }
            (6, 8) => {
                if secs(3) {
                    log(&format!("mở lại bảng sau khi tắt: máy chủ={} (cần false)", self.phone.srv.is_some()));
                    shot(hwnd, "s8-da-tat");
                    self.t_ui(json!({"t":"set","k":"theme","v":"dark"}));
                    self.t_ui(json!({"t":"panel","v":"settings"}));
                    next = true;
                }
            }
            (6, 9) => {
                if secs(2) {
                    shot(hwnd, "s9-menu");
                    log("===== xong");
                    self.on_close(true);
                    next = true;
                }
            }
            // ---- vòng 12: chuột phải, gợi ý, quét virus, link giả mạo
            (7, 1) => {
                self.cfg.download_dir = dir().join("tai-ve-12").display().to_string();
                let _ = std::fs::create_dir_all(&self.cfg.download_dir);
                self.cfg.engine = "google".into();
                self.t_ui(json!({"t":"set","k":"theme","v":"light"}));
                self.t_nav("https://example.com/");
                next = true;
            }
            (7, 2) => {
                if loaded(15) {
                    self.t_ui(json!({"t":"sug","v":"thời tiết"}));
                    next = true;
                }
            }
            (7, 3) => {
                if secs(4) {
                    log(&format!("gợi ý Google: {:?}", self.sug_web));
                    self.cfg.engine = "bing".into();
                    self.t_ui(json!({"t":"sug","v":"dự toán"}));
                    next = true;
                }
            }
            (7, 4) => {
                if secs(4) {
                    log(&format!("gợi ý Bing: {:?}", self.sug_web));
                    self.cfg.engine = "duckduckgo".into();
                    self.t_ui(json!({"t":"sug","v":"autocad"}));
                    next = true;
                }
            }
            (7, 5) => {
                if secs(4) {
                    log(&format!("gợi ý DuckDuckGo: {:?}", self.sug_web));
                    self.cfg.engine = "google".into();
                    // chuột phải thật vào thanh địa chỉ
                    let w = find_render(self.ui_host);
                    unsafe {
                        let k = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as i32;
                        let at = LPARAM((((62 * k / 96) << 16) | (420 * k / 96)) as isize);
                        let _ = PostMessageW(Some(w), WM_MOUSEMOVE, WPARAM(0), at);
                        let _ = PostMessageW(Some(w), WM_RBUTTONDOWN, WPARAM(2), at);
                        let _ = PostMessageW(Some(w), WM_RBUTTONUP, WPARAM(0), at);
                    }
                    log(&format!("chuột phải vào thanh địa chỉ: tìm thấy khung = {}", !w.is_invalid()));
                    next = true;
                }
            }
            (7, 6) => {
                if secs(3) {
                    log(&format!("  đang ở ô địa chỉ = {} (cần true)", self.sh.main_field.get()));
                    unsafe {
                        let w = find_render(self.ui_host);
                        let _ = PostMessageW(Some(w), WM_KEYDOWN, WPARAM(0x1b), LPARAM(0));
                        let _ = PostMessageW(Some(w), WM_KEYUP, WPARAM(0x1b), LPARAM(0));
                    }
                    self.t_ui(json!({"t":"pastego","v":"example.org"}));
                    next = true;
                }
            }
            (7, 7) => {
                if loaded(12) {
                    self.t_state("dán và mở example.org");
                    for u in ["https://www.vietcombank.com.vn/", "https://dichvucong.gov.vn/", "https://www.facebook.com/login", "https://accounts.google.com/", "https://vietcombank-xacthuc.com/", "https://dichvucong-gov.com/"] {
                        log(&format!("  {u}: nghi giả mạo = {}", self.sh.fake_hit(u)));
                    }
                    self.t_nav("https://vietcombank-xacthuc.com/");
                    next = true;
                }
            }
            (7, 8) => {
                if secs(3) {
                    self.t_state("link giả mạo (cần lừa đảo)");
                    let u = self.cur().map(|t| t.url.clone()).unwrap_or_default();
                    log(&format!("  lý do: {}", self.warn_why(&u)));
                    shot(hwnd, "t8-gia-mao");
                    self.t_ui(json!({"t":"set","k":"scam","v":false}));
                    log(&format!("  tắt công tắc: nghi giả mạo = {} (cần false)", self.sh.fake_hit(&u)));
                    self.t_ui(json!({"t":"set","k":"scam","v":true}));
                    self.t_ui(json!({"t":"httpback"}));
                    self.t_ui(json!({"t":"adddl","url":"https://github.com/duongnx-lab/d-browser/releases/latest/download/D-Browser-Setup.exe"}));
                    self.t_ui(json!({"t":"adddl","url":"https://github.com/duongnx-lab/d-browser/releases/latest/download/SHA256SUMS.txt"}));
                    self.t_ui(json!({"t":"panel","v":"downloads"}));
                    next = true;
                }
            }
            (7, 9) => {
                let v: Vec<_> = self.dls.iter().map(|d| format!("{} {} quét={:?}", d.name, d.done, d.scan)).collect();
                let s = v.join("; ");
                if !s.is_empty() && self.test.n != s.len() {
                    self.test.n = s.len();
                    log(&format!("  sau {} giây: {s}", self.test.at.elapsed().as_secs()));
                }
                let done = self.dls.iter().filter(|d| !matches!(d.scan, crate::core::av::Scan::No | crate::core::av::Scan::Running)).count();
                if (done >= 2 && secs(3)) || secs(150) {
                    log(&format!("tải và quét: {s}"));
                    shot(hwnd, "t9-quet");
                    next = true;
                }
            }
            (7, 10) => {
                if secs(1) {
                    self.t_ui(json!({"t":"newtab"}));
                    self.t_ui(json!({"t":"panel","v":"settings"}));
                    next = true;
                }
            }
            (7, 11) => {
                if secs(3) {
                    shot(hwnd, "t11-caidat");
                    log("===== xong");
                    self.on_close(true);
                    next = true;
                }
            }
            // ---- vòng 14: tra cứu online, tên phần mềm diệt virus, khoá VirusTotal (dùng khoá giả)
            (8, 1) => {
                self.cfg.download_dir = dir().join("tai-ve-14").display().to_string();
                let _ = std::fs::create_dir_all(&self.cfg.download_dir);
                self.t_ui(json!({"t":"vtkey","v":"khong-dung"}));
                log(&format!("khoá sai: đã lưu={} (cần false)", self.vt_key));
                let k = "ab".repeat(32);
                self.t_ui(json!({"t":"vtkey","v":k}));
                let raw = std::fs::read(crate::core::config::data_dir().join("virustotal.key")).unwrap_or_default();
                log(&format!("khoá thử: đã lưu={} đọc lại đúng={} file có lộ khoá={} (cần true, true, false)", self.vt_key, super::safety::load_key() == k, String::from_utf8_lossy(&raw).contains("abab")));
                std::thread::spawn(move || {
                    use crate::core::online::lookup;
                    let a = crate::core::net::https_agent();
                    // mã băm mẫu trong tài liệu của Team Cymru, chỉ là dãy số, không có file nào
                    let t = Instant::now();
                    log(&format!("mã độc đã biết, không khoá: {:?} ({} ms)", lookup(&a, "9b573bc2555d8d35e4a2e927cc14217eb112f0725cb4ebff4878976a229fde45", ""), t.elapsed().as_millis()));
                    log(&format!("cùng mã, khoá giả: {:?} (cần giống dòng trên)", lookup(&a, "9b573bc2555d8d35e4a2e927cc14217eb112f0725cb4ebff4878976a229fde45", &k)));
                    log(&format!("file chưa ai biết: {:?} (cần New)", lookup(&a, &"12".repeat(32), "")));
                });
                next = true;
            }
            (8, 2) => {
                if secs(12) {
                    self.t_ui(json!({"t":"vtkey","v":""}));
                    log(&format!("xoá khoá: còn={} đọc lại rỗng={}", self.vt_key, super::safety::load_key().is_empty()));
                    self.t_ui(json!({"t":"set","k":"theme","v":"light"}));
                    self.t_ui(json!({"t":"panel","v":"downloads"}));
                    self.t_ui(json!({"t":"adddl","url":"https://github.com/duongnx-lab/d-browser/releases/latest/download/D-Browser-Setup.exe"}));
                    next = true;
                }
            }
            (8, 3) => {
                let done = self.dls.iter().any(|d| !d.sha.is_empty() && !matches!(d.scan, crate::core::av::Scan::No | crate::core::av::Scan::Running));
                if (done && secs(3)) || secs(90) {
                    for d in &self.dls {
                        log(&format!("{}: quét={:?} online={:?} sha={}", d.name, d.scan, d.online, d.sha));
                    }
                    shot(hwnd, "u3-quet");
                    if let Some(d) = self.dls.last_mut() {
                        // giả kết quả xấu để xem giao diện và chốt không cho mở, xoá file
                        d.online = crate::core::online::Online::Rate(28);
                    }
                    self.push_dls();
                    let id = self.dls.last().map(|d| d.id).unwrap_or(0);
                    log(&format!("giả kết quả có mã độc: cho mở={} (cần false)", self.may_open(id)));
                    next = true;
                }
            }
            (8, 4) => {
                if secs(2) {
                    shot(hwnd, "u4-ma-doc");
                    let (id, p) = self.dls.last().map(|d| (d.id, d.path.clone())).unwrap_or_default();
                    self.t_ui(json!({"t":"dl","op":"delfile","id":id}));
                    log(&format!("xoá file: còn trên đĩa={} còn trong danh sách={} (cần false, false)", std::path::Path::new(&p).exists(), self.dls.iter().any(|d| d.id == id)));
                    log("===== xong");
                    self.on_close(true);
                    next = true;
                }
            }
            // ---- vòng 15: xem nhanh, ghi chú, không gian làm việc, màu chủ đề, chế độ nhà phát triển
            (9, 1) => {
                self.cfg.download_dir = dir().join("tai-ve-15").display().to_string();
                let _ = std::fs::create_dir_all(&self.cfg.download_dir);
                for (k, v) in [("startup", json!("restore")), ("theme", json!("light")), ("accent", json!("")), ("dev", json!(false))] {
                    self.t_ui(json!({"t":"set","k":k,"v":v}));
                }
                self.edit_notes(|v| v.clear());
                self.t_nav("https://example.com/");
                next = true;
            }
            (9, 2) => {
                if loaded(20) {
                    log(&format!("không gian: {}", self.spaces_state()));
                    self.t_eval("phủ link kín trang", "(()=>{const a=document.querySelector('a');a.style='position:fixed;inset:0;opacity:.2';window.DAU='con-song';return a.href})()");
                    next = true;
                }
            }
            (9, 3) => {
                if secs(2) {
                    self.t_alt_click();
                    next = true;
                }
            }
            (9, 4) => {
                if secs(12) {
                    self.t_peek("Alt + bấm link (cần có khung, trang dưới ẩn, 1 tab)");
                    shot(hwnd, "x4-xemnhanh");
                    self.t_ui(json!({"t":"panel","v":"downloads"}));
                    next = true;
                }
            }
            (9, 5) => {
                if secs(2) {
                    self.t_peek("  mở thêm bảng bên phải, khung phải hẹp lại");
                    shot(hwnd, "x5-xemnhanh-hep");
                    self.t_ui(json!({"t":"panel","v":""}));
                    log(&format!("  Esc: {} còn khung={} (cần true, false)", self.peek_key(0x1b, false, false), self.peek.is_some()));
                    self.sh.push(Ev::Peek(self.active, "https://www.iana.org/domains".into()));
                    next = true;
                }
            }
            (9, 6) => {
                if secs(10) {
                    self.t_peek("mở lại bằng menu chuột phải");
                    self.t_ui(json!({"t":"peekbeside"}));
                    next = true;
                }
            }
            (9, 7) => {
                if secs(3) {
                    self.t_split("đặt cạnh (cần một cặp, hai tab đều hiện)");
                    shot(hwnd, "x7-datcanh");
                    self.sh.push(Ev::Peek(self.active, "https://vietcombank-xacthuc.com/".into()));
                    next = true;
                }
            }
            (9, 8) => {
                if secs(6) {
                    self.t_state("xem nhanh link giả mạo (cần thành tab có cảnh báo)");
                    self.t_peek("  ");
                    shot(hwnd, "x8-giamao");
                    let a = self.active;
                    self.close_tab(a);
                    let i = self.t_find("example.com");
                    self.select(i);
                    next = true;
                }
            }
            (9, 9) => {
                if secs(2) {
                    let (a, u) = (self.active, "https://example.com/");
                    self.note_selection(a, "This domain is for use in documentation examples", u);
                    self.note_selection(a, "Định mức chi phí quản lý dự án", "https://thuvienphapluat.vn/a");
                    self.t_ui(json!({"t":"notenew"}));
                    let id = self.notes.iter().map(|n| n.id).max().unwrap_or(0);
                    self.t_ui(json!({"t":"noteset","id":id,"text":"Tự gõ: gọi nhà cung cấp"}));
                    log(&format!("ghi chú: {:?}", self.notes));
                    let ids: Vec<u64> = self.notes.iter().map(|n| n.id).collect();
                    self.t_ui(json!({"t":"noteexport","ids":ids}));
                    log(&format!("  file Word: {:?}", std::fs::read_dir(self.dl_dir()).map(|d| d.flatten().map(|f| (f.file_name(), f.metadata().map(|m| m.len()).unwrap_or(0))).collect::<Vec<_>>())));
                    self.t_ui(json!({"t":"panel","v":"notes"}));
                    next = true;
                }
            }
            (9, 10) => {
                if secs(2) {
                    shot(hwnd, "v10-ghichu");
                    let id = self.notes.iter().find(|n| n.url.contains("example.com")).map(|n| n.id).unwrap_or(0);
                    self.t_ui(json!({"t":"noteopen","id":id}));
                    next = true;
                }
            }
            (9, 11) => {
                if secs(8) {
                    self.t_state("mở nguồn của ghi chú");
                    shot(hwnd, "v11-nguon");
                    let a = self.active;
                    self.close_tab(a);
                    self.t_ui(json!({"t":"panel","v":"spaces"}));
                    self.t_tabs("không gian Chung trước khi đổi");
                    self.t_ui(json!({"t":"spacenew","name":"Công trình A","color":2,"tabs":false}));
                    self.t_nav("https://www.iana.org/domains/reserved");
                    next = true;
                }
            }
            (9, 12) => {
                if secs(8) {
                    self.t_tabs("không gian mới");
                    log(&format!("  {}", self.spaces_state()));
                    log(&format!("  menu nút: {:?}", self.space_menu().iter().flatten().map(|m| m.0.to_string()).collect::<Vec<_>>()));
                    log(&format!("  tab ở không gian khác đang ẩn: {:?} (cần toàn false)", self.spaces.tabs().map(|t| self.t_rect(t.host).4).collect::<Vec<_>>()));
                    shot(hwnd, "x12-khonggian");
                    self.new_tab(None, false);
                    self.t_nav("https://example.org/");
                    next = true;
                }
            }
            (9, 13) => {
                if loaded(12) {
                    let a = self.active;
                    log(&format!("  menu tab: {:?}", self.space_items().iter().flatten().map(|m| m.0.to_string()).collect::<Vec<_>>()));
                    self.space_cmd(a, 30_000);
                    self.t_tabs("chuyển example.org sang Chung, ở lại (cần 1 tab iana)");
                    self.t_ui(json!({"t":"panel","v":""}));
                    self.space_cmd(0, 40_000);
                    next = true;
                }
            }
            (9, 14) => {
                if secs(3) {
                    self.t_split("về Chung (cần cặp chia đôi như cũ, thêm example.org)");
                    let i = self.t_find("example.com");
                    self.select(i);
                    self.t_eval("trang không bị nạp lại (cần con-song)", "window.DAU||'da nap lai'");
                    next = true;
                }
            }
            (9, 15) => {
                if secs(2) {
                    self.t_ui(json!({"t":"spacenew","name":"","color":4,"tabs":true}));
                    self.t_tabs("tạo không gian mang theo tab");
                    log(&format!("  {}", self.spaces_state()));
                    self.save_session();
                    self.t_ui(json!({"t":"set","k":"accent","v":"sen"}));
                    self.t_ui(json!({"t":"panel","v":"settings"}));
                    next = true;
                }
            }
            (9, 16) => {
                if secs(2) {
                    shot(hwnd, "x16-mau-sen");
                    self.t_ui(json!({"t":"set","k":"accent","v":"javascript"}));
                    log(&format!("màu sai bị bỏ qua: {:?} (cần sen)", self.cfg.accent));
                    self.t_ui(json!({"t":"set","k":"accent","v":"mat-ong"}));
                    self.t_ui(json!({"t":"set","k":"theme","v":"dark"}));
                    log(&format!("công cụ nhà phát triển khi tắt: {:?} (cần toàn false)", self.t_dev()));
                    self.t_ui(json!({"t":"set","k":"dev","v":true}));
                    log(&format!("  khi bật: {:?} (cần toàn true)", self.t_dev()));
                    next = true;
                }
            }
            (9, 17) => {
                if secs(3) {
                    shot(hwnd, "x17-mau-matong-toi");
                    self.t_ui(json!({"t":"panel","v":""}));
                    set_stage(10);
                    window::RELAUNCH.with(|r| r.set(true));
                    self.on_close(true);
                    next = true;
                }
            }
            (10, 1) => {
                if secs(8) {
                    log(&format!("sau khi mở lại (cần đang ở Không gian 2, màu mat-ong, dev true): {} màu={} dev={}", self.spaces_state(), self.cfg.accent, self.cfg.dev));
                    self.t_split("  các tab");
                    log(&format!("  tab ở không gian khác đã nạp: {} (cần 0)", self.spaces.tabs().filter(|t| t.wv.is_some()).count()));
                    log(&format!("  ghi chú còn {}", super::notes::load().len()));
                    shot(hwnd, "w1-molai");
                    self.space_cmd(0, 40_001);
                    next = true;
                }
            }
            (10, 2) => {
                if secs(8) {
                    self.t_tabs("sang Công trình A (cần iana, đang nạp)");
                    shot(hwnd, "w2-lexa");
                    self.t_ui(json!({"t":"spacedel","id":1}));
                    self.t_ui(json!({"t":"spacedel","id":2}));
                    log(&format!("xoá hết không gian: {}", self.spaces_state()));
                    self.t_tabs("  còn lại Chung");
                    self.t_ui(json!({"t":"set","k":"accent","v":""}));
                    self.t_ui(json!({"t":"set","k":"theme","v":"light"}));
                    self.t_ui(json!({"t":"set","k":"dev","v":false}));
                    next = true;
                }
            }
            (10, 3) => {
                if secs(3) {
                    shot(hwnd, "w3-cuoi");
                    log("===== xong");
                    let _ = std::fs::remove_file(&stage_file);
                    self.on_close(true);
                    next = true;
                }
            }
            // ---- vòng 17: thời tiết, lịch âm, dịch đoạn bôi đen, chế độ nhà phát triển của tiện ích
            (11, 1) => {
                for (k, v) in [("startup", json!("start")), ("theme", json!("light")), ("accent", json!("")), ("dev", json!(false)), ("swx", json!(true)), ("scal", json!(true)), ("to", json!("vi"))] {
                    self.t_ui(json!({"t":"set","k":k,"v":v}));
                }
                self.t_ui(json!({"t":"wxforget"}));
                let a = self.active;
                self.show_start(a);
                // thời tiết và định vị đã đạt ở lần chạy trước, lần này đi thẳng tới phần dịch
                self.t_ui(json!({"t":"wxpick","i":5}));
                self.t_nav("https://example.com/");
                self.test.step = 4;
                next = true;
            }
            (11, 2) => {
                if secs(3) {
                    shot(hwnd, "y2-chua-chon-noi");
                    self.t_ui(json!({"t":"wxpick","i":5}));
                    next = true;
                }
            }
            (11, 3) => {
                if secs(12) {
                    self.t_wx("thời tiết Hải Dương (cần 24 giờ, 8 ngày)");
                    shot(hwnd, "y3-thoitiet");
                    self.t_ui(json!({"t":"set","k":"theme","v":"dark"}));
                    self.t_ui(json!({"t":"wxlocate"}));
                    next = true;
                }
            }
            (11, 4) => {
                if secs(35) {
                    self.t_wx("sau khi định vị");
                    shot(hwnd, "y4-dinhvi");
                    self.t_ui(json!({"t":"set","k":"theme","v":"light"}));
                    self.t_nav("https://example.com/");
                    next = true;
                }
            }
            (11, 5) => {
                if loaded(20) {
                    if let Some(w) = self.cur().and_then(|t| t.wv.clone()) {
                        view::eval_async(&w, "(async()=>{try{return 'Translator' in self?'en>vi '+await Translator.availability({sourceLanguage:'en',targetLanguage:'vi'})+', vi>en '+await Translator.availability({sourceLanguage:'vi',targetLanguage:'en'})+', detector '+('LanguageDetector' in self):'không có'}catch(e){return String(e)}})()", |v| log(&format!("bộ dịch có sẵn trong WebView2: {v}")));
                    }
                    self.t_eval("bôi đen cả trang", "(()=>{const p=document.querySelector('p');p.style='position:fixed;left:0;top:0;right:0;height:140px;margin:0;font-size:24px';getSelection().selectAllChildren(p);return getSelection().toString().length})()");
                    next = true;
                }
            }
            (11, 6) => {
                if secs(2) {
                    self.t_right_click();
                    next = true;
                }
            }
            (11, 7) => {
                if secs(3) {
                    self.sh.push(Ev::Translate("The cost estimate must be approved before construction begins.\n\nSecond paragraph: 15% VAT & fees.".into()));
                    next = true;
                }
            }
            (11, 8) => {
                if secs(8) {
                    self.t_trans("dịch sang tiếng Việt");
                    shot(self.trans_test().0, "z8-dich");
                    if let Some(w) = self.trans_test().3 {
                        view::eval(&w, "(document.body.innerText||'').slice(0,600)+' | rộng '+document.documentElement.scrollWidth+'/'+innerWidth", |v| log(&format!("  chữ trong trang: {v}")));
                    }
                    self.trans_msg(r#"{"t":"lang","v":"ja"}"#);
                    next = true;
                }
            }
            (11, 9) => {
                if secs(5) {
                    self.t_trans("đổi sang tiếng Nhật");
                    log(&format!("  ngôn ngữ đích đã nhớ: {} (cần ja)", self.cfg.to_lang));
                    shot(self.trans_test().0, "z9-nhat");
                    self.trans_msg(r#"{"t":"pin","v":true}"#);
                    unsafe {
                        let _ = SetForegroundWindow(hwnd);
                    }
                    next = true;
                }
            }
            (11, 10) => {
                if secs(2) {
                    self.t_trans("ghim rồi bấm về trình duyệt (cần mở=true)");
                    self.trans_msg(r#"{"t":"pin","v":false}"#);
                    unsafe {
                        let _ = SetForegroundWindow(self.trans_test().0);
                        let _ = SetForegroundWindow(hwnd);
                    }
                    next = true;
                }
            }
            (11, 11) => {
                if secs(2) {
                    self.t_trans("bỏ ghim rồi bấm về trình duyệt (cần mở=false)");
                    self.t_ui(json!({"t":"set","k":"to","v":"vi"}));
                    self.sh.push(Ev::Translate("word ".repeat(1400)));
                    next = true;
                }
            }
            (11, 12) => {
                if secs(8) {
                    let h = self.trans_test().0;
                    self.t_trans("đoạn 7.000 ký tự");
                    shot(h, "z12-dai");
                    self.trans_msg(r#"{"t":"close"}"#);
                    self.t_trans("  đóng");
                    // tiện ích tự viết
                    let d = dir().join("tien-ich-thu");
                    let _ = std::fs::create_dir_all(&d);
                    let _ = std::fs::write(d.join("manifest.json"), r#"{"manifest_version":3,"name":"Thu nghiem","version":"0.1","description":"Tien ich de thu","action":{"default_popup":"p.html"}}"#);
                    let _ = std::fs::write(d.join("p.html"), "<!doctype html><meta charset=utf-8><title>p</title><p>Xin chao 0.1");
                    self.t_ui(json!({"t":"set","k":"dev","v":true}));
                    self.on_ext_ready(crate::core::ext::read(&d).map(Box::new));
                    self.t_ui(json!({"t":"panel","v":"ext"}));
                    self.t_ui(json!({"t":"extadd"}));
                    next = true;
                }
            }
            (11, 13) => {
                if secs(4) {
                    let l = |a: &App| a.exts.iter().map(|x| (x.name.clone(), x.version.clone(), x.id.clone(), x.store)).collect::<Vec<_>>();
                    log(&format!("tiện ích từ thư mục: {:?} lỗi={}", l(self), self.ext_msg));
                    shot(hwnd, "y13-tienich");
                    let d = dir().join("tien-ich-thu");
                    let _ = std::fs::write(d.join("manifest.json"), r#"{"manifest_version":3,"name":"Thu nghiem","version":"0.2","description":"Tien ich de thu","action":{"default_popup":"p.html"}}"#);
                    let id = self.exts.iter().find(|x| x.name == "Thu nghiem").map(|x| x.id.clone()).unwrap_or_default();
                    self.t_ui(json!({"t":"extreload","id":id}));
                    next = true;
                }
            }
            (11, 14) => {
                if secs(4) {
                    log(&format!("sau khi tải lại (cần 0.2): {:?} lỗi={}", self.exts.iter().map(|x| (&x.name, &x.version)).collect::<Vec<_>>(), self.ext_msg));
                    let id = self.exts.iter().find(|x| x.name == "Thu nghiem").map(|x| x.id.clone()).unwrap_or_default();
                    self.t_ui(json!({"t":"extdel","id":id}));
                    self.t_ui(json!({"t":"set","k":"dev","v":false}));
                    next = true;
                }
            }
            (11, 15) => {
                if secs(2) {
                    log(&format!("gỡ rồi còn {} tiện ích, thư mục gốc còn nguyên={}", self.exts.len(), dir().join("tien-ich-thu").join("manifest.json").exists()));
                    log("===== xong");
                    self.on_close(true);
                    next = true;
                }
            }
            // ---- vòng 20: trang mẫu và tìm bằng giọng nói
            (12, 1) => {
                if first {
                    for (k, v) in [("startup", json!("start")), ("theme", json!("light")), ("accent", json!("")), ("swx", json!(true)), ("scal", json!(true))] {
                        self.t_ui(json!({"t":"set","k":k,"v":v}));
                    }
                    self.t_ui(json!({"t":"wxpick","i":5}));
                    let a = self.active;
                    self.show_start(a);
                }
                if secs(14) {
                    log(&format!("trang mẫu: {:?}", self.marks.iter().filter(|b| b.folder.is_empty()).map(|b| &b.title).collect::<Vec<_>>()));
                    log(&format!("biểu tượng (ký tự): {:?}", self.favs.iter().map(|(h, d)| (h, d.len(), d.chars().take(15).collect::<String>())).collect::<Vec<_>>()));
                    shot(hwnd, "v1-trang-mau");
                    self.t_click("#mic");
                    self.test.step = 8;
                    next = true;
                }
            }
            (12, 2) => {
                if secs(2) {
                    let have = self.mic_state();
                    log(&format!("bộ nhận giọng nói đã có sẵn: {have}"));
                    shot(hwnd, "v2-hoi-tai");
                    if !have {
                        self.t_click("#micm .btn");
                    }
                    next = true;
                }
            }
            (12, 3) => {
                if self.mic_state() && secs(2) || secs(600) {
                    log(&format!("tải xong={} sau {} giây", self.mic_state(), el.as_secs()));
                    self.t_ui(json!({"t":"micoff"}));
                    self.load_ui();
                    next = true;
                }
            }
            (12, 4) | (12, 7) => {
                if secs(4) {
                    let n = if self.test.step == 4 { "noi-1.wav" } else { "noi-2.wav" };
                    let p = dir().join(n);
                    log(&format!("cho nghe {n}, có file={}", p.is_file()));
                    unsafe { std::env::set_var("DB_MIC_WAV", &p) };
                    self.t_click("#mic");
                    next = true;
                }
            }
            (12, 5) | (12, 8) => {
                if secs(2) {
                    shot(hwnd, &format!("v{}-dang-nghe", self.test.step));
                    next = true;
                }
            }
            (12, 6) | (12, 9) => {
                if secs(20) {
                    log(&format!("trang đang mở: {}", self.cur().map(|t| t.url.clone()).unwrap_or_default()));
                    shot(hwnd, &format!("v{}-ket-qua", self.test.step));
                    let a = self.active;
                    self.show_start(a);
                    next = true;
                }
            }
            (12, 10) => {
                if secs(4) {
                    log("micro thật của máy:");
                    unsafe { std::env::remove_var("DB_MIC_WAV") };
                    self.t_click("#mic");
                    next = true;
                }
            }
            (12, 11) => {
                if secs(2) && self.test.n == 0 {
                    self.test.n = 1;
                    shot(hwnd, "v11-mic-that");
                }
                if secs(25) {
                    log(&format!("trang đang mở: {}", self.cur().map(|t| t.url.clone()).unwrap_or_default()));
                    shot(hwnd, "u12-cuoi");
                    log("===== xong");
                    self.on_close(true);
                    next = true;
                }
            }
            _ => {}
        }
        let _ = (urls::host(""), PIN, SINTEL, WIKI);
        if next {
            self.test = Test { step: self.test.step + 1, ..Default::default() };
        }
    }
}
