//! D-Browser tự cập nhật từ GitHub Releases: tải bộ cài mới ở nền, đối chiếu SHA-256, rồi cài khi người dùng
//! đóng trình duyệt hoặc bấm "Cập nhật ngay". Bản chạy từ thư mục (không cài) thì chỉ báo có bản mới.
use super::{config, net, tools};
use std::path::PathBuf;

pub const REPO: &str = "https://github.com/duongnx-lab/d-browser";
const SETUP: &str = "D-Browser-Setup.exe";
const SUMS: &str = "SHA256SUMS.txt";

#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    pub version: String,
    /// Bộ cài đã tải và kiểm tra xong; None là bản chạy từ thư mục, người dùng tự tải.
    pub setup: Option<(PathBuf, String)>,
}

fn parts(v: &str) -> Option<Vec<u32>> {
    v.trim_start_matches('v').split('.').map(|x| x.parse().ok()).collect::<Option<Vec<u32>>>().filter(|v| v.len() == 3)
}
pub fn newer(tag: &str, now: &str) -> bool {
    matches!((parts(tag), parts(now)), (Some(a), Some(b)) if a > b)
}

pub fn dir() -> PathBuf {
    config::data_dir().join("update")
}

/// Bản được bộ cài đặt vào máy có file gỡ cài đặt nằm cạnh.
pub fn installed() -> bool {
    std::env::current_exe().is_ok_and(|e| e.with_file_name("Go-cai-dat.exe").is_file())
}

fn hash(p: &std::path::Path) -> Option<String> {
    tools::sha256(&mut std::fs::File::open(p).ok()?).ok()
}

/// Ok(None): đang là bản mới nhất, hoặc chưa có bản phát hành nào.
pub fn check(a: &ureq::Agent, repo: &str, now: &str, dir: &std::path::Path, installed: bool) -> Result<Option<Ready>, String> {
    let tag = tools::latest_tag(&format!("{repo}/releases/latest/download/{SUMS}"));
    if !newer(&tag, now) {
        return Ok(None);
    }
    if !installed {
        return Ok(Some(Ready { version: tag, setup: None }));
    }
    // lấy đúng bản vừa đọc được số hiệu, phòng khi có bản mới hơn ra giữa chừng
    let base = format!("{repo}/releases/download/v{tag}");
    let want = tools::find_sum(&net::get_text(a, &format!("{base}/{SUMS}"))?, SETUP).ok_or("bản phát hành thiếu mã SHA-256")?;
    let file = dir.join(format!("D-Browser-Setup-{tag}.exe"));
    if hash(&file).as_deref() != Some(want.as_str()) {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let part = file.with_extension("part");
        let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        net::download(a, &format!("{base}/{SETUP}"), &mut f, |_| {})?;
        drop(f);
        if hash(&part).as_deref() != Some(want.as_str()) {
            let _ = std::fs::remove_file(&part);
            return Err("bộ cài tải về sai mã SHA-256".into());
        }
        std::fs::rename(&part, &file).map_err(|e| e.to_string())?;
    }
    Ok(Some(Ready { version: tag, setup: Some((file, want)) }))
}

/// Chạy bộ cài ở chế độ im lặng, cài đè đúng thư mục đang dùng. `reopen`: cài xong mở lại D-Browser.
pub fn apply(r: &Ready, reopen: bool) -> bool {
    let Some((file, want)) = &r.setup else { return false };
    // kiểm tra lại ngay trước khi chạy, vì file nằm trên đĩa từ lúc tải
    if hash(file).as_deref() != Some(want.as_str()) {
        return false;
    }
    let mut c = std::process::Command::new(file);
    c.arg("/S");
    if reopen {
        c.arg("/OPEN");
    }
    c.spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions() {
        assert!(newer("1.10.0", "1.9.9") && newer("v2.0.0", "1.9.9"));
        assert!(!newer("1.2.0", "1.2.0") && !newer("1.1.9", "1.2.0") && !newer("", "1.0.0") && !newer("1.2.0-beta", "1.0.0") && !newer("latest", "1.0.0"));
    }

    /// Đi hết đường tải với một kho có thật:  cargo test selfup_live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn selfup_live() {
        let d = std::env::temp_dir().join("selfup");
        let a = net::https_agent();
        // kho chưa có bản phát hành: không coi là lỗi
        assert_eq!(check(&a, "https://github.com/duongnx-lab/kho-khong-co", "1.0.0", &d, true), Ok(None));
        let r = check(&a, REPO, "0.0.1", &d, true);
        eprintln!("{r:?}");
    }
}
