//! Tiện ích Chrome: tải gói CRX3 từ Chrome Web Store, kiểm chữ ký, giải nén an toàn, đọc quyền.
//! Việc chạy tiện ích do WebView2 đảm nhiệm (ICoreWebView2Profile7).
use super::{config, net, shield, Bus, CoreEv};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use rsa::pkcs1v15::{Signature, VerifyingKey};
use rsa::pkcs8::DecodePublicKey;
use rsa::sha2::{Digest, Sha256};
use rsa::signature::Verifier;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

const UPDATE: &str = "https://clients2.google.com/service/update2/crx";
const MAX_CRX: u64 = 150 << 20;
const MAX_UNPACKED: u64 = 600 << 20;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Ext {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// data: URI
    pub icon: String,
    /// Đường dẫn trang bật ra / trang cài đặt, tính từ gốc tiện ích.
    pub popup: String,
    pub options: String,
    /// Quyền thô trong manifest, dùng để phát hiện bản cập nhật đòi thêm quyền.
    pub perms: BTreeSet<String>,
    pub dir: String,
    /// true: từ Chrome Web Store (tự cập nhật); false: từ thư mục trên máy.
    pub store: bool,
    pub enabled: bool,
}

pub fn root() -> PathBuf {
    config::data_dir().join("extensions")
}
fn list_path() -> PathBuf {
    config::data_dir().join("extensions.json")
}
pub fn load() -> Vec<Ext> {
    config::load(&list_path())
}
/// Đọc lại trước khi sửa, vì cửa sổ khác có thể vừa thay đổi.
pub fn edit(f: impl FnOnce(&mut Vec<Ext>)) -> Vec<Ext> {
    let mut v = load();
    f(&mut v);
    let _ = config::save(&list_path(), &v);
    v
}

fn is_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// Nhận mã 32 chữ cái, hoặc link trang tiện ích trên Chrome Web Store.
pub fn parse_id(s: &str) -> Option<String> {
    let s = s.trim();
    if is_id(s) {
        return Some(s.into());
    }
    let u = url::Url::parse(s).ok()?;
    if !matches!(u.host_str()?, "chromewebstore.google.com" | "chrome.google.com") {
        return None;
    }
    u.path_segments()?.find(|p| is_id(p)).map(str::to_string)
}

// ---------------------------------------------------------------- CRX3

/// Đọc các trường kiểu bytes của một thông điệp protobuf.
fn fields(mut b: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    fn varint(b: &mut &[u8]) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let (x, rest) = b.split_first()?;
            *b = rest;
            v |= u64::from(x & 0x7f) << (7 * i);
            if x & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    let mut out = vec![];
    while !b.is_empty() {
        let tag = varint(&mut b)?;
        match tag & 7 {
            0 => {
                varint(&mut b)?;
            }
            2 => {
                let n = usize::try_from(varint(&mut b)?).ok()?;
                if n > b.len() {
                    return None;
                }
                out.push((tag >> 3, &b[..n]));
                b = &b[n..];
            }
            _ => return None,
        }
    }
    Some(out)
}

fn id_of(hash: &[u8]) -> String {
    hash[..16].iter().flat_map(|b| [b >> 4, b & 15]).map(|n| (b'a' + n) as char).collect()
}

/// Kiểm chữ ký CRX3. Mã tiện ích chính là mã băm của khoá công khai, nên chữ ký đúng nghĩa là
/// gói này do chính tác giả của mã `want` phát hành và chưa bị sửa. Trả về (gói zip, khoá).
fn verify_crx<'a>(crx: &'a [u8], want: &str) -> Result<(&'a [u8], &'a [u8]), String> {
    let bad = || "gói tiện ích bị hỏng".to_string();
    let word = |i: usize| crx.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    if crx.get(..4) != Some(b"Cr24") || word(4) != Some(3) {
        return Err("không phải gói CRX3".into());
    }
    let n = word(8).ok_or_else(bad)? as usize;
    let end = 12usize.checked_add(n).filter(|e| *e <= crx.len()).ok_or_else(bad)?;
    let (head, zip) = (&crx[12..end], &crx[end..]);
    let f = fields(head).ok_or_else(bad)?;
    let signed = f.iter().find(|x| x.0 == 10000).map(|x| x.1).ok_or_else(bad)?;
    let id = fields(signed).and_then(|s| s.into_iter().find(|x| x.0 == 1).map(|x| x.1)).filter(|i| i.len() == 16).ok_or_else(bad)?;
    if id_of(id) != want {
        return Err("gói tải về không đúng mã tiện ích".into());
    }
    let mut msg = b"CRX3 SignedData\0".to_vec();
    msg.extend((signed.len() as u32).to_le_bytes());
    msg.extend(signed);
    msg.extend(zip);
    for (_, proof) in f.iter().filter(|x| x.0 == 2) {
        let p = fields(proof).ok_or_else(bad)?;
        let get = |k| p.iter().find(|x| x.0 == k).map(|x| x.1);
        let (Some(key), Some(sig)) = (get(1), get(2)) else { continue };
        if &Sha256::digest(key)[..16] != id {
            continue;
        }
        let pk = rsa::RsaPublicKey::from_public_key_der(key).map_err(|_| bad())?;
        let sig = Signature::try_from(sig).map_err(|_| bad())?;
        VerifyingKey::<Sha256>::new(pk).verify(&msg, &sig).map_err(|_| "chữ ký của tiện ích KHÔNG hợp lệ, đã huỷ cài đặt")?;
        return Ok((zip, key));
    }
    Err("gói tiện ích không có chữ ký của tác giả".into())
}

