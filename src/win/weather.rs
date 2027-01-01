//! Thời tiết ở trang khởi động: lấy số liệu khi cần, chọn nơi, định vị bằng Windows.
use super::app::{self, App};
use crate::core::{shield, weather, CoreEv};
use serde_json::{json, Value};
use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator, PositionStatus};
use windows::Foundation::TimeSpan;

/// Số liệu cũ hơn mức này (giây) thì lấy lại; lỗi thì đợi một phút mới thử tiếp.
const FRESH: u64 = 30 * 60;
const RETRY: u64 = 60;

#[derive(Default)]
pub(super) struct Wx {
    pub(super) data: weather::Data,
    loaded: bool,
    busy: bool,
    tried: u64,
    failed: bool,
    locating: bool,
}

/// Hỏi dịch vụ định vị của Windows (Wi-Fi, GPS, hoặc địa chỉ mạng).
fn locate() -> Result<(f64, f64), &'static str> {
    const OFF: &str = "off";
    const FAIL: &str = "fail";
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let denied = |e: windows::core::Error| if e.code().0 as u32 == 0x8007_0005 { OFF } else { FAIL };
    // Windows 11 bản mới hỏi người dùng ở bước này; bản cũ có thể không hỗ trợ nên bỏ qua lỗi
    let asked = Geolocator::RequestAccessAsync().and_then(|o| o.join());
    if asked.is_ok_and(|s| s == GeolocationAccessStatus::Denied) {
        return Err(OFF);
    }
    let g = Geolocator::new().map_err(denied)?;
    if g.LocationStatus().is_ok_and(|s| s == PositionStatus::Disabled) {
        return Err(OFF);
    }
    let s = |n: i64| TimeSpan { Duration: n * 10_000_000 };
    let p = g.GetGeopositionAsyncWithAgeAndTimeout(s(600), s(20)).and_then(|o| o.join()).map_err(denied)?;
    let c = p.Coordinate().and_then(|c| c.Point()).and_then(|c| c.Position()).map_err(|_| FAIL)?;
    Ok((c.Latitude, c.Longitude))
}

impl App {
    /// Khung giao diện đang hiện trang khởi động: gửi số liệu đang có, lấy mới nếu đã cũ.
    fn wx_get(&mut self, force: bool) {
        if self.sh.private.get() {
            return;
        }
        if !std::mem::replace(&mut self.wx.loaded, true) {
            self.wx.data = weather::load();
        }
        let (p, now) = (self.cfg.place.clone(), shield::now());
        let old = !self.wx.data.of(&p) || now.saturating_sub(self.wx.data.at) >= FRESH;
        if self.cfg.start_wx && !p.name.is_empty() && old && !self.wx.busy && (force || now.saturating_sub(self.wx.tried) >= RETRY) {
            (self.wx.busy, self.wx.tried) = (true, now);
            weather::fetch(p, self.bus.clone());
        }
        self.wx_post();
    }

    pub(super) fn wx_post(&self) {
        let p = &self.cfg.place;
        let d = self.wx.data.of(p).then_some(&self.wx.data);
        self.post(json!({"t": "wx", "place": if p.name.is_empty() { Value::Null } else { json!({"name": p.name, "prov": p.prov, "gps": p.gps}) }, "data": d, "busy": self.wx.busy, "failed": self.wx.failed, "locating": self.wx.locating}));
    }

    pub(super) fn on_weather(&mut self, p: weather::Place, d: Option<Box<weather::Data>>) {
        self.wx.busy = false;
        if p != self.cfg.place {
            // người dùng đã đổi nơi trong lúc chờ
            return self.wx_get(true);
        }
        self.wx.failed = d.is_none();
        if let Some(d) = d {
            weather::save(&d);
            self.wx.data = *d;
        }
        self.wx_post();
    }

    fn wx_place(&mut self, p: weather::Place) {
        self.cfg.place = p;
        self.cfg.start_wx = true;
        self.wx.failed = false;
        self.save();
        self.sh.dirty.set(true);
        self.wx_get(true);
    }

    pub(super) fn on_located(&mut self, r: Result<(f64, f64), &'static str>) {
        self.wx.locating = false;
        match r.and_then(|(a, b)| weather::near(a, b).ok_or("fail")) {
            Ok(p) => {
                self.post(json!({"t": "wxloc", "ok": true}));
                self.wx_place(p);
            }
            Err(e) => {
                self.post(json!({"t": "wxloc", "ok": false, "why": e}));
                self.wx_post();
            }
        }
    }

    pub(super) fn on_wx_msg(&mut self, v: &Value) -> bool {
        match v["t"].as_str().unwrap_or("") {
            "wxget" => self.wx_get(v["force"].as_bool().unwrap_or(false)),
            "wxplaces" => self.post(json!({"t": "wxplaces", "items": weather::PLACES.iter().map(|p| json!([p.0, p.1, p.2])).collect::<Vec<_>>()})),
            "wxpick" => {
                if let Some(p) = v["i"].as_u64().and_then(|i| weather::pick(i as usize)) {
                    self.wx_place(p);
                }
            }
            "wxlocate" if !self.wx.locating => {
                self.wx.locating = true;
                self.wx_post();
                let bus = self.bus.clone();
                std::thread::spawn(move || bus.send(CoreEv::Located(locate())));
            }
            "wxforget" => {
                self.cfg.place = Default::default();
                self.wx.data = Default::default();
                weather::forget();
                self.save();
                self.sh.dirty.set(true);
                self.wx_post();
            }
            "wxprivacy" => app::shell("ms-settings:privacy-location", None),
            _ => return false,
        }
        true
    }
}
