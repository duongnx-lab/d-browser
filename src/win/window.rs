//! Cửa sổ Win32, vòng lặp thông điệp và điểm khởi động.
use super::*;
use crate::core::{config, lang, urls, Bus, CoreEv};
use std::rc::Rc;
use webview2_com::{CoreWebView2EnvironmentOptions, CreateCoreWebView2EnvironmentCompletedHandler};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const TIMER: usize = 1;
/// Cửa sổ ẩn danh có tên lớp khác để không bao giờ nhận link từ bên ngoài.
const CLASS: PCWSTR = if cfg!(feature = "selftest") { w!("DBrowserTest") } else { w!("DBrowser") };
const CLASS_PRIVATE: PCWSTR = w!("DBrowserPrivate");
pub const TIMER_QUIT: usize = 2;
const TIMER_ENV: usize = 3;

thread_local! {
    /// Đóng xong thì mở lại chính mình (để áp dụng thiết lập mạng).
    pub static RELAUNCH: Cell<bool> = const { Cell::new(false) };
    pub static UPGRADE: RefCell<Option<crate::core::selfup::Ready>> = const { RefCell::new(None) };
    pub static UPGRADE_OPEN: Cell<bool> = const { Cell::new(false) };
    static ENV_ARGS: RefCell<(String, &'static str)> = const { RefCell::new((String::new(), "vi")) };
    static APP: RefCell<Option<app::App>> = const { RefCell::new(None) };
    static SH: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
    static BRUSH: Cell<HBRUSH> = Cell::new(HBRUSH::default());
    static SAVED: Cell<WINDOWPLACEMENT> = Cell::new(WINDOWPLACEMENT::default());
}

fn shared() -> Option<Rc<Shared>> {
    SH.with(|s| s.borrow().clone())
}

/// Dải mỏng phía trên khung giao diện, dùng để kéo giãn cửa sổ từ mép trên.
pub fn top_gap(h: HWND, full: bool) -> i32 {
    unsafe {
        if full || IsZoomed(h).as_bool() { 0 } else { (4 * GetDpiForWindow(h) / 96) as i32 }
    }
}

pub fn set_color(h: HWND, rgb: u32) {
    let bgr = COLORREF((rgb & 0xff) << 16 | (rgb & 0xff00) | (rgb >> 16 & 0xff));
    unsafe {
        let old = BRUSH.with(|b| b.replace(CreateSolidBrush(bgr)));
        if !old.is_invalid() {
            let _ = DeleteObject(old.into());
        }
        let dark = BOOL::from((rgb >> 8 & 0xff) < 128);
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &bgr as *const _ as _, 4);
        let _ = InvalidateRect(Some(h), None, true);
    }
}

/// Bắt đầu kéo cửa sổ khi người dùng nhấn giữ vùng trống của thanh tab.
pub fn drag(h: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, VK_LBUTTON};
    unsafe {
        if GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = ReleaseCapture();
            // Post chứ không Send: vòng lặp kéo cửa sổ của Windows phải chạy ngoài App::handle
            let _ = PostMessageW(Some(h), WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM((p.y as isize) << 16 | (p.x as isize & 0xffff)));
        }
    }
}

/// Cửa sổ con chứa một WebView2.
pub fn child(parent: HWND) -> HWND {
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("DBrowserHost"), None, WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN, 0, 0, 0, 0, Some(parent), None,
            GetModuleHandleW(None).ok().map(|h| h.into()), None,
        )
        .unwrap_or_default()
    }
}

pub fn fullscreen(h: HWND, on: bool) {
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE);
        let frame = WS_OVERLAPPEDWINDOW.0 as isize;
        if on {
            let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(h, &mut wp);
            SAVED.with(|s| s.set(wp));
            let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
            let r = mi.rcMonitor;
            SetWindowLongPtrW(h, GWL_STYLE, style & !frame);
            let _ = SetWindowPos(h, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
        } else {
            SetWindowLongPtrW(h, GWL_STYLE, style | frame);
            let _ = SetWindowPlacement(h, &SAVED.with(|s| s.get()));
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
        }
    }
}

/// Đọc chữ trong khay nhớ tạm của Windows.
pub fn paste_text(h: HWND) -> Option<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    unsafe {
        OpenClipboard(Some(h)).ok()?;
        let r = (|| {
            let m = windows::Win32::Foundation::HGLOBAL(GetClipboardData(13).ok()?.0);
            let n = GlobalSize(m) / 2;
            let p = GlobalLock(m) as *const u16;
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p, n);
            let s = String::from_utf16_lossy(&v[..v.iter().position(|c| *c == 0).unwrap_or(n)]);
            let _ = GlobalUnlock(m);
            Some(s)
        })();
        let _ = CloseClipboard();
        r
    }
}

