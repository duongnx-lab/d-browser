//! Trang chủ, trang khởi động, ngôn ngữ, giao diện sáng/tối và thu phóng.
use super::app::{App, Show};
use super::*;
use crate::core::marks::Bookmark;
use crate::core::{config, lang, start, urls, zoom};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use windows::core::Interface;

fn icons_path() -> std::path::PathBuf {
    config::data_dir().join("icons.json")
}
pub fn load_icons() -> start::Icons {
    config::load(&icons_path())
}

/// Sáng/tối áp dụng cho cả hồ sơ: khung giao diện và các trang web có hỗ trợ.
pub fn scheme(wv: &ICoreWebView2, theme: &str) {
    let s = match theme {
        "light" => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
        "dark" => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
        _ => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
    };
    unsafe {
        if let Ok(p) = wv.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) {
            let _ = p.SetPreferredColorScheme(s);
        }
    }
}

/// Giao diện là một file HTML nhúng sẵn. Bản tiếng Anh được nhúng thêm bảng dịch.
pub fn ui_html(accent: &str) -> String {
    // màu chủ đề được đặt sẵn từ đầu để cửa sổ không nháy màu mặc định
    let h = &include_str!("../../ui/index.html").replacen("let ACC=\"\"", &format!("let ACC=\"{}\"", if start::accent_ok(accent) { accent } else { "" }), 1);
    if lang::english() {
        h.replacen("<html lang=\"vi\">", "<html lang=\"en\">", 1).replacen("const EN={}", &format!("const EN={}", lang::EN), 1)
    } else {
        h.into()
    }
}

impl App {
    fn store(&self) -> start::Store {
        start::Store(config::data_dir().join("backgrounds"))
    }

    pub(super) fn start_state(&self) -> Value {
        let c = &self.cfg;
        json!({
            "home": {"btn": c.home_button, "url": c.home_url, "startup": c.startup},
            "dev": c.dev, "to": c.to_lang,
            "look": {"accent": c.accent, "theme": c.theme, "ui": c.ui, "bg": c.bg, "marks": c.start_marks, "stat": c.start_stat, "wx": c.start_wx, "cal": c.start_cal, "mic": self.mic_state(), "mine": self.store().mine()},
            "zoom": {"now": (self.zoom_now() * 100.0).round(), "def": (c.zoom * 100.0).round(), "n": self.zooms.len()},
            "relang": self.launch.lang() != crate::core::launch::plan(c).lang(),
        })
    }

    pub(super) fn resend_icons(&self) {
        for t in self.tabs.iter().filter(|t| !t.icon.is_empty()) {
            self.post(json!({"t": "icon", "id": t.id, "data": t.icon}));
        }
    }

    /// Gửi lại những thứ khung giao diện giữ riêng, sau khi nó nạp lần đầu hoặc nạp lại để đổi ngôn ngữ.
    pub(super) fn resend(&self) {
        self.resend_icons();
        self.send_favs();
        if let Ok(v) = serde_json::from_str::<Value>(&self.geo) {
            self.post(v);
        }
    }

    pub(super) fn send_favs(&self) {
        let m: serde_json::Map<_, _> = self.fav_hosts().into_iter().filter_map(|h| self.favs.get(&h).map(|d| (h.clone(), json!(d)))).collect();
        self.post(json!({"t": "favs", "items": m}));
    }

    /// Lần đầu chạy bản có trang mẫu thì thêm vào; sau đó chỉ lấy bù biểu tượng còn thiếu.
    pub(super) fn seed_sites(&mut self) {
        if self.sh.private.get() {
            return;
        }
        if !self.cfg.sites {
            self.cfg.sites = true;
            self.save();
            self.edit_marks(|m| {
                start::add_sites(m);
            });
        }
        self.site_icons();
    }
    fn site_icons(&self) {
        let miss = start::no_icon(&self.marks, &self.favs);
        if !miss.is_empty() {
            let bus = self.bus.clone();
            std::thread::spawn(move || bus.send(crate::core::CoreEv::Icons(start::fetch_icons(&miss))));
        }
    }
    pub(super) fn on_site_icons(&mut self, v: Vec<(String, String)>) {
        // trang nào người dùng đã mở trong lúc chờ thì giữ biểu tượng lấy từ chính trang đó
        let n = v.iter().filter(|(h, d)| !self.favs.contains_key(h) && start::keep_icon(&mut self.favs, h, d)).count();
        if n > 0 {
            self.save_favs();
        }
    }

