//! Xem nhanh link: trang mở trong khung nổi trên tab đang xem. Đó là một tab thật nằm ngoài hàng tab, nên có đủ
//! lớp chặn quảng cáo, cảnh báo lừa đảo, tải file như mọi tab. Phía sau là ảnh chụp mờ của trang đang xem.
use super::app::{App, Show, Tab};
use super::*;
use crate::core::urls;
use serde_json::{json, Value};
use windows::Win32::UI::Shell::SHCreateMemStream;

pub(super) struct Peek {
    pub(super) tab: Tab,
    parent: u32,
}

/// Lề quanh khung nổi, chiều cao tiêu đề và bề rộng tối đa (pixel CSS), khớp với phần vẽ trong ui/index.html.
pub(super) const TITLE: i32 = 44;
const MAX_W: i32 = 1100;

/// Vị trí khung nổi trong vùng (x, y, w, h).
pub(super) fn card(a: (i32, i32, i32, i32), px: impl Fn(i32) -> i32) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = a;
    let m = (w * 5 / 100).clamp(px(10), px(64));
    let cw = (w - 2 * m).min(px(MAX_W));
    let t = px(18).min(h / 12);
    (x + (w - cw) / 2, y + t, cw, h - 2 * t)
}

/// Giữ Alt và bấm link trong trang. Chỉ nhận cú bấm thật của người dùng.
pub fn js() -> &'static str {
    r#"(()=>{if(top!==self)return;addEventListener("click",e=>{if(!e.isTrusted||!e.altKey||e.ctrlKey||e.shiftKey||e.metaKey||e.button)return;const a=e.composedPath().find(n=>n.tagName==="A"&&n.href),u=a?String(a.href):"";if(!/^https?:/i.test(u))return;e.preventDefault();e.stopImmediatePropagation();location.href="dbrowser:peek?"+encodeURIComponent(u)},true)})()"#
}

impl App {
    pub(super) fn is_peek(&self, id: u32) -> bool {
        self.peek.as_ref().is_some_and(|p| p.tab.id == id)
    }

    pub(super) fn peek_open(&mut self, from: u32, url: String) {
        // bấm link trong chính khung nổi thì đi tiếp trong khung đó
        if self.is_peek(from) {
            return self.go(from, url);
        }
        self.peek_close();
        if from != self.active && self.visible(from) {
            self.select(from);
        }
        if from != self.active || self.locked || !self.sh.can_open(&url) || !self.cur().is_some_and(|t| t.show == Show::Web) {
            return;
        }
        let s = self.sh.clone();
        let shot = self.cur().and_then(|t| t.wv.clone()).and_then(|wv| unsafe {
            let st = SHCreateMemStream(None)?;
            let st2 = st.clone();
            let u = url.clone();
            let s = s.clone();
            wv.CapturePreview(
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
                &st,
                &webview2_com::CapturePreviewCompletedHandler::create(Box::new(move |r| {
                    let mut b = vec![];
                    if r.is_ok() && st2.Seek(0, windows::Win32::System::Com::STREAM_SEEK_SET, None).is_ok() {
                        b = view::read_stream(&st2, 24 << 20);
                    }
                    s.push(Ev::PeekShot(from, u.clone(), b));
                    Ok(())
                })),
            )
            .ok()
        });
        if shot.is_none() {
            self.sh.push(Ev::PeekShot(from, url, vec![]));
        }
    }

