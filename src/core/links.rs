//! Gỡ mã theo dõi khỏi địa chỉ (utm_source, fbclid, gclid...), theo danh sách URL Tracking Protection
//! của uBlock Origin. Chỉ đọc phần luật áp dụng được cho trang chính; luật nào không hiểu thì bỏ qua.
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Thêm vài mã hay gặp ở Việt Nam mà danh sách chung chưa có.
const EXTRA: &str = "$removeparam=zarsrc\n$removeparam=mibextid\n||shopee.vn^$removeparam=sp_atk\n||shopee.vn^$removeparam=xptdk\n";

enum Name {
    Is(String),
    /// Biểu thức chính quy so với cả cụm "tên=giá trị".
    Like(Regex),
    Any,
}

struct Rule {
    name: Name,
    /// Mẫu địa chỉ; rỗng là mọi trang.
    pat: String,
    /// Tên miền được trừ ra, hoặc chỉ những tên miền này.
    not: Vec<String>,
    only: Vec<String>,
    re: OnceLock<Option<Regex>>,
}

#[derive(Default)]
pub struct Links {
    /// Luật chung, tra nhanh theo tên tham số.
    all: HashMap<String, Vec<Rule>>,
    /// Luật riêng, tra theo tên miền.
    host: HashMap<String, Vec<Rule>>,
    like: Vec<Rule>,
    keep: Vec<Rule>,
}

fn under(host: &str, d: &str) -> bool {
    match d.strip_suffix(".*") {
        // "google.*": khớp google.com, google.com.vn, www.google.vn
        Some(b) => host.split('.').collect::<Vec<_>>().windows(b.split('.').count()).any(|w| w.join(".") == b),
        None => host == d || host.strip_suffix(d).is_some_and(|x| x.ends_with('.')),
    }
}

/// Mẫu kiểu Adblock (`||trang.vn/a*b^`) thành biểu thức chính quy.
fn to_regex(p: &str) -> Option<Regex> {
    let mut s = String::from("(?i)");
    let mut rest = p;
    if let Some(r) = p.strip_prefix("||") {
        s.push_str(r"^https?://([^/?#]*\.)?");
        rest = r;
    } else if let Some(r) = p.strip_prefix('|') {
        s.push('^');
        rest = r;
    }
    let (rest, end) = rest.strip_suffix('|').map(|r| (r, true)).unwrap_or((rest, false));
    for c in rest.chars() {
        match c {
            '*' => s.push_str(".*"),
            '^' => s.push_str(r"([^\w.%-]|$)"),
            c => s.push_str(&regex::escape(&c.to_string())),
        }
    }
    if end {
        s.push('$');
    }
    Regex::new(&s).ok()
}

fn rule(line: &str) -> Option<Rule> {
    // dấu $ cũng có thể nằm trong biểu thức chính quy của tên tham số, nên tìm ngược từ chữ removeparam
    let at = line[..line.find("removeparam")?].rfind('$')?;
    let (pat, opts) = (&line[..at], &line[at + 1..]);
    let mut r = Rule { name: Name::Any, pat: pat.into(), not: vec![], only: vec![], re: OnceLock::new() };
    let (mut types, mut doc) = (false, false);
    // dấu phẩy trong biểu thức chính quy không ngăn cách tuỳ chọn, nên tách phần đó ra trước
    let (opts, like) = match opts.find("removeparam=/") {
        Some(i) => {
            let body = &opts[i + 13..];
            let j = body.rfind('/')?;
            (format!("{}{}", &opts[..i], body[j + 1..].trim_start_matches(['i', ','])), Some(&body[..j]))
        }
        None => (opts.to_string(), None),
    };
    if let Some(x) = like {
        r.name = Name::Like(Regex::new(x).ok()?);
    }
    for o in opts.split(',').map(str::trim).filter(|o| !o.is_empty()) {
        match o.split_once('=') {
            Some(("removeparam", v)) if v.starts_with('~') => return None,
            Some(("removeparam", v)) => r.name = Name::Is(v.into()),
            // khi mở trang chính thì "trang dẫn tới" (domain) cũng chính là trang đó
            Some(("to" | "domain" | "from", v)) => {
                for d in v.split('|') {
                    match d.strip_prefix('~') {
                        Some(x) => r.not.push(x.into()),
                        None => r.only.push(d.into()),
                    }
                }
            }
            Some(_) => return None,
            None => match o {
                "removeparam" | "important" | "1p" | "3p" | "first-party" | "third-party" => {}
                "doc" | "document" | "all" => doc = true,
                _ => types = true,
            },
        }
    }
    (doc || !types).then_some(r)
}

