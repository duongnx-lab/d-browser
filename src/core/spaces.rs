//! Không gian làm việc: mỗi công việc một bộ tab riêng. Không gian số 0 là "Chung", đi theo phiên như trước nay;
//! các không gian có tên được lưu lâu dài trong spaces.json. Chỉ một cửa sổ giữ quyền dùng file này mỗi lúc,
//! để hai cửa sổ không ghi đè tab của nhau.
use super::session::{try_lock, Saved};
use super::{config, groups, urls};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};

pub const MAX: usize = 30;
const MAX_TABS: usize = 200;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Space {
    pub id: u32,
    pub name: String,
    /// Thứ tự màu, dùng chung bảng màu với nhóm tab.
    pub color: u8,
    pub saved: Saved,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Book {
    pub list: Vec<Space>,
    /// Không gian đang mở lúc lưu.
    pub current: u32,
}

pub struct Store {
    path: PathBuf,
    _lock: File,
    last: Book,
}

pub fn clean_name(s: &str) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s.chars().filter(|c| !c.is_control()).take(40).collect()
}

/// Bỏ những gì không hợp lệ trong dữ liệu đọc từ file hoặc bản sao lưu.
pub fn tidy(mut b: Book) -> Book {
    let mut seen = std::collections::HashSet::new();
    b.list.retain(|s| s.id != 0 && seen.insert(s.id));
    b.list.truncate(MAX);
    for s in &mut b.list {
        s.name = clean_name(&s.name);
        s.color %= groups::COLORS;
        let act = s.saved.tabs.get(s.saved.active).map(|t| t.url.clone());
        s.saved.tabs.retain(|t| urls::is_web(&t.url));
        s.saved.tabs.truncate(MAX_TABS);
        s.saved.active = act.and_then(|u| s.saved.tabs.iter().position(|t| t.url == u)).unwrap_or(0);
    }
    if !b.list.iter().any(|s| s.id == b.current) {
        b.current = 0;
    }
    b
}

impl Store {
    /// None: cửa sổ D-Browser khác đang giữ các không gian làm việc.
    pub fn open(dir: &Path) -> Option<(Store, Book)> {
        let _ = std::fs::create_dir_all(dir);
        let lock = try_lock(&dir.join("spaces.lock"))?;
        let path = dir.join("spaces.json");
        let book = match std::fs::read(&path) {
            Ok(b) => match serde_json::from_slice::<Book>(&b) {
                Ok(b) => tidy(b),
                Err(_) => {
                    // đừng ghi đè lên file hỏng: có thể còn cứu được bằng tay
                    let _ = std::fs::rename(&path, dir.join("spaces.hong.json"));
                    Book::default()
                }
            },
            Err(_) => Book::default(),
        };
        Some((Store { path, _lock: lock, last: book.clone() }, book))
    }
    pub fn save(&mut self, b: Book) {
        if b != self.last && config::save(&self.path, &b).is_ok() {
            self.last = b;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::session::SavedTab;
    #[test]
    fn keep_and_share() {
        let d = std::env::temp_dir().join(format!("dbspaces-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let t = |u: &str| SavedTab { url: u.into(), title: "x".into(), ..Default::default() };
        let (mut a, b) = Store::open(&d).unwrap();
        assert_eq!(b, Book::default());
        assert!(Store::open(&d).is_none(), "cửa sổ thứ hai không được dùng chung");
        let s = |id, name: &str, tabs| Space { id, name: name.into(), color: 3, saved: Saved { tabs, active: 1, ..Default::default() } };
        a.save(Book { list: vec![s(2, "Công trình B", vec![t("javascript:1"), t("https://a.vn/")]), s(2, "trùng", vec![]), s(0, "không", vec![]), s(5, "  Công   trình C\n", vec![])], current: 2 });
        drop(a);
        let (st, b) = Store::open(&d).unwrap();
        assert_eq!(b.list.iter().map(|s| (s.id, s.name.as_str(), s.saved.tabs.len(), s.saved.active)).collect::<Vec<_>>(), [(2, "Công trình B", 1, 0), (5, "Công trình C", 0, 0)]);
        assert_eq!(b.current, 2);
        drop(st);
        std::fs::write(d.join("spaces.json"), "{hỏng").unwrap();
        let (_s, b) = Store::open(&d).unwrap();
        assert!(b.list.is_empty() && d.join("spaces.hong.json").exists());
        let _ = std::fs::remove_dir_all(d);
    }
}
