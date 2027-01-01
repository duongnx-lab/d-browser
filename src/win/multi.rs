//! Xem nhiều thứ cùng lúc: chia đôi màn hình, thanh bên, cùng menu chuột phải trên link.
use super::app::{App, Show, Tab};
use super::*;
use crate::core::lang::tr;
use crate::core::split::{self, Pair};
use crate::core::{sidebar, start, urls, zoom};
use serde_json::{json, Value};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::Interface;

/// Lệnh trong menu chuột phải của tab và menu của nút chia đôi, nối tiếp các mã ở workspace.rs.
const WITH_THIS: usize = 110;
const SWAP: usize = 111;
const EVEN: usize = 112;
const UNSPLIT: usize = 113;
/// Bề rộng (pixel CSS) của dải biểu tượng, khe giữa hai nửa, viền quanh mỗi nửa và tiêu đề trang ở thanh bên.
pub(super) const RAIL: i32 = 44;
pub(super) const GAP: i32 = 8;
pub(super) const EDGE: i32 = 2;
pub(super) const SIDE_HEAD: i32 = 42;
/// Hẹp hơn mức này thì chỉ hiện nửa đang dùng.
pub(super) const MIN_SPLIT: i32 = 480;

/// Một trang ở thanh bên. Giữ chạy cả khi đang ẩn để còn nhận tin nhắn.
pub(super) struct SideWeb {
    pub(super) id: u32,
    /// Địa chỉ trong cài đặt, dùng làm khoá.
    pub(super) key: String,
    pub(super) host: HWND,
    pub(super) ctl: Option<ICoreWebView2Controller>,
    pub(super) wv: Option<ICoreWebView2>,
    title: String,
    zoom_hold: Instant,
    /// Lần cuối xem trang có bị tràn ngang không.
    fit_at: Instant,
}

pub(super) type Menu = Vec<Option<(HSTRING, usize, bool)>>;

impl App {
    // ------------------------------------------------------------------ chia đôi

    pub(super) fn pair_of(&self, id: u32) -> Option<Pair> {
        self.pairs.iter().find(|p| p.has(id)).copied()
    }
    /// Cặp đang hiện trên màn hình.
    pub(super) fn pair_now(&self) -> Option<Pair> {
        self.pair_of(self.active).filter(|_| !self.solo)
    }
    pub(super) fn visible(&self, id: u32) -> bool {
        id == self.active || self.pair_now().is_some_and(|p| p.has(id)) || self.is_peek(id)
    }

    pub(super) fn split_with(&mut self, left: u32, right: u32) {
        if left == right || self.tab(left).is_none() || self.tab(right).is_none() {
            return;
        }
        self.pairs.retain(|p| !p.has(left) && !p.has(right));
        self.pairs.push(Pair { l: left, r: right, at: 0.5 });
        self.pair_follow(left);
        self.arrange_tabs(0);
        self.wake_visible();
        self.layout();
        self.sh.dirty.set(true);
    }

    /// Mở nửa bên phải trống để người dùng gõ địa chỉ hoặc chọn một tab đang mở.
    pub(super) fn split_new(&mut self) {
        let a = self.active;
        let b = self.new_tab(Some(a), true);
        self.split_with(a, b);
        self.select(b);
    }

    pub(super) fn unsplit(&mut self, id: u32) {
        self.pairs.retain(|p| !p.has(id));
        self.layout();
        self.sh.dirty.set(true);
    }

    pub(super) fn toggle_split(&mut self) {
        match self.pair_of(self.active) {
            Some(_) => self.unsplit(self.active),
            None => self.split_new(),
        }
    }

    /// Tab kia của cặp theo cùng nhóm và trạng thái ghim.
    pub(super) fn pair_follow(&mut self, id: u32) {
        let Some(p) = self.pair_of(id) else { return };
        let Some((g, pin)) = self.tab(id).map(|t| (t.group, t.pinned)) else { return };
        if let Some(t) = self.tab(p.other(id)) {
            (t.group, t.pinned) = (g, pin);
        }
        self.arrange_tabs(id);
    }

