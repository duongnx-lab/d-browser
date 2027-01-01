//! Torrent, tự cập nhật thành phần, tiện ích Chrome và xoá dữ liệu.
use super::app::{App, Dl, Kind, St};
use super::*;
use crate::core::{aria, config, ext, shield, tools, update, urls};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use webview2_com::*;
use windows::core::{w, Interface};

/// Nơi giữ bản sao các file .torrent đang tải.
pub fn torrent_dir() -> PathBuf {
    let d = config::data_dir().join("torrents");
    let _ = std::fs::create_dir_all(&d);
    d
}

impl App {
    // ------------------------------------------------------------------ torrent

    pub(super) fn add_magnet(&mut self, m: &str) {
        if urls::is_magnet(m) {
            self.add_torrent(aria::Source::Magnet(m.into()), m.into(), urls::magnet_name(m));
        }
    }

    pub(super) fn on_torrent_file(&mut self, bytes: Vec<u8>) {
        if bytes.first() != Some(&b'd') || !bytes.windows(6).any(|w| w == b"4:info") {
            return self.toast("File này không phải torrent hợp lệ");
        }
        // Giữ một bản sao để lần mở sau tải tiếp được; cửa sổ ẩn danh thì không lưu
        let mut saved = String::new();
        if !self.sh.private.get() {
            let hash = tools::sha256(&mut bytes.as_slice()).unwrap_or_default();
            let p = torrent_dir().join(format!("{hash}.torrent"));
            if config::write_atomic(&p, &bytes).is_ok() {
                saved = p.to_string_lossy().into();
            }
        }
        self.add_torrent(aria::Source::File(bytes), saved, "Torrent".into());
    }

    fn add_torrent(&mut self, source: aria::Source, src: String, name: String) {
        if tools::find("aria2").is_none() {
            return self.toast("Cần cài aria2 trước, trong phần Cài đặt");
        }
        if crate::core::net::behind_proxy() {
            // các kết nối BitTorrent không đi qua proxy được, tải sẽ lộ IP thật
            return self.toast("Đang dùng proxy nên không tải torrent, vì torrent sẽ lộ địa chỉ IP thật");
        }
        let same = |d: &Dl| matches!(&d.kind, Kind::Torrent { src: x, .. } if !x.is_empty() && *x == src) && !matches!(d.st, St::Done | St::Error);
        let dup = self.dls.iter().any(same);
        self.ext_close();
        self.panel = "downloads".into();
        if dup {
            self.toast("Torrent này đã có trong danh sách tải");
        } else {
            let id = self.next;
            self.next += 1;
            let dir = self.dl_dir();
            self.add_dl(id, Kind::Torrent { loaded: true, src, select: None }, &dir.join(&name), String::new(), String::new(), 0);
            if let Some(d) = self.dls.last_mut() {
                d.dir = dir.to_string_lossy().into();
                d.st = St::Meta;
            }
            self.send_torrent(id, source, dir.to_string_lossy().into(), None);
        }
        self.layout();
        self.push_dls();
        self.sh.dirty.set(true);
    }

    fn send_torrent(&self, key: u32, source: aria::Source, dir: String, select: Option<Vec<u32>>) {
        let mut trackers = update::state().trackers;
        if trackers.is_empty() {
            trackers = ["udp://tracker.opentrackr.org:1337/announce", "udp://open.stealth.si:80/announce", "udp://tracker.torrent.eu.org:451/announce"].map(String::from).to_vec();
        }
        self.aria_send(aria::Cmd::AddTorrent(Box::new(aria::Torrent { key, source, dir, select, seed: self.cfg.seed, trackers })));
    }

    /// Tải tiếp hoặc thử lại một torrent.
    pub(super) fn torrent_resume(&mut self, id: u32, op: &str) {
        let Some(d) = self.dls.iter_mut().find(|d| d.id == id) else { return };
        let Kind::Torrent { loaded, src, select } = &mut d.kind else { return };
        if *loaded && op == "resume" && d.st == St::Paused {
            d.st = St::Active;
            return self.aria_send(aria::Cmd::Resume(id));
        }
        let source = if urls::is_magnet(src) { Some(aria::Source::Magnet(src.clone())) } else { std::fs::read(&*src).ok().map(aria::Source::File) };
        let Some(source) = source else {
            d.st = St::Error;
            d.error = "Không còn file .torrent gốc, hãy mở lại từ trang web".into();
            return;
        };
        *loaded = true;
        let (dir, select) = (d.dir.clone(), select.clone());
        d.st = St::Meta;
        d.error.clear();
        self.send_torrent(id, source, dir, select);
    }