fn unpack(zip: &[u8], to: &Path) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|e| e.to_string())?;
    if z.len() > 20_000 {
        return Err("tiện ích có quá nhiều file".into());
    }
    let mut left = MAX_UNPACKED;
    for i in 0..z.len() {
        let f = z.by_index(i).map_err(|e| e.to_string())?;
        // enclosed_name loại bỏ "..", đường dẫn tuyệt đối và ký tự ổ đĩa
        let Some(rel) = f.enclosed_name() else { return Err("tiện ích chứa đường dẫn không an toàn".into()) };
        // Chromium từ chối thư mục _metadata khi nạp tiện ích đã giải nén
        if rel.starts_with("_metadata") || f.is_symlink() {
            continue;
        }
        let p = to.join(&rel);
        if f.is_dir() {
            std::fs::create_dir_all(&p).map_err(e)?;
            continue;
        }
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(e)?;
        }
        let mut out = std::fs::File::create(&p).map_err(e)?;
        let n = std::io::copy(&mut f.take(left + 1), &mut out).map_err(e)?;
        if n > left {
            return Err("tiện ích giải nén ra quá lớn".into());
        }
        left -= n;
    }
    Ok(())
}

// ---------------------------------------------------------------- manifest

/// Manifest của Chrome được phép có BOM và chú thích `//`, `/* */`.
fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.trim_start_matches('\u{feff}').chars().peekable();
    let mut quoted = false;
    while let Some(c) = it.next() {
        if quoted {
            out.push(c);
            match c {
                '\\' => out.extend(it.next()),
                '"' => quoted = false,
                _ => {}
            }
        } else if c == '/' && it.peek() == Some(&'/') {
            for d in it.by_ref() {
                if d == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else if c == '/' && it.peek() == Some(&'*') {
            it.next();
            let mut prev = ' ';
            for d in it.by_ref() {
                if prev == '*' && d == '/' {
                    break;
                }
                prev = d;
            }
        } else {
            quoted = c == '"';
            out.push(c);
        }
    }
    out
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&strip_comments(&std::fs::read_to_string(p).ok()?)).ok()
}

fn localize(dir: &Path, m: &Value, s: &str) -> String {
    let Some(key) = s.strip_prefix("__MSG_").and_then(|x| x.strip_suffix("__")) else { return s.to_string() };
    let def = m["default_locale"].as_str().unwrap_or("en");
    for l in ["vi", def, "en"] {
        if l.contains(['/', '\\', '.']) {
            continue;
        }
        if let Some(Value::Object(o)) = read_json(&dir.join("_locales").join(l).join("messages.json")) {
            if let Some(v) = o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).and_then(|(_, v)| v["message"].as_str()) {
                return v.to_string();
            }
        }
    }
    key.to_string()
}

/// Chỉ nhận đường dẫn nằm trong tiện ích.
fn inner(s: &str) -> String {
    let ok = !s.contains("..");
    let s = s.trim_start_matches("./").trim_start_matches('/').to_string();
    if !ok || s.contains(':') || s.contains('\\') { String::new() } else { s }
}

