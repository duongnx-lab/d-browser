//! Nút mic ở ô tìm kiếm. Tiến trình con `--nghe` thu âm và nhận chữ (xem `core::voice`); phần ở đây
//! chạy tiến trình đó, chuyển kết quả cho khung giao diện và tải bộ nhận giọng nói khi người dùng đồng ý.
use super::app::{self, App};
use crate::core::{self, voice, CoreEv};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::*;

#[derive(Default)]
pub(super) struct Mic {
    child: Option<Child>,
    turn: u32,
    getting: bool,
}
impl Drop for Mic {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Mic {
    /// Bỏ lượt đang nghe: kết quả đến sau của lượt này bị lờ đi.
    fn stop(&mut self) {
        self.turn += 1;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl App {
    fn mic_say(&self, v: Value) {
        let mut v = v;
        v["t"] = json!("mic");
        self.post(v);
    }

    fn mic_start(&mut self) {
        self.mic.stop();
        if self.mic.getting {
            return;
        }
        if !voice::ready(&voice::dir()) {
            return self.mic_say(json!({"s": "need"}));
        }
        let run = || -> std::io::Result<Child> {
            let mut c = Command::new(std::env::current_exe()?);
            core::hide_console(c.arg("--nghe").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())).spawn()
        };
        let Ok(mut c) = run() else { return self.mic_say(json!({"s": "err", "e": "load"})) };
        let Some(out) = c.stdout.take() else { return };
        self.mic.child = Some(c);
        let (bus, turn) = (self.bus.clone(), self.mic.turn);
        std::thread::spawn(move || {
            let mut last = false;
            for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
                last = matches!(v["s"].as_str(), Some("end" | "err"));
                bus.send(CoreEv::Mic(turn, v));
            }
            if !last {
                bus.send(CoreEv::Mic(turn, json!({"s": "err", "e": "load"})));
            }
        });
        self.mic_say(json!({"s": "start"}));
    }

    pub(super) fn on_mic(&mut self, turn: u32, v: Value) {
        #[cfg(feature = "selftest")]
        {
            use std::sync::atomic::AtomicU64;
            static LV: AtomicU64 = AtomicU64::new(0);
            if let Some(n) = v["v"].as_u64() {
                // ghi độ to lớn nhất của từng nửa giây để biết micro nghe được tới đâu
                let (c, m) = (LV.load(Ordering::Relaxed) >> 32, LV.load(Ordering::Relaxed) & 0xffff);
                let m = m.max(n);
                LV.store(if c >= 9 { 0 } else { (c + 1) << 32 | m }, Ordering::Relaxed);
                if c >= 9 {
                    super::selftest::log(&format!("    lv {m}"));
                }
            }
        }
        #[cfg(feature = "selftest")]
        if v["s"] != "lv" {
            super::selftest::log(&format!("  mic {turn}/{}: {v}", self.mic.turn));
        }
        if turn != self.mic.turn {
            return;
        }
        if matches!(v["s"].as_str(), Some("end" | "err")) {
            self.mic.stop();
        }
        self.mic_say(v);
    }

    /// Tiến độ tải bộ nhận giọng nói; `done` có giá trị khi đã xong hoặc hỏng.
    pub(super) fn on_mic_get(&mut self, pct: u32, done: Option<Result<(), String>>) {
        match done {
            None => self.mic_say(json!({"s": "get", "pct": pct})),
            Some(r) => {
                self.mic.getting = false;
                self.sh.dirty.set(true);
                self.mic_say(match r {
                    Ok(()) => json!({"s": "got"}),
                    Err(e) => json!({"s": "err", "e": "get", "m": e}),
                });
            }
        }
    }

    pub(super) fn mic_state(&self) -> bool {
        voice::ready(&voice::dir())
    }

