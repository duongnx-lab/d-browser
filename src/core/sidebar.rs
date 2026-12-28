//! Các trang mở ở thanh bên (Zalo, Messenger, Telegram và trang người dùng tự thêm).
use super::urls;
use serde::{Deserialize, Serialize};

pub const MAX: usize = 12;
pub const WIDTH: (i32, i32) = (320, 900);

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Item {
    pub name: String,
    pub url: String,
    pub zoom: f64,
}

pub fn defaults() -> Vec<Item> {
    [
        ("Zalo", "https://chat.zalo.me/"),
        // messenger.com ngừng từ tháng 4/2026, Meta chuyển sang trang này
        ("Messenger", "https://www.facebook.com/messages/"),
        ("Telegram", "https://web.telegram.org/"),
    ]
    .map(|(n, u)| Item { name: n.into(), url: u.into(), zoom: 1.0 })
    .to_vec()
}

pub fn clean(name: &str, url: &str) -> Option<Item> {
    let url = urls::address(url).filter(|u| u.starts_with("https://") || u.starts_with("http://"))?;
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(40).collect();
    let host = urls::host(&url);
    let name = if name.is_empty() { host.strip_prefix("www.").unwrap_or(&host).to_string() } else { name };
    Some(Item { name, url, zoom: 1.0 })
}

/// Số tin chưa đọc mà nhiều trang ghi ở đầu tiêu đề: "(3) Zalo". Có dấu mà không rõ số thì là 1.
pub fn unread(title: &str) -> u32 {
    let t = title.trim_start();
    let Some(r) = t.strip_prefix(['(', '[']) else { return 0 };
    let d: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
    let end = r[d.len()..].trim_start_matches('+');
    if d.is_empty() || !end.starts_with([')', ']']) { 0 } else { d.parse().unwrap_or(99) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn items() {
        assert_eq!(defaults().len(), 3);
        assert_eq!(clean("", "www.vnexpress.net").map(|i| (i.name, i.url)), Some(("vnexpress.net".into(), "https://www.vnexpress.net/".into())));
        for u in ["javascript:alert(1)", "file:///c:/a", "", "hai từ"] {
            assert!(clean("x", u).is_none(), "{u}");
        }
        for (t, n) in [("(3) Zalo", 3), ("Zalo", 0), ("(12+) Messenger", 12), ("(abc) x", 0), ("[2] x", 2), ("(5", 0), ("(99999999999) x", 99), ("", 0)] {
            assert_eq!(unread(t), n, "{t}");
        }
    }
}
