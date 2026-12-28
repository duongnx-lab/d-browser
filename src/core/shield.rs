//! Chặn quảng cáo và theo dõi bằng adblock-rust (bộ lọc của trình duyệt Brave),
//! với danh sách EasyList, EasyPrivacy, uBlock Origin và ABPVN cho trang Việt Nam.
use super::links::Links;
use super::{config, net, Bus, CoreEv};
use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::resources::{PermissionMask, Resource};
use adblock::Engine;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const RAW: &str = "https://raw.githubusercontent.com";
/// Danh sách dùng vào việc gì.
#[derive(Clone, Copy, PartialEq)]
enum For {
    Ads,
    Cookies,
    Links,
}
/// (đường dẫn trên GitHub, có được dùng scriptlet "trusted-*" hay không, dùng vào việc gì)
const LISTS: [(&str, bool, For); 11] = [
    ("/uBlockOrigin/uAssets/master/thirdparties/easylist/easylist.txt", false, For::Ads),
    ("/uBlockOrigin/uAssets/master/thirdparties/easylist/easyprivacy.txt", false, For::Ads),
    ("/uBlockOrigin/uAssets/master/filters/filters.txt", true, For::Ads),
    ("/uBlockOrigin/uAssets/master/filters/privacy.txt", true, For::Ads),
    ("/uBlockOrigin/uAssets/master/filters/unbreak.txt", true, For::Ads),
    ("/uBlockOrigin/uAssets/master/filters/quick-fixes.txt", true, For::Ads),
    ("/uBlockOrigin/uAssets/master/filters/badware.txt", true, For::Ads),
    ("/abpvn/abpvn/master/filter/abpvn_ublock.txt", false, For::Ads),
    ("/uBlockOrigin/uAssets/master/thirdparties/easylist/easylist-cookies.txt", false, For::Cookies),
    ("/uBlockOrigin/uAssets/master/filters/annoyances-cookies.txt", true, For::Cookies),
    ("/uBlockOrigin/uAssets/master/filters/privacy-removeparam.txt", false, For::Links),
];
const MAX_AGE: u64 = 6 * 3600;

/// Bản danh sách đóng gói sẵn, để vừa cài xong (kể cả khi chưa có mạng) đã chặn được ngay.
static BUNDLE: &[u8] = include_bytes!("../../assets/shield.json.gz");
/// Scriptlet và tài nguyên thay thế, dựng từ mã nguồn uBlock Origin (xem tools-src/make-resources.mjs).
/// Cố ý không cập nhật qua mạng: đây là mã chạy bên trong trang web.
static RESOURCES: &[u8] = include_bytes!("../../assets/resources.json.gz");

