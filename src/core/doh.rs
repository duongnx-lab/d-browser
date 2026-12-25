//! DNS mã hoá: một proxy nhỏ chỉ nghe ở 127.0.0.1, phân giải tên miền qua HTTPS (RFC 8484) rồi nối tới
//! máy chủ. Nhà mạng không thấy và không sửa được kết quả tra tên miền. Không bao giờ lùi về DNS thường.
use super::net;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// (mã, tên, địa chỉ). Dùng thẳng địa chỉ IP để không phải tra tên miền của chính máy chủ DNS.
pub const PROVIDERS: [(&str, &str, &str); 4] = [
    ("cloudflare", "Cloudflare (1.1.1.1)", "https://1.1.1.1/dns-query"),
    ("google", "Google (8.8.8.8)", "https://8.8.8.8/dns-query"),
    ("quad9", "Quad9 (9.9.9.9), chặn trang độc hại", "https://9.9.9.9/dns-query"),
    ("adguard", "AdGuard, chặn quảng cáo", "https://94.140.14.14/dns-query"),
];

type Answer = Result<(Vec<IpAddr>, u32), String>;
type Lookup = Arc<dyn Fn(&str) -> Answer + Send + Sync>;

fn question(name: &str, qtype: u16) -> Option<Vec<u8>> {
    let mut q = vec![0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for l in name.trim_end_matches('.').split('.') {
        if l.is_empty() || l.len() > 63 || !l.is_ascii() {
            return None;
        }
        q.push(l.len() as u8);
        q.extend(l.bytes());
    }
    q.push(0);
    q.extend(qtype.to_be_bytes());
    q.extend([0, 1]);
    (q.len() < 300).then_some(q)
}

/// Đọc các bản ghi A / AAAA trong câu trả lời, kèm thời hạn ngắn nhất.
fn parse(m: &[u8]) -> Option<(Vec<IpAddr>, u32)> {
    let u16_at = |i: usize| m.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let skip = |mut i: usize| -> Option<usize> {
        loop {
            let l = *m.get(i)?;
            if l == 0 {
                return Some(i + 1);
            }
            if l & 0xc0 == 0xc0 {
                return Some(i + 2);
            }
            i += 1 + l as usize;
        }
    };
    let rcode = m.get(3)? & 15;
    if rcode != 0 && rcode != 3 {
        return None;
    }
    let mut i = 12;
    for _ in 0..u16_at(4)? {
        i = skip(i)? + 4;
    }
    let (mut ips, mut ttl) = (vec![], 3600u32);
    for _ in 0..u16_at(6)? {
        i = skip(i)?;
        let (kind, n) = (u16_at(i)?, u16_at(i + 8)? as usize);
        let t = u32::from_be_bytes(m.get(i + 4..i + 8)?.try_into().ok()?);
        let d = m.get(i + 10..i + 10 + n)?;
        match (kind, n) {
            (1, 4) => ips.push(IpAddr::V4(Ipv4Addr::new(d[0], d[1], d[2], d[3]))),
            (28, 16) => ips.push(IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(d).ok()?))),
            _ => {}
        }
        ttl = ttl.min(t);
        i += 10 + n;
    }
    Some((ips, ttl))
}

fn lookup_with(url: String) -> Lookup {
    let agent = net::dns_agent();
    Arc::new(move |name| {
        let ask = |t| -> Answer {
            let q = question(name, t).ok_or("tên miền không hợp lệ")?;
            let mut r = agent
                .post(&url)
                .header("Content-Type", "application/dns-message")
                .header("Accept", "application/dns-message")
                .send(&q[..])
                .map_err(|e| e.to_string())?;
            let b = r.body_mut().with_config().limit(65_536).read_to_vec().map_err(|e| e.to_string())?;
            parse(&b).ok_or_else(|| "máy chủ DNS trả lời sai".to_string())
        };
        let a = ask(1)?;
        if a.0.is_empty() { ask(28) } else { Ok(a) }
    })
}