    pub(super) fn arrange_tabs(&mut self, moved: u32) {
        if self.pairs.is_empty() {
            return;
        }
        let order: Vec<u32> = self.tabs.iter().map(|t| t.id).collect();
        let new = split::arrange(&order, &mut self.pairs, moved);
        if new != order {
            self.tabs.sort_by_key(|t| new.iter().position(|x| *x == t.id));
        }
    }

    /// Tab đang hiện mà còn ngủ thì nạp trang.
    pub(super) fn wake_visible(&mut self) {
        let need = |t: &&Tab| t.show == Show::Web && t.wv.is_none() && !t.creating && !t.url.is_empty();
        let v: Vec<(u32, String)> = self.tabs.iter().filter(|t| self.visible(t.id)).filter(need).map(|t| (t.id, t.url.clone())).collect();
        for (id, u) in v {
            self.go(id, u);
        }
    }

    /// Bấm vào nửa kia: nửa đó thành tab đang dùng.
    pub(super) fn on_focus(&mut self, id: u32) {
        if id == self.active || self.locked || !self.pair_now().is_some_and(|p| p.has(id)) {
            return;
        }
        self.active = id;
        self.video = Value::Null;
        self.drop = 0;
        self.layout();
        self.set_title();
        self.sh.dirty.set(true);
    }

    pub(super) fn split_items(&self, id: u32) -> Menu {
        let m = |s: &str, c: usize| Some((hs(&tr(s)), c, true));
        match self.pair_of(id) {
            Some(_) => vec![None, m("Đổi hai nửa cho nhau", SWAP), m("Chia đều", EVEN), m("Thôi chia đôi", UNSPLIT)],
            None if id == self.active => vec![None, m("Chia đôi màn hình (F8)", WITH_THIS)],
            None => vec![None, m("Xem cạnh tab đang mở", WITH_THIS)],
        }
    }
    pub(super) fn split_cmd(&mut self, id: u32, cmd: usize) -> bool {
        match cmd {
            WITH_THIS if id == self.active => self.split_new(),
            WITH_THIS => {
                let a = self.active;
                self.split_with(a, id);
            }
            SWAP | EVEN => {
                if let Some(p) = self.pairs.iter_mut().find(|p| p.has(id)) {
                    *p = if cmd == SWAP { Pair { l: p.r, r: p.l, at: 1.0 - p.at } } else { Pair { at: 0.5, ..*p } };
                }
                self.arrange_tabs(0);
                self.layout();
                self.sh.dirty.set(true);
            }
            UNSPLIT => self.unsplit(id),
            _ => return false,
        }
        true
    }

    fn link_beside(&mut self, id: u32, url: String) {
        if !self.sh.can_open(&url) {
            return;
        }
        let from = if self.tab(id).is_some() { id } else { self.active };
        if let Some(p) = self.pair_of(from) {
            return self.go(p.other(from), url);
        }
        let b = self.new_tab(Some(from), true);
        if let Some(t) = self.tab(b) {
            (t.url, t.show) = (url, Show::Web);
        }
        self.split_with(from, b);
    }

    // ------------------------------------------------------------------ thanh bên

    pub(super) fn rail_on(&self) -> bool {
        self.cfg.side_on && !self.sh.private.get() && !self.fullscreen && !self.locked
    }
    /// Trang đang mở ở thanh bên. Khi có bảng khác (tải xuống, cài đặt...) thì nhường chỗ rồi hiện lại sau.
    pub(super) fn side_now(&self) -> Option<&SideWeb> {
        if !self.rail_on() || !self.panel.is_empty() {
            return None;
        }
        self.side.iter().find(|s| s.key == self.side_open)
    }