    pub(super) fn on_icon(&mut self, id: u32, data: &str) {
        let Some(host) = self.tab(id).map(|t| urls::host(&t.url)) else { return };
        // chỉ nhớ biểu tượng của trang đã lưu dấu trang, để file này không thành một bản lịch sử
        if !self.sh.private.get() && self.marks.iter().any(|b| urls::host(&b.url) == host) && start::keep_icon(&mut self.favs, &host, data) {
            self.save_favs();
        }
    }

    /// Chỉ giữ biểu tượng của trang có trong dấu trang hoặc ở thanh bên.
    fn fav_hosts(&self) -> HashSet<String> {
        self.marks.iter().map(|b| &b.url).chain(self.cfg.side.iter().map(|i| &i.url)).map(|u| urls::host(u)).collect()
    }
    pub(super) fn save_favs(&mut self) {
        let keep = self.fav_hosts();
        self.favs.retain(|h, _| keep.contains(h));
        let _ = config::save(&icons_path(), &self.favs);
        self.send_favs();
    }

    // ------------------------------------------------------------------ trang chủ

    pub(super) fn go_home(&mut self) {
        if self.cfg.home_url.is_empty() || self.sh.private.get() {
            self.show_start(self.active);
        } else {
            self.go(self.active, self.cfg.home_url.clone());
        }
    }

    /// Hiện trang khởi động ngay trong tab đang có trang web. Trang web được giữ lại bên dưới để nút Quay lại vẫn dùng được.
    pub(super) fn show_start(&mut self, id: u32) {
        let Some(t) = self.tab(id) else { return };
        if t.show != Show::NewTab {
            if let Some(wv) = &t.wv {
                t.parked = urls::is_web(&gs(|p| unsafe { wv.Source(p) }));
                unsafe {
                    let _ = wv.Stop();
                }
                view::eval(wv, "document.querySelectorAll('video,audio').forEach(v=>v.pause())", |_| {});
            }
            t.show = Show::NewTab;
            t.url.clear();
            t.title.clear();
            t.icon.clear();
            t.loading = false;
            t.upgraded = None;
            self.drop_asks(id);
            self.post(json!({"t": "icon", "id": id, "data": ""}));
        }
        self.layout();
        self.set_title();
        self.focus_ui();
        self.sh.dirty.set(true);
    }

    /// Quay lại trang đang được giữ dưới trang khởi động.
    pub(super) fn unpark(&mut self) -> bool {
        let id = self.active;
        let Some(t) = self.tab(id) else { return false };
        if !std::mem::take(&mut t.parked) {
            return false;
        }
        if let Some(wv) = &t.wv {
            t.url = gs(|p| unsafe { wv.Source(p) });
            t.title = gs(|p| unsafe { wv.DocumentTitle(p) });
        }
        t.show = Show::Web;
        self.refresh_icon(id);
        self.select(id);
        true
    }

    /// Trang cũ hiện lại mà không nạp lại thì WebView2 không báo biểu tượng lần nữa, nên phải tự hỏi.
    pub(super) fn refresh_icon(&self, id: u32) {
        if let Some(wv) = self.all_tabs().chain(self.peek.iter().map(|p| &p.tab)).find(|t| t.id == id).and_then(|t| t.wv.as_ref()) {
            view::fetch_icon(&self.sh, id, wv);
        }
    }

    /// Mở tab đầu tiên khi khởi động mà không có tab nào để khôi phục.
    pub(super) fn first_tab(&mut self) {
        let id = self.new_tab(None, false);
        if self.cfg.startup == "home" && !self.cfg.home_url.is_empty() && !self.sh.private.get() {
            self.go(id, self.cfg.home_url.clone());
        }
    }

    // ------------------------------------------------------------------ thu phóng

    fn zoom_of(&self, url: &str) -> f64 {
        self.zooms.get(&urls::host(url), self.cfg.zoom)
    }
    fn zoom_now(&self) -> f64 {
        self.cur().filter(|t| t.show == Show::Web).map(|t| self.zoom_of(&t.url)).unwrap_or(self.cfg.zoom)
    }

