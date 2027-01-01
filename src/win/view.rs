//! Tạo WebView2 cho tab và gắn toàn bộ lớp bảo vệ: chặn quảng cáo, ưu tiên HTTPS,
//! chặn popup, quyền truy cập, tải file.
use super::*;
use crate::core::{shield, urls};
use base64::Engine as _;
use std::rc::Rc;
use webview2_com::*;
use windows::core::{w, Interface, Result};
use windows::Win32::System::Com::{IStream, ISequentialStream};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::SHCreateMemStream;

pub fn create(sh: &Rc<Shared>, host: HWND, id: u32, after: After) {
    let env = sh.env.borrow().clone();
    let slot = Rc::new(RefCell::new(Some(after)));
    let (s2, slot2) = (sh.clone(), slot.clone());
    let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, ctl| {
        if let Some(a) = slot2.borrow_mut().take() {
            s2.push(Ev::TabView(id, ctl.filter(|_| hr.is_ok()), a));
        }
        Ok(())
    }));
    let r = env.ok_or_else(windows::core::Error::empty).and_then(|e| controller(&e, host, sh.private.get(), None, &done));
    if r.is_err() {
        if let Some(a) = slot.borrow_mut().take() {
            sh.push(Ev::TabView(id, None, a));
        }
    }
}

pub fn controller(env: &ICoreWebView2Environment, host: HWND, private: bool, profile: Option<&str>, done: &ICoreWebView2CreateCoreWebView2ControllerCompletedHandler) -> Result<()> {
    unsafe {
        if !private && profile.is_none() {
            return env.CreateCoreWebView2Controller(host, done);
        }
        // Ẩn danh: bắt buộc phải bật được chế độ InPrivate, nếu không thì báo lỗi chứ không mở tạm bản thường.
        let e10: ICoreWebView2Environment10 = env.cast()?;
        let o = e10.CreateCoreWebView2ControllerOptions()?;
        if private {
            o.SetIsInPrivateModeEnabled(true)?;
        } else if let Some(p) = profile {
            o.SetProfileName(&hs(p))?;
        }
        e10.CreateCoreWebView2ControllerWithOptions(host, &o, done)
    }
}

pub fn keys(sh: &Rc<Shared>, ctl: &ICoreWebView2Controller, chrome: bool) -> Result<()> {
    let s = sh.clone();
    let mut tk = 0;
    unsafe {
        ctl.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let (mut kind, mut vk, mut lp) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0u32, 0i32);
                a.KeyEventKind(&mut kind)?;
                a.VirtualKey(&mut vk)?;
                a.KeyEventLParam(&mut lp)?;
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                    return Ok(());
                }
                let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
                let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
                if app::is_shortcut(vk, ctrl, shift, alt, chrome) || (s.peeking.get() && vk == VK_ESCAPE.0 as u32) {
                    a.SetHandled(true)?;
                    s.push(Ev::Key { vk, ctrl, shift, alt, repeat: lp & (1 << 30) != 0 });
                }
                Ok(())
            })),
            &mut tk,
        )
    }
}

fn blocked(sh: &Shared, id: u32) {
    if let Some(p) = sh.pages.borrow_mut().get_mut(&id) {
        p.blocked += 1;
    }
    sh.blocked_total.set(sh.blocked_total.get() + 1);
    sh.dirty.set(true);
}

/// Đăng ký script riêng của trang (ẩn khung quảng cáo, vô hiệu hoá mã quảng cáo) trước khi trang chạy.
fn page_scripts(sh: &Rc<Shared>, id: u32, wv: &ICoreWebView2, url: &str, main: bool) {
    let host = urls::host(url);
    if host.is_empty() {
        return;
    }
    let rules = {
        let sd = sh.shield.borrow();
        let Some(e) = sd.as_ref() else { return };
        shield::page_rules(e, sh.hide_cookies.get(), url)
    };
    let mut pages = sh.pages.borrow_mut();
    let p = pages.entry(id).or_default();
    if main {
        p.generic = rules.generic;
    }
    if rules.script.is_empty() || !p.hosts.insert(host.clone()) {
        return;
    }
    drop(pages);
    let s = sh.clone();
    unsafe {
        let _ = wv.AddScriptToExecuteOnDocumentCreated(
            &hs(&rules.script),
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |hr, sid| {
                if hr.is_ok() {
                    if let Some(p) = s.pages.borrow_mut().get_mut(&id) {
                        p.scripts.push((host.clone(), sid));
                    }
                }
                Ok(())
            })),
        );
    }
}