    fn side_toggle(&mut self, url: &str) {
        self.ext_close();
        let again = self.side_open == url && self.panel.is_empty();
        self.panel.clear();
        self.side_open = if again || !self.cfg.side.iter().any(|i| i.url == url) { String::new() } else { url.into() };
        if !self.side_open.is_empty() && !self.side.iter().any(|s| s.key == url) {
            let id = self.next;
            self.next += 1;
            let host = window::child(self.sh.hwnd.get());
            self.side.push(SideWeb { id, key: url.into(), host, ctl: None, wv: None, title: String::new(), zoom_hold: Instant::now(), fit_at: Instant::now() });
            view::create(&self.sh, host, id, After::Navigate(url.into()));
        }
        self.layout();
        if let Some(c) = self.side_now().and_then(|s| s.ctl.as_ref()) {
            unsafe {
                let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
        self.sh.dirty.set(true);
    }

    /// Đóng hẳn một trang ở thanh bên để trả lại RAM.
    fn side_free(&mut self, url: &str) {
        let Some(i) = self.side.iter().position(|s| s.key == url) else { return };
        let s = self.side.remove(i);
        self.sh.pages.borrow_mut().remove(&s.id);
        self.drop_asks(s.id);
        unsafe {
            if let Some(c) = &s.ctl {
                let _ = c.Close();
            }
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(s.host);
        }
        if self.side_open == url {
            self.side_open.clear();
        }
        self.layout();
        self.sh.dirty.set(true);
    }

    fn side_ready(&mut self, i: usize, ctl: Option<ICoreWebView2Controller>, after: After) {
        let wv = ctl.as_ref().and_then(|c| unsafe { c.CoreWebView2() }.ok());
        let ok = match (&ctl, &wv) {
            (Some(c), Some(w)) => view::wire(&self.sh, self.side[i].id, c, w).is_ok(),
            _ => false,
        };
        let key = self.side[i].key.clone();
        (self.side[i].ctl, self.side[i].wv) = (ctl, wv.clone());
        if !ok {
            self.side_free(&key);
            return self.toast("Không mở được trang ở thanh bên");
        }
        self.side_zoom(i);
        self.layout();
        if let (Some(w), After::Navigate(u)) = (wv, after) {
            unsafe {
                let _ = w.Navigate(&hs(&u));
            }
        }
        self.sh.dirty.set(true);
    }

    fn side_zoom(&mut self, i: usize) {
        let s = &mut self.side[i];
        let want = self.cfg.side.iter().find(|x| x.url == s.key).map(|x| zoom::clamp(x.zoom)).unwrap_or(1.0);
        s.zoom_hold = Instant::now();
        if let Some(c) = &s.ctl {
            unsafe {
                let _ = c.SetZoomFactor(want);
            }
        }
    }

    /// Trang không co được theo cột hẹp thì tự thu nhỏ cho vừa, trừ khi người dùng đã tự chọn mức phóng.
    pub(super) fn side_fit(&mut self) {
        let Some(id) = self.side_now().map(|s| s.id) else { return };
        let Some(i) = self.side.iter().position(|s| s.id == id) else { return };
        let own = self.cfg.side.iter().any(|x| x.url == self.side[i].key && (x.zoom - 1.0).abs() > 0.004);
        let s = &mut self.side[i];
        if own || s.fit_at.elapsed() < Duration::from_millis(1500) {
            return;
        }
        s.fit_at = Instant::now();
        if let Some(wv) = &s.wv {
            let sh = self.sh.clone();
            view::eval(wv, "(()=>{const d=document.scrollingElement;return d&&document.readyState!=='loading'?d.scrollWidth/d.clientWidth:1})()", move |r| {
                let v = r.as_f64().unwrap_or(1.0);
                if v > 1.02 {
                    sh.push(Ev::SideWide(id, v));
                }
            });
        }
    }

    /// Sự kiện của các trang ở thanh bên. Trả về false nếu là của tab thường.
    pub(super) fn on_side(&mut self, e: Ev) -> Option<Ev> {
        let id = match &e {
            Ev::TabView(id, ..) | Ev::Title(id, _) | Ev::Icon(id, _) | Ev::Zoom(id) | Ev::Committed(id) | Ev::Clean(id, _) | Ev::Scam(id, _) | Ev::Upgrade { id, .. } | Ev::Crash(id) | Ev::SideWide(id, _) => *id,
            _ => return Some(e),
        };
        let Some(i) = self.side.iter().position(|s| s.id == id) else { return Some(e) };
        let go = |s: &SideWeb, u: &str| {
            if let Some(w) = &s.wv {
                unsafe {
                    let _ = w.Navigate(&hs(u));
                }
            }
        };
        match e {
            Ev::TabView(_, ctl, after) => self.side_ready(i, ctl, after),
            Ev::Title(_, t) => {
                self.side[i].title = t.chars().take(200).collect();
                self.sh.dirty.set(true);
            }
            Ev::Icon(_, data) => {
                let host = urls::host(&self.side[i].key);
                if start::keep_icon(&mut self.favs, &host, &data) {
                    self.save_favs();
                }
            }
            Ev::Committed(_) => self.side_zoom(i),
            Ev::Zoom(_) if self.side[i].zoom_hold.elapsed() > Duration::from_millis(400) => {
                let mut f = 0.0;
                let ok = self.side[i].ctl.as_ref().is_some_and(|c| unsafe { c.ZoomFactor(&mut f) }.is_ok());
                let key = self.side[i].key.clone();
                if let (true, Some(x)) = (ok, self.cfg.side.iter_mut().find(|x| x.url == key)) {
                    if (x.zoom - f).abs() > 0.004 {
                        x.zoom = zoom::clamp(f);
                        self.save();
                    }
                }
            }
            Ev::SideWide(_, by) => {
                let s = &mut self.side[i];
                if let Some(c) = &s.ctl {
                    let mut f = 1.0;
                    unsafe {
                        if c.ZoomFactor(&mut f).is_ok() && f > 0.51 {
                            s.zoom_hold = Instant::now();
                            let _ = c.SetZoomFactor((f / by).max(0.5));
                        }
                    }
                }
            }
            Ev::Clean(_, u) | Ev::Upgrade { to: u, .. } => go(&self.side[i], &u),
            Ev::Scam(..) => self.toast("Đã chặn một trang nằm trong danh sách lừa đảo"),
            Ev::Crash(_) => {
                let key = self.side[i].key.clone();
                self.side_free(&key);
                self.toast("Trang ở thanh bên vừa bị treo. Bấm biểu tượng để mở lại.");
            }
            _ => {}
        }
        None
    }

    /// Phần trạng thái gửi thêm cho giao diện.
    pub(super) fn multi_state(&self, url: &str) -> Value {
        let live = |u: &str| self.side.iter().find(|s| s.key == u);
        json!({
            "pairs": self.pairs, "rail": self.cfg.side_on && !self.sh.private.get(),
            "side": self.cfg.side.iter().map(|i| json!({"name": i.name, "url": i.url, "live": live(&i.url).is_some(), "n": live(&i.url).map(|s| sidebar::unread(&s.title)).unwrap_or(0)})).collect::<Vec<_>>(),
            "sideOpen": self.side_open,
            "clean": self.sh.cleaned(url),
            "warnWhy": match self.cur().map(|t| &t.show) { Some(Show::Scam(u)) => self.warn_why(u), _ => Value::Null },
            "spaces": self.spaces_state(), "peek": self.peek_state(),
            "guard": {"cookies": self.cfg.cookies, "links": self.cfg.clean_links, "scam": self.cfg.scam, "scan": self.cfg.scan, "scanol": self.cfg.scan_online, "vt": self.vt_key, "suggest": self.cfg.suggest, "scams": self.sh.scam.borrow().as_ref().map(|l| l.len()), "scamTime": self.sh.scam.borrow().as_ref().map(|l| l.time)},
        })
    }

    pub(super) fn on_multi_msg(&mut self, v: &Value) -> bool {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let id = v["id"].as_u64().unwrap_or(0) as u32;
        match v["t"].as_str().unwrap_or("") {
            "split" => self.toggle_split(),
            // chọn một tab đang mở cho nửa trống: tab đó thế chỗ
            "splitpick" => {
                let a = self.active;
                if let (Some(p), true) = (self.pair_of(a), self.cur().is_some_and(|t| t.show == Show::NewTab)) {
                    if !p.has(id) && self.tab(id).is_some() {
                        let keep = p.other(a);
                        let (l, r) = if p.l == a { (id, keep) } else { (keep, id) };
                        self.active = keep;
                        self.close_tab(a);
                        self.split_with(l, r);
                        self.select(id);
                    }
                }
            }
            "splitat" => {
                let a = self.active;
                if let Some(p) = self.pairs.iter_mut().find(|p| p.has(a)) {
                    p.at = split::clamp(v["v"].as_f64().unwrap_or(0.5));
                }
                self.layout();
            }
            "splitmenu" => self.popup_menu(self.active, 1),
            "scamok" => {
                if let Some(Show::Scam(u)) = self.cur().map(|t| t.show.clone()) {
                    self.trust(&u);
                    self.go(self.active, u);
                }
            }
            "side" => self.side_toggle(&s("url")),
            "sidereload" => unsafe {
                self.side_now().and_then(|s| s.wv.as_ref()).map(|w| w.Reload());
            },
            "sidehome" => {
                if let Some(x) = self.side_now() {
                    if let Some(w) = &x.wv {
                        unsafe {
                            let _ = w.Navigate(&hs(&x.key));
                        }
                    }
                }
            }
            "sidetab" => {
                let u = self.side_now().and_then(|s| s.wv.as_ref()).map(|w| gs(|p| unsafe { w.Source(p) })).unwrap_or_default();
                if urls::is_web(&u) {
                    self.open(&u, false);
                }
            }
            "sidefree" => self.side_free(&s("url")),
            "sidew" => {
                self.cfg.side_w = (v["w"].as_f64().unwrap_or(420.0) as i32).clamp(sidebar::WIDTH.0, sidebar::WIDTH.1);
                self.layout();
                if v["end"].as_bool() == Some(true) {
                    // bề rộng mới: thử lại cỡ gốc, còn tràn thì side_fit() thu nhỏ lại
                    if let Some(i) = self.side.iter().position(|s| s.key == self.side_open) {
                        self.side_zoom(i);
                    }
                    self.save();
                }
            }
            "sidesave" => {
                let old = s("old");
                match sidebar::clean(&s("name"), &s("url")) {
                    None => self.post(json!({"t": "sidebad", "e": "Địa chỉ chưa đúng. Ví dụ: vnexpress.net"})),
                    Some(x) if x.url != old && self.cfg.side.iter().any(|i| i.url == x.url) => self.post(json!({"t": "sidebad", "e": "Trang này đã có ở thanh bên"})),
                    Some(x) => {
                        match self.cfg.side.iter().position(|i| i.url == old) {
                            Some(i) => {
                                if x.url != old {
                                    self.side_free(&old);
                                }
                                self.cfg.side[i] = x;
                            }
                            None if self.cfg.side.len() < sidebar::MAX => self.cfg.side.push(x),
                            None => {
                                self.post(json!({"t": "sidebad", "e": "Thanh bên đã đủ 12 trang"}));
                                return true;
                            }
                        }
                        self.save();
                        self.post(json!({"t": "sideok"}));
                        self.send_favs();
                        self.sh.dirty.set(true);
                    }
                }
            }
            "sidedel" => {
                self.side_free(&s("url"));
                self.cfg.side.retain(|i| i.url != s("url"));
                self.save();
                self.sh.dirty.set(true);
            }
            "sidemove" => {
                if let (Some(i), Some(j)) = (self.cfg.side.iter().position(|b| b.url == s("url")), self.cfg.side.iter().position(|b| b.url == s("at"))) {
                    let b = self.cfg.side.remove(i);
                    self.cfg.side.insert(j, b);
                    self.save();
                    self.sh.dirty.set(true);
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn on_link(&mut self, e: Ev) {
        match e {
            Ev::LinkBeside(id, u) => self.link_beside(id, u),
            Ev::LinkCopy(u) => {
                let c = self.sh.shield.borrow().as_ref().and_then(|s| s.links.clean(&u));
                let ok = window::copy_text(self.sh.hwnd.get(), c.as_deref().unwrap_or(&u));
                self.toast(match (ok, c) {
                    (false, _) => "Không chép được, thử lại nhé",
                    (_, Some(_)) => "Đã chép link, bỏ phần theo dõi",
                    _ => "Đã chép link. Link này không có mã theo dõi.",
                });
            }
            _ => {}
        }
    }
}

/// Thêm mục vào menu chuột phải có sẵn của trang: với link, và với đoạn đang bôi đen.
pub fn link_menu(sh: &Rc<Shared>, id: u32, wv: &ICoreWebView2) -> windows::core::Result<()> {
    let mut tk = 0;
    let s = sh.clone();
    unsafe {
        wv.cast::<ICoreWebView2_11>()?.add_ContextMenuRequested(
            &webview2_com::ContextMenuRequestedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let t = a.ContextMenuTarget()?;
                let url = gs(|p| t.LinkUri(p));
                let link = gb(|p| t.HasLinkUri(p)) && urls::is_web(&url);
                let picked = if gb(|p| t.HasSelection(p)) { gs(|p| t.SelectionText(p)) } else { String::new() };
                if !link && picked.trim().is_empty() {
                    return Ok(());
                }
                let env: ICoreWebView2Environment9 = s.env.borrow().as_ref().ok_or_else(windows::core::Error::empty)?.cast()?;
                let items = a.MenuItems()?;
                let find = |name: &str| {
                    let mut n = 0;
                    let _ = items.Count(&mut n);
                    (0..n).find(|i| items.GetValueAtIndex(*i).is_ok_and(|x| gs(|p| x.Name(p)) == name)).map(|i| i + 1)
                };
                let add = |at: Option<u32>, label: &str, ev: Box<dyn Fn() -> Ev>| -> windows::core::Result<()> {
                    let it = env.CreateContextMenuItem(&hs(&tr(label)), None::<&windows::Win32::System::Com::IStream>, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND)?;
                    let s = s.clone();
                    let mut tk = 0;
                    it.add_CustomItemSelected(
                        &webview2_com::CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
                            s.push(ev());
                            Ok(())
                        })),
                        &mut tk,
                    )?;
                    items.InsertValueAtIndex(at.unwrap_or(0), &it)
                };
                let (u0, u1, u2) = (url.clone(), url.clone(), url);
                if !picked.trim().is_empty() {
                    let page = gs(|p| t.PageUri(p));
                    let words = picked.clone();
                    if !s.private.get() {
                        add(find("copy"), "Lưu vào ghi chú", Box::new(move || Ev::NoteAdd(id, picked.clone(), page.clone())))?;
                    }
                    add(find("copy"), "Dịch", Box::new(move || Ev::Translate(words.clone())))?;
                    #[cfg(feature = "selftest")]
                    {
                        let mut n = 0;
                        let _ = items.Count(&mut n);
                        let l: Vec<_> = (0..n).filter_map(|i| items.GetValueAtIndex(i).ok()).map(|x| gs(|p| x.Label(p))).collect();
                        selftest::log(&format!("  menu hiện ra: {l:?}"));
                        // bài thử chỉ cần danh sách, không để menu thật bật lên chắn cửa sổ
                        return a.SetHandled(true);
                    }
                }
                if !link {
                    return Ok(());
                }
                add(find("copyLinkLocation"), "Chép link sạch", Box::new(move || Ev::LinkCopy(u1.clone())))?;
                add(find("openLinkInNewWindow"), "Mở link ở nửa bên cạnh", Box::new(move || Ev::LinkBeside(id, u2.clone())))?;
                add(find("openLinkInNewWindow").or(Some(0)), "Xem nhanh (Alt + bấm)", Box::new(move || Ev::Peek(id, u0.clone())))
            })),
            &mut tk,
        )
    }
}
