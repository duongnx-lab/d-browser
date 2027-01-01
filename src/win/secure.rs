//! Khoá trình duyệt, hỏi quyền theo trang, và áp dụng thiết lập mạng.
use super::app::App;
use super::*;
use crate::core::{config, doh, guard, net};
use serde_json::{json, Value};
use std::time::Duration;
use windows::core::Interface;
use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

/// Một yêu cầu quyền đang chờ người dùng trả lời.
pub struct Ask {
    pub tab: u32,
    pub host: String,
    pub kind: &'static str,
    pub args: ICoreWebView2PermissionRequestedEventArgs,
    pub deferral: ICoreWebView2Deferral,
}

impl Ask {
    fn answer(self, allow: bool) {
        unsafe {
            let _ = self.args.SetState(if allow { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY });
            let _ = self.deferral.Complete();
        }
    }
}

fn perms_path() -> std::path::PathBuf {
    config::data_dir().join("permissions.json")
}

pub fn load_perms() -> guard::Perms {
    config::load(&perms_path())
}

/// Windows Hello (vân tay, khuôn mặt, PIN của máy). Chạy ở luồng riêng vì phải chờ người dùng.
fn hello(hwnd: isize, done: impl FnOnce(bool) + Send + 'static) {
    std::thread::spawn(move || {
        let r = (|| -> windows::core::Result<bool> {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
                let f = windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
                let op: windows_future::IAsyncOperation<UserConsentVerificationResult> = f.RequestVerificationForWindowAsync(HWND(hwnd as _), &hs(&crate::core::lang::tr("Mở khoá D-Browser")))?;
                Ok(op.join()? == UserConsentVerificationResult::Verified)
            }
        })();
        done(r.unwrap_or(false));
    });
}

impl App {
    // ------------------------------------------------------------------ khoá

    pub(super) fn lock(&mut self) {
        if self.cfg.lock.is_empty() || self.locked {
            return;
        }
        self.locked = true;
        self.trans_close();
        self.ext_close();
        self.set_fullscreen(false);
        self.layout();
        self.focus_ui();
        self.set_title();
        self.sh.dirty.set(true);
    }

    pub(super) fn unlock(&mut self) {
        if !std::mem::take(&mut self.locked) {
            return;
        }
        if self.tabs.is_empty() {
            self.begin();
        }
        self.layout();
        self.set_title();
        self.sh.dirty.set(true);
        let v = std::mem::take(&mut self.pending_links);
        if !v.is_empty() {
            self.open_external(v);
        }
    }

    /// Tự khoá khi máy không có thao tác nào đủ lâu, trừ lúc đang xem video.
    pub(super) fn auto_lock(&mut self) {
        if self.cfg.lock.is_empty() || self.cfg.lock_after == 0 || self.locked || self.fullscreen || self.cur().is_some_and(|t| t.audio) {
            return;
        }
        let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        let idle = unsafe {
            if !GetLastInputInfo(&mut i).as_bool() {
                return;
            }
            GetTickCount().wrapping_sub(i.dwTime)
        };
        if Duration::from_millis(idle as u64) >= Duration::from_secs(self.cfg.lock_after as u64 * 60) {
            self.lock();
        }
    }

    // ------------------------------------------------------------------ quyền

    /// Chỉ hỏi cho trang đang nhìn thấy; tab nền phải đợi tới khi được mở.
    pub(super) fn cur_ask(&self) -> Option<usize> {
        self.asks.iter().position(|a| self.visible(a.tab) || self.side_now().is_some_and(|s| s.id == a.tab))
    }

    pub(super) fn on_ask(&mut self, a: Ask) {
        if a.tab == self.active {
            self.set_fullscreen(false);
        }
        self.asks.push(a);
        self.layout();
        self.sh.dirty.set(true);
    }

