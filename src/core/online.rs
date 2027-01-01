//! Tra cứu file tải về với dịch vụ quét virus online. Chỉ gửi mã băm SHA-256 (dấu vân tay) của file, không bao giờ
//! gửi nội dung hay tên file: các dịch vụ này chia sẻ file nhận được cho bên thứ ba, không hợp với hồ sơ công việc.
//!
//! - VirusTotal (hơn 70 phần mềm diệt virus): cần khoá API miễn phí của chính người dùng.
//! - Team Cymru Malware Hash Registry (hơn 30 phần mềm): không cần khoá, hỏi qua DNS trên HTTPS.
use super::{net, Bus, CoreEv};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Online {
    #[default]
    No,
    Running,
    /// VirusTotal: bao nhiêu phần mềm báo độc trên tổng số.
    Total { hits: u32, all: u32 },
    /// Team Cymru: phần trăm phần mềm báo độc.
    Rate(u32),
    /// Dịch vụ chưa từng thấy file này, hoặc không có trong danh sách mã độc.
    New,
    Failed,
}

impl Online {
    pub fn bad(&self) -> bool {
        matches!(self, Online::Total { hits, .. } if *hits >= 3) || matches!(self, Online::Rate(p) if *p >= 10)
    }
    pub fn json(&self) -> Value {
        let (st, n, all) = match self {
            Online::No => ("", 0, 0),
            Online::Running => ("run", 0, 0),
            Online::Total { hits, all } => ("vt", *hits, *all),
            Online::Rate(p) => ("mhr", *p, 100),
            Online::New => ("new", 0, 0),
            Online::Failed => ("fail", 0, 0),
        };
        serde_json::json!({"st": st, "n": n, "all": all, "bad": self.bad()})
    }
}

