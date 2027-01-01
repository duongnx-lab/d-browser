//! Ghi nhớ các tab đang mở, để mở lại ở lần sau, kể cả khi máy tắt đột ngột.
//! Mỗi cửa sổ có một file riêng và giữ khoá suốt lúc chạy; file không còn ai giữ là của phiên đã kết thúc.
use super::config;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub group: u32,
    /// Khác 0: tab này nằm bên trái của một cặp chia đôi với tab ngay sau nó, giá trị là phần bề rộng.
    pub split: f64,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Saved {
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    pub groups: Vec<super::groups::Group>,
}

pub struct Session {
    dir: PathBuf,
    name: String,
    lock: Option<File>,
    last: Saved,
}

pub(super) fn try_lock(p: &Path) -> Option<File> {
    let mut o = File::options();
    o.write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0);
    }
    let f = o.open(p).ok()?;
    #[cfg(not(windows))]
    if f.try_lock().is_err() {
        return None;
    }
    Some(f)
}

impl Session {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let name = format!("{}-{}", std::process::id(), super::shield::now());
        let lock = try_lock(&dir.join(format!("{name}.lock")));
        Session { dir, name, lock, last: Saved::default() }
    }

    /// Có cửa sổ D-Browser nào khác đang chạy không.
    pub fn others(&self) -> bool {
        self.scan().iter().any(|(_, free)| !free)
    }

    /// (tên phiên, đã kết thúc hay chưa), không kể chính mình.
    fn scan(&self) -> Vec<(String, bool)> {
        let mut v: Vec<_> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|f| f.file_name().to_string_lossy().strip_suffix(".lock").map(str::to_string))
            .filter(|n| *n != self.name)
            .map(|n| {
                let free = try_lock(&self.dir.join(format!("{n}.lock"))).is_some();
                (n, free)
            })
            .collect();
        v.sort();
        v
    }

    /// Lấy tab của các phiên đã kết thúc và dọn file của chúng.
    pub fn take(&self) -> Saved {
        let mut out = Saved::default();
        for (n, _) in self.scan().into_iter().filter(|x| x.1) {
            let p = self.dir.join(format!("{n}.json"));
            let s: Saved = config::load(&p);
            if !s.tabs.is_empty() {
                out.active = out.tabs.len() + s.active.min(s.tabs.len() - 1);
                // hai cửa sổ có thể dùng trùng số nhóm
                let shift = out.groups.iter().map(|g| g.id).max().unwrap_or(0);
                out.tabs.extend(s.tabs.into_iter().map(|t| SavedTab { group: if t.group > 0 { t.group + shift } else { 0 }, ..t }));
                out.groups.extend(s.groups.into_iter().map(|g| super::groups::Group { id: g.id + shift, ..g }));
            }
            let _ = std::fs::remove_file(&p);
            let _ = std::fs::remove_file(self.dir.join(format!("{n}.lock")));
        }
        out
    }

    pub fn save(&mut self, s: Saved) {
        if s != self.last && config::save(&self.dir.join(format!("{}.json", self.name)), &s).is_ok() {
            self.last = s;
        }
    }

    /// Đóng cửa sổ. `keep` = false khi còn cửa sổ khác đang mở (người dùng chủ động bỏ cửa sổ này).
    pub fn finish(mut self, keep: bool) {
        self.lock.take();
        if !keep {
            let _ = std::fs::remove_file(self.dir.join(format!("{}.json", self.name)));
            let _ = std::fs::remove_file(self.dir.join(format!("{}.lock", self.name)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore() {
        let d = std::env::temp_dir().join(format!("ses{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let t = |u: &str| SavedTab { url: u.into(), title: u.into(), ..Default::default() };
        let mk = |n: &str| {
            let mut s = Session::new(d.clone());
            s.lock.take();
            s.name = n.into();
            s.lock = try_lock(&d.join(format!("{n}.lock")));
            s
        };
        let mut a = mk("1");
        a.save(Saved { tabs: vec![t("a"), t("b")], active: 1, ..Default::default() });
        let mut b = mk("2");
        assert!(b.others() && b.take().tabs.is_empty(), "không được lấy tab của cửa sổ đang chạy");
        b.save(Saved { tabs: vec![t("c")], ..Default::default() });
        b.finish(false); // đóng một trong hai cửa sổ: bỏ luôn
        drop(a); // máy tắt đột ngột
        let c = mk("3");
        assert!(!c.others());
        let s = c.take();
        assert_eq!((s.tabs.iter().map(|t| t.url.as_str()).collect::<Vec<_>>(), s.active), (vec!["a", "b"], 1));
        assert!(c.take().tabs.is_empty());
        let _ = std::fs::remove_dir_all(d);
    }
}