    pub(super) fn drop_asks(&mut self, tab: u32) {
        if !self.asks.iter().any(|a| a.tab == tab) {
            return;
        }
        let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.asks).into_iter().partition(|a| a.tab == tab);
        self.asks = keep;
        gone.into_iter().for_each(|a| a.answer(false));
        self.layout();
        self.sh.dirty.set(true);
    }

    pub(super) fn set_perm(&mut self, host: &str, kind: &str, v: Option<bool>) {
        let mut p = self.sh.perms.borrow_mut();
        // cửa sổ ẩn danh chỉ nhớ trong bộ nhớ
        if !self.sh.private.get() {
            *p = load_perms();
        }
        let e = p.entry(host.to_string()).or_default();
        match v {
            Some(b) => {
                e.insert(kind.to_string(), b);
            }
            None => {
                e.remove(kind);
            }
        }
        p.retain(|_, m| !m.is_empty());
        if !self.sh.private.get() {
            let _ = config::save(&perms_path(), &*p);
        }
        self.sh.dirty.set(true);
    }

    // ------------------------------------------------------------------ giao diện

    pub(super) fn secure_state(&self, url: &str) -> Value {
        let name = |k: &str| guard::KINDS.iter().find(|x| x.0 == k).map(|x| x.1).unwrap_or("quyền khác");
        let here = crate::core::urls::host(url);
        let list: Vec<Value> = self.sh.perms.borrow().iter().flat_map(|(h, m)| m.iter().map(|(k, v)| json!({"host": h, "kind": k, "name": name(k), "allow": v, "here": *h == here})).collect::<Vec<_>>()).collect();
        let c = &self.cfg;
        let now = crate::core::launch::plan(c);
        json!({
            "locked": self.locked, "lockWait": self.gate.wait(),
            "newer": self.newer.as_ref().map(|r| json!({"v": r.version, "ready": r.setup.is_some()})),
            "ask": self.cur_ask().map(|i| &self.asks[i]).map(|a| json!({"host": a.host, "kind": a.kind, "what": name(a.kind)})),
            "perms": list,
            "sec": {"lock": !c.lock.is_empty(), "after": c.lock_after, "hello": c.lock_hello, "net": c.net_mode, "doh": c.doh, "proxy": c.proxy,
                "restart": !now.same_net(&self.launch)},
            "dohs": doh::PROVIDERS.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>(),
        })
    }

    pub(super) fn on_secure_msg(&mut self, v: &Value) -> bool {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        match v["t"].as_str().unwrap_or("") {
            "unlock" => {
                let hash = self.cfg.lock.clone();
                if self.gate.check(&hash, &s("pin")) {
                    self.unlock();
                } else {
                    self.post(json!({"t": "badpin", "wait": self.gate.wait()}));
                }
            }
            "hello" => {
                if self.cfg.lock_hello && self.locked {
                    self.ask_hello(false);
                }
            }
            "lock" => self.lock(),
            "ask" => {
                if let Some(a) = self.cur_ask().map(|i| self.asks.remove(i)) {
                    let (host, kind, allow) = (a.host.clone(), a.kind, s("v") != "block");
                    a.answer(allow);
                    if s("v") != "once" {
                        self.set_perm(&host, kind, Some(allow));
                    }
                    self.layout();
                    self.sh.dirty.set(true);
                }
            }
            "perm" => self.set_perm(&s("host"), &s("kind"), v["v"].as_bool()),
            "pin" => {
                // đổi hoặc bỏ mã phải biết mã cũ
                let hash = self.cfg.lock.clone();
                if !hash.is_empty() && !self.gate.check(&hash, &s("old")) {
                    self.post(json!({"t": "badpin", "wait": self.gate.wait()}));
                    return true;
                }
                let new = s("new");
                if new.is_empty() {
                    self.cfg.lock.clear();
                    self.cfg.lock_hello = false;
                    self.toast("Đã tắt khoá trình duyệt");
                } else if guard::valid_pin(&new) {
                    self.cfg.lock = guard::hash_pin(&new).unwrap_or_default();
                    self.toast("Đã đặt mã khoá");
                } else {
                    self.toast("Mã cần ít nhất 4 ký tự");
                    return true;
                }
                self.save();
                self.post(json!({"t": "pinok"}));
                self.sh.dirty.set(true);
            }
            "lockset" => {
                match s("k").as_str() {
                    "after" => self.cfg.lock_after = v["v"].as_u64().unwrap_or(0).min(600) as u32,
                    // bật Hello thì phải xác thực được một lần
                    "hello" if v["v"].as_bool() == Some(true) => return { self.ask_hello(true); true },
                    "hello" => self.cfg.lock_hello = false,
                    _ => {}
                }
                self.save();
                self.sh.dirty.set(true);
            }
            "net" => {
                let mode = s("mode");
                if mode == "proxy" {
                    match net::clean_proxy(&s("proxy")) {
                        Some(p) => self.cfg.proxy = p,
                        None => return { self.toast("Địa chỉ proxy chưa đúng. Ví dụ: socks5://127.0.0.1:1080"); true },
                    }
                }
                if doh::PROVIDERS.iter().any(|p| p.0 == s("doh")) {
                    self.cfg.doh = s("doh");
                }
                if self.cfg.doh_port == 0 {
                    self.cfg.doh_port = doh::free_port();
                }
                if matches!(mode.as_str(), "system" | "doh" | "proxy") {
                    self.cfg.net_mode = mode;
                }
                self.save();
                self.sh.dirty.set(true);
            }
            "upgrade" => match &self.newer {
                Some(r) if r.setup.is_none() => self.open(&format!("{}/releases/latest", crate::core::selfup::REPO), false),
                Some(_) if self.running.others() => self.toast("Hãy đóng các cửa sổ D-Browser khác trước, rồi bấm lại"),
                Some(_) => {
                    window::UPGRADE_OPEN.with(|r| r.set(true));
                    self.on_close(false);
                }
                None => {}
            },
            "restart" => {
                if self.running.others() {
                    self.toast("Hãy đóng các cửa sổ D-Browser khác trước, rồi bấm lại");
                } else {
                    window::RELAUNCH.with(|r| r.set(true));
                    self.on_close(false);
                }
            }
            _ => return false,
        }
        true
    }

    fn ask_hello(&self, enable: bool) {
        let (bus, h) = (self.bus.clone(), self.sh.hwnd.get().0 as isize);
        hello(h, move |ok| bus.send(crate::core::CoreEv::Hello { ok, enable }));
    }

    pub(super) fn on_hello(&mut self, ok: bool, enable: bool) {
        if enable {
            self.cfg.lock_hello = ok;
            self.toast(if ok { "Đã bật mở khoá bằng Windows Hello" } else { "Windows Hello chưa xác nhận được" });
            self.save();
            self.sh.dirty.set(true);
        } else if ok {
            self.unlock();
        }
    }

    /// WebView2 chưa sẵn sàng: thường do tiến trình của lần chạy trước còn đang tắt. Thử lại vài lần.
    pub(super) fn retry_env(&mut self) -> bool {
        self.env_tries += 1;
        if self.env_tries > 14 || self.started.elapsed() > Duration::from_secs(40) {
            return false;
        }
        window::retry_later(self.sh.hwnd.get());
        true
    }

    pub(super) fn new_launch_state() -> (crate::core::session::Session, crate::core::launch::Launch) {
        let dir = config::data_dir().join("running");
        let s = crate::core::session::Session::new(dir.clone());
        s.take(); // dọn file khoá của các lần chạy đã tắt
        let l = crate::core::launch::decide(&dir.join("launch.json"), s.others(), &config::settings(&app::settings_path()));
        crate::core::launch::apply(&l);
        (s, l)
    }
}

