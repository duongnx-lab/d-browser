//! Cảnh báo trang lừa đảo, đối chiếu ngay trên máy: địa chỉ bạn mở không gửi đi đâu.
//! Nguồn: hostsVN (các trang lừa đảo nhắm vào người Việt) và HaGeZi Threat Intelligence Feeds (quốc tế).
use super::shield::now;
use super::{config, net, Bus, CoreEv};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// (địa chỉ, số dòng tối thiểu để tin là file tải về nguyên vẹn)
const SOURCES: [(&str, usize); 2] = [
    ("https://raw.githubusercontent.com/bigdargon/hostsVN/master/extensions/threat/hosts", 1500),
    ("https://raw.githubusercontent.com/hagezi/dns-blocklists/main/wildcard/tif.mini-onlydomains.txt", 30_000),
];
const MAX_AGE: u64 = 6 * 3600;
/// Trong lúc trình duyệt mở, cứ chừng này lại xem danh sách có cũ không. Tải lỗi thì lần sau thử lại.
const EVERY: Duration = Duration::from_secs(10 * 60);
static BUNDLE: &[u8] = include_bytes!("../../assets/scam.bin.gz");

/// Dù danh sách có lỡ ghi thì cũng không chặn nguyên các tên miền này: nhà cung cấp chỗ đặt trang cho
/// hàng triệu người, hoặc trang lớn mà ai cũng dùng.
const NEVER: [&str; 62] = [
    "com.vn", "net.vn", "org.vn", "gov.vn", "edu.vn", "info.vn", "biz.vn", "name.vn", "pro.vn", "health.vn", "ac.vn", "id.vn", "io.vn", "ai.vn", "co.uk", "com.au", "co.jp", "co.kr", "com.br", "com.cn",
    "blogspot.com", "wordpress.com", "github.io", "github.com", "githubusercontent.com", "gitlab.io", "pages.dev", "workers.dev", "vercel.app", "netlify.app", "web.app", "firebaseapp.com", "herokuapp.com", "weebly.com", "wixsite.com", "webflow.io", "framer.website", "glitch.me", "duckdns.org", "ngrok.io", "ngrok-free.app", "amazonaws.com", "cloudfront.net", "azurewebsites.net", "windows.net",
    "google.com", "youtube.com", "facebook.com", "messenger.com", "instagram.com", "tiktok.com", "zalo.me", "telegram.org", "t.me", "microsoft.com", "apple.com", "cloudflare.com", "shopee.vn", "tiki.vn", "lazada.vn", "vnexpress.net", "chinhphu.vn",
];

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b.to_ascii_lowercase() as u64).wrapping_mul(0x0100_0000_01b3))
}

/// Danh sách chỉ giữ mã băm của tên miền: gọn (1 MB cho hơn 130.000 trang) và tra rất nhanh.
#[derive(Default)]
pub struct List {
    pub time: u64,
    set: Vec<u64>,
}

impl List {
    pub fn len(&self) -> usize {
        self.set.len()
    }
    fn new(time: u64, mut set: Vec<u64>) -> Self {
        for n in NEVER {
            let h = hash(n);
            set.retain(|x| *x != h);
        }
        set.sort_unstable();
        set.dedup();
        List { time, set }
    }
    fn parse(time: u64, texts: &[String]) -> Self {
        let v = texts.iter().flat_map(|t| t.lines()).filter_map(domain).map(|d| hash(&d)).collect();
        Self::new(time, v)
    }
    fn bytes(&self) -> Vec<u8> {
        let mut b = self.time.to_le_bytes().to_vec();
        self.set.iter().for_each(|x| b.extend(x.to_le_bytes()));
        b
    }
    fn read(b: &[u8]) -> Option<Self> {
        let mut it = b.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap()));
        let time = it.next()?;
        let set: Vec<u64> = it.collect();
        (set.len() > 1000 && set.is_sorted()).then_some(List { time, set })
    }
    /// Tên miền bị ghi trong danh sách mà máy chủ này thuộc về (chính nó hoặc tên miền cha).
    pub fn hit<'a>(&self, host: &'a str) -> Option<&'a str> {
        let mut h = host.trim_end_matches('.');
        while h.contains('.') {
            if self.set.binary_search(&hash(h)).is_ok() {
                return Some(h);
            }
            h = h.split_once('.')?.1;
        }
        None
    }
}

/// Đọc một dòng: "0.0.0.0 trang.com" hoặc chỉ "trang.com".
fn domain(l: &str) -> Option<String> {
    let l = l.split('#').next()?.trim();
    let d = l.split_whitespace().next_back()?.trim_start_matches("*.").to_ascii_lowercase();
    let ok = d.contains('.') && !d.starts_with('.') && d.len() < 254 && d.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_') && d.parse::<std::net::Ipv4Addr>().is_err();
    ok.then_some(d)
}

