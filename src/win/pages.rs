//! Khôi phục tab, lịch sử, gợi ý địa chỉ và dấu trang.
use super::app::{App, Show};
use super::*;
use crate::core::marks::{self, Bookmark};
use crate::core::session::Saved;
use crate::core::{config, urls, CoreEv};
use serde_json::{json, Value};

pub fn marks_path() -> std::path::PathBuf {
    config::data_dir().join("bookmarks.json")
}

impl App {
    // ------------------------------------------------------------------ phiên làm việc

    pub(super) fn restore_session(&mut self) {
        let start = self.open_spaces();
        let mut saved = match &self.session {
            Some(s) if self.cfg.startup == "restore" && !self.fresh_window && !s.others() => s.take(),
            _ => Saved::default(),
        };
        if start != 0 {
            saved = self.start_in(start, saved);
        }
        if let Some(a) = self.unpack(saved) {
            self.select(a);
        }
    }

    /// Dựng lại các tab đã lưu vào không gian đang mở. Trả về tab nên chọn.
    pub(super) fn unpack(&mut self, saved: Saved) -> Option<u32> {
        // nhóm được đánh số lại để không trùng với nhóm của không gian khác
        let mut ren = std::collections::HashMap::new();
        for g in saved.groups {
            self.next_group += 1;
            ren.insert(g.id, self.next_group);
            self.groups.push(crate::core::groups::Group { id: self.next_group, ..g });
        }
        let mut ids = vec![];
        let mut left: Option<(u32, f64)> = None;
        for t in saved.tabs.into_iter().take(200) {
            if !self.sh.can_open(&t.url) {
                left = None;
                continue;
            }
            // Tab được khôi phục ở trạng thái ngủ: chỉ nạp trang khi người dùng bấm vào
            let mut x = self.blank_tab();
            let id = x.id;
            if let Some((l, at)) = left.take() {
                self.pairs.push(crate::core::split::Pair { l, r: id, at: crate::core::split::clamp(at) });
            } else if t.split > 0.0 {
                left = Some((id, t.split));
            }
            x.group = if t.pinned { 0 } else { ren.get(&t.group).copied().unwrap_or(0) };
            (x.url, x.title, x.pinned, x.show) = (t.url, t.title, t.pinned, Show::Web);
            self.tabs.push(x);
            ids.push(id);
        }
        ids.get(saved.active).or(ids.last()).copied()
    }

    pub(super) fn save_session(&mut self) {
        self.save_spaces();
        let out = self.common_tabs();
        if let Some(s) = &mut self.session {
            s.save(out);
        }
    }

    pub(super) fn finish_session(&mut self, wipe: bool) {
        self.save_session();
        self.spaces.release();
        if let Some(s) = self.session.take() {
            let keep = self.cfg.startup == "restore" && !wipe && !s.others();
            s.finish(keep);
        }
    }

    // ------------------------------------------------------------------ lịch sử

    pub(super) fn visit(&mut self, id: u32) {
        if self.sh.private.get() || !self.cfg.history {
            return;
        }
        let Some((url, title)) = self.tab(id).map(|t| (t.url.clone(), t.title.clone())) else { return };
        if let (Some(h), true) = (&mut self.hist, urls::is_web(&url)) {
            h.add(&url, &title);
        }
    }

    pub(super) fn send_history(&self, q: &str, skip: usize) {
        let v = self.hist.as_ref().map(|h| h.search(q, skip, 100)).unwrap_or_default();
        self.post(json!({"t": "hist", "q": q, "skip": skip, "items": v}));
    }

    pub(super) fn send_suggestions(&mut self, q: &str) {
        if self.cfg.suggest && !self.sh.private.get() && self.sug_web.0 != q {
            self.sugg.ask(&self.cfg.engine, q);
        }
        self.post_suggestions(q);
    }

    /// Thứ tự cố định: từ khoá tắt, trang đã biết, tìm cả cụm, rồi gợi ý của công cụ tìm kiếm. Phần tới sau
    /// nằm cuối nên mục đang chọn không bị xê dịch.
    pub(super) fn post_suggestions(&self, q: &str) {
        let marks: Vec<_> = self.marks.iter().map(|m| (m.url.clone(), m.title.clone())).collect();
        let tabs: Vec<_> = self.all_tabs().filter(|t| t.id != self.active && urls::is_web(&t.url)).map(|t| (t.url.clone(), t.title.clone())).collect();
        let none = crate::core::history::History::default();
        let web = self.cfg.suggest && !self.sh.private.get() && crate::core::suggest::allowed(q);
        let find = |s: &str| urls::search(s, &self.cfg.engine);
        let mut v: Vec<Value> = vec![];
        if let Some((k, what, url)) = crate::core::keywords::expand(&self.cfg.keywords, q) {
            v.push(json!({"kind": "kw", "title": what, "name": k.name, "url": url}));
        }
        let known = self.hist.as_deref().unwrap_or(&none).suggest(q, &marks, &tabs, if web { 4 } else { 7 });
        v.extend(known.iter().map(|h| json!(h)));
        if !q.trim().is_empty() {
            v.push(json!({"kind": "find", "title": q.trim(), "url": find(q.trim())}));
        }
        if web && self.sug_web.0 == q {
            v.extend(self.sug_web.1.iter().map(|s| json!({"kind": "web", "title": s, "url": find(s)})));
        }
        self.post(json!({"t": "sug", "q": q, "items": v}));
    }

    /// Bấm vào gợi ý "tab đang mở" thì chuyển tới tab đó thay vì mở trùng.
    pub(super) fn goto_tab(&mut self, url: &str) -> bool {
        let id = self.all_tabs().find(|t| t.url == url).map(|t| t.id);
        if let Some(id) = id {
            self.select(id);
        }
        id.is_some()
    }

