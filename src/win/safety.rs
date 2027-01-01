//! Quét virus file tải về, cảnh báo link giả mạo, và menu chuột phải trong khung giao diện.
use super::app::{shell, App, Dl, St};
use super::*;
use crate::core::av::{Job, Scan};
use crate::core::lang::tr;
use crate::core::online::{valid_key, Online};
use crate::core::{config, phish, share, urls};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use windows::core::{w, Interface, GUID};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Antimalware::{AmsiCloseSession, AmsiInitialize, AmsiOpenSession, AmsiScanBuffer, AmsiUninitialize, AMSI_RESULT_DETECTED};
use windows::Win32::System::SecurityCenter::{IWSCProductList, WSCProductList, WSC_SECURITY_PRODUCT_STATE_ON, WSC_SECURITY_PROVIDER_ANTIVIRUS};
use windows::Win32::UI::Shell::{AttachmentServices, IAttachmentExecute};

/// Mã riêng của D-Browser khi giao file cho Windows kiểm tra.
const CLIENT: GUID = GUID::from_u128(0x6d1f0c52_7b0e_4c0b_9a55_d0b0a1e4c7f3);

/// Khoá API VirusTotal của người dùng, mã hoá theo tài khoản Windows, để riêng ngoài cài đặt nên không lọt vào bản sao lưu.
fn key_path() -> PathBuf {
    config::data_dir().join("virustotal.key")
}
fn dpapi(b: &[u8], open: bool) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    unsafe {
        let i = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
        let mut o = CRYPT_INTEGER_BLOB::default();
        if open { CryptUnprotectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o) } else { CryptProtectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o) }.ok()?;
        let v = std::slice::from_raw_parts(o.pbData, o.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(o.pbData as _)));
        Some(v)
    }
}
pub fn load_key() -> String {
    std::fs::read(key_path()).ok().and_then(|b| dpapi(&b, true)).and_then(|b| String::from_utf8(b).ok()).filter(|k| valid_key(k)).unwrap_or_default()
}

/// File lớn hơn mức này thì không đưa cả nội dung qua AMSI.
const AMSI_MAX: u64 = 96 << 20;

/// Đưa nội dung file cho phần mềm diệt virus qua AMSI. Chỉ nói được "có mã độc"; không thấy gì thì chưa kết luận.
unsafe fn amsi_bad(path: &Path) -> bool {
    if std::fs::metadata(path).map_or(true, |m| m.len() == 0 || m.len() > AMSI_MAX) {
        return false;
    }
    let Ok(b) = std::fs::read(path) else { return false };
    let Ok(c) = AmsiInitialize(w!("D-Browser")) else { return false };
    let mut hit = false;
    if let Ok(s) = AmsiOpenSession(c) {
        let name = hs(&path.file_name().unwrap_or_default().to_string_lossy());
        if let Ok(r) = AmsiScanBuffer(c, b.as_ptr() as _, b.len() as u32, &name, Some(s)) {
            hit = r.0 >= AMSI_RESULT_DETECTED.0;
        }
        AmsiCloseSession(c, s);
    }
    AmsiUninitialize(c);
    hit
}

/// Tên phần mềm diệt virus đang bật, theo Windows Security. Gọi khi COM đã sẵn sàng.
unsafe fn active_av() -> Option<String> {
    let l: IWSCProductList = CoCreateInstance(&WSCProductList, None, CLSCTX_INPROC_SERVER).ok()?;
    l.Initialize(WSC_SECURITY_PROVIDER_ANTIVIRUS).ok()?;
    (0..l.Count().ok()?.clamp(0, 20)).filter_map(|i| l.get_Item(i as u32).ok()).filter(|p| p.ProductState().is_ok_and(|s| s == WSC_SECURITY_PRODUCT_STATE_ON)).find_map(|p| p.ProductName().ok()).map(|n| n.to_string())
}

/// Dành cho máy dùng phần mềm diệt virus khác Defender (Kaspersky, Avast...): quét nội dung qua AMSI, rồi giao file
/// cho Windows chuyển tới phần mềm đã đăng ký.
pub fn other_av(path: &Path, source: &str) -> Scan {
    if !path.is_file() {
        return Scan::Unknown;
    }
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let r = if amsi_bad(path) {
            Scan::Bad(String::new())
        } else {
            let r = (|| -> windows::core::Result<()> {
                let a: IAttachmentExecute = CoCreateInstance(&AttachmentServices, None, CLSCTX_INPROC_SERVER)?;
                a.SetClientGuid(&CLIENT)?;
                a.SetLocalPath(&hs(&path.to_string_lossy()))?;
                a.SetSource(&hs(if source.is_empty() { "about:internet" } else { source }))?;
                a.Save()
            })();
            match r {
                // ERROR_VIRUS_INFECTED, ERROR_VIRUS_DELETED
                Err(e) if matches!(e.code().0 as u32, 0x8007_00e1 | 0x8007_00e2) => Scan::Bad(String::new()),
                _ if !path.exists() => Scan::Gone,
                Ok(()) => active_av().map_or(Scan::Unknown, Scan::Passed),
                _ => Scan::Unknown,
            }
        };
        if com {
            CoUninitialize();
        }
        r
    }
}

