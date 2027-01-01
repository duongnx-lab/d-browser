//! Thời tiết từ Open-Meteo (miễn phí, không cần khoá, dữ liệu CC BY 4.0). Chỉ toạ độ đã làm tròn khoảng 1 km được gửi đi.
use super::{config, net, Bus, CoreEv};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// (tỉnh thành hiện nay, tên tỉnh cũ nếu khác, nơi lấy số liệu, vĩ độ, kinh độ). Dòng đầu của mỗi tỉnh mang chính tên tỉnh đó.
pub const PLACES: [(&str, &str, &str, f64, f64); 63] = [
    ("Hà Nội", "", "Hà Nội", 21.02, 105.84),
    ("TP Hồ Chí Minh", "", "TP Hồ Chí Minh", 10.78, 106.70), ("TP Hồ Chí Minh", "Bình Dương", "Thủ Dầu Một", 10.98, 106.65), ("TP Hồ Chí Minh", "Bà Rịa - Vũng Tàu", "Vũng Tàu", 10.35, 107.08),
    ("Hải Phòng", "", "Hải Phòng", 20.86, 106.68), ("Hải Phòng", "Hải Dương", "Hải Dương", 20.94, 106.33),
    ("Đà Nẵng", "", "Đà Nẵng", 16.07, 108.22), ("Đà Nẵng", "Quảng Nam", "Tam Kỳ", 15.57, 108.47),
    ("Cần Thơ", "", "Cần Thơ", 10.04, 105.79), ("Cần Thơ", "Sóc Trăng", "Sóc Trăng", 9.60, 105.97), ("Cần Thơ", "Hậu Giang", "Vị Thanh", 9.78, 105.47),
    ("Huế", "", "Huế", 16.46, 107.60),
    ("An Giang", "", "Long Xuyên", 10.39, 105.44), ("An Giang", "Kiên Giang", "Rạch Giá", 10.01, 105.08),
    ("Bắc Ninh", "", "Bắc Ninh", 21.19, 106.08), ("Bắc Ninh", "Bắc Giang", "Bắc Giang", 21.27, 106.19),
    ("Cà Mau", "", "Cà Mau", 9.18, 105.15), ("Cà Mau", "Bạc Liêu", "Bạc Liêu", 9.29, 105.73),
    ("Cao Bằng", "", "Cao Bằng", 22.67, 106.26),
    ("Đắk Lắk", "", "Buôn Ma Thuột", 12.67, 108.04), ("Đắk Lắk", "Phú Yên", "Tuy Hoà", 13.10, 109.32),
    ("Điện Biên", "", "Điện Biên Phủ", 21.39, 103.02),
    ("Đồng Nai", "", "Biên Hoà", 10.94, 106.82), ("Đồng Nai", "Bình Phước", "Đồng Xoài", 11.53, 106.88),
    ("Đồng Tháp", "", "Cao Lãnh", 10.46, 105.63), ("Đồng Tháp", "Tiền Giang", "Mỹ Tho", 10.36, 106.36),
    ("Gia Lai", "", "Pleiku", 13.98, 108.00), ("Gia Lai", "Bình Định", "Quy Nhơn", 13.78, 109.22),
    ("Hà Tĩnh", "", "Hà Tĩnh", 18.34, 105.91),
    ("Hưng Yên", "", "Hưng Yên", 20.65, 106.05), ("Hưng Yên", "Thái Bình", "Thái Bình", 20.45, 106.34),
    ("Khánh Hoà", "", "Nha Trang", 12.25, 109.19), ("Khánh Hoà", "Ninh Thuận", "Phan Rang - Tháp Chàm", 11.56, 108.99),
    ("Lai Châu", "", "Lai Châu", 22.40, 103.46),
    ("Lạng Sơn", "", "Lạng Sơn", 21.85, 106.76),
    ("Lào Cai", "", "Lào Cai", 22.49, 103.97), ("Lào Cai", "Yên Bái", "Yên Bái", 21.72, 104.91),
    ("Lâm Đồng", "", "Đà Lạt", 11.95, 108.44), ("Lâm Đồng", "Bình Thuận", "Phan Thiết", 10.93, 108.10), ("Lâm Đồng", "Đắk Nông", "Gia Nghĩa", 12.00, 107.69),
    ("Nghệ An", "", "Vinh", 18.67, 105.69),
    ("Ninh Bình", "", "Ninh Bình", 20.26, 105.98), ("Ninh Bình", "Hà Nam", "Phủ Lý", 20.55, 105.91), ("Ninh Bình", "Nam Định", "Nam Định", 20.43, 106.18),
    ("Phú Thọ", "", "Việt Trì", 21.32, 105.40), ("Phú Thọ", "Hoà Bình", "Hoà Bình", 20.82, 105.34), ("Phú Thọ", "Vĩnh Phúc", "Vĩnh Yên", 21.31, 105.60),
    ("Quảng Ngãi", "", "Quảng Ngãi", 15.12, 108.79), ("Quảng Ngãi", "Kon Tum", "Kon Tum", 14.35, 108.01),
    ("Quảng Ninh", "", "Hạ Long", 20.95, 107.07),
    ("Quảng Trị", "", "Đông Hà", 16.82, 107.10), ("Quảng Trị", "Quảng Bình", "Đồng Hới", 17.47, 106.62),
    ("Sơn La", "", "Sơn La", 21.33, 103.92),
    ("Tây Ninh", "", "Tây Ninh", 11.31, 106.10), ("Tây Ninh", "Long An", "Tân An", 10.54, 106.41),
    ("Thái Nguyên", "", "Thái Nguyên", 21.59, 105.85), ("Thái Nguyên", "Bắc Kạn", "Bắc Kạn", 22.15, 105.83),
    ("Thanh Hoá", "", "Thanh Hoá", 19.80, 105.77),
    ("Tuyên Quang", "", "Tuyên Quang", 21.82, 105.21), ("Tuyên Quang", "Hà Giang", "Hà Giang", 22.82, 104.98),
    ("Vĩnh Long", "", "Vĩnh Long", 10.25, 105.97), ("Vĩnh Long", "Bến Tre", "Bến Tre", 10.24, 106.38), ("Vĩnh Long", "Trà Vinh", "Trà Vinh", 9.95, 106.34),
];

