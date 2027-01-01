//! Nhận ra link giả mạo chỉ bằng cách đọc địa chỉ, không gửi gì đi đâu: tên miền nhái thương hiệu,
//! chữ cái trông giống nhau, tên cơ quan nhà nước ở tên miền không phải gov.vn, mánh dùng ký tự @.
//! Danh sách đen luôn chậm hơn kẻ lừa đảo vài giờ; phần này bắt được trang vừa dựng xong.
use url::{Host, Url};

#[derive(Clone, PartialEq, Debug)]
pub struct Fake {
    /// Tên thương hiệu bị nhái; rỗng nếu lý do không gắn với thương hiệu nào.
    pub brand: String,
    /// Trang thật.
    pub real: String,
    pub why: Why,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Why {
    /// Tên miền có tên thương hiệu nhưng không phải của họ.
    Name,
    /// Viết gần giống hoặc dùng chữ cái trông giống.
    Look,
    /// Giả cơ quan nhà nước.
    Gov,
    /// Tên trang thật nằm trước ký tự @ để đánh lừa mắt.
    At,
}

impl Why {
    pub fn code(self) -> &'static str {
        match self {
            Why::Name => "name",
            Why::Look => "look",
            Why::Gov => "gov",
            Why::At => "at",
        }
    }
}

/// (chữ nhận ra trong tên miền, tên hiển thị, các tên miền thật; cái đầu là trang chính)
type Brand = (&'static str, &'static str, &'static [&'static str]);

/// Ngân hàng, ví: chỉ cần có tên trong một tên miền không phải của họ là đáng ngờ.
const MONEY: &[Brand] = &[
    ("vietcombank", "Vietcombank", &["vietcombank.com.vn", "vietcombank.vn", "vietcombankcorp.com.vn"]),
    ("vcbdigibank", "Vietcombank", &["vietcombank.com.vn"]),
    ("techcombank", "Techcombank", &["techcombank.com", "techcombank.com.vn", "techcombank.vn", "techcombanklife.com.vn"]),
    ("vietinbank", "VietinBank", &["vietinbank.vn", "vietinbank.com.vn", "vietinbankbd.com.vn", "vietinbanksc.com.vn"]),
    ("agribank", "Agribank", &["agribank.com.vn", "agribank.com"]),
    ("sacombank", "Sacombank", &["sacombank.com.vn", "sacombank.com", "sacombank-sbj.com", "sacombanksbl.com.vn", "sacombank.com.kh", "sacombank.com.la", "isacombank.com.vn"]),
    ("mbbank", "MB Bank", &["mbbank.com.vn", "mbbank.vn", "mbbank.com.kh", "mbbank.com.la"]),
    ("vpbank", "VPBank", &["vpbank.com.vn", "vpbankonline.vn", "vpbanks.com.vn", "vpbankneo.com", "vpbank.vn"]),
    ("tpbank", "TPBank", &["tpb.vn", "tpbank.com.vn", "tpbank.vn"]),
    ("hdbank", "HDBank", &["hdbank.com.vn", "hdbank.vn"]),
    ("vietabank", "VietABank", &["vietabank.com.vn"]),
    ("shinhanbank", "Shinhan Bank", &["shinhan.com.vn", "shinhan.com", "shinhanbank.com"]),
    ("lienvietpostbank", "LPBank", &["lienvietpostbank.com.vn", "lpbank.com.vn"]),
    ("bidvsmartbanking", "BIDV", &["bidv.com.vn"]),
    ("zalopay", "ZaloPay", &["zalopay.vn", "zalopay.com.vn"]),
    ("vnpay", "VNPAY", &["vnpay.vn", "vnpayment.vn", "vnpaytest.vn"]),
    ("viettelmoney", "Viettel Money", &["viettelmoney.vn"]),
];

