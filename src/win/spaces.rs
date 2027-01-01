//! Không gian làm việc: `App::tabs` chỉ chứa tab của không gian đang mở, tab của các không gian khác nằm ở `away`.
use super::app::{App, Show, Tab};
use super::multi::Menu;
use super::*;
use crate::core::lang::tr;
use crate::core::session::{Saved, SavedTab};
use crate::core::spaces::{self, Book, Space, Store};
use crate::core::{config, groups, split, urls};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, ShowWindow, SW_HIDE};

const SPACE_NEW: usize = 120;
const SPACE_EDIT: usize = 121;
/// Chuyển tab sang không gian có mã = lệnh - TO_SPACE.
const TO_SPACE: usize = 30_000;
/// Mở không gian có mã = lệnh - GO_SPACE.
const GO_SPACE: usize = 40_000;

/// Bộ tab của một không gian đang không mở.
#[derive(Default)]
pub(super) struct Live {
    pub(super) tabs: Vec<Tab>,
    pairs: Vec<split::Pair>,
    groups: Vec<groups::Group>,
    active: u32,
}
pub(super) enum Away {
    /// Các tab vẫn còn sống (đang chạy hoặc đang ngủ).
    Live(Live),
    /// Chưa mở lần nào từ lúc khởi động: mới chỉ có địa chỉ.
    Cold(Saved),
}
impl Away {
    fn len(&self) -> usize {
        match self {
            Away::Live(l) => l.tabs.iter().filter(|t| !t.url.is_empty()).count(),
            Away::Cold(s) => s.tabs.len(),
        }
    }
}

#[derive(Default)]
pub(super) struct Spaces {
    /// None: cửa sổ khác đang giữ, hoặc cửa sổ ẩn danh.
    store: Option<Store>,
    pub(super) list: Vec<(u32, String, u8)>,
    pub(super) cur: u32,
    pub(super) away: HashMap<u32, Away>,
}
impl Spaces {
    pub(super) fn tabs(&self) -> impl Iterator<Item = &Tab> {
        self.away.values().filter_map(|a| if let Away::Live(l) = a { Some(l.tabs.iter()) } else { None }).flatten()
    }
    pub(super) fn tabs_mut(&mut self) -> impl Iterator<Item = &mut Tab> {
        self.away.values_mut().filter_map(|a| if let Away::Live(l) = a { Some(l.tabs.iter_mut()) } else { None }).flatten()
    }
    /// Đang đóng cửa sổ: nhả file để không ghi đè bằng danh sách rỗng, và để cửa sổ mở lại dùng được ngay.
    pub(super) fn release(&mut self) {
        self.store = None;
    }
    /// Cửa sổ giữ các không gian vừa đóng thì cửa sổ này nhận lấy.
    pub(super) fn free(&self) -> bool {
        self.store.is_none()
    }
    pub(super) fn drain(&mut self) -> Vec<Tab> {
        self.away.drain().filter_map(|(_, a)| if let Away::Live(l) = a { Some(l.tabs) } else { None }).flatten().collect()
    }
}

/// Ẩn hẳn một tab vừa rời khỏi không gian đang mở. Trang vẫn chạy, tự ngủ theo cài đặt như tab ẩn khác.
pub(super) fn conceal(t: &mut Tab) {
    t.hidden = Instant::now();
    unsafe {
        if let Some(c) = &t.ctl {
            let _ = c.SetIsVisible(false);
        }
        if let Some(w) = t.wv.as_ref().and_then(|w| windows::core::Interface::cast::<ICoreWebView2_19>(w).ok()) {
            let _ = w.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
        }
        let _ = ShowWindow(t.host, SW_HIDE);
    }
}

pub(super) fn destroy(t: Tab) {
    unsafe {
        if let Some(c) = &t.ctl {
            let _ = c.Close();
        }
        let _ = DestroyWindow(t.host);
    }
}

fn kept(t: &Tab) -> bool {
    urls::is_web(&t.url) && t.show != Show::NewTab
}
fn one(t: &Tab) -> SavedTab {
    SavedTab { url: t.url.clone(), title: t.title.clone(), pinned: t.pinned, group: t.group, split: 0.0 }
}
pub(super) fn pack(tabs: &[Tab], pairs: &[split::Pair], groups: &[groups::Group], active: u32) -> Saved {
    let mut out = Saved::default();
    for t in tabs.iter().filter(|t| kept(t)) {
        if t.id == active {
            out.active = out.tabs.len();
        }
        let at = pairs.iter().find(|p| p.l == t.id && tabs.iter().any(|x| x.id == p.r && kept(x))).map_or(0.0, |p| p.at);
        out.tabs.push(SavedTab { split: at, ..one(t) });
    }
    out.groups = groups.iter().filter(|g| out.tabs.iter().any(|t| t.group == g.id)).cloned().collect();
    out
}