    pub(super) fn on_mic_msg(&mut self, v: &Value) -> bool {
        match v["t"].as_str().unwrap_or("") {
            "mic" => self.mic_start(),
            "micoff" => self.mic.stop(),
            // nói xong rồi, không cần đợi khoảng im lặng
            "micdone" => {
                if let Some(i) = self.mic.child.as_mut().and_then(|c| c.stdin.as_mut()) {
                    let _ = i.write_all(b"xong\n").and_then(|_| i.flush());
                }
            }
            "micget" if !self.mic.getting => {
                self.mic.getting = true;
                let (bus, force) = (self.bus.clone(), v["force"] == true);
                self.mic.stop();
                self.mic_say(json!({"s": "get", "pct": 0}));
                std::thread::spawn(move || {
                    let b = bus.clone();
                    if force {
                        let _ = voice::remove(&voice::dir());
                    }
                    let r = voice::install(&voice::dir(), |p| b.send(CoreEv::MicGet(p, None)));
                    bus.send(CoreEv::MicGet(100, Some(r)));
                });
            }
            "micdel" if !self.mic.getting => {
                self.mic.stop();
                match voice::remove(&voice::dir()) {
                    Ok(()) => self.toast("Đã gỡ bộ nhận giọng nói"),
                    Err(e) => self.toast(&format!("Không gỡ được: {e}")),
                }
                self.sh.dirty.set(true);
            }
            "micset" => app::shell("ms-settings:privacy-microphone", None),
            "micdev" => app::shell("ms-settings:sound", None),
            _ => return false,
        }
        true
    }
}

// ---------------------------------------------------------------------- tiến trình con

/// Người dùng (hoặc quản trị máy) đã chặn ứng dụng máy tính dùng micro.
fn blocked() -> bool {
    const K: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let deny = |k: &windows_registry::Key, p: &str| k.open(p).and_then(|k| k.get_string("Value")).is_ok_and(|v| v.eq_ignore_ascii_case("deny"));
    deny(windows_registry::LOCAL_MACHINE, K) || deny(windows_registry::CURRENT_USER, K) || deny(windows_registry::CURRENT_USER, &format!(r"{K}\NonPackaged"))
}

/// WAVEHDR khai báo sát từng byte; đặt vào khung thẳng hàng để đọc cờ an toàn.
#[repr(C, align(16))]
struct Hdr(WAVEHDR);

struct Record {
    h: HWAVEIN,
    bufs: Vec<(Box<Hdr>, Box<[i16; voice::FRAME]>)>,
    i: usize,
    heard: Instant,
}
const HDR: u32 = size_of::<WAVEHDR>() as u32;

impl Record {
    fn open() -> Result<Record, &'static str> {
        unsafe {
            if waveInGetNumDevs() == 0 {
                return Err("none");
            }
            let f = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: voice::RATE as u32, nAvgBytesPerSec: voice::RATE as u32 * 2, nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0 };
            let mut h = HWAVEIN::default();
            if waveInOpen(Some(&mut h), WAVE_MAPPER, &f, None, None, CALLBACK_NULL) != 0 {
                return Err("busy");
            }
            let mut r = Record { h, bufs: vec![], i: 0, heard: Instant::now() };
            // đủ chứa hơn hai giây, phòng khi máy chậm đang bận nhận chữ
            for _ in 0..48 {
                let mut b = Box::new([0i16; voice::FRAME]);
                let mut d = Box::new(Hdr(WAVEHDR { lpData: windows::core::PSTR(b.as_mut_ptr() as _), dwBufferLength: voice::FRAME as u32 * 2, ..Default::default() }));
                if waveInPrepareHeader(h, &mut d.0, HDR) != 0 || waveInAddBuffer(h, &mut d.0, HDR) != 0 {
                    return Err("busy");
                }
                r.bufs.push((d, b));
            }
            if waveInStart(h) != 0 {
                return Err("busy");
            }
            Ok(r)
        }
    }

    /// Âm thanh mới từ lần gọi trước. None khi micro bị rút hoặc ngừng gửi tiếng.
    fn next(&mut self) -> Option<Vec<f32>> {
        let mut out = vec![];
        for _ in 0..self.bufs.len() {
            let n = self.bufs.len();
            let (d, b) = &mut self.bufs[self.i];
            let d = &mut d.0;
            // cờ này do Windows đổi từ luồng khác
            if unsafe { (&raw const d.dwFlags).read_volatile() } & WHDR_DONE == 0 {
                break;
            }
            out.extend(b[..(d.dwBytesRecorded as usize / 2).min(voice::FRAME)].iter().map(|x| *x as f32 / 32768.0));
            d.dwBytesRecorded = 0;
            d.dwFlags &= !WHDR_DONE;
            if unsafe { waveInAddBuffer(self.h, d, HDR) } != 0 {
                return None;
            }
            self.i = (self.i + 1) % n;
            self.heard = Instant::now();
        }
        if out.is_empty() {
            if self.heard.elapsed() > Duration::from_secs(4) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        Some(out)
    }
}
impl Drop for Record {
    fn drop(&mut self) {
        unsafe {
            waveInReset(self.h);
            for (d, _) in &mut self.bufs {
                waveInUnprepareHeader(self.h, &mut d.0, HDR);
            }
            waveInClose(self.h);
        }
    }
}

/// Điểm vào của tiến trình con.
pub(super) fn child() {
    static DONE: AtomicBool = AtomicBool::new(false);
    std::thread::spawn(|| {
        let mut l = String::new();
        // trình duyệt đóng hoặc bị tắt ngang thì đầu ống bên kia mất, tiến trình này cũng dừng theo
        while std::io::stdin().read_line(&mut l).is_ok_and(|n| n > 0) {
            DONE.store(true, Ordering::Relaxed);
            l.clear();
        }
        std::process::exit(0);
    });
    let say = |v: Value| {
        let mut o = std::io::stdout().lock();
        if writeln!(o, "{v}").and_then(|_| o.flush()).is_err() {
            std::process::exit(0);
        }
    };
    #[cfg(feature = "selftest")]
    if let Some(mut v) = std::env::var_os("DB_MIC_WAV").and_then(|p| voice::wav(p.as_ref())) {
        v.extend([0.0; voice::RATE * 3]);
        let (t0, mut at) = (Instant::now(), 0);
        let next = move || {
            std::thread::sleep(Duration::from_millis(15));
            let to = ((t0.elapsed().as_secs_f64() * voice::RATE as f64) as usize).min(v.len());
            let r = v[at..to].to_vec();
            at = to;
            Some(r)
        };
        return voice::listen(&voice::dir(), next, || DONE.load(Ordering::Relaxed), say);
    }
    if blocked() {
        return say(json!({"s": "err", "e": "denied"}));
    }
    match Record::open() {
        Ok(mut r) => voice::listen(&voice::dir(), move || r.next(), || DONE.load(Ordering::Relaxed), say),
        Err(e) => say(json!({"s": "err", "e": e})),
    }
}