/// Menu chuột phải trong khung giao diện: chỉ hiện ở ô nhập, chỉ giữ các mục soạn thảo.
/// Thanh địa chỉ và ô tìm kiếm có thêm "Dán và mở", "Xoá hết".
pub fn field_menu(sh: &Rc<Shared>, wv: &ICoreWebView2) -> windows::core::Result<()> {
    let s = sh.clone();
    let mut tk = 0;
    unsafe {
        wv.cast::<ICoreWebView2_11>()?.add_ContextMenuRequested(
            &webview2_com::ContextMenuRequestedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let t = a.ContextMenuTarget()?;
                if !gb(|p| t.IsEditable(p)) {
                    return a.SetHandled(true);
                }
                let items = a.MenuItems()?;
                let mut n = 0;
                items.Count(&mut n)?;
                #[cfg(feature = "selftest")]
                let names = |x: &ICoreWebView2ContextMenuItemCollection| {
                    let mut n = 0;
                    let _ = x.Count(&mut n);
                    (0..n).filter_map(|i| x.GetValueAtIndex(i).ok()).map(|x| format!("{}={}", gs(|p| x.Name(p)), gs(|p| x.Label(p)))).collect::<Vec<_>>().join(", ")
                };
                #[cfg(feature = "selftest")]
                selftest::log(&format!("  menu gốc: {}", names(&items)));
                for i in (0..n).rev() {
                    let name = items.GetValueAtIndex(i).map(|x| gs(|p| x.Name(p))).unwrap_or_default();
                    if !matches!(name.as_str(), "undo" | "redo" | "cut" | "copy" | "paste" | "selectAll") {
                        items.RemoveValueAtIndex(i)?;
                    }
                }
                if !s.main_field.get() {
                    return Ok(());
                }
                let env: ICoreWebView2Environment9 = s.env.borrow().as_ref().ok_or_else(windows::core::Error::empty)?.cast()?;
                let none = None::<&windows::Win32::System::Com::IStream>;
                let add = |at: u32, label: &str, msg: String| -> windows::core::Result<()> {
                    let it = env.CreateContextMenuItem(&hs(&tr(label)), none, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND)?;
                    let s = s.clone();
                    let mut tk = 0;
                    it.add_CustomItemSelected(
                        &webview2_com::CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
                            s.push(Ev::UiMsg(msg.clone()));
                            Ok(())
                        })),
                        &mut tk,
                    )?;
                    items.InsertValueAtIndex(at, &it)
                };
                let mut n = 0;
                items.Count(&mut n)?;
                let paste = (0..n).find(|i| items.GetValueAtIndex(*i).is_ok_and(|x| gs(|p| x.Name(p)) == "paste"));
                // chỉ đọc khay nhớ tạm lúc người dùng mở menu, để biết sẽ mở trang hay tìm kiếm
                let clip = window::paste_text(s.hwnd.get()).unwrap_or_default();
                let clip = clip.split_whitespace().collect::<Vec<_>>().join(" ");
                if !clip.is_empty() && clip.len() < 8192 {
                    let label = if urls::address(&clip).is_some() { "Dán và mở" } else { "Dán và tìm kiếm" };
                    add(paste.map_or(n, |i| i + 1), label, json!({"t":"pastego","v":clip}).to_string())?;
                    n += 1;
                }
                add(n, "Xoá hết", json!({"t":"fieldclear"}).to_string())?;
                #[cfg(feature = "selftest")]
                selftest::log(&format!("  menu hiện ra: {}", names(&items)));
                Ok(())
            })),
            &mut tk,
        )
    }
}

fn infected(d: &Dl) -> bool {
    matches!(d.scan, Scan::Bad(_)) || d.online.bad()
}

impl App {
    // ------------------------------------------------------------------ quét virus

    /// Gọi khi một lượt tải vừa xong: quét trên máy, đồng thời tra mã băm online.
    pub(super) fn scan(&mut self, id: u32) {
        if !self.cfg.scan {
            return;
        }
        let private = self.sh.private.get();
        let online = self.cfg.scan_online && !private;
        let Some(d) = self.dls.iter_mut().find(|d| d.id == id) else { return };
        d.scan = Scan::Running;
        let path = PathBuf::from(d.path.replace('/', "\\"));
        let host = urls::host(&d.url);
        let source = if private || host.is_empty() { String::new() } else { format!("https://{host}/") };
        if online && path.is_file() {
            d.online = Online::Running;
            self.checker.add(id, path.clone());
        }
        self.av.add(Job { id, path, source });
    }

