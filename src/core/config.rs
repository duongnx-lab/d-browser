//! Cài đặt, dấu trang và danh sách tải dở, lưu dạng JSON trong %LOCALAPPDATA%\D-Browser.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Bản tự kiểm tra dùng thư mục riêng, không đụng tới dữ liệu thật của người dùng.
pub fn data_dir() -> PathBuf {
    base().join(if cfg!(feature = "selftest") { "D-Browser-test" } else { "D-Browser" })
}
pub fn base() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub engine: String,
    pub download_dir: String,
    pub adblock: bool,
    pub https_first: bool,
    pub clear_on_exit: bool,
    pub accelerate: bool,
    pub connections: u32,
    /// Đề nghị lưu mật khẩu / ghi nhớ nội dung đã nhập vào biểu mẫu.
    pub save_passwords: bool,
    pub save_forms: bool,
    /// Chia sẻ lại torrent sau khi tải xong.
    pub seed: bool,
    /// Mở lại các tab của lần trước.
    pub restore: bool,
    pub history: bool,
    pub bar: bool,
    /// Ngôn ngữ đích dùng lần gần nhất khi dịch trang.
    pub lang: String,
    /// Số phút ẩn trước khi tab ngủ; 0 là tắt.
    pub sleep: u32,
    /// Hiện nút "Tải video", "Video nổi" khi rê chuột lên video.
    pub video_button: bool,
    /// "system" | "doh" | "proxy"
    pub net_mode: String,
    pub doh: String,
    pub doh_port: u16,
    pub proxy: String,
    /// Mã băm của PIN khoá trình duyệt; rỗng là không khoá.
    pub lock: String,
    /// Số phút không thao tác thì tự khoá; 0 là chỉ khoá khi mở.
    pub lock_after: u32,
    pub lock_hello: bool,
    /// Các trang được người dùng tắt chặn quảng cáo.
    pub adblock_off: Vec<String>,
    pub maximized: bool,
    pub size: (i32, i32),
}

impl Default for Settings {
    fn default() -> Self {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
        Settings {
            engine: "duckduckgo".into(),
            download_dir: home.unwrap_or_default().join("Downloads").to_string_lossy().into(),
            adblock: true,
            https_first: true,
            clear_on_exit: false,
            accelerate: true,
            connections: 16,
            save_passwords: true,
            save_forms: true,
            seed: false,
            restore: true,
            history: true,
            bar: false,
            lang: "vi".into(),
            sleep: 60,
            video_button: true,
            net_mode: "system".into(),
            doh: "cloudflare".into(),
            doh_port: 0,
            proxy: String::new(),
            lock: String::new(),
            lock_after: 0,
            lock_hello: false,
            adblock_off: vec![],
            maximized: false,
            size: (1280, 820),
        }
    }
}

/// File tải dở được nhớ lại để lần mở sau tải tiếp. Không bao giờ chứa cookie.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Unfinished {
    pub url: String,
    pub dir: String,
    pub name: String,
    pub referer: String,
    pub total: u64,
    pub done: u64,
    /// Link magnet hoặc đường dẫn file .torrent đã lưu; rỗng nếu là file thường.
    pub torrent: String,
    pub select: Option<Vec<u32>>,
}

pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Ghi ra file tạm rồi đổi tên, để mất điện giữa chừng không làm hỏng dữ liệu cũ.
pub fn save<T: Serialize>(path: &Path, v: &T) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    write_atomic(path, &serde_json::to_vec_pretty(v)?)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}