pub fn valid_key(k: &str) -> bool {
    k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn hash(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).ok()?;
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Đọc báo cáo của VirusTotal.
fn parse_vt(v: &Value) -> Option<Online> {
    let s = v["data"]["attributes"]["last_analysis_stats"].as_object()?;
    let n = |k: &str| s.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as u32;
    let all = n("malicious") + n("suspicious") + n("undetected") + n("harmless");
    (all > 0).then(|| Online::Total { hits: n("malicious"), all })
}

/// Đọc trả lời DNS dạng JSON. Bản ghi TXT có dạng "giờ-quét phần-trăm".
fn parse_dns(v: &Value) -> Option<Online> {
    match v["Status"].as_u64()? {
        3 => Some(Online::New),
        0 => {
            let a = v["Answer"].as_array().into_iter().flatten().filter(|x| x["type"] == 16).find_map(|x| {
                let t = x["data"].as_str()?.trim_matches('"').to_string();
                let (_, p) = t.split_once(' ')?;
                p.trim().parse::<u32>().ok()
            });
            Some(a.map_or(Online::New, |p| Online::Rate(p.min(100))))
        }
        _ => None,
    }
}

fn virustotal(a: &ureq::Agent, sha: &str, key: &str) -> Option<Online> {
    match a.get(format!("https://www.virustotal.com/api/v3/files/{sha}")).header("x-apikey", key).call() {
        Ok(mut r) => parse_vt(&serde_json::from_str(&r.body_mut().with_config().limit(8 << 20).read_to_string().ok()?).ok()?),
        Err(ureq::Error::StatusCode(404)) => Some(Online::New),
        Err(_) => None,
    }
}

fn cymru(a: &ureq::Agent, sha: &str) -> Option<Online> {
    // nhãn DNS dài tối đa 63 ký tự nên mã băm được chia đôi
    let name = format!("{}.{}.hash.cymru.com", &sha[..32], &sha[32..]);
    [format!("https://cloudflare-dns.com/dns-query?type=TXT&name={name}"), format!("https://dns.google/resolve?type=TXT&name={name}")].iter().find_map(|u| {
        let t = a.get(u).header("accept", "application/dns-json").call().ok()?.body_mut().read_to_string().ok()?;
        parse_dns(&serde_json::from_str(&t).ok()?)
    })
}

/// Hỏi VirusTotal trước nếu có khoá; không có, hết lượt hoặc chưa biết file thì hỏi Team Cymru.
pub fn lookup(a: &ureq::Agent, sha: &str, key: &str) -> Online {
    let vt = if valid_key(key) { virustotal(a, sha, key) } else { None };
    match vt {
        Some(Online::New) | None => match (cymru(a, sha), vt) {
            (Some(r), _) => r,
            (None, Some(r)) => r,
            (None, None) => Online::Failed,
        },
        Some(r) => r,
    }
}

pub struct Checker {
    tx: Sender<(u32, PathBuf)>,
    key: Arc<Mutex<String>>,
}

impl Checker {
    pub fn start(bus: Bus, key: String) -> Checker {
        let (tx, rx) = channel::<(u32, PathBuf)>();
        let key = Arc::new(Mutex::new(key));
        let k = key.clone();
        std::thread::spawn(move || {
            let a = net::https_agent();
            let mut used: VecDeque<Instant> = VecDeque::new();
            for (id, path) in rx {
                let Some(sha) = hash(&path) else {
                    bus.send(CoreEv::Online(id, String::new(), Online::Failed));
                    continue;
                };
                let mut key = k.lock().map(|k| k.clone()).unwrap_or_default();
                // khoá miễn phí của VirusTotal cho 4 lượt mỗi phút; quá thì chỉ hỏi Team Cymru
                used.retain(|t| t.elapsed() < Duration::from_secs(61));
                if used.len() >= 4 {
                    key.clear();
                } else if !key.is_empty() {
                    used.push_back(Instant::now());
                }
                let r = lookup(&a, &sha, &key);
                bus.send(CoreEv::Online(id, sha, r));
            }
        });
        Checker { tx, key }
    }
    pub fn add(&self, id: u32, path: PathBuf) {
        let _ = self.tx.send((id, path));
    }
    pub fn set_key(&self, k: &str) {
        if let Ok(mut x) = self.key.lock() {
            *x = k.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn replies() {
        let vt = |m: u32| parse_vt(&json!({"data":{"attributes":{"last_analysis_stats":{"malicious":m,"suspicious":0,"undetected":70-m,"harmless":0,"timeout":3}}}})).unwrap();
        assert_eq!(vt(0), Online::Total { hits: 0, all: 70 });
        assert!(!vt(0).bad() && !vt(2).bad() && vt(3).bad() && vt(60).bad());
        assert_eq!(parse_vt(&json!({"error":{"code":"x"}})), None);
        let dns = |s: &str| parse_dns(&serde_json::from_str(s).unwrap());
        assert_eq!(dns(r#"{"Status":3}"#), Some(Online::New));
        assert_eq!(dns(r#"{"Status":0,"Answer":[{"name":"x","type":16,"TTL":1,"data":"\"1611956489 28\""}]}"#), Some(Online::Rate(28)));
        // nhà mạng chuyển hướng tên miền không tồn tại sang trang quảng cáo: không được coi là mã độc
        assert_eq!(dns(r#"{"Status":0,"Answer":[{"name":"x","type":1,"data":"203.0.113.9"}]}"#), Some(Online::New));
        assert_eq!(dns(r#"{"Status":2}"#), None);
        assert!(Online::Rate(28).bad() && !Online::Rate(5).bad() && !Online::New.bad() && !Online::Failed.bad());
    }
    #[test]
    fn hashing() {
        let p = std::env::temp_dir().join(format!("dbhash-{}", std::process::id()));
        std::fs::write(&p, "abc").unwrap();
        assert_eq!(hash(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(&p);
        assert_eq!(hash(&p), None);
        assert!(valid_key(&"a1".repeat(32)) && !valid_key("abc") && !valid_key(&"z".repeat(64)));
    }
}