/// Gỡ script của các trang trước (trừ `keep`).
pub fn drop_scripts(sh: &Shared, id: u32, wv: &ICoreWebView2, keep: &str) {
    let old: Vec<String> = {
        let mut pages = sh.pages.borrow_mut();
        let Some(p) = pages.get_mut(&id) else { return };
        let (k, o): (Vec<_>, Vec<_>) = p.scripts.drain(..).partition(|x| x.0 == keep);
        p.hosts.retain(|h| h == keep);
        p.scripts = k;
        o.into_iter().map(|x| x.1).collect()
    };
    for s in old {
        unsafe {
            let _ = wv.RemoveScriptToExecuteOnDocumentCreated(&hs(&s));
        }
    }
}

fn respond(sh: &Shared, a: &ICoreWebView2WebResourceRequestedEventArgs, v: shield::Verdict, sub: bool) -> Result<()> {
    let env = sh.env.borrow();
    let Some(env) = env.as_ref() else { return Ok(()) };
    unsafe {
        let r = match v {
            shield::Verdict::Replace(mime, data) => {
                let st: Option<IStream> = SHCreateMemStream(Some(&data));
                env.CreateWebResourceResponse(
                    st.as_ref(),
                    200,
                    w!("OK"),
                    &hs(&format!("Content-Type: {mime}\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-store")),
                )?
            }
            // khung con bị chặn trả về trang trắng thay vì trang lỗi xấu xí
            _ if sub => env.CreateWebResourceResponse(None::<&IStream>, 200, w!("OK"), w!("Content-Type: text/html\r\nCache-Control: no-store"))?,
            _ => env.CreateWebResourceResponse(None::<&IStream>, 403, w!("Blocked"), w!("Cache-Control: no-store"))?,
        };
        a.SetResponse(&r)
    }
}

