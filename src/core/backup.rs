//! Sao lưu dấu trang và cài đặt ra một file có mật khẩu.
//! Khoá lấy từ mật khẩu bằng Argon2id, nội dung mã hoá và chống sửa bằng XChaCha20-Poly1305.
use super::{config, keywords, marks, sidebar, start, urls, zoom};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Read, Write};

const MAGIC: &[u8; 8] = b"DBBAK\x01\r\n";
const HEAD: usize = 8 + 12 + 16 + 24;
pub const MIN_PASSWORD: usize = 8;
const MAX_FILE: usize = 160 << 20;

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Data {
    pub at: u64,
    pub settings: Value,
    pub marks: Vec<marks::Bookmark>,
    pub zoom: BTreeMap<String, f64>,
    pub icons: start::Icons,
    pub notes: Vec<super::notes::Note>,
    pub spaces: super::spaces::Book,
    /// (mã, ảnh lớn, ảnh nhỏ) dạng data: URL
    pub images: Vec<(String, String, String)>,
}

/// Những mục gắn với riêng máy này hoặc ảnh hưởng tới an toàn thì không đem theo.
const LOCAL: [&str; 15] = ["dev", "place", "sites", "trusted", "lock", "lock_after", "lock_hello", "net_mode", "doh", "doh_port", "proxy", "download_dir", "size", "maximized", "rev"];

pub fn portable(s: &config::Settings) -> Value {
    let mut v = serde_json::to_value(s).unwrap_or_default();
    if let Some(m) = v.as_object_mut() {
        LOCAL.iter().for_each(|k| {
            m.remove(*k);
        });
    }
    v
}

/// Trộn cài đặt trong bản sao lưu vào cài đặt hiện tại. Giá trị lạ thì giữ cái đang có.
pub fn apply(cur: &config::Settings, saved: &Value) -> config::Settings {
    let mut v = serde_json::to_value(cur).unwrap_or_default();
    let (Some(m), Some(n)) = (v.as_object_mut(), saved.as_object()) else { return cur.clone() };
    for (k, x) in n {
        if m.contains_key(k) && !LOCAL.contains(&k.as_str()) {
            let old = m.insert(k.clone(), x.clone());
            // từng mục một: mục nào sai kiểu dữ liệu thì bỏ riêng mục đó
            if serde_json::from_value::<config::Settings>(Value::Object(m.clone())).is_err() {
                m.insert(k.clone(), old.unwrap_or_default());
            }
        }
    }
    let mut s: config::Settings = serde_json::from_value(v).unwrap_or_else(|_| cur.clone());
    let one = |v: &mut String, ok: &[&str], d: &str| {
        if !ok.contains(&v.as_str()) {
            *v = d.into();
        }
    };
    one(&mut s.engine, &urls::ENGINES.map(|e| e.0), &cur.engine);
    one(&mut s.theme, &["system", "light", "dark"], &cur.theme);
    if !start::accent_ok(&s.accent) {
        s.accent = cur.accent.clone();
    }
    one(&mut s.ui, &["vi", "en"], &cur.ui);
    one(&mut s.startup, &["restore", "start", "home"], &cur.startup);
    one(&mut s.tabs_at, &["top", "side", "icons"], &cur.tabs_at);
    if !s.home_url.is_empty() && !urls::is_web(&s.home_url) {
        s.home_url.clear();
    }
    s.connections = s.connections.clamp(1, 16);
    s.sleep = s.sleep.min(1440);
    s.side_w = s.side_w.clamp(sidebar::WIDTH.0, sidebar::WIDTH.1);
    s.side = s.side.iter().filter_map(|i| sidebar::clean(&i.name, &i.url).map(|x| sidebar::Item { zoom: zoom::clamp(i.zoom), ..x })).take(sidebar::MAX).collect();
    s.zoom = zoom::clamp(s.zoom);
    s.keywords = s.keywords.iter().filter_map(|k| keywords::clean(&k.key, &k.name, &k.url)).take(keywords::MAX).collect();
    s
}

fn cipher(password: &str, salt: &[u8], (m, t, p): (u32, u32, u32)) -> Result<XChaCha20Poly1305, String> {
    let mut key = [0u8; 32];
    let par = Params::new(m, t, p, Some(32)).map_err(|e| e.to_string())?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, par).hash_password_into(password.as_bytes(), salt, &mut key).map_err(|e| e.to_string())?;
    XChaCha20Poly1305::new_from_slice(&key).map_err(|e| e.to_string())
}

