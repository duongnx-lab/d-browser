//! Các cặp tab xem cạnh nhau. Trong hàng tab, hai tab của một cặp luôn đứng liền nhau, tab trái trước.
use serde::Serialize;

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct Pair {
    pub l: u32,
    pub r: u32,
    /// Phần bề rộng dành cho bên trái.
    pub at: f64,
}

pub fn clamp(v: f64) -> f64 {
    if v.is_finite() { v.clamp(0.2, 0.8) } else { 0.5 }
}

impl Pair {
    pub fn has(&self, id: u32) -> bool {
        id != 0 && (self.l == id || self.r == id)
    }
    pub fn other(&self, id: u32) -> u32 {
        if self.l == id { self.r } else { self.l }
    }
}

/// Sắp lại thứ tự sau khi hàng tab thay đổi. `moved` là tab người dùng vừa kéo (0 nếu không có):
/// kéo một tab thì tab kia đi theo; thả tab này qua phía bên kia của tab nọ thì đổi bên.
/// Trả về thứ tự mới của các tab.
pub fn arrange(order: &[u32], pairs: &mut Vec<Pair>, moved: u32) -> Vec<u32> {
    let mut v = order.to_vec();
    pairs.retain(|p| p.l != p.r && v.contains(&p.l) && v.contains(&p.r));
    for p in pairs.iter_mut() {
        let at = |v: &[u32], id: u32| v.iter().position(|x| *x == id).unwrap_or(0);
        let (i, j) = (at(&v, p.l), at(&v, p.r));
        if j == i + 1 {
            continue;
        }
        if i == j + 1 && p.has(moved) {
            *p = Pair { l: p.r, r: p.l, at: 1.0 - p.at };
            continue;
        }
        // tab đứng yên là tab vừa kéo, còn không thì là tab bên trái
        let anchor = if p.r == moved { p.r } else { p.l };
        let other = p.other(anchor);
        v.retain(|x| *x != other);
        let k = at(&v, anchor);
        v.insert(if other == p.r { k + 1 } else { k }, other);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(l: u32, r: u32) -> Pair {
        Pair { l, r, at: 0.3 }
    }
    #[test]
    fn order() {
        let run = |o: &[u32], ps: &[Pair], m: u32| {
            let mut ps = ps.to_vec();
            (arrange(o, &mut ps, m), ps)
        };
        assert_eq!(run(&[1, 2, 3], &[p(1, 2)], 0).0, [1, 2, 3]);
        assert_eq!(run(&[1, 3, 2], &[p(1, 2)], 0).0, [1, 2, 3], "tab khác chen vào giữa");
        assert_eq!(run(&[2, 3, 4, 1], &[p(1, 2)], 1).0, [3, 4, 1, 2], "kéo tab trái ra xa");
        assert_eq!(run(&[2, 1, 3, 4], &[p(1, 2)], 0).0, [1, 2, 3, 4]);
        assert_eq!(run(&[2, 3, 1], &[p(1, 2)], 2).0, [1, 2, 3], "kéo tab phải lên đầu");
        let (o, ps) = run(&[2, 1, 3], &[p(1, 2)], 1);
        assert_eq!((o, ps[0].l, ps[0].r), (vec![2, 1, 3], 2, 1));
        assert!((ps[0].at - 0.7).abs() < 1e-9);
        let (o, ps) = run(&[1, 3], &[p(1, 2)], 0);
        assert_eq!((o, ps.len()), (vec![1, 3], 0), "đóng một tab thì hết cặp");
        assert_eq!(run(&[1, 3, 2, 4], &[p(1, 2), p(3, 4)], 0).0, [1, 2, 3, 4]);
    }
}
