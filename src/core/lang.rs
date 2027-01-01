//! Ngôn ngữ hiển thị. Chuỗi gốc trong mã là tiếng Việt, cũng là khoá tra trong ui/en.json.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

pub const EN: &str = include_str!("../../ui/en.json");
static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set(code: &str) {
    ENGLISH.store(code == "en", Ordering::Relaxed);
}
pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// Dịch một chuỗi cố định cho phần giao diện do Windows vẽ (menu, hộp thoại, tiêu đề cửa sổ).
/// Thông báo gửi vào khung giao diện thì được dịch ở ui/index.html.
pub fn tr(vi: &str) -> String {
    static D: OnceLock<HashMap<String, String>> = OnceLock::new();
    if !english() {
        return vi.into();
    }
    D.get_or_init(|| serde_json::from_str(EN).unwrap_or_default()).get(vi).cloned().unwrap_or_else(|| vi.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lấy mọi chuỗi trong mã nguồn có dấu tiếng Việt, bỏ chú thích và phần kiểm thử.
    fn strings(src: &str) -> Vec<String> {
        let vn = |s: &str| s.chars().any(|c| "ăâđêôơưĂÂĐÊÔƠƯ".contains(c) || ('\u{1ea0}'..='\u{1ef9}').contains(&c) || "àáãèéìíòóõùúýĩũ".contains(c));
        let body = src.split("#[cfg(test)]").next().unwrap();
        let mut out = vec![];
        for line in body.lines().filter(|l| !l.trim_start().starts_with("//")) {
            let line = line.split(" // ").next().unwrap();
            let (mut cur, mut on, mut esc) = (String::new(), false, false);
            for c in line.chars() {
                match (on, esc, c) {
                    (true, true, _) => {
                        cur.push(if c == 'n' { '\n' } else { c });
                        esc = false;
                    }
                    (true, false, '\\') => esc = true,
                    (_, false, '"') => {
                        if on && vn(&cur) {
                            out.push(std::mem::take(&mut cur));
                        }
                        cur.clear();
                        on = !on;
                    }
                    (true, _, _) => cur.push(c),
                    _ => {}
                }
            }
        }
        out
    }

    /// Không để sót chuỗi nào chưa có bản tiếng Anh.
    /// Bảng dịch đoạn bôi đen là file riêng, chữ cần dịch nằm trong {{...}}.
    #[test]
    fn trans_page() {
        let d: std::collections::HashMap<String, String> = serde_json::from_str(EN).unwrap();
        for x in include_str!("../../ui/trans.html").split("{{").skip(1) {
            let k = x.split_once("}}").unwrap().0;
            assert!(k == "vi" || d.contains_key(k), "{k}");
        }
    }
    #[test]
    fn complete() {
        let d: HashMap<String, String> = serde_json::from_str(EN).unwrap();
        let hole = regex::Regex::new(r"\{[^}]*\}").unwrap();
        let mut miss = vec![];
        for dir in ["src/win", "src/core"] {
            for f in std::fs::read_dir(dir).unwrap().flatten() {
                let name = f.file_name().into_string().unwrap();
                // phish.rs chỉ có tên riêng; LANGS dùng tên do trình duyệt cung cấp; selftest và lỗi lập trình không hiện ra cho người dùng
                if matches!(name.as_str(), "selftest.rs" | "lang.rs" | "translate.rs" | "phish.rs" | "weather.rs") {
                    continue;
                }
                for s in strings(&std::fs::read_to_string(f.path()).unwrap()) {
                    let k = hole.replace_all(&s, "{}").to_string();
                    if !d.contains_key(&k) && !LOG.iter().any(|x| k.trim_start().starts_with(x)) && !SKIP.contains(&k.as_str()) {
                        miss.push(format!("{name}: {k}"));
                    }
                }
            }
        }
        assert!(miss.is_empty(), "thiếu bản dịch:\n{}", miss.join("\n"));
        assert!(!EN.contains("</"), "nội dung này được nhúng vào thẻ script");
    }
    /// Nhật ký của bản tự kiểm tra.
    const LOG: [&str; 5] = ["menu gốc:", "menu hiện ra:", "(thông báo:", "tắt sạch, mở lại=", "aria2c còn chạy:"];
    const SKIP: [&str; 5] = ["ừ ừm ờ ờm à ạ ơ ồ ô hả hử hừ hừm", 
        "Cốc Cốc",
        "Thái Dương",
        "hệ điều hành không cấp được số ngẫu nhiên",
        "Trình duyệt gọn nhẹ, chặn quảng cáo, tải video và torrent",
    ];
}
