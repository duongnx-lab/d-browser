//! Trạng thái và hành vi của trình duyệt: tab, tải file, tải video, cài đặt.
use super::*;
use super::extras::torrent_dir;
use crate::core::lang::tr;
use crate::core::online::{Checker, Online};
use crate::core::{aria, av, config, ext, marks, net, shield, suggest, tools, urls, video, Bus, CoreEv};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Chiều cao thanh tab + thanh công cụ và bề rộng bảng bên, tính theo pixel CSS (khớp ui/index.html).
const BAR: i32 = 88;
const PANEL: i32 = 380;
const MARKS_BAR: i32 = 34;
const ASK: i32 = 48;
/// Khi tab nằm ở cột bên trái: thanh công cụ lên sát mép trên, cột rộng SIDE hoặc chỉ còn biểu tượng.
const BAR_SIDE: i32 = 46;
const SIDE: i32 = 232;
const SIDE_ICONS: i32 = 52;
/// Bảng rộng hơn khi đang hiện cửa sổ của tiện ích; HEAD là chiều cao dòng tiêu đề bảng.
const PANEL_EXT: i32 = 440;
const HEAD: i32 = 54;
const SMALL_FILE: i64 = 2 << 20;

#[derive(Clone, PartialEq)]
pub(super) enum Show {
    Web,
    NewTab,
    HttpWarn(String),
    Scam(String),
    Crash,
}

pub(super) struct Tab {
    pub(super) id: u32,
    pub(super) host: HWND,
    pub(super) ctl: Option<ICoreWebView2Controller>,
    pub(super) wv: Option<ICoreWebView2>,
    pub(super) creating: bool,
    pub(super) url: String,
    pub(super) title: String,
    pub(super) icon: String,
    pub(super) loading: bool,
    pub(super) show: Show,
    /// URL http:// gốc và thời điểm vừa được nâng lên https.
    pub(super) upgraded: Option<(String, Instant)>,
    pub(super) from_popup: bool,
    /// Trang web đang được giữ bên dưới trang khởi động.
    pub(super) parked: bool,
    pub(super) group: u32,
    pub(super) reader: bool,
    pub(super) readable: bool,
    pub(super) zoom_hold: Instant,
    pub(super) pinned: bool,
    pub(super) muted: bool,
    pub(super) audio: bool,
    /// Từ lúc nào tab không được xem.
    pub(super) hidden: Instant,
    pub(super) up_log: Vec<(String, Instant)>,
    pub(super) collect_at: Vec<Instant>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum St {
    Active,
    Post,
    Paused,
    Done,
    Error,
    Meta,
    Pick,
    Seed,
}

pub(super) enum Kind {
    /// `loaded` = false: file do phiên trước để lại, chưa nạp vào aria2.
    Aria { loaded: bool },
    Native(ICoreWebView2DownloadOperation),
    Video(video::Handle, video::Want),
    /// `src`: link magnet hoặc đường dẫn bản sao file .torrent.
    Torrent { loaded: bool, src: String, select: Option<Vec<u32>> },
}

pub(super) struct Dl {
    pub(super) id: u32,
    pub(super) kind: Kind,
    pub(super) name: String,
    pub(super) path: String,
    pub(super) dir: String,
    pub(super) url: String,
    pub(super) referer: String,
    pub(super) total: u64,
    pub(super) done: u64,
    pub(super) speed: u64,
    pub(super) conns: u32,
    pub(super) map: Vec<u8>,
    pub(super) st: St,
    pub(super) error: String,
    pub(super) seen: (u64, Instant),
    pub(super) bt: Option<aria::Bt>,
    /// File .torrent nhận tạm: xong thì mở thành lượt tải rồi xoá.
    pub(super) grab: bool,
    pub(super) scan: av::Scan,
    pub(super) online: Online,
    /// Mã băm SHA-256, có sau khi tra cứu online.
    pub(super) sha: String,
}

pub struct App {
    pub sh: Rc<Shared>,
    pub cfg: config::Settings,
    pub fullscreen: bool,
    pub(super) ui_host: HWND,
    pub(super) ui: Option<(ICoreWebView2Controller, ICoreWebView2)>,
    pub(super) ui_ready: bool,
    pub(super) svc_host: HWND,
    pub(super) svc: Option<(ICoreWebView2Controller, ICoreWebView2)>,
    pub(super) exts: Vec<ext::Ext>,
    pub(super) ext_objs: HashMap<String, ICoreWebView2BrowserExtension>,
    /// Tiện ích đang chờ người dùng đồng ý quyền.
    pub(super) ext_ask: Option<Box<ext::Ext>>,
    pub(super) ext_msg: Value,
    pub(super) ext_updates: Vec<ext::Ext>,
    pub(super) ext_open: Option<String>,
    pub(super) shim: Rc<RefCell<String>>,
    pub(super) updating: bool,
    pub(super) running: crate::core::session::Session,
    pub(super) launch: crate::core::launch::Launch,
    pub(super) locked: bool,
    pub(super) gate: crate::core::guard::Gate,
    pub(super) asks: Vec<secure::Ask>,
    /// Link nhận được lúc đang khoá, mở sau khi mở khoá.
    pub(super) pending_links: Vec<String>,
    pub(super) env_tries: u32,
    pub(super) capturing: Option<Instant>,
    /// Bản D-Browser mới đang chờ cài.
    pub(super) spaces: super::spaces::Spaces,
    pub(super) peek: Option<super::peek::Peek>,
    pub(super) trans: super::trans::Trans,
    pub(super) wx: super::weather::Wx,
    pub(super) mic: super::voice::Mic,
    pub(super) notes: Vec<crate::core::notes::Note>,
    pub(super) av: av::Scanner,
    pub(super) checker: Checker,
    pub(super) vt_key: bool,
    pub(super) sugg: suggest::Suggester,
    /// Gợi ý từ khoá vừa nhận: (nội dung gõ, các gợi ý).
    pub(super) sug_web: (String, Vec<String>),
    pub(super) phone: super::share::Phone,
    pub(super) newer: Option<crate::core::selfup::Ready>,
    pub(super) hist: Option<Box<crate::core::history::History>>,
    pub(super) session: Option<crate::core::session::Session>,
    /// Mở bằng "Cửa sổ mới": bắt đầu trống, không khôi phục tab.
    pub(super) fresh_window: bool,
    /// Đẩy trang xuống bao nhiêu pixel CSS để nhường chỗ cho danh sách gợi ý.
    pub(super) drop: i32,
    pub(super) is_default: bool,
    pub(super) manual: bool,
    pub(super) tabs: Vec<Tab>,
    pub(super) active: u32,
    pub(super) next: u32,
    pub(super) closed: Vec<String>,
    pub(super) marks: Vec<marks::Bookmark>,
    pub(super) panel: String,
    pub(super) groups: Vec<crate::core::groups::Group>,
    pub(super) next_group: u32,
    pub(super) pairs: Vec<crate::core::split::Pair>,
    /// Trang tự bật toàn màn hình (xem video): chỉ hiện riêng trang đó.
    pub(super) solo: bool,
    pub(super) side: Vec<multi::SideWeb>,
    pub(super) side_open: String,
    /// Vị trí các nửa màn hình đã báo cho khung giao diện.
    pub(super) geo: String,
    /// Nhóm đang sửa trong bảng bên.
    pub(super) gedit: u32,
    pub(super) bk_file: Option<Vec<u8>>,
    pub(super) bk: Option<Box<crate::core::backup::Data>>,
    /// Thông báo cần hiện sau khi khung giao diện nạp lại.
    pub(super) after_ui: Option<String>,
    pub(super) zooms: crate::core::zoom::Zooms,
    pub(super) favs: crate::core::start::Icons,
    pub(super) dls: Vec<Dl>,
    pub(super) waiting: HashMap<u32, DownloadReq>,
    pub(super) native_once: HashSet<String>,
    pub(super) aria: Option<aria::Aria>,
    pub(super) bus: Bus,
    pub(super) rx: Receiver<CoreEv>,
    pub(super) video: Value,
    pub(super) installing: Value,
    pub(super) shield_time: u64,
    pub(super) held: Vec<(u32, String)>,
    pub(super) started: Instant,
    pub(super) start_urls: Vec<String>,
    pub(super) asked_close: bool,
    pub(super) closing: bool,
    pub destroy: bool,
    #[cfg(feature = "selftest")]
    pub(super) test: selftest::Test,
}

/// Ctrl cùng phím + / - / 0, cả hàng phím số bên phải.
fn zoom_key(vk: u32) -> Option<i64> {
    match VIRTUAL_KEY(vk as u16) {
        VK_OEM_PLUS | VK_ADD => Some(1),
        VK_OEM_MINUS | VK_SUBTRACT => Some(-1),
        VK_0 | VK_NUMPAD0 => Some(0),
        _ => None,
    }
}

pub fn is_shortcut(vk: u32, ctrl: bool, shift: bool, alt: bool, chrome: bool) -> bool {
    let c = char::from_u32(vk).unwrap_or('\0');
    match (ctrl, alt) {
        (true, false) => {
            vk == VK_TAB.0 as u32
                || matches!(c, 'T' | 'W' | 'N')
                || (shift && matches!(c, 'B' | 'O'))
                || (!shift && (matches!(c, 'L' | 'J' | 'D' | 'H') || ('1'..='9').contains(&c)))
                || (shift && vk == VK_DELETE.0 as u32)
                || zoom_key(vk).is_some()
                || (chrome && c == 'R')
        }
        (false, true) => c == 'D' || vk == VK_HOME.0 as u32 || (chrome && (vk == VK_LEFT.0 as u32 || vk == VK_RIGHT.0 as u32)),
        (false, false) => vk == VK_F8.0 as u32 || vk == VK_F11.0 as u32 || vk == VK_F9.0 as u32 || vk == VK_F6.0 as u32 || (chrome && vk == VK_F5.0 as u32),
        _ => false,
    }
}

pub fn unique(dir: &Path, name: &str) -> PathBuf {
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

pub fn shell(verb_file: &str, params: Option<&str>) {
    let (f, p) = (hs(verb_file), params.map(hs));
    unsafe {
        ShellExecuteW(None, w!("open"), &f, p.as_ref().map(|x| PCWSTR(x.as_ptr())).unwrap_or(PCWSTR::null()), None, SW_SHOWNORMAL);
    }
}

pub fn spawn_self(args: &[&str]) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(args).spawn();
    }
}

impl App {
    pub fn new(sh: Rc<Shared>, ui_host: HWND, cfg: config::Settings, bus: Bus, rx: Receiver<CoreEv>, start_urls: Vec<String>, running: crate::core::session::Session, launch: crate::core::launch::Launch) -> Self {
        let locked = !cfg.lock.is_empty();
        *sh.perms.borrow_mut() = secure::load_perms();
        let dir = config::data_dir();
        *sh.theme.borrow_mut() = cfg.theme.clone();
        sh.adblock.set(cfg.adblock);
        sh.https_first.set(cfg.https_first);
        sh.video_button.set(cfg.video_button);
        sh.save_passwords.set(cfg.save_passwords);
        sh.save_forms.set(cfg.save_forms);
        *sh.off.borrow_mut() = cfg.adblock_off.iter().cloned().collect();
        sh.hide_cookies.set(cfg.cookies);
        sh.clean_links.set(cfg.clean_links);
        sh.scam_on.set(cfg.scam);
        sh.dev.set(cfg.dev);
        *sh.trusted.borrow_mut() = cfg.trusted.iter().cloned().collect();
        shield::start(dir.join("shield"), bus.clone(), false);
        crate::core::scam::start(dir.join("scam.bin"), bus.clone());
        let (bus2, key) = (bus.clone(), super::safety::load_key());
        let (scanner, sugg) = (av::Scanner::start(bus.clone(), super::safety::other_av), suggest::Suggester::start(bus.clone()));
        let mut a = App {
            groups: vec![], next_group: 0, pairs: vec![], solo: false, side: vec![], side_open: String::new(), geo: String::new(), gedit: 0, bk_file: None, bk: None, after_ui: None,
            zooms: crate::core::zoom::Zooms::open(dir.join("zoom.json"), sh.private.get()),
            favs: start::load_icons(),
            marks: config::load(&pages::marks_path()),
            aria: Some(aria::Aria::new(bus.clone())),
            sh, cfg, ui_host, bus, rx, start_urls,
            svc_host: HWND::default(), svc: None, exts: vec![], ext_objs: HashMap::new(), ext_ask: None, ext_msg: Value::Null, ext_updates: vec![], ext_open: None,
            shim: Rc::default(), updating: false, running, launch, locked, gate: Default::default(), asks: vec![], pending_links: vec![], env_tries: 0, capturing: None, newer: None, phone: Default::default(), sug_web: Default::default(), spaces: Default::default(), peek: None, trans: Default::default(), wx: Default::default(), mic: Default::default(), notes: vec![], av: scanner, sugg, vt_key: !key.is_empty(), checker: Checker::start(bus2, key), manual: false, hist: None, session: None, fresh_window: false, drop: 0, is_default: false,
            fullscreen: false, ui: None, ui_ready: false, tabs: vec![], active: 0, next: 1, closed: vec![],
            panel: String::new(), dls: vec![], waiting: HashMap::new(), native_once: HashSet::new(),
            video: Value::Null, installing: json!({}), shield_time: 0, held: vec![], started: Instant::now(),
            asked_close: false, closing: false, destroy: false,
            #[cfg(feature = "selftest")]
            test: Default::default(),
        };
        if !a.sh.private.get() {
            a.session = Some(crate::core::session::Session::new(dir.join("sessions")));
            a.load_history();
            a.load_unfinished();
        }
        a
    }