impl Links {
    pub fn parse(text: &str) -> Self {
        let mut l = Links::default();
        for line in EXTRA.lines().chain(text.lines()).map(str::trim).filter(|x| x.contains("removeparam") && !x.starts_with('!')) {
            if let Some(x) = line.strip_prefix("@@") {
                l.keep.extend(rule(x));
                continue;
            }
            let Some(r) = rule(line) else { continue };
            if matches!(r.name, Name::Any) {
                continue; // xoá hết tham số thì quá mạnh tay
            }
            if r.pat.is_empty() || r.pat == "*" {
                match &r.name {
                    Name::Is(n) => l.all.entry(n.clone()).or_default().push(Rule { pat: String::new(), ..r }),
                    _ => l.like.push(Rule { pat: String::new(), ..r }),
                }
            } else if let Some(h) = r.pat.strip_prefix("||").map(|p| p.split(['/', '^', '?', '|', ':']).next().unwrap_or("")).filter(|h| !h.is_empty()) {
                // "amazon.*" tra theo "amazon"
                let key = if let Some((a, _)) = h.split_once('*') { a.trim_end_matches('.').to_string() } else { h.to_string() };
                if !key.is_empty() {
                    l.host.entry(key.to_ascii_lowercase()).or_default().push(r);
                }
            }
        }
        l
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.all.len() + self.like.len() + self.host.values().map(Vec::len).sum::<usize>()
    }

