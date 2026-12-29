//! Gửi nhận file với điện thoại qua Wi-Fi: tìm địa chỉ trong mạng, luật tường lửa, lệnh từ bảng "Điện thoại".
//! Phần máy chủ nằm ở core/share.rs.
use super::app::{shell, App, Show};
use super::*;
use crate::core::lang::tr;
use crate::core::share::{self, Fw, In, InState, Share, IDLE, PORTS};
use crate::core::CoreEv;
use serde_json::{json, Value};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_BUFFER_OVERFLOW};
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

/// Tên luật tường lửa, cũng là tên hiện trong Windows.
const RULE: &str = "D-Browser gui nhan file qua Wi-Fi";

#[derive(Default)]
pub struct Phone {
    pub srv: Option<Share>,
    pub(super) nets: Vec<(String, Ipv4Addr)>,
    pub(super) fw: Option<Fw>,
    pub(super) ip: Option<Ipv4Addr>,
    busy: bool,
    /// Bỏ qua bước tường lửa trong lần chạy này.
    pub(super) skip: bool,
    /// Người dùng đã bấm tắt.
    off: bool,
    err: String,
    /// Chọn trước khi máy chủ kịp mở.
    waiting: Vec<PathBuf>,
    old_in: Vec<In>,
    old_text: Vec<(u32, String)>,
    told: usize,
    seen: usize,
}

impl Phone {
    fn ins(&self) -> Vec<In> {
        self.old_in.iter().cloned().chain(self.srv.iter().flat_map(|s| s.ins())).collect()
    }
    fn texts(&self) -> Vec<(u32, String)> {
        self.old_text.iter().cloned().chain(self.srv.iter().flat_map(|s| s.texts())).collect()
    }
}

/// Các địa chỉ trong mạng nội bộ, cái đáng tin nhất đứng đầu.
pub fn nets() -> Vec<(String, Ipv4Addr)> {
    let mut out: Vec<(i32, String, Ipv4Addr)> = vec![];
    let mut len = 32_768u32;
    for _ in 0..4 {
        let mut buf = vec![0u64; len as usize / 8 + 1];
        let head = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        let r = unsafe { GetAdaptersAddresses(AF_INET.0 as u32, GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER, None, Some(head), &mut len) };
        if r == ERROR_BUFFER_OVERFLOW.0 {
            continue;
        }
        if r != 0 {
            break;
        }
        let mut p = head as *const IP_ADAPTER_ADDRESSES_LH;
        while let Some(a) = unsafe { p.as_ref() } {
            p = a.Next;
            if a.OperStatus != IfOperStatusUp || a.IfType == 24 {
                continue;
            }
            let (name, desc) = unsafe { (a.FriendlyName.to_string().unwrap_or_default(), a.Description.to_string().unwrap_or_default().to_lowercase()) };
            let mut u = a.FirstUnicastAddress as *const IP_ADAPTER_UNICAST_ADDRESS_LH;
            while let Some(x) = unsafe { u.as_ref() } {
                u = x.Next;
                let Some(sa) = (unsafe { (x.Address.lpSockaddr as *const SOCKADDR_IN).as_ref() }) else { continue };
                if sa.sin_family != AF_INET {
                    continue;
                }
                let ip = Ipv4Addr::from(unsafe { sa.sin_addr.S_un.S_addr }.to_ne_bytes());
                if ip.is_loopback() || ip.is_link_local() || !share::local(ip.into()) {
                    continue;
                }
                // Windows luôn dùng địa chỉ này khi máy tính tự phát Wi-Fi (Mobile hotspot)
                let hotspot = ip == Ipv4Addr::new(192, 168, 137, 1);
                let fake = ["virtual", "vmware", "hyper-v", "wsl", "tap-", "tunnel", "wireguard", "vpn", "tailscale", "zerotier", "radmin", "hamachi", "bluetooth"].iter().any(|k| desc.contains(k));
                let score = if hotspot { 1 } else { (!a.FirstGatewayAddress.is_null()) as i32 * 4 + match a.IfType { 71 => 2, 6 => 1, _ => 0 } - fake as i32 * 8 };
                out.push((score, if hotspot { tr("Wi-Fi do máy này phát") } else { name.clone() }, ip));
            }
        }
        break;
    }
    out.sort_by_key(|x| -x.0);
    out.into_iter().map(|x| (x.1, x.2)).collect()
}