#[derive(Serialize, Deserialize, Default)]
pub struct Bundle {
    pub time: u64,
    /// (nội dung, trusted)
    pub lists: Vec<(String, bool)>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Giá trị của các điều kiện `!#if` mà bộ lọc này đáp ứng.
fn cond(expr: &str) -> bool {
    let e = expr.trim();
    let e = e.strip_prefix('(').and_then(|x| x.strip_suffix(')')).unwrap_or(e);
    if let Some((a, b)) = e.split_once("||") {
        return cond(a) || cond(b);
    }
    if let Some((a, b)) = e.split_once("&&") {
        return cond(a) && cond(b);
    }
    match e.trim().strip_prefix('!') {
        Some(x) => !cond(x),
        None => matches!(e.trim(), "ext_ublock" | "env_chromium" | "cap_user_stylesheet" | "true"),
    }
}

/// Xử lý chỉ thị tiền biên dịch của uBlock Origin (`!#if`, `!#else`, `!#endif`, `!#include`).
fn preprocess(text: &str, include: &mut dyn FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut stack: Vec<bool> = vec![];
    for line in text.lines() {
        if let Some(d) = line.strip_prefix("!#") {
            if let Some(e) = d.strip_prefix("if ") {
                stack.push(cond(e));
            } else if d.starts_with("else") {
                if let Some(t) = stack.last_mut() {
                    *t = !*t;
                }
            } else if d.starts_with("endif") {
                stack.pop();
            } else if let (Some(f), true) = (d.strip_prefix("include "), stack.iter().all(|x| *x)) {
                let f = f.trim();
                // chỉ nhận tên file cùng thư mục
                if !f.contains(['/', '\\', ':']) {
                    if let Some(t) = include(f) {
                        out.push_str(&preprocess(&t, &mut |_| None));
                    }
                }
            }
        } else if stack.iter().all(|x| *x) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

pub fn fetch() -> Result<Bundle, String> {
    let a = net::https_agent();
    let mut lists = vec![];
    for (path, trusted, _) in LISTS {
        let text = net::get_text(&a, &format!("{RAW}{path}")).map_err(|e| format!("{path}: {e}"))?;
        if text.len() < 1000 {
            return Err(format!("{path}: nội dung bất thường"));
        }
        let dir = path.rsplit_once('/').unwrap().0;
        let mut failed = false;
        let full = preprocess(&text, &mut |f| {
            let r = net::get_text(&a, &format!("{RAW}{dir}/{f}")).ok();
            failed |= r.is_none();
            r
        });
        if failed {
            return Err(format!("{path}: thiếu phần nhúng"));
        }
        lists.push((full, trusted));
    }
    Ok(Bundle { time: now(), lists })
}

fn gunzip(b: &[u8]) -> String {
    let mut s = String::new();
    let _ = flate2::read::GzDecoder::new(b).read_to_string(&mut s);
    s
}

fn resources() -> Vec<Resource> {
    serde_json::from_str(&gunzip(RESOURCES)).unwrap_or_default()
}

/// Bộ lọc đang dùng: quảng cáo và theo dõi, bảng hỏi cookie, mã theo dõi trong link.
/// Hai bộ đầu tách riêng để bật tắt từng thứ mà không phải dựng lại.
pub struct Shield {
    ads: Engine,
    cookies: Engine,
    pub links: Links,
}

fn engine(b: &Bundle, what: For) -> Engine {
    let mut set = FilterSet::new(false);
    for ((text, trusted), _) in b.lists.iter().zip(LISTS).filter(|(_, l)| l.2 == what) {
        let permissions = if *trusted { PermissionMask::from_bits(1) } else { PermissionMask::default() };
        set.add_filter_list(text.clone(), ParseOptions { permissions, ..Default::default() });
    }
    let mut e = Engine::new_with_filter_set(set);
    e.use_resources(resources());
    e
}

pub fn build(b: &Bundle) -> Shield {
    Shield { ads: engine(b, For::Ads), cookies: engine(b, For::Cookies), links: Links::parse(params(b)) }
}

pub fn params(b: &Bundle) -> &str {
    b.lists.iter().zip(LISTS).find(|(_, l)| l.2 == For::Links).map(|(x, _)| x.0.as_str()).unwrap_or("")
}

pub fn bundled() -> Bundle {
    serde_json::from_str(&gunzip(BUNDLE)).unwrap_or_default()
}

fn load_cache(dir: &Path) -> Option<(Shield, u64)> {
    let ver = std::fs::read_to_string(dir.join("version.txt")).ok()?;
    let (app, time) = ver.split_once('|')?;
    if app != env!("CARGO_PKG_VERSION") {
        return None;
    }
    let get = |name: &str| {
        let mut e = Engine::default();
        e.deserialize(&std::fs::read(dir.join(name)).ok()?).ok()?;
        e.use_resources(resources());
        Some(e)
    };
    let links = Links::parse(&std::fs::read_to_string(dir.join("links.txt")).ok()?);
    Some((Shield { ads: get("engine.bin")?, cookies: get("cookies.bin")?, links }, time.parse().ok()?))
}

fn save_cache(dir: &Path, e: &Shield, b: &Bundle) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::remove_file(dir.join("version.txt"));
    let put = |name: &str, x: &[u8]| config::write_atomic(&dir.join(name), x).is_ok();
    if put("engine.bin", &e.ads.serialize()) && put("cookies.bin", &e.cookies.serialize()) && put("links.txt", params(b).as_bytes()) {
        let _ = config::write_atomic(&dir.join("version.txt"), format!("{}|{}", env!("CARGO_PKG_VERSION"), b.time).as_bytes());
    }
}

/// Nạp bộ lọc ở luồng nền rồi cập nhật nếu đã cũ hơn 6 giờ.
pub fn start(dir: std::path::PathBuf, bus: Bus, force_update: bool) {
    std::thread::spawn(move || {
        let mut time = 0;
        if !force_update {
            let (e, t) = load_cache(&dir).unwrap_or_else(|| {
                let b = bundled();
                let e = build(&b);
                save_cache(&dir, &e, &b);
                (e, b.time)
            });
            time = t;
            bus.send(CoreEv::Shield(Box::new(e), t));
        }
        if now().saturating_sub(time) > MAX_AGE {
            match fetch() {
                Ok(b) => {
                    let e = build(&b);
                    save_cache(&dir, &e, &b);
                    bus.send(CoreEv::Shield(Box::new(e), b.time));
                    if force_update {
                        bus.send(CoreEv::ShieldMsg("Đã cập nhật danh sách chặn".into()));
                    }
                }
                Err(e) if force_update => bus.send(CoreEv::ShieldMsg(format!("Chưa cập nhật được danh sách chặn: {e}"))),
                Err(_) => {}
            }
        }
    });
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Allow,
    Block,
    /// Thay bằng nội dung giả vô hại (kiểu MIME, dữ liệu) để trang không bị vỡ.
    Replace(String, Vec<u8>),
}

/// `cookies`: có ẩn bảng hỏi cookie hay không.
pub fn check(s: &Shield, cookies: bool, url: &str, source: &str, kind: &str, method: &str) -> Verdict {
    let Ok(rq) = Request::new(url, source, kind, method) else { return Verdict::Allow };
    let mut r = s.ads.check_network_request(&rq);
    if !r.should_block() && cookies && r.exception.is_none() {
        r = s.cookies.check_network_request(&rq);
    }
    if !r.should_block() {
        return Verdict::Allow;
    }
    r.redirect
        .as_deref()
        .and_then(|d| d.strip_prefix("data:"))
        .and_then(|d| d.split_once(','))
        .and_then(|(meta, data)| {
            let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
            Some(Verdict::Replace(meta.trim_end_matches(";base64").to_string(), bytes))
        })
        .unwrap_or(Verdict::Block)
}

const HIDE: &str = "{display:none!important}\n";

fn css(sel: impl IntoIterator<Item = String>) -> String {
    let mut s = String::new();
    for x in sel {
        // selector hợp lệ không chứa ngoặc nhọn; loại bỏ để danh sách lọc không chèn được luật CSS khác
        if !x.contains(['{', '}']) {
            s.push_str(&x);
            s.push_str(HIDE);
        }
    }
    s
}

/// adoptedStyleSheets không bị CSP của trang chặn như thẻ <style>.
fn css_js(css: &str) -> String {
    format!(
        "try{{const s=new CSSStyleSheet();s.replaceSync({});document.adoptedStyleSheets=[...document.adoptedStyleSheets,s]}}catch(e){{}}",
        serde_json::to_string(css).unwrap_or_default()
    )
}

pub struct PageRules {
    /// Script chạy trước mọi script của trang; rỗng nếu trang không có luật riêng.
    pub script: String,
    pub generic: Generic,
}

/// Luật ẩn chung của từng bộ lọc: Some(các ngoại lệ) nếu được áp dụng ở trang này.
#[derive(Default, Clone)]
pub struct Generic {
    ads: Option<HashSet<String>>,
    cookies: Option<HashSet<String>>,
}
impl Generic {
    pub fn any(&self) -> bool {
        self.ads.is_some() || self.cookies.is_some()
    }
}

pub fn page_rules(s: &Shield, cookies: bool, url: &str) -> PageRules {
    let a = s.ads.url_cosmetic_resources(url);
    let c = cookies.then(|| s.cookies.url_cosmetic_resources(url));
    let host = super::urls::host(url);
    let mut hide = a.hide_selectors;
    let mut inject = a.injected_script;
    let mut generic = Generic { ads: (!a.generichide).then_some(a.exceptions), cookies: None };
    if let Some(c) = c {
        hide.extend(c.hide_selectors);
        // hai đoạn script độc lập, đoạn này lỗi thì đoạn kia vẫn chạy
        if !c.injected_script.is_empty() {
            inject = format!("{inject}\n;(()=>{{{}\n}})()", c.injected_script);
        }
        generic.cookies = (!c.generichide).then_some(c.exceptions);
    }
    let css = css(hide);
    let mut script = String::new();
    if !css.is_empty() || !inject.is_empty() {
        script = format!("(()=>{{if(location.hostname!=={})return;{}\n{}\n}})()", serde_json::to_string(&host).unwrap_or_default(), css_js(&css), inject);
    }
    PageRules { script, generic }
}

/// Gom các class/id MỚI xuất hiện trên trang (trả về JSON), để tra luật ẩn chung.
pub const COLLECT_JS: &str = r##"(()=>{try{const k=Symbol.for("dbs"),w=window;if(!w[k])Object.defineProperty(w,k,{value:new Set()});const seen=w[k],c=[],i=[];
for(const el of document.querySelectorAll("[class],[id]")){if(c.length+i.length>4000)break;
for(const x of el.classList)if(!seen.has("."+x)){seen.add("."+x);c.push(x)}
if(typeof el.id==="string"&&el.id&&!seen.has("#"+el.id)){seen.add("#"+el.id);i.push(el.id)}}
return[c,i]}catch(e){return[[],[]]}})()"##;

