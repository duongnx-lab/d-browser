//! Nhóm tab, chế độ đọc, từ khoá tìm nhanh, sao lưu và khôi phục.
use super::app::{App, Show};
use super::*;
use crate::core::groups::{self, Group};
use crate::core::lang::tr;
use crate::core::{backup, config, keywords, lang, marks, reader, start as nen, urls, CoreEv};
use serde_json::{json, Value};

/// Mã lệnh trong menu chuột phải của tab, nối tiếp TabCmd.
const NEW_GROUP: usize = 100;
const LEAVE_GROUP: usize = 101;
const TABS_SIDE: usize = 102;
const TABS_TOP: usize = 103;
const TO_GROUP: usize = 1000;

fn unique(m: &mut u32) -> u32 {
    *m += 1;
    *m
}

impl App {
    pub(super) fn work_state(&self) -> Value {
        let t = self.cur().filter(|t| t.show == Show::Web);
        json!({
            "groups": self.groups, "gedit": self.gedit, "tabsAt": self.cfg.tabs_at,
            "reader": {"on": t.is_some_and(|t| t.reader), "can": t.is_some_and(|t| t.readable), "look": self.cfg.reader},
            "kw": self.cfg.keywords,
        })
    }

    // ------------------------------------------------------------------ nhóm tab