fn exe() -> String {
    std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
}

pub fn firewall() -> Fw {
    let Ok(k) = windows_registry::LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules") else { return Fw::Missing };
    let Ok(v) = k.values() else { return Fw::Missing };
    let v: Vec<String> = v.filter_map(|(_, v)| String::try_from(v).ok()).collect();
    share::firewall(v.iter().map(String::as_str), &exe())
}

/// Thêm luật tường lửa. Windows hỏi quyền quản trị; người dùng bấm "Không" thì thôi.
/// Luật chỉ mở cho đúng chương trình này, đúng dải cổng, và chỉ cho máy trong cùng mạng.
fn allow(blocked: bool) -> bool {
    let e = exe();
    if e.contains(['"', '%', '&', '^']) {
        return false;
    }
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let netsh = format!("\"{sys}\\System32\\netsh.exe\" advfirewall firewall");
    let add = format!("{netsh} add rule name=\"{RULE}\" dir=in action=allow protocol=TCP localport={}-{} remoteip=localsubnet profile=any program=\"{e}\"", PORTS.start(), PORTS.end());
    // luật chặn cũ (do từng bấm "Huỷ" ở hộp hỏi của Windows) luôn thắng luật cho phép nên phải gỡ trước
    let all = if blocked { format!("{netsh} delete rule name=all dir=in program=\"{e}\" & {add}") } else { add };
    let (file, args) = (HSTRING::from(format!("{sys}\\System32\\cmd.exe")), HSTRING::from(format!("/d /s /c \"{all}\"")));
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut i = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        let ok = ShellExecuteExW(&mut i).is_ok();
        if ok && !i.hProcess.is_invalid() {
            WaitForSingleObject(i.hProcess, INFINITE);
            let _ = CloseHandle(i.hProcess);
        }
        if com {
            CoUninitialize();
        }
        ok
    }
}

/// Đường dẫn các file được kéo thả vào khung giao diện.
pub fn dropped(a: &ICoreWebView2WebMessageReceivedEventArgs) -> Vec<PathBuf> {
    let get = || -> windows::core::Result<Vec<PathBuf>> {
        let mut out = vec![];
        unsafe {
            let Ok(c) = a.cast::<ICoreWebView2WebMessageReceivedEventArgs2>()?.AdditionalObjects() else { return Ok(out) };
            let mut n = 0;
            c.Count(&mut n)?;
            for i in 0..n.min(2000) {
                if let Ok(f) = c.GetValueAtIndex(i).and_then(|o| o.cast::<ICoreWebView2File>()) {
                    let p = gs(|p| f.Path(p));
                    if !p.is_empty() {
                        out.push(PathBuf::from(p));
                    }
                }
            }
        }
        Ok(out)
    };
    get().unwrap_or_default()
}

impl App {
    pub(super) fn phone_dir(&self) -> PathBuf {
        self.dl_dir().join(tr("Từ điện thoại"))
    }

    /// Mở bảng: tra địa chỉ và tường lửa ở luồng riêng rồi tự bật nếu mọi thứ sẵn sàng.
    pub(super) fn phone_open(&mut self, ask: bool) {
        if self.phone.busy {
            return;
        }
        self.phone.busy = true;
        self.phone.err.clear();
        let (bus, blocked) = (self.bus.clone(), self.phone.fw == Some(Fw::Blocked));
        std::thread::spawn(move || {
            if ask {
                allow(blocked);
            }
            bus.send(CoreEv::ShareReady(nets(), firewall()));
        });
        self.push_phone();
    }

    pub(super) fn on_phone_ready(&mut self, nets: Vec<(String, Ipv4Addr)>, fw: Fw) {
        let p = &mut self.phone;
        (p.busy, p.nets, p.fw) = (false, nets, Some(fw));
        // đổi mạng: địa chỉ cũ không còn thì phải mở lại ở địa chỉ mới
        let gone = p.ip.is_some_and(|ip| !p.nets.iter().any(|n| n.1 == ip));
        if gone {
            p.ip = None;
        }
        if p.srv.is_some() && gone {
            self.phone_restart();
        } else if self.phone.srv.is_none() && !self.phone.off && (fw == Fw::Open || self.phone.skip) {
            self.phone_start();
        }
        self.push_phone();
    }

