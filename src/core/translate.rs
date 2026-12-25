//! Dịch trang qua dịch vụ công khai của Google Dịch (*.translate.goog). Chỉ địa chỉ trang được gửi đi;
//! Google tự tải trang đó nên không thấy cookie hay phiên đăng nhập của người dùng.
use url::Url;

/// (mã, tên tiếng Việt, tên bản địa)
pub const LANGS: [(&str, &str, &str); 87] = [
    ("vi", "Tiếng Việt", "Tiếng Việt"), ("en", "Tiếng Anh", "English"), ("zh-CN", "Tiếng Trung (giản thể)", "简体中文"), ("zh-TW", "Tiếng Trung (phồn thể)", "繁體中文"),
    ("ja", "Tiếng Nhật", "日本語"), ("ko", "Tiếng Hàn", "한국어"), ("fr", "Tiếng Pháp", "Français"), ("de", "Tiếng Đức", "Deutsch"),
    ("ru", "Tiếng Nga", "Русский"), ("es", "Tiếng Tây Ban Nha", "Español"), ("pt", "Tiếng Bồ Đào Nha", "Português"), ("it", "Tiếng Ý", "Italiano"),
    ("th", "Tiếng Thái", "ไทย"), ("lo", "Tiếng Lào", "ລາວ"), ("km", "Tiếng Khmer", "ខ្មែរ"), ("my", "Tiếng Miến Điện", "မြန်မာ"),
    ("id", "Tiếng Indonesia", "Bahasa Indonesia"), ("ms", "Tiếng Mã Lai", "Bahasa Melayu"), ("tl", "Tiếng Philippines", "Filipino"), ("hi", "Tiếng Hindi", "हिन्दी"),
    ("bn", "Tiếng Bengal", "বাংলা"), ("ar", "Tiếng Ả Rập", "العربية"), ("fa", "Tiếng Ba Tư", "فارسی"), ("he", "Tiếng Do Thái", "עברית"),
    ("tr", "Tiếng Thổ Nhĩ Kỳ", "Türkçe"), ("uk", "Tiếng Ukraina", "Українська"), ("pl", "Tiếng Ba Lan", "Polski"), ("cs", "Tiếng Séc", "Čeština"),
    ("hu", "Tiếng Hungary", "Magyar"), ("ro", "Tiếng Romania", "Română"), ("nl", "Tiếng Hà Lan", "Nederlands"), ("sv", "Tiếng Thuỵ Điển", "Svenska"),
    ("da", "Tiếng Đan Mạch", "Dansk"), ("fi", "Tiếng Phần Lan", "Suomi"), ("no", "Tiếng Na Uy", "Norsk"), ("el", "Tiếng Hy Lạp", "Ελληνικά"),
    ("sk", "Tiếng Slovak", "Slovenčina"), ("bg", "Tiếng Bulgaria", "Български"), ("hr", "Tiếng Croatia", "Hrvatski"), ("sr", "Tiếng Serbia", "Српски"),
    ("sl", "Tiếng Slovenia", "Slovenščina"), ("bs", "Tiếng Bosnia", "Bosanski"), ("mk", "Tiếng Macedonia", "Македонски"), ("sq", "Tiếng Albania", "Shqip"),
    ("be", "Tiếng Belarus", "Беларуская"), ("lt", "Tiếng Litva", "Lietuvių"), ("lv", "Tiếng Latvia", "Latviešu"), ("et", "Tiếng Estonia", "Eesti"),
    ("is", "Tiếng Iceland", "Íslenska"), ("ga", "Tiếng Ireland", "Gaeilge"), ("cy", "Tiếng Wales", "Cymraeg"), ("ca", "Tiếng Catalan", "Català"),
    ("gl", "Tiếng Galicia", "Galego"), ("eu", "Tiếng Basque", "Euskara"), ("hy", "Tiếng Armenia", "Հայերեն"), ("ka", "Tiếng Gruzia", "ქართული"),
    ("az", "Tiếng Azerbaijan", "Azərbaycan"), ("kk", "Tiếng Kazakh", "Қазақ"), ("ky", "Tiếng Kyrgyz", "Кыргызча"), ("uz", "Tiếng Uzbek", "Oʻzbek"),
    ("tg", "Tiếng Tajik", "Тоҷикӣ"), ("tk", "Tiếng Turkmen", "Türkmen"), ("mn", "Tiếng Mông Cổ", "Монгол"), ("ug", "Tiếng Duy Ngô Nhĩ", "ئۇيغۇرچە"),
    ("ur", "Tiếng Urdu", "اردو"), ("ne", "Tiếng Nepal", "नेपाली"), ("si", "Tiếng Sinhala", "සිංහල"), ("ta", "Tiếng Tamil", "தமிழ்"),
    ("te", "Tiếng Telugu", "తెలుగు"), ("kn", "Tiếng Kannada", "ಕನ್ನಡ"), ("ml", "Tiếng Malayalam", "മലയാളം"), ("mr", "Tiếng Marathi", "मराठी"),
    ("gu", "Tiếng Gujarati", "ગુજરાતી"), ("pa", "Tiếng Punjab", "ਪੰਜਾਬੀ"), ("hmn", "Tiếng H'Mông", "Hmoob"), ("jw", "Tiếng Java", "Basa Jawa"),
    ("su", "Tiếng Sunda", "Basa Sunda"), ("ceb", "Tiếng Cebuano", "Cebuano"), ("sw", "Tiếng Swahili", "Kiswahili"), ("af", "Tiếng Afrikaans", "Afrikaans"),
    ("am", "Tiếng Amhara", "አማርኛ"), ("ha", "Tiếng Hausa", "Hausa"), ("zu", "Tiếng Zulu", "isiZulu"), ("ku", "Tiếng Kurd", "Kurdî"),
    ("ht", "Tiếng Creole Haiti", "Kreyòl ayisyen"), ("la", "Tiếng Latin", "Latina"), ("eo", "Quốc tế ngữ", "Esperanto"),
];
const SUFFIX: &str = ".translate.goog";