/// Tên ngắn hoặc hay gặp: phải đứng riêng một từ và đi kèm từ gợi ý lừa đảo.
const COMMON: &[Brand] = &[
    ("bidv", "BIDV", &["bidv.com.vn", "bidv.vn"]),
    ("eximbank", "Eximbank", &["eximbank.com.vn", "eximbank.vn", "eximbank.com", "eximbankindia.in", "eximbank.gov.cn", "eximbank.gov.tr", "eximbank.gov.tw", "eximbank.ro", "eximbank.com.my", "eximbank.com.tr"]),
    ("acb", "ACB", &["acb.com.vn"]),
    ("vib", "VIB", &["vib.com.vn"]),
    ("momo", "MoMo", &["momo.vn"]),
    ("shopee", "Shopee", &["shopee.vn", "shopee.com", "shopee.sg", "shopee.co.id", "shopee.co.th", "shopee.com.my", "shopee.ph", "shopee.tw", "shopee.com.br", "shopeemobile.com", "shopeefood.vn", "shopeepay.vn"]),
    ("lazada", "Lazada", &["lazada.vn", "lazada.com", "lazada.sg", "lazada.co.id", "lazada.co.th", "lazada.com.my", "lazada.com.ph"]),
    ("tiki", "Tiki", &["tiki.vn"]),
    ("dienmayxanh", "Điện Máy Xanh", &["dienmayxanh.com"]),
    ("thegioididong", "Thế Giới Di Động", &["thegioididong.com"]),
    ("garena", "Garena", &["garena.vn", "garena.com", "garena.sg"]),
    ("zalo", "Zalo", &["zalo.me", "zalo.vn", "zaloapp.com", "zalo.cloud"]),
    ("viettel", "Viettel", &["viettel.vn", "viettel.com.vn", "viettelpost.com.vn", "viettelpost.vn", "viettelstore.vn", "viettelcloud.vn", "vietteltelecom.vn"]),
    ("facebook", "Facebook", &["facebook.com", "fb.com", "facebook.net", "facebookmail.com", "facebookcorewwwi.onion", "facebook-hardware.com"]),
    ("instagram", "Instagram", &["instagram.com"]),
    ("whatsapp", "WhatsApp", &["whatsapp.com", "whatsapp.net"]),
    ("telegram", "Telegram", &["telegram.org", "telegram.me", "t.me", "telegram.dog"]),
    ("tiktok", "TikTok", &["tiktok.com", "tiktokshop.com", "tiktokv.com"]),
    ("google", "Google", &["google.com", "google.com.vn", "withgoogle.com", "googleapis.com", "googleusercontent.com", "googlesource.com", "googleblog.com"]),
    ("gmail", "Gmail", &["gmail.com", "google.com"]),
    ("youtube", "YouTube", &["youtube.com", "youtube-nocookie.com", "youtu.be"]),
    ("apple", "Apple", &["apple.com", "icloud.com", "apple-cloudkit.com"]),
    ("icloud", "iCloud", &["icloud.com", "apple.com", "icloud-content.com"]),
    ("microsoft", "Microsoft", &["microsoft.com", "microsoftonline.com", "microsoftstore.com", "live.com"]),
    ("paypal", "PayPal", &["paypal.com", "paypalobjects.com", "paypal.me", "paypal-corp.com"]),
    ("netflix", "Netflix", &["netflix.com", "nflxext.com"]),
    ("binance", "Binance", &["binance.com", "binance.us", "binance.vision", "binance.org"]),
    ("amazon", "Amazon", &["amazon.com", "amazonaws.com", "amazon-adsystem.com"]),
    ("steamcommunity", "Steam", &["steamcommunity.com", "steampowered.com"]),
];

/// Tên đủ dài để so chính tả: sai một chữ là nhái chứ khó là trùng hợp.
const SPELL: &[&str] = &[
    "vietcombank", "techcombank", "vietinbank", "agribank", "sacombank", "facebook", "instagram", "microsoft", "whatsapp", "telegram", "netflix", "steamcommunity", "dienmayxanh", "thegioididong", "google", "youtube", "paypal", "shopee", "lazada",
];

/// Tên thật sự tồn tại dù viết gần giống.
const REAL: &[&str] = &["telegraf", "telegrama", "telegraph", "agrobank", "agricbank", "shacombank", "fakebook", "facetook", "casebook"];