impl App {
    /// Mọi tab của mọi không gian.
    pub(super) fn all_tabs(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter().chain(self.spaces.tabs())
    }

    /// Trả về không gian cần mở lại lúc khởi động (0: "Chung").
    pub(super) fn open_spaces(&mut self) -> u32 {
        if self.sh.private.get() {
            return 0;
        }
        let Some((st, book)) = Store::open(&config::data_dir()) else { return 0 };
        self.spaces.store = Some(st);
        for s in book.list {
            self.spaces.list.push((s.id, s.name, s.color));
            self.spaces.away.insert(s.id, Away::Cold(s.saved));
        }
        if self.cfg.startup == "restore" && !self.fresh_window && self.spaces.away.contains_key(&book.current) {
            return book.current;
        }
        0
    }

    /// Khởi động thẳng vào không gian `id`: cất phiên của "Chung" lại, trả về các tab cần dựng.
    pub(super) fn start_in(&mut self, id: u32, common: Saved) -> Saved {
        self.spaces.away.insert(0, Away::Cold(common));
        self.spaces.cur = id;
        match self.spaces.away.remove(&id) {
            Some(Away::Cold(s)) => s,
            _ => Saved::default(),
        }
    }

    fn saved_of(&self, id: u32) -> Saved {
        if id == self.spaces.cur {
            return pack(&self.tabs, &self.pairs, &self.groups, self.active);
        }
        match self.spaces.away.get(&id) {
            Some(Away::Live(l)) => pack(&l.tabs, &l.pairs, &l.groups, l.active),
            Some(Away::Cold(s)) => s.clone(),
            None => Saved::default(),
        }
    }

    /// Tab của không gian "Chung", lưu theo phiên.
    pub(super) fn common_tabs(&self) -> Saved {
        self.saved_of(0)
    }

    pub(super) fn book(&self) -> Book {
        Book { list: self.spaces.list.iter().map(|(id, n, c)| Space { id: *id, name: n.clone(), color: *c, saved: self.saved_of(*id) }).collect(), current: self.spaces.cur }
    }

    pub(super) fn save_spaces(&mut self) {
        if self.spaces.store.is_none() {
            return;
        }
        let b = self.book();
        if let Some(s) = &mut self.spaces.store {
            s.save(b);
        }
    }

    /// Trang ở không gian khác tự đóng cửa sổ của nó.
    pub(super) fn close_away(&mut self, id: u32) {
        for a in self.spaces.away.values_mut() {
            let Away::Live(l) = a else { continue };
            if let Some(i) = l.tabs.iter().position(|t| t.id == id) {
                l.pairs.retain(|p| !p.has(id));
                let t = l.tabs.remove(i);
                if l.active == id {
                    l.active = l.tabs.first().map_or(0, |t| t.id);
                }
                self.sh.pages.borrow_mut().remove(&id);
                self.drop_asks(id);
                return destroy(t);
            }
        }
    }

    /// Không gian chứa tab này, nếu không phải không gian đang mở.
    pub(super) fn space_of(&self, tab: u32) -> Option<u32> {
        self.spaces.away.iter().find(|(_, a)| matches!(a, Away::Live(l) if l.tabs.iter().any(|t| t.id == tab))).map(|x| *x.0)
    }

