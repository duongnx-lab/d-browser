//! Cảnh báo trang lừa đảo, đối chiếu ngay trên máy: địa chỉ bạn mở không gửi đi đâu.
//! Nguồn: hostsVN (các trang lừa đảo nhắm vào người Việt) và HaGeZi Threat Intelligence Feeds (quốc tế).
use super::shield::now;
use super::{config, net, Bus, CoreEv};
use std::io::Read;
use std::path::Path;

/// (địa chỉ, số dòng tối thiểu để tin là file tải về nguyên vẹn)
const SOURCES: [(&str, usize); 2] = [
    ("https://raw.githubusercontent.com/bigdargon/hostsVN/master/extensions/threat/hosts", 1500),
    ("https://raw.githubusercontent.com/hagezi/dns-blocklists/main/wildcard/tif.mini-onlydomains.txt", 30_000),
];
const MAX_AGE: u64 = 12 * 3600;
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

fn fetch() -> Result<List, String> {
    let a = net::https_agent();
    let mut texts = vec![];
    for (u, min) in SOURCES {
        let t = net::get_text(&a, u)?;
        if t.lines().filter_map(domain).count() < min {
            return Err("nội dung bất thường".into());
        }
        texts.push(t);
    }
    Ok(List::parse(now(), &texts))
}

pub fn bundled() -> List {
    let mut b = vec![];
    let _ = flate2::read::GzDecoder::new(BUNDLE).read_to_end(&mut b);
    List::read(&b).unwrap_or_default()
}

/// Nạp danh sách ở luồng nền, rồi tải bản mới nếu đã cũ hơn 12 giờ.
pub fn start(path: std::path::PathBuf, bus: Bus) {
    std::thread::spawn(move || {
        let mine = bundled();
        let l = std::fs::read(&path).ok().and_then(|b| List::read(&b)).filter(|l| l.time > mine.time).unwrap_or(mine);
        let time = l.time;
        bus.send(CoreEv::Scam(l));
        if now().saturating_sub(time) > MAX_AGE {
            if let Ok(l) = fetch() {
                save(&path, &l);
                bus.send(CoreEv::Scam(l));
            }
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

    /// Tạo lại assets/scam.bin.gz từ mạng:  cargo test make_scam -- --ignored
    #[test]
    #[ignore]
    fn make_scam() {
        use std::io::Write;
        let f = std::fs::File::create(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/scam.bin.gz")).unwrap();
        let mut z = flate2::write::GzEncoder::new(f, flate2::Compression::best());
        z.write_all(&fetch().unwrap().bytes()).unwrap();
        z.finish().unwrap();
    }
}
