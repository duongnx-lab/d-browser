//! Phần lõi không phụ thuộc giao diện: chạy và kiểm thử được trên mọi hệ điều hành.
pub mod aria;
pub mod av;
pub mod backup;
pub mod config;
pub mod doh;
pub mod ext;
pub mod groups;
pub mod guard;
pub mod history;
pub mod keywords;
pub mod lang;
pub mod launch;
pub mod links;
pub mod marks;
pub mod net;
pub mod notes;
pub mod online;
pub mod phish;
pub mod reader;
pub mod scam;
pub mod selfup;
pub mod session;
pub mod sidebar;
pub mod spaces;
pub mod split;
pub mod start;
pub mod stitch;
pub mod share;
pub mod shield;
pub mod suggest;
pub mod tools;
pub mod translate;
pub mod update;
pub mod urls;
pub mod video;
pub mod voice;
pub mod weather;
pub mod zoom;

/// Sự kiện từ các luồng nền gửi về luồng giao diện.
pub enum CoreEv {
    Shield(Box<shield::Shield>, u64),
    Scam(scam::List),
    ShieldMsg(String),
    Aria(Vec<aria::Status>),
    AriaFailed { key: u32, error: String },
    Probe { id: u32, result: Result<net::Probe, String> },
    /// `quiet`: cập nhật tự động, không báo từng bước.
    Tool { name: String, pct: u32, done: bool, error: Option<String>, quiet: bool },
    Update { running: bool, updated: Vec<String>, failed: Vec<String> },
    ExtReady(Result<Box<ext::Ext>, String>),
    ExtUpdate(Box<ext::Ext>),
    /// Nội dung file .torrent người dùng chọn hoặc tải về.
    Torrent(Result<Vec<u8>, String>),
    ExtFolder(String),
    NewVersion(selfup::Ready),
    /// Đã ghi xong bản sao lưu.
    BackupSaved(Result<String, String>),
    /// File sao lưu người dùng vừa chọn, chưa giải mã.
    BackupPicked(Result<Vec<u8>, String>),
    BackupOpened(Result<Box<backup::Data>, String>),
    Hello { ok: bool, enable: bool },
    History(Box<history::History>),
    /// Dấu trang nhập từ nơi khác.
    Marks(Result<Vec<marks::Bookmark>, String>),
    VideoInfo { url: String, result: Result<video::Info, String> },
    Video { key: u32, ev: video::Progress },
    Folder(String),
    /// Có thay đổi ở phần gửi nhận file với điện thoại.
    Share,
    ShareReady(Vec<(String, std::net::Ipv4Addr)>, share::Fw),
    ShareFiles(Vec<std::path::PathBuf>),
    /// Kết quả quét virus của một lượt tải.
    Scanned(u32, av::Scan),
    /// Kết quả tra cứu online: (lượt tải, mã băm SHA-256, kết quả).
    Online(u32, String, online::Online),
    /// Gợi ý từ khoá cho nội dung đang gõ.
    Suggest(String, Vec<String>),
    /// Thời tiết của một nơi; None là không lấy được.
    Weather(weather::Place, Option<Box<weather::Data>>),
    /// Một dòng từ tiến trình nghe giọng nói: (lượt nghe, nội dung).
    Mic(u32, serde_json::Value),
    /// Tải bộ nhận giọng nói: phần trăm, và kết quả khi xong.
    MicGet(u32, Option<Result<(), String>>),
    /// Biểu tượng của các trang mẫu: (tên máy chủ, data: URL).
    Icons(Vec<(String, String)>),
    /// Kết quả định vị: (vĩ độ, kinh độ), hoặc lý do không được.
    Located(Result<(f64, f64), &'static str>),
}

/// Kênh gửi sự kiện, kèm hàm "đánh thức" vòng lặp thông điệp của cửa sổ.
#[derive(Clone)]
pub struct Bus {
    tx: std::sync::mpsc::Sender<CoreEv>,
    wake: std::sync::Arc<dyn Fn() + Send + Sync>,
}

impl Bus {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> (Self, std::sync::mpsc::Receiver<CoreEv>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (Bus { tx, wake: std::sync::Arc::new(wake) }, rx)
    }
    pub fn send(&self, ev: CoreEv) {
        if self.tx.send(ev).is_ok() {
            (self.wake)();
        }
    }
}

/// Ẩn cửa sổ console của tiến trình con trên Windows.
pub fn hide_console(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}