pub fn seal(d: &Data, password: &str) -> Result<Vec<u8>, String> {
    let cost = (64 * 1024u32, 3u32, 1u32);
    let mut out = MAGIC.to_vec();
    for x in [cost.0, cost.1, cost.2] {
        out.extend(x.to_le_bytes());
    }
    let mut rnd = [0u8; 40];
    getrandom::fill(&mut rnd).map_err(|e| e.to_string())?;
    out.extend(rnd);
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    z.write_all(&serde_json::to_vec(d).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let body = z.finish().map_err(|e| e.to_string())?;
    let sealed = cipher(password, &rnd[..16], cost)?.encrypt(XNonce::from_slice(&rnd[16..]), Payload { msg: &body, aad: &out }).map_err(|e| e.to_string())?;
    out.extend(sealed);
    Ok(out)
}

pub fn is_backup(b: &[u8]) -> bool {
    b.len() > HEAD && b.len() <= MAX_FILE && b.starts_with(MAGIC)
}

pub fn open(b: &[u8], password: &str) -> Result<Data, String> {
    let bad = || "File này không phải bản sao lưu của D-Browser".to_string();
    if !is_backup(b) {
        return Err(bad());
    }
    let n = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    let cost = (n(8), n(12), n(16));
    // file lạ không được bắt máy tốn quá nhiều RAM hay thời gian
    if cost.0 > 256 * 1024 || cost.1 > 10 || cost.2 > 4 {
        return Err(bad());
    }
    let (head, body) = b.split_at(HEAD);
    let z = cipher(password, &head[20..36], cost)?.decrypt(XNonce::from_slice(&head[36..60]), Payload { msg: body, aad: head }).map_err(|_| "Sai mật khẩu, hoặc file đã bị hỏng".to_string())?;
    let mut raw = vec![];
    flate2::read::ZlibDecoder::new(&z[..]).take(400 << 20).read_to_end(&mut raw).map_err(|_| bad())?;
    let mut d: Data = serde_json::from_slice(&raw).map_err(|_| bad())?;
    d.marks.retain(|m| urls::is_web(&m.url));
    d.spaces = super::spaces::tidy(d.spaces);
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let mut s = config::Settings { theme: "dark".into(), home_url: "https://a.vn/".into(), lock: "$argon2id$bimat".into(), proxy: "http://1.2.3.4:1".into(), zoom: 1.25, ..Default::default() };
        s.keywords.push(keywords::Keyword { key: "bad".into(), name: "x".into(), url: "javascript:%s".into() });
        let m = |u: &str| marks::Bookmark { title: "Tên có dấu".into(), url: u.into(), folder: "Việc/Con".into() };
        let d = Data { at: 5, settings: portable(&s), marks: vec![m("https://a.vn/"), m("javascript:1")], ..Default::default() };
        assert!(!d.settings.to_string().contains("bimat") && !d.settings.to_string().contains("1.2.3.4"));
        let f = seal(&d, "mật khẩu dài").unwrap();
        assert!(!f.windows(4).any(|w| w == b"a.vn"));
        let r = open(&f, "mật khẩu dài").unwrap();
        assert_eq!((r.at, r.marks), (5, vec![m("https://a.vn/")]));
        assert!(open(&f, "mật khẩu sai").err().unwrap().starts_with("Sai mật khẩu"));
        // sửa bất kỳ byte nào, kể cả phần đầu, đều bị phát hiện
        for i in [21, 40, HEAD + 3, f.len() - 1] {
            let mut g = f.clone();
            g[i] ^= 1;
            assert!(open(&g, "mật khẩu dài").is_err(), "byte {i}");
        }
        let mut g = f.clone();
        g[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(open(&g, "x").is_err() && open(b"abc", "x").is_err());

        let cur = config::Settings { proxy: "http://nha:1".into(), lock: "cua-toi".into(), download_dir: "D:/Tai".into(), ..Default::default() };
        let n = apply(&cur, &r.settings);
        assert_eq!((n.theme.as_str(), n.zoom, n.home_url.as_str()), ("dark", 1.25, "https://a.vn/"));
        assert_eq!((n.proxy.as_str(), n.lock.as_str(), n.download_dir.as_str()), ("http://nha:1", "cua-toi", "D:/Tai"));
        assert_eq!(n.keywords, keywords::defaults());
        // bản sao lưu bị chế: không đụng được proxy, khoá; mục sai kiểu bị bỏ
        let n = apply(&cur, &serde_json::json!({"proxy": "http://xau:1", "net_mode": "proxy", "lock": "", "theme": "la", "sleep": "abc", "home_url": "file:///c:/x", "history": false, "la": 1}));
        assert_eq!((n.proxy.as_str(), n.net_mode.as_str(), n.lock.as_str(), n.theme.as_str(), n.sleep, n.home_url.as_str(), n.history), ("http://nha:1", "system", "cua-toi", "system", 60, "", false));
    }
}
