//! HTTP dùng cho việc cập nhật danh sách lọc, cài công cụ và dò link tải.
use std::io::Read;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::Agent;
use url::Url;

/// Proxy người dùng đặt trong Cài đặt; áp dụng cho mọi kết nối của chính D-Browser.
static PROXY: std::sync::OnceLock<(Option<String>, bool)> = std::sync::OnceLock::new();

/// `user`: proxy do người dùng đặt; false nghĩa là bộ DNS mã hoá nội bộ.
pub fn set_proxy(p: Option<String>, user: bool) {
    let _ = PROXY.set((p, user));
}
pub fn proxy() -> Option<&'static str> {
    PROXY.get().and_then(|p| p.0.as_deref())
}
/// Người dùng đang đi qua proxy riêng: những gì không đi được qua đó thì phải từ chối, không lén nối thẳng.
pub fn behind_proxy() -> bool {
    PROXY.get().is_some_and(|p| p.1 && p.0.is_some())
}
/// aria2 chỉ hiểu proxy HTTP.
pub fn aria2_ok() -> bool {
    proxy().is_none_or(|p| p.starts_with("http://"))
}

/// Chuẩn hoá địa chỉ proxy: "http://máy:cổng", "https://..." hoặc "socks5://...". Không nhận tài khoản nhúng trong link.
pub fn clean_proxy(s: &str) -> Option<String> {
    let s = s.trim();
    let s = if s.contains("://") { s.to_string() } else { format!("http://{s}") };
    let u = Url::parse(&s).ok()?;
    let ok = matches!(u.scheme(), "http" | "https" | "socks5") && u.username().is_empty() && u.password().is_none();
    let host = u.host_str().filter(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)))?;
    let port = u.port().or(match u.scheme() { "http" => Some(80), "https" => Some(443), _ => Some(1080) })?;
    ok.then(|| format!("{}://{host}:{port}", u.scheme()))
}

fn builder() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    let b = Agent::config_builder().tls_config(
        TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build(),
    );
    match proxy() {
        Some(p) => b.proxy(ureq::Proxy::new(p).ok()),
        None => b,
    }
}

/// Dành cho DNS mã hoá: nối thẳng, giữ kết nối, hết giờ nhanh.
pub fn dns_agent() -> Agent {
    builder().https_only(true).proxy(None).timeout_global(Some(Duration::from_secs(6))).max_idle_connections_per_host(8).build().new_agent()
}

/// Agent chỉ đi HTTPS, dùng kho chứng chỉ của hệ điều hành.
pub fn https_agent() -> Agent {
    builder()
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .build()
        .new_agent()
}

/// Dành cho gợi ý khi gõ: giữ kết nối, trả lời chậm quá thì bỏ.
pub fn quick_agent() -> Agent {
    builder().https_only(true).timeout_global(Some(Duration::from_secs(3))).max_idle_connections_per_host(2).build().new_agent()
}

pub fn get_text(a: &Agent, url: &str) -> Result<String, String> {
    a.get(url)
        .call()
        .and_then(|mut r| r.body_mut().with_config().limit(32 << 20).read_to_string())
        .map_err(|e| e.to_string())
}

/// Địa chỉ mà một trang chuyển hướng tới (không đi theo).
pub fn redirect_target(url: &str) -> Option<String> {
    let a = builder().https_only(true).max_redirects(0).max_redirects_will_error(false).timeout_global(Some(Duration::from_secs(15))).build().new_agent();
    let r = a.get(url).call().ok()?;
    r.headers().get("location").and_then(|v| v.to_str().ok()).map(str::to_string)
}

/// Tải file .torrent từ một link.
pub fn get_torrent(url: &str) -> Result<Vec<u8>, String> {
    let a = builder().timeout_global(Some(Duration::from_secs(40))).build().new_agent();
    a.get(url).call().and_then(|mut r| r.body_mut().with_config().limit(20 << 20).read_to_vec()).map_err(|e| e.to_string())
}

