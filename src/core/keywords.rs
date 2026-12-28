//! Từ khoá tìm nhanh: gõ "yt nhạc không lời" ở thanh địa chỉ để tìm thẳng trên YouTube.
use super::urls;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Keyword {
    pub key: String,
    pub name: String,
    /// Địa chỉ tìm kiếm, %s là chỗ đặt nội dung cần tìm.
    pub url: String,
}

pub const MAX: usize = 60;

/// Chọn từ khoá không trùng chữ hay gõ khi tìm kiếm bình thường.
pub fn defaults() -> Vec<Keyword> {
    [
        ("yt", "YouTube", "https://www.youtube.com/results?search_query=%s"),
        ("tv", "Thư viện Pháp luật", "https://thuvienphapluat.vn/page/tim-van-ban.aspx?keyword=%s&match=True&area=0"),
        ("wiki", "Wikipedia", "https://vi.wikipedia.org/w/index.php?search=%s"),
        ("map", "Google Maps", "https://www.google.com/maps/search/%s"),
        ("img", "Google Hình ảnh", "https://www.google.com/search?udm=2&q=%s"),
        ("gt", "Google Dịch", "https://translate.google.com/?sl=auto&tl=vi&op=translate&text=%s"),
        ("sp", "Shopee", "https://shopee.vn/search?keyword=%s"),
        ("gh", "GitHub", "https://github.com/search?type=repositories&q=%s"),
    ]
    .map(|(k, n, u)| Keyword { key: k.into(), name: n.into(), url: u.into() })
    .to_vec()
}

/// Chuẩn hoá và kiểm tra; None nếu không dùng được.
pub fn clean(key: &str, name: &str, url: &str) -> Option<Keyword> {
    let key = key.trim().to_lowercase();
    if key.is_empty() || key.chars().count() > 12 || !key.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let raw = url.trim();
    if raw.matches("%s").count() != 1 || raw.len() > 1000 {
        return None;
    }
    // kiểm tra phần còn lại là địa chỉ web thật, và %s không nằm ở tên máy chủ
    let probe = urls::address(&raw.replace("%s", "dbrowser0"))?;
    if urls::host(&probe).contains("dbrowser0") {
        return None;
    }
    let name: String = name.trim().chars().take(60).collect();
    Some(Keyword { name: if name.is_empty() { urls::host(&probe).trim_start_matches("www.").into() } else { name }, url: probe.replace("dbrowser0", "%s"), key })
}

/// (từ khoá khớp, nội dung cần tìm, địa chỉ kết quả)
pub fn expand<'a>(list: &'a [Keyword], input: &str) -> Option<(&'a Keyword, String, String)> {
    let (k, q) = input.trim().split_once(char::is_whitespace)?;
    let q = q.trim();
    let w = list.iter().find(|w| w.key == k.to_lowercase())?;
    if q.is_empty() {
        return None;
    }
    // dạng %20 dùng được cả trong đường dẫn lẫn phần tham số, khác với dấu +
    let enc = url::form_urlencoded::byte_serialize(q.as_bytes()).collect::<String>().replace('+', "%20");
    Some((w, q.into(), w.url.replace("%s", &enc)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keywords() {
        let d = defaults();
        assert!(d.iter().all(|k| clean(&k.key, &k.name, &k.url).as_ref() == Some(k)), "từ khoá có sẵn phải hợp lệ");
        let go = |s: &str| expand(&d, s).map(|x| x.2);
        assert_eq!(go("YT  nhạc không lời & 50%").unwrap(), "https://www.youtube.com/results?search_query=nh%E1%BA%A1c%20kh%C3%B4ng%20l%E1%BB%9Di%20%26%2050%25");
        assert_eq!(go("map hải dương/a?b").unwrap(), "https://www.google.com/maps/search/h%E1%BA%A3i%20d%C6%B0%C6%A1ng%2Fa%3Fb");
        for s in ["yt", "yt ", "ytb abc", "vnexpress.net", "xin yt abc", ""] {
            assert_eq!(go(s), None, "{s}");
        }
        assert_eq!(clean(" Lvn ", "", "luatvietnam.vn/tim?q=%s").unwrap(), Keyword { key: "lvn".into(), name: "luatvietnam.vn".into(), url: "https://luatvietnam.vn/tim?q=%s".into() });
        for (k, u) in [("a b", "a.vn/%s"), ("", "a.vn/%s"), ("x", "a.vn/"), ("x", "javascript:alert(%s)"), ("x", "https://%s.vn/"), ("x", "%s"), ("x.y", "a.vn/%s"), ("x", "a.vn/%s/%s")] {
            assert!(clean(k, "", u).is_none(), "{k} {u}");
        }
    }
}