pub fn is_lang(l: &str) -> bool {
    LANGS.iter().any(|x| x.0 == l)
}

/// Địa chỉ gốc của một trang đang xem bản dịch.
pub fn original(u: &str) -> Option<String> {
    let p = Url::parse(u).ok()?;
    let enc = p.host_str()?.strip_suffix(SUFFIX)?;
    // "a-b.vn" được mã hoá thành "a--b-vn"
    let host = enc.replace("--", "\0").replace('-', ".").replace('\0', "-");
    let http = p.query_pairs().any(|(k, v)| k == "_x_tr_sch" && v == "http");
    let mut o = Url::parse(&format!("{}://{host}", if http { "http" } else { "https" })).ok()?;
    o.set_path(p.path());
    let q: Vec<String> = p.query().unwrap_or("").split('&').filter(|x| !x.is_empty() && !x.starts_with("_x_tr_")).map(str::to_string).collect();
    if !q.is_empty() {
        o.set_query(Some(&q.join("&")));
    }
    o.set_fragment(p.fragment());
    Some(o.to_string())
}

/// Địa chỉ xem bản dịch. Đang ở bản dịch khác thì đổi ngôn ngữ.
pub fn translated(u: &str, lang: &str) -> Option<String> {
    if !is_lang(lang) {
        return None;
    }
    let base = original(u).unwrap_or_else(|| u.to_string());
    let p = Url::parse(&base).ok()?;
    let host = match p.host()? {
        url::Host::Domain(d) if !super::urls::is_local(&p) && p.port().is_none() => d.replace('-', "--").replace('.', "-"),
        _ => return None, // Google không tới được máy nội bộ
    };
    let mut o = Url::parse(&format!("https://{host}{SUFFIX}")).ok()?;
    o.set_path(p.path());
    let mut q: Vec<String> = p.query().filter(|q| !q.is_empty()).map(str::to_string).into_iter().collect();
    if p.scheme() == "http" {
        q.push("_x_tr_sch=http".into());
    }
    q.push(format!("_x_tr_sl=auto&_x_tr_tl={lang}&_x_tr_hl=vi"));
    o.set_query(Some(&q.join("&")));
    o.set_fragment(p.fragment());
    Some(o.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let t = translated("https://en.wikipedia.org/wiki/Rust?a=1#x", "vi").unwrap();
        assert_eq!(t, "https://en-wikipedia-org.translate.goog/wiki/Rust?a=1&_x_tr_sl=auto&_x_tr_tl=vi&_x_tr_hl=vi#x");
        for u in ["https://en.wikipedia.org/wiki/Rust?a=1#x", "http://my-site.co.jp/a%20b", "https://a--b.vn/", "https://x.vn/?q=%E1%BA%A1&b"] {
            let t = translated(u, "ja").unwrap();
            assert_eq!(original(&t).unwrap(), u, "{t}");
            assert!(translated(&t, "ko").unwrap().contains("_x_tr_tl=ko") && !translated(&t, "ko").unwrap().contains("_x_tr_tl=ja"));
        }
        for u in ["http://localhost/", "http://192.168.1.1/", "https://a.vn:8443/", "about:blank"] {
            assert!(translated(u, "vi").is_none(), "{u}");
        }
        assert!(translated("https://a.vn/", "xx").is_none() && original("https://a.vn/").is_none());
        let mut c: Vec<_> = LANGS.iter().map(|l| l.0).collect();
        c.sort();
        c.dedup();
        assert_eq!(c.len(), LANGS.len());
    }
}