type Get<'a> = &'a dyn Fn(&str) -> Result<String, String>;

/// Tải các nguồn. Nguồn nào lỗi hoặc trả về nội dung bất thường thì giữ nguyên những gì đã có (`old`),
/// để một nguồn ngừng hoạt động không làm cả danh sách đứng yên. Mọi nguồn đều lỗi thì báo lỗi.
fn fetch(get: Get, old: &[u64]) -> Result<List, String> {
    let (mut texts, mut err) = (vec![], None);
    for (u, min) in SOURCES {
        match get(u) {
            Ok(t) if t.lines().filter_map(domain).count() >= min => texts.push(t),
            Ok(_) => err = Some("nội dung bất thường".to_string()),
            Err(e) => err = Some(e),
        }
    }
    match err {
        None => Ok(List::parse(now(), &texts)),
        Some(e) if texts.is_empty() => Err(e),
        Some(_) => {
            let mut l = List::parse(now(), &texts);
            l.set.extend(old);
            Ok(List::new(l.time, l.set))
        }
    }
}

fn online(u: &str) -> Result<String, String> {
    net::get_text(&net::https_agent(), u)
}

/// Danh sách mới hơn bản đang dùng (`have`), nếu có. Cửa sổ D-Browser khác vừa tải thì lấy luôn từ đĩa.
fn newer(path: &Path, have: u64, force: bool, get: Get) -> Option<List> {
    let disk = std::fs::read(path).ok().and_then(|b| List::read(&b));
    let t = now();
    // giờ ở tương lai là do đồng hồ máy từng chạy sai: coi như cũ
    let stale = |time: u64| time > t || t - time > MAX_AGE;
    if let Some(l) = disk.as_ref().filter(|l| !force && l.time > have && !stale(l.time)) {
        return List::read(&l.bytes());
    }
    if !force && !stale(have) {
        return None;
    }
    let old = disk.filter(|l| l.time >= have).unwrap_or_else(bundled);
    let l = fetch(get, &old.set).ok()?;
    save(path, &l);
    Some(l)
}

pub fn bundled() -> List {
    let mut b = vec![];
    let _ = flate2::read::GzDecoder::new(BUNDLE).read_to_end(&mut b);
    List::read(&b).unwrap_or_default()
}

/// Nạp danh sách ở luồng nền rồi tự làm mới suốt thời gian trình duyệt mở.
pub fn start(path: PathBuf, bus: Bus) {
    std::thread::spawn(move || {
        let mine = bundled();
        let l = std::fs::read(&path).ok().and_then(|b| List::read(&b)).filter(|l| l.time > mine.time).unwrap_or(mine);
        let mut have = l.time;
        bus.send(CoreEv::Scam(l));
        loop {
            if let Some(l) = newer(&path, have, false, &online) {
                have = l.time;
                bus.send(CoreEv::Scam(l));
            }
            std::thread::sleep(EVERY);
        }
    });
}

/// Người dùng bấm kiểm tra cập nhật: tải lại ngay.
pub fn refresh(path: PathBuf, bus: Bus) {
    std::thread::spawn(move || {
        if let Some(l) = newer(&path, 0, true, &online) {
            bus.send(CoreEv::Scam(l));
        }
    });
}

