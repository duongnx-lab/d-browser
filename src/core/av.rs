//! Quét virus file vừa tải bằng phần mềm diệt virus có sẵn trên máy. D-Browser không tự mang theo bộ diệt
//! virus: Microsoft Defender có dữ liệu mới hơn nhiều so với bất cứ gì đóng gói được vào trình duyệt.
use super::{hide_console, Bus, CoreEv};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Scan {
    /// Không quét (đang tắt, hoặc file có từ trước).
    #[default]
    No,
    Running,
    /// Defender đã quét, không thấy gì.
    Clean,
    /// Phần mềm diệt virus khác (tên) đang bật và không báo gì về file này.
    Passed(String),
    Bad(String),
    /// File biến mất trước khi quét: người dùng chuyển đi, hoặc phần mềm diệt virus chạy nền đã cách ly.
    Gone,
    /// Không quét được.
    Unknown,
}

impl Scan {
    pub fn code(&self) -> &'static str {
        match self {
            Scan::No => "",
            Scan::Running => "run",
            Scan::Clean => "clean",
            Scan::Passed(_) => "passed",
            Scan::Bad(_) => "bad",
            Scan::Gone => "gone",
            Scan::Unknown => "unknown",
        }
    }
}

/// Đọc kết quả của MpCmdRun. Mã 2 vừa có nghĩa "có mã độc" vừa có nghĩa "quét lỗi", nên phải xem cả chữ.
pub fn verdict(code: Option<i32>, out: &str) -> Scan {
    let mut name = None;
    for l in out.lines() {
        if let Some((k, v)) = l.split_once(':') {
            if k.trim().eq_ignore_ascii_case("threat") && !v.trim().is_empty() {
                name.get_or_insert(v.trim().chars().take(120).collect::<String>());
            }
        }
    }
    let low = out.to_ascii_lowercase();
    let found = low.split("found ").skip(1).any(|x| x.split_whitespace().next().is_some_and(|n| n.parse::<u32>().is_ok_and(|n| n > 0)));
    match (name, code) {
        (Some(n), _) => Scan::Bad(n),
        (None, _) if found => Scan::Bad(String::new()),
        (None, Some(0)) => Scan::Clean,
        _ => Scan::Unknown,
    }
}

/// MpCmdRun mới nhất: bản cập nhật nằm ở ProgramData, bản gốc ở Program Files.
fn defender() -> Option<PathBuf> {
    let plat = PathBuf::from(std::env::var_os("ProgramData")?).join(r"Microsoft\Windows Defender\Platform");
    let mut v: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(plat)
        .map(|r| {
            r.flatten()
                .map(|e| (e.file_name().to_string_lossy().split(['.', '-']).map(|x| x.parse().unwrap_or(0)).collect(), e.path().join("MpCmdRun.exe")))
                .filter(|x: &(Vec<u32>, PathBuf)| x.1.is_file())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v.pop().map(|x| x.1).or_else(|| Some(PathBuf::from(std::env::var_os("ProgramFiles")?).join(r"Windows Defender\MpCmdRun.exe")).filter(|p| p.is_file()))
}

fn run_defender(path: &Path) -> Scan {
    let Some(exe) = defender() else { return Scan::Unknown };
    let mut c = Command::new(exe);
    c.args(["-Scan", "-ScanType", "3", "-File"]).arg(path).arg("-DisableRemediation").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let Ok(mut p) = hide_console(&mut c).spawn() else { return Scan::Unknown };
    let Some(mut out) = p.stdout.take() else { return Scan::Unknown };
    let text = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = std::io::Read::read_to_end(&mut out, &mut b);
        String::from_utf8_lossy(&b).into_owned()
    });
    let t = Instant::now();
    let code = loop {
        match p.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if t.elapsed() < Duration::from_secs(600) => std::thread::sleep(Duration::from_millis(150)),
            _ => {
                let _ = p.kill();
                let _ = p.wait();
                return Scan::Unknown;
            }
        }
    };
    verdict(code, &text.join().unwrap_or_default())
}

pub struct Job {
    pub id: u32,
    pub path: PathBuf,
    /// Trang gốc, để phần mềm diệt virus biết file từ đâu tới. Rỗng thì ghi chung là từ Internet.
    pub source: String,
}

/// Hàng đợi quét: từng file một, vì chạy nhiều MpCmdRun cùng lúc thì phần lớn báo lỗi.
pub struct Scanner(Sender<Job>);

impl Scanner {
    /// `other`: cách quét qua Windows cho máy dùng phần mềm diệt virus khác Defender.
    pub fn start(bus: Bus, other: fn(&Path, &str) -> Scan) -> Scanner {
        let (tx, rx) = channel::<Job>();
        std::thread::spawn(move || {
            for j in rx {
                let r = if !j.path.exists() {
                    Scan::Gone
                } else {
                    match run_defender(&j.path) {
                        Scan::Unknown => other(&j.path, &j.source),
                        r => r,
                    }
                };
                bus.send(CoreEv::Scanned(j.id, r));
            }
        });
        Scanner(tx)
    }
    pub fn add(&self, j: Job) {
        let _ = self.0.send(j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output() {
        let clean = "Scan starting...\r\nScan finished.\r\nScanning C:\\Users\\a\\Threat model.pdf found no threats.\r\n";
        let bad = "Scan starting...\r\nScan finished.\r\nScanning C:\\t\\e.com found 1 threats.\r\n\r\n<===========================LIST OF DETECTED THREATS==========================>\r\n----------------------------- Threat information ------------------------------\r\nThreat                  : Virus:DOS/EICAR_Test_File\r\nResources               : 1 total\r\n    file                : C:\\t\\e.com\r\n";
        assert_eq!(verdict(Some(0), clean), Scan::Clean);
        assert_eq!(verdict(Some(2), bad), Scan::Bad("Virus:DOS/EICAR_Test_File".into()));
        assert_eq!(verdict(Some(2), "Scanning x found 2 threats."), Scan::Bad(String::new()));
        assert_eq!(verdict(Some(2), "CmdTool: Failed with hr = 0x800106ba. Check C:\\Temp\\MpCmdRun.log for more information"), Scan::Unknown);
        assert_eq!(verdict(None, ""), Scan::Unknown);
    }
}
