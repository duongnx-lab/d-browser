//! Lớp giao diện Windows: một cửa sổ Win32 chứa WebView2 của khung trình duyệt (thanh tab, địa chỉ,
//! bảng bên) nằm dưới và WebView2 của từng tab nằm trên. Hai phía tách biệt hoàn toàn:
//! trang web không có kênh nào để gọi vào chương trình (IsWebMessageEnabled = false).
mod app;
mod defaults;
mod extras;
mod multi;
mod notes;
mod page_tools;
mod pages;
mod peek;
mod safety;
mod secure;
mod share;
mod spaces;
mod trans;
mod voice;
mod weather;
mod start;
mod workspace;
#[cfg(feature = "selftest")]
mod selftest;
mod view;
mod window;

pub use window::run;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_WAKE: u32 = WM_APP + 1;
pub const WM_TABMENU: u32 = WM_APP + 2;

/// Việc cần làm tiếp sau khi WebView của tab được tạo xong.
pub enum After {
    Navigate(String),
    /// Trang tự mở cửa sổ mới: giữ liên kết window.opener để đăng nhập Google/Facebook hoạt động.
    Popup(ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral),
}

pub struct DownloadReq {
    pub tab: u32,
    pub args: ICoreWebView2DownloadStartingEventArgs,
    pub op: ICoreWebView2DownloadOperation,
    pub deferral: ICoreWebView2Deferral,
    pub url: String,
    pub mime: String,
    pub path: String,
    pub total: i64,
}

pub enum CookieUse {
    Download(u32),
    VideoInfo(String),
    VideoGet(String, crate::core::video::Want),
}

