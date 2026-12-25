#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]
mod core;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    win::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("D-Browser chạy trên Windows (dùng WebView2). Trên hệ khác chỉ chạy được bộ kiểm thử: cargo test");
}
