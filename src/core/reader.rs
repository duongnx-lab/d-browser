//! Chế độ đọc: dùng thư viện Readability của Mozilla (Apache-2.0, cũng là thứ Firefox dùng) để lấy phần bài viết.
//! Bài được dựng ngay trong trang đó, trong shadow DOM, nên không có thêm quyền gì và tìm bằng Ctrl+F, in, chụp đều dùng được.
use serde::{Deserialize, Serialize};
use serde_json::json;

const LIB: &str = include_str!("../../assets/readability/Readability.js");
const CHECK: &str = include_str!("../../assets/readability/Readability-readerable.js");
const VIEW: &str = include_str!("../../assets/readability/view.js");

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Look {
    pub size: u32,
    pub width: u32,
    /// "sans" | "serif"
    pub font: String,
    /// "auto" | "light" | "sepia" | "dark"
    pub theme: String,
}
impl Default for Look {
    fn default() -> Self {
        Look { size: 19, width: 700, font: "sans".into(), theme: "auto".into() }
    }
}
impl Look {
    pub fn set(&mut self, k: &str, v: &serde_json::Value) {
        match (k, v.as_u64(), v.as_str().unwrap_or("")) {
            ("size", Some(n), _) => self.size = n.clamp(14, 34) as u32,
            ("width", Some(n), _) => self.width = n.clamp(480, 1200) as u32,
            ("font", _, s @ ("sans" | "serif")) => self.font = s.into(),
            ("theme", _, s @ ("auto" | "light" | "sepia" | "dark")) => self.theme = s.into(),
            _ => {}
        }
    }
}

/// Trang này có giống một bài viết không.
pub fn check_js() -> String {
    format!("(()=>{{const module=undefined;\n{CHECK}\nreturn isProbablyReaderable(document)}})()")
}
/// Bật chế độ đọc. Trả về true nếu lấy được bài.
pub fn open_js(look: &Look, minutes: &str) -> String {
    format!("(()=>{{const module=undefined;\n{LIB}\nconst LOOK={},MIN={};\n{VIEW}\n}})()", json!(look), json!(minutes))
}
pub fn look_js(look: &Look) -> String {
    format!("window.__dbread?.look({})", json!(look))
}
pub const CLOSE_JS: &str = "window.__dbread?.close()";