    fn group(&mut self, id: u32) -> Option<&mut Group> {
        self.groups.iter_mut().find(|g| g.id == id)
    }
    pub(super) fn folded(&self, g: u32) -> bool {
        g != 0 && self.groups.iter().any(|x| x.id == g && x.fold)
    }
    /// Nhóm không còn tab nào thì biến mất.
    pub(super) fn sweep_groups(&mut self) {
        let used: HashSet<u32> = self.tabs.iter().map(|t| t.group).collect();
        self.groups.retain(|g| used.contains(&g.id));
        if self.panel == "group" && !self.groups.iter().any(|g| g.id == self.gedit) {
            self.panel.clear();
            self.layout();
        }
    }
    pub(super) fn settle_tab(&mut self, id: u32) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.tabs[i].pinned {
            self.tabs[i].group = 0;
            return;
        }
        let mut g: Vec<u32> = self.tabs.iter().map(|t| t.group).collect();
        groups::settle(&mut g, i);
        self.tabs[i].group = g[i];
    }

    fn join(&mut self, id: u32, g: u32) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.tabs[i].group == g {
            return;
        }
        let mut t = self.tabs.remove(i);
        t.pinned = false;
        t.group = g;
        let list: Vec<u32> = self.tabs.iter().map(|t| t.group).collect();
        let pins = self.tabs.iter().filter(|t| t.pinned).count();
        self.tabs.insert(groups::end_of(&list, g).unwrap_or(i.max(pins).min(self.tabs.len())), t);
        self.pair_follow(id);
        self.sh.dirty.set(true);
    }

    fn new_group(&mut self, id: u32) {
        let g = Group { id: unique(&mut self.next_group), name: String::new(), color: groups::next_color(&self.groups), fold: false };
        // rời nhóm cũ ra mép ngoài, để không cắt đôi nhóm đó
        self.leave(id);
        if let Some(t) = self.tab(id) {
            t.pinned = false;
            t.group = g.id;
        }
        self.pair_follow(id);
        self.gedit = g.id;
        self.groups.push(g);
        self.ext_close();
        self.panel = "group".into();
        self.layout();
        self.sh.dirty.set(true);
    }

    fn leave(&mut self, id: u32) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        let mut t = self.tabs.remove(i);
        let g = std::mem::take(&mut t.group);
        let list: Vec<u32> = self.tabs.iter().map(|t| t.group).collect();
        let at = if g == 0 { i } else { groups::end_of(&list, g).unwrap_or(i) };
        let pins = self.tabs.iter().filter(|t| t.pinned).count();
        let at = if t.pinned { at.min(pins) } else { at.max(pins) };
        self.tabs.insert(at, t);
        self.pair_follow(id);
        self.sh.dirty.set(true);
    }

    fn fold(&mut self, g: u32, on: bool) {
        if on && self.cur().is_some_and(|t| t.group == g) {
            // đang xem tab trong nhóm: chuyển sang tab gần nhất còn hiện
            let i = self.tabs.iter().position(|t| t.id == self.active).unwrap_or(0);
            let near = (0..self.tabs.len()).filter(|j| self.tabs[*j].group != g && !self.folded(self.tabs[*j].group)).min_by_key(|j| j.abs_diff(i)).map(|j| self.tabs[j].id);
            match near {
                Some(t) => self.select(t),
                None => {
                    self.new_tab(None, false);
                }
            }
        }
        if let Some(x) = self.group(g) {
            x.fold = on;
        }
        self.sh.dirty.set(true);
    }

    pub(super) fn group_menu(&self, id: u32) -> Vec<Option<(HSTRING, usize, bool)>> {
        let Some(t) = self.tabs.iter().find(|t| t.id == id) else { return vec![] };
        let m = |s: String, c: usize| Some((hs(&s), c, true));
        let mut v = vec![None, m(tr("Thêm vào nhóm mới"), NEW_GROUP)];
        for g in self.groups.iter().filter(|g| g.id != t.group).take(30) {
            let name = if g.name.is_empty() { tr("chưa đặt tên") } else { g.name.replace('&', "&&") };
            v.push(m(tr("Thêm vào nhóm \"{}\"").replace("{}", &name), TO_GROUP + g.id as usize));
        }
        if t.group != 0 {
            v.push(m(tr("Bỏ khỏi nhóm"), LEAVE_GROUP));
        }
        v.push(None);
        v.push(if self.cfg.tabs_at == "top" { m(tr("Chuyển tab sang cột bên trái"), TABS_SIDE) } else { m(tr("Chuyển tab lên hàng ngang"), TABS_TOP) });
        v
    }
    pub(super) fn group_cmd(&mut self, id: u32, cmd: usize) -> bool {
        match cmd {
            NEW_GROUP => self.new_group(id),
            LEAVE_GROUP => self.leave(id),
            TABS_SIDE => self.set_tabs_at("side"),
            TABS_TOP => self.set_tabs_at("top"),
            c if c > TO_GROUP => self.join(id, (c - TO_GROUP) as u32),
            _ => return false,
        }
        true
    }

    pub(super) fn set_tabs_at(&mut self, v: &str) {
        if matches!(v, "top" | "side" | "icons") {
            self.cfg.tabs_at = v.into();
            self.save();
            self.layout();
            self.sh.dirty.set(true);
        }
    }

    // ------------------------------------------------------------------ chế độ đọc

    /// Trang vừa nạp xong: xem có phải bài viết để hiện nút đọc.
    pub(super) fn check_reader(&self, id: u32) {
        let Some(wv) = self.tabs.iter().find(|t| t.id == id).and_then(|t| t.wv.as_ref()) else { return };
        let s = self.sh.clone();
        view::eval(wv, &reader::check_js(), move |r| s.push(Ev::Readable(id, r == json!(true))));
    }
    pub(super) fn toggle_reader(&mut self) {
        let id = self.active;
        let look = self.cfg.reader.clone();
        let Some(t) = self.cur().filter(|t| t.show == Show::Web && urls::is_web(&t.url)) else { return self.toast("Hãy mở một trang web trước") };
        let Some(wv) = t.wv.clone() else { return };
        if t.reader {
            view::eval(&wv, reader::CLOSE_JS, |_| {});
            return self.on_reader(id, false);
        }
        let s = self.sh.clone();
        view::eval(&wv, &reader::open_js(&look, &tr("{} phút đọc")), move |r| s.push(if r == json!(true) { Ev::Reader(id, true) } else { Ev::Toast("Trang này không có bài viết để đọc") }));
    }
    pub(super) fn on_reader(&mut self, id: u32, on: bool) {
        if let Some(t) = self.tab(id) {
            t.reader = on;
        }
        if !on && self.panel == "reader" {
            self.panel.clear();
            self.layout();
        }
        self.sh.dirty.set(true);
    }

    // ------------------------------------------------------------------ sao lưu

    fn make_backup(&self) -> backup::Data {
        let st = nen::Store(config::data_dir().join("backgrounds"));
        backup::Data {
            at: crate::core::shield::now(),
            settings: backup::portable(&self.cfg),
            marks: self.marks.clone(),
            zoom: config::load(&config::data_dir().join("zoom.json")),
            icons: self.favs.clone(),
            notes: super::notes::load(),
            spaces: self.book(),
            images: st.mine().into_iter().filter_map(|i| Some((i.clone(), st.get(&i, false)?, st.get(&i, true)?))).collect(),
        }
    }

    pub(super) fn on_backup(&mut self, e: CoreEv) {
        let bad = |s: &App, e: String| s.post(json!({"t": "bk", "st": "bad", "e": e}));
        match e {
            CoreEv::BackupSaved(Ok(p)) => {
                self.post(json!({"t": "bk", "st": ""}));
                self.toast(&format!("Đã lưu bản sao lưu: {p}"));
            }
            CoreEv::BackupSaved(Err(e)) => bad(self, e),
            CoreEv::BackupPicked(Ok(b)) if backup::is_backup(&b) => {
                self.bk_file = Some(b);
                self.post(json!({"t": "bk", "st": "ask"}));
            }
            CoreEv::BackupPicked(r) => self.toast(&r.err().unwrap_or_else(|| "File này không phải bản sao lưu của D-Browser".into())),
            CoreEv::BackupOpened(Ok(d)) => {
                self.bk_file = None;
                self.post(json!({"t": "bk", "st": "info", "at": d.at, "marks": d.marks.len(), "images": d.images.len()}));
                self.bk = Some(d);
            }
            CoreEv::BackupOpened(Err(e)) => bad(self, e),
            _ => {}
        }
    }

    fn restore_backup(&mut self, replace: bool) {
        let Some(d) = self.bk.take() else { return };
        let d = *d;
        let dir = config::data_dir();
        let mut added = 0;
        self.edit_marks(|m| {
            if replace {
                m.clear();
            }
            added = marks::merge(m, d.marks.clone());
        });
        let notes = d.notes.clone();
        self.edit_notes(|v| crate::core::notes::merge(v, notes));
        self.merge_spaces(d.spaces.clone());
        let st = nen::Store(dir.join("backgrounds"));
        let mut s = backup::apply(&self.cfg, &d.settings);
        for (old, big, small) in &d.images {
            if st.exists(old) {
                continue;
            }
            // ảnh được cấp mã mới, nên ảnh nền đang chọn cũng phải trỏ theo
            if let (Ok(id), true) = (st.add(big, small), s.bg == *old) {
                s.bg = id;
            }
        }
        if !matches!(s.bg.as_str(), "" | "auto" | "daily") && !st.exists(&s.bg) {
            s.bg = "auto".into();
        }
        for (h, i) in &d.icons {
            nen::keep_icon(&mut self.favs, h, i);
        }
        let zoom: std::collections::BTreeMap<String, f64> = d.zoom.into_iter().map(|(k, v)| (k, crate::core::zoom::clamp(v))).collect();
        let _ = config::save(&dir.join("zoom.json"), &zoom);
        self.zooms = crate::core::zoom::Zooms::open(dir.join("zoom.json"), false);
        self.cfg = s;
        self.save();
        // áp ngay những mục mà phần khác đang giữ bản riêng
        self.sh.adblock.set(self.cfg.adblock);
        self.sh.https_first.set(self.cfg.https_first);
        self.sh.hide_cookies.set(self.cfg.cookies);
        self.sh.clean_links.set(self.cfg.clean_links);
        self.sh.scam_on.set(self.cfg.scam);
        self.sh.video_button.set(self.cfg.video_button);
        *self.sh.off.borrow_mut() = self.cfg.adblock_off.iter().cloned().collect();
        self.apply_saving();
        self.apply_theme();
        self.zoom_same("");
        lang::set(&self.cfg.ui);
        self.set_title();
        self.layout();
        self.load_ui();
        self.after_ui = Some(format!("Đã khôi phục cài đặt và {added} dấu trang"));
    }

    // ------------------------------------------------------------------ lệnh từ giao diện

    pub(super) fn on_work_msg(&mut self, v: &Value) -> bool {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let g = v["g"].as_u64().unwrap_or(0) as u32;
        match v["t"].as_str().unwrap_or("") {
            "gfold" => {
                let on = !self.folded(g);
                self.fold(g, on);
            }
            "gedit" => {
                self.gedit = g;
                self.ext_close();
                self.panel = "group".into();
                self.layout();
                self.sh.dirty.set(true);
            }
            "gset" => {
                if let Some(x) = self.group(g) {
                    if let Some(n) = v["name"].as_str() {
                        x.name = n.trim().chars().take(40).collect();
                    }
                    if let Some(c) = v["color"].as_u64() {
                        x.color = c.min(groups::COLORS as u64 - 1) as u8;
                    }
                }
                self.sh.dirty.set(true);
            }
            "gungroup" => {
                self.tabs.iter_mut().filter(|t| t.group == g).for_each(|t| t.group = 0);
                self.sweep_groups();
                self.sh.dirty.set(true);
            }
            "gclose" => {
                let ids: Vec<u32> = self.tabs.iter().filter(|t| t.group == g).map(|t| t.id).collect();
                ids.into_iter().for_each(|i| self.close_tab(i));
                self.sweep_groups();
            }
            "gnewtab" => {
                if let Some(last) = self.tabs.iter().rfind(|t| t.group == g).map(|t| t.id) {
                    self.new_tab(Some(last), false);
                }
            }
            "reader" => self.toggle_reader(),
            "rlook" => {
                self.cfg.reader.set(&s("k"), &v["v"]);
                self.save();
                let js = reader::look_js(&self.cfg.reader);
                for wv in self.all_tabs().filter(|t| t.reader).filter_map(|t| t.wv.as_ref()) {
                    view::eval(wv, &js, |_| {});
                }
                self.sh.dirty.set(true);
            }
            "kwsave" => {
                let old = s("old");
                match keywords::clean(&s("key"), &s("name"), &s("url")) {
                    None => self.post(json!({"t": "kwbad", "e": "Chưa đúng. Từ khoá viết liền, địa chỉ phải có %s ở chỗ đặt nội dung cần tìm."})),
                    Some(k) if k.key != old && self.cfg.keywords.iter().any(|x| x.key == k.key) => self.post(json!({"t": "kwbad", "e": "Từ khoá này đã có"})),
                    Some(k) => {
                        match self.cfg.keywords.iter().position(|x| x.key == old) {
                            Some(i) => self.cfg.keywords[i] = k,
                            None if self.cfg.keywords.len() < keywords::MAX => self.cfg.keywords.push(k),
                            None => {}
                        }
                        self.save();
                        self.post(json!({"t": "kwok"}));
                        self.sh.dirty.set(true);
                    }
                }
            }
            "kwdel" => {
                self.cfg.keywords.retain(|k| k.key != s("key"));
                self.save();
                self.sh.dirty.set(true);
            }
            "kwreset" => {
                for d in keywords::defaults() {
                    if !self.cfg.keywords.iter().any(|k| k.key == d.key) {
                        self.cfg.keywords.push(d);
                    }
                }
                self.save();
                self.sh.dirty.set(true);
            }
            // dẫn xuất khoá từ mật khẩu cố ý chậm, nên chạy ở luồng riêng
            "backup" => {
                let (pw, d, bus) = (s("pw"), self.make_backup(), self.bus.clone());
                if self.sh.private.get() || pw.chars().count() < backup::MIN_PASSWORD {
                    return true;
                }
                let day = s("day").chars().filter(|c| c.is_ascii_digit() || *c == '-').take(10).collect::<String>();
                let p = app::unique(&self.dl_dir(), &format!("D-Browser-sao-luu-{day}.dbbak"));
                std::thread::spawn(move || {
                    let r = backup::seal(&d, &pw).and_then(|b| std::fs::write(&p, b).map_err(|e| e.to_string()));
                    bus.send(CoreEv::BackupSaved(r.map(|_| p.display().to_string())));
                });
            }
            "bkpick" => window::pick(window::Pick::Backup, self.bus.clone(), self.cfg.download_dir.clone()),
            "bkopen" => {
                if let Some(b) = self.bk_file.clone() {
                    let (pw, bus) = (s("pw"), self.bus.clone());
                    std::thread::spawn(move || bus.send(CoreEv::BackupOpened(backup::open(&b, &pw).map(Box::new))));
                }
            }
            "bkapply" => self.restore_backup(v["replace"].as_bool().unwrap_or(false)),
            "bkcancel" => (self.bk_file, self.bk) = (None, None),
            _ => return false,
        }
        true
    }
}
