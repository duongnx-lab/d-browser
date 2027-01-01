//! Dịch trang, chụp trang, video nổi, và quản lý tab: ghim, tắt tiếng, ngủ, menu chuột phải.
use super::app::{App, Dl, Kind, Show, St};
use super::*;
use crate::core::stitch::Stitch;
use crate::core::{shield, translate, urls};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use std::path::PathBuf;
use windows::core::{Interface, HSTRING};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Kết quả chụp trang. `bool`: trang quá dài nên bị cắt.
pub enum Shot {
    Png(Vec<u8>, bool),
    Pdf(PathBuf),
    Failed,
}

/// Lệnh trong menu chuột phải của tab.
#[derive(Clone, Copy, PartialEq)]
#[repr(usize)]
pub enum TabCmd {
    Reload = 1,
    Duplicate,
    Pin,
    Mute,
    Sleep,
    Close,
    CloseOthers,
    CloseRight,
    Reopen,
}

/// Nút nhỏ hiện khi rê chuột lên video. Bấm vào chỉ mở được bảng Tải video hoặc bật video nổi,
/// nên dù trang có giả lập thì cũng không gây hại.
pub const VIDEO_JS: &str = r##"(()=>{if(!/^https?:$/.test(location.protocol))return;let box,cur,hide;
const make=()=>{const host=document.createElement("div");host.style.cssText="all:initial;position:fixed;z-index:2147483647;display:none";const r=host.attachShadow({mode:"closed"});
const st=new CSSStyleSheet();st.replaceSync("button{all:initial;font:600 12px 'Segoe UI',sans-serif;color:#fff;background:#0a6b5ce6;padding:6px 11px;border-radius:14px;margin-right:5px;cursor:pointer;box-shadow:0 1px 5px #0007}button:hover{background:#0c8a76}");r.adoptedStyleSheets=[st];
const b=(t,f)=>{const e=document.createElement("button");e.textContent=t;e.addEventListener("click",ev=>{ev.preventDefault();ev.stopPropagation();if(ev.isTrusted)f()},true);r.append(e)};
b("%TAI%",()=>{location.href="dbrowser:video"});b("%NOI%",()=>{try{document.pictureInPictureElement?document.exitPictureInPicture():(cur.disablePictureInPicture=false,cur.requestPictureInPicture())}catch(e){}});
host.addEventListener("pointerenter",()=>clearTimeout(hide));host.addEventListener("pointerleave",()=>{hide=setTimeout(()=>host.style.display="none",700)});return host};
let last=0;addEventListener("pointermove",e=>{const t=performance.now();if(t-last<120)return;last=t;
let v;for(const x of document.elementsFromPoint(e.clientX,e.clientY))if(x.tagName==="VIDEO"){v=x;break}
if(!v)return;const q=v.getBoundingClientRect();if(q.width<300||q.height<160)return;cur=v;box||=make();
const p=document.fullscreenElement||document.documentElement;if(box.parentNode!==p&&p.tagName!=="VIDEO")p.append(box);
box.style.display="block";box.style.left=Math.max(8,q.left+10)+"px";box.style.top=Math.max(8,q.top+10)+"px";clearTimeout(hide);hide=setTimeout(()=>box.style.display="none",2200)},{passive:true,capture:true})})()"##;

/// Trang có nội dung đang gõ dở thì không được cho ngủ.
const EDITED_JS: &str = r#"(()=>{for(const e of document.querySelectorAll("input,textarea"))if(!/^(hidden|checkbox|radio|submit|button|reset|image|range|color)$/.test(e.type)&&e.value!==e.defaultValue)return true;
for(const e of document.querySelectorAll('[contenteditable=""],[contenteditable=true]'))if(e.textContent.trim())return true;return !!document.pictureInPictureElement})()"#;

/// Cuộn hết trang để ảnh tải chậm kịp hiện, rồi trả về [vị trí cũ, chiều cao trang, chiều cao khung nhìn].
const PREPARE_JS: &str = r#"(async()=>{const y=scrollY,d=document.documentElement,H=()=>Math.max(d.scrollHeight,document.body?.scrollHeight||0),end=performance.now()+9000;for(let p=0;p<H()&&performance.now()<end;p+=innerHeight*.9){scrollTo({top:p,behavior:"instant"});await new Promise(r=>setTimeout(r,110))}scrollTo({top:0,behavior:"instant"});await new Promise(r=>setTimeout(r,350));return[y,H(),innerHeight]})()"#;

