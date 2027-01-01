//! Bảng nhỏ dịch đoạn bôi đen: một cửa sổ nổi riêng cạnh con trỏ, nên trang bên dưới vẫn cuộn và xem được.
//! Phần tiêu đề là nội dung nhúng sẵn; bên dưới là trang Google Dịch chính thức, nạp như trong một tab.
//! (Từ 9/2026 Google chặn đường dịch dành cho chương trình, nên không gọi thẳng dịch vụ đó nữa.)
use super::app::App;
use super::*;
use crate::core::lang::{self, tr};
use crate::core::translate;
use serde_json::{json, Value};
use std::rc::Rc;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, CreateCoreWebView2ControllerCompletedHandler, NavigationCompletedEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
    WebMessageReceivedEventHandler,
};
use windows::core::{w, Interface};
use windows::Win32::Foundation::{LRESULT, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const WIDTH: i32 = 460;
const HEIGHT: i32 = 540;
/// Chiều cao tiêu đề và dòng báo đoạn bị cắt, khớp với ui/trans.html.
const HEAD: i32 = 42;
const TIP: i32 = 26;
/// Trang Google Dịch thu nhỏ để thấy cả câu gốc lẫn bản dịch.
const ZOOM: f64 = 0.8;

/// Đoạn dài thì bản dịch nằm khuất bên dưới: đợi nó hiện rồi cuộn tới. Không tìm thấy thì để nguyên trang.
fn reveal(to: &str) -> String {
    format!(
        r#"(()=>{{const L={};let n=0;const t=setInterval(()=>{{if(++n>40)return clearInterval(t);if(scrollY>4)return clearInterval(t);
const e=[...document.querySelectorAll('[lang="'+L+'"]')].find(e=>!/^(HTML|BODY|TEXTAREA|INPUT)$/.test(e.tagName)&&(e.innerText||"").trim()&&e.getBoundingClientRect().height>0);
if(!e)return;clearInterval(t);const b=e.getBoundingClientRect();if(b.bottom+50>innerHeight)scrollTo(0,scrollY+b.top-100)}},150)}})()"#,
        json!(to)
    )
}

thread_local! {
    static BLUR: RefCell<Option<(HWND, Rc<Shared>)>> = const { RefCell::new(None) };
}

#[derive(Default)]
pub(super) struct Trans {
    hwnd: HWND,
    view: Option<(ICoreWebView2Controller, ICoreWebView2)>,
    ready: bool,
    open: bool,
    pinned: bool,
    /// Trang Google Dịch: cửa sổ con, khung nạp, và đã nạp xong để hiện chưa.
    host: HWND,
    web: Option<(ICoreWebView2Controller, ICoreWebView2)>,
    shown: bool,
    text: String,
    cut: bool,
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        // người dùng bấm về cửa sổ trình duyệt thì đóng bảng (trừ khi đã ghim)
        WM_ACTIVATE if w.0 & 0xffff == 0 => {
            BLUR.with(|b| {
                if let Ok(Some((main, s))) = b.try_borrow().as_deref() {
                    if l.0 == main.0 as isize {
                        s.push(Ev::TransBlur);
                    }
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = ShowWindow(h, SW_HIDE);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}

fn html() -> String {
    let ui = include_str!("../../ui/index.html");
    let part = |a: &str, b: &str| ui.split_once(a).and_then(|x| x.1.split_once(b)).map_or("", |x| x.0);
    // bảng màu lấy từ khung giao diện chính để hai nơi luôn giống nhau
    let root = format!(":root{{color-scheme:{}", part(":root{color-scheme:", "\n*{box-sizing"));
    let skin = part("let ACC=", "const $=s=>");
    let mut h = include_str!("../../ui/trans.html").replace("/*ROOT*/", &root).replace("/*SKIN*/", &format!("let ACC={skin}")).replace("{{vi}}", if lang::english() { "en" } else { "vi" });
    while let Some((a, b)) = h.split_once("{{") {
        let Some((key, rest)) = b.split_once("}}") else { break };
        h = format!("{a}{}{rest}", tr(key).replace('"', "&quot;"));
    }
    h
}

impl App {
    fn tr_post(&self, v: Value) {
        if let Some((_, wv)) = self.trans.view.as_ref().filter(|_| self.trans.ready) {
            unsafe {
                let _ = wv.PostWebMessageAsJson(&hs(&v.to_string()));
            }
        }
    }

    pub(super) fn trans_open(&mut self, text: &str) {
        let (text, mut cut) = translate::clip(text);
        if text.is_empty() || self.locked {
            return;
        }
        cut |= translate::web(&text, &self.cfg.to_lang).1;
        let main = self.sh.hwnd.get();
        let t = &mut self.trans;
        (t.text, t.cut, t.pinned, t.open) = (text, cut, false, true);
        t.shown = false;
        if t.hwnd.is_invalid() {
            unsafe {
                let inst = GetModuleHandleW(None).ok().map(Into::into);
                RegisterClassExW(&WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_DROPSHADOW, lpfnWndProc: Some(proc), hInstance: inst.unwrap_or_default(),
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("DBrowserTrans"), ..Default::default()
                });
                t.hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, w!("DBrowserTrans"), &hs(&tr("Dịch")), WS_POPUP | WS_CLIPCHILDREN, 0, 0, 0, 0, Some(main), None, inst, None).unwrap_or_default();
                if t.hwnd.is_invalid() {
                    return;
                }
                t.host = window::child(t.hwnd);
                let round = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(t.hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, size_of_val(&round) as u32);
            }
            BLUR.with(|b| *b.borrow_mut() = Some((main, self.sh.clone())));
        }
        self.trans_place();
        if self.trans.view.is_some() {
            self.trans_show();
        } else {
            let s = self.sh.clone();
            let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, c| {
                s.push(Ev::TransView(c.filter(|_| hr.is_ok())));
                Ok(())
            }));
            let env = self.sh.env.borrow().clone();
            if env.ok_or_else(windows::core::Error::empty).and_then(|e| view::controller(&e, self.trans.hwnd, self.sh.private.get(), None, &done)).is_err() {
                self.toast("Chưa dịch được, hãy thử lại");
            }
        }
    }