    /// Địa chỉ đã gỡ mã theo dõi; None nếu không có gì để gỡ.
    pub fn clean(&self, url: &str) -> Option<String> {
        if !url.starts_with("http") {
            return None;
        }
        let (body, frag) = url.split_once('#').map(|(a, b)| (a, Some(b))).unwrap_or((url, None));
        let (base, query) = body.split_once('?')?;
        let host = super::urls::host(url);
        let fits = |r: &Rule| {
            !r.not.iter().any(|d| under(&host, d)) && (r.only.is_empty() || r.only.iter().any(|d| under(&host, d))) && (r.pat.is_empty() || r.re.get_or_init(|| to_regex(&r.pat)).as_ref().is_some_and(|x| x.is_match(url)))
        };
        // các luật riêng của tên miền này: tra từng khúc của tên miền
        let labels: Vec<&str> = host.split('.').collect();
        let mut near: Vec<&Rule> = vec![];
        for i in 0..labels.len() {
            for j in i + 1..=labels.len() {
                near.extend(self.host.get(&labels[i..j].join(".")).into_iter().flatten().filter(|r| j == labels.len() || r.pat.contains('*')).filter(|r| fits(r)));
            }
        }
        let hits = |r: &Rule, k: &str, pair: &str| match &r.name {
            Name::Is(n) => n == k,
            Name::Like(x) => x.is_match(pair),
            Name::Any => true,
        };
        let mut gone = 0;
        let left: Vec<&str> = query
            .split('&')
            .filter(|pair| {
                let k = pair.split('=').next().unwrap_or("");
                let bad = !k.is_empty()
                    && (self.all.get(k).is_some_and(|v| v.iter().any(&fits)) || near.iter().any(|r| hits(r, k, pair)) || self.like.iter().any(|r| hits(r, k, pair) && fits(r)))
                    && !self.keep.iter().any(|r| hits(r, k, pair) && fits(r));
                gone += bad as u32;
                !bad
            })
            .collect();
        if gone == 0 {
            return None;
        }
        let mut out = base.to_string();
        if !left.is_empty() {
            out.push('?');
            out.push_str(&left.join("&"));
        }
        if let Some(f) = frag {
            out.push('#');
            out.push_str(f);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clean() {
        let l = Links::parse("! x\n$removeparam=fbclid\n$removeparam=/^weekend-\\d{1,3}$/\n$to=~giu.vn|~b.com,removeparam=utm_source\n||youtu.be^$removeparam=si\n||amazon.*/dp/$removeparam=ref\n||xhr.vn^$xhr,removeparam=q\n@@||lay.vn^$removeparam=fbclid\n$removeparam\n||thu.vn^$removeparam=~id\n||chi.vn^$removeparam=k,domain=a.vn");
        let c = |u: &str| l.clean(u);
        for (a, b) in [
            ("https://a.vn/x?fbclid=1", "https://a.vn/x"),
            ("https://a.vn/x?id=5&fbclid=1&t=%20b#muc", "https://a.vn/x?id=5&t=%20b#muc"),
            ("https://a.vn/?utm_source=zalo&utm_source=", "https://a.vn/"),
            ("https://youtu.be/abc?si=q&t=9", "https://youtu.be/abc?t=9"),
            ("https://www.amazon.com.au/dp/1?ref=a&k=2", "https://www.amazon.com.au/dp/1?k=2"),
            ("https://a.vn/?zarsrc=30&weekend-12=", "https://a.vn/?weekend-12="),
            ("https://shopee.vn/a-i.1.2?sp_atk=1&xptdk=2", "https://shopee.vn/a-i.1.2"),
        ] {
            assert_eq!(c(a).as_deref(), Some(b), "{a}");
        }
        for u in ["https://a.vn/x?id=5", "https://www.giu.vn/?utm_source=a", "https://lay.vn/?fbclid=1", "https://a.vn/?si=1", "https://xhr.vn/?q=1", "https://thu.vn/?z=1", "https://chi.vn/?k=1", "https://a.vn/x#?fbclid=1", "magnet:?fbclid=1", "https://notamazon.org/dp/?ref=1"] {
            assert_eq!(c(u), None, "{u}");
        }
    }

    #[test]
    fn real_list() {
        let b = super::super::shield::bundled();
        let l = Links::parse(super::super::shield::params(&b));
        assert!(l.len() > 2000, "{}", l.len());
        let c = |u: &str| l.clean(u).unwrap_or(u.into());
        assert_eq!(c("https://vnexpress.net/bai-1.html?utm_source=facebook&utm_medium=cpc&utm_campaign=a&fbclid=IwAR0&gclid=x"), "https://vnexpress.net/bai-1.html");
        assert_eq!(c("https://youtu.be/dQw4w9WgXcQ?si=abc&t=42"), "https://youtu.be/dQw4w9WgXcQ?t=42");
        for u in [
            "https://www.google.com/search?q=dinh+muc&hl=vi",
            "https://www.youtube.com/watch?v=abc&list=PL1&index=2",
            "https://thuvienphapluat.vn/page/tim-van-ban.aspx?keyword=x&match=True&area=0",
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=1&redirect_uri=https%3A%2F%2Fa.vn%2F&response_type=code&scope=email&state=x",
            "https://www.facebook.com/photo?fbid=1&set=a.2",
            "https://dichvucong.gov.vn/p/home/dvc-tra-cuu.html?ma=1&code=2",
            "https://muasamcong.mpi.gov.vn/web/guest/contractor-selection?p_p_id=x&_y_id=3",
            "https://sandbox.vnpayment.vn/paymentv2/vpcpay.html?vnp_Amount=1&vnp_Command=pay&vnp_SecureHash=a",
        ] {
            assert_eq!(c(u), u);
        }
        let t = std::time::Instant::now();
        for i in 0..500 {
            l.clean(&format!("https://www.trang{i}.vn/a?id={i}&utm_source=x&b=2"));
        }
        eprintln!("500 link {:?}", t.elapsed());
    }
}
