//! Bảng ghi chú: lưu đoạn bôi đen kèm nguồn, tìm, sửa, mở lại đúng chỗ, xuất ra Word.
use super::app::{self, App, Show};
use super::*;
use crate::core::lang::tr;
use crate::core::notes::{self, Note};
use crate::core::{config, shield, urls};
use serde_json::{json, Value};

fn path() -> std::path::PathBuf {
    config::data_dir().join("notes.json")
}
pub fn load() -> Vec<Note> {
    config::load(&path())
}
/// Số phút lệch của giờ địa phương so với UTC.
fn tz() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut i = TIME_ZONE_INFORMATION::default();
    let k = unsafe { GetTimeZoneInformation(&mut i) };
    -(i.Bias as i64 + if k == 2 { i.DaylightBias as i64 } else { i.StandardBias as i64 })
}

impl App {
    /// Đọc lại trước khi ghi vì cửa sổ khác có thể vừa thêm ghi chú.
    pub(super) fn edit_notes<R>(&mut self, f: impl FnOnce(&mut Vec<Note>) -> R) -> R {
        let mut v = load();
        let r = f(&mut v);
        if config::save(&path(), &v).is_err() {
            self.toast("Không ghi được ghi chú, kiểm tra ổ đĩa còn chỗ không");
        }
        self.notes = v;
        self.push_notes();
        r
    }

    pub(super) fn push_notes(&self) {
        self.post(json!({"t": "notes", "items": self.notes.iter().map(|n| json!({"id": n.id, "text": n.text, "url": n.url, "title": n.title, "at": n.at, "space": n.space})).collect::<Vec<_>>()}));
    }

    /// Lưu đoạn vừa bôi đen (từ menu chuột phải).
    pub(super) fn note_selection(&mut self, tab: u32, text: &str, page: &str) {
        let cur = self.spaces.cur;
        let title = self.tab(tab).filter(|t| t.url.split('#').next() == page.split('#').next()).map(|t| t.title.clone()).unwrap_or_default();
        let ok = self.edit_notes(|v| notes::add(v, text, page, &title, shield::now(), cur)).is_some();
        if ok {
            self.post(json!({"t": "noted"}));
        } else {
            self.toast("Không lưu được ghi chú này");
        }
    }

    pub(super) fn on_note_msg(&mut self, v: &Value) -> bool {
        let id = v["id"].as_u64().unwrap_or(0);
        let find = |a: &App| a.notes.iter().find(|n| n.id == id).cloned();
        match v["t"].as_str().unwrap_or("") {
            "notes" => {
                self.notes = load();
                self.push_notes();
            }
            "notenew" => {
                let cur = self.spaces.cur;
                let new = self.edit_notes(|v| notes::add(v, "", "", "", shield::now(), cur));
                self.post(json!({"t": "noteedit", "id": new}));
            }
            "noteset" => {
                let text = notes::clean_text(v["text"].as_str().unwrap_or(""));
                self.edit_notes(|l| {
                    if let Some(n) = l.iter_mut().find(|n| n.id == id) {
                        n.text = text;
                    }
                    l.retain(|n| !(n.text.is_empty() && n.url.is_empty()));
                });
            }
            "notedel" => self.edit_notes(|l| l.retain(|n| n.id != id)),
            "noteopen" => {
                if let Some(n) = find(self).filter(|n| urls::is_web(&n.url)) {
                    self.open(&notes::link(&n), false);
                }
            }
            "notecopy" => {
                if let Some(n) = find(self) {
                    window::copy_text(self.sh.hwnd.get(), &notes::plain(&n, tz(), &tr("Nguồn")));
                    self.toast("Đã chép ghi chú kèm nguồn");
                }
            }
            "noteexport" => {
                let ids: Vec<u64> = v["ids"].as_array().into_iter().flatten().filter_map(|x| x.as_u64()).collect();
                let list: Vec<Note> = self.notes.iter().filter(|n| ids.contains(&n.id)).cloned().collect();
                let p = app::unique(&self.dl_dir(), &format!("{}.docx", tr("Ghi chú")));
                match notes::docx(&list, &tr("Ghi chú"), &tr("Nguồn"), tz()).and_then(|b| std::fs::write(&p, b).map_err(|e| e.to_string())) {
                    Ok(()) => {
                        self.toast(&format!("Đã xuất ra {}", p.display()));
                        if !p.to_string_lossy().contains('"') && !cfg!(feature = "selftest") {
                            app::shell("explorer.exe", Some(&format!("/select,\"{}\"", p.display())));
                        }
                    }
                    Err(e) => self.toast(&format!("Không xuất được: {e}")),
                }
            }
            _ => return false,
        }
        true
    }

    // ------------------------------------------------------------------ chế độ nhà phát triển

    pub(super) fn apply_dev(&self) {
        self.sh.dev.set(self.cfg.dev);
        for wv in self.all_tabs().filter_map(|t| t.wv.as_ref()).chain(self.svc.iter().map(|x| &x.1)).chain(self.side.iter().filter_map(|s| s.wv.as_ref())).chain(self.peek.iter().filter_map(|p| p.tab.wv.as_ref())) {
            unsafe {
                let _ = wv.Settings().and_then(|s| s.SetAreDevToolsEnabled(self.cfg.dev));
            }
        }
    }
    pub(super) fn dev_tools(&self) {
        match self.cur().filter(|t| t.show == Show::Web && self.cfg.dev).and_then(|t| t.wv.as_ref()) {
            Some(wv) => unsafe {
                let _ = wv.OpenDevToolsWindow();
            },
            None => self.toast("Hãy mở một trang web trước"),
        }
    }
}
