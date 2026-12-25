//! Xử lý địa chỉ: phân biệt URL với từ khoá tìm kiếm, ưu tiên HTTPS, làm sạch tên file.
use url::{Host, Url};

pub const ENGINES: [(&str, &str, &str); 4] = [
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q="),
    ("google", "Google", "https://www.google.com/search?q="),
    ("bing", "Bing", "https://www.bing.com/search?q="),
    ("coccoc", "Cốc Cốc", "https://coccoc.com/search?query="),
];

fn search(q: &str, engine: &str) -> String {
    let base = ENGINES.iter().find(|e| e.0 == engine).unwrap_or(&ENGINES[0]).2;
    format!("{base}{}", url::form_urlencoded::byte_serialize(q.as_bytes()).collect::<String>())
}

/// Biến nội dung gõ ở thanh địa chỉ thành URL http/https. Mọi giao thức khác
/// (javascript:, data:, file:, ...) đều bị coi là từ khoá tìm kiếm.
pub fn resolve(input: &str, engine: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(match Url::parse(s) {
            Ok(u) if u.host().is_some() => u.to_string(),
            _ => search(s, engine),
        });
    }
    if !s.contains(char::is_whitespace) {
        let head = s.split(['/', '?', '#']).next().unwrap_or("");
        // "user@host" gõ tay hầu như luôn là email hoặc mánh lừa đảo -> tìm kiếm
        if !head.contains('@') {
            if let Ok(u) = Url::parse(&format!("https://{s}")) {
                let host_ok = match u.host() {
                    Some(Host::Domain(d)) => {
                        d == "localhost"
                            || d.rsplit_once('.').is_some_and(|(a, tld)| {
                                !a.is_empty()
                                    && tld.len() >= 2
                                    && (tld.starts_with("xn--") || tld.chars().all(|c| c.is_ascii_alphabetic()))
                            })
                    }
                    // "3.5" cũng phân tích được thành IPv4 -> chỉ nhận khi gõ đủ 4 số
                    Some(Host::Ipv4(_)) => head.split(':').next().unwrap_or("").split('.').count() == 4,
                    Some(Host::Ipv6(_)) => true,
                    None => false,
                };
                if host_ok {
                    return Some(if is_local(&u) { format!("http://{s}") } else { u.to_string() });
                }
            }
        }
    }
    Some(search(s, engine))
}

/// Máy nội bộ (localhost, IP riêng, .local) thường không có HTTPS nên được bỏ qua khi nâng cấp.
pub fn is_local(u: &Url) -> bool {
    match u.host() {
        Some(Host::Domain(d)) => {
            d == "localhost" || d.ends_with(".localhost") || d.ends_with(".local") || !d.contains('.')
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00 || (ip.segments()[0] & 0xffc0) == 0xfe80
        }
        None => false,
    }
}

/// `Some(https_url)` nếu URL http:// này nên được nâng cấp.
pub fn upgrade(u: &str) -> Option<String> {
    let mut p = Url::parse(u).ok()?;
    if p.scheme() != "http" || is_local(&p) || p.port().is_some() {
        return None;
    }
    p.set_scheme("https").ok()?;
    Some(p.to_string())
}

pub fn host(u: &str) -> String {
    Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

pub fn is_web(u: &str) -> bool {
    Url::parse(u).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
}

/// Link magnet hợp lệ: phải có mã BitTorrent (btih).
pub fn is_magnet(u: &str) -> bool {
    u.len() < 16_384 && u.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("magnet:?")) && u.to_ascii_lowercase().contains("xt=urn:btih:")
}

pub fn magnet_name(u: &str) -> String {
    url::form_urlencoded::parse(u.get(8..).unwrap_or("").as_bytes())
        .find(|(k, _)| k == "dn")
        .map(|(_, v)| safe_name(&v))
        .unwrap_or_else(|| "Torrent".into())
}

/// Làm sạch tên file do trang web đề nghị: chặn đường dẫn, ký tự điều khiển,
/// ký tự đảo chiều (dùng để giả đuôi file) và tên thiết bị dành riêng của Windows.
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| if "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let mut n = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    let stem = n.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let dev = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if dev {
        n.insert(0, '_');
    }
    if n.is_empty() {
        n = "download".into();
    }
    if n.chars().count() > 180 {
        let ext: String = match n.rfind('.') {
            Some(i) if n.len() - i <= 12 => n[i..].to_string(),
            _ => String::new(),
        };
        n = n.chars().take(180 - ext.chars().count()).collect::<String>() + &ext;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn omnibox() {
        let r = |s| resolve(s, "duckduckgo").unwrap();
        assert_eq!(r("vnexpress.net"), "https://vnexpress.net/");
        assert_eq!(r("http://a.vn/x"), "http://a.vn/x");
        assert_eq!(r("localhost:3000/a"), "http://localhost:3000/a");
        assert_eq!(r("192.168.1.1"), "http://192.168.1.1");
        for s in ["javascript:alert(1)", "data:text/html,x", "file:///c:/x", "thời tiết hôm nay", "3.5", "a@b.com", "rust"] {
            assert!(r(s).starts_with("https://duckduckgo.com/?q="), "{s} -> {}", r(s));
        }
        assert!(resolve("x y", "google").unwrap().starts_with("https://www.google.com/search?q=x+y"));
        assert!(resolve("  ", "google").is_none());
    }
    #[test]
    fn https_first() {
        assert_eq!(upgrade("http://a.vn/x?y=1").unwrap(), "https://a.vn/x?y=1");
        for s in ["https://a.vn", "http://localhost/", "http://10.0.0.1/", "http://nas.local/", "http://a.vn:8080/", "about:blank"] {
            assert!(upgrade(s).is_none(), "{s}");
        }
    }
    #[test]
    fn magnets() {
        assert!(is_magnet("magnet:?xt=urn:btih:abc&dn=x") && !is_magnet("magnet:?dn=x") && !is_magnet("http://a/?xt=urn:btih:") && !is_magnet("é"));
        assert_eq!(magnet_name("magnet:?xt=urn:btih:abc&dn=Phim+hay%2F2026"), "2026");
        assert_eq!(magnet_name("magnet:?xt=urn:btih:abc"), "Torrent");
    }
    #[test]
    fn names() {
        assert_eq!(safe_name("..\\..\\Windows\\a.exe"), "a.exe");
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("anh\u{202e}gpj.exe"), "anhgpj.exe");
        assert_eq!(safe_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_name("a.txt. . "), "a.txt");
        assert_eq!(safe_name("a:b.txt"), "a_b.txt");
        assert_eq!(safe_name(".."), "download");
        assert_eq!(safe_name("Báo cáo quý 4.pdf"), "Báo cáo quý 4.pdf");
        assert!(safe_name(&("đ".repeat(400) + ".pdf")).ends_with(".pdf"));
    }
}
