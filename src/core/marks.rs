//! Dấu trang: thư mục, nhập từ trình duyệt khác hoặc file HTML, xuất ra HTML.
use super::urls;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    /// Đường dẫn thư mục, dạng "Công việc/Dự toán"; rỗng là nằm ngoài cùng.
    pub folder: String,
}

/// (tên, thư mục hồ sơ trong %LOCALAPPDATA%)
const BROWSERS: [(&str, &str); 5] = [
    ("Chrome", "Google/Chrome/User Data"),
    ("Edge", "Microsoft/Edge/User Data"),
    ("Cốc Cốc", "CocCoc/Browser/User Data"),
    ("Brave", "BraveSoftware/Brave-Browser/User Data"),
    ("Vivaldi", "Vivaldi/User Data"),
];

/// Các hồ sơ trình duyệt khác trên máy có dấu trang. Chỉ đọc file dấu trang, không động tới mật khẩu.
/// Chrome mới để dấu trang của tài khoản Google trong file riêng, nên một hồ sơ có thể có hai file.
pub fn sources(base: PathBuf) -> Vec<(String, Vec<PathBuf>)> {
    let mut out = vec![];
    for (name, dir) in BROWSERS {
        let mut v: Vec<(String, Vec<PathBuf>)> = std::fs::read_dir(base.join(dir))
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| (d.file_name().to_string_lossy().into_owned(), ["Bookmarks", "AccountBookmarks"].map(|f| d.path().join(f)).into_iter().filter(|p| p.is_file()).collect::<Vec<_>>()))
            .filter(|x| !x.1.is_empty())
            .collect();
        v.sort();
        let many = v.len() > 1;
        out.extend(v.into_iter().map(|(prof, p)| (if many { format!("{name} ({prof})") } else { name.to_string() }, p)));
    }
    out
}

pub fn read_sources(files: &[PathBuf]) -> Result<Vec<Bookmark>, String> {
    let mut out = vec![];
    for p in files {
        merge(&mut out, from_chromium(&std::fs::read_to_string(p).map_err(|e| e.to_string())?));
    }
    Ok(out)
}

fn folder(parent: &str, name: &str) -> String {
    let n = name.replace('/', "-").trim().to_string();
    match (parent.is_empty(), n.is_empty()) {
        (true, _) => n,
        (_, true) => parent.into(),
        _ => format!("{parent}/{n}"),
    }
}

pub fn from_chromium(json: &str) -> Vec<Bookmark> {
    fn walk(n: &Value, dir: &str, out: &mut Vec<Bookmark>) {
        for c in n["children"].as_array().into_iter().flatten() {
            let name = c["name"].as_str().unwrap_or("");
            if c["type"] == "folder" {
                walk(c, &folder(dir, name), out);
            } else if let Some(u) = c["url"].as_str().filter(|u| urls::is_web(u)) {
                out.push(Bookmark { title: name.into(), url: u.into(), folder: dir.into() });
            }
        }
    }
    let v: Value = serde_json::from_str(json).unwrap_or_default();
    let mut out = vec![];
    walk(&v["roots"]["bookmark_bar"], "", &mut out);
    walk(&v["roots"]["other"], "Khác", &mut out);
    walk(&v["roots"]["synced"], "Điện thoại", &mut out);
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Định dạng Netscape mà Firefox, Chrome, Edge... đều xuất ra.
pub fn from_html(s: &str) -> Vec<Bookmark> {
    let mut out = vec![];
    let mut dirs: Vec<String> = vec![];
    let mut pending: Option<String> = None;
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let Some(e) = rest.find('>') else { break };
        let (tag, after) = (&rest[..e], &rest[e + 1..]);
        let low = tag.to_ascii_lowercase();
        let text = || unescape(after.split('<').next().unwrap_or("").trim());
        if low.starts_with("h3") {
            // thanh dấu trang của trình duyệt cũ thành cấp ngoài cùng
            pending = Some(if low.contains("personal_toolbar_folder=\"true\"") { String::new() } else { text() });
        } else if low.starts_with("dl") {
            let parent = dirs.last().cloned().unwrap_or_default();
            dirs.push(folder(&parent, &pending.take().unwrap_or_default()));
        } else if low.starts_with("/dl") {
            dirs.pop();
        } else if low.starts_with("a ") {
            if let Some(p) = low.find("href=\"") {
                let u = unescape(tag[p + 6..].split('"').next().unwrap_or(""));
                if urls::is_web(&u) {
                    out.push(Bookmark { title: text(), url: u, folder: dirs.last().cloned().unwrap_or_default() });
                }
            }
        }
        rest = after;
    }
    out
}

