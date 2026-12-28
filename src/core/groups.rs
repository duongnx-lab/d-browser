//! Nhóm tab. Các tab cùng nhóm luôn nằm liền nhau; 0 là không thuộc nhóm nào.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Group {
    pub id: u32,
    pub name: String,
    /// Thứ tự màu trong bảng màu của giao diện, 0 tới 7.
    pub color: u8,
    pub fold: bool,
}
pub const COLORS: u8 = 8;

/// Tab ở vị trí `i` vừa được kéo tới chỗ mới: nằm lọt giữa một nhóm thì vào nhóm đó, rời xa nhóm cũ thì ra khỏi nhóm.
pub fn settle(g: &mut [u32], i: usize) {
    let (l, r) = (if i > 0 { g[i - 1] } else { 0 }, g.get(i + 1).copied().unwrap_or(0));
    if l != 0 && l == r {
        g[i] = l;
    } else if g[i] != 0 && l != g[i] && r != g[i] && g.iter().filter(|x| **x == g[i]).count() > 1 {
        g[i] = 0;
    }
}

/// Vị trí ngay sau thành viên cuối của nhóm.
pub fn end_of(g: &[u32], id: u32) -> Option<usize> {
    g.iter().rposition(|x| *x == id).map(|i| i + 1)
}

/// Màu ít dùng nhất, để nhóm mới dễ phân biệt.
pub fn next_color(have: &[Group]) -> u8 {
    // bỏ qua màu xám (0) khi tự chọn
    (1..COLORS).min_by_key(|c| have.iter().filter(|g| g.color == *c).count()).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stay_together() {
        let run = |v: &[u32], i: usize| {
            let mut g = v.to_vec();
            settle(&mut g, i);
            g[i]
        };
        assert_eq!(run(&[1, 0, 1], 1), 1, "thả vào giữa nhóm");
        assert_eq!(run(&[1, 0, 2], 1), 0, "giữa hai nhóm khác nhau thì đứng riêng");
        assert_eq!(run(&[1, 1, 0], 1), 1, "vẫn sát nhóm");
        assert_eq!(run(&[1, 0, 1], 2), 0, "kéo ra xa nhóm");
        assert_eq!(run(&[0, 3, 0], 1), 3, "nhóm chỉ có một tab thì đi theo tab");
        assert_eq!(run(&[2, 1, 2, 1], 1), 2, "từ nhóm 1 thả vào giữa nhóm 2");
        assert_eq!((end_of(&[0, 5, 5, 0], 5), end_of(&[0], 5)), (Some(3), None));
        // kéo thả ngẫu nhiên nhiều lần: nhóm không bao giờ bị tách làm hai
        let (mut g, mut s) = (vec![0u32, 1, 1, 1, 0, 2, 2, 0, 3], 7u64);
        for _ in 0..5000 {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let (a, b) = ((s >> 33) as usize % g.len(), (s >> 45) as usize % g.len());
            let x = g.remove(a);
            g.insert(b, x);
            settle(&mut g, b);
            for id in 1..=3 {
                let p: Vec<usize> = (0..g.len()).filter(|i| g[*i] == id).collect();
                assert!(p.is_empty() || p[p.len() - 1] - p[0] + 1 == p.len(), "{g:?}");
            }
        }
        let mk = |c| Group { color: c, ..Default::default() };
        assert_eq!((next_color(&[]), next_color(&[mk(1), mk(2)])), (1, 3));
    }
}