pub fn read_stream(s: &IStream, max: usize) -> Vec<u8> {
    let mut out = vec![];
    let mut buf = [0u8; 8192];
    if let Ok(s) = s.cast::<ISequentialStream>() {
        loop {
            let mut n = 0u32;
            let hr = unsafe { s.Read(buf.as_mut_ptr() as *mut _, buf.len() as u32, Some(&mut n)) };
            if hr.is_err() || n == 0 || out.len() > max {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
    }
    out
}

/// Cấu hình bảo mật và gắn mọi sự kiện cho WebView của một tab.
pub fn wire(sh: &Rc<Shared>, id: u32, ctl: &ICoreWebView2Controller, wv: &ICoreWebView2) -> Result<()> {
    let mut tk = 0i64;
    unsafe {
        let st = wv.Settings()?;
        st.SetIsWebMessageEnabled(false)?;
        st.SetAreHostObjectsAllowed(false)?;
        st.SetAreDevToolsEnabled(sh.dev.get())?;
        saving(sh, &st)?;
        if let Ok(s) = st.cast::<ICoreWebView2Settings8>() {
            s.SetIsReputationCheckingRequired(true)?; // SmartScreen: chặn trang lừa đảo, file độc hại
        }
        if let Ok(p) = wv.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) {
            if let Ok(p) = p.cast::<ICoreWebView2Profile3>() {
                let lv = if sh.private.get() { COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT } else { COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED };
                let _ = p.SetPreferredTrackingPreventionLevel(lv);
            }
        }
        keys(sh, ctl, false)?;
        start::scheme(wv, &sh.theme.borrow());
        let s = sh.clone();
        ctl.add_ZoomFactorChanged(
            &ZoomFactorChangedEventHandler::create(Box::new(move |_, _| {
                s.push(Ev::Zoom(id));
                Ok(())
            })),
            &mut tk,
        )?;

        let s = sh.clone();
        ctl.add_GotFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                s.push(Ev::Focus(id));
                Ok(())
            })),
            &mut tk,
        )?;
        let _ = multi::link_menu(sh, id, wv);

        wv.AddScriptToExecuteOnDocumentCreated(&hs(peek::js()), None::<&ICoreWebView2AddScriptToExecuteOnDocumentCreatedCompletedHandler>)?;
        if sh.video_button.get() {
            wv.AddScriptToExecuteOnDocumentCreated(&hs(&page_tools::video_js()), None::<&ICoreWebView2AddScriptToExecuteOnDocumentCreatedCompletedHandler>)?;
        }
        if let Ok(w8) = wv.cast::<ICoreWebView2_8>() {
            let s = sh.clone();
            w8.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |wv, _| {
                    if let Some(w) = wv.and_then(|w| w.cast::<ICoreWebView2_8>().ok()) {
                        s.push(Ev::Audio(id, gb(|p| w.IsDocumentPlayingAudio(p))));
                    }
                    Ok(())
                })),
                &mut tk,
            )?;
        }

        // ---- Chặn quảng cáo ở tầng mạng ----
        match wv.cast::<ICoreWebView2_22>() {
            Ok(w22) => w22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?,
            Err(_) => wv.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?,
        }
        let s = sh.clone();
        wv.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let rq = a.Request()?;
                let url = gs(|p| rq.Uri(p));
                if !url.starts_with("http") && !url.starts_with("ws") {
                    return Ok(());
                }
                let mut cx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                a.ResourceContext(&mut cx)?;
                let top = {
                    let pages = s.pages.borrow();
                    let Some(p) = pages.get(&id) else { return Ok(()) };
                    if cx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT && p.docs.contains(no_fragment(&url)) {
                        return Ok(());
                    }
                    p.top.clone()
                };
                if !top.starts_with("http") || !s.shield_on(&top) {
                    return Ok(());
                }
                let kind = match cx {
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "subdocument",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
                    | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
                    | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => "xmlhttprequest",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
                    _ => "other",
                };
                let referer = rq.Headers().map(|h| gs(|p| h.GetHeader(w!("Referer"), p))).unwrap_or_default();
                let source = if referer.starts_with("http") { &referer } else { &top };
                let method = gs(|p| rq.Method(p));
                let v = match s.shield.borrow().as_ref() {
                    Some(e) => shield::check(e, s.hide_cookies.get(), &url, source, kind, &method),
                    None => return Ok(()),
                };
                if v != shield::Verdict::Allow {
                    blocked(&s, id);
                    respond(&s, &a, v, kind == "subdocument")?;
                }
                Ok(())
            })),
            &mut tk,
        )?;

        // ---- Điều hướng ----
        let s = sh.clone();
        wv.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |wv, a| {
                let (Some(wv), Some(a)) = (wv, a) else { return Ok(()) };
                let url = gs(|p| a.Uri(p));
                let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
                if matches!(scheme.as_str(), "file" | "edge" | "chrome" | "devtools" | "view-source" | "javascript") {
                    return a.SetCancel(true);
                }
                if let Some(u) = url.strip_prefix("dbrowser:peek?") {
                    let u = url::form_urlencoded::parse(format!("u={}", u.replace('+', "%2B")).as_bytes()).next().map(|x| x.1.into_owned()).unwrap_or_default();
                    if gb(|p| a.IsUserInitiated(p)) && urls::is_web(&u) {
                        s.push(Ev::Peek(id, u));
                    }
                    return a.SetCancel(true);
                }
                if special(&s, id, &url) {
                    return a.SetCancel(true);
                }
                if s.scam_hit(&url).is_some() || s.fake_hit(&url) {
                    a.SetCancel(true)?;
                    s.pages.borrow_mut().entry(id).or_default().nav = 0;
                    s.push(Ev::Scam(id, url));
                    return Ok(());
                }
                if let Some(to) = tidy(&s, id, &url, &a) {
                    a.SetCancel(true)?;
                    s.push(Ev::Clean(id, to));
                    return Ok(());
                }
                if s.https_first.get() && !s.http_ok.borrow().contains(&urls::host(&url)) {
                    if let Some(to) = urls::upgrade(&url) {
                        a.SetCancel(true)?;
                        s.pages.borrow_mut().entry(id).or_default().nav = 0;
                        s.push(Ev::Upgrade { id, from: url, to });
                        return Ok(());
                    }
                }
                let redirected = gb(|p| a.IsRedirected(p));
                let mut nav = 0u64;
                a.NavigationId(&mut nav)?;
                {
                    let mut pages = s.pages.borrow_mut();
                    let p = pages.entry(id).or_default();
                    if !redirected {
                        p.docs.clear();
                        p.blocked = 0;
                    }
                    p.nav = nav;
                    p.docs.insert(no_fragment(&url).to_string());
                    p.top = no_fragment(&url).to_string();
                }
                drop_scripts(&s, id, &wv, &urls::host(&url));
                if s.shield_on(&url) {
                    page_scripts(&s, id, &wv, &url, true);
                }
                s.push(Ev::NavStart(id, url));
                Ok(())
            })),
            &mut tk,
        )?;
        let s = sh.clone();
        wv.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |wv, a| {
                let (Some(wv), Some(a)) = (wv, a) else { return Ok(()) };
                let url = gs(|p| a.Uri(p));
                if special(&s, id, &url) || s.scam_hit(&url).is_some() {
                    return a.SetCancel(true);
                }
                let top = s.pages.borrow().get(&id).map(|p| p.top.clone()).unwrap_or_default();
                if urls::is_web(&url) && s.shield_on(&top) {
                    page_scripts(&s, id, &wv, &url, false);
                }
                Ok(())
            })),
            &mut tk,
        )?;
        let s = sh.clone();
        wv.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |wv, a| {
                let (Some(wv), Some(a)) = (wv, a) else { return Ok(()) };
                let ok = gb(|p| a.IsSuccess(p));
                let mut e = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                a.WebErrorStatus(&mut e)?;
                let src = gs(|p| wv.Source(p));
                if let Some(p) = s.pages.borrow_mut().get_mut(&id) {
                    p.top = no_fragment(&src).to_string();
                }
                let mut nav = 0u64;
                a.NavigationId(&mut nav)?;
                s.push(Ev::NavDone { id, nav, ok, status: e.0 });
                Ok(())
            })),
            &mut tk,
        )?;
        let s = sh.clone();
        wv.add_ContentLoading(
            &ContentLoadingEventHandler::create(Box::new(move |_, a| {
                if a.is_some_and(|a| !gb(|p| a.IsErrorPage(p))) {
                    s.push(Ev::Committed(id));
                }
                Ok(())
            })),
            &mut tk,
        )?;
        let s = sh.clone();
        wv.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |wv, _| {
                if let Some(wv) = wv {
                    let src = gs(|p| wv.Source(p));
                    if let Some(p) = s.pages.borrow_mut().get_mut(&id) {
                        p.top = no_fragment(&src).to_string();
                    }
                    s.push(Ev::Source(id, src));
                }
                Ok(())
            })),
            &mut tk,
        )?;
        let s = sh.clone();
        wv.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |_, _| {
                s.push(Ev::History);
                Ok(())
            })),
            &mut tk,
        )?;
        if let Ok(w2) = wv.cast::<ICoreWebView2_2>() {
            let s = sh.clone();
            w2.add_DOMContentLoaded(
                &DOMContentLoadedEventHandler::create(Box::new(move |_, _| {
                    s.push(Ev::Collect(id));
                    Ok(())
                })),
                &mut tk,
            )?;
        }
        let s = sh.clone();
        wv.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |wv, _| {
                if let Some(wv) = wv {
                    s.push(Ev::Title(id, gs(|p| wv.DocumentTitle(p))));
                }
                Ok(())
            })),
            &mut tk,
        )?;
        if let Ok(w15) = wv.cast::<ICoreWebView2_15>() {
            let s = sh.clone();
            w15.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |wv, _| {
                    if let Some(w) = wv {
                        fetch_icon(&s, id, &w);
                    }
                    Ok(())
                })),
                &mut tk,
            )?;
        }

        // ---- Cửa sổ mới / popup ----
        let s = sh.clone();
        wv.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let url = gs(|p| a.Uri(p));
                if s.is_ext(&url) || urls::is_magnet(&url) {
                    a.SetHandled(true)?;
                    s.push(if s.is_ext(&url) { Ev::OpenUrl(url) } else { Ev::Magnet(url) });
                    return Ok(());
                }
                let top = s.pages.borrow().get(&id).map(|p| p.top.clone()).unwrap_or_default();
                let mut block = !gb(|p| a.IsUserInitiated(p));
                if !block && s.shield_on(&top) {
                    if let Some(e) = s.shield.borrow().as_ref() {
                        block = shield::check(e, false, &url, &top, "other", "GET") != shield::Verdict::Allow
                            || shield::check(e, false, &url, &top, "subdocument", "GET") != shield::Verdict::Allow;
                    }
                }
                if block {
                    a.SetHandled(true)?;
                    blocked(&s, id);
                    s.push(Ev::PopupBlocked(url));
                    return Ok(());
                }
                let deferral = a.GetDeferral()?;
                let background = GetKeyState(VK_CONTROL.0 as i32) < 0;
                s.push(Ev::Popup { opener: id, args: a, deferral, background });
                Ok(())
            })),
            &mut tk,
        )?;
        let s = sh.clone();
        wv.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                s.push(Ev::CloseTab(id));
                Ok(())
            })),
            &mut tk,
        )?;
        let s = sh.clone();
        wv.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |wv, _| {
                if let Some(wv) = wv {
                    s.push(Ev::Full(id, gb(|p| wv.ContainsFullScreenElement(p))));
                }
                Ok(())
            })),
            &mut tk,
        )?;
        let s = sh.clone();
        wv.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, a| {
                let mut k = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                if let Some(a) = a {
                    a.ProcessFailedKind(&mut k)?;
                }
                match k {
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => s.push(Ev::Crash(id)),
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => s.push(Ev::BrowserDead),
                    _ => {}
                }
                Ok(())
            })),
            &mut tk,
        )?;

        // ---- Quyền: tự hỏi trong giao diện của D-Browser, nhớ theo từng trang ----
        secure::wire_permissions(sh, id, wv)?;

        // Link magnet không mở qua điều hướng thường thì đi đường này
        if let Ok(w18) = wv.cast::<ICoreWebView2_18>() {
            let s = sh.clone();
            w18.add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_, a| {
                    let Some(a) = a else { return Ok(()) };
                    let url = gs(|p| a.Uri(p));
                    if special(&s, id, &url) {
                        a.SetCancel(true)?;
                    }
                    Ok(())
                })),
                &mut tk,
            )?;
        }

        // ---- Tải file ----
        if let Ok(w4) = wv.cast::<ICoreWebView2_4>() {
            let s = sh.clone();
            w4.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, a| {
                    let Some(args) = a else { return Ok(()) };
                    args.SetHandled(true)?;
                    let op = args.DownloadOperation()?;
                    let mut total = 0i64;
                    let _ = op.TotalBytesToReceive(&mut total);
                    s.push(Ev::Download(Box::new(DownloadReq {
                        tab: id,
                        url: gs(|p| op.Uri(p)),
                        mime: gs(|p| op.MimeType(p)),
                        path: gs(|p| args.ResultFilePath(p)),
                        total,
                        deferral: args.GetDeferral()?,
                        op,
                        args,
                    })));
                    Ok(())
                })),
                &mut tk,
            )?;
        }
    }
    Ok(())
}