    pub(super) fn on_peek_shot(&mut self, from: u32, url: String, shot: Vec<u8>) {
        if from != self.active || self.peek.is_some() || self.locked {
            return;
        }
        use base64::Engine;
        let data = if shot.is_empty() { String::new() } else { format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&shot)) };
        self.post(json!({"t": "peekbg", "data": data}));
        let mut tab = self.blank_tab();
        // link hoá ra là file tải về thì khung tự đóng, như cửa sổ bật ra để tải
        tab.from_popup = true;
        let id = tab.id;
        self.peek = Some(Peek { tab, parent: from });
        self.sh.peeking.set(true);
        self.go(id, url);
        self.sh.dirty.set(true);
    }

    fn peek_take(&mut self) -> Option<Peek> {
        let p = self.peek.take()?;
        self.sh.peeking.set(false);
        self.post(json!({"t": "peekbg", "data": ""}));
        self.sh.dirty.set(true);
        Some(p)
    }

    pub(super) fn peek_close(&mut self) {
        let Some(p) = self.peek_take() else { return };
        // khung chỉ dùng để tải file và file còn đang tải: giữ lại thành tab nền cho tải xong
        if p.tab.url.is_empty() || !p.tab.wv.as_ref().is_some_and(|w| urls::is_web(&gs(|x| unsafe { w.Source(x) }))) {
            if self.native_busy() {
                let mut t = p.tab;
                super::spaces::conceal(&mut t);
                t.from_popup = false;
                (t.show, t.loading) = (Show::NewTab, false);
                t.url.clear();
                self.tabs.push(t);
                return self.layout();
            }
        }
        self.sh.pages.borrow_mut().remove(&p.tab.id);
        self.drop_asks(p.tab.id);
        super::spaces::destroy(p.tab);
        self.layout();
        self.focus_page();
    }

    /// Giữ lại trang đang xem nhanh: thành tab mới, hoặc sang nửa bên cạnh.
    pub(super) fn peek_keep(&mut self, beside: bool) {
        let Some(p) = self.peek_take() else { return };
        let id = p.tab.id;
        let at = self.tabs.iter().position(|t| t.id == p.parent).map_or(self.tabs.len(), |i| i + 1);
        let group = self.tabs.get(at.wrapping_sub(1)).map_or(0, |t| t.group);
        self.tabs.insert(at, Tab { group, from_popup: false, ..p.tab });
        self.arrange_tabs(0);
        if beside && self.pair_of(p.parent).is_none() {
            self.split_with(p.parent, id);
        }
        self.select(id);
        if let Some(i) = self.tab(id).map(|t| t.icon.clone()).filter(|i| !i.is_empty()) {
            self.post(json!({"t": "icon", "id": id, "data": i}));
        }
        self.check_reader(id);
        self.sh.dirty.set(true);
    }

    /// Trang trong khung nổi bị cảnh báo hoặc bị treo: đưa ra thành tab để hiện trang cảnh báo đầy đủ.
    pub(super) fn peek_check(&mut self) {
        if self.peek.as_ref().is_some_and(|p| !matches!(p.tab.show, Show::Web)) {
            self.peek_keep(false);
        }
    }

    /// Phím tắt khi khung đang mở tác động lên khung, không phải trang bên dưới.
    pub(super) fn peek_key(&mut self, vk: u32, ctrl: bool, alt: bool) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let Some(p) = &self.peek else { return false };
        let is = |k: VIRTUAL_KEY| vk == k.0 as u32;
        if is(VK_ESCAPE) || (ctrl && is(VK_W)) {
            self.peek_close();
        } else if ctrl && is(VK_RETURN) {
            self.peek_keep(false);
        } else if let Some(w) = p.tab.wv.as_ref().filter(|_| is(VK_F5) || (ctrl && is(VK_R)) || (alt && (is(VK_LEFT) || is(VK_RIGHT)))) {
            unsafe {
                let _ = if !alt { w.Reload() } else if is(VK_LEFT) { w.GoBack() } else { w.GoForward() };
            }
        } else {
            return false;
        }
        true
    }

    pub(super) fn peek_state(&self) -> Value {
        self.peek.as_ref().map_or(Value::Null, |p| json!({"title": p.tab.title, "url": p.tab.url, "loading": p.tab.loading, "alone": self.pair_of(p.parent).is_none()}))
    }

    pub(super) fn on_peek_msg(&mut self, v: &Value) -> bool {
        match v["t"].as_str().unwrap_or("") {
            "peekclose" => self.peek_close(),
            "peektab" => self.peek_keep(false),
            "peekbeside" => self.peek_keep(true),
            _ => return false,
        }
        true
    }
}