    pub(super) fn space_go(&mut self, id: u32) {
        if id == self.spaces.cur || (id != 0 && !self.spaces.list.iter().any(|s| s.0 == id)) {
            return;
        }
        self.peek_close();
        self.set_fullscreen(false);
        let mut old = Live { tabs: std::mem::take(&mut self.tabs), pairs: std::mem::take(&mut self.pairs), groups: std::mem::take(&mut self.groups), active: self.active };
        old.tabs.iter_mut().for_each(conceal);
        self.spaces.away.insert(self.spaces.cur, Away::Live(old));
        self.spaces.cur = id;
        self.active = 0;
        self.gedit = 0;
        self.video = Value::Null;
        match self.spaces.away.remove(&id) {
            Some(Away::Live(l)) => {
                (self.tabs, self.pairs, self.groups) = (l.tabs, l.pairs, l.groups);
                self.active = l.active;
            }
            Some(Away::Cold(s)) => {
                if let Some(a) = self.unpack(s) {
                    self.active = a;
                }
            }
            None => {}
        }
        let a = self.active;
        if let Some(t) = self.tabs.iter().find(|t| t.id == a).or(self.tabs.first()).map(|t| t.id) {
            self.active = 0;
            self.select(t);
        } else {
            self.new_tab(None, false);
        }
        self.resend_icons();
        self.sh.dirty.set(true);
    }

    fn space_add(&mut self, name: &str, color: u8, with_tabs: bool) {
        if self.spaces.store.is_none() {
            return self.toast("Không gian làm việc đang mở ở một cửa sổ D-Browser khác");
        }
        if self.spaces.list.len() >= spaces::MAX {
            return self.toast("Đã đủ 30 không gian, hãy xoá bớt");
        }
        let mut name = spaces::clean_name(name);
        if name.is_empty() {
            name = tr("Không gian {}").replace("{}", &(self.spaces.list.len() + 1).to_string());
        }
        let id = self.spaces.list.iter().map(|s| s.0).max().unwrap_or(0) + 1;
        self.spaces.list.push((id, name, color % groups::COLORS));
        if with_tabs {
            // các tab đang mở đi theo không gian mới, không gian cũ bắt đầu lại từ trang trống
            let from = self.spaces.cur;
            self.peek_close();
            self.spaces.away.insert(from, Away::Live(Live::default()));
            self.spaces.cur = id;
        } else {
            self.space_go(id);
        }
        self.save_spaces();
        self.sh.dirty.set(true);
    }

    fn space_del(&mut self, id: u32) {
        if id == 0 || !self.spaces.list.iter().any(|s| s.0 == id) {
            return;
        }
        if id == self.spaces.cur {
            self.space_go(0);
        }
        self.spaces.list.retain(|s| s.0 != id);
        if let Some(Away::Live(l)) = self.spaces.away.remove(&id) {
            for t in l.tabs {
                self.sh.pages.borrow_mut().remove(&t.id);
                self.drop_asks(t.id);
                destroy(t);
            }
        }
        self.save_spaces();
        self.sh.dirty.set(true);
    }

    /// Chuyển một tab sang không gian khác, ở lại không gian đang mở.
    fn space_move(&mut self, tab: u32, to: u32) {
        if to == self.spaces.cur || (to != 0 && !self.spaces.list.iter().any(|s| s.0 == to)) {
            return;
        }
        let Some(i) = self.tabs.iter().position(|t| t.id == tab) else { return };
        self.unsplit(tab);
        if self.tabs.len() == 1 {
            self.new_tab(None, false);
        } else if tab == self.active {
            let next = self.tabs[if i + 1 < self.tabs.len() { i + 1 } else { i - 1 }].id;
            self.select(next);
        }
        let Some(i) = self.tabs.iter().position(|t| t.id == tab) else { return };
        let mut t = self.tabs.remove(i);
        (t.group, t.pinned) = (0, false);
        conceal(&mut t);
        match self.spaces.away.entry(to).or_insert_with(|| Away::Live(Live::default())) {
            Away::Live(l) => {
                l.active = if l.tabs.is_empty() { t.id } else { l.active };
                l.tabs.push(t);
            }
            Away::Cold(s) => {
                if kept(&t) {
                    s.tabs.push(one(&t));
                }
                self.sh.pages.borrow_mut().remove(&t.id);
                destroy(t);
            }
        }
        let name = self.space_name(to);
        self.toast(&format!("Đã chuyển tab sang {name}"));
        self.layout();
        self.sh.dirty.set(true);
    }

    pub(super) fn space_name(&self, id: u32) -> String {
        self.spaces.list.iter().find(|s| s.0 == id).map(|s| s.1.clone()).unwrap_or_else(|| tr("Chung"))
    }

    pub(super) fn spaces_state(&self) -> Value {
        let n = |id: u32| if id == self.spaces.cur { self.tabs.iter().filter(|t| !t.url.is_empty()).count() } else { self.spaces.away.get(&id).map_or(0, Away::len) };
        let list: Vec<Value> = std::iter::once((0, tr("Chung"), 0)).chain(self.spaces.list.iter().cloned()).map(|(id, name, color)| json!({"id": id, "name": name, "color": color, "n": n(id)})).collect();
        json!({"on": self.spaces.store.is_some(), "cur": self.spaces.cur, "list": list})
    }