/// Địa chỉ nội bộ. Trang ngoài Internet không được trỏ tên miền vào mạng nhà (DNS rebinding).
fn internal(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local() || a.is_unspecified() || a.is_broadcast() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64),
        IpAddr::V6(a) => a.is_loopback() || a.is_unspecified() || (a.segments()[0] & 0xfe00) == 0xfc00 || (a.segments()[0] & 0xffc0) == 0xfe80 || a.to_ipv4_mapped().is_some_and(|m| internal(&IpAddr::V4(m))),
    }
}

struct Resolver {
    lookup: Lookup,
    cache: Mutex<HashMap<String, (Vec<IpAddr>, Instant)>>,
    allow_internal: bool,
}

impl Resolver {
    fn get(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
        // lấy ra trước để nhả khoá, nếu không nhánh dưới sẽ tự khoá chính mình
        let cached = self.cache.lock().unwrap().get(&host).filter(|v| v.1 > Instant::now()).map(|v| v.0.clone());
        let ips = if let Ok(ip) = host.parse() {
            vec![ip]
        } else if let Some(v) = cached {
            v
        } else {
            let (v, ttl) = (self.lookup)(&host)?;
            let mut c = self.cache.lock().unwrap();
            if c.len() > 4000 {
                c.clear();
            }
            let keep = if v.is_empty() { 10 } else { ttl.clamp(30, 3600) };
            c.insert(host, (v.clone(), Instant::now() + Duration::from_secs(keep as u64)));
            v
        };
        let v: Vec<IpAddr> = ips.into_iter().filter(|i| self.allow_internal || !internal(i)).collect();
        if v.is_empty() { Err("không tìm thấy tên miền".into()) } else { Ok(v) }
    }

    fn connect(&self, host: &str, port: u16) -> Result<TcpStream, String> {
        let mut err = String::new();
        for ip in self.get(host)?.into_iter().take(4) {
            match TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(8)) {
                Ok(s) => {
                    let _ = s.set_nodelay(true);
                    return Ok(s);
                }
                Err(e) => err = e.to_string(),
            }
        }
        Err(err)
    }
}

fn split_port(s: &str, default: u16) -> Option<(&str, u16)> {
    match s.rfind(':') {
        Some(i) if !s[i..].contains(']') => Some((&s[..i], s[i + 1..].parse().ok()?)),
        _ => Some((s, default)),
    }
    .filter(|x| !x.0.is_empty())
}

fn pump(mut a: TcpStream, mut b: TcpStream) {
    let _ = std::io::copy(&mut a, &mut b);
    let _ = b.shutdown(Shutdown::Write);
}

