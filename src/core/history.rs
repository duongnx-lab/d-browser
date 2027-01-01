//! Lịch sử duyệt web: file văn bản chỉ ghi nối thêm (nhiều cửa sổ cùng ghi được), tìm không cần gõ dấu.
use super::shield::now;
use serde::Serialize;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use unicode_normalization::UnicodeNormalization;

const KEEP: u64 = 180 * 86_400;
const MAX: usize = 60_000;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Visit {
    pub t: u64,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hit {
    pub url: String,
    pub title: String,
    /// "mark" | "tab" | "hist"
    pub kind: &'static str,
}

/// Bỏ dấu tiếng Việt và chữ hoa: "Đường Số Một" -> "duong so mot".
pub fn fold(s: &str) -> String {
    s.nfd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'đ' { 'd' } else { c })
        .collect()
}

#[derive(Default)]
pub struct History {
    path: PathBuf,
    items: Vec<Visit>,
}

fn clean(s: &str, n: usize) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(n).collect()
}
fn line(v: &Visit) -> String {
    format!("{}\t{}\t{}\n", v.t, v.url, v.title)
}

impl History {
    pub fn open(path: PathBuf) -> Self {
        let text = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let total = text.lines().count();
        let old = now().saturating_sub(KEEP);
        let mut items: Vec<Visit> = text
            .lines()
            .filter_map(|l| {
                let mut p = l.splitn(3, '\t');
                Some(Visit { t: p.next()?.parse().ok()?, url: p.next()?.to_string(), title: p.next().unwrap_or("").to_string() })
            })
            .filter(|v| v.t >= old)
            .collect();
        items.sort_by_key(|v| v.t);
        if items.len() > MAX {
            items.drain(..items.len() - MAX);
        }
        let h = History { path, items };
        // dọn bớt khi file đã phình ra đáng kể
        if total > h.items.len() + 2000 {
            h.rewrite();
        }
        h
    }

    fn rewrite(&self) {
        let s: String = self.items.iter().map(line).collect();
        let _ = super::config::write_atomic(&self.path, s.as_bytes());
    }

    pub fn add(&mut self, url: &str, title: &str) {
        let v = Visit { t: now(), url: clean(url, 2000), title: clean(title, 200) };
        // tải lại cùng một trang thì chỉ ghi một lần
        if self.items.last().is_some_and(|l| l.url == v.url && v.t - l.t.min(v.t) < 300) {
            return;
        }
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(mut f) = std::fs::File::options().create(true).append(true).open(&self.path) {
            let _ = f.write_all(line(&v).as_bytes());
        }
        self.items.push(v);
    }