    // ------------------------------------------------------------------ vòng lặp

    pub fn drain_core(&mut self) {
        while let Ok(e) = self.rx.try_recv() {
            self.on_core(e);
        }
    }

    pub fn flush(&mut self) {
        if self.ui_ready && self.sh.dirty.replace(false) {
            self.arrange_tabs(0);
            self.sweep_groups();
            self.push_state();
        }
    }

    fn dirty(&self) {
        self.sh.dirty.set(true);
    }

    pub(super) fn post(&self, v: Value) {
        if let (Some((_, wv)), true) = (&self.ui, self.ui_ready) {
            unsafe {
                let _ = wv.PostWebMessageAsJson(&hs(&v.to_string()));
            }
        }
    }

    pub(super) fn toast(&self, text: &str) {
        #[cfg(feature = "selftest")]
        selftest::log(&format!("  (thông báo: {text})"));
        self.post(json!({"t":"toast","text":text}));
    }

    pub(super) fn push_state(&self) {
        let t = self.cur();
        let url = t.map(|t| t.url.clone()).unwrap_or_default();
        let (mut back, mut fwd) = (false, false);
        if let Some(wv) = t.and_then(|t| t.wv.as_ref()) {
            unsafe {
                back = gb(|p| wv.CanGoBack(p));
                fwd = gb(|p| wv.CanGoForward(p));
            }
        }
        if t.is_some_and(|t| t.parked) {
            (back, fwd) = (true, false);
        }
        let blocked = self.sh.pages.borrow().get(&self.active).map(|p| p.blocked).unwrap_or(0);
        let s = &self.cfg;
        let mut st = json!({
            "t": "state",
            "tabs": self.tabs.iter().map(|t| json!({"id":t.id,"title":t.title,"loading":t.loading,"url":t.url,"pin":t.pinned,"mute":t.muted,"g":t.group,"audio":t.audio,"asleep":t.wv.is_none() && !t.creating && !t.url.is_empty() && t.show == Show::Web})).collect::<Vec<_>>(),
            "active": self.active, "url": url, "back": back, "fwd": fwd,
            "show": match t.map(|t| &t.show) { Some(Show::Web) => "web", Some(Show::HttpWarn(_)) => "httpwarn", Some(Show::Scam(_)) => "scam", Some(Show::Crash) => "crash", _ => "newtab" },
            "warnHost": match t.map(|t| &t.show) { Some(Show::HttpWarn(u) | Show::Scam(u)) => urls::host(u), _ => String::new() },
            "marked": self.marks.iter().any(|m| m.url == url), "marks": self.marks,
            "blocked": blocked, "blockedTotal": self.sh.blocked_total.get(),
            "site": site(&url), "siteOff": self.sh.off.borrow().contains(&site(&url)),
            "shieldReady": self.sh.shield.borrow().is_some(), "shieldTime": self.shield_time,
            "private": self.sh.private.get(), "panel": self.panel, "sharing": self.phone.srv.is_some(),
            "maximized": unsafe { IsZoomed(self.sh.hwnd.get()).as_bool() }, "fullscreen": self.fullscreen,
            "video": self.video, "installing": self.installing,
            "tools": tools::TOOLS.iter().map(|t| (t.name.to_string(), json!(tools::find(t.name).is_some()))).collect::<serde_json::Map<_,_>>(),
            "engines": urls::ENGINES.iter().map(|e| json!([e.0, e.1])).collect::<Vec<_>>(),
            "cfg": {"engine":s.engine,"dir":s.download_dir,"adblock":s.adblock,"https":s.https_first,"clear":s.clear_on_exit,"accel":s.accelerate,"conns":s.connections,"pw":s.save_passwords,"forms":s.save_forms,"seed":s.seed,"history":s.history,"bar":s.bar,"lang":s.lang,"sleep":s.sleep,"vbtn":s.video_button},
            "translated": crate::core::translate::original(&url).is_some(),
            "langs": crate::core::translate::LANGS.iter().map(|l| json!([l.0, l.1, l.2])).collect::<Vec<_>>(),
            "isDefault": self.is_default,
            "version": env!("CARGO_PKG_VERSION"),
        });
        if let (Some(a), Value::Object(b)) = (st.as_object_mut(), self.extra_state(&url)) {
            a.extend(b);
        }
        if let (Some(a), Value::Object(b)) = (st.as_object_mut(), self.work_state()) {
            a.extend(b);
        }
        if let (Some(a), Value::Object(b)) = (st.as_object_mut(), self.multi_state(&url)) {
            a.extend(b);
        }
        if let (Some(a), Value::Object(b)) = (st.as_object_mut(), self.start_state()) {
            a.extend(b);
        }
        if let (Some(a), Value::Object(b)) = (st.as_object_mut(), self.secure_state(&url)) {
            a.extend(b);
        }
        self.post(st);
    }

    pub(super) fn push_dls(&self) {
        self.post(json!({"t":"dls","items": self.dls.iter().rev().filter(|d| !d.grab).map(|d| json!({
            "id": d.id, "name": d.name, "url": urls::host(&d.url), "total": d.total, "done": d.done, "speed": d.speed, "conns": d.conns, "map": d.map,
            "error": d.error, "ol": d.online.json(), "sha": !d.sha.is_empty(), "scan": d.scan.code(), "threat": match &d.scan { av::Scan::Bad(n) | av::Scan::Passed(n) => n.as_str(), _ => "" }, "kind": match d.kind { Kind::Aria{..} => "aria", Kind::Native(_) => "native", Kind::Video(..) => "video", Kind::Torrent{..} => "torrent" },
            "bt": d.bt.as_ref().map(|b| json!({"seeders":b.seeders,"up":b.upload,"n":b.files.iter().filter(|f| f.3).count(),
                "files": if d.st == St::Pick { b.files.iter().take(3000).map(|f| json!([f.0, f.1, f.2])).collect() } else { vec![] }})),
            "st": match d.st { St::Meta => "meta", St::Pick => "pick", St::Seed => "seed", St::Active => "active", St::Post => "post", St::Paused => "paused", St::Done => "done", St::Error => "error" },
        })).collect::<Vec<_>>()}));
    }