fn save(path: &Path, l: &List) {
    let _ = config::write_atomic(path, &l.bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lookup() {
        let l = List::parse(7, &["# x\n0.0.0.0 vietcombank-uudai.com\n0.0.0.0 zalo.me\n127.0.0.1 localhost\n".into(), "xau.example\nxau.pages.dev\npages.dev\ncom.vn\n1.2.3.4\n".into()]);
        assert_eq!(l.len(), 3);
        assert_eq!(l.hit("www.vietcombank-uudai.com"), Some("vietcombank-uudai.com"));
        assert_eq!(l.hit("a.b.XAU.example"), Some("XAU.example"));
        assert_eq!(l.hit("xau.pages.dev."), Some("xau.pages.dev"));
        for h in ["vietcombank.com.vn", "zalo.me", "chat.zalo.me", "tot.pages.dev", "example", "uudai.com", "", "1.2.3.4", "xvietcombank-uudai.com"] {
            assert_eq!(l.hit(h), None, "{h}");
        }
        assert!(List::read(&l.bytes()).is_none(), "file quá ngắn là file hỏng");
    }

    #[test]
    fn real_list() {
        let l = bundled();
        assert!(l.len() > 80_000, "{}", l.len());
        let t = std::time::Instant::now();
        for h in "google.com.vn www.google.com mail.google.com drive.google.com www.facebook.com chat.zalo.me id.zalo.me web.telegram.org vietcombank.com.vn vcbdigibank.vietcombank.com.vn bidv.com.vn www.agribank.com.vn www.vietinbank.vn techcombank.com online.mbbank.com.vn acb.com.vn sacombank.com.vn vpbank.com.vn vneid.gov.vn dichvucong.gov.vn muasamcong.mpi.gov.vn thuvienphapluat.vn luatvietnam.vn vnexpress.net dantri.com.vn tuoitre.vn thanhnien.vn 24h.com.vn kenh14.vn cafef.vn shopee.vn tiki.vn lazada.vn momo.vn zalopay.vn vnpay.vn github.com raw.githubusercontent.com wikipedia.org vi.wikipedia.org chatgpt.com claude.ai gemini.google.com outlook.live.com office.com autodesk.com voz.vn tinhte.vn thegioididong.com fptshop.com.vn cellphones.com.vn chotot.com batdongsan.com.vn vtv.vn vtc.vn nhaccuatui.com zingmp3.vn fptplay.vn garena.vn steampowered.com giaohangtietkiem.vn ghn.vn viettelpost.com.vn vnpt.vn viettel.vn mobifone.vn evn.com.vn".split(' ') {
            assert_eq!(l.hit(h), None, "chặn nhầm {h}");
        }
        eprintln!("{} trang, tra 70 lượt {:?}", l.len(), t.elapsed());
        for h in ["trangbaotuoitre.com", "vaytheoluongtechcombank.online", "membership-garena.vn"] {
            eprintln!("{h}: {:?}", l.hit(h));
        }
        assert!(l.hit("www.vaytheoluongtechcombank.online").is_some());
        assert!(List::read(&l.bytes()).is_some_and(|x| x.len() == l.len()));
    }

    #[test]
    fn keeps_itself_fresh() {
        let p = std::env::temp_dir().join(format!("dbscam-{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let many = |k: &str, n: usize| (0..n).map(|i| format!("{k}{i}.example\n")).collect::<String>();
        let vn = many("vn", 1600);
        let qt = many("qt", 31_000);
        let calls = std::cell::Cell::new(0);
        let both = |u: &str| { calls.set(calls.get() + 1); Ok(if u.contains("hostsVN") { vn.clone() } else { qt.clone() }) };
        let down = |_: &str| Err("mất mạng".to_string());
        // còn mới thì không tải; cũ mà mất mạng thì giữ bản cũ, lần sau thử lại được
        assert!(newer(&p, now() - 60, false, &both).is_none() && calls.get() == 0);
        assert!(newer(&p, now() - MAX_AGE - 5, false, &down).is_none() && !p.exists());
        let l = newer(&p, now() - MAX_AGE - 5, false, &both).unwrap();
        assert!(l.hit("vn7.example").is_some() && l.hit("qt9.example").is_some() && p.exists());
        // cửa sổ khác đã tải: dùng lại, không tải nữa
        calls.set(0);
        assert_eq!(newer(&p, 5, false, &both).unwrap().len(), l.len());
        assert_eq!(calls.get(), 0);
        // đồng hồ từng chạy sai
        std::fs::write(&p, List { time: now() + 90_000, set: l.set.clone() }.bytes()).unwrap();
        assert!(newer(&p, now() + 90_000, false, &both).is_some());
        // một nguồn hỏng hoặc trả về trang lỗi: nguồn kia vẫn được cập nhật, phần cũ còn nguyên
        let half = |u: &str| if u.contains("hostsVN") { Ok(many("moi", 1600)) } else { Ok("<html>404</html>".into()) };
        let l = newer(&p, 0, true, &half).unwrap();
        assert!(l.hit("moi3.example").is_some() && l.hit("qt9.example").is_some());
        let _ = std::fs::remove_file(&p);
    }

    /// Tải thật từ mạng:  cargo test scam_live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn scam_live() {
        let p = std::env::temp_dir().join("dbscam-live.bin");
        let _ = std::fs::remove_file(&p);
        let l = newer(&p, 1, false, &online).expect("tải được");
        println!("bản đóng gói {} trang, bản mới {} trang", bundled().len(), l.len());
        assert!(l.len() > 80_000);
    }

    /// Tạo lại assets/scam.bin.gz từ mạng:  cargo test make_scam -- --ignored
    #[test]
    #[ignore]
    fn make_scam() {
        use std::io::Write;
        let f = std::fs::File::create(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/scam.bin.gz")).unwrap();
        let mut z = flate2::write::GzEncoder::new(f, flate2::Compression::best());
        z.write_all(&fetch(&online, &[]).unwrap().bytes()).unwrap();
        z.finish().unwrap();
    }
}