#[derive(Clone, Debug, Default)]
pub struct Req {
    pub url: String,
    pub user_agent: String,
    pub referer: String,
    /// Chuỗi "a=1; b=2" mà trình duyệt sẽ gửi cho đúng URL này.
    pub cookie: String,
    pub mime: String,
}

#[derive(Clone, Debug)]
pub struct Probe {
    pub url: String,
    pub cookie: String,
    pub total: u64,
    pub ranges: bool,
}

/// Dò trước link tải bằng yêu cầu 1 byte, tự đi theo chuyển hướng và BỎ cookie ngay khi
/// sang máy chủ khác. Nhờ vậy cookie đăng nhập không bao giờ lọt sang trang thứ ba
/// (aria2 thì gửi header đi theo mọi chuyển hướng).
pub fn probe(req: &Req) -> Result<Probe, String> {
    let agent = builder()
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .new_agent();
    let mut url = Url::parse(&req.url).map_err(|e| e.to_string())?;
    let mut cookie = req.cookie.clone();
    for _ in 0..8 {
        if !matches!(url.scheme(), "http" | "https") {
            return Err("giao thức không hỗ trợ".into());
        }
        let mut r = agent.get(url.as_str()).header("Range", "bytes=0-0").header("Accept", "*/*").header("Accept-Encoding", "identity");
        for (k, v) in [("User-Agent", &req.user_agent), ("Referer", &req.referer), ("Cookie", &cookie)] {
            if !v.is_empty() {
                r = r.header(k, v.as_str());
            }
        }
        let resp = r.call().map_err(|e| e.to_string())?;
        let h = |k: &str| resp.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let st = resp.status().as_u16();
        if (300..400).contains(&st) {
            let next = url.join(&h("location")).map_err(|e| e.to_string())?;
            if url.scheme() == "https" && next.scheme() != "https" {
                return Err("chuyển hướng sang kết nối không mã hoá".into());
            }
            if next.origin() != url.origin() {
                cookie.clear();
            }
            url = next;
            continue;
        }
        if st != 200 && st != 206 {
            return Err(format!("máy chủ trả về HTTP {st}"));
        }
        if h("content-type").starts_with("text/html") && !req.mime.starts_with("text/html") {
            return Err("máy chủ trả về trang web thay vì file".into());
        }
        let total = if st == 206 {
            h("content-range").rsplit('/').next().and_then(|s| s.parse().ok()).unwrap_or(0)
        } else {
            h("content-length").parse().unwrap_or(0)
        };
        return Ok(Probe { url: url.to_string(), cookie, total, ranges: st == 206 });
    }
    Err("quá nhiều lần chuyển hướng".into())
}

/// Tải một file lớn, báo tiến độ theo phần trăm.
pub fn download(a: &Agent, url: &str, out: &mut impl std::io::Write, mut on: impl FnMut(u32)) -> Result<(), String> {
    let mut resp = a.get(url).call().map_err(|e| e.to_string())?;
    let total: u64 = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut r = resp.body_mut().with_config().limit(1 << 30).reader();
    let mut buf = vec![0u8; 256 << 10];
    let (mut done, mut last) = (0u64, u32::MAX);
    loop {
        let n = r.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        let pct = if total > 0 { (done * 100 / total) as u32 } else { 0 };
        if pct != last {
            last = pct;
            on(pct);
        }
    }
    if total > 0 && done != total {
        return Err("tải bị đứt giữa chừng".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn proxies() {
        let c = |s| super::clean_proxy(s);
        assert_eq!(c(" 10.0.0.2:3128 ").unwrap(), "http://10.0.0.2:3128");
        assert_eq!(c("socks5://127.0.0.1").unwrap(), "socks5://127.0.0.1:1080");
        assert_eq!(c("https://p.vn").unwrap(), "https://p.vn:443");
        for s in ["", "ftp://a:1", "http://u:p@a:1", "a b:1", "http://a;--no-sandbox:1", "socks4://a:1"] {
            assert!(c(s).is_none(), "{s}");
        }
    }
}