/// Chuẩn bị chụp ghép: giấu thanh cuộn, cho phần tử "dính" về đúng chỗ của nó trong trang.
const STITCH_JS: &str = r#"(()=>{const C=window.__dbcap={u:[]};C.set=(e,k,v)=>{const o=e.style.getPropertyValue(k),p=e.style.getPropertyPriority(k);C.u.push(()=>o?e.style.setProperty(k,o,p):e.style.removeProperty(k));e.style.setProperty(k,v,"important")};
const d=document.documentElement;C.set(d,"scrollbar-width","none");C.set(d,"scroll-behavior","auto");for(const e of document.querySelectorAll("body *"))if(getComputedStyle(e).position==="sticky")C.set(e,"position","static");
return[Math.max(d.scrollHeight,document.body?.scrollHeight||0),innerHeight]})()"#;

/// Cuộn tới Y. Từ màn thứ hai thì giấu các thanh nổi để không bị lặp lại trong ảnh.
fn step_js(y: f64) -> String {
    format!(
        r#"(async()=>{{const C=window.__dbcap;scrollTo({{top:{y},behavior:"instant"}});if({y}>0)for(const e of document.querySelectorAll("body *"))if(e.style.visibility!=="hidden"&&getComputedStyle(e).position==="fixed")C.set(e,"visibility","hidden");
await Promise.race([new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r))),new Promise(r=>setTimeout(r,400))]);await new Promise(r=>setTimeout(r,90));return scrollY}})()"#
    )
}

/// Chụp đúng phần đang hiện, dạng PNG. Rỗng nếu không chụp được.
fn preview(wv: &ICoreWebView2, done: impl FnOnce(Vec<u8>) + 'static) {
    unsafe {
        let Some(st) = windows::Win32::UI::Shell::SHCreateMemStream(None) else { return done(vec![]) };
        let s = st.clone();
        let done = Cell::new(Some(done));
        let h = webview2_com::CapturePreviewCompletedHandler::create(Box::new(move |hr| {
            let _ = s.Seek(0, windows::Win32::System::Com::STREAM_SEEK_SET, None);
            if let Some(f) = done.take() {
                f(if hr.is_ok() { view::read_stream(&s, 200 << 20) } else { vec![] });
            }
            Ok(())
        }));
        let _ = wv.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &st, &h);
    }
}

/// Chụp từng màn rồi ghép: chụp vượt khung nhìn của WebView2 trả về ảnh lặp nên không dùng được.
fn stitch(wv: ICoreWebView2, mut st: Stitch, y: f64, back: f64, send: impl FnOnce(Shot) + 'static) {
    let w = wv.clone();
    view::eval_async(&wv, &step_js(y), move |r| {
        let Some(real) = r.as_f64() else { return send(Shot::Failed) };
        preview(&w.clone(), move |b| match st.add(real, &b) {
            Some(Some(n)) if n > real => stitch(w, st, n, back, send),
            r => {
                view::eval(&w, &format!("(()=>{{const C=window.__dbcap;if(C)for(const f of C.u.reverse())f();delete window.__dbcap;scrollTo({{top:{back},behavior:'instant'}})}})()"), |_| {});
                let cut = st.cut;
                send(match r.and_then(|_| st.finish()) {
                    Some(b) => Shot::Png(b, cut),
                    None => Shot::Failed,
                });
            }
        });
    });
}

pub fn video_js() -> String {
    use crate::core::lang::tr;
    VIDEO_JS.replace("%TAI%", &tr("Tải video")).replace("%NOI%", &tr("Video nổi"))
}

impl App {
    // ------------------------------------------------------------------ dịch

    pub(super) fn translate(&mut self, lang: &str) {
        let Some(url) = self.cur().map(|t| t.url.clone()) else { return };
        if lang.is_empty() {
            if let Some(o) = translate::original(&url) {
                self.go(self.active, o);
            }
            return;
        }
        match translate::translated(&url, lang) {
            Some(u) => {
                self.cfg.lang = lang.into();
                self.save();
                self.go(self.active, u);
            }
            None => self.toast("Trang này không dịch được (trang nội bộ hoặc trang trống)"),
        }
    }

    // ------------------------------------------------------------------ chụp trang