    pub(super) fn phone_start(&mut self) {
        let Some(ip) = self.phone.ip.or(self.phone.nets.first().map(|n| n.1)) else { return };
        let pc = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into());
        let bus = self.bus.clone();
        match Share::start(ip, self.phone_dir(), pc, move || bus.send(CoreEv::Share)) {
            Ok(s) => {
                s.add(&std::mem::take(&mut self.phone.waiting));
                self.phone.srv = Some(s);
                self.phone.ip = Some(ip);
                self.phone.told = 0;
                self.phone.off = false;
            }
            Err(e) => self.phone.err = e,
        }
        self.sh.dirty.set(true);
    }

    pub(super) fn phone_stop(&mut self) {
        if let Some(s) = self.phone.srv.take() {
            self.phone.old_in.extend(s.ins().into_iter().filter(|x| x.st == InState::Done));
            self.phone.old_text.extend(s.texts());
            // các file đã chọn được giữ lại cho lần bật sau
            self.phone.waiting = s.outs().into_iter().map(|o| o.path).collect();
        }
        self.sh.dirty.set(true);
        self.push_phone();
    }

    fn phone_restart(&mut self) {
        self.phone_stop();
        self.phone_start();
        self.push_phone();
    }

    /// Đưa file vào danh sách gửi, mở bảng nếu chưa mở.
    pub(super) fn phone_send(&mut self, files: Vec<PathBuf>) {
        let n = match &self.phone.srv {
            Some(s) => s.add(&files),
            None => {
                let before = self.phone.waiting.len();
                self.phone.waiting.extend(files.into_iter().filter(|f| f.is_file()));
                self.phone.off = false;
                self.phone.waiting.len() - before
            }
        };
        if n == 0 {
            self.toast("Chỉ gửi được file, không gửi được thư mục");
        }
        if self.panel != "share" {
            self.panel = "share".into();
            self.layout();
            self.sh.dirty.set(true);
        }
        if self.phone.srv.is_none() {
            self.phone_open(false);
        }
        self.push_phone();
    }

    pub(super) fn on_phone_change(&mut self) {
        let done: Vec<_> = self.phone.srv.iter().flat_map(|s| s.ins()).filter(|x| x.st == InState::Done).collect();
        if done.len() > self.phone.told {
            if self.panel != "share" {
                self.toast(&if done.len() - self.phone.told == 1 { format!("Đã nhận {} từ điện thoại", done[done.len() - 1].name) } else { format!("Đã nhận {} file từ điện thoại", done.len() - self.phone.told) });
            }
            self.phone.told = done.len();
        }
        self.push_phone();
    }

    /// Mỗi nửa giây: cập nhật số điện thoại đang nối, tự tắt khi lâu không dùng.
    pub(super) fn phone_tick(&mut self) {
        let Some(s) = &self.phone.srv else { return };
        if s.idle() > IDLE && s.active() == 0 {
            self.phone_stop();
            self.phone.off = true;
            self.toast("Đã tắt gửi nhận với điện thoại vì lâu không dùng");
            self.push_phone();
            return;
        }
        let n = s.devices().len();
        if n != self.phone.seen {
            self.phone.seen = n;
            self.push_phone();
        }
    }

    pub(super) fn push_phone(&self) {
        let p = &self.phone;
        let url = p.srv.as_ref().map(|s| s.url());
        let st = match () {
            _ if p.srv.is_some() => "on",
            _ if p.busy => "wait",
            _ if !p.err.is_empty() => "err",
            _ if p.off => "off",
            _ if p.fw.is_some() && p.nets.is_empty() => "nonet",
            _ if p.fw.is_some() => "fw",
            _ => "wait",
        };
        self.post(json!({
            "t": "share", "st": st, "err": p.err, "fw": p.fw == Some(Fw::Open), "url": url,
            "qr": url.as_deref().map(share::qr), "ip": p.ip, "nets": p.nets,
            "dev": p.srv.as_ref().map(|s| s.devices()).unwrap_or_default(),
            "outs": match &p.srv {
                Some(s) => s.outs().iter().map(|o| json!({"id": o.id, "name": o.name, "size": o.size, "sent": o.sent, "times": o.times})).collect::<Vec<_>>(),
                None => p.waiting.iter().map(|f| json!({"id": 0, "name": f.file_name().unwrap_or_default().to_string_lossy(), "size": 0, "sent": 0, "times": 0})).collect(),
            },
            "ins": p.ins().iter().rev().map(|x| json!({"uid": x.uid, "name": x.name, "size": x.size, "got": x.got, "st": match x.st { InState::Active => "active", InState::Done => "done", InState::Error => "error" }})).collect::<Vec<_>>(),
            "texts": p.texts().iter().rev().collect::<Vec<_>>(),
        }));
    }

    pub(super) fn on_phone_msg(&mut self, v: &Value) -> bool {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let hwnd = self.sh.hwnd.get();
        match v["t"].as_str().unwrap_or("") {
            "shfw" => self.phone_open(true),
            "shretry" => {
                self.phone.off = false;
                self.phone_open(false);
            }
            "shskip" => {
                self.phone.skip = true;
                self.phone_start();
                self.push_phone();
            }
            "shstop" => {
                self.phone_stop();
                self.phone.off = true;
                self.push_phone();
            }
            "ship" => {
                let ip = s("ip").parse().ok().filter(|ip| self.phone.nets.iter().any(|n| n.1 == *ip));
                if ip.is_some() && ip != self.phone.ip {
                    self.phone.ip = ip;
                    self.phone_restart();
                }
            }
            "shpick" => window::pick_files(self.bus.clone()),
            "shpage" => {
                if let (Some(u), Some(p)) = (self.cur().filter(|t| t.show == Show::Web).map(|t| t.url.clone()), &self.phone.srv) {
                    if u.starts_with("http") {
                        p.send_text(&u);
                        self.toast("Đã gửi link trang này sang điện thoại");
                    }
                }
            }
            "shtext" => {
                if let Some(p) = &self.phone.srv {
                    p.send_text(&s("v"));
                    self.toast("Đã gửi sang điện thoại");
                }
            }
            "shrm" => {
                if let Some(p) = &self.phone.srv {
                    p.remove(v["id"].as_u64().unwrap_or(0) as u32);
                }
                self.push_phone();
            }
            "shurl" => {
                if let Some(p) = &self.phone.srv {
                    window::copy_text(hwnd, &p.url());
                    self.toast("Đã chép địa chỉ");
                }
            }
            op @ ("shcopy" | "shgo") => {
                let id = v["id"].as_u64().unwrap_or(0) as u32;
                if let Some((_, t)) = self.phone.texts().into_iter().find(|x| x.0 == id) {
                    if op == "shcopy" {
                        window::copy_text(hwnd, &t);
                        self.toast("Đã chép");
                    } else if t.starts_with("http://") || t.starts_with("https://") {
                        self.open(&t, false);
                    }
                }
            }
            op @ ("shopen" | "shfolder") => {
                let x = self.phone.ins().into_iter().find(|x| x.uid == s("uid") && x.st == InState::Done);
                match x.map(|x| x.path).filter(|p| p.exists()) {
                    Some(p) if op == "shopen" => shell(&p.to_string_lossy(), None),
                    Some(p) => shell("explorer.exe", Some(&format!("/select,\"{}\"", p.display()))),
                    None => self.toast("File không còn ở chỗ cũ"),
                }
            }
            "shdir" => {
                let d = self.phone_dir();
                let _ = std::fs::create_dir_all(&d);
                shell(&d.to_string_lossy(), None);
            }
            "shdrop" => {} // đường dẫn file đi kèm theo kênh riêng, xem dropped()
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn network_and_firewall() {
        let n = nets();
        println!("mạng: {n:?}; tường lửa: {:?}", firewall());
        assert!(n.iter().all(|x| share::local(x.1.into()) && !x.1.is_loopback()));
    }
}
