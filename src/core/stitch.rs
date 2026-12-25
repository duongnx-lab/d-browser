//! Ghép ảnh chụp từng màn hình thành một ảnh dài. Mã hoá nối tiếp từng dòng nên không tốn RAM theo độ dài trang.
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

/// Ảnh cao hơn mức này nhiều phần mềm xem ảnh không mở được.
pub const MAX_ROWS: usize = 30_000;

#[derive(Clone, Default)]
struct Buf(Rc<RefCell<Vec<u8>>>);
impl Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub struct Stitch {
    css_total: f64,
    css_view: f64,
    scale: f64,
    width: usize,
    total: usize,
    next: usize,
    out: Buf,
    enc: Option<png::StreamWriter<'static, Buf>>,
    pub cut: bool,
}

fn decode(data: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let mut d = png::Decoder::new(std::io::Cursor::new(data));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().ok()?;
    let mut b = vec![0; r.output_buffer_size()?];
    let i = r.next_frame(&mut b).ok()?;
    let rgb = match i.color_type {
        png::ColorType::Rgb => b,
        png::ColorType::Rgba => b.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
        _ => return None,
    };
    Some((i.width as usize, i.height as usize, rgb))
}

impl Stitch {
    /// Chiều cao cả trang và chiều cao khung nhìn, tính bằng điểm CSS.
    pub fn new(css_total: f64, css_view: f64) -> Self {
        Stitch { css_total, css_view: css_view.max(1.0), scale: 1.0, width: 0, total: 0, next: 0, out: Buf::default(), enc: None, cut: false }
    }

    /// Thêm một màn hình chụp khi trang đang cuộn tới `css_y`. Trả về vị trí cần cuộn tới tiếp theo, None là đủ.
    pub fn add(&mut self, css_y: f64, shot: &[u8]) -> Option<Option<f64>> {
        let (w, h, px) = decode(shot)?;
        if self.enc.is_none() {
            self.scale = h as f64 / self.css_view;
            self.width = w;
            let full = ((self.css_total * self.scale).round() as usize).max(h);
            self.total = full.min(MAX_ROWS);
            self.cut = full > MAX_ROWS;
            let mut e = png::Encoder::new(self.out.clone(), w as u32, self.total as u32);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.set_compression(png::Compression::Fast);
            self.enc = Some(e.write_header().ok()?.into_stream_writer().ok()?);
        }
        if w != self.width {
            return None; // người dùng đổi kích thước cửa sổ giữa chừng
        }
        let at = (css_y * self.scale).round() as usize;
        if at > self.next {
            self.blank(at.min(self.total) - self.next)?;
        }
        let from = self.next - at.min(self.next);
        let rows = h.saturating_sub(from).min(self.total - self.next);
        if rows == 0 {
            return Some(None);
        }
        self.enc.as_mut()?.write_all(&px[from * w * 3..(from + rows) * w * 3]).ok()?;
        self.next += rows;
        Some((self.next < self.total).then(|| self.next as f64 / self.scale))
    }

    fn blank(&mut self, rows: usize) -> Option<()> {
        let line = vec![255u8; self.width * 3];
        for _ in 0..rows {
            self.enc.as_mut()?.write_all(&line).ok()?;
        }
        self.next += rows;
        Some(())
    }

    pub fn finish(mut self) -> Option<Vec<u8>> {
        // trang co lại trong lúc chụp thì phần thiếu để trắng
        self.blank(self.total - self.next)?;
        self.enc.take()?.finish().ok()?;
        Some(self.out.0.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(y: usize, w: usize, h: usize) -> Vec<u8> {
        let mut v = vec![];
        let mut e = png::Encoder::new(&mut v, w as u32, h as u32);
        e.set_color(png::ColorType::Rgba);
        let px: Vec<u8> = (y..y + h).flat_map(|r| (0..w).flat_map(move |c| [(r % 251) as u8, (r / 251) as u8, c as u8, 255])).collect();
        e.write_header().unwrap().write_image_data(&px).unwrap();
        v
    }

    /// Giả làm trình duyệt: cuộn không vượt quá cuối trang.
    fn run(css: f64, view: f64, scale: f64) -> (Vec<u8>, bool, usize) {
        let mut s = Stitch::new(css, view);
        let (mut y, mut n) = (0.0f64, 0);
        loop {
            let real = y.min((css - view).max(0.0));
            n += 1;
            match s.add(real, &shot((real * scale).round() as usize, 5, (view * scale).round() as usize)).unwrap() {
                Some(t) => y = t,
                None => break,
            }
        }
        let cut = s.cut;
        (s.finish().unwrap(), cut, n)
    }

    #[test]
    fn seamless() {
        for (css, view, scale) in [(2345.0, 600.0, 1.0), (2345.0, 600.0, 1.5), (300.0, 600.0, 1.25), (1200.0, 600.0, 2.0)] {
            let (b, cut, n) = run(css, view, scale);
            let (w, h, px) = decode(&b).unwrap();
            assert_eq!((w, cut), (5, false));
            assert_eq!(h, ((css.max(view)) * scale).round() as usize);
            for r in 0..h {
                let got = px[r * 15] as usize + px[r * 15 + 1] as usize * 251;
                assert!(got.abs_diff(r) <= 1, "dòng {r} lấy nhầm dòng {got} (tỉ lệ {scale})");
            }
            assert!(n <= (css / view).ceil() as usize + 1);
        }
        let (b, cut, _) = run(50_000.0, 1000.0, 1.0);
        assert!(cut && decode(&b).unwrap().1 == MAX_ROWS);
    }
}