pub fn to_html(v: &[Bookmark]) -> String {
    let mut s = String::from("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n");
    fn dir(v: &[Bookmark], at: &str, s: &mut String) {
        s.push_str("<DL><p>\n");
        let mut subs: Vec<&str> = v
            .iter()
            .filter_map(|b| if at.is_empty() { Some(b.folder.as_str()) } else { b.folder.strip_prefix(at)?.strip_prefix('/') })
            .filter_map(|r| r.split('/').next())
            .filter(|x| !x.is_empty())
            .collect();
        subs.sort();
        subs.dedup();
        for d in subs {
            s.push_str(&format!("<DT><H3>{}</H3>\n", escape(d)));
            dir(v, &folder(at, d), s);
        }
        for b in v.iter().filter(|b| b.folder == at) {
            s.push_str(&format!("<DT><A HREF=\"{}\">{}</A>\n", escape(&b.url), escape(&b.title)));
        }
        s.push_str("</DL><p>\n");
    }
    dir(v, "", &mut s);
    s
}

/// Gộp, bỏ qua địa chỉ đã có. Trả về số mục thêm mới.
pub fn merge(have: &mut Vec<Bookmark>, new: Vec<Bookmark>) -> usize {
    let mut seen: std::collections::HashSet<String> = have.iter().map(|b| b.url.clone()).collect();
    let n = have.len();
    have.extend(new.into_iter().filter(|b| seen.insert(b.url.clone())));
    have.len() - n
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiles() {
        let d = std::env::temp_dir().join(format!("bm{}", std::process::id()));
        let j = |u: &str| format!(r#"{{"roots":{{"bookmark_bar":{{"children":[{{"type":"url","name":"{u}","url":"https://{u}/"}}]}}}}}}"#);
        for (p, f, u) in [("Default", "Bookmarks", "a.vn"), ("Default", "AccountBookmarks", "b.vn"), ("Profile 1", "AccountBookmarks", "c.vn")] {
            let p = d.join("Google/Chrome/User Data").join(p);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join(f), j(u)).unwrap();
        }
        let s = sources(d.clone());
        assert_eq!(s.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Chrome (Default)", "Chrome (Profile 1)"]);
        assert_eq!(read_sources(&s[0].1).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn import_export() {
        let j = r#"{"roots":{"bookmark_bar":{"children":[{"type":"url","name":"A","url":"https://a.vn/"},{"type":"folder","name":"Việc/làm","children":[{"type":"folder","name":"Con","children":[{"type":"url","name":"B & <b>","url":"https://b.vn/?x=1&y=\"2\""}]},{"type":"url","name":"js","url":"javascript:alert(1)"}]}]},"other":{"children":[{"type":"url","name":"C","url":"https://c.vn/"}]}}}"#;
        let v = from_chromium(j);
        assert_eq!(v.iter().map(|b| (b.title.as_str(), b.folder.as_str())).collect::<Vec<_>>(), [("A", ""), ("B & <b>", "Việc-làm/Con"), ("C", "Khác")]);
        // xuất rồi nhập lại phải giữ nguyên
        let mut back = from_html(&to_html(&v));
        let mut v2 = v.clone();
        back.sort_by(|a, b| a.url.cmp(&b.url));
        v2.sort_by(|a, b| a.url.cmp(&b.url));
        assert_eq!(back, v2);
        let ff = "<DL><p>\n<DT><H3 ADD_DATE=\"1\" PERSONAL_TOOLBAR_FOLDER=\"true\">Bookmarks Toolbar</H3>\n<DL><p><DT><A HREF=\"https://x.vn/\" ICON=\"data:\">X</A>\n<DT><H3>Y</H3><DL><p><DT><A HREF=\"http://z.vn/\">Z</A></DL><p></DL><p></DL>";
        assert_eq!(from_html(ff).iter().map(|b| b.folder.as_str()).collect::<Vec<_>>(), ["", "Y"]);
        let mut h = vec![v[0].clone()];
        assert_eq!(merge(&mut h, v), 2);
        assert!(from_html("<a href=\"").is_empty() && from_chromium("rác").is_empty());
    }
}