/// Từ hay đi kèm tên thương hiệu trong link lừa đảo.
const BAIT: &[&str] = &[
    "login", "signin", "dangnhap", "verify", "verification", "xacthuc", "xacminh", "xacnhan", "secure", "security", "baomat", "account", "accounts", "taikhoan", "support", "hotro", "help", "helpcenter", "cskh", "chamsockhachhang", "khachhang",
    "khoathe", "mothe", "thetindung", "rutthe", "nangcap", "nanghanmuc", "hanmuc", "vayvon", "vaytien", "vaynhanh", "vay", "hoantien", "nhanthuong", "trungthuong", "tangqua", "nhanqua", "quatang", "trian", "khuyenmai", "uudai", "sukien", "event", "giftcode",
    "napthe", "napgame", "smartbanking", "ibanking", "ebanking", "banking", "internetbanking", "otp", "smartotp", "update", "capnhat", "recovery", "unlock", "wallet", "payment", "thanhtoan", "tuyendung", "tuyenctv", "congtacvien", "ctv", "copyright", "appeal", "bonus", "gift", "reward",
];

/// Tên cơ quan, dịch vụ công: chỉ có ở gov.vn (hoặc các trang thật liệt kê dưới đây).
const STATE: &[(&str, &str, &str)] = &[
    ("dichvucong", "Cổng Dịch vụ công", "dichvucong.gov.vn"),
    ("vneid", "VNeID", "vneid.gov.vn"),
    ("vssid", "VssID", "baohiemxahoi.gov.vn"),
    ("bocongan", "Bộ Công an", "bocongan.gov.vn"),
    ("baohiemxahoi", "Bảo hiểm xã hội", "baohiemxahoi.gov.vn"),
    ("tongcucthue", "Cơ quan thuế", "gdt.gov.vn"),
    ("thuedientu", "Cơ quan thuế", "thuedientu.gdt.gov.vn"),
    ("chinhphu", "Chính phủ", "chinhphu.vn"),
    ("cucthue", "Cơ quan thuế", "gdt.gov.vn"),
];
/// Trang hợp pháp không nằm ở gov.vn nhưng có tên giống cơ quan nhà nước.
const STATE_OK: &[&str] = &["chinhphu.vn", "baochinhphu.vn", "thuvienphapluat.vn", "dichvucong.me"];

const FREE: &[&str] = &["pages.dev", "workers.dev", "web.app", "firebaseapp.com", "github.io", "gitlab.io", "vercel.app", "netlify.app", "herokuapp.com", "weebly.com", "wixsite.com", "webflow.io", "blogspot.com", "wordpress.com", "glitch.me", "duckdns.org", "ngrok.io", "ngrok-free.app", "godaddysites.com", "r2.dev", "framer.website", "square.site"];

fn under(host: &str, d: &str) -> bool {
    host == d || host.strip_suffix(d).is_some_and(|x| x.ends_with('.'))
}

/// (tên đăng ký, đuôi): "a.b.com.vn" -> ("b", "com.vn")
fn split(host: &str) -> Option<(&str, &str)> {
    if let Some(f) = FREE.iter().find(|f| under(host, f)) {
        let head = host.strip_suffix(f)?.strip_suffix('.')?;
        return Some((head.rsplit('.').next()?, &host[host.len() - f.len()..]));
    }
    let l: Vec<&str> = host.split('.').collect();
    let n = l.len();
    let two = n >= 3 && l[n - 1].len() == 2 && matches!(l[n - 2], "com" | "net" | "org" | "edu" | "gov" | "co" | "ac" | "info" | "biz" | "name" | "pro" | "health" | "id" | "io" | "ai" | "or" | "ne" | "go");
    let k = if two { 2 } else { 1 };
    let name = *l.get(n.checked_sub(k + 1)?)?;
    Some((name, &host[host.len() - l[n - k..].join(".").len()..]))
}

