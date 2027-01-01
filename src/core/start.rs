//! Trang khởi động: ảnh nền có sẵn, ảnh của người dùng và biểu tượng của dấu trang.
use super::config;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use std::collections::BTreeMap;
use std::path::PathBuf;

macro_rules! nen {
    ($($id:literal),*) => { [$(($id, include_bytes!(concat!("../../assets/nen/", $id, ".webp")) as &[u8], include_bytes!(concat!("../../assets/nen/", $id, "-nho.webp")) as &[u8])),*] };
}
/// (mã, ảnh lớn, ảnh xem trước)
pub const BUILTIN: [(&str, &[u8], &[u8]); 5] = nen!["ha-long", "dem-ha-long", "ruong-bac-thang", "doi-cat", "nui-chieu"];
const MAX_MINE: usize = 12;
const MAX_BYTES: usize = 8 << 20;

pub struct Store(pub PathBuf);

fn uri(b: &[u8]) -> String {
    let mime = if b.starts_with(b"\xff\xd8") { "image/jpeg" } else { "image/webp" };
    format!("data:{mime};base64,{}", B64.encode(b))
}
/// Chỉ nhận đúng dữ liệu WebP hoặc JPEG do khung giao diện đã vẽ lại.
fn image(data: &str) -> Option<Vec<u8>> {
    let b = B64.decode(data.strip_prefix("data:image/")?.split_once(";base64,")?.1).ok()?;
    let ok = b.len() <= MAX_BYTES && (b.starts_with(b"\xff\xd8\xff") || (b.len() > 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP"));
    ok.then_some(b)
}
fn valid(id: &str) -> bool {
    id.strip_prefix("anh-").is_some_and(|x| !x.is_empty() && x.len() < 24 && x.bytes().all(|c| c.is_ascii_hexdigit()))
}

impl Store {
    pub fn mine(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.0).into_iter().flatten().flatten().filter_map(|f| f.file_name().into_string().ok()?.strip_suffix(".img").map(str::to_string)).filter(|x| valid(x)).collect();
        v.sort();
        v
    }
    pub fn exists(&self, id: &str) -> bool {
        BUILTIN.iter().any(|b| b.0 == id) || (valid(id) && self.0.join(format!("{id}.img")).is_file())
    }
    /// Ảnh dạng data: URL để gửi vào khung giao diện.
    pub fn get(&self, id: &str, small: bool) -> Option<String> {
        if let Some(b) = BUILTIN.iter().find(|b| b.0 == id) {
            return Some(uri(if small { b.2 } else { b.1 }));
        }
        let b = valid(id).then(|| std::fs::read(self.0.join(format!("{id}{}", if small { ".nho" } else { ".img" }))).ok())??;
        Some(uri(&b))
    }
    pub fn add(&self, big: &str, small: &str) -> Result<String, String> {
        let (Some(b), Some(s)) = (image(big), image(small)) else { return Err("Không đọc được ảnh này".into()) };
        if self.mine().len() >= MAX_MINE {
            return Err("Đã đủ 12 ảnh, hãy xoá bớt trước khi thêm".into());
        }
        std::fs::create_dir_all(&self.0).map_err(|e| e.to_string())?;
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
        let id = format!("anh-{t:x}");
        config::write_atomic(&self.0.join(format!("{id}.nho")), &s).map_err(|e| e.to_string())?;
        config::write_atomic(&self.0.join(format!("{id}.img")), &b).map_err(|e| e.to_string())?;
        Ok(id)
    }
    pub fn remove(&self, id: &str) {
        if valid(id) {
            for e in ["img", "nho"] {
                let _ = std::fs::remove_file(self.0.join(format!("{id}.{e}")));
            }
        }
    }
}

/// Biểu tượng trang (tên máy chủ -> data: URL) cho những trang có trong dấu trang.
pub type Icons = BTreeMap<String, String>;

/// Nhận biểu tượng mới. Trả về true nếu có thay đổi cần ghi lại.
pub fn keep_icon(m: &mut Icons, host: &str, data: &str) -> bool {
    if host.is_empty() || !data.starts_with("data:image/") || data.len() > 24_000 || m.get(host).is_some_and(|x| x == data) || (m.len() >= 400 && !m.contains_key(host)) {
        return false;
    }
    m.insert(host.into(), data.into());
    true
}

/// Màu chủ đề hợp lệ: rỗng, một trong các mã có sẵn, hoặc "#rrggbb".
pub const ACCENTS: [&str; 12] = ["lam", "cham", "tim", "man", "sen", "do", "cam", "mat-ong", "la", "reu", "nau", "xam"];
pub fn accent_ok(s: &str) -> bool {
    s.is_empty() || ACCENTS.contains(&s) || (s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn store() {
        let d = std::env::temp_dir().join(format!("nen{}", std::process::id()));
        let s = Store(d.clone());
        assert!(BUILTIN.iter().all(|b| b.1.starts_with(b"RIFF") && b.2.len() < 20_000));
        assert!(s.get("ha-long", true).unwrap().starts_with("data:image/webp;base64,"));
        let img = uri(BUILTIN[0].2);
        let id = s.add(&img, &img).unwrap();
        assert!(s.exists(&id) && s.mine() == [id.clone()] && s.get(&id, false).unwrap() == img);
        let bad = format!("data:image/webp;base64,{}", B64.encode(b"<svg onload=alert(1)>"));
        assert!(s.add(&bad, &img).is_err());
        for x in ["../settings", "anh-", "anh-..%2f", "anh-zz", ""] {
            assert!(!s.exists(x) && s.get(x, false).is_none(), "{x}");
        }
        s.remove(&id);
        assert!(s.mine().is_empty() && std::fs::read_dir(&d).unwrap().next().is_none());
        let _ = std::fs::remove_dir_all(d);
        let mut m = Icons::new();
        assert!(keep_icon(&mut m, "a.vn", "data:image/png;base64,xx") && !keep_icon(&mut m, "a.vn", "data:image/png;base64,xx") && !keep_icon(&mut m, "b.vn", "https://x/"));
    }
}