    // ------------------------------------------------------------------ dấu trang

    pub(super) fn edit_marks(&mut self, f: impl FnOnce(&mut Vec<Bookmark>)) {
        let p = marks_path();
        // đọc lại trước khi ghi vì cửa sổ khác có thể vừa sửa
        if p.exists() {
            self.marks = config::load(&p);
        }
        f(&mut self.marks);
        let _ = config::save(&p, &self.marks);
        self.sh.dirty.set(true);
    }

    pub(super) fn toggle_mark(&mut self) {
        let Some((url, title)) = self.cur().map(|t| (t.url.clone(), t.title.clone())) else { return };
        if !urls::is_web(&url) {
            return;
        }
        let mut added = false;
        self.edit_marks(|m| {
            if m.iter().any(|b| b.url == url) {
                m.retain(|b| b.url != url);
            } else {
                added = true;
                m.push(Bookmark { title: if title.is_empty() { urls::host(&url) } else { title }, url: url.clone(), folder: String::new() });
            }
        });
        if added {
            let (id, icon) = self.cur().map(|t| (t.id, t.icon.clone())).unwrap_or_default();
            self.on_icon(id, &icon);
            self.post(json!({"t": "marked", "url": url}));
        }
    }

    pub(super) fn on_page_msg(&mut self, v: &Value) -> bool {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        match v["t"].as_str().unwrap_or("") {
            "hist" => self.send_history(&s("q"), v["skip"].as_u64().unwrap_or(0) as usize),
            "histdel" => {
                if let Some(h) = &mut self.hist {
                    h.delete(&s("url"), v["tt"].as_u64().unwrap_or(0));
                }
            }
            "histclear" => {
                if let Some(h) = &mut self.hist {
                    let hours = v["hours"].as_u64().unwrap_or(0);
                    h.clear(if hours == 0 { 0 } else { crate::core::shield::now().saturating_sub(hours * 3600) });
                }
                self.send_history("", 0);
            }
            "sug" => self.send_suggestions(&s("v")),
            "goto" => {
                if !self.goto_tab(&s("url")) {
                    self.go(self.active, s("url"));
                }
            }
            "drop" => {
                self.drop = v["h"].as_i64().unwrap_or(0).clamp(0, 600) as i32;
                self.layout();
            }
            "mark" => self.toggle_mark(),
            "unmark" => self.edit_marks(|m| m.retain(|b| b.url != s("url"))),
            "bmedit" => {
                let dir = s("folder").split('/').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>().join("/");
                let title: String = s("title").chars().take(200).collect();
                self.edit_marks(|m| {
                    if let Some(b) = m.iter_mut().find(|b| b.url == s("url")) {
                        if !title.trim().is_empty() {
                            b.title = title.trim().into();
                        }
                        b.folder = dir;
                    }
                });
            }
            "bmsources" => {
                let v: Vec<String> = marks::sources(config::base()).into_iter().map(|x| x.0).collect();
                self.post(json!({"t": "bmsources", "items": v}));
            }
            "bmimport" => {
                if let Some((_, p)) = marks::sources(config::base()).into_iter().find(|x| x.0 == s("from")) {
                    self.on_marks(marks::read_sources(&p));
                }
            }
            "bmfile" => window::pick(window::Pick::Marks, self.bus.clone(), String::new()),
            "bmexport" => {
                let p = app::unique(&self.dl_dir(), "dau-trang-d-browser.html");
                match std::fs::write(&p, marks::to_html(&self.marks)) {
                    Ok(()) => self.toast(&format!("Đã xuất ra {}", p.display())),
                    Err(e) => self.toast(&format!("Không xuất được: {e}")),
                }
            }
            "defbrowser" => {
                if v["v"].as_bool() == Some(false) {
                    defaults::unregister();
                    self.toast("Đã gỡ đăng ký D-Browser khỏi Windows");
                } else if let Err(e) = defaults::register() {
                    self.toast(&format!("Không đăng ký được: {}", e.message()));
                } else {
                    app::shell("ms-settings:defaultapps?registeredAppUser=D-Browser", None);
                }
                self.sh.dirty.set(true);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn on_marks(&mut self, r: Result<Vec<Bookmark>, String>) {
        match r {
            Ok(v) if v.is_empty() => self.toast("Không tìm thấy dấu trang nào"),
            Ok(v) => {
                let mut n = 0;
                self.edit_marks(|m| n = marks::merge(m, v));
                self.toast(&if n > 0 { format!("Đã nhập {n} dấu trang") } else { "Mọi dấu trang đã có sẵn".into() });
            }
            Err(e) => self.toast(&format!("Không đọc được dấu trang: {e}")),
        }
    }

    pub(super) fn load_history(&self) {
        if self.sh.private.get() {
            return;
        }
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let h = crate::core::history::History::open(config::data_dir().join("history.tsv"));
            bus.send(CoreEv::History(Box::new(h)));
        });
    }

    /// Cửa sổ khác của D-Browser hoặc ứng dụng khác nhờ mở link.
    pub(super) fn open_external(&mut self, list: Vec<String>) {
        for u in list {
            if urls::is_web(&u) {
                self.open(&u, false);
            } else if urls::is_magnet(&u) {
                self.add_magnet(&u);
            } else if u.to_ascii_lowercase().ends_with(".torrent") {
                self.on_core(CoreEv::Torrent(std::fs::read(&u).map_err(|e| e.to_string())));
            }
        }
        window::to_front(self.sh.hwnd.get());
    }
}