    pub fn handle(&mut self, e: Ev) {
        let Some(e) = self.on_side(e) else { return };
        // Trang web đang được giữ dưới trang khởi động không được tự nhảy lên hay đổi tiêu đề tab
        if let Ev::NavStart(id, _) | Ev::NavDone { id, .. } | Ev::Source(id, _) | Ev::Title(id, _) | Ev::Icon(id, _) | Ev::Upgrade { id, .. } | Ev::Clean(id, _) | Ev::Scam(id, _) = &e {
            let id = *id;
            if self.tab(id).is_some_and(|t| t.parked) {
                return;
            }
        }
        match e {
            Ev::Env(Some(env)) => {
                *self.sh.env.borrow_mut() = Some(env.clone());
                let s = self.sh.clone();
                let done = webview2_com::CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |_, c| {
                    match c {
                        Some(c) => s.push(Ev::UiView(c)),
                        None => s.push(Ev::Env(None)),
                    }
                    Ok(())
                }));
                // Giao diện nằm ở hồ sơ riêng nên tiện ích không nhìn thấy và không chạm vào được
                if view::controller(&env, self.ui_host, self.sh.private.get(), Some("ui"), &done).is_err() {
                    self.fatal();
                }
            }
            Ev::Env(None) => self.fatal(),
            Ev::UiView(c) => {
                if self.setup_ui(c).is_err() {
                    self.fatal();
                }
            }
            Ev::SvcView(c) => self.setup_svc(c),
            Ev::ExtList(list) => self.on_ext_list(list),
            Ev::ExtAdded { ext, obj, error } => self.on_ext_added(*ext, obj, error),
            Ev::ExtClose => self.ext_close(),
            Ev::Captured(p, shot) => self.on_captured(p, shot),
            Ev::Toast(m) => self.toast(m),
            Ev::Audio(id, on) => {
                if let Some(t) = self.tab(id) {
                    t.audio = on;
                }
                self.dirty();
            }
            Ev::Readable(id, v) => {
                if let Some(t) = self.tab(id) {
                    t.readable = v;
                }
                self.dirty();
            }
            Ev::Reader(id, v) => self.on_reader(id, v),
            Ev::Zoom(id) => self.on_zoom(id),
            Ev::Sleep(id) => self.sleep_tab(id),
            Ev::TabCmd(id, c) => self.tab_cmd(id, c),
            Ev::VideoButton(id) => {
                if id == self.active {
                    self.video_button();
                }
            }
            Ev::Ask(a) => self.on_ask(a),
            Ev::External(v) if self.locked => self.pending_links.extend(v),
            Ev::External(v) => self.open_external(v),
            Ev::Magnet(m) => self.add_magnet(&m),
            Ev::OpenUrl(u) => self.open(&u, false),
            Ev::Peek(id, u) => self.peek_open(id, u),
            Ev::PeekShot(id, u, b) => self.on_peek_shot(id, u, b),
            Ev::NoteAdd(id, t, u) => self.note_selection(id, &t, &u),
            Ev::Translate(t) => self.trans_open(&t),
            Ev::TransView(c) => self.trans_view(c),
            Ev::TransMsg(m) => self.trans_msg(&m),
            Ev::TransWeb(c) => self.trans_web(c),
            Ev::TransDone(ok) => self.trans_done(ok),
            Ev::TransClose => self.trans_msg(r#"{"t":"close"}"#),
            Ev::TransBlur => self.trans_blur(),
            Ev::UiFiles(v) if !self.locked && !v.is_empty() => self.phone_send(v),
            Ev::UiFiles(_) => {}
            Ev::UiMsg(m) => {
                if let Ok(v) = serde_json::from_str::<Value>(&m) {
                    self.on_ui(&v);
                }
            }
            Ev::TabView(id, ctl, after) => self.tab_ready(id, ctl, after),
            Ev::Focus(id) => self.on_focus(id),
            e @ (Ev::LinkBeside(..) | Ev::LinkCopy(_)) => self.on_link(e),
            Ev::Clean(id, to) => {
                let Some(t) = self.tab(id) else { return };
                t.loading = true;
                if let Some(wv) = &t.wv {
                    unsafe {
                        let _ = wv.Navigate(&hs(&to));
                    }
                }
                self.dirty();
            }
            Ev::Scam(id, url) => self.warn(id, url, Show::Scam),
            Ev::Upgrade { id, from, to } => {
                let Some(t) = self.tab(id) else { return };
                let host = urls::host(&from);
                t.up_log.retain(|x| x.1.elapsed() < Duration::from_secs(20));
                // Trang https lại đẩy ngược về http cùng máy chủ (bằng chuyển hướng hoặc script)
                // nghĩa là không hỗ trợ HTTPS thật sự: hỏi người dùng thay vì lặp mãi
                let again = t.upgraded.as_ref().is_some_and(|(u, _)| urls::host(u) == host) || t.up_log.iter().filter(|x| x.0 == from).count() >= 2;
                if again {
                    return self.warn(id, from, Show::HttpWarn);
                }
                t.up_log.push((from.clone(), Instant::now()));
                t.upgraded = Some((from, Instant::now()));
                t.loading = true;
                if let Some(wv) = t.wv.clone() {
                    unsafe {
                        let _ = wv.Navigate(&hs(&to));
                    }
                }
                self.dirty();
            }
            Ev::Committed(id) => {
                self.drop_asks(id);
                if let Some(t) = self.tab(id) {
                    t.upgraded = None;
                    (t.reader, t.readable) = (false, false);
                }
                if id == self.active && self.panel == "reader" {
                    self.panel.clear();
                    self.layout();
                }
                self.apply_zoom(id);
            }
            Ev::NavStart(id, url) => {
                let Some(t) = self.tab(id) else { return };
                if let Show::HttpWarn(u) = &t.show {
                    // trang báo lỗi nằm dưới tự thử lại: vẫn giữ màn hình cảnh báo
                    if urls::upgrade(u).as_deref() == Some(url.as_str()) {
                        return;
                    }
                }
                t.loading = true;
                t.collect_at.clear();
                if urls::is_web(&url) || url.starts_with("chrome-extension://") {
                    t.url = url;
                }
                if t.show != Show::Web {
                    t.show = Show::Web;
                    self.layout();
                }
                self.dirty();
            }
            Ev::NavDone { id, nav, ok, status } => {
                // Bỏ qua kết quả của lượt cũ đã bị thay thế
                if self.sh.pages.borrow().get(&id).is_none_or(|p| p.nav != nav) {
                    return;
                }
                let Some(t) = self.tab(id) else { return };
                if matches!(t.show, Show::HttpWarn(_) | Show::Scam(_)) {
                    return;
                }
                t.loading = false;
                if ok {
                    self.check_reader(id);
                    self.visit(id);
                }
                let Some(t) = self.tab(id) else { return };
                let up = t.upgraded.take();
                let now = Instant::now();
                t.collect_at = [1500, 4000, 9000].map(|m| now + Duration::from_millis(m)).to_vec();
                if let Some(wv) = t.wv.clone() {
                    // 9 = ConnectionAborted, 14 = OperationCanceled: bấm dừng, hoặc link chuyển thành tải file
                    if !ok && matches!(status, 9 | 14) {
                        let src = gs(|p| unsafe { wv.Source(p) });
                        t.url = if urls::is_web(&src) || src.starts_with("chrome-extension://") { src } else { String::new() };
                        if t.url.is_empty() && !t.from_popup {
                            t.show = Show::NewTab;
                            self.layout();
                        }
                    } else if !ok && matches!(status, 1 | 2 | 4..=8 | 10 | 12 | 15 | 16) {
                        // Chỉ các lỗi chứng chỉ / kết nối. Lỗi HTTP như 404 có mã 0 và nghĩa là HTTPS vẫn chạy tốt.
                        if let Some((from, _)) = up {
                            self.warn(id, from, Show::HttpWarn);
                        }
                    }
                }
                self.dirty();
            }
            Ev::Source(id, url) => {
                if let Some(t) = self.tab(id) {
                    if urls::is_web(&url) || url.starts_with("chrome-extension://") {
                        t.url = url;
                    }
                }
                self.dirty();
            }
            Ev::Collect(id) => {
                if let Some(wv) = self.tab(id).and_then(|t| t.wv.clone()) {
                    view::collect(&self.sh, id, &wv);
                }
            }
            Ev::SideWide(..) => {}
            Ev::History => self.dirty(),
            Ev::Title(id, title) => {
                if let Some(t) = self.tab(id) {
                    t.title = title.chars().take(200).collect();
                }
                self.set_title();
                self.dirty();
            }
            Ev::Icon(id, data) => {
                if let Some(t) = self.tab(id) {
                    t.icon = data.clone();
                }
                self.on_icon(id, &data);
                self.post(json!({"t":"icon","id":id,"data":data}));
            }
            Ev::Full(id, on) => {
                if on && self.is_peek(id) {
                    self.peek_keep(false);
                }
                if id == self.active {
                    self.solo = on;
                    self.set_fullscreen(on);
                    self.layout();
                }
            }
            Ev::Popup { opener, args, deferral, background } => {
                if self.is_peek(opener) {
                    self.peek_keep(false);
                }
                let id = self.new_tab(Some(opener), background);
                if let Some(t) = self.tab(id) {
                    t.show = Show::Web;
                    t.creating = true;
                    t.from_popup = true;
                    t.loading = true;
                    let host = t.host;
                    view::create(&self.sh, host, id, After::Popup(args, deferral));
                }
                self.layout();
            }
            Ev::PopupBlocked(url) => self.post(json!({"t":"popup","url": url, "host": urls::host(&url)})),
            Ev::CloseTab(id) => self.close_tab(id),
            Ev::Crash(id) => {
                if let Some(t) = self.tab(id) {
                    t.show = Show::Crash;
                    t.loading = false;
                }
                self.peek_check();
                self.layout();
                self.dirty();
            }
            Ev::BrowserDead => {
                self.save();
                let args: &[&str] = if self.sh.private.get() { &["--private"] } else { &[] };
                // chỉ tự mở lại nếu đã chạy ổn được một lúc, tránh lặp vô hạn
                if self.started.elapsed() > Duration::from_secs(30) {
                    spawn_self(args);
                } else {
                    self.message("Nhân WebView2 đã dừng đột ngột. Hãy mở lại D-Browser.");
                }
                self.destroy = true;
            }
            Ev::Download(r) => self.on_download(*r),
            Ev::Cookies { header, netscape, what } => self.on_cookies(header, netscape, what),
            Ev::Key { vk, ctrl, shift, alt, repeat } => self.on_key(vk, ctrl, shift, alt, repeat),
            Ev::Layout => {
                self.layout();
                self.dirty();
            }
            Ev::Tick => self.tick(),
            Ev::CloseRequested => self.on_close(false),
            Ev::Cleared { quit, what } => {
                if quit {
                    self.destroy = true;
                } else {
                    self.toast(what);
                }
            }
        }
    }

    fn message(&self, s: &str) {
        unsafe {
            MessageBoxW(Some(self.sh.hwnd.get()), &hs(&tr(s)), w!("D-Browser"), MB_OK | MB_ICONWARNING);
        }
    }

    fn fatal(&mut self) {
        if self.retry_env() {
            return;
        }
        self.message("Không khởi động được WebView2 Runtime.\n\nWindows 11 có sẵn thành phần này; Windows 10 có thể cần cài thêm. Trang tải của Microsoft sẽ được mở ngay sau đây (chọn Evergreen Bootstrapper).\n\nNếu vừa cập nhật D-Browser, hãy đóng hết các cửa sổ D-Browser bản cũ rồi mở lại.");
        shell("https://developer.microsoft.com/microsoft-edge/webview2/", None);
        self.destroy = true;
    }

    // ------------------------------------------------------------------ khung giao diện

    fn setup_ui(&mut self, c: ICoreWebView2Controller) -> windows::core::Result<()> {
        unsafe {
            let wv = c.CoreWebView2()?;
            let st = wv.Settings()?;
            st.SetAreDevToolsEnabled(false)?;
            st.SetIsStatusBarEnabled(false)?;
            st.SetIsZoomControlEnabled(false)?;
            st.SetAreHostObjectsAllowed(false)?;
            if let Ok(s) = st.cast::<ICoreWebView2Settings3>() {
                s.SetAreBrowserAcceleratorKeysEnabled(false)?;
            }
            if let Ok(s) = st.cast::<ICoreWebView2Settings4>() {
                s.SetIsGeneralAutofillEnabled(false)?;
            }
            // có menu chuột phải để cắt, chép, dán ở các ô nhập; bản WebView2 quá cũ thì tắt hẳn
            st.SetAreDefaultContextMenusEnabled(super::safety::field_menu(&self.sh, &wv).is_ok())?;
            view::keys(&self.sh, &c, true)?;
            let mut tk = 0;
            let s = self.sh.clone();
            wv.add_WebMessageReceived(
                &webview2_com::WebMessageReceivedEventHandler::create(Box::new(move |_, a| {
                    if let Some(a) = a {
                        let m = gs(|p| a.WebMessageAsJson(p));
                        if m.contains("\"shdrop\"") {
                            s.push(Ev::UiFiles(super::share::dropped(&a)));
                        }
                        s.push(Ev::UiMsg(m));
                    }
                    Ok(())
                })),
                &mut tk,
            )?;
            // Khung giao diện chỉ được nạp nội dung nhúng sẵn, mỗi lần do load_ui() cho phép, không đi đâu khác.
            let s = self.sh.clone();
            wv.add_NavigationStarting(
                &webview2_com::NavigationStartingEventHandler::create(Box::new(move |_, a| {
                    if let Some(a) = a {
                        a.SetCancel(!s.ui_load.replace(false))?;
                    }
                    Ok(())
                })),
                &mut tk,
            )?;
            wv.add_NewWindowRequested(
                &webview2_com::NewWindowRequestedEventHandler::create(Box::new(|_, a| a.map(|a| a.SetHandled(true)).unwrap_or(Ok(())))),
                &mut tk,
            )?;
            start::scheme(&wv, &self.cfg.theme);
            c.SetIsVisible(true)?;
            self.ui = Some((c, wv));
        }
        self.load_ui();
        self.layout();
        Ok(())
    }

    fn scale(&self) -> f64 {
        unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(self.sh.hwnd.get()) as f64 / 96.0 }
    }

    pub fn layout(&mut self) {
        let hwnd = self.sh.hwnd.get();
        let mut r = RECT::default();
        unsafe {
            if IsIconic(hwnd).as_bool() || GetClientRect(hwnd, &mut r).is_err() {
                return;
            }
        }
        let k = self.scale();
        let px = |v: i32| (v as f64 * k).round() as i32;
        let (w, h) = (r.right, r.bottom);
        let gap = window::top_gap(hwnd, self.fullscreen);
        place(self.ui_host, 0, gap, w, h - gap, HWND_BOTTOM);
        if let Some((c, _)) = &self.ui {
            unsafe {
                let _ = c.SetBounds(RECT { left: 0, top: 0, right: w, bottom: h - gap });
            }
        }
        let side = match self.cfg.tabs_at.as_str() { "side" => SIDE, "icons" => SIDE_ICONS, _ => 0 };
        let left = if self.fullscreen { 0 } else { px(side) };
        let bar = px(if side > 0 { BAR_SIDE } else { BAR } + if self.cfg.bar { MARKS_BAR } else { 0 });
        // từ phải sang trái: dải biểu tượng, rồi bảng của D-Browser hoặc trang ở thanh bên, rồi tới trang web
        let edge = w - if self.rail_on() { px(multi::RAIL) } else { 0 };
        let side_id = self.side_now().map(|s| s.id);
        let taken = if self.fullscreen {
            0
        } else if !self.panel.is_empty() {
            px(if self.ext_open.is_some() { PANEL_EXT } else { PANEL })
        } else if side_id.is_some() {
            px(self.cfg.side_w).min(edge - left - px(300)).max(px(280))
        } else {
            0
        };
        let (top, right) = (if self.fullscreen { 0 } else { gap + bar }, edge - taken);
        // dải hỏi quyền nằm giữa thanh công cụ và trang
        let top = if self.fullscreen || self.cur_ask().is_none() { top } else { top + px(ASK) };
        if let Some((c, _)) = &self.svc {
            let vis = !self.locked && self.ext_open.is_some() && self.panel == "ext" && !self.fullscreen;
            let r = RECT { left: 0, top: 0, right: (edge - right - 1).max(0), bottom: (h - top - px(HEAD)).max(0) };
            if vis {
                place(self.svc_host, right + 1, top + px(HEAD), r.right, r.bottom, HWND_TOP);
            }
            unsafe {
                if vis {
                    let _ = c.SetBounds(r);
                }
                let _ = c.SetIsVisible(vis);
                let _ = ShowWindow(self.svc_host, if vis { SW_SHOWNA } else { SW_HIDE });
            }
        }
        for s in &self.side {
            let vis = side_id == Some(s.id) && s.ctl.is_some();
            let (x, sw, y) = (right + px(5), taken - px(5), top + px(multi::SIDE_HEAD));
            if vis {
                place(s.host, x, y, sw, h - y, HWND_TOP);
            }
            unsafe {
                if let Some(c) = &s.ctl {
                    if vis {
                        let _ = c.SetBounds(RECT { left: 0, top: 0, right: sw, bottom: (h - y).max(0) });
                    }
                    let _ = c.SetIsVisible(vis);
                }
                let _ = ShowWindow(s.host, if vis { SW_SHOWNA } else { SW_HIDE });
            }
        }
        // chia đôi: mỗi nửa lùi vào một chút để khung giao diện vẽ viền quanh nửa đang dùng
        let pair = self.pair_now().filter(|_| right - left >= px(multi::MIN_SPLIT));
        let split = pair.map(|p| {
            let room = right - left - px(multi::GAP);
            let a = (room as f64 * p.at).round() as i32;
            (p, [(left, a), (left + a + px(multi::GAP), room - a)])
        });
        // khung xem nhanh nằm trong vùng của tab đang dùng
        let area = split.map(|(p, r)| if self.active == p.l { r[0] } else { r[1] }).map_or((left, right - left), |x| x);
        let card = self.peek.as_ref().map(|_| ((area.0, top, area.1, h - top), super::peek::card((area.0, top, area.1, h - top), px)));
        let css = |r: (i32, i32, i32, i32)| [r.0 as f64 / k, r.1 as f64 / k, r.2 as f64 / k, r.3 as f64 / k];
        self.report(split.map(|(p, r)| (p, r.map(|(x, w)| (x as f64 / k, w as f64 / k)))), side_id.map(|_| taken as f64 / k), card.map(|(a, c)| (css(a), css(c))));
        if let (Some(p), Some((_, c))) = (&self.peek, card) {
            let t = &p.tab;
            let vis = !self.locked && self.drop == 0 && t.ctl.is_some() && t.show == Show::Web;
            let (y, hh) = (c.1 + px(super::peek::TITLE), (c.3 - px(super::peek::TITLE)).max(0));
            if vis {
                place(t.host, c.0, y, c.2, hh, HWND_TOP);
            }
            unsafe {
                if let Some(ct) = &t.ctl {
                    if vis {
                        let _ = ct.SetBounds(RECT { left: 0, top: 0, right: c.2, bottom: hh });
                    }
                    let _ = ct.SetIsVisible(vis);
                }
                let _ = ShowWindow(t.host, if vis { SW_SHOWNA } else { SW_HIDE });
            }
        }
        for t in &self.tabs {
            let pane = split.and_then(|(p, r)| if t.id == p.l { Some(r[0]) } else if t.id == p.r { Some(r[1]) } else { None });
            let vis = !self.locked && (t.id == self.active || pane.is_some()) && t.show == Show::Web && t.ctl.is_some() && right - left > px(120) && !(self.peek.is_some() && t.id == self.active);
            let e = if pane.is_some() { px(multi::EDGE) } else { 0 };
            let (x, w) = pane.map(|(x, w)| (x + e, w - 2 * e)).unwrap_or((left, right - left));
            let (y, h) = (top + e, h - 2 * e);
            if vis {
                place(t.host, x, y + if self.fullscreen { 0 } else { px(self.drop) }, w, h - top, HWND_TOP);
            }
            if let Some(c) = &t.ctl {
                unsafe {
                    if vis {
                        let _ = c.SetBounds(RECT { left: 0, top: 0, right: w, bottom: (h - top).max(0) });
                    }
                    let _ = c.SetIsVisible(vis);
                    if let Some(w) = t.wv.as_ref().and_then(|w| w.cast::<ICoreWebView2_19>().ok()) {
                        let lv = if vis { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW };
                        let _ = w.SetMemoryUsageTargetLevel(lv);
                    }
                }
            }
            unsafe {
                let _ = ShowWindow(t.host, if vis { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }

    /// Báo cho khung giao diện vị trí hai nửa và trang ở thanh bên (pixel CSS), để vẽ viền, vạch kéo, tiêu đề.
    fn report(&mut self, split: Option<(crate::core::split::Pair, [(f64, f64); 2])>, side: Option<f64>, peek: Option<([f64; 4], [f64; 4])>) {
        let web = |id: u32| self.tabs.iter().any(|t| t.id == id && t.show == Show::Web);
        let v = json!({"t": "geo", "side": side, "peek": peek.map(|(a, c)| json!({"a": a, "c": c})), "split": split.map(|(p, r)| json!({"l": p.l, "r": p.r, "at": p.at, "a": r[0], "b": r[1], "wa": web(p.l), "wb": web(p.r)}))});
        let s = v.to_string();
        if self.ui_ready && s != self.geo {
            self.geo = s;
            self.post(v);
        }
    }

    pub fn moved(&self) {
        for c in self.ui.iter().chain(self.svc.iter()).map(|u| &u.0).chain(self.side.iter().filter_map(|s| s.ctl.as_ref())).chain(self.all_tabs().filter_map(|t| t.ctl.as_ref())).chain(self.peek.iter().filter_map(|p| p.tab.ctl.as_ref())) {
            unsafe {
                let _ = c.NotifyParentWindowPositionChanged();
            }
        }
    }

    pub(super) fn set_title(&self) {
        if self.locked {
            unsafe {
                let _ = SetWindowTextW(self.sh.hwnd.get(), &hs(&tr("D-Browser (đã khoá)")));
            }
            return;
        }
        let t = self.cur().map(|t| t.title.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| tr("Tab mới"));
        let p = if self.sh.private.get() { format!(" ({})", tr("Ẩn danh")) } else { String::new() };
        unsafe {
            let _ = SetWindowTextW(self.sh.hwnd.get(), &hs(&format!("{t} - D-Browser{p}")));
        }
    }

    pub(super) fn set_fullscreen(&mut self, on: bool) {
        if on != self.fullscreen {
            self.fullscreen = on;
            self.solo &= on;
            window::fullscreen(self.sh.hwnd.get(), on);
            self.layout();
            self.dirty();
        }
    }

    pub(super) fn focus_ui(&self) {
        if let Some((c, _)) = &self.ui {
            unsafe {
                let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
        self.post(json!({"t":"focus"}));
    }

    pub(super) fn focus_page(&self) {
        if let Some(c) = self.peek.as_ref().map(|p| &p.tab).or(self.cur()).filter(|t| t.show == Show::Web).and_then(|t| t.ctl.as_ref()) {
            unsafe {
                let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
    }

    // ------------------------------------------------------------------ tab

    pub(super) fn tab(&mut self, id: u32) -> Option<&mut Tab> {
        self.tabs.iter_mut().chain(self.peek.iter_mut().map(|p| &mut p.tab)).chain(self.spaces.tabs_mut()).find(|t| t.id == id)
    }
    pub(super) fn cur(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active)
    }

    pub(super) fn blank_tab(&mut self) -> Tab {
        let id = self.next;
        self.next += 1;
        Tab {
            id,
            host: window::child(self.sh.hwnd.get()),
            ctl: None, wv: None, creating: false, url: String::new(), title: String::new(), icon: String::new(), loading: false,
            show: Show::NewTab, upgraded: None, from_popup: false, parked: false, group: 0, reader: false, readable: false, zoom_hold: Instant::now(), pinned: false, muted: false, audio: false, hidden: Instant::now(), up_log: vec![], collect_at: vec![],
        }
    }

    pub(super) fn new_tab(&mut self, after: Option<u32>, background: bool) -> u32 {
        let t = self.blank_tab();
        let id = t.id;
        // mở từ nửa bên trái thì đặt sau cả cặp, không chen vào giữa
        let after = after.map(|a| self.pair_of(a).filter(|p| p.l == a).map(|p| p.r).unwrap_or(a));
        let near = after.and_then(|a| self.tabs.iter().position(|t| t.id == a));
        let at = near.map(|i| i + 1).unwrap_or(self.tabs.len());
        self.tabs.insert(at, t);
        if near.is_some() {
            self.tabs[at].group = self.tabs[at - 1].group;
        }
        if !background || self.tabs.len() == 1 {
            self.select(id);
        }
        self.dirty();
        id
    }

    pub(super) fn select(&mut self, id: u32) {
        if !self.tabs.iter().any(|t| t.id == id) {
            // tab nằm ở không gian khác thì sang đó trước
            let Some(s) = self.space_of(id) else { return };
            self.space_go(s);
        }
        if id != self.active {
            self.peek_close();
            self.set_fullscreen(false);
            for old in self.pair_now().map(|p| vec![p.l, p.r]).unwrap_or(vec![self.active]) {
                if let Some(t) = self.tab(old) {
                    t.hidden = Instant::now();
                }
            }
            self.active = id;
            self.video = Value::Null;
        }
        let g = self.cur().map(|t| t.group).unwrap_or(0);
        if let Some(x) = self.groups.iter_mut().find(|x| x.id == g) {
            x.fold = false;
        }
        self.drop = 0;
        self.layout();
        self.set_title();
        self.dirty();
        // tab đang ngủ (vừa khôi phục): bây giờ mới nạp trang
        self.wake_visible();
        match self.cur().map(|t| &t.show) {
            Some(Show::Web) => self.focus_page(),
            _ => self.focus_ui(),
        }
    }

    pub(super) fn close_tab(&mut self, id: u32) {
        if self.is_peek(id) {
            return self.peek_close();
        }
        if id == self.active {
            self.peek_close();
        }
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return self.close_away(id) };
        let mate = self.pair_of(id).map(|p| p.other(id));
        self.pairs.retain(|p| !p.has(id));
        let t = self.tabs.remove(i);
        if !t.url.is_empty() {
            self.closed.push(t.url.clone());
            if self.closed.len() > 20 {
                self.closed.remove(0);
            }
        }
        self.sh.pages.borrow_mut().remove(&id);
        self.drop_asks(id);
        unsafe {
            if let Some(c) = &t.ctl {
                let _ = c.Close();
            }
            let _ = DestroyWindow(t.host);
        }
        if self.tabs.is_empty() {
            self.new_tab(None, false);
            return;
        }
        if id == self.active {
            // ưu tiên tab liền kề đang hiện, đừng tự mở bung một nhóm đang gập
            let i = i.min(self.tabs.len() - 1);
            let next = (0..self.tabs.len()).filter(|j| !self.folded(self.tabs[*j].group)).min_by_key(|j| (j.abs_diff(i), *j < i)).unwrap_or(i);
            let next = mate.unwrap_or(self.tabs[next].id);
            self.set_fullscreen(false);
            self.select(next);
        }
        if mate.is_some() {
            self.layout();
        }
        self.dirty();
    }

    pub(super) fn go(&mut self, id: u32, url: String) {
        if !self.sh.can_open(&url) {
            return;
        }
        if id == self.active {
            self.peek_close();
        }
        // Chờ bộ lọc nạp xong (thường dưới nửa giây) rồi mới mở trang đầu tiên
        let wait = (self.cfg.adblock && self.sh.shield.borrow().is_none()) || (self.cfg.scam && self.sh.scam.borrow().is_none());
        if wait && self.started.elapsed() < Duration::from_secs(4) {
            self.held.push((id, url));
            return;
        }
        let sh = self.sh.clone();
        let Some(t) = self.tab(id) else { return };
        t.parked = false;
        t.show = Show::Web;
        t.loading = true;
        t.url = url.clone();
        t.upgraded = None;
        if let Some(wv) = &t.wv {
            unsafe {
                let _ = wv.Navigate(&hs(&url));
            }
        } else if !t.creating {
            t.creating = true;
            let host = t.host;
            view::create(&sh, host, id, After::Navigate(url));
        }
        self.layout();
        self.focus_page();
        self.dirty();
    }

    pub(super) fn open(&mut self, url: &str, background: bool) {
        if self.sh.can_open(url) {
            let id = self.new_tab(Some(self.active), background);
            self.go(id, url.to_string());
        }
    }

    fn tab_ready(&mut self, id: u32, ctl: Option<ICoreWebView2Controller>, after: After) {
        let sh = self.sh.clone();
        let wv = ctl.as_ref().and_then(|c| unsafe { c.CoreWebView2() }.ok());
        let wired = match (&ctl, &wv) {
            (Some(c), Some(w)) => view::wire(&sh, id, c, w).is_ok(),
            _ => false,
        };
        let exists = self.tab(id).is_some();
        if !wired || !exists {
            // Thà không mở trang còn hơn mở mà thiếu lớp bảo vệ
            if let Some(c) = &ctl {
                unsafe {
                    let _ = c.Close();
                }
            }
            if let After::Popup(a, d) = after {
                unsafe {
                    let _ = a.SetHandled(true);
                    let _ = d.Complete();
                }
            }
            if exists {
                self.close_tab(id);
                self.toast("Không tạo được tab mới");
            }
            return;
        }
        let (ctl, wv) = (ctl.unwrap(), wv.unwrap());
        let t = self.tab(id).unwrap();
        t.creating = false;
        if t.muted {
            if let Ok(w) = wv.cast::<ICoreWebView2_8>() {
                unsafe {
                    let _ = w.SetIsMuted(true);
                }
            }
        }
        t.ctl = Some(ctl);
        t.wv = Some(wv.clone());
        let latest = t.url.clone();
        self.apply_zoom(id);
        self.layout();
        unsafe {
            match after {
                After::Navigate(u) => {
                    // người dùng có thể đã gõ địa chỉ khác trong lúc chờ
                    let _ = wv.Navigate(&hs(if latest.is_empty() { &u } else { &latest }));
                }
                After::Popup(a, d) => {
                    let _ = a.SetNewWindow(&wv);
                    let _ = a.SetHandled(true);
                    let _ = d.Complete();
                }
            }
        }
        if id == self.active {
            self.focus_page();
        }
    }

    fn warn(&mut self, id: u32, url: String, show: fn(String) -> Show) {
        if let Some(p) = self.sh.pages.borrow_mut().get_mut(&id) {
            p.nav = 0;
        }
        if let Some(t) = self.tab(id) {
            if let Some(w) = &t.wv {
                unsafe {
                    let _ = w.Stop();
                }
            }
            t.upgraded = None;
            t.loading = false;
            t.url = url.clone();
            t.title = urls::host(&url);
            t.icon.clear();
            t.show = show(url);
        }
        self.post(json!({"t":"icon","id":id,"data":""}));
        self.peek_check();
        self.set_title();
        self.layout();
        self.dirty();
    }

    // ------------------------------------------------------------------ lệnh từ giao diện

    pub(super) fn on_ui(&mut self, v: &Value) {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let id = v["id"].as_u64().unwrap_or(0) as u32;
        let wv = self.cur().and_then(|t| t.wv.clone());
        let hwnd = self.sh.hwnd.get();
        // Đang khoá thì chỉ nhận lệnh mở khoá và điều khiển cửa sổ
        let cmd = v["t"].as_str().unwrap_or("");
        if self.locked && !matches!(cmd, "ready" | "unlock" | "hello" | "min" | "max" | "exit" | "drag" | "color" | "keepopen") {
            return;
        }
        if self.on_secure_msg(v) || self.on_start_msg(v) || self.on_multi_msg(v) || self.on_work_msg(v) || self.on_page_msg(v) || self.on_tool_msg(v) || self.on_phone_msg(v) || self.on_safety_msg(v) || self.on_space_msg(v) || self.on_peek_msg(v) || self.on_note_msg(v) || self.on_wx_msg(v) || self.on_mic_msg(v) {
            return;
        }
        match v["t"].as_str().unwrap_or("") {
            "back" | "fwd" | "reload" | "stop" if self.peek.is_some() => self.peek_close(),
            "ready" => {
                self.ui_ready = true;
                if self.tabs.is_empty() && !self.locked {
                    self.begin();
                }
                self.dirty();
                self.push_dls();
                self.geo.clear();
                self.layout();
                self.resend();
                if !self.locked {
                    self.seed_sites();
                }
                if let Some(m) = self.after_ui.take() {
                    self.toast(&m);
                }
            }
            "nav" if urls::is_magnet(s("v").trim()) => self.add_magnet(s("v").trim()),
            "nav" => {
                if let Some(u) = crate::core::keywords::expand(&self.cfg.keywords, &s("v")).map(|x| x.2).or_else(|| urls::resolve(&s("v"), &self.cfg.engine)) {
                    self.go(self.active, u);
                }
            }
            "back" => unsafe { wv.map(|w| w.GoBack()); },
            "fwd" => unsafe { wv.map(|w| w.GoForward()); },
            "reload" => self.reload(),
            "stop" => unsafe { wv.map(|w| w.Stop()); },
            "newtab" => { self.new_tab(None, false); }
            "select" => self.select(id),
            "close" => self.close_tab(id),
            "private" => spawn_self(&["--private"]),
            "window" => spawn_self(&["--new"]),
            "panel" => {
                self.ext_close();
                self.panel = s("v");
                self.layout();
                self.dirty();
                if matches!(self.panel.as_str(), "spaces" | "settings") && self.spaces.free() {
                    self.open_spaces();
                }
                if self.panel == "notes" {
                    self.notes = super::notes::load();
                    self.push_notes();
                }
                if self.panel == "share" {
                    self.phone_open(false);
                }
            }
            "open" => self.open(&s("url"), v["bg"].as_bool().unwrap_or(false)),
            "httpok" => {
                if let Some(Show::HttpWarn(u)) = self.cur().map(|t| t.show.clone()) {
                    // chỉ có hiệu lực tới khi đóng cửa sổ
                    self.sh.http_ok.borrow_mut().insert(urls::host(&u));
                    self.go(self.active, u);
                }
            }
            "httpback" => {
                let a = self.active;
                if let Some(t) = self.tab(a) {
                    let src = t.wv.as_ref().map(|w| gs(|p| unsafe { w.Source(p) })).unwrap_or_default();
                    let back = urls::is_web(&src);
                    t.show = if back { Show::Web } else { Show::NewTab };
                    t.url = if back { src } else { String::new() };
                    t.title = t.wv.as_ref().filter(|_| back).map(|w| gs(|p| unsafe { w.DocumentTitle(p) })).unwrap_or_default();
                    if back {
                        self.refresh_icon(a);
                    }
                }
                self.set_title();
                self.layout();
                self.dirty();
            }
            "shieldsite" => {
                let k = site(&self.cur().map(|t| t.url.clone()).unwrap_or_default());
                if !k.is_empty() {
                    let mut off = self.sh.off.borrow_mut();
                    if !off.remove(&k) {
                        off.insert(k);
                    }
                    // Chế độ ẩn danh không ghi tên trang ra đĩa
                    if !self.sh.private.get() {
                        self.cfg.adblock_off = off.iter().cloned().collect();
                    }
                    drop(off);
                    self.save();
                    self.reload();
                }
            }
            "set" => self.set(&s("k"), &v["v"]),
            "pickdir" => window::pick(window::Pick::Downloads, self.bus.clone(), self.cfg.download_dir.clone()),
            "clear" => {
                if let Some(h) = &mut self.hist {
                    h.clear(0);
                }
                self.clear_data(false);
            }
            "clearpw" => self.clear_kinds(COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE, false, "Đã xoá mọi mật khẩu đã lưu"),
            "clearforms" => self.clear_kinds(COREWEBVIEW2_BROWSING_DATA_KINDS_GENERAL_AUTOFILL, false, "Đã xoá dữ liệu biểu mẫu đã lưu"),
            "update" => self.check_updates(true),
            "extget" => self.ext_get(&if v["v"].is_string() { s("v") } else { self.cur().map(|t| t.url.clone()).unwrap_or_default() }),
            "extadd" => {
                if let Some(x) = self.ext_ask.take() {
                    self.ext_msg = json!({"busy": true});
                    self.ext_add(*x);
                    self.dirty();
                }
            }
            "extcancel" => {
                self.ext_ask = None;
                self.ext_msg = Value::Null;
                self.dirty();
            }
            "extmore" => {
                if let Some(i) = self.ext_updates.iter().position(|x| x.id == s("id")) {
                    let x = self.ext_updates.remove(i);
                    self.ext_add(x);
                }
            }
            "extfolder" => window::pick(window::Pick::Ext, self.bus.clone(), String::new()),
            "extopen" => self.ext_show(&s("id")),
            "extclose" => self.ext_close(),
            "exton" => self.ext_enable(&s("id"), v["v"].as_bool().unwrap_or(true)),
            "extreload" => self.ext_reload(&s("id")),
            "extdir" => self.ext_dir(&s("id")),
            "extinspect" => self.ext_inspect(&s("id")),
            "extdel" => self.ext_remove(&s("id")),
            "extopt" => self.ext_options(&s("id")),
            "torrentfile" => window::pick(window::Pick::Torrent, self.bus.clone(), String::new()),
            "pick" => self.torrent_pick(id, v["files"].as_array().into_iter().flatten().filter_map(|x| x.as_u64()).map(|x| x as u32).collect()),
            "lists" => {
                self.toast("Đang cập nhật danh sách chặn…");
                shield::start(config::data_dir().join("shield"), self.bus.clone(), true);
                crate::core::scam::refresh(config::data_dir().join("scam.bin"), self.bus.clone());
            }
            "install" => {
                let names: Vec<String> = v["names"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                for n in &names {
                    self.installing[n.as_str()] = json!(0);
                }
                tools::install(names, self.bus.clone());
                self.dirty();
            }
            "vinfo" => self.video_start(CookieUse::VideoInfo(String::new()), v["cookies"].as_bool().unwrap_or(false)),
            "vget" => {
                let w: video::Want = serde_json::from_value(v["want"].clone()).unwrap_or_default();
                self.video_start(CookieUse::VideoGet(String::new(), w), v["cookies"].as_bool().unwrap_or(false));
            }
            "dl" => self.dl_op(&s("op"), id),
            "adddl" => self.add_url(&s("url")),
            "min" => unsafe { let _ = ShowWindow(hwnd, SW_MINIMIZE); },
            "max" => unsafe { let _ = ShowWindow(hwnd, if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }); },
            "drag" => window::drag(hwnd),
            "exit" => self.on_close(v["force"].as_bool().unwrap_or(false)),
            "devtools" => self.dev_tools(),
            "keepopen" => self.asked_close = false,
            "color" => window::set_color(hwnd, v["v"].as_u64().unwrap_or(0) as u32),
            _ => {}
        }
    }

    /// Mở các tab đầu tiên. Khi có đặt khoá thì chỉ chạy sau lúc mở khoá.
    pub(super) fn begin(&mut self) {
        if self.tabs.is_empty() {
            let list = std::mem::take(&mut self.start_urls);
            self.is_default = defaults::is_default();
            self.restore_session();
            if list.is_empty() && self.tabs.is_empty() {
                self.first_tab();
            }
            let (web, bt): (Vec<_>, Vec<_>) = list.into_iter().partition(|u| urls::is_web(u));
            if web.is_empty() && !bt.is_empty() && self.tabs.is_empty() {
                self.new_tab(None, false);
            }
            for u in web {
                let id = self.new_tab(None, false);
                self.go(id, u);
            }
            for b in bt {
                if urls::is_magnet(&b) {
                    self.add_magnet(&b);
                } else {
                    self.on_core(CoreEv::Torrent(std::fs::read(&b).map_err(|e| e.to_string())));
                }
            }
        }
        self.start_svc();
        self.check_updates(false);
    }

    pub(super) fn reload(&mut self) {
        let Some(t) = self.cur() else { return };
        let (id, url, web) = (t.id, t.url.clone(), t.show == Show::Web);
        let wv = t.wv.clone();
        if let Some(w) = &wv {
            view::drop_scripts(&self.sh, id, w, "");
        }
        match wv {
            Some(w) if web => unsafe {
                let _ = w.Reload();
            },
            _ if !url.is_empty() => self.go(id, url),
            _ => {}
        }
    }

    fn set(&mut self, k: &str, v: &Value) {
        let b = v.as_bool().unwrap_or(false);
        match k {
            "adblock" => {
                self.cfg.adblock = b;
                self.sh.adblock.set(b);
            }
            "https" => {
                self.cfg.https_first = b;
                self.sh.https_first.set(b);
            }
            "clear" => self.cfg.clear_on_exit = b,
            "accel" => self.cfg.accelerate = b,
            "seed" => self.cfg.seed = b,
            "sleep" => self.cfg.sleep = v.as_u64().unwrap_or(60).min(1440) as u32,
            "vbtn" => {
                self.cfg.video_button = b;
                self.sh.video_button.set(b);
                self.toast("Áp dụng cho các tab mở từ bây giờ");
            }
            "history" => self.cfg.history = b,
            "bar" => {
                self.cfg.bar = b;
                self.layout();
            }
            "pw" => {
                self.cfg.save_passwords = b;
                self.apply_saving();
            }
            "forms" => {
                self.cfg.save_forms = b;
                self.apply_saving();
            }
            "conns" => self.cfg.connections = v.as_u64().unwrap_or(16).clamp(1, 16) as u32,
            "engine" => {
                if let Some(e) = v.as_str().filter(|e| urls::ENGINES.iter().any(|x| x.0 == *e)) {
                    self.cfg.engine = e.into();
                }
            }
            "cookies" => {
                self.cfg.cookies = b;
                self.sh.hide_cookies.set(b);
            }
            "links" => {
                self.cfg.clean_links = b;
                self.sh.clean_links.set(b);
            }
            "scam" => {
                self.cfg.scam = b;
                self.sh.scam_on.set(b);
            }
            "scan" => self.cfg.scan = b,
            "dev" => {
                self.cfg.dev = b;
                self.apply_dev();
            }
            "scanol" => self.cfg.scan_online = b,
            "suggest" => self.cfg.suggest = b,
            "rail" => {
                self.cfg.side_on = b;
                self.side_open.clear();
                self.layout();
            }
            "tabsat" => return self.set_tabs_at(v.as_str().unwrap_or("")),
            _ if self.set_look(k, v) => {}
            _ => return,
        }
        self.save();
        self.dirty();
    }

    fn on_key(&mut self, vk: u32, ctrl: bool, shift: bool, alt: bool, repeat: bool) {
        if self.locked {
            return;
        }
        let c = char::from_u32(vk).unwrap_or('\0');
        let wv = self.cur().and_then(|t| t.wv.clone());
        if self.peek_key(vk, ctrl, alt) {
            return;
        }
        if vk == VK_TAB.0 as u32 && ctrl {
            let v: Vec<u32> = self.tabs.iter().filter(|t| !self.folded(t.group)).map(|t| t.id).collect();
            let Some(i) = v.iter().position(|t| *t == self.active) else { return };
            return self.select(v[if shift { (i + v.len() - 1) % v.len() } else { (i + 1) % v.len() }]);
        }
        if let (true, false, Some(d)) = (ctrl, alt, zoom_key(vk)) {
            return self.zoom_step(d);
        }
        if repeat {
            return;
        }
        match (ctrl, shift, c) {
            (true, false, 'T') => { self.new_tab(None, false); }
            (true, true, 'T') => {
                if let Some(u) = self.closed.pop() {
                    self.open(&u, false);
                }
            }
            (true, _, 'W') => self.close_tab(self.active),
            (true, true, 'N') => spawn_self(&["--private"]),
            (true, false, 'N') => spawn_self(&["--new"]),
            (true, _, 'L') => self.focus_ui(),
            (true, _, 'J' | 'H' | 'O') => {
                let p = match c { 'J' => "downloads", 'H' => "history", _ => "marks" };
                self.ext_close();
                self.panel = if self.panel == p { String::new() } else { p.into() };
                self.layout();
                self.dirty();
            }
            (true, true, 'B') => {
                let on = !self.cfg.bar;
                self.set("bar", &json!(on));
            }
            (true, _, 'D') => self.toggle_mark(),
            (true, _, 'R') => self.reload(),
            (true, false, '9') => {
                if let Some(t) = self.tabs.last() {
                    self.select(t.id);
                }
            }
            (true, false, '1'..='8') => {
                if let Some(t) = self.tabs.get(c as usize - '1' as usize) {
                    self.select(t.id);
                }
            }
            _ if vk == VK_F9.0 as u32 => self.toggle_reader(),
            _ if vk == VK_F8.0 as u32 => self.toggle_split(),
            _ if vk == VK_F11.0 as u32 => self.set_fullscreen(!self.fullscreen),
            _ if vk == VK_F6.0 as u32 || (alt && c == 'D') => self.focus_ui(),
            _ if vk == VK_F5.0 as u32 => self.reload(),
            _ if vk == VK_DELETE.0 as u32 => {
                self.panel = "settings".into();
                self.layout();
                self.dirty();
            }
            _ if alt && vk == VK_HOME.0 as u32 => self.go_home(),
            _ if alt && vk == VK_LEFT.0 as u32 && self.unpark() => {}
            _ if alt && vk == VK_LEFT.0 as u32 => unsafe { wv.map(|w| w.GoBack()); },
            _ if alt && vk == VK_RIGHT.0 as u32 => unsafe { wv.map(|w| w.GoForward()); },
            _ => {}
        }
    }

    // ------------------------------------------------------------------ tải file

    pub(super) fn dl_dir(&self) -> PathBuf {
        let p = PathBuf::from(&self.cfg.download_dir);
        let _ = std::fs::create_dir_all(&p);
        p
    }

    /// Còn file nào do chính trình duyệt đang tải không.
    pub(super) fn native_busy(&self) -> bool {
        self.dls.iter().any(|d| matches!(d.kind, Kind::Native(_)) && matches!(d.st, St::Active))
    }

    fn user_agent(&self) -> String {
        self.tabs
            .iter()
            .filter_map(|t| t.wv.as_ref())
            .chain(self.ui.iter().map(|u| &u.1))
            .next()
            .and_then(|w| unsafe { w.Settings() }.ok())
            .and_then(|s| s.cast::<ICoreWebView2Settings2>().ok())
            .map(|s| gs(|p| unsafe { s.UserAgent(p) }))
            .unwrap_or_default()
    }

    fn on_download(&mut self, r: DownloadReq) {
        let id = self.next;
        self.next += 1;
        self.panel = "downloads".into();
        self.layout();
        self.dirty();
        let torrent = r.mime.to_ascii_lowercase().contains("bittorrent") || r.path.to_ascii_lowercase().ends_with(".torrent");
        let accel = self.cfg.accelerate
            && !torrent
            && !self.native_once.remove(&r.url)
            && urls::is_web(&r.url)
            && !(r.total > 0 && r.total < SMALL_FILE)
            && net::aria2_ok()
            && tools::find("aria2").is_some();
        let url = r.url.clone();
        let wv = self.tab(r.tab).and_then(|t| t.wv.clone());
        self.waiting.insert(id, r);
        if torrent && tools::find("aria2").is_some() {
            // nhận file .torrent vào thư mục riêng rồi mở luôn thành lượt tải
            self.native_to(id, &torrent_dir().join(format!("nhan-{}-{id}.torrent", std::process::id())));
            if let Some(d) = self.dls.last_mut() {
                d.grab = true;
            }
            return self.push_dls();
        }
        match wv {
            Some(w) if accel => view::cookies(&self.sh, &w, &url, CookieUse::Download(id)),
            _ => self.native(id),
        }
    }

    /// Để WebView2 tự tải (file nhỏ, blob:, hoặc máy chủ không cho chia đoạn).
    fn native(&mut self, id: u32) {
        let Some(r) = self.waiting.get(&id) else { return };
        let path = unique(&self.dl_dir(), &urls::safe_name(&r.path));
        self.native_to(id, &path);
    }

    fn native_to(&mut self, id: u32, path: &Path) {
        let Some(r) = self.waiting.remove(&id) else { return };
        unsafe {
            let _ = r.args.SetResultFilePath(&hs(&path.to_string_lossy()));
            let _ = r.deferral.Complete();
        }
        let referer = self.tab(r.tab).map(|t| t.url.clone()).unwrap_or_default();
        self.add_dl(id, Kind::Native(r.op.clone()), path, r.url, referer, r.total.max(0) as u64);
    }

    pub(super) fn add_dl(&mut self, id: u32, kind: Kind, path: &Path, url: String, referer: String, total: u64) {
        self.dls.push(Dl {
            id, kind,
            name: path.file_name().map(|n| n.to_string_lossy().into()).unwrap_or_default(),
            path: path.to_string_lossy().into(),
            dir: path.parent().map(|p| p.to_string_lossy().into()).unwrap_or_default(),
            url, referer, total, done: 0, speed: 0, conns: 0, map: vec![], st: St::Active, error: String::new(), seen: (0, Instant::now()), bt: None, grab: false, scan: av::Scan::No, online: Online::No, sha: String::new(),
        });
        self.push_dls();
        self.dirty();
    }

    fn on_cookies(&mut self, header: String, netscape: String, what: CookieUse) {
        match what {
            CookieUse::Download(id) => {
                let Some(r) = self.waiting.get(&id) else { return };
                let referer = self.tabs.iter().find(|t| t.id == r.tab).map(|t| t.url.clone()).unwrap_or_default();
                let rq = net::Req { url: r.url.clone(), user_agent: self.user_agent(), referer: origin_only(&referer), cookie: header, mime: r.mime.clone() };
                let bus = self.bus.clone();
                std::thread::spawn(move || bus.send(CoreEv::Probe { id, result: net::probe(&rq) }));
            }
            CookieUse::VideoInfo(url) => {
                if let Some(t) = video::locate() {
                    video::info(t, url, netscape, self.sh.private.get(), self.bus.clone());
                }
            }
            CookieUse::VideoGet(url, want) => {
                let Some(t) = video::locate() else { return };
                let id = self.next;
                self.next += 1;
                let dir = self.dl_dir();
                let h = video::download(t, want.clone(), url.clone(), netscape, dir.clone(), id, self.sh.private.get(), self.bus.clone());
                let name = self.video["info"]["title"].as_str().filter(|_| self.video["url"] == json!(url)).unwrap_or("Video").to_string();
                self.add_dl(id, Kind::Video(h, want), &dir.join("video"), url, String::new(), 0);
                if let Some(d) = self.dls.last_mut() {
                    d.name = name;
                }
                self.panel = "downloads".into();
                self.layout();
                self.push_dls();
                self.dirty();
            }
        }
    }

    fn on_probe(&mut self, id: u32, res: Result<net::Probe, String>) {
        // id không nằm trong `waiting` nghĩa là link do người dùng dán vào
        let p = match res {
            Ok(p) if p.ranges || !self.waiting.contains_key(&id) => p,
            Ok(_) => return self.native(id),
            Err(e) => {
                if self.waiting.contains_key(&id) {
                    return self.native(id);
                }
                if let Some(d) = self.dls.iter_mut().find(|d| d.id == id) {
                    d.st = St::Error;
                    d.error = e;
                }
                return self.push_dls();
            }
        };
        let dir = self.dl_dir();
        let (name, referer) = match self.waiting.remove(&id) {
            Some(r) => {
                unsafe {
                    let _ = r.args.SetCancel(true);
                    let _ = r.deferral.Complete();
                }
                let referer = self.tab(r.tab).map(|t| origin_only(&t.url)).unwrap_or_default();
                // tab trống chỉ mở ra để tải file thì đóng lại
                if self.tab(r.tab).is_some_and(|t| t.from_popup && t.wv.as_ref().is_some_and(|w| !urls::is_web(&gs(|p| unsafe { w.Source(p) })))) {
                    self.close_tab(r.tab);
                }
                let path = unique(&dir, &urls::safe_name(&r.path));
                self.add_dl(id, Kind::Aria { loaded: true }, &path, p.url.clone(), referer.clone(), p.total);
                (path.file_name().unwrap().to_string_lossy().into_owned(), referer)
            }
            None => match self.dls.iter_mut().find(|d| d.id == id) {
                Some(d) => {
                    d.total = p.total;
                    d.url = p.url.clone();
                    (d.name.clone(), d.referer.clone())
                }
                None => return,
            },
        };
        let job = aria::Job {
            key: id, url: p.url, dir: dir.to_string_lossy().into(), name, user_agent: self.user_agent(), referer, cookie: p.cookie, connections: self.cfg.connections,
        };
        self.aria_send(aria::Cmd::Add(Box::new(job)));
    }

    pub(super) fn aria_send(&self, c: aria::Cmd) {
        if let Some(a) = &self.aria {
            a.send(c);
        }
    }

    /// Người dùng dán link trực tiếp vào bảng tải.
    fn add_url(&mut self, u: &str) {
        let u = u.trim().to_string();
        if urls::is_magnet(&u) {
            return self.add_magnet(&u);
        }
        if !urls::is_web(&u) {
            return self.toast("Link phải bắt đầu bằng http://, https:// hoặc magnet:");
        }
        if !net::aria2_ok() {
            return self.open(&u, false); // proxy SOCKS: để trình duyệt tải
        }
        if tools::find("aria2").is_none() {
            return self.toast("Chưa có aria2. Hãy cài trong phần Cài đặt.");
        }
        let last = url::Url::parse(&u).ok().and_then(|x| x.path_segments().and_then(|mut s| s.next_back().map(str::to_string))).unwrap_or_default();
        let name = urls::safe_name(&percent(&last));
        if name.to_ascii_lowercase().ends_with(".torrent") {
            self.toast("Đang lấy file torrent…");
            let bus = self.bus.clone();
            std::thread::spawn(move || bus.send(CoreEv::Torrent(net::get_torrent(&u))));
            return;
        }
        let path = unique(&self.dl_dir(), &name);
        let id = self.next;
        self.next += 1;
        self.add_dl(id, Kind::Aria { loaded: true }, &path, u.clone(), String::new(), 0);
        let rq = net::Req { url: u, user_agent: self.user_agent(), ..Default::default() };
        let bus = self.bus.clone();
        std::thread::spawn(move || bus.send(CoreEv::Probe { id, result: net::probe(&rq) }));
    }

    fn dl_op(&mut self, op: &str, id: u32) {
        let Some(i) = self.dls.iter().position(|d| d.id == id) else {
            if op == "clean" {
                self.dls.retain(|d| !matches!(d.st, St::Done | St::Error));
                self.push_dls();
            }
            return;
        };
        if matches!(self.dls[i].kind, Kind::Torrent { .. }) && matches!(op, "resume" | "retry") {
            self.torrent_resume(id, op);
            return self.push_dls();
        }
        if matches!(op, "open" | "phone") && !self.may_open(id) {
            return;
        }
        if op == "delfile" {
            return self.delete_bad(id);
        }
        let (ua, conns) = (self.user_agent(), self.cfg.connections);
        let aria = self.aria.as_ref();
        let d = &mut self.dls[i];
        match op {
            "pause" => match &d.kind {
                Kind::Aria { .. } | Kind::Torrent { .. } => { aria.map(|a| a.send(aria::Cmd::Pause(id))); }
                Kind::Native(o) => unsafe {
                    let _ = o.Pause();
                    d.st = St::Paused;
                    d.speed = 0;
                },
                Kind::Video(..) => {}
            },
            "resume" | "retry" => match &mut d.kind {
                Kind::Torrent { .. } => {}
                Kind::Aria { loaded } => {
                    if *loaded && op == "resume" && d.st == St::Paused {
                        aria.map(|a| a.send(aria::Cmd::Resume(id)));
                    } else {
                        *loaded = true;
                        let job = aria::Job { key: id, url: d.url.clone(), dir: d.dir.clone(), name: d.name.clone(), user_agent: ua, referer: d.referer.clone(), cookie: String::new(), connections: conns };
                        aria.map(|a| a.send(aria::Cmd::Add(Box::new(job))));
                    }
                    d.st = St::Active;
                    d.error.clear();
                }
                Kind::Native(o) => unsafe {
                    if o.Resume().is_ok() {
                        d.st = St::Active;
                        d.error.clear();
                    }
                },
                Kind::Video(_, w) => {
                    let (w, url) = (w.clone(), d.url.clone());
                    self.dls.remove(i);
                    self.on_cookies(String::new(), String::new(), CookieUse::VideoGet(url, w));
                    return;
                }
            },
            "cancel" => {
                let live = !matches!(d.st, St::Done);
                match &d.kind {
                    // đang chia sẻ lại nghĩa là đã tải xong: chỉ ngừng, không xoá file
                    Kind::Torrent { .. } if d.st == St::Seed => { aria.map(|a| a.send(aria::Cmd::StopSeed(id))); }
                    Kind::Torrent { loaded: true, .. } if live => { aria.map(|a| a.send(aria::Cmd::Cancel(id))); }
                    Kind::Aria { loaded: true } if live => { aria.map(|a| a.send(aria::Cmd::Cancel(id))); }
                    Kind::Aria { .. } if live => aria::remove_partial(&d.path),
                    Kind::Native(o) if live => unsafe { let _ = o.Cancel(); },
                    Kind::Video(h, _) if live => h.cancel(),
                    _ => {}
                }
                self.dls.remove(i);
            }
            "stopseed" => { aria.map(|a| a.send(aria::Cmd::StopSeed(id))); }
            "open" if matches!(d.st, St::Done | St::Seed) => shell(&d.path, None),
            "phone" if matches!(d.st, St::Done | St::Seed) => {
                let p = PathBuf::from(&d.path);
                self.phone_send(vec![p]);
            }
            "vt" if !d.sha.is_empty() => {
                let u = format!("https://www.virustotal.com/gui/file/{}", d.sha);
                self.open(&u, false);
            }
            "folder" => {
                if Path::new(&d.path).exists() && !d.path.contains('"') {
                    shell("explorer.exe", Some(&format!("/select,\"{}\"", d.path)));
                } else {
                    shell(&d.dir, None);
                }
            }
            "native" => {
                // aria2 không tải được: nhờ trình duyệt tải lại bằng phiên đăng nhập của tab
                let u = d.url.clone();
                self.dls.remove(i);
                self.native_once.insert(u.clone());
                self.open(&u, false);
            }
            _ => {}
        }
        self.push_dls();
        self.dirty();
    }

    fn unfinished_path() -> PathBuf {
        config::data_dir().join("unfinished.json")
    }

    fn load_unfinished(&mut self) {
        let p = Self::unfinished_path();
        let v: Vec<config::Unfinished> = config::load(&p);
        // cửa sổ này nhận việc; xoá file để cửa sổ thứ hai không tải trùng
        let _ = std::fs::remove_file(&p);
        for u in v {
            let name = urls::safe_name(&u.name);
            let path = Path::new(&u.dir).join(&name);
            if !u.torrent.is_empty() {
                let id = self.next;
                self.next += 1;
                self.add_dl(id, Kind::Torrent { loaded: false, src: u.torrent, select: u.select }, &path, String::new(), String::new(), u.total);
                if let Some(d) = self.dls.last_mut() {
                    d.st = St::Paused;
                    d.done = u.done;
                }
                continue;
            }
            if !urls::is_web(&u.url) || !Path::new(&format!("{}.aria2", path.display())).exists() {
                continue;
            }
            let id = self.next;
            self.next += 1;
            self.add_dl(id, Kind::Aria { loaded: false }, &path, u.url, u.referer, u.total);
            if let Some(d) = self.dls.last_mut() {
                d.st = St::Paused;
                d.done = u.done;
            }
        }
    }

    // ------------------------------------------------------------------ video

    pub(super) fn video_start(&mut self, what: CookieUse, with_cookies: bool) {
        let Some((url, wv)) = self.cur().map(|t| (t.url.clone(), t.wv.clone())) else { return };
        if !urls::is_web(&url) {
            return self.toast("Hãy mở trang có video trước");
        }
        if video::locate().is_none() {
            return self.toast("Cần cài bộ công cụ video trước");
        }
        let what = match what {
            CookieUse::VideoInfo(_) => {
                self.video = json!({"url": url, "busy": true});
                CookieUse::VideoInfo(url.clone())
            }
            CookieUse::VideoGet(_, w) => CookieUse::VideoGet(url.clone(), w),
            o => o,
        };
        self.dirty();
        match wv {
            Some(w) if with_cookies => view::cookies(&self.sh, &w, &url, what),
            _ => self.on_cookies(String::new(), String::new(), what),
        }
    }

    // ------------------------------------------------------------------ sự kiện từ luồng nền

    pub(super) fn on_core(&mut self, e: CoreEv) {
        match e {
            CoreEv::Shield(engine, time) => {
                *self.sh.shield.borrow_mut() = Some(engine);
                self.shield_time = time;
                self.release();
            }
            CoreEv::Scam(l) => {
                *self.sh.scam.borrow_mut() = Some(l);
                self.sh.dirty.set(true);
                self.release();
            }
            CoreEv::ShieldMsg(m) => self.toast(&m),
            CoreEv::Probe { id, result } => self.on_probe(id, result),
            CoreEv::Aria(list) => {
                for s in list {
                    let Some(d) = self.dls.iter_mut().find(|d| d.id == s.key) else { continue };
                    if s.total > 0 {
                        d.total = s.total;
                    }
                    d.done = s.done;
                    d.speed = if s.state == aria::State::Active { s.speed } else { 0 };
                    d.conns = s.conns;
                    d.map = s.map;
                    if !s.path.is_empty() {
                        d.path = s.path.replace('/', "\\");
                        d.name = Path::new(&d.path).file_name().map(|n| n.to_string_lossy().into()).unwrap_or(d.name.clone());
                    }
                    if let Some(n) = s.bt.as_ref().map(|b| &b.name).filter(|n| !n.is_empty()) {
                        d.name = n.clone();
                    }
                    if s.bt.is_some() {
                        d.bt = s.bt;
                    }
                    let was = d.st;
                    d.st = match s.state {
                        aria::State::Meta => St::Meta,
                        aria::State::Pick => St::Pick,
                        aria::State::Seeding => St::Seed,
                        aria::State::Active | aria::State::Waiting => St::Active,
                        aria::State::Paused => St::Paused,
                        aria::State::Done => St::Done,
                        aria::State::Error => St::Error,
                    };
                    d.error = s.error;
                    if matches!(d.st, St::Done | St::Seed) && was != St::Seed {
                        match &d.bt {
                            Some(b) => b.files.iter().filter(|f| f.3).for_each(|f| aria::mark_of_the_web(&f.4.replace('/', "\\"), None)),
                            None => aria::mark_of_the_web(&d.path, (!self.sh.private.get()).then_some(d.url.as_str())),
                        }
                        let (m, id) = (format!("Đã tải xong {}", d.name), d.id);
                        self.toast(&m);
                        self.scan(id);
                    }
                }
                self.push_dls();
            }
            CoreEv::AriaFailed { key, error } => {
                if let Some(d) = self.dls.iter_mut().find(|d| d.id == key) {
                    d.st = St::Error;
                    d.error = error;
                }
                self.push_dls();
            }
            CoreEv::Update { running, updated, failed } => self.on_update(running, updated, failed),
            CoreEv::ExtReady(r) => self.on_ext_ready(r),
            CoreEv::ExtFolder(p) => self.on_ext_ready(ext::read(Path::new(&p)).map(Box::new)),
            CoreEv::ExtUpdate(n) => self.on_ext_update(*n),
            CoreEv::History(h) => self.hist = Some(h),
            CoreEv::NewVersion(r) => {
                self.toast(&if r.setup.is_some() { format!("Có D-Browser {}, sẽ tự cài khi bạn đóng trình duyệt", r.version) } else { format!("Có D-Browser {}. Xem trong Menu và cài đặt", r.version) });
                self.newer = Some(r);
                self.sh.dirty.set(true);
            }
            CoreEv::Online(id, sha, r) => self.on_online(id, sha, r),
            CoreEv::Scanned(id, r) => self.on_scanned(id, r),
            CoreEv::Suggest(q, v) => {
                self.sug_web = (q.clone(), v);
                self.post_suggestions(&q);
            }
            CoreEv::Weather(p, d) => self.on_weather(p, d),
            CoreEv::Located(r) => self.on_located(r),
            CoreEv::Mic(n, v) => self.on_mic(n, v),
            CoreEv::MicGet(p, d) => self.on_mic_get(p, d),
            CoreEv::Icons(v) => self.on_site_icons(v),
            CoreEv::Share => self.on_phone_change(),
            CoreEv::ShareReady(n, fw) => self.on_phone_ready(n, fw),
            CoreEv::ShareFiles(v) => self.phone_send(v),
            CoreEv::Hello { ok, enable } => self.on_hello(ok, enable),
            CoreEv::Marks(r) => self.on_marks(r),
            e @ (CoreEv::BackupSaved(_) | CoreEv::BackupPicked(_) | CoreEv::BackupOpened(_)) => self.on_backup(e),
            CoreEv::Torrent(Ok(b)) => self.on_torrent_file(b),
            CoreEv::Torrent(Err(e)) => self.toast(&format!("Không lấy được file torrent: {e}")),
            CoreEv::Tool { name, pct, done, error, quiet } => {
                if done {
                    if let Some(m) = self.installing.as_object_mut() {
                        m.remove(&name);
                    }
                    match error {
                        _ if quiet => {}
                        Some(e) => self.toast(&format!("Không cài được {name}: {e}")),
                        None => self.toast(&format!("Đã cài {name}")),
                    }
                } else {
                    self.installing[name.as_str()] = json!(pct);
                }
                self.dirty();
            }
            CoreEv::VideoInfo { url, result } => {
                if self.video["url"] == json!(url) {
                    self.video = match result {
                        Ok(i) => json!({"url": url, "info": i}),
                        Err(e) => json!({"url": url, "error": e}),
                    };
                    self.dirty();
                }
            }
            CoreEv::Video { key, ev } => {
                let Some(d) = self.dls.iter_mut().find(|d| d.id == key) else { return };
                match ev {
                    video::Progress::Part { done, total, speed } => {
                        d.st = St::Active;
                        (d.done, d.total, d.speed) = (done, total, speed);
                    }
                    video::Progress::Post => {
                        d.st = St::Post;
                        d.speed = 0;
                    }
                    video::Progress::Name(n) => d.name = n,
                    video::Progress::Done(p) => {
                        d.st = St::Done;
                        d.speed = 0;
                        d.name = Path::new(&p).file_name().map(|n| n.to_string_lossy().into()).unwrap_or_default();
                        d.total = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        d.done = d.total;
                        aria::mark_of_the_web(&p, None);
                        d.path = p;
                        let (m, id) = (format!("Đã tải xong {}", d.name), d.id);
                        self.toast(&m);
                        self.scan(id);
                    }
                    video::Progress::Failed(e) => {
                        d.st = St::Error;
                        d.error = e;
                    }
                }
                self.push_dls();
            }
            CoreEv::Folder(p) => {
                self.cfg.download_dir = p;
                self.save();
                self.dirty();
            }
        }
    }

    /// Mở các trang đang chờ bộ lọc.
    fn release(&mut self) {
        for (id, u) in std::mem::take(&mut self.held) {
            self.go(id, u);
        }
        self.dirty();
    }

    fn tick(&mut self) {
        if !self.held.is_empty() && self.started.elapsed() > Duration::from_secs(4) {
            self.release();
        }
        #[cfg(feature = "selftest")]
        self.selftest();
        // Nhiều trang cũ để cổng HTTPS "treo" thay vì từ chối: không bắt người dùng chờ hết 20 giây
        let slow: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| t.loading && t.show == Show::Web)
            .filter_map(|t| t.upgraded.as_ref().filter(|u| u.1.elapsed() > Duration::from_secs(8)).map(|u| (t.id, u.0.clone())))
            .collect();
        for (id, from) in slow {
            self.warn(id, from, Show::HttpWarn);
        }
        self.save_session();
        self.auto_sleep();
        self.auto_lock();
        self.phone_tick();
        let now = Instant::now();
        self.side_fit();
        for a in self.pair_now().map(|p| vec![p.l, p.r]).unwrap_or(vec![self.active]) {
            let Some(t) = self.tab(a) else { continue };
            if t.collect_at.first().is_some_and(|x| *x <= now) {
                t.collect_at.remove(0);
                if let Some(wv) = t.wv.clone() {
                    view::collect(&self.sh, a, &wv);
                }
            }
        }
        let mut changed = false;
        let mut finished = vec![];
        let mut grabbed = vec![];
        for d in &mut self.dls {
            let Kind::Native(op) = &d.kind else { continue };
            if !matches!(d.st, St::Active) {
                continue;
            }
            changed = true;
            unsafe {
                let (mut n, mut t, mut s) = (0i64, 0i64, COREWEBVIEW2_DOWNLOAD_STATE::default());
                let _ = op.BytesReceived(&mut n);
                let _ = op.TotalBytesToReceive(&mut t);
                let _ = op.State(&mut s);
                d.done = n.max(0) as u64;
                if t > 0 {
                    d.total = t as u64;
                }
                let dt = d.seen.1.elapsed().as_secs_f64();
                if dt > 0.9 {
                    d.speed = (d.done.saturating_sub(d.seen.0) as f64 / dt) as u64;
                    d.seen = (d.done, now);
                }
                if s == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                    d.st = St::Done;
                    d.speed = 0;
                    if d.grab {
                        grabbed.push(d.id);
                    } else {
                        finished.push((d.id, d.name.clone()));
                    }
                } else if s == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                    d.st = St::Error;
                    d.speed = 0;
                    let mut r = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
                    let _ = op.InterruptReason(&mut r);
                    d.error = match r {
                        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_MALICIOUS | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_SECURITY_CHECK_FAILED => "File bị chặn vì có dấu hiệu độc hại".into(),
                        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NO_SPACE => "Ổ đĩa không đủ chỗ trống".into(),
                        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_ACCESS_DENIED => "Không có quyền ghi vào thư mục tải về".into(),
                        _ => format!("Tải bị gián đoạn (mã {})", r.0),
                    };
                }
            }
        }
        for id in grabbed {
            if let Some(i) = self.dls.iter().position(|d| d.id == id) {
                let p = self.dls.remove(i).path;
                let b = std::fs::read(&p).map_err(|e| e.to_string());
                let _ = std::fs::remove_file(&p);
                self.on_core(CoreEv::Torrent(b));
            }
        }
        for (id, n) in finished {
            self.toast(&format!("Đã tải xong {n}"));
            self.scan(id);
        }
        if changed {
            self.push_dls();
        }
    }

    // ------------------------------------------------------------------ lưu và đóng

    pub(super) fn save(&self) {
        let _ = config::save(&settings_path(), &self.cfg);
    }

    /// Lưu kích thước cửa sổ. Đọc lại file trước để không đè lên cài đặt vừa đổi ở cửa sổ khác.
    fn save_window(&mut self) {
        let path = settings_path();
        if path.exists() {
            self.cfg = config::settings(&path);
        }
        let hwnd = self.sh.hwnd.get();
        if !self.fullscreen {
            let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            unsafe {
                if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                    let r = wp.rcNormalPosition;
                    let k = self.scale();
                    self.cfg.size = (((r.right - r.left) as f64 / k) as i32, ((r.bottom - r.top) as f64 / k) as i32);
                    self.cfg.maximized = IsZoomed(hwnd).as_bool();
                }
            }
        }
        self.save();
    }

    pub(super) fn on_close(&mut self, force: bool) {
        if self.closing {
            self.destroy = true;
            return;
        }
        // aria2 tải tiếp được ở lần mở sau, các kiểu khác thì mất -> hỏi trước
        let private = self.sh.private.get();
        let losing = self.dls.iter().filter(|d| matches!(d.st, St::Active | St::Post | St::Meta) && (private || !matches!(d.kind, Kind::Aria { .. } | Kind::Torrent { .. }))).count() + self.phone.srv.as_ref().map_or(0, |s| s.active());
        if losing > 0 && !force && !self.asked_close && self.ui_ready {
            self.asked_close = true;
            self.set_fullscreen(false);
            self.post(json!({"t":"confirmclose","n":losing}));
            return;
        }
        self.closing = true;
        self.save_window();
        if self.cfg.clear_on_exit && !private && self.svc.is_some() {
            unsafe {
                let _ = ShowWindow(self.sh.hwnd.get(), SW_HIDE);
                SetTimer(Some(self.sh.hwnd.get()), window::TIMER_QUIT, 6000, None);
            }
            self.clear_data(true);
        } else {
            self.destroy = true;
        }
    }

    /// Dọn dẹp ngay trước khi huỷ cửa sổ.
    pub fn shutdown(&mut self) {
        self.trans_drop();
        // cửa sổ cuối cùng đóng lại thì cài bản mới; đang khởi động lại để đổi thiết lập thì để lần sau
        if !self.running.others() && !window::RELAUNCH.with(|r| r.get()) {
            window::UPGRADE.with(|u| *u.borrow_mut() = self.newer.take());
        }
        let private = self.sh.private.get();
        unsafe {
            let _ = ShowWindow(self.sh.hwnd.get(), SW_HIDE);
        }
        for d in &self.dls {
            match &d.kind {
                Kind::Video(h, _) if matches!(d.st, St::Active | St::Post) => h.cancel(),
                Kind::Torrent { loaded: true, .. } if private && !matches!(d.st, St::Done | St::Seed) => self.aria_send(aria::Cmd::Cancel(d.id)),
                Kind::Aria { loaded: true } if private && matches!(d.st, St::Active | St::Paused | St::Error) => self.aria_send(aria::Cmd::Cancel(d.id)),
                _ => {}
            }
        }
        self.phone.srv = None;
        let wipe = self.cfg.clear_on_exit && !private;
        self.finish_session(wipe);
        if let (true, Some(h)) = (wipe, &mut self.hist) {
            h.clear(0);
        }
        self.aria.take(); // chờ aria2 ghi trạng thái rồi tắt
        if !private {
            let v: Vec<_> = self
                .dls
                .iter()
                .filter(|d| match &d.kind {
                    Kind::Aria { .. } => matches!(d.st, St::Active | St::Paused),
                    Kind::Torrent { src, .. } => !src.is_empty() && matches!(d.st, St::Active | St::Paused | St::Meta | St::Pick),
                    _ => false,
                })
                .map(|d| config::Unfinished {
                    torrent: if let Kind::Torrent { src, .. } = &d.kind { src.clone() } else { String::new() },
                    select: if let Kind::Torrent { select, .. } = &d.kind { select.clone() } else { None },
                    url: d.url.clone(), dir: d.dir.clone(), name: d.name.clone(), referer: d.referer.clone(), total: d.total, done: d.done })
                .collect();
            let p = Self::unfinished_path();
            if !v.is_empty() {
                let mut all: Vec<config::Unfinished> = config::load(&p);
                all.extend(v);
                let _ = config::save(&p, &all);
            }
        }
        unsafe {
            for t in self.tabs.drain(..).chain(self.spaces.drain()).chain(self.peek.take().map(|p| p.tab)) {
                if let Some(c) = t.ctl {
                    let _ = c.Close();
                }
            }
            for s in self.side.drain(..) {
                if let Some(c) = s.ctl {
                    let _ = c.Close();
                }
            }
            if let Some((c, _)) = self.svc.take() {
                let _ = c.Close();
            }
            if let Some((c, _)) = self.ui.take() {
                let _ = c.Close();
            }
        }
    }
}

fn place(h: HWND, x: i32, y: i32, w: i32, hh: i32, z: HWND) {
    unsafe {
        let _ = SetWindowPos(h, Some(z), x, y, w.max(0), hh.max(0), SWP_NOACTIVATE);
    }
}

/// Chỉ gửi phần gốc (https://trang.vn/) làm Referer, giống chính sách mặc định của Chromium.
fn origin_only(u: &str) -> String {
    url::Url::parse(u).ok().filter(|u| u.host().is_some()).map(|u| format!("{}/", u.origin().ascii_serialization())).unwrap_or_default()
}

fn percent(s: &str) -> String {
    url::form_urlencoded::parse(format!("a={}", s.replace('+', "%2B")).as_bytes()).next().map(|x| x.1.into_owned()).unwrap_or_default()
}

pub fn settings_path() -> PathBuf {
    config::data_dir().join("settings.json")
}