    /// Mới nhất trước. `q` rỗng nghĩa là liệt kê tất cả.
    pub fn search(&self, q: &str, skip: usize, limit: usize) -> Vec<Visit> {
        let words: Vec<String> = fold(q).split_whitespace().map(str::to_string).collect();
        self.items
            .iter()
            .rev()
            .filter(|v| {
                words.is_empty() || {
                    let hay = fold(&format!("{} {}", v.title, v.url));
                    words.iter().all(|w| hay.contains(w.as_str()))
                }
            })
            .skip(skip)
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn delete(&mut self, url: &str, t: u64) {
        self.items.retain(|v| !(v.t == t && v.url == url));
        self.rewrite();
    }

    /// Xoá mọi lượt truy cập từ thời điểm `since` tới nay (0 = tất cả).
    pub fn clear(&mut self, since: u64) {
        self.items.retain(|v| v.t < since);
        if self.items.is_empty() {
            let _ = std::fs::remove_file(&self.path);
        } else {
            self.rewrite();
        }
    }

    /// Gợi ý khi gõ địa chỉ: ưu tiên khớp đầu tên miền, trang vào nhiều, vào gần đây, dấu trang và tab đang mở.
    pub fn suggest(&self, q: &str, marks: &[(String, String)], tabs: &[(String, String)], limit: usize) -> Vec<Hit> {
        let words: Vec<String> = fold(q).split_whitespace().map(str::to_string).collect();
        if words.is_empty() {
            return vec![];
        }
        struct Agg<'a> {
            title: &'a str,
            n: f64,
            kind: &'static str,
        }
        let t = now();
        let mut m: HashMap<&str, Agg> = HashMap::new();
        for v in &self.items {
            let days = t.saturating_sub(v.t) as f64 / 86_400.0;
            let e = m.entry(&v.url).or_insert(Agg { title: &v.title, n: 0.0, kind: "hist" });
            e.n += 1.0 / (1.0 + days / 7.0);
            if !v.title.is_empty() {
                e.title = &v.title;
            }
        }
        for (kind, list, bonus) in [("mark", marks, 3.0), ("tab", tabs, 1.0)] {
            for (url, title) in list {
                let e = m.entry(url).or_insert(Agg { title, n: 0.0, kind });
                e.n += bonus;
                e.kind = kind;
            }
        }
        let mut v: Vec<(f64, Hit)> = m
            .into_iter()
            .filter_map(|(url, a)| {
                let bare = fold(url.split_once("://").map(|x| x.1).unwrap_or(url));
                let bare = bare.strip_prefix("www.").unwrap_or(&bare);
                let title = fold(a.title);
                let mut score = (1.0 + a.n).ln() * 4.0;
                for w in &words {
                    let in_url = bare.contains(w.as_str());
                    let in_title = title.contains(w.as_str());
                    if !in_url && !in_title {
                        return None;
                    }
                    if bare.starts_with(w.as_str()) {
                        score += 12.0;
                    } else if title.split(|c: char| !c.is_alphanumeric()).any(|x| x.starts_with(w.as_str())) {
                        score += 5.0;
                    }
                }
                // trang gốc của site đáng đề xuất hơn trang con dài
                score -= bare.trim_end_matches('/').matches('/').count() as f64 * 0.8 + bare.len() as f64 / 120.0;
                Some((score, Hit { url: url.into(), title: a.title.into(), kind: a.kind }))
            })
            .collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.url.cmp(&b.1.url)));
        v.into_iter().take(limit).map(|x| x.1).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all() {
        assert_eq!(fold("Đường Số Một – ỨNG DỤNG"), "duong so mot – ung dung");
        let p = std::env::temp_dir().join(format!("h{}.tsv", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let mut h = History::open(p.clone());
        h.add("https://vnexpress.net/thoi-su/bai-1.html", "Bài báo về đường bộ");
        h.add("https://vnexpress.net/", "VnExpress");
        h.add("https://vnexpress.net/", "VnExpress"); // tải lại
        h.add("https://dantri.com.vn/", "Dân trí\tcó tab");
        h.add("https://github.com/rust", "Rust");
        assert_eq!(h.search("", 0, 10).len(), 4);
        assert_eq!(h.search("duong bo", 0, 10)[0].url, "https://vnexpress.net/thoi-su/bai-1.html");
        assert_eq!(h.search("", 1, 1)[0].url, "https://dantri.com.vn/");
        // cửa sổ khác ghi chen vào cùng file
        let mut h2 = History::open(p.clone());
        h2.add("https://a.vn/", "A");
        h.add("https://b.vn/", "B");
        let mut h = History::open(p.clone());
        assert_eq!(h.search("", 0, 99).len(), 6);
        assert_eq!(h.search("dan tri", 0, 9)[0].title, "Dân trí có tab");
        let s = h.suggest("vn", &[("https://vnedu.vn/".into(), "VnEdu".into())], &[], 5);
        assert!(s[0].url == "https://vnedu.vn/" || s[0].url == "https://vnexpress.net/", "{s:?}");
        assert!(s.iter().any(|x| x.kind == "mark"));
        assert_eq!(h.suggest("dan", &[], &[], 5)[0].url, "https://dantri.com.vn/");
        assert!(h.suggest("  ", &[], &[], 5).is_empty() && h.suggest("khongco", &[], &[], 5).is_empty());
        let v = h.search("rust", 0, 1).remove(0);
        h.delete(&v.url, v.t);
        assert!(History::open(p.clone()).search("rust", 0, 1).is_empty());
        h.clear(0);
        assert!(!p.exists());
        // file hỏng không làm sập
        std::fs::write(&p, b"abc\n\xff\xfe\t\n12\n99999999999\thttps://x.vn/\tX\n").unwrap();
        assert_eq!(History::open(p.clone()).search("", 0, 9).len(), 1);
        let _ = std::fs::remove_file(p);
    }
    #[test]
    fn fast() {
        let mut h = History::default();
        let t = now();
        h.items = (0..MAX as u64).map(|i| Visit { t: t - i * 60, url: format!("https://trang{}.vn/bai-viet/{i}", i % 900), title: format!("Tiêu đề bài viết số {i}") }).rev().collect();
        let s = std::time::Instant::now();
        assert_eq!(h.suggest("trang5", &[], &[], 8).len(), 8);
        eprintln!("gợi ý trên {MAX} mục: {:?}", s.elapsed());
        assert!(s.elapsed().as_millis() < 400);
    }
}
