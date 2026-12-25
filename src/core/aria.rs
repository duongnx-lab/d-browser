//! Tăng tốc tải file bằng aria2: chia file thành nhiều đoạn, tải song song nhiều kết nối.
//! aria2c chạy như tiến trình con, điều khiển qua JSON-RPC chỉ nghe ở 127.0.0.1 và có mã bí mật ngẫu nhiên.
use super::{config, hide_console, tools, Bus, CoreEv};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// SHA-256 của aria2c.exe 1.37.0 chính thức (trong gói đã ghim ở tools.rs).
#[cfg_attr(not(windows), allow(dead_code))]
pub const ARIA2C_SHA256: &str = "be2099c214f63a3cb4954b09a0becd6e2e34660b886d4c898d260febfe9d70c2";
/// Số ô của bản đồ phân đoạn gửi cho giao diện.
const MAP: usize = 96;

#[derive(Clone, Debug)]
pub struct Job {
    pub key: u32,
    pub url: String,
    pub dir: String,
    pub name: String,
    pub user_agent: String,
    pub referer: String,
    pub cookie: String,
    pub connections: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Magnet(String),
    File(Vec<u8>),
}

#[derive(Clone, Debug)]
pub struct Torrent {
    pub key: u32,
    pub source: Source,
    pub dir: String,
    /// Số thứ tự các file cần tải; None nghĩa là sẽ hỏi người dùng.
    pub select: Option<Vec<u32>>,
    /// Tải xong thì chia sẻ lại tới tỉ lệ 1.0.
    pub seed: bool,
    pub trackers: Vec<String>,
}