    pub(super) fn torrent_pick(&mut self, id: u32, files: Vec<u32>) {
        let Some(d) = self.dls.iter_mut().find(|d| d.id == id && d.st == St::Pick) else { return };
        if let (Kind::Torrent { select, .. }, false) = (&mut d.kind, files.is_empty()) {
            *select = Some(files.clone());
            d.st = St::Active;
            self.aria_send(aria::Cmd::Select(id, files));
            self.push_dls();
        }
    }

    // ------------------------------------------------------------------ cập nhật

    pub(super) fn browser_version(&self) -> String {
        let v = self.sh.env.borrow().as_ref().map(|e| gs(|p| unsafe { e.BrowserVersionString(p) })).unwrap_or_default();
        v.split_whitespace().next().unwrap_or("150.0.0.0").to_string()
    }

    /// Chạy mỗi lần mở trình duyệt (`manual` = false) hoặc khi người dùng bấm nút kiểm tra.
    pub(super) fn check_updates(&mut self, manual: bool) {
        if self.sh.private.get() {
            return;
        }
        self.manual = manual;
        update::run(self.browser_version(), self.bus.clone(), manual);
        if manual {
            shield::start(config::data_dir().join("shield"), self.bus.clone(), true);
            crate::core::scam::refresh(config::data_dir().join("scam.bin"), self.bus.clone());
        }
    }

    pub(super) fn on_update(&mut self, running: bool, updated: Vec<String>, failed: Vec<String>) {
        self.updating = running;
        self.sh.dirty.set(true);
        if running {
            return;
        }
        let manual = std::mem::take(&mut self.manual);
        if !updated.is_empty() {
            self.toast(&format!("Đã tự cập nhật {}", updated.join(", ")));
        } else if manual && failed.is_empty() {
            self.toast("Mọi thành phần đều là bản mới nhất");
        } else if manual {
            self.toast(&format!("Chưa kiểm tra được: {}", failed.join(", ")));
        }
    }

    // ------------------------------------------------------------------ tiện ích