/// Loại quyền mà D-Browser tự hỏi và nhớ được.
pub fn kind_of(k: COREWEBVIEW2_PERMISSION_KIND) -> Option<&'static str> {
    Some(match k {
        COREWEBVIEW2_PERMISSION_KIND_CAMERA => "camera",
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => "micro",
        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => "vitri",
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => "clipboard",
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => "thongbao",
        _ => return None,
    })
}

pub fn wire_permissions(sh: &std::rc::Rc<Shared>, id: u32, wv: &ICoreWebView2) -> windows::core::Result<()> {
    let s = sh.clone();
    let mut tk = 0;
    unsafe {
        wv.add_PermissionRequested(
            &webview2_com::PermissionRequestedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let mut k = COREWEBVIEW2_PERMISSION_KIND::default();
                a.PermissionKind(&mut k)?;
                if let Ok(a3) = a.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                    a3.SetSavesInProfile(false)?; // D-Browser tự quản lý việc nhớ
                }
                let host = crate::core::urls::host(&gs(|p| a.Uri(p)));
                if let Some(kind) = kind_of(k) {
                    let known = s.perms.borrow().get(&host).and_then(|m| m.get(kind)).copied();
                    // trang tự đòi gửi thông báo mà người dùng chưa bấm gì thì chặn luôn, khỏi hỏi
                    let quiet = kind == "thongbao" && !gb(|p| a.IsUserInitiated(p));
                    match known {
                        Some(v) => a.SetState(if v { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY })?,
                        None if quiet || host.is_empty() => a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?,
                        None => {
                            let deferral = a.GetDeferral()?;
                            s.push(Ev::Ask(Ask { tab: id, host, kind, args: a, deferral }));
                        }
                    }
                } else if matches!(
                    k,
                    COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS | COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES | COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT
                ) {
                    a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                }
                Ok(())
            })),
            &mut tk,
        )
    }
}