/// Chép chữ vào khay nhớ tạm của Windows.
pub fn copy_text(h: HWND, s: &str) -> bool {
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    let v: Vec<u16> = s.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(Some(h)).is_err() {
            return false;
        }
        let ok = (|| -> windows::core::Result<()> {
            EmptyClipboard()?;
            let m = GlobalAlloc(GMEM_MOVEABLE, v.len() * 2)?;
            let p = GlobalLock(m) as *mut u16;
            if p.is_null() {
                return Err(windows::core::Error::empty());
            }
            std::ptr::copy_nonoverlapping(v.as_ptr(), p, v.len());
            let _ = GlobalUnlock(m);
            // 13 = CF_UNICODETEXT; từ đây Windows giữ vùng nhớ này
            SetClipboardData(13, Some(HANDLE(m.0))).map(|_| ())
        })()
        .is_ok();
        let _ = CloseClipboard();
        ok
    }
}

/// Ngày giờ địa phương để đặt tên file: 2026-12-25 14.05.09
pub fn stamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

pub fn to_front(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

/// Dấu hiệu nhận ra thông điệp WM_COPYDATA do chính D-Browser gửi.
const HANDOFF: usize = 0x4442_5231;

/// Đã có cửa sổ đang chạy thì nhờ nó mở link rồi thoát, thay vì bật thêm một cửa sổ.
unsafe fn hand_off(list: &[String]) -> bool {
    let Ok(h) = FindWindowW(CLASS, None) else { return false };
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    let _ = AllowSetForegroundWindow(pid);
    let text = list.join("\n");
    let data = COPYDATASTRUCT { dwData: HANDOFF, cbData: text.len() as u32, lpData: text.as_ptr() as _ };
    let mut res = 0;
    let ok = SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize), SMTO_ABORTIFHUNG, 3000, Some(&mut res));
    ok.0 != 0 && res == 1
}

pub enum Pick {
    Downloads,
    Ext,
    Torrent,
    Marks,
    Backup,
}

/// Hộp thoại chọn file/thư mục chạy ở luồng riêng để không chặn giao diện.
pub fn pick(what: Pick, bus: Bus, start: String) {
    std::thread::spawn(move || unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return;
        }
        let r = (|| -> windows::core::Result<String> {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let folder = if matches!(what, Pick::Torrent | Pick::Marks | Pick::Backup) { FILEOPENDIALOGOPTIONS(0) } else { FOS_PICKFOLDERS };
            d.SetOptions(d.GetOptions()? | folder | FOS_FORCEFILESYSTEM)?;
            match what {
                Pick::Downloads => d.SetTitle(&hs(&lang::tr("Chọn thư mục lưu file tải về")))?,
                Pick::Marks => {
                    d.SetTitle(&hs(&lang::tr("Chọn file dấu trang (.html) do trình duyệt khác xuất ra")))?;
                    let name = hs(&lang::tr("Dấu trang HTML"));
                    d.SetFileTypes(&[Common::COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: w!("*.html;*.htm") }])?;
                }
                Pick::Ext => d.SetTitle(&hs(&lang::tr("Chọn thư mục tiện ích (có file manifest.json)")))?,
                Pick::Backup => {
                    d.SetTitle(&hs(&lang::tr("Chọn file sao lưu (.dbbak)")))?;
                    d.SetFileTypes(&[Common::COMDLG_FILTERSPEC { pszName: w!("D-Browser"), pszSpec: w!("*.dbbak") }])?;
                }
                Pick::Torrent => {
                    d.SetTitle(&hs(&lang::tr("Chọn file .torrent")))?;
                    d.SetFileTypes(&[Common::COMDLG_FILTERSPEC { pszName: w!("File torrent"), pszSpec: w!("*.torrent") }])?;
                }
            }
            if let Ok(i) = SHCreateItemFromParsingName::<_, _, IShellItem>(&hs(&start), None) {
                let _ = d.SetFolder(&i);
            }
            d.Show(None)?;
            let p = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            Ok(s)
        })();
        if let Ok(s) = r {
            if !s.is_empty() {
                bus.send(match what {
                    Pick::Downloads => CoreEv::Folder(s),
                    Pick::Ext => CoreEv::ExtFolder(s),
                    Pick::Marks => CoreEv::Marks(std::fs::read(&s).map(|b| crate::core::marks::from_html(&String::from_utf8_lossy(&b))).map_err(|e| e.to_string())),
                    Pick::Backup => CoreEv::BackupPicked(std::fs::read(&s).map_err(|e| e.to_string())),
                    Pick::Torrent => CoreEv::Torrent(std::fs::read(&s).map_err(|e| e.to_string())),
                });
            }
        }
        CoUninitialize();
    });
}

