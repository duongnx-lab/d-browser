//! Thiết lập mạng lúc khởi động. Mọi cửa sổ dùng chung một hồ sơ WebView2 nên phải chạy với tham số
//! giống hệt nhau: cửa sổ đầu tiên quyết định và ghi lại, các cửa sổ mở sau dùng theo.
use super::{config, doh, net};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Launch {
    pub args: String,
    /// (cổng, nhà cung cấp) khi dùng DNS mã hoá.
    pub doh: Option<(u16, String)>,
    pub proxy: Option<String>,
    /// Ngôn ngữ của WebView2 (menu chuột phải, trang báo lỗi, ngôn ngữ gửi cho trang web).
    pub lang: String,
}

impl Launch {
    pub fn lang(&self) -> &'static str {
        if self.lang == "en" { "en-US" } else { "vi" }
    }
    pub fn same_net(&self, o: &Launch) -> bool {
        self.args == o.args && self.doh == o.doh && self.proxy == o.proxy
    }
}

/// Máy trong mạng nhà không đi qua proxy.
const BYPASS: &str = "<local>;*.local;10.0.0.0/8;172.16.0.0/12;192.168.0.0/16;169.254.0.0/16";

pub fn plan(c: &config::Settings) -> Launch {
    Launch { lang: c.ui.clone(), ..network(c) }
}

fn network(c: &config::Settings) -> Launch {
    let rtc = |p: &str| format!("--force-webrtc-ip-handling-policy={p}");
    match c.net_mode.as_str() {
        "doh" if c.doh_port > 0 => Launch {
            args: format!("{} --proxy-server=http://127.0.0.1:{} --proxy-bypass-list={BYPASS}", rtc("default_public_interface_only"), c.doh_port),
            doh: Some((c.doh_port, c.doh.clone())),
            ..Default::default()
        },
        "proxy" if net::clean_proxy(&c.proxy).is_some() => {
            let p = net::clean_proxy(&c.proxy).unwrap();
            // không cho WebRTC gửi UDP vòng qua proxy, nếu không sẽ lộ IP thật
            Launch { args: format!("{} --proxy-server={p} --proxy-bypass-list={BYPASS}", rtc("disable_non_proxied_udp")), proxy: Some(p), ..Default::default() }
        }
        _ => Launch { args: rtc("default_public_interface_only"), ..Default::default() },
    }
}

/// `others`: đang có cửa sổ D-Browser khác chạy.
pub fn decide(file: &Path, others: bool, c: &config::Settings) -> Launch {
    if others {
        let l: Launch = config::load(file);
        if !l.args.is_empty() {
            return l;
        }
    }
    let l = plan(c);
    let _ = config::save(file, &l);
    l
}

pub fn apply(l: &Launch) {
    if let Some((port, provider)) = &l.doh {
        doh::start(*port, provider);
        net::set_proxy(Some(format!("http://127.0.0.1:{port}")), false);
    } else {
        net::set_proxy(l.proxy.clone(), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modes() {
        let mut c = config::Settings::default();
        assert!(!plan(&c).args.contains("proxy-server"));
        c.net_mode = "proxy".into();
        c.proxy = "http://x --no-sandbox".into();
        assert!(!plan(&c).args.contains("sandbox"), "không được chèn tham số lạ");
        c.proxy = "socks5://10.1.1.1:1080".into();
        let p = plan(&c);
        assert!(p.args.contains("--proxy-server=socks5://10.1.1.1:1080") && p.args.contains("disable_non_proxied_udp"));
        c.net_mode = "doh".into();
        c.doh_port = 5000;
        let d = plan(&c);
        assert_eq!(d.doh, Some((5000, "cloudflare".into())));
        let f = std::env::temp_dir().join(format!("l{}.json", std::process::id()));
        assert_eq!(decide(&f, false, &c), d);
        c.net_mode = "system".into();
        assert_eq!(decide(&f, true, &c), d, "cửa sổ sau phải theo cửa sổ đầu");
        assert_ne!(decide(&f, false, &c), d);
        let _ = std::fs::remove_file(f);
    }
}