pub fn read(dir: &Path) -> Result<Ext, String> {
    let m = read_json(&dir.join("manifest.json")).ok_or("không đọc được manifest.json")?;
    if m["theme"].is_object() {
        return Err("đây là giao diện (theme), không phải tiện ích".into());
    }
    if m["manifest_version"].as_u64() != Some(3) {
        return Err("tiện ích đời cũ (Manifest V2) đã bị Chromium ngừng hỗ trợ".into());
    }
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let mut perms = BTreeSet::new();
    for k in ["permissions", "host_permissions"] {
        perms.extend(m[k].as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(str::to_string));
    }
    for c in m["content_scripts"].as_array().into_iter().flatten() {
        perms.extend(c["matches"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(str::to_string));
    }
    let icon = m["icons"]
        .as_object()
        .and_then(|o| {
            let mut v: Vec<(u32, String)> = o.iter().filter_map(|(k, v)| Some((k.parse().ok()?, inner(v.as_str()?)))).collect();
            v.sort();
            v.iter().find(|x| x.0 >= 48).or(v.last()).map(|x| x.1.clone())
        })
        .and_then(|p| {
            let mime = match p.rsplit('.').next()?.to_ascii_lowercase().as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                _ => return None,
            };
            let b = std::fs::read(dir.join(&p)).ok().filter(|b| b.len() < 150_000)?;
            Some(format!("data:{mime};base64,{}", B64.encode(b)))
        })
        .unwrap_or_default();
    let opt = if m["options_ui"]["page"].is_string() { &m["options_ui"]["page"] } else { &m["options_page"] };
    let short = |x: String, n: usize| x.chars().take(n).collect::<String>();
    Ok(Ext {
        name: short(localize(dir, &m, &s(&m["name"])), 100),
        version: short(s(&m["version"]), 40),
        description: short(localize(dir, &m, &s(&m["description"])), 300),
        icon,
        popup: inner(&s(&m["action"]["default_popup"])),
        options: inner(&s(opt)),
        perms,
        dir: dir.to_string_lossy().into(),
        enabled: true,
        ..Default::default()
    })
}

/// Diễn giải quyền thành câu tiếng Việt cho người dùng quyết định.
pub fn warnings(perms: &BTreeSet<String>) -> Vec<String> {
    let mut out = vec![];
    let hosts: Vec<&str> = perms.iter().map(String::as_str).filter(|p| p.contains("://") || *p == "<all_urls>").collect();
    let host = |h: &str| h.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("").to_string();
    if hosts.iter().any(|h| *h == "<all_urls>" || host(h) == "*") {
        out.push("Đọc và thay đổi mọi dữ liệu của bạn trên tất cả trang web, kể cả nội dung bạn nhập".to_string());
    } else if !hosts.is_empty() {
        let mut v: Vec<String> = hosts.iter().map(|h| host(h).trim_start_matches("*.").to_string()).filter(|h| !h.is_empty()).collect();
        v.sort();
        v.dedup();
        let list = v[..v.len().min(4)].join(", ");
        out.push(if v.len() > 4 { format!("Đọc và thay đổi dữ liệu trên {list} và {} trang khác", v.len() - 4) } else { format!("Đọc và thay đổi dữ liệu trên {list}") });
    }
    for (keys, text) in [
        (&["tabs", "webNavigation", "history", "topSites", "sessions"][..], "Xem lịch sử duyệt web của bạn"),
        (&["cookies"], "Đọc và sửa cookie, tức là cả phiên đăng nhập"),
        (&["nativeMessaging"], "Trao đổi với chương trình khác trên máy tính"),
        (&["debugger"], "Điều khiển sâu các trang đang mở (quyền gỡ lỗi)"),
        (&["proxy"], "Thay đổi đường đi của kết nối mạng (proxy)"),
        (&["management"], "Quản lý các tiện ích khác"),
        (&["privacy", "contentSettings"], "Thay đổi cài đặt riêng tư của trình duyệt"),
        (&["clipboardRead"], "Đọc nội dung bạn đã sao chép"),
        (&["downloads", "downloads.open"], "Quản lý file tải về"),
        (&["desktopCapture", "tabCapture", "pageCapture"], "Ghi lại nội dung màn hình hoặc trang"),
        (&["geolocation"], "Biết vị trí của bạn"),
        (&["bookmarks"], "Đọc và sửa dấu trang"),
    ] {
        if keys.iter().any(|k| perms.contains(*k)) {
            out.push(text.into());
        }
    }
    out
}

// ---------------------------------------------------------------- cài và cập nhật

fn query(kind: &str, id: &str, version: &str, prod: &str) -> String {
    // giá trị x=... phải được mã hoá như một tham số lồng bên trong
    format!("{UPDATE}?response={kind}&os=win&arch=x64&prod=chromecrx&prodversion={prod}&acceptformat=crx3&x=id%3D{id}%26v%3D{version}%26uc")
}