    /// Áp mức đã nhớ cho trang vừa mở. Không đụng gì nếu đã đúng, để trang khỏi phải vẽ lại.
    pub(super) fn apply_zoom(&mut self, id: u32) {
        let Some(want) = self.tab(id).map(|t| t.url.clone()).map(|u| self.zoom_of(&u)) else { return };
        let Some(t) = self.tab(id) else { return };
        t.zoom_hold = Instant::now();
        if let Some(c) = &t.ctl {
            let mut f = 0.0;
            unsafe {
                if c.ZoomFactor(&mut f).is_err() || (f - want).abs() > 0.004 {
                    let _ = c.SetZoomFactor(want);
                }
            }
        }
    }

    pub(super) fn set_zoom(&mut self, f: f64) {
        let Some(host) = self.cur().filter(|t| t.show == Show::Web).map(|t| urls::host(&t.url)) else { return };
        self.zooms.set(&host, zoom::clamp(f), self.cfg.zoom);
        self.zoom_same(&host);
    }
    /// Các tab khác cùng trang đổi theo.
    pub(super) fn zoom_same(&mut self, host: &str) {
        let ids: Vec<u32> = self.all_tabs().filter(|t| host.is_empty() || urls::host(&t.url) == host).map(|t| t.id).collect();
        for id in ids {
            self.apply_zoom(id);
        }
        self.sh.dirty.set(true);
    }
    pub(super) fn zoom_step(&mut self, dir: i64) {
        let f = if dir == 0 { self.cfg.zoom } else { zoom::step(self.zoom_now(), dir > 0) };
        self.set_zoom(f);
    }

    /// Người dùng giữ Ctrl và lăn chuột, hoặc chụm hai ngón tay trên bàn di.
    pub(super) fn on_zoom(&mut self, id: u32) {
        let Some(t) = self.tab(id) else { return };
        // WebView2 cũng báo thay đổi do ta vừa đặt và do chính nó đặt lại khi sang trang khác
        if t.loading || t.zoom_hold.elapsed() < Duration::from_millis(400) {
            return;
        }
        let (url, mut f) = (t.url.clone(), 0.0);
        if t.ctl.as_ref().is_none_or(|c| unsafe { c.ZoomFactor(&mut f) }.is_err()) || (f - self.zoom_of(&url)).abs() < 0.004 {
            return;
        }
        self.zooms.set(&urls::host(&url), f, self.cfg.zoom);
        self.sh.dirty.set(true);
    }

    // ------------------------------------------------------------------ lệnh từ giao diện

    /// Áp cài đặt giao diện. Đổi ngôn ngữ thì nạp lại khung giao diện, các trang web đang mở không bị ảnh hưởng.
    pub(super) fn apply_theme(&self) {
        *self.sh.theme.borrow_mut() = self.cfg.theme.clone();
        for wv in self.ui.iter().map(|u| &u.1).chain(self.svc.iter().map(|u| &u.1)).chain(self.all_tabs().find_map(|t| t.wv.as_ref())) {
            scheme(wv, &self.cfg.theme);
        }
    }

    pub(super) fn load_ui(&mut self) {
        self.ui_ready = false;
        self.sh.ui_load.set(true);
        if let Some((_, wv)) = &self.ui {
            unsafe {
                let _ = wv.NavigateToString(&hs(&ui_html(&self.cfg.accent)));
            }
        }
    }