    pub(super) fn capture(&mut self, kind: &str) {
        let Some((wv, url, title)) = self.cur().filter(|t| t.show == Show::Web).and_then(|t| Some((t.wv.clone()?, t.url.clone(), t.title.clone()))) else {
            return self.toast("Hãy mở một trang web trước");
        };
        if unsafe { IsIconic(self.sh.hwnd.get()) }.as_bool() {
            return;
        }
        if self.capturing.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return self.toast("Đang chụp dở, chờ một chút");
        }
        self.capturing = Some(Instant::now());
        let base = if title.is_empty() { urls::host(&url) } else { title };
        let stem: String = urls::safe_name(&base.replace(['/', '\\'], "-")).chars().take(80).collect();
        let ext = if kind == "pdf" { "pdf" } else { "png" };
        let path = app::unique(&self.dl_dir(), &format!("{} {}.{ext}", stem.trim(), window::stamp()));
        let sh = self.sh.clone();
        let send = move |shot: Shot| sh.push(Ev::Captured(path, shot));
        self.toast(if kind == "view" { "Đang chụp…" } else { "Đang chụp cả trang, giữ nguyên cửa sổ nhé…" });
        match kind {
            "view" => preview(&wv, move |b| send(if b.is_empty() { Shot::Failed } else { Shot::Png(b, false) })),
            "pdf" => {
                let tmp = std::env::temp_dir().join(format!("db-{}-{}.pdf", std::process::id(), shield::now()));
                view::eval_async(&wv.clone(), PREPARE_JS, move |r| {
                    let (back, w) = (r[0].as_f64().unwrap_or(0.0), wv.clone());
                    let slot = Cell::new(Some((send, tmp.clone())));
                    let done = webview2_com::PrintToPdfCompletedHandler::create(Box::new(move |hr, ok| {
                        view::eval(&w, &format!("scrollTo({{top:{back},behavior:'instant'}})"), |_| {});
                        if let Some((send, tmp)) = slot.take() {
                            send(if hr.is_ok() && ok { Shot::Pdf(tmp) } else { Shot::Failed });
                        }
                        Ok(())
                    }));
                    if let Ok(w7) = wv.cast::<ICoreWebView2_7>() {
                        unsafe {
                            let _ = w7.PrintToPdf(&hs(&tmp.to_string_lossy()), None::<&ICoreWebView2PrintSettings>, &done);
                        }
                    }
                });
            }
            _ => {
                let w = wv.clone();
                view::eval_async(&wv, PREPARE_JS, move |r| {
                    let back = r[0].as_f64().unwrap_or(0.0);
                    view::eval(&w.clone(), STITCH_JS, move |m| match (m[0].as_f64(), m[1].as_f64()) {
                        (Some(h), Some(v)) => stitch(w, Stitch::new(h, v), 0.0, back, send),
                        _ => send(Shot::Failed),
                    });
                });
            }
        }
    }

    pub(super) fn on_captured(&mut self, path: PathBuf, shot: Shot) {
        self.capturing = None;
        let (ok, cut) = match shot {
            Shot::Png(b, cut) => (std::fs::write(&path, b).is_ok(), cut),
            Shot::Pdf(tmp) => {
                let ok = std::fs::copy(&tmp, &path).is_ok();
                let _ = std::fs::remove_file(&tmp);
                (ok, false)
            }
            Shot::Failed => (false, false),
        };
        if !ok {
            return self.toast("Không chụp được trang này");
        }
        let id = self.next;
        self.next += 1;
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let url = self.cur().map(|t| t.url.clone()).unwrap_or_default();
        self.add_dl(id, Kind::Aria { loaded: false }, &path, url, String::new(), size);
        if let Some(d) = self.dls.last_mut() {
            d.st = St::Done;
            d.done = size;
        }
        self.ext_close();
        self.panel = "downloads".into();
        self.layout();
        self.push_dls();
        self.sh.dirty.set(true);
        self.toast(if cut { "Trang quá dài nên ảnh chỉ lấy phần đầu. Chọn PDF để lưu đủ." } else { "Đã lưu vào thư mục tải về" });
    }

    // ------------------------------------------------------------------ video nổi

    pub(super) fn pip(&mut self) {
        let Some(wv) = self.cur().and_then(|t| t.wv.clone()) else { return self.toast("Trang này không có video") };
        let s = self.sh.clone();
        // ExecuteScript được tính là thao tác của người dùng, đúng điều trình duyệt đòi hỏi khi bật video nổi
        let js = r#"(()=>{if(document.pictureInPictureElement){document.exitPictureInPicture();return 1}const f=d=>{let v=[...d.querySelectorAll("video")];for(const i of d.querySelectorAll("iframe"))try{v=v.concat(f(i.contentDocument))}catch(e){}return v};
const a=f(document).map(v=>[v,v.offsetWidth*v.offsetHeight*(v.paused?1:4)]).sort((x,y)=>y[1]-x[1]);if(!a.length)return 0;const v=a[0][0];v.disablePictureInPicture=false;v.requestPictureInPicture().catch(()=>{});return 1})()"#;
        unsafe {
            let _ = wv.ExecuteScript(
                &hs(js),
                &webview2_com::ExecuteScriptCompletedHandler::create(Box::new(move |_, r| {
                    if r != "1" {
                        s.push(Ev::Toast("Không tìm thấy video trên trang này. Nếu video nằm trong khung nhúng, hãy rê chuột lên video rồi bấm \"Video nổi\"."));
                    }
                    Ok(())
                })),
            );
        }
    }

    /// Người dùng bấm "Tải video" ngay trên video.
    pub(super) fn video_button(&mut self) {
        self.ext_close();
        self.panel = "video".into();
        self.layout();
        self.sh.dirty.set(true);
        if crate::core::video::locate().is_some() && self.video["busy"].is_null() {
            self.video_start(CookieUse::VideoInfo(String::new()), false);
        }
    }

    // ------------------------------------------------------------------ tab

    pub(super) fn set_pinned(&mut self, id: u32, on: bool) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        let mut t = self.tabs.remove(i);
        t.pinned = on;
        t.group = 0;
        // tab ghim luôn nằm đầu hàng
        let at = self.tabs.iter().filter(|t| t.pinned).count();
        self.tabs.insert(at, t);
        self.pair_follow(id);
        self.sh.dirty.set(true);
    }

    pub(super) fn move_tab(&mut self, id: u32, to: usize) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        let t = self.tabs.remove(i);
        let pins = self.tabs.iter().filter(|t| t.pinned).count();
        let to = if t.pinned { to.min(pins) } else { to.clamp(pins, self.tabs.len()) };
        self.tabs.insert(to, t);
        self.settle_tab(id);
        self.pair_follow(id);
        self.sh.dirty.set(true);
    }

    pub(super) fn set_muted(&mut self, id: u32, on: bool) {
        if let Some(t) = self.tab(id) {
            t.muted = on;
            if let Some(w) = t.wv.as_ref().and_then(|w| w.cast::<ICoreWebView2_8>().ok()) {
                unsafe {
                    let _ = w.SetIsMuted(on);
                }
            }
        }
        self.sh.dirty.set(true);
    }

    /// Đóng WebView của tab để trả lại RAM, giữ địa chỉ và tiêu đề. Bấm vào tab thì trang nạp lại.
    pub(super) fn sleep_tab(&mut self, id: u32) {
        if self.visible(id) || self.dls.iter().any(|d: &Dl| matches!(d.kind, Kind::Native(_)) && d.st == St::Active) {
            return;
        }
        let sh = self.sh.clone();
        let Some(t) = self.tab(id) else { return };
        if t.show != Show::Web || !urls::is_web(&t.url) || t.creating {
            return;
        }
        if let Some(c) = t.ctl.take() {
            t.wv = None;
            t.loading = false;
            t.audio = false;
            t.collect_at.clear();
            sh.pages.borrow_mut().remove(&id);
            unsafe {
                let _ = c.Close();
            }
        }
        sh.dirty.set(true);
    }

    /// Gọi định kỳ: tab ẩn đủ lâu, không phát tiếng, không gõ dở thì cho ngủ.
    pub(super) fn auto_sleep(&mut self) {
        if self.cfg.sleep == 0 {
            return;
        }
        let limit = Duration::from_secs(self.cfg.sleep as u64 * 60);
        let seen: Vec<u32> = self.tabs.iter().map(|t| t.id).filter(|t| self.visible(*t)).collect();
        for t in self.tabs.iter_mut().chain(self.spaces.tabs_mut()) {
            if seen.contains(&t.id) || t.wv.is_none() || t.audio || t.loading || t.from_popup || t.hidden.elapsed() < limit {
                continue;
            }
            // hỏi lại sau 5 phút nếu trang chưa ngủ được
            t.hidden = Instant::now() - limit + Duration::from_secs(300).min(limit);
            let (s, id) = (self.sh.clone(), t.id);
            if let Some(wv) = &t.wv {
                view::eval(wv, EDITED_JS, move |r| {
                    if r == json!(false) {
                        s.push(Ev::Sleep(id));
                    }
                });
            }
        }
    }

    /// `kind`: 0 là menu của tab, 1 là menu của nút chia đôi.
    pub(super) fn popup_menu(&self, id: u32, kind: isize) {
        unsafe {
            let _ = PostMessageW(Some(self.sh.hwnd.get()), WM_TABMENU, WPARAM(id as usize), LPARAM(kind));
        }
    }

    /// Các mục menu chuột phải; None là vạch ngăn. (nhãn, lệnh, dùng được)
    pub fn tab_menu(&self, id: u32, kind: isize) -> Vec<Option<(HSTRING, usize, bool)>> {
        if kind == 2 {
            return self.space_menu();
        }
        if kind == 1 {
            return self.split_items(id).into_iter().skip(1).collect();
        }
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return vec![] };
        let t = &self.tabs[i];
        let m = |s: &str, c: TabCmd, on: bool| Some((hs(&crate::core::lang::tr(s)), c as usize, on));
        let n = self.tabs.len();
        vec![
            m("Tải lại", TabCmd::Reload, !t.url.is_empty()),
            m("Nhân đôi tab", TabCmd::Duplicate, !t.url.is_empty()),
            m(if t.pinned { "Bỏ ghim" } else { "Ghim tab" }, TabCmd::Pin, true),
            m(if t.muted { "Bật tiếng" } else { "Tắt tiếng" }, TabCmd::Mute, true),
            m("Cho tab ngủ (giảm RAM)", TabCmd::Sleep, !self.visible(id) && t.wv.is_some()),
            None,
            m("Đóng tab", TabCmd::Close, true),
            m("Đóng các tab khác", TabCmd::CloseOthers, n > 1),
            m("Đóng các tab bên phải", TabCmd::CloseRight, i + 1 < n),
            None,
            m("Mở lại tab vừa đóng", TabCmd::Reopen, !self.closed.is_empty()),
        ]
        .into_iter()
        .chain(self.split_items(id))
        .chain(self.group_menu(id))
        .chain(self.space_items())
        .collect()
    }

    pub(super) fn tab_cmd(&mut self, id: u32, cmd: usize) {
        if self.space_cmd(id, cmd) || self.split_cmd(id, cmd) || self.group_cmd(id, cmd) {
            return;
        }
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        let (pinned, muted, url) = (self.tabs[i].pinned, self.tabs[i].muted, self.tabs[i].url.clone());
        let is = |c: TabCmd| cmd == c as usize;
        if is(TabCmd::Reload) {
            self.select(id);
            self.reload();
        } else if is(TabCmd::Duplicate) {
            let n = self.new_tab(Some(id), false);
            self.go(n, url);
        } else if is(TabCmd::Pin) {
            self.set_pinned(id, !pinned);
        } else if is(TabCmd::Mute) {
            self.set_muted(id, !muted);
        } else if is(TabCmd::Sleep) {
            self.sleep_tab(id);
        } else if is(TabCmd::Close) {
            self.close_tab(id);
        } else if is(TabCmd::CloseOthers) || is(TabCmd::CloseRight) {
            // tab ghim không bị đóng hàng loạt
            let ids: Vec<u32> = self.tabs.iter().enumerate().filter(|(j, t)| t.id != id && !t.pinned && (is(TabCmd::CloseOthers) || *j > i)).map(|(_, t)| t.id).collect();
            self.select(id);
            for x in ids {
                self.close_tab(x);
            }
        } else if is(TabCmd::Reopen) {
            if let Some(u) = self.closed.pop() {
                self.open(&u, false);
            }
        }
    }

    pub(super) fn on_tool_msg(&mut self, v: &Value) -> bool {
        let id = v["id"].as_u64().unwrap_or(0) as u32;
        match v["t"].as_str().unwrap_or("") {
            "translate" => self.translate(v["lang"].as_str().unwrap_or("")),
            "capture" => self.capture(v["kind"].as_str().unwrap_or("")),
            "pip" => self.pip(),
            "move" => self.move_tab(id, v["to"].as_u64().unwrap_or(0) as usize),
            "mute" => {
                let m = self.tab(id).map(|t| t.muted).unwrap_or(false);
                self.set_muted(id, !m);
            }
            // menu của Windows có vòng lặp riêng nên phải mở ngoài App::handle
            "tabmenu" => self.popup_menu(id, 0),
            _ => return false,
        }
        true
    }
}