/// Lấy biểu tượng của trang đang mở rồi báo về bằng Ev::Icon.
pub fn fetch_icon(sh: &Rc<Shared>, id: u32, wv: &ICoreWebView2) {
    let Ok(w15) = wv.cast::<ICoreWebView2_15>() else { return };
    let s = sh.clone();
    unsafe {
        let _ = w15.GetFavicon(
            COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
            &GetFaviconCompletedHandler::create(Box::new(move |_, st| {
                let png = st.map(|x| read_stream(&x, 200_000)).unwrap_or_default();
                let icon = if png.starts_with(b"\x89PNG") {
                    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
                } else {
                    String::new()
                };
                s.push(Ev::Icon(id, icon));
                Ok(())
            })),
        );
    }
}

/// Khi đi từ trang này sang trang khác thì gỡ mã theo dõi khỏi địa chỉ. Không đụng tới biểu mẫu đang gửi,
/// tải lại, quay lại, hay các bước trong cùng một trang.
fn tidy(s: &Shared, id: u32, url: &str, a: &ICoreWebView2NavigationStartingEventArgs) -> Option<String> {
    let mut kind = COREWEBVIEW2_NAVIGATION_KIND::default();
    unsafe { a.cast::<ICoreWebView2NavigationStartingEventArgs3>().ok()?.NavigationKind(&mut kind).ok()? };
    if kind != COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT {
        return None;
    }
    let to = s.cleaned(url)?;
    let mut pages = s.pages.borrow_mut();
    let p = pages.entry(id).or_default();
    if urls::host(&p.top) == urls::host(url) || unsafe { a.RequestHeaders() }.is_ok_and(|h| gb(|p| unsafe { h.Contains(w!("Content-Type"), p) })) {
        return None;
    }
    p.cleaned.retain(|x| x.1.elapsed() < std::time::Duration::from_secs(15));
    if p.cleaned.iter().any(|x| x.0 == to) {
        return None;
    }
    p.cleaned.push((to.clone(), std::time::Instant::now()));
    p.nav = 0;
    Some(to)
}