fn serve(mut c: TcpStream, r: &Resolver) -> Option<()> {
    c.set_read_timeout(Some(Duration::from_secs(60))).ok()?;
    let _ = c.set_nodelay(true);
    let (mut head, mut buf) = (vec![], [0u8; 4096]);
    let end = loop {
        let n = c.read(&mut buf).ok().filter(|n| *n > 0)?;
        let from = head.len().saturating_sub(3);
        head.extend_from_slice(&buf[..n]);
        if let Some(i) = head[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            break from + i + 4;
        }
        if head.len() > 128 << 10 {
            return None;
        }
    };
    let text = String::from_utf8_lossy(&head[..end]).into_owned();
    let mut first = text.lines().next()?.split(' ');
    let (method, target) = (first.next()?, first.next()?);
    let fail = |c: &mut TcpStream, code: &str| {
        let _ = write!(c, "HTTP/1.1 {code}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    };
    let up;
    if method == "CONNECT" {
        let (h, p) = split_port(target, 443)?;
        match r.connect(h, p) {
            Ok(mut s) => {
                c.write_all(b"HTTP/1.1 200 OK\r\n\r\n").ok()?;
                s.write_all(&head[end..]).ok()?;
                up = s;
            }
            Err(_) => {
                fail(&mut c, "502 Bad Gateway");
                return None;
            }
        }
    } else if let Some(rest) = target.strip_prefix("http://") {
        let (auth, path) = rest.find('/').map(|i| rest.split_at(i)).unwrap_or((rest, "/"));
        let (h, p) = split_port(auth.rsplit('@').next()?, 80)?;
        let Ok(mut s) = r.connect(h, p) else {
            fail(&mut c, "502 Bad Gateway");
            return None;
        };
        // mỗi kết nối phục vụ đúng một yêu cầu, tránh lẫn giữa các máy chủ
        let mut out = format!("{method} {path} HTTP/1.1\r\n");
        for l in text.lines().skip(1).filter(|l| !l.is_empty()) {
            let k = l.split(':').next().unwrap_or("").to_ascii_lowercase();
            if !matches!(k.as_str(), "proxy-connection" | "connection" | "proxy-authorization" | "keep-alive") {
                out += &format!("{l}\r\n");
            }
        }
        out += "Connection: close\r\n\r\n";
        s.write_all(out.as_bytes()).ok()?;
        s.write_all(&head[end..]).ok()?;
        up = s;
    } else {
        // trang web gọi thẳng vào cổng này như một máy chủ thường: từ chối
        fail(&mut c, "400 Bad Request");
        return None;
    }
    let _ = c.set_read_timeout(None);
    let (c2, u2) = (c.try_clone().ok()?, up.try_clone().ok()?);
    let t = std::thread::Builder::new().stack_size(128 << 10).spawn(move || pump(c2, u2)).ok()?;
    pump(up, c);
    let _ = t.join();
    Some(())
}

fn listen(l: TcpListener, r: Arc<Resolver>) {
    for c in l.incoming().flatten() {
        let r = r.clone();
        let _ = std::thread::Builder::new().stack_size(256 << 10).spawn(move || serve(c, &r));
    }
}

/// Chạy nền. Nhiều cửa sổ dùng chung một cổng: cửa sổ nào giữ được cổng thì phục vụ, cửa sổ đó đóng
/// thì cửa sổ khác tiếp quản trong vòng một giây.
pub fn start(port: u16, provider: &str) {
    let url = PROVIDERS.iter().find(|p| p.0 == provider).unwrap_or(&PROVIDERS[0]).2.to_string();
    std::thread::spawn(move || {
        let r = Arc::new(Resolver { lookup: lookup_with(url), cache: Default::default(), allow_internal: false });
        loop {
            if let Ok(l) = TcpListener::bind(("127.0.0.1", port)) {
                listen(l, r.clone());
            }
            std::thread::sleep(Duration::from_millis(700));
        }
    });
}

/// Tìm một cổng trống để ghi vào cài đặt.
pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map(|a| a.port()).unwrap_or(47_853)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec() {
        let q = question("a.vn", 1).unwrap();
        assert_eq!(&q[12..], b"\x01a\x02vn\0\0\x01\0\x01");
        assert!(question("a..b", 1).is_none() && question(&"x".repeat(64), 1).is_none());
        // trả lời gồm một CNAME rồi tới bản ghi A
        let mut m = b"\0\0\x81\x80\0\x01\0\x02\0\0\0\0".to_vec();
        m.extend(&q[12..]);
        m.extend(b"\xc0\x0c\0\x05\0\x01\0\0\0\x3c\0\x02\xc0\x0c");
        m.extend(b"\xc0\x0c\0\x01\0\x01\0\0\x01\0\0\x04\x01\x02\x03\x04");
        assert_eq!(parse(&m).unwrap(), (vec!["1.2.3.4".parse().unwrap()], 60));
        for n in 0..m.len() {
            let _ = parse(&m[..n]); // cắt cụt ở đâu cũng không được sập
        }
        for ip in ["10.0.0.1", "127.0.0.1", "192.168.1.1", "169.254.1.1", "100.64.0.1", "0.0.0.0", "::1", "fe80::1", "fd00::1", "::ffff:127.0.0.1"] {
            assert!(internal(&ip.parse().unwrap()), "{ip}");
        }
        assert!(!internal(&"1.1.1.1".parse().unwrap()) && !internal(&"2606:4700::1111".parse().unwrap()));
    }

    fn origin() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let p = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut b = [0; 4096];
                    let n = s.read(&mut b).unwrap_or(0);
                    let t = String::from_utf8_lossy(&b[..n]).into_owned();
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{t}", t.len());
                });
            }
        });
        p
    }

    #[test]
    fn proxy() {
        let web = origin();
        let asked = Arc::new(Mutex::new(vec![]));
        let a2 = asked.clone();
        let run = |allow: bool, lookup: Lookup| {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let p = l.local_addr().unwrap().port();
            std::thread::spawn(move || listen(l, Arc::new(Resolver { lookup, cache: Default::default(), allow_internal: allow })));
            p
        };
        let local: Lookup = Arc::new(move |h| {
            a2.lock().unwrap().push(h.to_string());
            if h == "loi.vn" { Err("x".into()) } else { Ok((vec!["127.0.0.1".parse().unwrap()], 60)) }
        });
        let p = run(true, local.clone());
        let ask = |p: u16, req: String| {
            let mut s = TcpStream::connect(("127.0.0.1", p)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let _ = s.shutdown(Shutdown::Write);
            let mut o = String::new();
            let _ = s.read_to_string(&mut o);
            o
        };
        let r = ask(p, format!("GET http://trang.vn:{web}/a?b=1 HTTP/1.1\r\nHost: trang.vn\r\nProxy-Connection: keep-alive\r\nCookie: x=1\r\n\r\n"));
        assert!(r.contains("GET /a?b=1 HTTP/1.1") && r.contains("Cookie: x=1") && !r.contains("Proxy-Connection"), "{r}");
        let r = ask(p, format!("CONNECT trang.vn:{web} HTTP/1.1\r\n\r\nxin chào"));
        assert!(r.starts_with("HTTP/1.1 200 OK\r\n\r\n") && r.ends_with("xin chào"), "{r}");
        assert_eq!(*asked.lock().unwrap(), ["trang.vn"], "lần hai phải lấy từ bộ nhớ đệm");
        assert!(ask(p, "CONNECT loi.vn:443 HTTP/1.1\r\n\r\n".into()).starts_with("HTTP/1.1 502"));
        assert!(ask(p, "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".into()).starts_with("HTTP/1.1 400"));
        // bản thật không cho tên miền ngoài trỏ vào mạng nội bộ
        let p = run(false, local);
        assert!(ask(p, format!("CONNECT trang.vn:{web} HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 502"));
        assert!(ask(p, format!("CONNECT 127.0.0.1:{web} HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 502"));
    }

    /// Mở Chrome thật qua proxy, tên miền giả chỉ tồn tại trong bộ phân giải của ta:
    ///   CHROME=/đường/dẫn/chrome cargo test chrome_through -- --ignored
    #[test]
    #[ignore]
    fn chrome_through() {
        let web = origin();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let p = l.local_addr().unwrap().port();
        let lookup: Lookup = Arc::new(|h| if h == "trang-thu.vn" { Ok((vec!["127.0.0.1".parse().unwrap()], 60)) } else { Err("không có".into()) });
        std::thread::spawn(move || listen(l, Arc::new(Resolver { lookup, cache: Default::default(), allow_internal: true })));
        let mut c = std::process::Command::new(std::env::var("CHROME").unwrap());
        for k in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "all_proxy"] {
            c.env_remove(k);
        }
        let o = c
            .args(["--headless=new", "--no-sandbox", "--dump-dom", "--timeout=5000", &format!("--proxy-server=http://127.0.0.1:{p}"), &format!("http://trang-thu.vn:{web}/duong-dan")])
            .output()
            .unwrap();
        let t = String::from_utf8_lossy(&o.stdout);
        assert!(t.contains("GET /duong-dan HTTP/1.1") && t.contains("Host: trang-thu.vn"), "{t}");
    }
}