pub enum Ev {
    Env(Option<ICoreWebView2Environment>),
    UiView(ICoreWebView2Controller),
    UiMsg(String),
    /// Xem nhanh link trong khung nổi: (tab, địa chỉ).
    Peek(u32, String),
    /// Ảnh chụp trang đang xem để làm nền cho khung nổi.
    PeekShot(u32, String, Vec<u8>),
    /// Lưu đoạn bôi đen vào ghi chú: (tab, chữ, địa chỉ trang).
    NoteAdd(u32, String, String),
    /// Dịch đoạn bôi đen, và các sự kiện của bảng dịch.
    Translate(String),
    TransView(Option<ICoreWebView2Controller>),
    TransMsg(String),
    /// Khung nạp trang Google Dịch trong bảng, và trang đó đã nạp xong (có được không).
    TransWeb(Option<ICoreWebView2Controller>),
    TransDone(bool),
    TransClose,
    TransBlur,
    /// File kéo thả vào bảng gửi sang điện thoại.
    UiFiles(Vec<std::path::PathBuf>),
    TabView(u32, Option<ICoreWebView2Controller>, After),
    Upgrade { id: u32, from: String, to: String },
    /// Mở lại bằng địa chỉ đã gỡ mã theo dõi.
    Clean(u32, String),
    /// Trang nằm trong danh sách lừa đảo: đã chặn, cần cảnh báo.
    Scam(u32, String),
    /// Người dùng bấm vào một trang (để biết đang dùng nửa nào khi chia đôi).
    Focus(u32),
    /// Trang ở thanh bên rộng gấp mấy lần khung đang chứa nó.
    SideWide(u32, f64),
    /// Từ menu chuột phải trên link.
    LinkBeside(u32, String),
    LinkCopy(String),
    NavStart(u32, String),
    NavDone { id: u32, nav: u64, ok: bool, status: i32 },
    /// Nội dung thật (không phải trang báo lỗi) đã bắt đầu hiện.
    Committed(u32),
    Source(u32, String),
    Collect(u32),
    History,
    Title(u32, String),
    Icon(u32, String),
    Full(u32, bool),
    Popup { opener: u32, args: ICoreWebView2NewWindowRequestedEventArgs, deferral: ICoreWebView2Deferral, background: bool },
    PopupBlocked(String),
    CloseTab(u32),
    Crash(u32),
    BrowserDead,
    /// WebView phụ: chạy các thao tác trên hồ sơ và hiện cửa sổ của tiện ích.
    SvcView(Option<ICoreWebView2Controller>),
    ExtList(Vec<ICoreWebView2BrowserExtension>),
    ExtAdded { ext: Box<crate::core::ext::Ext>, obj: Option<ICoreWebView2BrowserExtension>, error: String },
    ExtClose,
    Magnet(String),
    External(Vec<String>),
    Ask(secure::Ask),
    Captured(std::path::PathBuf, page_tools::Shot),
    Toast(&'static str),
    Audio(u32, bool),
    Sleep(u32),
    Zoom(u32),
    Readable(u32, bool),
    Reader(u32, bool),
    TabCmd(u32, usize),
    VideoButton(u32),
    OpenUrl(String),
    Download(Box<DownloadReq>),
    Cookies { header: String, netscape: String, what: CookieUse },
    Key { vk: u32, ctrl: bool, shift: bool, alt: bool, repeat: bool },
    Layout,
    Tick,
    CloseRequested,
    Cleared { quit: bool, what: &'static str },
}

#[derive(Default)]
pub struct Page {
    /// URL trang chính đang hiển thị (không gồm phần #...).
    pub top: String,
    /// Các URL mà điều hướng chính đã đi qua, để không bao giờ chặn nhầm chính trang đó.
    pub docs: HashSet<String>,
    pub blocked: u32,
    /// Mã của lượt điều hướng hiện hành; 0 khi đang chờ lượt https:// thay thế.
    pub nav: u64,
    pub hosts: HashSet<String>,
    pub scripts: Vec<(String, String)>,
    pub generic: crate::core::shield::Generic,
    /// Các địa chỉ vừa được gỡ mã theo dõi, để không lặp mãi với trang tự gắn lại mã.
    pub cleaned: Vec<(String, std::time::Instant)>,
}

/// Dữ liệu mà các callback đồng bộ của WebView2 cần đọc ngay. Chỉ dùng trên luồng giao diện.
#[derive(Default)]
pub struct Shared {
    pub hwnd: Cell<HWND>,
    pub queue: RefCell<VecDeque<Ev>>,
    pub env: RefCell<Option<ICoreWebView2Environment>>,
    pub shield: RefCell<Option<Box<crate::core::shield::Shield>>>,
    pub scam: RefCell<Option<crate::core::scam::List>>,
    /// Các tên miền người dùng đã đọc cảnh báo mà vẫn muốn mở; quên khi đóng cửa sổ.
    pub scam_ok: RefCell<HashSet<String>>,
    pub scam_on: Cell<bool>,
    /// Tên miền người dùng đã xác nhận là thật (lưu trong cài đặt).
    pub trusted: RefCell<HashSet<String>>,
    /// Đang mở khung xem nhanh (để phím Esc đóng được nó).
    pub peeking: Cell<bool>,
    pub dev: Cell<bool>,
    /// Ô đang gõ là thanh địa chỉ hoặc ô tìm kiếm.
    pub main_field: Cell<bool>,
    pub hide_cookies: Cell<bool>,
    pub clean_links: Cell<bool>,
    pub adblock: Cell<bool>,
    pub https_first: Cell<bool>,
    pub private: Cell<bool>,
    pub video_button: Cell<bool>,
    pub theme: RefCell<String>,
    /// Cho phép khung giao diện nạp lại đúng một lần.
    pub ui_load: Cell<bool>,
    pub perms: RefCell<crate::core::guard::Perms>,
    pub save_passwords: Cell<bool>,
    pub save_forms: Cell<bool>,
    /// Mã các tiện ích đang cài, là những trang chrome-extension:// duy nhất được phép mở.
    pub ext_ids: RefCell<HashSet<String>>,
    pub off: RefCell<HashSet<String>>,
    pub http_ok: RefCell<HashSet<String>>,
    pub pages: RefCell<HashMap<u32, Page>>,
    pub blocked_total: Cell<u64>,
    pub dirty: Cell<bool>,
}

impl Shared {
    pub fn push(&self, e: Ev) {
        self.queue.borrow_mut().push_back(e);
        unsafe {
            let _ = PostMessageW(Some(self.hwnd.get()), WM_WAKE, WPARAM(0), LPARAM(0));
        }
    }
    pub fn shield_on(&self, top: &str) -> bool {
        self.adblock.get() && !self.off.borrow().contains(&site(top))
    }
}

impl Shared {
    pub fn is_ext(&self, u: &str) -> bool {
        u.strip_prefix("chrome-extension://").and_then(|r| r.split('/').next()).is_some_and(|id| self.ext_ids.borrow().contains(id))
    }
    /// Tên miền trong danh sách lừa đảo mà trang này thuộc về.
    pub fn scam_hit(&self, url: &str) -> Option<String> {
        if !self.scam_on.get() {
            return None;
        }
        let h = crate::core::urls::host(url);
        let d = self.scam.borrow().as_ref()?.hit(&h)?.to_string();
        (!self.scam_ok.borrow().contains(&d)).then_some(d)
    }
    /// Địa chỉ có dấu hiệu giả mạo mà người dùng chưa xác nhận.
    pub fn fake_hit(&self, url: &str) -> bool {
        if !self.scam_on.get() || crate::core::phish::check(url).is_none() {
            return false;
        }
        let h = crate::core::urls::host(url);
        !self.scam_ok.borrow().contains(&h) && !self.trusted.borrow().contains(&h)
    }
    /// Địa chỉ đã gỡ mã theo dõi, nếu có gì để gỡ.
    pub fn cleaned(&self, url: &str) -> Option<String> {
        if !self.clean_links.get() || self.off.borrow().contains(&site(url)) {
            return None;
        }
        self.shield.borrow().as_ref()?.links.clean(url)
    }
    pub fn can_open(&self, u: &str) -> bool {
        crate::core::urls::is_web(u) || self.is_ext(u)
    }
}

/// Khoá dùng cho danh sách "tắt chặn ở trang này": tên máy chủ bỏ www.
pub fn site(url: &str) -> String {
    let h = crate::core::urls::host(url);
    h.strip_prefix("www.").map(str::to_string).unwrap_or(h)
}

pub fn no_fragment(u: &str) -> &str {
    u.split('#').next().unwrap_or(u)
}

type R = windows::core::Result<()>;
/// Đọc thuộc tính chuỗi của COM.
pub fn gs(f: impl FnOnce(*mut PWSTR) -> R) -> String {
    let mut p = PWSTR::null();
    match f(&mut p) {
        Ok(()) => webview2_com::take_pwstr(p),
        Err(_) => String::new(),
    }
}
pub fn gb(f: impl FnOnce(*mut BOOL) -> R) -> bool {
    let mut b = BOOL(0);
    f(&mut b).is_ok() && b.as_bool()
}
pub fn hs(s: &str) -> HSTRING {
    HSTRING::from(s)
}