/// Các địa chỉ do D-Browser tự xử lý thay vì mở trang.
fn special(s: &Shared, id: u32, url: &str) -> bool {
    if urls::is_magnet(url) {
        s.push(Ev::Magnet(url.into()));
    } else if url.starts_with("dbrowser:") {
        s.push(Ev::VideoButton(id));
    } else {
        return false;
    }
    true
}

/// Lưu mật khẩu và biểu mẫu. Thiết lập này dùng chung cho cả hồ sơ; cửa sổ ẩn danh luôn tắt.
pub fn saving(sh: &Shared, st: &ICoreWebView2Settings) -> Result<()> {
    let on = !sh.private.get();
    if let Ok(s) = st.cast::<ICoreWebView2Settings4>() {
        unsafe {
            s.SetIsPasswordAutosaveEnabled(on && sh.save_passwords.get())?;
            s.SetIsGeneralAutofillEnabled(on && sh.save_forms.get())?;
        }
    }
    Ok(())
}

/// WebView phụ chỉ được mở trang của tiện ích đã cài.
pub fn wire_svc(sh: &Rc<Shared>, ctl: &ICoreWebView2Controller, wv: &ICoreWebView2) -> Result<()> {
    let mut tk = 0i64;
    unsafe {
        let st = wv.Settings()?;
        st.SetIsWebMessageEnabled(false)?;
        st.SetAreHostObjectsAllowed(false)?;
        st.SetAreDevToolsEnabled(sh.dev.get())?;
        saving(sh, &st)?;
        keys(sh, ctl, false)?;
        let s = sh.clone();
        wv.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let url = gs(|p| a.Uri(p));
                if url != "about:blank" && !s.is_ext(&url) {
                    a.SetCancel(true)?;
                    s.push(Ev::OpenUrl(url));
                }
                Ok(())
            })),
            &mut tk,
        )?;
        let s = sh.clone();
        wv.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                a.SetHandled(true)?;
                s.push(Ev::OpenUrl(gs(|p| a.Uri(p))));
                Ok(())
            })),
            &mut tk,
        )?;
        let s = sh.clone();
        wv.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                s.push(Ev::ExtClose);
                Ok(())
            })),
            &mut tk,
        )?;
    }
    Ok(())
}

