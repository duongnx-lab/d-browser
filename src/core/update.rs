//! Mỗi lần mở trình duyệt: kiểm tra các thành phần, có bản mới thì tự tải ngầm.
//! Bước kiểm tra chỉ đọc vài file mã băm nhỏ, nên không làm chậm lúc khởi động.
use super::{config, ext, net, selfup, shield, tools, Bus, CoreEv};
use serde::{Deserialize, Serialize};

const TRACKERS: &str = "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_best.txt";

/// Hai cửa sổ mở sát nhau thì chỉ một cửa sổ đi kiểm tra.
const BUSY: u64 = 120;

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct State {
    /// Lúc bắt đầu lượt kiểm tra gần nhất.
    pub started: u64,
    /// Lúc kiểm tra xong mà không lỗi gần nhất.
    pub time: u64,
    pub trackers: Vec<String>,
}

fn path() -> std::path::PathBuf {
    config::data_dir().join("update.json")
}
pub fn state() -> State {
    config::load(&path())
}

pub fn clean_trackers(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| ["udp://", "http://", "https://", "wss://"].iter().any(|p| l.starts_with(p)) && !l.contains([',', ' ', '"']))
        .filter(|l| !l.starts_with("wss://")) // aria2 không hỗ trợ WebTorrent
        .take(30)
        .map(str::to_string)
        .collect()
}

/// `force`: người dùng bấm "Kiểm tra ngay". Trả về ngay, công việc chạy ở luồng nền.
pub fn run(prod: String, bus: Bus, force: bool) {
    let mut st = state();
    let now = shield::now();
    if !force && now.saturating_sub(st.started) < BUSY {
        return;
    }
    st.started = now;
    let _ = config::save(&path(), &st);
    std::thread::spawn(move || {
        bus.send(CoreEv::Update { running: true, updated: vec![], failed: vec![] });
        let (mut updated, mut failed) = (vec![], vec![]);
        let a = net::https_agent();
        match net::get_text(&a, TRACKERS) {
            Ok(t) => {
                let v = clean_trackers(&t);
                if v.len() >= 3 {
                    st.trackers = v;
                }
            }
            Err(_) => failed.push("danh sách tracker".to_string()),
        }
        for name in tools::wanted() {
            match tools::outdated(&a, name) {
                Ok(false) => {}
                Ok(true) => {
                    let b = bus.clone();
                    let prog = |pct| b.send(CoreEv::Tool { name: name.into(), pct, done: false, error: None, quiet: true });
                    prog(0);
                    let r = tools::install_named(name, prog);
                    bus.send(CoreEv::Tool { name: name.into(), pct: 100, done: true, error: r.as_ref().err().cloned(), quiet: true });
                    match r {
                        Ok(()) => updated.push(format!("{name} {}", tools::version(name)).trim().to_string()),
                        Err(_) => failed.push(name.to_string()),
                    }
                }
                Err(_) => failed.push(name.to_string()),
            }
        }
        match selfup::check(&a, selfup::REPO, env!("CARGO_PKG_VERSION"), &selfup::dir(), selfup::installed()) {
            Ok(Some(r)) => bus.send(CoreEv::NewVersion(r)),
            Ok(None) => {}
            Err(_) => failed.push("D-Browser".to_string()),
        }
        for x in ext::check_updates(&prod) {
            bus.send(CoreEv::ExtUpdate(Box::new(x)));
        }
        if failed.is_empty() {
            st.time = shield::now();
        }
        let _ = config::save(&path(), &st);
        bus.send(CoreEv::Update { running: false, updated, failed });
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn trackers() {
        assert_eq!(super::clean_trackers("udp://a:1/announce\n\nwss://x\nrác\nhttp://b/announce,evil\nhttps://c/announce\r\n"), ["udp://a:1/announce", "https://c/announce"]);
    }

    /// Chạy thật với mạng:  LOCALAPPDATA=/tmp/xx cargo test update_flow -- --ignored --nocapture
    #[test]
    #[ignore]
    fn update_flow() {
        use super::*;
        let d = tools::dir();
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("yt-dlp.exe"), "bản cũ").unwrap();
        std::fs::write(d.join("ffmpeg.exe"), "đang dùng tốt").unwrap();
        let (bus, rx) = Bus::new(|| {});
        let wait = || loop {
            match rx.recv().unwrap() {
                CoreEv::Update { running: false, updated, failed } => return (updated, failed),
                CoreEv::Tool { quiet, .. } => assert!(quiet),
                _ => {}
            }
        };
        run("150.0.0.0".into(), bus.clone(), false);
        let (u, f) = wait();
        eprintln!("lần 1: {u:?} lỗi={f:?} tracker={}", state().trackers.len());
        // yt-dlp cũ được thay, aria2 và deno còn thiếu được bù, ffmpeg còn mới nên để yên
        assert_eq!((u.len(), f.len()), (3, 0));
        assert!(std::fs::metadata(d.join("yt-dlp.exe")).unwrap().len() > 1 << 20);
        assert_eq!(std::fs::read_to_string(d.join("ffmpeg.exe")).unwrap(), "đang dùng tốt");
        // mở thêm cửa sổ ngay sau đó thì không kiểm tra trùng; bấm tay thì có, và không tải lại gì
        run("150.0.0.0".into(), bus.clone(), false);
        assert!(rx.recv_timeout(std::time::Duration::from_secs(2)).is_err());
        let t = std::time::Instant::now();
        run("150.0.0.0".into(), bus, true);
        let (u, f) = wait();
        eprintln!("lần 2: {u:?} lỗi={f:?} trong {:?}", t.elapsed());
        assert!(u.is_empty() && f.is_empty());
    }
}