    /// Đặt bảng ngay dưới con trỏ, không tràn khỏi màn hình đang dùng.
    fn trans_place(&mut self) {
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut mi);
            let (r, k) = (mi.rcWork, GetDpiForWindow(self.sh.hwnd.get()) as i32);
            let (w, hh) = (WIDTH * k / 96, (HEIGHT * k / 96).min(r.bottom - r.top - 16));
            let x = (p.x - w / 4).min(r.right - w - 8).max(r.left + 8);
            let y = (p.y + 14 * k / 96).min(r.bottom - hh - 8).max(r.top + 8);
            let _ = SetWindowPos(self.trans.hwnd, None, x, y, w, hh, SWP_NOACTIVATE | SWP_NOZORDER);
        }
        self.trans_fit();
    }

    fn trans_fit(&self) {
        let t = &self.trans;
        unsafe {
            let mut c = RECT::default();
            let _ = GetClientRect(t.hwnd, &mut c);
            if let Some((ctl, _)) = &t.view {
                let _ = ctl.SetBounds(c);
            }
            let top = (HEAD + if t.cut { TIP } else { 0 }) * GetDpiForWindow(t.hwnd) as i32 / 96;
            let (w, h) = (c.right, (c.bottom - top).max(0));
            let _ = SetWindowPos(t.host, Some(HWND_TOP), 0, top, w, h, SWP_NOACTIVATE);
            if let Some((ctl, _)) = &t.web {
                let _ = ctl.SetBounds(RECT { left: 0, top: 0, right: w, bottom: h });
                let _ = ctl.SetIsVisible(t.open && t.shown);
            }
            let _ = ShowWindow(t.host, if t.open && t.shown { SW_SHOWNA } else { SW_HIDE });
        }
    }

    pub(super) fn trans_view(&mut self, c: Option<ICoreWebView2Controller>) {
        let Some(c) = c else { return self.toast("Chưa dịch được, hãy thử lại") };
        let r = (|| -> windows::core::Result<ICoreWebView2> {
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
                let mut tk = 0;
                let s = self.sh.clone();
                wv.add_WebMessageReceived(
                    &WebMessageReceivedEventHandler::create(Box::new(move |_, a| {
                        if let Some(a) = a {
                            s.push(Ev::TransMsg(gs(|p| a.WebMessageAsJson(p))));
                        }
                        Ok(())
                    })),
                    &mut tk,
                )?;
                // chỉ nạp đúng một lần nội dung nhúng sẵn
                let first = Cell::new(true);
                wv.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, a| a.map(|a| a.SetCancel(!first.replace(false))).unwrap_or(Ok(())))), &mut tk)?;
                wv.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|_, a| a.map(|a| a.SetHandled(true)).unwrap_or(Ok(())))), &mut tk)?;
                start::scheme(&wv, &self.cfg.theme);
                wv.NavigateToString(&hs(&html()))?;
                Ok(wv)
            }
        })();
        match r {
            Ok(wv) => {
                self.trans.view = Some((c, wv));
                self.trans_fit();
            }
            Err(_) => self.toast("Chưa dịch được, hãy thử lại"),
        }
    }

    fn trans_show(&mut self) {
        if !self.trans.ready || !self.trans.open {
            return;
        }
        let langs: Vec<Value> = translate::LANGS.iter().map(|l| json!([l.0, l.1])).collect();
        self.tr_post(json!({"t": "open", "text": self.trans.text, "cut": self.trans.cut, "to": self.cfg.to_lang, "langs": langs, "accent": self.cfg.accent, "private": self.sh.private.get()}));
        unsafe {
            let _ = ShowWindow(self.trans.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.trans.hwnd);
            if let Some((c, _)) = &self.trans.view {
                let _ = c.SetIsVisible(true);
                let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
        self.trans_go();
    }

    /// Nạp trang Google Dịch với đoạn chữ và ngôn ngữ đích hiện tại.
    fn trans_go(&mut self) {
        self.trans.shown = false;
        self.trans_fit();
        if let Some((_, wv)) = &self.trans.web {
            let u = translate::web(&self.trans.text, &self.cfg.to_lang).0;
            unsafe {
                let _ = wv.Navigate(&hs(&u));
            }
            return;
        }
        let s = self.sh.clone();
        let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, c| {
            s.push(Ev::TransWeb(c.filter(|_| hr.is_ok())));
            Ok(())
        }));
        let env = self.sh.env.borrow().clone();
        if env.ok_or_else(windows::core::Error::empty).and_then(|e| view::controller(&e, self.trans.host, self.sh.private.get(), None, &done)).is_err() {
            self.trans_done(false);
        }
    }

    pub(super) fn trans_web(&mut self, c: Option<ICoreWebView2Controller>) {
        let Some(c) = c else { return self.trans_done(false) };
        let r = (|| -> windows::core::Result<ICoreWebView2> {
            unsafe {
                let wv = c.CoreWebView2()?;
                let st = wv.Settings()?;
                st.SetAreDevToolsEnabled(false)?;
                st.SetIsStatusBarEnabled(false)?;
                st.SetAreHostObjectsAllowed(false)?;
                st.SetIsWebMessageEnabled(false)?;
                view::saving(&self.sh, &st)?;
                let mut tk = 0;
                let s = self.sh.clone();
                wv.add_NavigationStarting(
                    &NavigationStartingEventHandler::create(Box::new(move |_, a| {
                        let Some(a) = a else { return Ok(()) };
                        let u = gs(|p| a.Uri(p));
                        if u != "about:blank" && !translate::inside(&u) {
                            a.SetCancel(true)?;
                            if gb(|p| a.IsUserInitiated(p)) {
                                s.push(Ev::OpenUrl(u));
                            }
                        }
                        Ok(())
                    })),
                    &mut tk,
                )?;
                let s = self.sh.clone();
                wv.add_NavigationCompleted(
                    &NavigationCompletedEventHandler::create(Box::new(move |v, a| {
                        let (Some(v), Some(a)) = (v, a) else { return Ok(()) };
                        if translate::inside(&gs(|p| v.Source(p))) {
                            let mut e = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                            a.WebErrorStatus(&mut e)?;
                            // trang tự chuyển tiếp thì lần nạp sau mới là lần cần xem
                            if e != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                                s.push(Ev::TransDone(gb(|p| a.IsSuccess(p))));
                            }
                        }
                        Ok(())
                    })),
                    &mut tk,
                )?;
                let s = self.sh.clone();
                wv.add_NewWindowRequested(
                    &NewWindowRequestedEventHandler::create(Box::new(move |_, a| {
                        let Some(a) = a else { return Ok(()) };
                        a.SetHandled(true)?;
                        if gb(|p| a.IsUserInitiated(p)) {
                            s.push(Ev::OpenUrl(gs(|p| a.Uri(p))));
                        }
                        Ok(())
                    })),
                    &mut tk,
                )?;
                wv.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(|_, a| a.map(|a| a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)).unwrap_or(Ok(())))), &mut tk)?;
                let s = self.sh.clone();
                c.add_AcceleratorKeyPressed(
                    &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, a| {
                        let Some(a) = a else { return Ok(()) };
                        let (mut kind, mut vk) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0);
                        a.KeyEventKind(&mut kind)?;
                        a.VirtualKey(&mut vk)?;
                        if vk == 0x1b && kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                            a.SetHandled(true)?;
                            s.push(Ev::TransClose);
                        }
                        Ok(())
                    })),
                    &mut tk,
                )?;
                let _ = c.SetZoomFactor(ZOOM);
                start::scheme(&wv, &self.cfg.theme);
                Ok(wv)
            }
        })();
        match r {
            Ok(wv) => {
                self.trans.web = Some((c, wv));
                if self.trans.open {
                    self.trans_go();
                }
            }
            Err(_) => self.trans_done(false),
        }
    }

    pub(super) fn trans_done(&mut self, ok: bool) {
        if !self.trans.open {
            return;
        }
        self.trans.shown = ok;
        if !ok {
            self.tr_post(json!({"t": "fail"}));
        } else if let Some((c, wv)) = &self.trans.web {
            unsafe {
                let _ = c.SetZoomFactor(ZOOM);
            }
            view::eval(wv, &reveal(&self.cfg.to_lang), |_| {});
        }
        self.trans_fit();
    }

    pub(super) fn trans_close(&mut self) {
        if !std::mem::take(&mut self.trans.open) {
            return;
        }
        self.trans.text.clear();
        self.trans.shown = false;
        self.trans_fit();
        // không để đoạn vừa dịch nằm lại trong trang đang ẩn
        if let Some((_, wv)) = &self.trans.web {
            unsafe {
                let _ = wv.Navigate(w!("about:blank"));
            }
        }
        unsafe {
            let _ = ShowWindow(self.trans.hwnd, SW_HIDE);
            if let Some((c, _)) = &self.trans.view {
                let _ = c.SetIsVisible(false);
            }
        }
    }

    pub(super) fn trans_blur(&mut self) {
        if !self.trans.pinned {
            self.trans_close();
        }
    }

    pub(super) fn trans_msg(&mut self, m: &str) {
        let v: Value = serde_json::from_str(m).unwrap_or_default();
        match v["t"].as_str().unwrap_or("") {
            "ready" => {
                self.trans.ready = true;
                self.trans_show();
            }
            "lang" => {
                let l = v["v"].as_str().unwrap_or("");
                if translate::is_lang(l) {
                    self.cfg.to_lang = l.into();
                    self.save();
                    self.sh.dirty.set(true);
                    self.tr_post(json!({"t": "wait"}));
                    self.trans_go();
                }
            }
            "retry" => {
                self.tr_post(json!({"t": "wait"}));
                self.trans_go();
            }
            "web" => {
                let u = translate::web(&self.trans.text, &self.cfg.to_lang).0;
                self.trans_close();
                self.open(&u, false);
            }
            "pin" => self.trans.pinned = v["v"].as_bool().unwrap_or(false),
            "drag" => window::drag(self.trans.hwnd),
            "close" => {
                self.trans_close();
                self.focus_page();
            }
            _ => {}
        }
    }

    pub(super) fn trans_drop(&mut self) {
        BLUR.with(|b| *b.borrow_mut() = None);
        for (c, _) in self.trans.view.take().into_iter().chain(self.trans.web.take()) {
            unsafe {
                let _ = c.Close();
            }
        }
    }
    #[cfg(feature = "selftest")]
    pub(super) fn trans_test(&self) -> (HWND, bool, bool, Option<ICoreWebView2>, Option<ICoreWebView2>) {
        (self.trans.hwnd, self.trans.open, self.trans.shown, self.trans.web.as_ref().map(|x| x.1.clone()), self.trans.view.as_ref().map(|x| x.1.clone()))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn page() {
        let h = super::html();
        assert!(!h.contains("{{") && h.contains("--strip:#dbe5e2") && h.contains("const shades=") && h.contains(":root.private"));
    }
}