/// Nơi người dùng chọn xem thời tiết. `name` rỗng: chưa chọn.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Place {
    pub name: String,
    /// Tỉnh thành hiện nay, nếu khác tên nơi đó.
    pub prov: String,
    pub lat: f64,
    pub lon: f64,
    /// Lấy từ nút định vị.
    pub gps: bool,
}

fn place(i: usize) -> Option<Place> {
    let p = PLACES.get(i)?;
    Some(Place { name: p.2.into(), prov: if p.2.ends_with(p.0) { String::new() } else { p.0.into() }, lat: p.3, lon: p.4, gps: false })
}
pub fn pick(i: usize) -> Option<Place> {
    place(i)
}

/// Nơi theo toạ độ định vị: làm tròn tới 0,01 độ, đặt tên theo thành phố gần nhất.
pub fn near(lat: f64, lon: f64) -> Option<Place> {
    if !(lat.abs() <= 90.0 && lon.abs() <= 180.0) {
        return None;
    }
    let km = |p: &(&str, &str, &str, f64, f64)| (((p.3 - lat) * 111.0).powi(2) + ((p.4 - lon) * 111.0 * lat.to_radians().cos()).powi(2)).sqrt();
    let (i, d) = PLACES.iter().map(km).enumerate().min_by(|a, b| a.1.total_cmp(&b.1))?;
    let r = |x: f64| (x * 100.0).round() / 100.0;
    let (name, prov) = if d <= 120.0 { place(i).map(|p| (p.name, p.prov))? } else { (format!("{:.2}, {:.2}", lat, lon), String::new()) };
    Some(Place { name, prov, lat: r(lat), lon: r(lon), gps: true })
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Now {
    pub t: f64,
    pub feel: f64,
    pub hum: f64,
    pub wind: f64,
    pub code: u32,
    pub day: bool,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Hour {
    /// "2027-01-01T22:00"
    pub at: String,
    pub t: f64,
    pub code: u32,
    pub day: bool,
    /// Khả năng mưa (%), lượng mưa (mm)
    pub pop: f64,
    pub mm: f64,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Day {
    /// "2027-01-01"
    pub at: String,
    pub max: f64,
    pub min: f64,
    pub code: u32,
    pub pop: f64,
    pub mm: f64,
    pub uv: f64,
    pub rise: String,
    pub set: String,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Data {
    /// Lúc lấy số liệu (giây Unix) và nơi của số liệu.
    pub at: u64,
    pub lat: f64,
    pub lon: f64,
    pub now: Now,
    pub hours: Vec<Hour>,
    /// Hôm nay và 7 ngày tiếp theo.
    pub days: Vec<Day>,
}
impl Data {
    pub fn of(&self, p: &Place) -> bool {
        self.at > 0 && self.lat == p.lat && self.lon == p.lon
    }
}

fn url(p: &Place) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.2}&longitude={:.2}&timezone=auto&wind_speed_unit=kmh&forecast_days=8&forecast_hours=25\
         &current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day\
         &hourly=temperature_2m,weather_code,is_day,precipitation_probability,precipitation\
         &daily=temperature_2m_max,temperature_2m_min,weather_code,precipitation_probability_max,precipitation_sum,uv_index_max,sunrise,sunset",
        p.lat, p.lon
    )
}

fn parse(body: &str, p: &Place, at: u64) -> Option<Data> {
    let v: Value = serde_json::from_str(body).ok()?;
    let f = |x: &Value| x.as_f64().unwrap_or(0.0);
    let code = |x: &Value| x.as_u64().unwrap_or(0) as u32;
    let s = |x: &Value| x.as_str().unwrap_or("").chars().take(16).collect::<String>();
    let (c, h, d) = (&v["current"], &v["hourly"], &v["daily"]);
    c["temperature_2m"].as_f64()?;
    let n = |o: &Value, max: usize| o["time"].as_array().map_or(0, |a| a.len().min(max));
    // khung giờ đầu là giờ đang chạy, đã có ở phần "hiện tại"
    let hours: Vec<Hour> = (0..n(h, 25))
        .skip(1)
        .filter(|i| h["temperature_2m"][*i].is_number())
        .map(|i| Hour { at: s(&h["time"][i]), t: f(&h["temperature_2m"][i]), code: code(&h["weather_code"][i]), day: f(&h["is_day"][i]) > 0.0, pop: f(&h["precipitation_probability"][i]), mm: f(&h["precipitation"][i]) })
        .collect();
    let days: Vec<Day> = (0..n(d, 8))
        .filter(|i| d["temperature_2m_max"][*i].is_number())
        .map(|i| Day {
            at: s(&d["time"][i]), max: f(&d["temperature_2m_max"][i]), min: f(&d["temperature_2m_min"][i]), code: code(&d["weather_code"][i]), pop: f(&d["precipitation_probability_max"][i]),
            mm: f(&d["precipitation_sum"][i]), uv: f(&d["uv_index_max"][i]), rise: s(&d["sunrise"][i]), set: s(&d["sunset"][i]),
        })
        .collect();
    if hours.is_empty() || days.is_empty() {
        return None;
    }
    Some(Data {
        at, lat: p.lat, lon: p.lon, hours, days,
        now: Now { t: f(&c["temperature_2m"]), feel: f(&c["apparent_temperature"]), hum: f(&c["relative_humidity_2m"]), wind: f(&c["wind_speed_10m"]), code: code(&c["weather_code"]), day: f(&c["is_day"]) > 0.0 },
    })
}

pub fn fetch(p: Place, bus: Bus) {
    std::thread::spawn(move || {
        let r = net::get_text(&net::https_agent(), &url(&p)).ok().and_then(|b| parse(&b, &p, super::shield::now()));
        bus.send(CoreEv::Weather(p, r.map(Box::new)));
    });
}

fn path() -> std::path::PathBuf {
    config::data_dir().join("weather.json")
}
pub fn load() -> Data {
    config::load(&path())
}
pub fn save(d: &Data) {
    let _ = config::save(&path(), d);
}
pub fn forget() {
    let _ = std::fs::remove_file(path());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn places() {
        let mut prov: Vec<_> = PLACES.iter().map(|p| p.0).collect();
        prov.dedup();
        assert_eq!(prov.len(), 34, "mỗi tỉnh phải nằm liền nhau");
        assert_eq!(PLACES.iter().filter(|p| p.1.is_empty()).count(), 34);
        assert!(PLACES.iter().all(|p| (8.0..23.5).contains(&p.3) && (102.0..109.6).contains(&p.4)));
        let g = near(20.9411, 106.3333).unwrap();
        assert_eq!((g.name.as_str(), g.prov.as_str(), g.lat, g.lon, g.gps), ("Hải Dương", "Hải Phòng", 20.94, 106.33, true));
        assert_eq!(near(48.85, 2.35).unwrap().name, "48.85, 2.35");
        assert!(near(f64::NAN, 0.0).is_none() && near(91.0, 0.0).is_none() && pick(63).is_none());
        assert_eq!(pick(1).unwrap().prov, "");
    }
    #[test]
    fn reply() {
        let p = pick(5).unwrap();
        let u = url(&p);
        assert!(u.contains("latitude=20.94&longitude=106.33&") && !u.contains(' '), "{u}");
        let time = |n: usize| (0..n).map(|i| format!("\"2027-01-{:02}T{:02}:00\"", 1 + (22 + i) / 24, (22 + i) % 24)).collect::<Vec<_>>().join(",");
        let col = |n: usize, x: &str| vec![x; n].join(",");
        let body = format!(
            r#"{{"utc_offset_seconds":25200,"current":{{"time":"2027-01-01T22:15","temperature_2m":17.4,"apparent_temperature":17.1,"relative_humidity_2m":81,"wind_speed_10m":7.6,"weather_code":3,"is_day":0}},
            "hourly":{{"time":[{}],"temperature_2m":[{}],"weather_code":[{}],"is_day":[{}],"precipitation_probability":[{}],"precipitation":[{}]}},
            "daily":{{"time":[{}],"temperature_2m_max":[{}],"temperature_2m_min":[{}],"weather_code":[{}],"precipitation_probability_max":[{}],"precipitation_sum":[{}],"uv_index_max":[{}],"sunrise":[{}],"sunset":[{}]}}}}"#,
            time(25), col(25, "17.0"), col(25, "61"), col(25, "0"), col(25, "null"), col(25, "0.2"),
            (1..9).map(|d| format!("\"2027-01-{d:02}\"")).collect::<Vec<_>>().join(","), col(8, "22.1"), col(8, "15.0"), col(8, "3"), col(8, "20"), col(8, "0"), col(8, "4.5"), col(8, "\"2027-01-01T06:33\""), col(8, "\"2027-01-01T17:26\"")
        );
        let d = parse(&body, &p, 9).unwrap();
        assert!(d.hours.len() == 24 && d.hours[0].at == "2027-01-01T23:00" && d.days.len() == 8 && d.days[7].at == "2027-01-08" && d.now.hum == 81.0 && !d.now.day && d.of(&p));
        assert!(!d.of(&pick(0).unwrap()));
        for b in ["", "{}", r#"{"error":true,"reason":"x"}"#, "<html>"] {
            assert!(parse(b, &p, 9).is_none());
        }
    }
}