pub fn generic_js(s: &Shield, collected: &str, g: &Generic) -> Option<String> {
    let (c, i): (Vec<String>, Vec<String>) = serde_json::from_str(collected).ok()?;
    if c.is_empty() && i.is_empty() {
        return None;
    }
    let mut css = String::new();
    for (e, ex) in [(&s.ads, &g.ads), (&s.cookies, &g.cookies)] {
        if let Some(ex) = ex {
            css.push_str(&self::css(e.hidden_class_id_selectors(&c, &i, ex)));
        }
    }
    (!css.is_empty()).then(|| format!("(()=>{{{}}})()", css_js(&css)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directives() {
        let t = "a\n!#if env_firefox\nb\n!#else\nc\n!#endif\n!#if (ext_ublock || adguard)\nd\n!#endif\n!#if !env_mobile\n!#include x.txt\n!#endif\n!#include ../evil.txt\n!#if cap_html_filtering\ne\n!#if env_chromium\nf\n!#endif\n!#endif";
        let got = preprocess(t, &mut |f| Some(format!("inc:{f}")));
        assert_eq!(got, "a\nc\nd\ninc:x.txt\n");
    }

    #[test]
    fn bundled_engine_blocks() {
        let b = bundled();
        assert_eq!(b.lists.len(), LISTS.len());
        let t = std::time::Instant::now();
        let e = build(&b);
        eprintln!("build {:?}", t.elapsed());
        let src = "https://vnexpress.net/";
        for (u, k) in [
            ("https://securepubads.g.doubleclick.net/tag/js/gpt.js", "script"),
            ("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js", "script"),
            ("https://www.google-analytics.com/analytics.js", "script"),
            ("https://media1.admicro.vn/core/admcore.js", "script"),
        ] {
            assert_ne!(check(&e, true, u, src, k, "GET"), Verdict::Allow, "{u}");
        }
        for (u, k) in [
            ("https://vnexpress.net/", "document"),
            ("https://s1.vnecdn.net/vnexpress/restruct/i/v1/logo.svg", "image"),
            ("https://cdn.jsdelivr.net/npm/vue@3/dist/vue.global.js", "script"),
            ("https://github.githubassets.com/assets/app.css", "stylesheet"),
        ] {
            assert_eq!(check(&e, true, u, src, k, "GET"), Verdict::Allow, "{u}");
        }
        // thay thế vô hại
        let v = check(&e, true, "https://www.google-analytics.com/analytics.js", "https://example.com/", "script", "GET");
        assert!(matches!(&v, Verdict::Replace(m, b) if m.contains("javascript") && b.len() > 100), "{v:?}");
        eprintln!("GA => {}", match &v { Verdict::Replace(m, b) => format!("{m} {}", b.len()), o => format!("{o:?}") });

        let y = page_rules(&e, true, "https://www.youtube.com/watch?v=x");
        eprintln!("youtube script {} bytes", y.script.len());
        assert!(y.script.contains("ytInitialPlayerResponse.adPlacements") && y.script.contains("trustedReplaceXhrResponse"));
        if let Ok(dir) = std::env::var("DUMP") {
            for u in ["https://www.youtube.com/watch?v=x", "https://vnexpress.net/", "https://www.facebook.com/", "https://dantri.com.vn/", "https://www.24h.com.vn/"] {
                std::fs::write(format!("{dir}/{}.js", super::super::urls::host(u)), page_rules(&e, true, u).script).unwrap();
            }
        }

        // vòng lưu / nạp bộ đệm
        let d = std::env::temp_dir().join(format!("shield{}", std::process::id()));
        save_cache(&d, &e, &b);
        let t = std::time::Instant::now();
        let (e2, time) = load_cache(&d).expect("cache");
        eprintln!("load cache {:?}", t.elapsed());
        assert_eq!(time, b.time);
        assert_eq!(page_rules(&e2, true, "https://www.youtube.com/watch?v=x").script.len(), y.script.len());
        let all = Generic { ads: Some(HashSet::new()), cookies: Some(HashSet::new()) };
        let g = generic_js(&e2, r#"[["adsbygoogle","content"],["ad-banner","main"]]"#, &all);
        assert!(g.unwrap().contains(".adsbygoogle"));
        assert!(generic_js(&e2, "[[],[]]", &all).is_none());
        assert!(generic_js(&e2, "null", &all).is_none());
        let _ = std::fs::remove_dir_all(&d);

        // bảng hỏi cookie: tắt được riêng, không ảnh hưởng phần chặn quảng cáo
        let ot = r#"[["onetrust-pc-dark-filter"],["onetrust-consent-sdk","cookie-banner"]]"#;
        assert!(generic_js(&e2, ot, &all).unwrap().contains("#onetrust-consent-sdk"));
        assert!(generic_js(&e2, ot, &Generic { cookies: None, ..all.clone() }).is_none_or(|x| !x.contains("onetrust-consent-sdk")));
        assert_eq!(check(&e2, true, "https://client.axeptio.eu/sdk.js", "https://example.com/", "script", "GET") == Verdict::Allow, false);
        assert_eq!(check(&e2, false, "https://client.axeptio.eu/sdk.js", "https://example.com/", "script", "GET"), Verdict::Allow);
        let (on, off) = (page_rules(&e2, true, "https://www.google.com/"), page_rules(&e2, false, "https://www.google.com/"));
        eprintln!("google.com: {} / {} byte", on.script.len(), off.script.len());
        assert!(on.script.len() > off.script.len());

        let t = std::time::Instant::now();
        for i in 0..2000 {
            check(&e2, true, &format!("https://cdn{i}.example.com/a/b/{i}.js?x={i}"), src, "script", "GET");
        }
        eprintln!("2000 checks {:?}", t.elapsed());
    }

    /// Tạo lại assets/shield.json.gz từ mạng:  cargo test make_bundle -- --ignored
    #[test]
    #[ignore]
    fn make_bundle() {
        use std::io::Write;
        let b = fetch().unwrap();
        let f = std::fs::File::create(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/shield.json.gz")).unwrap();
        let mut z = flate2::write::GzEncoder::new(f, flate2::Compression::best());
        z.write_all(&serde_json::to_vec(&b).unwrap()).unwrap();
        z.finish().unwrap();
    }
}