/// Tải, kiểm tra và giải nén một tiện ích vào thư mục riêng theo phiên bản. Chưa kích hoạt.
pub fn fetch(id: &str, prod: &str) -> Result<Ext, String> {
    let a = net::https_agent();
    let mut crx = vec![];
    let mut r = a.get(query("redirect", id, "0", prod)).call().map_err(|e| format!("không tải được từ Chrome Web Store: {e}"))?;
    r.body_mut().with_config().limit(MAX_CRX).reader().read_to_end(&mut crx).map_err(|e| e.to_string())?;
    if crx.is_empty() {
        return Err("Chrome Web Store không có bản phù hợp cho tiện ích này".into());
    }
    install_crx(&crx, id, &root())
}

fn install_crx(crx: &[u8], id: &str, root: &Path) -> Result<Ext, String> {
    let e = |e: std::io::Error| e.to_string();
    let (zip, key) = verify_crx(crx, id)?;
    let base = root.join(id);
    let tmp = base.join(format!("moi-{}-{}", std::process::id(), shield::now()));
    let res = (|| {
        std::fs::create_dir_all(&tmp).map_err(e)?;
        unpack(zip, &tmp)?;
        // Ghi khoá vào manifest để tiện ích giữ đúng mã như trên cửa hàng
        let mp = tmp.join("manifest.json");
        let mut m = read_json(&mp).ok_or("không đọc được manifest.json")?;
        m["key"] = Value::String(B64.encode(key));
        std::fs::write(&mp, serde_json::to_vec_pretty(&m).unwrap_or_default()).map_err(e)?;
        let mut x = read(&tmp)?;
        let ver: String = x.version.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
        let to = base.join(if ver.is_empty() { "0" } else { &ver });
        if to.exists() {
            // cùng phiên bản: giữ thư mục cũ vì WebView2 gỡ tiện ích khi file bị đổi
            let _ = std::fs::remove_dir_all(&tmp);
        } else {
            std::fs::rename(&tmp, &to).map_err(e)?;
        }
        x.dir = to.to_string_lossy().into();
        x.id = id.into();
        x.store = true;
        Ok(x)
    })();
    if res.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    res
}

pub fn get(id: String, prod: String, bus: Bus) {
    std::thread::spawn(move || {
        let r = fetch(&id, &prod);
        bus.send(CoreEv::ExtReady(r.map(Box::new)));
    });
}

/// Phiên bản mới nhất trên cửa hàng, None nếu không có bản mới.
fn newer(a: &ureq::Agent, x: &Ext, prod: &str) -> Result<Option<String>, String> {
    let t = net::get_text(a, &query("updatecheck", &x.id, &x.version, prod))?;
    Ok(parse_update(&t).filter(|v| *v != x.version))
}

fn parse_update(xml: &str) -> Option<String> {
    let tag = &xml[xml.find("<updatecheck")?..];
    let tag = &tag[..tag.find('>')?];
    let attr = |k: &str| tag.split(&format!(" {k}=\"")).nth(1).and_then(|s| s.split('"').next()).map(str::to_string);
    (attr("status")? == "ok").then(|| attr("version")).flatten()
}

/// Kiểm tra bản mới cho mọi tiện ích cài từ cửa hàng.
pub fn check_updates(prod: &str) -> Vec<Ext> {
    let a = net::https_agent();
    load()
        .into_iter()
        .filter(|x| x.store)
        .filter_map(|x| {
            newer(&a, &x, prod).ok()??;
            fetch(&x.id, prod).ok().filter(|n| n.version != x.version)
        })
        .collect()
}