/// Chọn một hoặc nhiều file để gửi sang điện thoại.
pub fn pick_files(bus: Bus) {
    std::thread::spawn(move || unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return;
        }
        let r = (|| -> windows::core::Result<Vec<std::path::PathBuf>> {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
            d.SetTitle(&hs(&lang::tr("Chọn file gửi sang điện thoại")))?;
            d.Show(None)?;
            let (l, mut v) = (d.GetResults()?, vec![]);
            for i in 0..l.GetCount()? {
                let p = l.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                v.push(std::path::PathBuf::from(p.to_string().unwrap_or_default()));
                CoTaskMemFree(Some(p.0 as _));
            }
            Ok(v)
        })();
        if let Ok(v) = r {
            bus.send(CoreEv::ShareFiles(v));
        }
        CoUninitialize();
    });
}

/// Xử lý hết hàng đợi sự kiện. Nếu đang ở giữa một sự kiện khác (Windows gọi lồng) thì để vòng ngoài lo.
fn pump(h: HWND) {
    let Some(sh) = shared() else { return };
    let mut kill = false;
    APP.with(|a| {
        let Ok(mut g) = a.try_borrow_mut() else { return };
        let Some(app) = g.as_mut() else { return };
        loop {
            let e = sh.queue.borrow_mut().pop_front();
            match e {
                Some(e) => app.handle(e),
                None => break,
            }
        }
        app.drain_core();
        app.flush();
        if app.destroy {
            app.shutdown();
            kill = true;
        }
    });
    if kill {
        APP.with(|a| a.borrow_mut().take());
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

unsafe extern "system" fn host_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_ERASEBKGND {
        fill(h, HDC(w.0 as _));
        return LRESULT(1);
    }
    DefWindowProcW(h, m, w, l)
}

unsafe fn fill(h: HWND, dc: HDC) {
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    FillRect(dc, &r, BRUSH.with(|b| b.get()));
}

unsafe extern "system" fn main_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_WAKE => {
            pump(h);
            LRESULT(0)
        }
        // Bỏ thanh tiêu đề của Windows (giữ viền kéo giãn), giao diện tự vẽ thanh tab lên đó.
        WM_NCCALCSIZE if w.0 != 0 => {
            let full = GetWindowLongPtrW(h, GWL_STYLE) & WS_THICKFRAME.0 as isize == 0;
            if full {
                return LRESULT(0);
            }
            let p = l.0 as *mut NCCALCSIZE_PARAMS;
            let top = (*p).rgrc[0].top;
            let r = DefWindowProcW(h, m, w, l);
            (*p).rgrc[0].top = top;
            if IsZoomed(h).as_bool() {
                let d = GetDpiForWindow(h);
                (*p).rgrc[0].top += GetSystemMetricsForDpi(SM_CYSIZEFRAME, d) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d);
            }
            r
        }
        WM_NCHITTEST => {
            let r = DefWindowProcW(h, m, w, l);
            if r.0 == HTCLIENT as isize {
                let mut p = POINT { x: (l.0 & 0xffff) as i16 as i32, y: (l.0 >> 16 & 0xffff) as i16 as i32 };
                let mut c = RECT::default();
                let _ = ScreenToClient(h, &mut p);
                let _ = GetClientRect(h, &mut c);
                let g = top_gap(h, false);
                if p.y < g && g > 0 {
                    let k = g * 3;
                    return LRESULT(if p.x < k { HTTOPLEFT } else if p.x > c.right - k { HTTOPRIGHT } else { HTTOP } as isize);
                }
            }
            r
        }
        WM_ERASEBKGND => {
            fill(h, HDC(w.0 as _));
            LRESULT(1)
        }
        WM_GETMINMAXINFO => {
            let d = GetDpiForWindow(h) as i32;
            (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 520 * d / 96, y: 360 * d / 96 };
            LRESULT(0)
        }
        WM_SIZE => {
            // cập nhật ngay khi có thể để kéo giãn mượt
            let now = APP.with(|a| match a.try_borrow_mut() {
                Ok(mut g) => {
                    if let Some(a) = g.as_mut() {
                        a.layout();
                    }
                    true
                }
                Err(_) => false,
            });
            if let Some(s) = shared() {
                s.push(if now { Ev::History } else { Ev::Layout });
            }
            LRESULT(0)
        }
        WM_MOVE => {
            APP.with(|a| {
                if let Ok(g) = a.try_borrow() {
                    if let Some(a) = g.as_ref() {
                        a.moved();
                    }
                }
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let r = *(l.0 as *const RECT);
            let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            LRESULT(0)
        }
        WM_TIMER => {
            if let Some(s) = shared() {
                if w.0 == TIMER_ENV {
                    let _ = KillTimer(Some(h), TIMER_ENV);
                    create_env(&s);
                } else if w.0 == TIMER_QUIT {
                    s.push(Ev::Cleared { quit: true, what: "" });
                } else {
                    s.queue.borrow_mut().push_back(Ev::Tick);
                }
            }
            pump(h);
            LRESULT(0)
        }
        WM_TABMENU => {
            let id = w.0 as u32;
            let items = APP.with(|a| a.try_borrow().ok().and_then(|g| g.as_ref().map(|a| a.tab_menu(id, l.0)))).unwrap_or_default();
            if let (Ok(menu), Some(s)) = (CreatePopupMenu(), shared()) {
                for i in &items {
                    let _ = match i {
                        Some((text, cmd, on)) => AppendMenuW(menu, if *on { MF_STRING } else { MF_STRING | MF_GRAYED }, *cmd, text),
                        None => AppendMenuW(menu, MF_SEPARATOR, 0, None),
                    };
                }
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let _ = SetForegroundWindow(h);
                let c = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, p.x, p.y, None, h, None);
                let _ = DestroyMenu(menu);
                if c.0 > 0 {
                    s.push(Ev::TabCmd(id, c.0 as usize));
                }
            }
            LRESULT(0)
        }
        // Bất kỳ chương trình nào cũng gửi được thông điệp này, nên chỉ nhận đúng loại link cho phép
        WM_COPYDATA => {
            let d = &*(l.0 as *const COPYDATASTRUCT);
            if d.dwData != HANDOFF || d.cbData > 65_536 || d.lpData.is_null() {
                return LRESULT(0);
            }
            let b = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize);
            let v: Vec<String> = String::from_utf8_lossy(b).lines().filter(|a| acceptable(a)).take(20).map(str::to_string).collect();
            if let Some(s) = shared() {
                s.push(Ev::External(v));
            }
            LRESULT(1)
        }
        WM_CLOSE => {
            if let Some(s) = shared() {
                s.push(Ev::CloseRequested);
            }
            LRESULT(0)
        }
        WM_ENDSESSION if w.0 != 0 => {
            APP.with(|a| {
                if let Ok(mut g) = a.try_borrow_mut() {
                    if let Some(mut a) = g.take() {
                        a.shutdown();
                    }
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}

/// Chỉ nhận http/https, link magnet và file .torrent có thật từ bên ngoài.
fn acceptable(a: &str) -> bool {
    urls::is_web(a) || urls::is_magnet(a) || (a.to_ascii_lowercase().ends_with(".torrent") && std::path::Path::new(a).is_file())
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let private = args.iter().any(|a| a == "--private");
    if args.iter().any(|a| a == "--nghe") {
        return super::voice::child();
    }
    if args.iter().any(|a| a == "--unregister") {
        return defaults::unregister();
    }
    let fresh = args.iter().any(|a| a == "--new");
    let start: Vec<String> = args.into_iter().filter(|a| acceptable(a)).take(20).collect();
    if !private && !start.is_empty() && unsafe { hand_off(&start) } {
        return;
    }
    if let Err(e) = unsafe { start_window(private, fresh, start) } {
        unsafe {
            MessageBoxW(None, &hs(&lang::tr("D-Browser không khởi động được: {}").replace("{}", &e.to_string())), w!("D-Browser"), MB_OK | MB_ICONERROR);
        }
    }
}

pub fn retry_later(h: HWND) {
    unsafe {
        SetTimer(Some(h), TIMER_ENV, 700, None);
    }
}

unsafe fn create_env(sh: &Rc<Shared>) {
    // Môi trường WebView2: hồ sơ riêng, không gửi báo cáo lỗi, không lộ IP nội bộ qua WebRTC.
    let o = CoreWebView2EnvironmentOptions::default();
    let (args, code) = ENV_ARGS.with(|a| a.borrow().clone());
    o.set_language(code.into());
    o.set_is_custom_crash_reporting_enabled(true);
    o.set_enable_tracking_prevention(true);
    o.set_are_browser_extensions_enabled(true);
    o.set_additional_browser_arguments(args);
    let o: ICoreWebView2EnvironmentOptions = o.into();
    let s = sh.clone();
    let data = config::data_dir().join("profile");
    let _ = std::fs::create_dir_all(&data);
    let r = CreateCoreWebView2EnvironmentWithOptions(
        PCWSTR::null(),
        &hs(&data.to_string_lossy()),
        &o,
        &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |_, env| {
            s.push(Ev::Env(env));
            Ok(())
        })),
    );
    if r.is_err() {
        sh.push(Ev::Env(None));
    }
}

unsafe fn start_window(private: bool, fresh: bool, start: Vec<String>) -> windows::core::Result<()> {
    // không nạp DLL từ thư mục hiện hành (chống cài cắm DLL)
    let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR);
    CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    let _ = SetCurrentProcessExplicitAppUserModelID(if private { w!("ThaiDuong.DBrowser.Private") } else { w!("ThaiDuong.DBrowser") });
    let inst: HINSTANCE = GetModuleHandleW(None)?.into();
    let class = if private { CLASS_PRIVATE } else { CLASS };
    let icon = LoadIconW(Some(inst), PCWSTR(1 as _)).unwrap_or_default();
    BRUSH.with(|b| b.set(CreateSolidBrush(COLORREF(if private { 0x2a1a22 } else { 0x1d1a16 }))));
    let cursor = LoadCursorW(None, IDC_ARROW)?;
    RegisterClassExW(&WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_HREDRAW | CS_VREDRAW, lpfnWndProc: Some(main_proc), hInstance: inst, hIcon: icon, hIconSm: icon, hCursor: cursor,
        lpszClassName: class, ..Default::default()
    });
    RegisterClassExW(&WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(host_proc), hInstance: inst, hCursor: cursor, lpszClassName: w!("DBrowserHost"), ..Default::default()
    });

    let cfg: config::Settings = config::settings(&app::settings_path());
    lang::set(&cfg.ui);
    let k = GetDpiForSystem() as i32;
    let px = |v: i32| v * k / 96;
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0), class, w!("D-Browser"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT,
        px(cfg.size.0.clamp(520, 8000)), px(cfg.size.1.clamp(360, 6000)), None, None, Some(inst), None,
    )?;
    // giữ bóng đổ và góc bo của Windows cho cửa sổ không thanh tiêu đề
    let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cyTopHeight: 1, ..Default::default() });
    let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);

    let sh = Rc::new(Shared::default());
    sh.hwnd.set(hwnd);
    sh.private.set(private);
    SH.with(|s| *s.borrow_mut() = Some(sh.clone()));
    let raw = hwnd.0 as usize;
    let (bus, rx) = Bus::new(move || {
        let _ = PostMessageW(Some(HWND(raw as _)), WM_WAKE, WPARAM(0), LPARAM(0));
    });
    let ui_host = child(hwnd);
    let _ = ShowWindow(ui_host, SW_SHOWNA);
    let maximized = cfg.maximized;
    let (running, launch) = app::App::new_launch_state();
    ENV_ARGS.with(|a| *a.borrow_mut() = (launch.args.clone(), launch.lang()));
    let mut app = app::App::new(sh.clone(), ui_host, cfg, bus, rx, start, running, launch);
    app.fresh_window = fresh;
    APP.with(|a| *a.borrow_mut() = Some(app));
    let _ = ShowWindow(hwnd, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
    SetTimer(Some(hwnd), TIMER, 500, None);

    create_env(&sh);

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    if let Some(r) = UPGRADE.with(|u| u.borrow_mut().take()) {
        crate::core::selfup::apply(&r, UPGRADE_OPEN.with(|o| o.get()));
    }
    let relaunch = RELAUNCH.with(|r| r.get());
    #[cfg(feature = "selftest")]
    selftest::log(&format!("tắt sạch, mở lại={relaunch}"));
    if relaunch {
        app::spawn_self(&[]);
    }
    #[cfg(feature = "selftest")]
    if !relaunch {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let mut c = std::process::Command::new("tasklist");
        let o = crate::core::hide_console(c.args(["/FI", "IMAGENAME eq aria2c.exe", "/NH"])).output();
        selftest::log(&format!("aria2c còn chạy: {}", o.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()));
    }
    Ok(())
}