    pub(super) fn on_scanned(&mut self, id: u32, r: Scan) {
        let bad = matches!(r, Scan::Bad(_));
        let d = self.dls.iter_mut().find(|d| d.id == id);
        let first = d.as_ref().is_none_or(|d| !infected(d));
        let name = d.map(|d| {
            d.scan = r;
            d.name.clone()
        });
        self.after_scan(bad && first, name);
    }

    pub(super) fn on_online(&mut self, id: u32, sha: String, r: Online) {
        let Some(d) = self.dls.iter_mut().find(|d| d.id == id) else { return };
        let first = !infected(d);
        let bad = r.bad();
        (d.sha, d.online) = (sha, r);
        let name = d.name.clone();
        self.after_scan(bad && first, Some(name));
    }

    fn after_scan(&mut self, alarm: bool, name: Option<String>) {
        if alarm {
            self.toast(&match name {
                Some(n) => format!("Cảnh báo: {n} có mã độc, đừng mở"),
                None => tr("File vừa tải có mã độc, đừng mở"),
            });
            if !self.locked && self.panel != "downloads" {
                self.panel = "downloads".into();
                self.layout();
                self.sh.dirty.set(true);
            }
        }
        self.push_dls();
    }

    /// Có được mở file này không; nếu không thì đã báo lý do.
    pub(super) fn may_open(&self, id: u32) -> bool {
        let Some(d) = self.dls.iter().find(|d| d.id == id) else { return false };
        match &d.scan {
            _ if infected(d) => self.toast("File này có mã độc nên D-Browser không mở. Hãy xoá file."),
            Scan::Running if share::risky(&d.name) => self.toast("Đang quét virus, chờ vài giây rồi mở"),
            _ => return true,
        }
        false
    }

    /// Xoá hẳn file có mã độc. Chỉ xoá đúng một file, không bao giờ xoá thư mục.
    pub(super) fn delete_bad(&mut self, id: u32) {
        let Some(i) = self.dls.iter().position(|d| d.id == id && infected(d) && matches!(d.st, St::Done)) else { return };
        let p = PathBuf::from(&self.dls[i].path);
        if p.is_dir() {
            shell(&self.dls[i].path, None);
            return self.toast("Đây là thư mục, hãy tự xoá file bị nhiễm bên trong");
        }
        if !p.exists() || std::fs::remove_file(&p).is_ok() {
            self.dls.remove(i);
            self.toast("Đã xoá file có mã độc");
        } else {
            self.toast("Chưa xoá được file, có thể chương trình khác đang mở nó");
        }
        self.push_dls();
        self.sh.dirty.set(true);
    }

    // ------------------------------------------------------------------ link giả mạo

    /// Lý do đang chặn trang, cho trang cảnh báo.
    pub(super) fn warn_why(&self, url: &str) -> Value {
        let listed = self.sh.scam.borrow().as_ref().is_some_and(|l| l.hit(&urls::host(url)).is_some());
        match phish::check(url).filter(|_| !listed) {
            Some(f) => json!({"why": f.why.code(), "brand": f.brand, "real": f.real}),
            None => json!({"why": "list"}),
        }
    }

    /// Người dùng xác nhận biết rõ trang này.
    pub(super) fn trust(&mut self, url: &str) {
        if let Some(d) = self.sh.scam_hit(url) {
            self.sh.scam_ok.borrow_mut().insert(d);
        }
        if self.sh.fake_hit(url) {
            let h = urls::host(url);
            self.sh.scam_ok.borrow_mut().insert(h.clone());
            if !self.sh.private.get() {
                self.cfg.trusted.retain(|x| *x != h);
                self.cfg.trusted.push(h);
                let n = self.cfg.trusted.len();
                self.cfg.trusted.drain(..n.saturating_sub(300));
                self.save();
            }
        }
    }

    pub(super) fn on_safety_msg(&mut self, v: &Value) -> bool {
        match v["t"].as_str().unwrap_or("") {
            "field" => self.sh.main_field.set(v["v"].as_bool().unwrap_or(false)),
            "vtkey" => {
                let k = v["v"].as_str().unwrap_or("").trim().to_ascii_lowercase();
                let ok = if k.is_empty() {
                    let _ = std::fs::remove_file(key_path());
                    true
                } else {
                    valid_key(&k) && dpapi(k.as_bytes(), false).is_some_and(|b| std::fs::write(key_path(), b).is_ok())
                };
                if ok {
                    self.checker.set_key(&k);
                    self.vt_key = !k.is_empty();
                    self.toast(if k.is_empty() { "Đã xoá khoá VirusTotal" } else { "Đã lưu khoá VirusTotal" });
                    self.sh.dirty.set(true);
                } else {
                    self.toast("Khoá không đúng: phải gồm 64 ký tự số và chữ a-f");
                }
            }
            // hai lệnh này do chính menu chuột phải phát ra, chuyển lại cho giao diện làm
            "pastego" | "fieldclear" => self.post(v.clone()),
            _ => return false,
        }
        true
    }
}
