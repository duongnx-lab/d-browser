//! Đăng ký D-Browser với Windows để người dùng chọn làm trình duyệt mặc định, nhận link magnet và file .torrent.
//! Chỉ ghi vào nhánh HKEY_CURRENT_USER, không cần quyền quản trị. Windows bắt buộc người dùng tự bấm chọn
//! trong trang Cài đặt, ứng dụng không được phép tự đặt mình làm mặc định.
use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows_registry::{Result, CURRENT_USER};

const APP: &str = r"Software\Clients\StartMenuInternet\D-Browser";
const URL: &str = "DBrowserURL";
const MAGNET: &str = "DBrowserMagnet";
const TORRENT: &str = "DBrowserTorrent";

pub fn register() -> Result<()> {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let (icon, open) = (format!("{exe},0"), format!("\"{exe}\" \"%1\""));
    for (id, name, proto) in [(URL, "Trang web", true), (MAGNET, "Link magnet", true), (TORRENT, "File torrent", false)] {
        let k = CURRENT_USER.create(format!(r"Software\Classes\{id}"))?;
        k.set_string("", name)?;
        k.set_string("FriendlyTypeName", name)?;
        if proto {
            k.set_string("URL Protocol", "")?;
        }
        k.create("DefaultIcon")?.set_string("", &icon)?;
        k.create(r"shell\open\command")?.set_string("", &open)?;
    }
    let k = CURRENT_USER.create(APP)?;
    k.set_string("", "D-Browser")?;
    k.create("DefaultIcon")?.set_string("", &icon)?;
    k.create(r"shell\open\command")?.set_string("", format!("\"{exe}\""))?;
    let c = k.create("Capabilities")?;
    c.set_string("ApplicationName", "D-Browser")?;
    c.set_string("ApplicationDescription", "Trình duyệt gọn nhẹ, chặn quảng cáo, tải video và torrent")?;
    c.set_string("ApplicationIcon", &icon)?;
    c.create("StartMenu")?.set_string("StartMenuInternet", "D-Browser")?;
    let u = c.create("URLAssociations")?;
    for p in ["http", "https"] {
        u.set_string(p, URL)?;
    }
    u.set_string("magnet", MAGNET)?;
    c.create("FileAssociations")?.set_string(".torrent", TORRENT)?;
    CURRENT_USER.create(r"Software\Classes\.torrent\OpenWithProgids")?.set_string(TORRENT, "")?;
    // chỉ nhận magnet khi chưa có ứng dụng nào khác đăng ký
    if CURRENT_USER.open(r"Software\Classes\magnet\shell\open\command").is_err() {
        let m = CURRENT_USER.create(r"Software\Classes\magnet")?;
        m.set_string("", "URL:magnet")?;
        m.set_string("URL Protocol", "")?;
        m.create(r"shell\open\command")?.set_string("", &open)?;
    }
    CURRENT_USER.create(r"Software\RegisteredApplications")?.set_string("D-Browser", format!(r"{APP}\Capabilities"))?;
    notify();
    Ok(())
}

pub fn unregister() {
    for id in [URL, MAGNET, TORRENT] {
        let _ = CURRENT_USER.remove_tree(format!(r"Software\Classes\{id}"));
    }
    let _ = CURRENT_USER.remove_tree(APP);
    if let Ok(k) = CURRENT_USER.create(r"Software\RegisteredApplications") {
        let _ = k.remove_value("D-Browser");
    }
    if let Ok(k) = CURRENT_USER.create(r"Software\Classes\.torrent\OpenWithProgids") {
        let _ = k.remove_value(TORRENT);
    }
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    let ours = CURRENT_USER.open(r"Software\Classes\magnet\shell\open\command").and_then(|k| k.get_string("")).is_ok_and(|c| c.to_lowercase().contains(&exe));
    if ours {
        let _ = CURRENT_USER.remove_tree(r"Software\Classes\magnet");
    }
    notify();
}

fn notify() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) }
}

/// Đang là trình duyệt mặc định cho https hay chưa.
pub fn is_default() -> bool {
    CURRENT_USER
        .open(r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice")
        .and_then(|k| k.get_string("ProgId"))
        .is_ok_and(|p| p == URL)
}