pub enum Cmd {
    Add(Box<Job>),
    AddTorrent(Box<Torrent>),
    Select(u32, Vec<u32>),
    /// Ngừng chia sẻ nhưng giữ file đã tải.
    StopSeed(u32),
    Pause(u32),
    Resume(u32),
    /// Huỷ và xoá phần đã tải dở.
    Cancel(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Active,
    Waiting,
    Paused,
    Done,
    Error,
    /// Đang hỏi các máy khác để lấy danh sách file của link magnet.
    Meta,
    /// Chờ người dùng chọn file.
    Pick,
    Seeding,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bt {
    pub name: String,
    pub seeders: u32,
    pub upload: u64,
    /// (số thứ tự, tên, dung lượng, được chọn, đường dẫn đầy đủ)
    pub files: Vec<(u32, String, u64, bool, String)>,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub key: u32,
    pub state: State,
    pub total: u64,
    pub done: u64,
    pub speed: u64,
    pub conns: u32,
    pub path: String,
    pub error: String,
    /// Mỗi phần tử 0..=9: mức hoàn thành của một ô.
    pub map: Vec<u8>,
    pub bt: Option<Bt>,
    next_gid: String,
}

struct Rpc {
    agent: ureq::Agent,
    url: String,
    secret: String,
    child: Child,
}

impl Drop for Rpc {
    fn drop(&mut self) {
        // Tạm dừng tất cả để aria2 ghi file .aria2 (tải tiếp được ở lần sau), rồi tắt luôn;
        // lệnh shutdown của aria2 cố ý chờ 3 giây nên không dùng.
        if self.call("aria2.forcePauseAll", vec![]).is_ok() {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(3) {
                match self.call("aria2.getGlobalStat", vec![]) {
                    Ok(v) if v["numActive"].as_str() != Some("0") => std::thread::sleep(Duration::from_millis(40)),
                    _ => break,
                }
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn random_hex() -> String {
    let mut b = [0u8; 24];
    getrandom::fill(&mut b).expect("hệ điều hành không cấp được số ngẫu nhiên");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Rpc {
    fn start(exe: &Path) -> Result<Rpc, String> {
        #[cfg(windows)]
        {
            let mut f = std::fs::File::open(exe).map_err(|e| e.to_string())?;
            if tools::sha256(&mut f).map_err(|e| e.to_string())? != ARIA2C_SHA256 {
                return Err("aria2c.exe không đúng bản chính thức (sai SHA-256), từ chối chạy".into());
            }
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
        let secret = random_hex();
        // Mã bí mật đi qua file cấu hình tạm (xoá ngay khi aria2 chạy) thay vì dòng lệnh,
        // vì dòng lệnh hiện ra trong Task Manager.
        let dir = config::data_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let conf = dir.join(format!("aria2-{}.conf", random_hex()));
        let text = format!(
            "enable-rpc=true\nrpc-listen-port={port}\nrpc-secret={secret}\nrpc-listen-all=false\nrpc-allow-origin-all=false\n\
             stop-with-process={}\ncheck-certificate=true\ncontinue=true\nauto-file-renaming=true\nallow-overwrite=false\n\
             file-allocation=none\nmin-split-size=1M\npiece-length=1M\nmax-concurrent-downloads=5\nmax-tries=5\nretry-wait=2\n\
             connect-timeout=15\ntimeout=30\nfollow-torrent=false\nfollow-metalink=false\nenable-dht=true\nenable-dht6=false\n\
             dht-file-path={}\ndht-entry-point=dht.transmissionbt.com:6881\nlisten-port=49200-49999\ndht-listen-port=49200-49999\n\
             enable-peer-exchange=true\nbt-enable-lpd=false\nbt-max-peers=100\nbt-request-peer-speed-limit=20M\n\
             bt-tracker-connect-timeout=10\nbt-tracker-timeout=20\nmax-overall-upload-limit=1M\nbt-remove-unselected-file=true\n\
             bt-save-metadata=false\nrpc-save-upload-metadata=false\nrpc-max-request-size=32M\nno-netrc=true\nauto-save-interval=10\nquiet=true\n",
            std::process::id(),
            dir.join("dht.dat").display()
        );
        let text = match super::net::proxy() {
            Some(p) => format!("{text}all-proxy={p}\nno-proxy=localhost,127.0.0.1,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16\n"),
            None => text,
        };
        std::fs::write(&conf, text).map_err(|e| e.to_string())?;
        let child = hide_console(Command::new(exe).arg(format!("--conf-path={}", conf.display())))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let child = match child {
            Ok(c) => c,
            Err(e) => {
                let _ = std::fs::remove_file(&conf);
                return Err(format!("không chạy được aria2: {e}"));
            }
        };
        let agent = ureq::Agent::config_builder().proxy(None).timeout_global(Some(Duration::from_secs(5))).build().new_agent();
        let mut r = Rpc { agent, url: format!("http://127.0.0.1:{port}/jsonrpc"), secret, child };
        for _ in 0..100 {
            if r.call("aria2.getVersion", vec![]).is_ok() {
                let _ = std::fs::remove_file(&conf);
                return Ok(r);
            }
            if !matches!(r.child.try_wait(), Ok(None)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = std::fs::remove_file(&conf);
        Err("aria2 không phản hồi".into())
    }

    fn call(&self, method: &str, mut params: Vec<Value>) -> Result<Value, String> {
        params.insert(0, json!(format!("token:{}", self.secret)));
        let body = json!({"jsonrpc":"2.0","id":"d","method":method,"params":params}).to_string();
        let mut resp = self
            .agent
            .post(&self.url)
            .config()
            .http_status_as_error(false)
            .build()
            .header("Content-Type", "application/json")
            .send(body)
            .map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(&resp.body_mut().read_to_string().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        match v.get("error") {
            Some(e) => Err(e["message"].as_str().unwrap_or("lỗi aria2").to_string()),
            None => Ok(v["result"].clone()),
        }
    }

    fn add(&self, j: &Job) -> Result<String, String> {
        let clean = |s: &str| s.replace(['\r', '\n'], " ");
        let mut o = json!({
            "dir": j.dir, "out": j.name,
            "split": j.connections.to_string(),
            "max-connection-per-server": j.connections.clamp(1, 16).to_string(),
        });
        if !j.user_agent.is_empty() {
            o["user-agent"] = json!(clean(&j.user_agent));
        }
        if !j.referer.is_empty() {
            o["referer"] = json!(clean(&j.referer));
        }
        if !j.cookie.is_empty() {
            o["header"] = json!([format!("Cookie: {}", clean(&j.cookie))]);
        }
        self.call("aria2.addUri", vec![json!([j.url]), o]).map(|g| g.as_str().unwrap_or("").to_string())
    }

    fn add_torrent(&self, t: &Torrent) -> Result<String, String> {
        let mut o = json!({ "dir": t.dir, "pause-metadata": "true" });
        if t.seed {
            o["seed-ratio"] = json!("1.0");
        } else {
            o["seed-time"] = json!("0");
        }
        let private = matches!(&t.source, Source::File(b) if b.windows(12).any(|w| w == b"7:privatei1e"));
        // torrent riêng tư chỉ được dùng tracker của chính nó
        if !t.trackers.is_empty() && !private {
            o["bt-tracker"] = json!(t.trackers.join(","));
        }
        if let Some(s) = &t.select {
            o["select-file"] = json!(join(s));
        }
        let r = match &t.source {
            Source::Magnet(m) => self.call("aria2.addUri", vec![json!([m]), o]),
            Source::File(b) => {
                if t.select.is_none() {
                    o["pause"] = json!("true");
                }
                use base64::Engine as _;
                self.call("aria2.addTorrent", vec![json!(base64::engine::general_purpose::STANDARD.encode(b)), json!([]), o])
            }
        };
        r.map(|g| g.as_str().unwrap_or("").to_string())
            .map_err(|e| if e.contains("already registered") { "Torrent này đã có trong danh sách tải".into() } else { e })
    }

    fn choose(&self, gid: &str, files: &[u32]) -> Result<(), String> {
        self.call("aria2.changeOption", vec![json!(gid), json!({"select-file": join(files)})])?;
        self.call("aria2.unpause", vec![json!(gid)]).map(|_| ())
    }

    fn remove(&self, key: u32, gid: &str) {
        let _ = self.call("aria2.forceRemove", vec![json!(gid)]);
        for _ in 0..40 {
            match self.status(key, gid) {
                Ok(s) if s.state != State::Error => std::thread::sleep(Duration::from_millis(50)),
                _ => break,
            }
        }
        let _ = self.call("aria2.removeDownloadResult", vec![json!(gid)]);
    }

    fn status(&self, key: u32, gid: &str) -> Result<Status, String> {
        let keys = ["status", "totalLength", "completedLength", "downloadSpeed", "connections", "bitfield", "numPieces", "files", "errorMessage", "errorCode", "followedBy", "bittorrent", "infoHash", "numSeeders", "uploadSpeed", "dir", "seeder"];
        let v = self.call("aria2.tellStatus", vec![json!(gid), json!(keys)])?;
        let n = |k: &str| v[k].as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let mut state = match v["status"].as_str().unwrap_or("") {
            "active" => State::Active,
            "waiting" => State::Waiting,
            "paused" => State::Paused,
            "complete" => State::Done,
            _ => State::Error,
        };
        let mut path = v["files"][0]["path"].as_str().unwrap_or("").to_string();
        let bt = v["infoHash"].is_string().then(|| {
            let dir = v["dir"].as_str().unwrap_or("").replace('\\', "/");
            let name = v["bittorrent"]["info"]["name"].as_str().unwrap_or("").to_string();
            let multi = v["bittorrent"]["mode"] == "multi";
            let files = v["files"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| {
                    let p = f["path"].as_str().unwrap_or("").replace('\\', "/");
                    let rel = p.strip_prefix(&dir).unwrap_or(&p).trim_start_matches('/');
                    let rel = if multi { rel.strip_prefix(&name).unwrap_or(rel).trim_start_matches('/') } else { rel };
                    let num = |k: &str| f[k].as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                    (num("index") as u32, rel.to_string(), num("length"), f["selected"] == "true", p.clone())
                })
                .collect();
            if multi {
                path = format!("{dir}/{name}");
            }
            Bt { name, seeders: n("numSeeders") as u32, upload: n("uploadSpeed"), files }
        });
        if bt.is_some() && state == State::Active {
            if v["bittorrent"]["info"].is_null() {
                state = State::Meta;
            } else if v["seeder"] == "true" {
                state = State::Seeding;
            }
        }
        Ok(Status {
            bt,
            next_gid: v["followedBy"][0].as_str().unwrap_or("").to_string(),
            key,
            state,
            total: n("totalLength"),
            done: n("completedLength"),
            speed: n("downloadSpeed"),
            conns: n("connections") as u32,
            path,
            error: if state == State::Error { explain(v["errorCode"].as_str().unwrap_or(""), v["errorMessage"].as_str().unwrap_or("")) } else { String::new() },
            map: shrink(v["bitfield"].as_str().unwrap_or(""), n("numPieces") as usize),
        })
    }
}

fn explain(code: &str, msg: &str) -> String {
    match code {
        "3" | "4" => "Không tìm thấy file trên máy chủ".into(),
        "9" => "Ổ đĩa không đủ chỗ trống".into(),
        "19" => "Không phân giải được tên miền".into(),
        "22" => "Máy chủ từ chối (có thể link đã hết hạn)".into(),
        "24" => "Máy chủ yêu cầu đăng nhập".into(),
        "2" => "Quá thời gian chờ".into(),
        "13" => "Đã có file cùng tên trong thư mục tải về".into(),
        "12" | "11" => "Mục này đang được tải rồi".into(),
        "6" => "Lỗi mạng".into(),
        _ if msg.is_empty() => "Tải thất bại".into(),
        _ => msg.chars().take(160).collect(),
    }
}

/// Rút gọn bitfield (hex) của aria2 thành MAP ô, mỗi ô 0..=9.
fn shrink(hex: &str, pieces: usize) -> Vec<u8> {
    if pieces == 0 || hex.len() * 4 < pieces {
        return vec![];
    }
    let h = hex.as_bytes();
    let bit = |i: usize| (h[i / 4] as char).to_digit(16).unwrap_or(0) >> (3 - i % 4) & 1;
    let cells = pieces.min(MAP);
    (0..cells)
        .map(|c| {
            let (a, b) = (c * pieces / cells, (c + 1) * pieces / cells);
            ((a..b).map(bit).sum::<u32>() as usize * 9 / (b - a)) as u8
        })
        .collect()
}

fn join(s: &[u32]) -> String {
    s.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

struct Entry {
    gid: String,
    watch: bool,
    /// Some(None): torrent chưa biết chọn file nào. Some(Some(..)): đã chọn.
    select: Option<Option<Vec<u32>>>,
    /// Vừa có thông tin từ magnet và đang tạm dừng chờ chọn file.
    fresh: bool,
}

pub struct Aria {
    tx: Option<Sender<Cmd>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Aria {
    pub fn new(bus: Bus) -> Self {
        Self::with_exe(bus, || tools::find("aria2"))
    }
    fn with_exe(bus: Bus, exe: impl Fn() -> Option<PathBuf> + Send + 'static) -> Self {
        let (tx, rx) = channel();
        Aria { tx: Some(tx), thread: Some(std::thread::spawn(move || run(rx, bus, exe))) }
    }
    pub fn send(&self, c: Cmd) {
        if let Some(t) = &self.tx {
            let _ = t.send(c);
        }
    }
}

impl Drop for Aria {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(rx: Receiver<Cmd>, bus: Bus, exe: impl Fn() -> Option<PathBuf>) {
    let mut rpc: Option<Rpc> = None;
    let mut jobs: HashMap<u32, Entry> = HashMap::new();
    let mut soon = false;
    loop {
        let cmd = if jobs.values().any(|j| j.watch) {
            match rx.recv_timeout(Duration::from_millis(if soon { 20 } else { 400 })) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(_) => break,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        };
        soon = false;
        let mut start = |key: u32, select, f: &dyn Fn(&Rpc) -> Result<String, String>| {
            if rpc.as_mut().is_some_and(|r| !matches!(r.child.try_wait(), Ok(None))) {
                rpc = None;
            }
            let res = (|| {
                if rpc.is_none() {
                    rpc = Some(Rpc::start(&exe().ok_or("chưa cài aria2")?)?);
                }
                f(rpc.as_ref().unwrap())
            })();
            match res {
                Ok(gid) => {
                    jobs.insert(key, Entry { gid, watch: true, select, fresh: false });
                }
                Err(error) => bus.send(CoreEv::AriaFailed { key, error }),
            }
        };
        match cmd {
            Some(Cmd::Add(j)) => start(j.key, None, &|r| r.add(&j)),
            Some(Cmd::AddTorrent(t)) => start(t.key, Some(t.select.clone()), &|r| r.add_torrent(&t)),
            Some(Cmd::Select(k, files)) => {
                if let (Some(r), Some(j)) = (&rpc, jobs.get_mut(&k)) {
                    if r.choose(&j.gid, &files).is_ok() {
                        j.select = Some(Some(files));
                        j.watch = true;
                    }
                }
            }
            Some(Cmd::Pause(k)) => {
                if let (Some(r), Some(j)) = (&rpc, jobs.get_mut(&k)) {
                    let _ = r.call("aria2.forcePause", vec![json!(j.gid)]);
                    j.watch = true;
                }
            }
            Some(Cmd::Resume(k)) => {
                if let (Some(r), Some(j)) = (&rpc, jobs.get_mut(&k)) {
                    let _ = r.call("aria2.unpause", vec![json!(j.gid)]);
                    j.watch = true;
                }
            }
            Some(Cmd::StopSeed(k)) => {
                if let (Some(r), Some(j)) = (&rpc, jobs.remove(&k)) {
                    if let Ok(mut s) = r.status(k, &j.gid) {
                        r.remove(k, &j.gid);
                        s.state = State::Done;
                        bus.send(CoreEv::Aria(vec![s]));
                    }
                }
            }
            Some(Cmd::Cancel(k)) => {
                if let (Some(r), Some(j)) = (&rpc, jobs.remove(&k)) {
                    let s = r.status(k, &j.gid);
                    r.remove(k, &j.gid);
                    if let Ok(s) = s {
                        match &s.bt {
                            Some(bt) => remove_partial_torrent(&s.path, &bt.files.iter().map(|f| f.4.clone()).collect::<Vec<_>>()),
                            None if !s.path.is_empty() => remove_partial(&s.path),
                            None => {}
                        }
                    }
                }
            }
            None => {}
        }
        let Some(r) = &rpc else { continue };
        let mut out = vec![];
        for (k, j) in jobs.iter_mut().filter(|j| j.1.watch) {
            let mut s = r.status(*k, &j.gid).unwrap_or_else(|e| Status {
                key: *k, state: State::Error, total: 0, done: 0, speed: 0, conns: 0, path: String::new(), error: format!("aria2 đã dừng: {e}"), map: vec![], bt: None, next_gid: String::new(),
            });
            // Lấy xong thông tin magnet: aria2 tạo một lượt tải mới cho nội dung thật
            if !s.next_gid.is_empty() && j.select.is_some() {
                let _ = r.call("aria2.removeDownloadResult", vec![json!(j.gid)]);
                j.gid = std::mem::take(&mut s.next_gid);
                j.fresh = true;
                soon = true;
                continue;
            }
            if s.state == State::Paused {
                if let (Some(sel), Some(bt)) = (&mut j.select, &s.bt) {
                    if !bt.files.is_empty() && sel.is_none() {
                        if bt.files.len() == 1 {
                            *sel = Some(vec![bt.files[0].0]);
                            let _ = r.choose(&j.gid, &[bt.files[0].0]);
                            soon = true;
                            continue;
                        }
                        s.state = State::Pick;
                    } else if let (true, Some(v)) = (j.fresh, sel.as_ref()) {
                        // magnet tải tiếp từ phiên trước: áp lại lựa chọn cũ
                        j.fresh = false;
                        let _ = r.choose(&j.gid, v);
                        soon = true;
                        continue;
                    }
                }
            }
            // Chọn một phần torrent thì aria2 để lại file điều khiển dù đã tải đủ phần cần
            if s.state == State::Done && s.bt.is_some() {
                let _ = r.call("aria2.removeDownloadResult", vec![json!(j.gid)]);
                let _ = std::fs::remove_file(format!("{}.aria2", s.path));
            }
            j.watch = matches!(s.state, State::Active | State::Waiting | State::Meta | State::Seeding);
            out.push(s);
        }
        if !out.is_empty() {
            bus.send(CoreEv::Aria(out));
        }
    }
}

/// Dọn phần tải dở của torrent: chỉ những file có tên trong torrent, chỉ khi còn file điều khiển,
/// và chỉ xoá thư mục đã trống. File khác nằm chung thư mục không bị đụng tới.
pub fn remove_partial_torrent(root: &str, files: &[String]) {
    let ctl = format!("{root}.aria2");
    if root.is_empty() || !Path::new(&ctl).is_file() {
        return;
    }
    let root = Path::new(root);
    let mut dirs = std::collections::BTreeSet::new();
    for f in files {
        let p = Path::new(f);
        if p != root && !p.starts_with(root) {
            continue;
        }
        for _ in 0..20 {
            if std::fs::remove_file(p).is_ok() || !p.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        dirs.extend(p.ancestors().skip(1).take_while(|a| a.starts_with(root)).map(Path::to_path_buf));
    }
    for d in dirs.iter().rev() {
        let _ = std::fs::remove_dir(d);
    }
    let _ = std::fs::remove_file(ctl);
}

/// Xoá file tải dở. Chỉ xoá khi còn file điều khiển .aria2 đi kèm, tức là chắc chắn chưa tải xong.
pub fn remove_partial(path: &str) {
    let ctl = format!("{path}.aria2");
    if Path::new(&ctl).is_file() {
        for _ in 0..20 {
            if std::fs::remove_file(path).is_ok() || !Path::new(path).exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = std::fs::remove_file(ctl);
    }
}

/// Đánh dấu "tải từ Internet" để SmartScreen / Defender kiểm tra khi mở file.
/// Trình duyệt thường tự làm việc này, còn aria2 và yt-dlp thì không.
pub fn mark_of_the_web(path: &str, url: Option<&str>) {
    if cfg!(windows) {
        let mut s = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
        if let Some(u) = url {
            // bỏ phần ?... vì link tải hay chứa mã truy cập tạm thời
            s += &format!("HostUrl={}\r\n", u.split(['?', '#', '\r', '\n']).next().unwrap_or(""));
        }
        let _ = std::fs::write(format!("{path}:Zone.Identifier"), s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::net;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::{Arc, Mutex};

    #[test]
    fn bitmap() {
        assert_eq!(shrink("f0", 8), vec![9, 9, 9, 9, 0, 0, 0, 0]);
        assert_eq!(shrink("", 8), Vec::<u8>::new());
        let m = shrink(&"f".repeat(100), 400);
        assert_eq!((m.len(), m.iter().all(|x| *x == 9)), (MAP, true));
    }

    type Log = Arc<Mutex<Vec<String>>>;
    /// Máy chủ thử: hỗ trợ Range, đòi cookie, và một link chuyển hướng sang "máy" khác.
    fn server(data: Arc<Vec<u8>>, redirect: Option<String>, slow: bool) -> (u16, Log) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let log: Log = Default::default();
        let lg = log.clone();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (data, redirect, lg) = (data.clone(), redirect.clone(), lg.clone());
                std::thread::spawn(move || {
                    let mut rd = BufReader::new(s.try_clone().unwrap());
                    let mut w = s;
                    loop {
                        let mut head = String::new();
                        while !head.ends_with("\r\n\r\n") {
                            if rd.read_line(&mut head).unwrap_or(0) == 0 {
                                return;
                            }
                        }
                        lg.lock().unwrap().push(head.to_lowercase());
                        if let Some(r) = &redirect {
                            let _ = write!(w, "HTTP/1.1 302 F\r\nLocation: {r}\r\nContent-Length: 0\r\n\r\n");
                            continue;
                        }
                        let rg = head.to_lowercase().lines().find_map(|x| x.strip_prefix("range: bytes=").map(str::to_string));
                        let (a, b) = match &rg {
                            Some(r) => {
                                let (a, b) = r.split_once('-').unwrap();
                                (a.parse().unwrap(), b.parse().unwrap_or(data.len() - 1))
                            }
                            None => (0, data.len() - 1),
                        };
                        let st = if rg.is_some() { format!("206 P\r\nContent-Range: bytes {a}-{b}/{}", data.len()) } else { "200 OK".into() };
                        let _ = write!(w, "HTTP/1.1 {st}\r\nAccept-Ranges: bytes\r\nContent-Type: application/zip\r\nContent-Length: {}\r\n\r\n", b - a + 1);
                        for c in data[a..=b].chunks(64 << 10) {
                            if w.write_all(c).is_err() {
                                return;
                            }
                            if slow {
                                std::thread::sleep(Duration::from_millis(60));
                            }
                        }
                    }
                });
            }
        });
        (port, log)
    }

    #[test]
    fn end_to_end() {
        let Some(exe) = ["/usr/bin/aria2c"].iter().map(PathBuf::from).find(|p| p.exists()) else { return };
        let data: Arc<Vec<u8>> = Arc::new((0..24u32 << 20).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect());
        let (p1, log1) = server(data.clone(), None, true);
        let (p2, log2) = server(data.clone(), Some(format!("http://127.0.0.1:{p1}/real.zip")), false);

        // Cookie phải tới máy chủ gốc nhưng không được theo chuyển hướng sang nguồn khác.
        let rq = net::Req { url: format!("http://127.0.0.1:{p2}/get"), cookie: "sid=SECRET".into(), user_agent: "UA/1".into(), ..Default::default() };
        let p = net::probe(&rq).unwrap();
        assert!(log2.lock().unwrap()[0].contains("sid=secret"));
        assert!(!log1.lock().unwrap()[0].contains("secret"));
        assert_eq!((p.total, p.ranges, p.cookie.as_str()), (data.len() as u64, true, ""));

        let dir = std::env::temp_dir().join(format!("aria{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (bus, rx) = Bus::new(|| {});
        let bus2 = bus.clone();
        let aria = Aria::with_exe(bus, move || Some(exe.clone()));
        let job = |key: u32, name: &str| {
            Cmd::Add(Box::new(Job {
                key, url: p.url.clone(), dir: dir.to_string_lossy().into(), name: name.into(), user_agent: "UA/1".into(), referer: "http://r/".into(), cookie: "a=1".into(), connections: 16,
            }))
        };
        let wait = |key: u32, f: &dyn Fn(&Status) -> bool| -> Status {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(40) {
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(CoreEv::Aria(v)) => {
                        if let Some(s) = v.into_iter().find(|s| s.key == key && f(s)) {
                            return s;
                        }
                    }
                    Ok(CoreEv::AriaFailed { error, .. }) => panic!("{error}"),
                    _ => {}
                }
            }
            panic!("hết giờ");
        };
        aria.send(job(1, "Tệp thử.zip"));
        let s = wait(1, &|s| s.conns > 4 && s.done > 0);
        eprintln!("conns={} speed={} map={:?}", s.conns, s.speed, s.map);
        aria.send(Cmd::Pause(1));
        wait(1, &|s| s.state == State::Paused);
        aria.send(Cmd::Resume(1));
        let s = wait(1, &|s| s.state == State::Done);
        assert!(std::fs::read(&s.path).unwrap() == *data, "nội dung sai");
        assert!(s.path.ends_with("Tệp thử.zip"));
        assert!(log1.lock().unwrap().iter().any(|h| h.contains("cookie: a=1") && h.contains("user-agent: ua/1") && h.contains("referer: http://r/")));

        // Huỷ phải dọn sạch phần tải dở; tắt giữa chừng phải để lại file để tải tiếp.
        aria.send(job(2, "huy.zip"));
        wait(2, &|s| s.done > 0);
        aria.send(Cmd::Cancel(2));
        aria.send(job(3, "tiep.zip"));
        wait(3, &|s| s.done > 1 << 20);
        assert!(!dir.join("huy.zip").exists() && !dir.join("huy.zip.aria2").exists());
        drop(aria);
        assert!(dir.join("tiep.zip.aria2").exists());
        // mở lại và tải tiếp từ phần đã có, không tạo file "tiep.1.zip"
        let aria = Aria::with_exe(bus2, || Some("/usr/bin/aria2c".into()));
        aria.send(job(4, "tiep.zip"));
        let first = wait(4, &|s| s.done > 0);
        assert!(first.done > 1 << 20, "phải tải tiếp chứ không tải lại từ đầu");
        let s = wait(4, &|s| s.state == State::Done);
        assert!(s.path.ends_with("/tiep.zip") && std::fs::read(&s.path).unwrap() == *data);
        drop(aria);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn torrent(name: &str, files: &[(&str, &[u8])], announce: &str) -> (Vec<u8>, String) {
        use sha1::{Digest, Sha1};
        let all: Vec<u8> = files.iter().flat_map(|f| f.1.to_vec()).collect();
        let pieces: Vec<u8> = all.chunks(65536).flat_map(|c| Sha1::digest(c).to_vec()).collect();
        let list: String = files.iter().map(|(n, d)| format!("d6:lengthi{}e4:pathl{}:{n}ee", d.len(), n.len())).collect();
        let mut info = format!("d5:filesl{list}e4:name{}:{name}12:piece lengthi65536e6:pieces{}:", name.len(), pieces.len()).into_bytes();
        info.extend(&pieces);
        info.push(b'e');
        let hash: String = Sha1::digest(&info).iter().map(|b| format!("{b:02x}")).collect();
        let mut t = format!("d8:announce{}:{announce}4:info", announce.len()).into_bytes();
        t.extend(&info);
        t.push(b'e');
        (t, hash)
    }

    #[test]
    fn torrents() {
        if !Path::new("/usr/bin/aria2c").exists() {
            return;
        }
        let base = std::env::temp_dir().join(format!("bt{}", std::process::id()));
        let (seed, get) = (base.join("seed"), base.join("get"));
        std::fs::create_dir_all(seed.join("Phim")).unwrap();
        std::fs::create_dir_all(&get).unwrap();
        let a: Vec<u8> = (0..3u32 << 20).map(|i| (i.wrapping_mul(2654435761) >> 11) as u8).collect();
        let b: Vec<u8> = a.iter().map(|x| x ^ 0x5a).take(1 << 20).collect();
        for (n, d) in [("a.bin", &a), ("b.bin", &b)] {
            std::fs::write(seed.join("Phim").join(n), d).unwrap();
        }
        // tracker tối giản: luôn trả về địa chỉ máy đang chia sẻ
        let port = 50321u16;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let ann = format!("http://127.0.0.1:{}/announce", l.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut head = String::new();
                let mut rd = BufReader::new(s.try_clone().unwrap());
                while !head.ends_with("\r\n\r\n") && rd.read_line(&mut head).unwrap_or(0) > 0 {}
                let mut body = b"d8:intervali5e5:peers6:\x7f\0\0\x01".to_vec();
                body.extend(port.to_be_bytes());
                body.push(b'e');
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        let (tor, hash) = torrent("Phim", &[("a.bin", &a), ("b.bin", &b)], &ann);
        std::fs::write(base.join("x.torrent"), &tor).unwrap();
        let mut seeder = Command::new("/usr/bin/aria2c")
            .args(["--seed-ratio=0", "--check-integrity=true", "--enable-dht=false", "--quiet=true", &format!("--listen-port={port}"), "--max-overall-upload-limit=2M"])
            .arg(format!("--dir={}", seed.display()))
            .arg(base.join("x.torrent"))
            .spawn()
            .unwrap();
        let (bus, rx) = Bus::new(|| {});
        let aria = Aria::with_exe(bus, || Some("/usr/bin/aria2c".into()));
        let wait = |key: u32, want: State| -> Status {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(60) {
                match rx.recv_timeout(Duration::from_secs(20)) {
                    Ok(CoreEv::Aria(v)) => {
                        for s in v {
                            if s.key == key && s.state == want {
                                return s;
                            }
                            assert_ne!(s.state, State::Error, "{}", s.error);
                        }
                    }
                    Ok(CoreEv::AriaFailed { error, .. }) => panic!("{error}"),
                    Ok(_) => {}
                    Err(e) => panic!("{e}"),
                }
            }
            panic!("hết giờ chờ {want:?}");
        };
        let t = |key, source, dir: &Path, select| {
            Cmd::AddTorrent(Box::new(Torrent { key, source, dir: dir.to_string_lossy().into(), select, seed: false, trackers: vec![ann.clone()] }))
        };
        // 1. magnet: lấy danh sách file, chỉ chọn b.bin
        let magnet = Source::Magnet(format!("magnet:?xt=urn:btih:{hash}&dn=Phim&tr={ann}"));
        aria.send(t(1, magnet.clone(), &get, None));
        let s = wait(1, State::Pick);
        let bt = s.bt.unwrap();
        assert_eq!(bt.files.iter().map(|f| (f.0, f.1.as_str(), f.2)).collect::<Vec<_>>(), [(1, "a.bin", 3 << 20), (2, "b.bin", 1 << 20)]);
        aria.send(Cmd::Select(1, vec![2]));
        let s = wait(1, State::Done);
        eprintln!("chọn 1 file: total={} done={} path={}", s.total, s.done, s.path);
        assert_eq!(s.total, 1 << 20);
        assert!(std::fs::read(get.join("Phim/b.bin")).unwrap() == b);
        assert!(!get.join("Phim/a.bin").exists() && !get.join("Phim.aria2").exists());

        // 2. file .torrent: chọn hết, huỷ giữa chừng phải sạch nhưng không đụng file của người dùng
        let g2 = base.join("g2");
        std::fs::create_dir_all(g2.join("Phim")).unwrap();
        std::fs::write(g2.join("Phim/cua-toi.txt"), "giữ lại").unwrap();
        aria.send(t(2, Source::File(tor.clone()), &g2, None));
        wait(2, State::Pick);
        aria.send(Cmd::Select(2, vec![1, 2]));
        let s = wait(2, State::Active);
        assert!(s.bt.is_some() && s.path.ends_with("/Phim"));
        std::thread::sleep(Duration::from_millis(700));
        aria.send(Cmd::Cancel(2));

        // 3. tắt giữa chừng rồi tải tiếp bằng magnet với lựa chọn cũ
        let g3 = base.join("g3");
        std::fs::create_dir_all(&g3).unwrap();
        aria.send(t(3, Source::File(tor.clone()), &g3, Some(vec![1])));
        wait(3, State::Active);
        std::thread::sleep(Duration::from_millis(800));
        drop(aria);
        assert!(g2.join("Phim/cua-toi.txt").exists() && !g2.join("Phim/a.bin").exists() && !g2.join("Phim.aria2").exists());
        assert!(g3.join("Phim.aria2").exists());
        while rx.try_recv().is_ok() {}
        let (bus, rx2) = Bus::new(|| {});
        let aria = Aria::with_exe(bus, || Some("/usr/bin/aria2c".into()));
        aria.send(t(4, magnet, &g3, Some(vec![1])));
        let t0 = Instant::now();
        let s = loop {
            assert!(t0.elapsed() < Duration::from_secs(60));
            if let Ok(CoreEv::Aria(v)) = rx2.recv_timeout(Duration::from_secs(20)) {
                if let Some(s) = v.into_iter().find(|s| s.state == State::Done || s.state == State::Error) {
                    break s;
                }
            }
        };
        assert_eq!((s.state, s.error.as_str()), (State::Done, ""));
        assert!(std::fs::read(g3.join("Phim/a.bin")).unwrap() == a);
        drop(aria);
        let _ = seeder.kill();
        let _ = seeder.wait();
        let _ = std::fs::remove_dir_all(base);
    }
}
