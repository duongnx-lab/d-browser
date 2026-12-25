//! Khoá trình duyệt bằng mã PIN, và quyền truy cập theo từng trang.
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Quyền có thể nhớ theo trang: (mã, tên hiển thị).
pub const KINDS: [(&str, &str); 5] = [("camera", "camera"), ("micro", "micro"), ("vitri", "vị trí của bạn"), ("clipboard", "nội dung đã sao chép"), ("thongbao", "gửi thông báo")];

/// trang -> quyền -> cho phép hay chặn
pub type Perms = BTreeMap<String, BTreeMap<String, bool>>;

pub fn hash_pin(pin: &str) -> Option<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).ok()?;
    let salt = SaltString::encode_b64(&b).ok()?;
    Argon2::default().hash_password(pin.as_bytes(), &salt).ok().map(|h| h.to_string())
}

pub fn valid_pin(p: &str) -> bool {
    (4..=64).contains(&p.chars().count())
}

/// Chống dò mã: sai 5 lần thì phải chờ, mỗi lần sai sau đó chờ lâu gấp đôi.
#[derive(Default)]
pub struct Gate {
    wrong: u32,
    until: Option<Instant>,
}

impl Gate {
    pub fn wait(&self) -> u64 {
        self.until.map(|u| u.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u64).unwrap_or(0)
    }
    pub fn check(&mut self, hash: &str, pin: &str) -> bool {
        if self.wait() > 0 {
            return false;
        }
        let ok = PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(pin.as_bytes(), &h).is_ok());
        if ok {
            *self = Gate::default();
        } else {
            self.wrong += 1;
            if self.wrong >= 5 {
                self.until = Some(Instant::now() + Duration::from_secs(30 << (self.wrong - 5).min(6)));
            }
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pin() {
        let h = hash_pin("2580").unwrap();
        assert!(!h.contains("2580") && h != hash_pin("2580").unwrap());
        let mut g = Gate::default();
        assert!(g.check(&h, "2580") && !g.check(&h, "0000") && g.check(&h, "2580"));
        for _ in 0..5 {
            assert!(!g.check(&h, "1111"));
        }
        assert!(g.wait() > 25 && !g.check(&h, "2580"), "đang bị chờ thì mã đúng cũng chưa mở");
        assert!(!Gate::default().check("", "") && !Gate::default().check("rác", "x"));
        assert!(valid_pin("1234") && !valid_pin("123"));
    }
}