/// WebView2 coi mỗi WebView là một cửa sổ riêng, nên trong cửa sổ của tiện ích, "tab đang mở" lại là
/// chính nó. Đoạn này trả về đúng tab người dùng đang xem, nhận ra nhờ địa chỉ trang. Chỉ tác dụng khi
/// tiện ích có quyền xem địa chỉ trang đó, không cấp thêm quyền nào.
pub fn tab_shim(active: &str) -> String {
    format!(
        r##"(()=>{{if(location.protocol!=="chrome-extension:"||!globalThis.chrome?.tabs?.query)return;
const U={},cut=u=>(u||"").split("#")[0],T=chrome.tabs,W=chrome.windows,q=T.query.bind(T);
const find=async()=>(await q({{}})).filter(t=>t.url&&cut(t.url)===cut(U)).sort((a,b)=>(b.lastAccessed||0)-(a.lastAccessed||0))[0];
const wrap=(p,cb)=>typeof cb==="function"?void p.then(cb):p;
try{{T.query=(o,cb)=>wrap((async()=>{{const w=o&&o.active&&(o.currentWindow||o.lastFocusedWindow||Object.keys(o).length===1)&&await find();return w?[{{...w,active:true,highlighted:true}}]:q(o)}})(),cb);
if(W?.getCurrent){{const g=W.getCurrent.bind(W);W.getCurrent=(o,cb)=>{{if(typeof o==="function"){{cb=o;o=undefined}}return wrap((async()=>{{const t=await find();return t?W.get(t.windowId,o||{{}}):g(o||{{}})}})(),cb)}}}}}}catch(e){{}}}})()"##,
        serde_json::to_string(active).unwrap_or_default()
    )
}