    pub(super) fn set_look(&mut self, k: &str, v: &Value) -> bool {
        let s = v.as_str().unwrap_or("");
        let b = v.as_bool().unwrap_or(false);
        match k {
            "theme" if matches!(s, "system" | "light" | "dark") => {
                self.cfg.theme = s.into();
                self.apply_theme();
            }
            "accent" if start::accent_ok(s) => self.cfg.accent = s.to_ascii_lowercase(),
            "ui" if matches!(s, "vi" | "en") => {
                self.cfg.ui = s.into();
                lang::set(s);
                self.set_title();
                self.load_ui();
            }
            "bg" if s.is_empty() || matches!(s, "auto" | "daily") || self.store().exists(s) => self.cfg.bg = s.into(),
            "smarks" => self.cfg.start_marks = b,
            "sstat" => self.cfg.start_stat = b,
            "swx" => self.cfg.start_wx = b,
            "scal" => self.cfg.start_cal = b,
            "to" if crate::core::translate::is_lang(s) => self.cfg.to_lang = s.into(),
            "homebtn" => self.cfg.home_button = b,
            "startup" if matches!(s, "restore" | "start" | "home") => self.cfg.startup = s.into(),
            "zoom" => {
                self.cfg.zoom = zoom::clamp(v.as_f64().unwrap_or(100.0) / 100.0);
                self.zoom_same("");
            }
            _ => return false,
        }
        true
    }

    pub(super) fn on_start_msg(&mut self, v: &Value) -> bool {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        match v["t"].as_str().unwrap_or("") {
            "home" => self.go_home(),
            "back" => return self.unpark(),
            "homeurl" => {
                let raw = s("v");
                if raw.trim().is_empty() {
                    self.cfg.home_url.clear();
                } else if let Some(u) = urls::address(&raw) {
                    self.cfg.home_url = u;
                } else {
                    self.post(json!({"t": "homebad"}));
                    return true;
                }
                self.save();
                self.sh.dirty.set(true);
            }
            "zoom" => self.zoom_step(v["d"].as_i64().unwrap_or(0)),
            "zoomclear" => {
                self.zooms.clear();
                self.zoom_same("");
            }
            "sites" => {
                let mut n = 0;
                self.edit_marks(|m| n = start::add_sites(m));
                self.toast(&if n > 0 { format!("Đã thêm {n} trang mẫu") } else { "Các trang mẫu đã có đủ".into() });
                self.site_icons();
            }
            "bgget" => {
                let id = s("id");
                self.post(json!({"t": "bg", "id": id, "data": self.store().get(&id, false).unwrap_or_default()}));
            }
            "bgthumbs" => {
                let st = self.store();
                let ids = start::BUILTIN.iter().map(|b| b.0.to_string()).chain(st.mine());
                self.post(json!({"t": "bgthumbs", "items": ids.filter_map(|i| st.get(&i, true).map(|d| json!([i, d]))).collect::<Vec<_>>()}));
            }
            "bgadd" => match self.store().add(&s("big"), &s("small")) {
                Ok(id) => {
                    self.cfg.bg = id;
                    self.save();
                    self.sh.dirty.set(true);
                }
                Err(e) => self.toast(&e),
            },
            "bgdel" => {
                self.store().remove(&s("id"));
                if self.cfg.bg == s("id") {
                    self.cfg.bg = "auto".into();
                    self.save();
                }
                self.sh.dirty.set(true);
            }
            // thêm (url rỗng) hoặc sửa một dấu trang ngay trên trang khởi động
            "bmsave" => {
                let (old, title) = (s("url"), s("title").trim().chars().take(200).collect::<String>());
                let Some(new) = urls::address(&s("new")) else {
                    self.post(json!({"t": "bmbad", "e": "Địa chỉ chưa đúng. Ví dụ: vnexpress.net"}));
                    return true;
                };
                if new != old && self.marks.iter().any(|b| b.url == new) {
                    self.post(json!({"t": "bmbad", "e": "Địa chỉ này đã có trong dấu trang"}));
                    return true;
                }
                let title = if title.is_empty() { site(&new) } else { title };
                self.edit_marks(|m| match m.iter_mut().find(|b| b.url == old) {
                    Some(b) => (b.title, b.url) = (title, new),
                    None => m.push(Bookmark { title, url: new, folder: String::new() }),
                });
                self.send_favs();
                self.post(json!({"t": "bmok"}));
            }
            // kéo thả đổi thứ tự: đưa `url` tới chỗ của `at`
            "bmmove" => {
                let (from, to) = (s("url"), s("at"));
                self.edit_marks(|m| {
                    if let (Some(i), Some(j)) = (m.iter().position(|b| b.url == from), m.iter().position(|b| b.url == to)) {
                        let b = m.remove(i);
                        m.insert(j, b);
                    }
                });
            }
            _ => return false,
        }
        true
    }
}