/// Đưa chữ trông giống nhau về cùng một dạng: Cyrillic, Hy Lạp, chữ có dấu, số thay chữ.
fn plain(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        o.push(match c {
            'а' | 'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'â' | 'ă' | 'ä' | 'å' | 'ā' | 'ą' | 'α' | 'ɑ' | 'ấ' | 'ầ' | 'ậ' | 'ắ' | 'ằ' | 'ặ' => 'a',
            'в' | 'ь' | 'β' | 'ḅ' | 'ƅ' => 'b',
            'с' | 'ç' | 'ć' | 'č' | 'ϲ' | 'ċ' => 'c',
            'ԁ' | 'đ' | 'ḍ' | 'ď' => 'd',
            'е' | 'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' | 'ế' | 'ề' | 'ệ' | 'є' => 'e',
            'ɡ' | 'ġ' | 'ģ' | 'ğ' => 'g',
            'һ' | 'ḥ' | 'ħ' => 'h',
            'і' | 'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' | 'î' | 'ï' | 'ı' | 'ι' | 'ӏ' | 'į' => 'i',
            'ј' => 'j',
            'к' | 'κ' | 'ḳ' | 'ķ' => 'k',
            'ł' | 'ḷ' | 'ļ' | 'ĺ' => 'l',
            'м' | 'ṃ' => 'm',
            'п' | 'ո' | 'ñ' | 'ń' | 'ņ' | 'ṇ' | 'η' => 'n',
            'о' | 'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ơ' | 'ö' | 'ø' | 'ō' | 'ο' | 'օ' | 'ố' | 'ồ' | 'ộ' | 'ớ' | 'ờ' | 'ợ' => 'o',
            'р' | 'ρ' | 'ṗ' => 'p',
            'ԛ' => 'q',
            'г' | 'ṛ' | 'ř' => 'r',
            'ѕ' | 'ś' | 'š' | 'ş' | 'ṣ' | 'ș' => 's',
            'т' | 'τ' | 'ţ' | 'ť' | 'ț' | 'ṭ' => 't',
            'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ü' | 'û' | 'ū' | 'υ' | 'ս' => 'u',
            'ν' | 'ѵ' | 'ṿ' => 'v',
            'ԝ' | 'ẁ' | 'ẃ' | 'ŵ' => 'w',
            'х' | 'χ' => 'x',
            'у' | 'ý' | 'ỳ' | 'ỷ' | 'ỹ' | 'ỵ' | 'γ' | 'ÿ' => 'y',
            'ż' | 'ź' | 'ž' => 'z',
            c => c,
        });
    }
    o
}
fn digits(s: &str) -> String {
    s.replace('0', "o").replace(['1', '!'], "l").replace('3', "e").replace('5', "s").replace("rn", "m").replace("vv", "w")
}

/// Khoảng cách chính tả đúng bằng 1: thêm, bớt, thay một chữ hoặc đảo hai chữ cạnh nhau.
fn near(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a == b || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let i = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (x, y) = (&a[i..], &b[i..]);
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Equal => x[1..] == y[1..] || (x.len() > 1 && x[0] == y[1] && x[1] == y[0] && x[2..] == y[2..]),
        std::cmp::Ordering::Less => *x == y[1..],
        std::cmp::Ordering::Greater => x[1..] == *y,
    }
}

fn brand(key: &str) -> Option<&'static Brand> {
    MONEY.iter().chain(COMMON).find(|b| b.0 == key)
}
fn fake(b: &Brand, why: Why) -> Option<Fake> {
    Some(Fake { brand: b.1.into(), real: b.2[0].into(), why })
}

fn official(host: &str) -> bool {
    under(host, "gov.vn") || under(host, "edu.vn") || STATE_OK.iter().any(|d| under(host, d)) || MONEY.iter().chain(COMMON).any(|b| b.2.iter().any(|d| under(host, d)))
}