/// Chạy script trong trang mà KHÔNG tính là thao tác của người dùng. ExecuteScript của WebView2 thì có,
/// khiến trang có thể mượn quyền đó để bật popup hoặc phát tiếng.
pub fn eval(wv: &ICoreWebView2, js: &str, done: impl FnOnce(serde_json::Value) + 'static) {
    eval_opt(wv, js, false, done)
}

/// Như `eval` nhưng chờ Promise xong.
#[allow(dead_code)]
pub fn eval_async(wv: &ICoreWebView2, js: &str, done: impl FnOnce(serde_json::Value) + 'static) {
    eval_opt(wv, js, true, done)
}

fn eval_opt(wv: &ICoreWebView2, js: &str, wait: bool, done: impl FnOnce(serde_json::Value) + 'static) {
    let p = serde_json::json!({"expression": js, "returnByValue": true, "userGesture": false, "silent": true, "awaitPromise": wait}).to_string();
    let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, r| {
        let mut v: serde_json::Value = serde_json::from_str(&r).unwrap_or_default();
        done(v["result"]["value"].take());
        Ok(())
    }));
    unsafe {
        let _ = wv.CallDevToolsProtocolMethod(w!("Runtime.evaluate"), &hs(&p), &h);
    }
}

/// Ẩn quảng cáo theo class/id chung (.adsbygoogle, #ad-banner...).
pub fn collect(sh: &Rc<Shared>, id: u32, wv: &ICoreWebView2) {
    let ok = sh.pages.borrow().get(&id).is_some_and(|p| p.generic.any() && p.top.starts_with("http") && sh.shield_on(&p.top));
    if !ok {
        return;
    }
    let (s, w) = (sh.clone(), wv.clone());
    eval(wv, shield::COLLECT_JS, move |found| {
        let js = {
            let (sd, pages) = (s.shield.borrow(), s.pages.borrow());
            match (sd.as_ref(), pages.get(&id)) {
                (Some(e), Some(p)) => shield::generic_js(e, &found.to_string(), &p.generic),
                _ => None,
            }
        };
        if let Some(js) = js {
            eval(&w, &js, |_| {});
        }
    });
}

/// Lấy cookie áp dụng cho đúng một URL.
pub fn cookies(sh: &Rc<Shared>, wv: &ICoreWebView2, url: &str, what: CookieUse) {
    let slot = Rc::new(RefCell::new(Some(what)));
    let (s, sl) = (sh.clone(), slot.clone());
    let r = unsafe {
        wv.cast::<ICoreWebView2_2>().and_then(|w| w.CookieManager()).and_then(|m| {
            m.GetCookies(
                &hs(url),
                &GetCookiesCompletedHandler::create(Box::new(move |_, list| {
                    let (header, netscape) = list.map(|l| read_cookies(&l)).unwrap_or_default();
                    if let Some(what) = sl.borrow_mut().take() {
                        s.push(Ev::Cookies { header, netscape, what });
                    }
                    Ok(())
                })),
            )
        })
    };
    if r.is_err() {
        if let Some(what) = slot.borrow_mut().take() {
            sh.push(Ev::Cookies { header: String::new(), netscape: String::new(), what });
        }
    }
}

fn read_cookies(l: &ICoreWebView2CookieList) -> (String, String) {
    let (mut h, mut f, mut n) = (vec![], String::new(), 0u32);
    unsafe {
        let _ = l.Count(&mut n);
        for i in 0..n {
            let Ok(c) = l.GetValueAtIndex(i) else { continue };
            let (name, value) = (gs(|p| c.Name(p)), gs(|p| c.Value(p)));
            let (domain, path) = (gs(|p| c.Domain(p)), gs(|p| c.Path(p)));
            if [&name, &value, &domain, &path].iter().any(|s| s.contains(['\t', '\r', '\n'])) {
                continue;
            }
            let mut exp = 0f64;
            let _ = c.Expires(&mut exp);
            let b = |x: bool| if x { "TRUE" } else { "FALSE" };
            f += &format!(
                "{}{domain}\t{}\t{path}\t{}\t{}\t{name}\t{value}\n",
                if gb(|p| c.IsHttpOnly(p)) { "#HttpOnly_" } else { "" },
                b(domain.starts_with('.')),
                b(gb(|p| c.IsSecure(p))),
                exp.max(0.0) as u64,
            );
            h.push(format!("{name}={value}"));
        }
    }
    (h.join("; "), f)
}
