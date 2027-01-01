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
    /// Nút trang chủ trên thanh công cụ, và địa chỉ trang chủ (rỗng là trang khởi động của D-Browser).
    pub home_button: bool,
    pub home_url: String,
    /// Khi mở ứng dụng: "restore" các tab lần trước | "start" trang khởi động | "home" trang chủ
    pub startup: String,
    /// "system" | "light" | "dark"
    pub theme: String,
    /// Màu chủ đề: mã màu có sẵn hoặc "#rrggbb"; rỗng là xanh ngọc mặc định.
    pub accent: String,
    /// Chế độ nhà phát triển: F12, Kiểm tra phần tử.
    pub dev: bool,
    /// Ngôn ngữ hiển thị: "vi" | "en"
    pub ui: String,
    /// Ảnh nền: "" không dùng | "auto" theo giao diện sáng/tối | "daily" mỗi ngày một ảnh | mã ảnh
    pub bg: String,
    pub start_marks: bool,
    pub start_stat: bool,
    /// Thời tiết và lịch âm ở trang khởi động, và nơi xem thời tiết.
    pub start_wx: bool,
    pub start_cal: bool,
    /// Đã thêm các trang mẫu vào trang khởi động (chỉ thêm một lần, người dùng xoá thì thôi).
    pub sites: bool,
    pub place: super::weather::Place,
    /// Ngôn ngữ đích khi dịch đoạn bôi đen.
    pub to_lang: String,
    /// Mức thu phóng mặc định.
    pub zoom: f64,
    /// Chỗ đặt tab: "top" | "side" (cột bên trái) | "icons" (cột hẹp chỉ có biểu tượng)
    pub tabs_at: String,
    pub keywords: Vec<super::keywords::Keyword>,
    pub reader: super::reader::Look,
    /// Ẩn bảng hỏi cookie, gỡ mã theo dõi trong link, cảnh báo trang lừa đảo.
    pub cookies: bool,
    pub clean_links: bool,
    pub scam: bool,
    /// Quét virus file tải về; gợi ý từ khoá của công cụ tìm kiếm khi gõ.
    pub scan: bool,
    pub scan_online: bool,
    pub suggest: bool,
    /// Các tên miền người dùng xác nhận là thật dù trông giống giả mạo.
    pub trusted: Vec<String>,
    /// Thanh bên: có hiện không, các trang và bề rộng (pixel CSS).
    pub side_on: bool,
    pub side: Vec<super::sidebar::Item>,
    pub side_w: i32,
    /// Đợt cài đặt; file của bản cũ không có mục này nên đọc ra 0.
    #[serde(default)]
    pub rev: u32,
    pub maximized: bool,
    pub size: (i32, i32),
}

impl Default for Settings {
    fn default() -> Self {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
        Settings {
            engine: "google".into(),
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
            home_button: true,
            home_url: String::new(),
            startup: "restore".into(),
            theme: "system".into(),
            accent: String::new(),
            dev: false,
            ui: "vi".into(),
            bg: "auto".into(),
            start_marks: true,
            start_stat: true,
            start_wx: true,
            start_cal: true,
            sites: false,
            place: Default::default(),
            to_lang: "vi".into(),
            zoom: 1.0,
            tabs_at: "top".into(),
            keywords: super::keywords::defaults(),
            reader: Default::default(),
            cookies: true,
            clean_links: true,
            scam: true,
            scan: true,
            scan_online: true,
            suggest: true,
            trusted: vec![],
            side_on: true,
            side: super::sidebar::defaults(),
            side_w: 420,
            rev: 2,
            maximized: false,
            size: (1280, 820),
        }
    }
}

/// Đọc cài đặt và chuyển file của bản cũ sang cách lưu mới.
pub fn settings(path: &Path) -> Settings {
    let mut s: Settings = load(path);
    if s.rev < 2 {
        // trước bản 1.3 mặc định là DuckDuckGo
        if s.engine == "duckduckgo" {
            s.engine = "google".into();
        }
        s.startup = if s.restore { "restore" } else { "start" }.into();
        s.rev = 2;
    }
    s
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgrade_old_settings() {
        let p = std::env::temp_dir().join(format!("cu{}.json", std::process::id()));
        std::fs::write(&p, r#"{"engine":"duckduckgo","restore":false,"adblock":false}"#).unwrap();
        let s = settings(&p);
        assert_eq!((s.engine.as_str(), s.startup.as_str(), s.adblock, s.rev), ("google", "start", false, 2));
        // người dùng chọn lại DuckDuckGo ở bản mới thì phải được giữ
        save(&p, &Settings { engine: "duckduckgo".into(), ..s }).unwrap();
        assert_eq!(settings(&p).engine, "duckduckgo");
        let _ = std::fs::remove_file(&p);
        assert_eq!((settings(&p).engine, settings(&p).rev), ("google".into(), 2));
    }
}