/// Dọn các phiên bản cũ không còn dùng (để lại những gì mới tạo trong ngày).
pub fn clean(root: &Path, used: &[Ext]) {
    let old = |p: &Path| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() > 86_400);
    for d in std::fs::read_dir(root).into_iter().flatten().flatten() {
        if !is_id(&d.file_name().to_string_lossy()) {
            continue;
        }
        for v in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let p = v.path();
            if !used.iter().any(|x| Path::new(&x.dir) == p) && old(&p) {
                let _ = std::fs::remove_dir_all(&p);
            }
        }
        let _ = std::fs::remove_dir(d.path()); // chỉ xoá được khi đã trống
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::pkcs8::EncodePublicKey;
    use rsa::signature::{SignatureEncoding, Signer};
    use std::io::Write;

    #[test]
    fn ids() {
        let id = "ddkjiahejlhfcafbddmgiahcphecmpfh";
        assert_eq!(parse_id(id).unwrap(), id);
        assert_eq!(parse_id(&format!("https://chromewebstore.google.com/detail/ublock-origin-lite/{id}?hl=vi")).unwrap(), id);
        assert!(parse_id(&format!("https://evil.example/detail/x/{id}")).is_none());
        assert!(parse_id("ddkjiahejlhfcafbddmgiahcphecmpfz").is_none());
    }

    #[test]
    fn updates() {
        assert_eq!(parse_update(r#"<?xml?><gupdate><app appid="x"><updatecheck codebase="https://a/b.crx" status="ok" version="2.1.0" size="9"/></app></gupdate>"#).unwrap(), "2.1.0");
        assert!(parse_update(r#"<updatecheck status="noupdate"/>"#).is_none());
        assert!(parse_update("rác").is_none());
        assert!(query("redirect", "abc", "1.0", "159.0.1.2").contains("&x=id%3Dabc%26v%3D1.0%26uc"));
    }

    fn pb(tag: u64, d: &[u8]) -> Vec<u8> {
        let var = |mut v: u64| {
            let mut o = vec![];
            loop {
                let b = (v & 0x7f) as u8;
                v >>= 7;
                o.push(if v > 0 { b | 0x80 } else { b });
                if v == 0 {
                    return o;
                }
            }
        };
        [var(tag << 3 | 2), var(d.len() as u64), d.to_vec()].concat()
    }
    fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (n, c) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(c.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }
    fn crx(key: &rsa::RsaPrivateKey, zip: &[u8]) -> (Vec<u8>, String) {
        let der = key.to_public_key().to_public_key_der().unwrap().into_vec();
        let h = Sha256::digest(&der);
        let signed = pb(1, &h[..16]);
        let msg = [b"CRX3 SignedData\0".as_slice(), &(signed.len() as u32).to_le_bytes(), &signed, zip].concat();
        let sig = rsa::pkcs1v15::SigningKey::<Sha256>::new(key.clone()).sign(&msg).to_vec();
        let head = [pb(2, &[pb(1, &der), pb(2, &sig)].concat()), pb(10000, &signed)].concat();
        ([b"Cr24".as_slice(), &3u32.to_le_bytes(), &(head.len() as u32).to_le_bytes(), &head, zip].concat(), id_of(&h))
    }

    #[test]
    fn crx_roundtrip() {
        let key = rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 1024).unwrap();
        let manifest = "\u{feff}{ // chú thích\n \"manifest_version\":3,\"name\":\"__MSG_Ten__\",\"version\":\"1.2\",\"default_locale\":\"en\", /* x */ \"homepage_url\":\"https://a.b//c\",
            \"action\":{\"default_popup\":\"/ui/p.html\"},\"options_ui\":{\"page\":\"../../x\"},\"permissions\":[\"tabs\",\"storage\"],\"host_permissions\":[\"<all_urls>\"]}";
        let z = zipped(&[("manifest.json", manifest), ("_locales/en/messages.json", r#"{"ten":{"message":"Thử"}}"#), ("_metadata/v.json", "x"), ("ui/p.html", "hi")]);
        let (c, id) = crx(&key, &z);
        let root = std::env::temp_dir().join(format!("ext{}", std::process::id()));
        let x = install_crx(&c, &id, &root).unwrap();
        assert_eq!((x.name.as_str(), x.version.as_str(), x.popup.as_str(), x.options.as_str()), ("Thử", "1.2", "ui/p.html", ""));
        assert!(!Path::new(&x.dir).join("_metadata").exists() && Path::new(&x.dir).join("ui/p.html").exists());
        assert!(std::fs::read_to_string(Path::new(&x.dir).join("manifest.json")).unwrap().contains("\"key\""));
        assert_eq!(warnings(&x.perms).len(), 2);
        // sửa một byte ở phần zip, hoặc xin sai mã -> phải bị từ chối
        let mut t = c.clone();
        *t.last_mut().unwrap() ^= 1;
        assert!(install_crx(&t, &id, &root).unwrap_err().contains("KHÔNG hợp lệ"));
        assert!(install_crx(&c, "ddkjiahejlhfcafbddmgiahcphecmpfh", &root).unwrap_err().contains("không đúng mã"));
        for n in [0, 5, 12, 40, 200] {
            assert!(install_crx(&c[..n], &id, &root).is_err());
        }
        // gói cố ghi ra ngoài thư mục, và tiện ích MV2
        let (evil, i2) = crx(&key, &zipped(&[("../../evil.txt", "x")]));
        assert!(install_crx(&evil, &i2, &root).is_err() && !root.join("evil.txt").exists());
        let (old, i3) = crx(&key, &zipped(&[("manifest.json", r#"{"manifest_version":2,"name":"a","version":"9"}"#)]));
        assert!(install_crx(&old, &i3, &root).unwrap_err().contains("Manifest V2"));
        // không để lại rác
        assert_eq!(std::fs::read_dir(root.join(&id)).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(root);
    }
}
