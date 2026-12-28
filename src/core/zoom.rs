//! Mức thu phóng, nhớ riêng cho từng trang.
use super::config;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Các nấc giống Chrome.
pub const STEPS: [f64; 17] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];

pub fn clamp(f: f64) -> f64 {
    if f.is_finite() { ((f * 100.0).round() / 100.0).clamp(STEPS[0], STEPS[16]) } else { 1.0 }
}
/// Nấc kế tiếp theo hướng `up`, kể cả khi mức hiện tại nằm giữa hai nấc (do lăn chuột).
pub fn step(f: f64, up: bool) -> f64 {
    let e = 0.005;
    if up { STEPS.into_iter().find(|s| *s > f + e).unwrap_or(STEPS[16]) } else { STEPS.into_iter().rev().find(|s| *s < f - e).unwrap_or(STEPS[0]) }
}

#[derive(Default)]
pub struct Zooms {
    sites: BTreeMap<String, f64>,
    /// None: cửa sổ ẩn danh, chỉ nhớ trong bộ nhớ.
    file: Option<PathBuf>,
}

impl Zooms {
    pub fn open(file: PathBuf, private: bool) -> Self {
        let sites = if private { BTreeMap::new() } else { config::load(&file) };
        Zooms { sites, file: (!private).then_some(file) }
    }
    pub fn get(&self, host: &str, default: f64) -> f64 {
        self.sites.get(host).copied().map(clamp).unwrap_or(default)
    }
    pub fn len(&self) -> usize {
        self.sites.len()
    }
    /// Đúng bằng mức mặc định thì khỏi nhớ. Đọc lại file trước khi ghi vì cửa sổ khác có thể vừa sửa.
    pub fn set(&mut self, host: &str, f: f64, default: f64) {
        if host.is_empty() {
            return;
        }
        if let Some(p) = &self.file {
            self.sites = config::load(p);
        }
        if (f - default).abs() < 0.005 {
            self.sites.remove(host);
        } else {
            self.sites.insert(host.into(), clamp(f));
        }
        self.save();
    }
    pub fn clear(&mut self) {
        self.sites.clear();
        self.save();
    }
    fn save(&self) {
        if let Some(p) = &self.file {
            let _ = config::save(p, &self.sites);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steps_and_memory() {
        assert_eq!((step(1.0, true), step(1.0, false), step(1.05, true), step(1.05, false)), (1.1, 0.9, 1.1, 1.0));
        assert_eq!((step(5.0, true), step(0.25, false), clamp(f64::NAN), clamp(99.0)), (5.0, 0.25, 1.0, 5.0));
        let f = std::env::temp_dir().join(format!("zoom{}.json", std::process::id()));
        let (mut a, mut b) = (Zooms::open(f.clone(), false), Zooms::open(f.clone(), false));
        a.set("a.vn", 1.5, 1.0);
        b.set("b.vn", 0.8, 1.0); // cửa sổ khác không được ghi đè mất a.vn
        let c = Zooms::open(f.clone(), false);
        assert_eq!((c.get("a.vn", 1.0), c.get("b.vn", 1.0), c.get("c.vn", 1.25)), (1.5, 0.8, 1.25));
        a.set("a.vn", 1.0, 1.0);
        assert_eq!(Zooms::open(f.clone(), false).len(), 1);
        let mut p = Zooms::open(f.clone(), true);
        p.set("rieng.vn", 2.0, 1.0);
        assert_eq!((p.get("rieng.vn", 1.0), Zooms::open(f.clone(), false).get("rieng.vn", 1.0)), (2.0, 1.0));
        let _ = std::fs::remove_file(f);
    }
}