    /// WebView phụ trong hồ sơ chính. Cửa sổ ẩn danh không có, vì tiện ích không chạy ở đó.
    pub(super) fn start_svc(&mut self) {
        if self.sh.private.get() || self.svc.is_some() {
            return;
        }
        let Some(env) = self.sh.env.borrow().clone() else { return };
        self.svc_host = window::child(self.sh.hwnd.get());
        let s = self.sh.clone();
        let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |_, c| {
            s.push(Ev::SvcView(c));
            Ok(())
        }));
        let _ = view::controller(&env, self.svc_host, false, None, &done);
    }

    pub(super) fn setup_svc(&mut self, c: Option<ICoreWebView2Controller>) {
        let Some(c) = c else { return };
        let Ok(wv) = (unsafe { c.CoreWebView2() }) else { return };
        if view::wire_svc(&self.sh, &c, &wv).is_err() {
            return;
        }
        self.svc = Some((c, wv));
        self.layout();
        self.exts = ext::load();
        self.sh.ext_ids.borrow_mut().extend(self.exts.iter().map(|x| x.id.clone()));
        let used = self.exts.clone();
        std::thread::spawn(move || ext::clean(&ext::root(), &used));
        let s = self.sh.clone();
        let Some(p) = self.profile7() else { return };
        unsafe {
            let _ = p.GetBrowserExtensions(&ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_, l| {
                let mut v = vec![];
                if let Some(l) = l {
                    let mut n = 0;
                    l.Count(&mut n)?;
                    v.extend((0..n).filter_map(|i| l.GetValueAtIndex(i).ok()));
                }
                s.push(Ev::ExtList(v));
                Ok(())
            })));
        }
    }

    fn profile7(&self) -> Option<ICoreWebView2Profile7> {
        let (_, wv) = self.svc.as_ref()?;
        unsafe { wv.cast::<ICoreWebView2_13>().ok()?.Profile().ok()?.cast().ok() }
    }

    pub(super) fn on_ext_list(&mut self, list: Vec<ICoreWebView2BrowserExtension>) {
        for o in list {
            self.ext_objs.insert(gs(|p| unsafe { o.Id(p) }), o);
        }
        // Có trong sổ nhưng hồ sơ không còn (ví dụ file bị đổi): nạp lại
        for x in self.exts.clone() {
            if !self.ext_objs.contains_key(&x.id) && Path::new(&x.dir).join("manifest.json").exists() {
                self.ext_add(x);
            }
        }
        self.sh.dirty.set(true);
    }

    pub(super) fn ext_get(&mut self, link: &str) {
        self.sh.dirty.set(true);
        let Some(id) = ext::parse_id(link) else {
            self.ext_msg = json!({"error": "Hãy dán link trang tiện ích trên Chrome Web Store, hoặc mã 32 chữ cái của nó."});
            return;
        };
        if self.svc.is_none() {
            return self.toast("Cửa sổ này không cài được tiện ích");
        }
        self.ext_close();
        self.ext_msg = json!({"busy": true});
        self.ext_ask = None;
        self.panel = "ext".into();
        ext::get(id, self.browser_version(), self.bus.clone());
        self.layout();
    }

    pub(super) fn on_ext_ready(&mut self, r: std::result::Result<Box<ext::Ext>, String>) {
        match r {
            Ok(x) => {
                self.ext_ask = Some(x);
                self.ext_msg = Value::Null;
            }
            Err(e) => self.ext_msg = json!({"error": e}),
        }
        self.sh.dirty.set(true);
    }

    pub(super) fn on_ext_update(&mut self, mut n: ext::Ext) {
        let Some(cur) = self.exts.iter().find(|x| x.id == n.id) else { return };
        n.enabled = cur.enabled;
        if n.perms.is_subset(&cur.perms) {
            self.ext_add(n);
        } else {
            // đòi thêm quyền: giữ bản cũ, chờ người dùng đồng ý
            self.ext_updates.retain(|x| x.id != n.id);
            self.ext_updates.push(n);
        }
        self.sh.dirty.set(true);
    }

    /// Kích hoạt tiện ích. Chỉ gọi sau khi người dùng đã đồng ý quyền.
    pub(super) fn ext_add(&mut self, x: ext::Ext) {
        let Some(p) = self.profile7() else { return };
        if !x.id.is_empty() {
            self.sh.ext_ids.borrow_mut().insert(x.id.clone());
        }
        let (s, dir) = (self.sh.clone(), hs(&x.dir));
        let slot = Cell::new(Some(Box::new(x)));
        let r = unsafe {
            p.AddBrowserExtension(
                &dir,
                &ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |hr, obj| {
                    if let Some(ext) = slot.take() {
                        let error = match &hr {
                            Err(e) => format!("WebView2 từ chối nạp tiện ích ({})", e.message()),
                            Ok(()) => String::new(),
                        };
                        s.push(Ev::ExtAdded { ext, obj: obj.filter(|_| hr.is_ok()), error });
                    }
                    Ok(())
                })),
            )
        };
        if let Err(e) = r {
            self.ext_msg = json!({"error": format!("Không nạp được tiện ích: {}", e.message())});
        }
    }

    pub(super) fn on_ext_added(&mut self, mut x: ext::Ext, obj: Option<ICoreWebView2BrowserExtension>, error: String) {
        self.sh.dirty.set(true);
        let Some(o) = obj else {
            self.ext_msg = json!({"error": if error.is_empty() { "WebView2 không nạp được tiện ích này".to_string() } else { error }});
            return;
        };
        x.id = gs(|p| unsafe { o.Id(p) });
        self.sh.ext_ids.borrow_mut().insert(x.id.clone());
        if !x.enabled {
            unsafe {
                let _ = o.Enable(false, &BrowserExtensionEnableCompletedHandler::create(Box::new(|_| Ok(()))));
            }
        }
        self.ext_objs.insert(x.id.clone(), o);
        let old = self.exts.iter().find(|y| y.id == x.id).map(|y| y.version.clone());
        let msg = match &old {
            Some(v) if *v == x.version => String::new(),
            Some(_) => format!("Đã cập nhật tiện ích {} {}", x.name, x.version),
            None => format!("Đã cài tiện ích {}", x.name),
        };
        self.exts = ext::edit(|v| match v.iter_mut().find(|y| y.id == x.id) {
            Some(y) => *y = x,
            None => v.push(x),
        });
        self.ext_msg = Value::Null;
        if !msg.is_empty() {
            self.toast(&msg);
        }
    }

    pub(super) fn ext_enable(&mut self, id: &str, on: bool) {
        if let Some(o) = self.ext_objs.get(id) {
            unsafe {
                let _ = o.Enable(on, &BrowserExtensionEnableCompletedHandler::create(Box::new(|_| Ok(()))));
            }
            self.exts = ext::edit(|v| v.iter_mut().filter(|x| x.id == id).for_each(|x| x.enabled = on));
            self.sh.dirty.set(true);
        }
    }

    // ---- chế độ dành cho nhà phát triển

    /// Nạp lại tiện ích từ thư mục của nó. Nếu bản đang có trong thư mục xin thêm quyền thì hỏi lại như lúc cài.
    pub(super) fn ext_reload(&mut self, id: &str) {
        let Some(x) = self.exts.iter().find(|x| x.id == id && self.cfg.dev).cloned() else { return };
        self.ext_close();
        match ext::read(Path::new(&x.dir)) {
            Ok(n) => {
                let n = ext::Ext { id: x.id.clone(), store: x.store, enabled: x.enabled, dir: x.dir.clone(), ..n };
                if n.perms.is_subset(&x.perms) {
                    self.toast(&format!("Đã tải lại tiện ích {}", n.name));
                    self.ext_add(n);
                } else {
                    self.ext_ask = Some(Box::new(n));
                }
                self.ext_msg = Value::Null;
            }
            Err(e) => self.ext_msg = json!({"error": e}),
        }
        self.sh.dirty.set(true);
    }

    pub(super) fn ext_dir(&self, id: &str) {
        if let Some(x) = self.exts.iter().find(|x| x.id == id).filter(|x| !x.dir.contains('"') && Path::new(&x.dir).is_dir()) {
            app::shell("explorer.exe", Some(&format!("\"{}\"", x.dir)));
        }
    }

    /// Mở cửa sổ bật ra của tiện ích cùng công cụ kiểm tra của nó.
    pub(super) fn ext_inspect(&mut self, id: &str) {
        if !self.cfg.dev {
            return;
        }
        self.ext_show(id);
        if let Some((_, wv)) = self.svc.as_ref().filter(|_| self.ext_open.is_some()) {
            unsafe {
                let _ = wv.OpenDevToolsWindow();
            }
        }
    }

    pub(super) fn ext_remove(&mut self, id: &str) {
        if let Some(o) = self.ext_objs.remove(id) {
            // thư mục do người dùng tự chọn thì không bao giờ xoá
            let dir = self.exts.iter().find(|x| x.id == id && x.store).map(|x| ext::root().join(&x.id));
            unsafe {
                let _ = o.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(move |_| {
                    if let Some(d) = &dir {
                        let _ = std::fs::remove_dir_all(d);
                    }
                    Ok(())
                })));
            }
        }
        self.sh.ext_ids.borrow_mut().remove(id);
        self.ext_updates.retain(|x| x.id != id);
        self.exts = ext::edit(|v| v.retain(|x| x.id != id));
        self.sh.dirty.set(true);
    }

    /// Mở cửa sổ bật ra của tiện ích, ngay trong bảng bên.
    pub(super) fn ext_show(&mut self, id: &str) {
        let Some(x) = self.exts.iter().find(|x| x.id == id && x.enabled && !x.popup.is_empty()) else { return };
        let Some((c, wv)) = self.svc.clone() else { return };
        let url = format!("chrome-extension://{}/{}", x.id, x.popup);
        let page = self.cur().map(|t| t.url.clone()).unwrap_or_default();
        self.ext_open = Some(id.into());
        self.panel = "ext".into();
        self.layout();
        self.sh.dirty.set(true);
        let (slot, w2) = (self.shim.clone(), wv.clone());
        unsafe {
            let old = slot.take();
            if !old.is_empty() {
                let _ = wv.RemoveScriptToExecuteOnDocumentCreated(&hs(&old));
            }
            let _ = wv.AddScriptToExecuteOnDocumentCreated(
                &hs(&view::tab_shim(&page)),
                &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, sid| {
                    *slot.borrow_mut() = sid;
                    w2.Navigate(&hs(&url))
                })),
            );
            let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }

    pub(super) fn ext_close(&mut self) {
        if self.ext_open.take().is_some() {
            if let Some((_, wv)) = &self.svc {
                unsafe {
                    let _ = wv.Navigate(w!("about:blank"));
                }
            }
            self.layout();
            self.sh.dirty.set(true);
        }
    }

    pub(super) fn ext_options(&mut self, id: &str) {
        if let Some(x) = self.exts.iter().find(|x| x.id == id && !x.options.is_empty()) {
            let u = format!("chrome-extension://{}/{}", x.id, x.options);
            self.open(&u, false);
        }
    }

    /// Phần trạng thái gửi thêm cho giao diện.
    pub(super) fn extra_state(&self, url: &str) -> Value {
        let more = |x: &ext::Ext| self.ext_updates.iter().find(|n| n.id == x.id).map(|n| ext::warnings(&n.perms.difference(&x.perms).cloned().collect()));
        json!({
            "toolVer": tools::TOOLS.iter().map(|t| (t.name.to_string(), json!(tools::version(t.name)))).collect::<serde_json::Map<_, _>>(),
            "updating": self.updating, "updateTime": update::state().time,
            "exts": self.exts.iter().map(|x| json!({"id": x.id, "name": x.name, "version": x.version, "desc": x.description, "icon": x.icon,
                "dir": if x.store { String::new() } else { x.dir.clone() }, "popup": !x.popup.is_empty(), "options": !x.options.is_empty(), "on": x.enabled, "more": more(x)})).collect::<Vec<_>>(),
            "extAsk": self.ext_ask.as_ref().map(|x| json!({"name": x.name, "version": x.version, "desc": x.description, "icon": x.icon, "store": x.store,
                "warn": ext::warnings(&x.perms), "have": self.exts.iter().any(|y| y.id == x.id)})),
            "extMsg": self.ext_msg,
            "extOpen": self.ext_open.as_ref().and_then(|i| self.exts.iter().find(|x| x.id == *i)).map(|x| x.name.clone()),
            // đang xem trang của một tiện ích chưa cài trên Chrome Web Store
            "extPage": url.starts_with("http") && !self.sh.private.get() && ext::parse_id(url).is_some_and(|i| !self.exts.iter().any(|x| x.id == i)),
        })
    }

    // ------------------------------------------------------------------ dữ liệu đã lưu

    /// Áp dụng ngay thiết lập lưu mật khẩu / biểu mẫu cho hồ sơ.
    pub(super) fn apply_saving(&self) {
        self.sh.save_passwords.set(self.cfg.save_passwords);
        self.sh.save_forms.set(self.cfg.save_forms);
        for wv in self.all_tabs().filter_map(|t| t.wv.as_ref()).chain(self.svc.iter().map(|x| &x.1)) {
            let _ = unsafe { wv.Settings() }.and_then(|st| view::saving(&self.sh, &st));
        }
    }

    /// Xoá dấu vết duyệt web. Mật khẩu và biểu mẫu đã lưu có nút xoá riêng nên được giữ lại.
    pub(super) fn clear_data(&self, quit: bool) {
        let k = COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0
            | COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0
            | COREWEBVIEW2_BROWSING_DATA_KINDS_DOWNLOAD_HISTORY.0
            | COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY.0;
        self.clear_kinds(COREWEBVIEW2_BROWSING_DATA_KINDS(k), quit, "Đã xoá cookie, bộ đệm và lịch sử duyệt web");
    }

    pub(super) fn clear_kinds(&self, kinds: COREWEBVIEW2_BROWSING_DATA_KINDS, quit: bool, what: &'static str) {
        let s = self.sh.clone();
        // cửa sổ ẩn danh: khung giao diện dùng chung hồ sơ InPrivate với các tab
        let view = if self.sh.private.get() { &self.ui } else { &self.svc };
        let r = view.as_ref().ok_or_else(windows::core::Error::empty).and_then(|(_, wv)| unsafe {
            let p: ICoreWebView2Profile2 = wv.cast::<ICoreWebView2_13>()?.Profile()?.cast()?;
            p.ClearBrowsingData(
                kinds,
                &ClearBrowsingDataCompletedHandler::create(Box::new(move |_| {
                    s.push(Ev::Cleared { quit, what });
                    Ok(())
                })),
            )
        });
        if r.is_err() {
            if quit {
                self.sh.push(Ev::Cleared { quit, what });
            } else {
                self.toast("Chưa xoá được dữ liệu");
            }
        }
    }
}