    /// Menu bật ra khi bấm nút không gian làm việc.
    pub(super) fn space_menu(&self) -> Menu {
        let esc = |s: &str| s.replace('&', "&&");
        let mut v: Menu = std::iter::once((0, tr("Chung"), 0u8))
            .chain(self.spaces.list.iter().cloned())
            .map(|(id, name, _)| {
                let n = if id == self.spaces.cur { self.tabs.iter().filter(|t| !t.url.is_empty()).count() } else { self.spaces.away.get(&id).map_or(0, Away::len) };
                let mark = if id == self.spaces.cur { "●  " } else { "     " };
                Some((hs(&format!("{mark}{}{}", esc(&name), if n > 0 { format!("  ({n})") } else { String::new() })), GO_SPACE + id as usize, true))
            })
            .collect();
        v.extend([None, Some((hs(&tr("Không gian mới…")), SPACE_NEW, true))]);
        if !self.spaces.list.is_empty() {
            v.push(Some((hs(&tr("Đổi tên, màu, xoá…")), SPACE_EDIT, true)));
        }
        v
    }
    /// Các mục "chuyển sang không gian" trong menu chuột phải của tab.
    pub(super) fn space_items(&self) -> Menu {
        if self.spaces.store.is_none() || self.spaces.list.is_empty() {
            return vec![];
        }
        let mut v: Menu = vec![None];
        for (id, name) in std::iter::once((0, tr("Chung"))).chain(self.spaces.list.iter().map(|s| (s.0, s.1.clone()))).filter(|s| s.0 != self.spaces.cur) {
            v.push(Some((hs(&tr("Chuyển sang không gian \"{}\"").replace("{}", &name.replace('&', "&&"))), TO_SPACE + id as usize, true)));
        }
        v
    }
    pub(super) fn space_cmd(&mut self, tab: u32, cmd: usize) -> bool {
        match cmd {
            SPACE_NEW | SPACE_EDIT => {
                self.ext_close();
                self.panel = "spaces".into();
                self.layout();
                self.sh.dirty.set(true);
            }
            c if c >= GO_SPACE => self.space_go((c - GO_SPACE) as u32),
            c if c >= TO_SPACE => self.space_move(tab, (c - TO_SPACE) as u32),
            _ => return false,
        }
        true
    }

    pub(super) fn on_space_msg(&mut self, v: &Value) -> bool {
        let id = v["id"].as_u64().unwrap_or(0) as u32;
        let color = v["color"].as_u64().unwrap_or(0) as u8 % groups::COLORS;
        match v["t"].as_str().unwrap_or("") {
            "spacemenu" if self.spaces.store.is_some() => self.popup_menu(0, 2),
            "spacemenu" => self.toast("Không gian làm việc đang mở ở một cửa sổ D-Browser khác"),
            "spacego" => self.space_go(id),
            "spacenew" => self.space_add(v["name"].as_str().unwrap_or(""), color, v["tabs"].as_bool().unwrap_or(false)),
            "spaceset" => {
                let name = spaces::clean_name(v["name"].as_str().unwrap_or(""));
                if let Some(s) = self.spaces.list.iter_mut().find(|s| s.0 == id) {
                    if !name.is_empty() {
                        s.1 = name;
                    }
                    s.2 = color;
                }
                self.sh.dirty.set(true);
            }
            "spacedel" => self.space_del(id),
            _ => return false,
        }
        true
    }

    /// Trộn các không gian trong bản sao lưu: chỉ thêm những cái chưa có tên trùng.
    pub(super) fn merge_spaces(&mut self, b: Book) {
        if self.spaces.store.is_none() {
            return;
        }
        for s in b.list {
            if self.spaces.list.len() < spaces::MAX && !self.spaces.list.iter().any(|x| x.1 == s.name) {
                let id = self.spaces.list.iter().map(|s| s.0).max().unwrap_or(0) + 1;
                self.spaces.list.push((id, s.name, s.color));
                self.spaces.away.insert(id, Away::Cold(s.saved));
            }
        }
        self.save_spaces();
        self.sh.dirty.set(true);
    }
}