/// Địa chỉ này có dấu hiệu giả mạo không.
pub fn check(url: &str) -> Option<Fake> {
    let u = Url::parse(url).ok()?;
    let Some(Host::Domain(h)) = u.host() else { return None };
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let host = h.trim_end_matches('.').to_ascii_lowercase();
    // https://vietcombank.com.vn@trang-xau.com : phần trước @ chỉ là tên đăng nhập
    let user = u.username().to_ascii_lowercase();
    if user.contains('.') && !user.contains("%40") && split(&user).is_some() && super::urls::address(&user).is_some() && !under(&host, &user) {
        return Some(Fake { brand: String::new(), real: user, why: Why::At });
    }
    if official(&host) {
        return None;
    }
    let (name, tld) = split(&host)?;
    let uni = idna::domain_to_unicode(&host).0;
    let odd = !uni.is_ascii();
    let flat = plain(&uni);
    let uname = split(&flat).map(|x| x.0.to_string()).unwrap_or_else(|| name.into());

    // tên thật đặt làm tên miền con: vietcombank.com.vn.dangnhap.top
    let pre = format!(".{}", flat.strip_suffix(tld).unwrap_or(&flat));
    for b in MONEY.iter().chain(COMMON) {
        if b.2.iter().any(|d| d.contains('.') && d.len() > 7 && pre.contains(&format!(".{d}.")) || pre.contains(&format!(".{}-", d)) && d.len() > 7) {
            return fake(b, Why::Name);
        }
    }
    // cơ quan nhà nước
    let head = flat.strip_suffix(tld).unwrap_or(&flat).trim_end_matches('.');
    let words: Vec<&str> = head.split(['.', '-', '_']).filter(|w| !w.is_empty()).collect();
    let gov = words.iter().any(|w| matches!(*w, "gov" | "govn" | "govvn" | "vngov")) || head.contains("gov.vn") || head.contains("gov-vn");
    for (k, n, real) in STATE {
        let joined = head.replace(['-', '_'], "");
        if joined.split('.').any(|l| l.contains(k)) && (gov || matches!(*k, "vneid" | "dichvucong" | "vssid" | "bocongan")) {
            return Some(Fake { brand: (*n).into(), real: (*real).into(), why: Why::Gov });
        }
    }
    if gov && (head.contains("gov.vn") || head.contains("gov-vn")) {
        return Some(Fake { brand: "gov.vn".into(), real: "dichvucong.gov.vn".into(), why: Why::Gov });
    }
    // chữ nước ngoài hoặc số trông giống chữ, sai một chữ
    let looks = digits(&uname);
    for k in SPELL {
        let Some(b) = brand(k) else { continue };
        if (looks == *k && (odd || uname != *k)) || (k.len() >= 8 && near(&uname, k) && !REAL.contains(&uname.as_str())) {
            return fake(b, Why::Look);
        }
    }
    // tên ngân hàng trong tên miền không phải của họ
    let joined = head.replace(['-', '_'], "");
    for b in MONEY {
        let hit = if b.0.len() >= 8 { joined.split('.').any(|l| l.contains(b.0)) } else { words.contains(&b.0) || words.iter().any(|w| w.strip_prefix(b.0).or(w.strip_suffix(b.0)).is_some_and(|r| BAIT.contains(&r))) };
        if hit {
            return fake(b, Why::Name);
        }
    }
    // thương hiệu khác: phải kèm từ mồi
    for b in COMMON {
        let own = words.contains(&b.0);
        let glued = words.iter().any(|w| w.strip_prefix(b.0).or(w.strip_suffix(b.0)).is_some_and(|r| BAIT.contains(&r)));
        let bait = words.iter().any(|w| *w != b.0 && BAIT.contains(w)) || BAIT.iter().any(|x| x.len() >= 7 && joined.contains(x));
        if glued && b.0.len() >= 4 || own && bait {
            return fake(b, Why::Name);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn why(u: &str) -> Option<Why> {
        check(&format!("https://{u}/")).map(|f| f.why)
    }

    #[test]
    fn catches() {
        for (u, w) in [
            ("vietcombank-xacthuc.com", Why::Name),
            ("www.vietcombank.com.vn.dangnhap.top", Why::Name),
            ("vietcombank.top", Why::Name),
            ("the-techcombank.vaynhanh.online", Why::Name),
            ("bidv-smartbanking.xyz", Why::Name),
            ("acb.chamsocthe-uudai-tructuyen-thang10.com.vn", Why::Name),
            ("mbbank-hotro.pages.dev", Why::Name),
            ("facebook-login.xyz", Why::Name),
            ("shopee-tangqua.com", Why::Name),
            ("lazadatuyendung.com", Why::Name),
            ("facebook.com-verify.top", Why::Name),
            ("faceb00k.com", Why::Look),
            ("g00gle.com", Why::Look),
            ("vietcornbank.com", Why::Look),
            ("vietcombamk.com", Why::Look),
            ("xn--fcebook-2fg.com", Why::Look),
            ("techcombnak.vn", Why::Look),
            ("dichvucong-gov.com", Why::Gov),
            ("vneid-gov.org", Why::Gov),
            ("dichvucong.gov.vn.xyz.top", Why::Gov),
            ("vneid.cc", Why::Gov),
            ("tongcucthue.gov-vn.cc", Why::Gov),
        ] {
            assert_eq!(why(u), Some(w), "{u}");
        }
        let f = check("https://vietcombank.com.vn@trang-xau.com/dang-nhap").unwrap();
        assert_eq!((f.why, f.real.as_str()), (Why::At, "vietcombank.com.vn"));
        assert_eq!(check("https://vietcombank-xacthuc.com").unwrap().real, "vietcombank.com.vn");
    }

    #[test]
    fn leaves_alone() {
        for u in "vietcombank.com.vn vcbdigibank.vietcombank.com.vn techcombank.com vietinbank.vn ipay.vietinbank.vn agribank.com.vn e-banking.agribank.com.vn sacombank.com.vn online.mbbank.com.vn neo.vpbank.com.vn vietbank.com.vn vietabank.com.vn seabank.com.vn bacabank.com.vn kienlongbank.com namabank.com.vn saigonbank.com.vn pvcombank.com.vn
            dichvucong.gov.vn vneid.gov.vn chinhphu.vn baochinhphu.vn xaydungchinhsach.chinhphu.vn thuedientu.gdt.gov.vn muasamcong.mpi.gov.vn thuvienphapluat.vn luatvietnam.vn hotrohoso.dauthau.workers.dev
            facebook.com www.facebook.com m.facebook.com developers.facebook.com accounts.google.com support.google.com google.com.vn google.co.jp support.apple.com appleid.apple.com login.microsoftonline.com login.live.com account.microsoft.com chat.zalo.me id.zalo.me momo.vn business.momo.vn shopee.vn banhang.shopee.vn help.shopee.vn
            applebees.com pineapple.com grapple.vn googleplex.com momotaro.jp tikitech.vn vibrant.com acbl.org fakebook.com.vn notebook.vn textbook.com casebook.org amazon.co.uk amazon.de paypal-community.com telegraph.co.uk telegraf.rs agrobank.uz shacombank.com.hk eximbankbd.com vietinbanksc.com.vn netflixprize.com microcenter.com
            vnexpress.net tuoitre.vn github.com stackoverflow.com autodesk.com forums.autodesk.com nhaxinh.com xaydung.gov.vn gov.uk www.gov.sg data.gov usa.gov hochiminhcity.gov.vn vay.vn ngan-hang.com"
            .split_whitespace()
        {
            assert_eq!(check(&format!("https://{u}/")), None, "{u}");
        }
        for u in ["https://ten@facebook.com/", "https://a:b@192.168.1.1/", "https://ten%40gmail.com@ftp.vn/", "file:///C:/vietcombank-x.com", "", "https://1.2.3.4/"] {
            assert_eq!(check(u), None, "{u}");
        }
    }

    /// Đo trên danh sách thật:  PHISH_OK=... PHISH_BAD=... cargo test phish_measure -- --ignored --nocapture
    #[test]
    #[ignore]
    fn phish_measure() {
        for (k, limit) in [("PHISH_OK", 1_000_000), ("PHISH_BAD", 1_000_000)] {
            let Ok(p) = std::env::var(k) else { continue };
            let t = std::fs::read_to_string(p).unwrap();
            let v: Vec<&str> = t.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_whitespace().next_back()).take(limit).collect();
            let now = std::time::Instant::now();
            let hits: Vec<_> = v.iter().enumerate().filter_map(|(i, d)| check(&format!("https://{d}/")).map(|f| (i, *d, f))).collect();
            println!("{k}: {} / {} ({:?})", hits.len(), v.len(), now.elapsed());
            for (i, d, f) in &hits {
                println!("{k} #{i} {d} -> {} {:?}", f.brand, f.why);
            }
        }
    }
}
