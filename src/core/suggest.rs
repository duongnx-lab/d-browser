//! Gợi ý từ khoá của công cụ tìm kiếm khi gõ. Nội dung đang gõ được gửi cho chính công cụ tìm kiếm người dùng
//! đã chọn, nên tắt được, không chạy ở cửa sổ ẩn danh, và không gửi những gì trông giống địa chỉ hay email.
use super::{net, urls, Bus, CoreEv};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

/// Địa chỉ lấy gợi ý. Cốc Cốc không công bố dịch vụ này nên không có.
fn endpoint(engine: &str) -> Option<&'static str> {
    Some(match engine {
        "google" => "https://suggestqueries.google.com/complete/search?client=firefox&ie=utf-8&oe=utf-8&hl=vi&q=",
        "duckduckgo" => "https://duckduckgo.com/ac/?type=list&q=",
        "bing" => "https://api.bing.com/osjson.aspx?query=",
        _ => return None,
    })
}

/// Có nên gửi nội dung này đi lấy gợi ý không.
pub fn allowed(q: &str) -> bool {
    let q = q.trim();
    let n = q.chars().count();
    (1..=100).contains(&n) && !q.contains("://") && !q.contains(['@', '\\', '\n']) && !(urls::address(q).is_some() && q.contains(['/', ':', '?']))
}

/// Dạng OpenSearch: ["từ đang gõ", ["gợi ý 1", "gợi ý 2"], ...]
fn parse(q: &str, body: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(body.trim_start_matches('\u{feff}')).unwrap_or_default();
    let mut out: Vec<String> = vec![];
    for s in v[1].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
        let s: String = s.chars().filter(|c| !c.is_control()).take(120).collect();
        let s = s.trim().to_string();
        if !s.is_empty() && s.to_lowercase() != q.trim().to_lowercase() && !out.contains(&s) {
            out.push(s);
        }
    }
    out.truncate(6);
    out
}

pub struct Suggester(Sender<(String, String)>);

impl Suggester {
    pub fn start(bus: Bus) -> Suggester {
        let (tx, rx) = channel::<(String, String)>();
        std::thread::spawn(move || {
            let a = net::quick_agent();
            while let Ok(mut j) = rx.recv() {
                // chờ người dùng ngừng gõ một nhịp, chỉ hỏi cho nội dung mới nhất
                loop {
                    match rx.recv_timeout(Duration::from_millis(110)) {
                        Ok(n) => j = n,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(_) => return,
                    }
                }
                let (engine, q) = j;
                let Some(base) = endpoint(&engine) else { continue };
                let u = format!("{base}{}", url::form_urlencoded::byte_serialize(q.trim().as_bytes()).collect::<String>());
                if let Ok(b) = net::get_text(&a, &u) {
                    let items = parse(&q, &b);
                    if !items.is_empty() {
                        bus.send(CoreEv::Suggest(q, items));
                    }
                }
            }
        });
        Suggester(tx)
    }
    pub fn ask(&self, engine: &str, q: &str) {
        if endpoint(engine).is_some() && allowed(q) {
            let _ = self.0.send((engine.into(), q.into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_is_sent() {
        for q in ["dự toán", "vnexpress", "vnexpress.net", "a", "giá thép hôm nay"] {
            assert!(allowed(q), "{q}");
        }
        for q in ["", "  ", "https://a.vn/x", "ten@gmail.com", "a.vn/duong-dan?ma=1", "192.168.1.1:8080", r"C:\a", &"x".repeat(101)] {
            assert!(!allowed(q), "{q}");
        }
    }
    #[test]
    fn reply() {
        assert_eq!(parse("thời", r#"["thời",["Thời","thời tiết","thời tiết hà nội","thời tiết",""],[],{"x":1}]"#), ["thời tiết", "thời tiết hà nội"]);
        assert!(parse("a", "<html>").is_empty() && parse("a", "{}").is_empty() && parse("a", r#"["a"]"#).is_empty());
        assert_eq!(parse("a", &format!("[\"a\",{}]", serde_json::json!((0..20).map(|i| format!("a{i}")).collect::<Vec<_>>()))).len(), 6);
    }
}
