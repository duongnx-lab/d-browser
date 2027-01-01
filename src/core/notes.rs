//! Ghi chú từ đoạn bôi đen trên trang, kèm nguồn và ngày giờ. Lưu trên máy trong notes.json.
use super::urls;
use serde::{Deserialize, Serialize};
use std::io::Write;

pub const MAX: usize = 5000;
const MAX_TEXT: usize = 20_000;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Note {
    pub id: u64,
    pub text: String,
    /// Rỗng nếu là ghi chú tự gõ.
    pub url: String,
    pub title: String,
    pub at: u64,
    /// Không gian làm việc lúc ghi, 0 là Chung.
    pub space: u32,
    /// Đoạn gốc trên trang, để mở lại đúng chỗ dù ghi chú đã sửa.
    pub quote: String,
}

pub fn clean_text(s: &str) -> String {
    s.replace("\r\n", "\n").chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).take(MAX_TEXT).collect::<String>().trim().to_string()
}

/// Thêm lên đầu danh sách. Trả về mã ghi chú.
pub fn add(v: &mut Vec<Note>, text: &str, url: &str, title: &str, at: u64, space: u32) -> Option<u64> {
    let text = clean_text(text);
    if v.len() >= MAX || (text.is_empty() && !url.is_empty()) {
        return None;
    }
    let id = v.iter().map(|n| n.id).max().unwrap_or(0) + 1;
    let web = urls::is_web(url);
    let quote = if web { text.chars().take(2000).collect() } else { String::new() };
    v.insert(0, Note { id, text, url: if web { url.split("#:~:").next().unwrap_or(url).into() } else { String::new() }, title: title.trim().chars().take(300).collect(), at, space, quote });
    Some(id)
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Địa chỉ mở lại trang, cuộn tới và tô sáng đúng đoạn đã ghi (Text Fragment của Chromium).
pub fn link(n: &Note) -> String {
    let lines: Vec<Vec<&str>> = n.quote.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).filter(|l| !l.is_empty()).collect();
    let (Some(a), Some(z)) = (lines.first(), lines.last()) else { return n.url.clone() };
    let words: usize = lines.iter().map(Vec::len).sum();
    let part = if lines.len() == 1 && words <= 10 { enc(&a.join(" ")) } else { format!("{},{}", enc(&a[..a.len().min(5)].join(" ")), enc(&z[z.len().saturating_sub(5)..].join(" "))) };
    format!("{}{}:~:text={part}", n.url, if n.url.contains('#') { "" } else { "#" })
}

/// Giờ địa phương dạng 31/12/2026 23:10; `tz` là số phút lệch so với UTC.
pub fn when(at: u64, tz: i64) -> String {
    let s = at as i64 + tz.clamp(-1440, 1440) * 60;
    let (d, r) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    let z = d + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{:02}/{m:02}/{y} {:02}:{:02}", doy - (153 * mp + 2) / 5 + 1, r / 3600, r % 3600 / 60)
}

/// Chữ để dán sang chỗ khác, kèm nguồn.
pub fn plain(n: &Note, tz: i64, source: &str) -> String {
    if n.url.is_empty() {
        return n.text.clone();
    }
    let t = if n.title.is_empty() { urls::host(&n.url) } else { n.title.clone() };
    format!("{}\r\n\r\n{source}: {t}, {} ({})", n.text.replace('\n', "\r\n"), n.url, when(n.at, tz))
}

fn xml(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c as u32, 0..=8 | 11 | 12 | 14..=31 | 0xFFFE | 0xFFFF))
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            c => c.to_string(),
        })
        .collect()
}

/// Xuất ra file Word: mỗi ghi chú một đoạn, dưới là nguồn bấm được.
pub fn docx(v: &[Note], heading: &str, source: &str, tz: i64) -> Result<Vec<u8>, String> {
    let (mut body, mut rels) = (String::new(), String::new());
    let run = |t: &str, pr: &str| format!("<w:r><w:rPr>{pr}</w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>", xml(t));
    body += &format!("<w:p><w:pPr><w:spacing w:after=\"240\"/></w:pPr>{}</w:p>", run(heading, "<w:b/><w:sz w:val=\"32\"/>"));
    for (i, n) in v.iter().enumerate() {
        for l in n.text.lines() {
            body += &format!("<w:p><w:pPr><w:spacing w:after=\"60\"/></w:pPr>{}</w:p>", run(l, ""));
        }
        let mut foot = String::new();
        if !n.url.is_empty() {
            rels += &format!("<Relationship Id=\"n{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>", xml(&n.url));
            let t = if n.title.is_empty() { urls::host(&n.url) } else { n.title.clone() };
            foot += &run(&format!("{source}: "), "<w:i/><w:color w:val=\"666666\"/><w:sz w:val=\"20\"/>");
            foot += &format!("<w:hyperlink r:id=\"n{i}\">{}</w:hyperlink>", run(&t, "<w:i/><w:color w:val=\"0563C1\"/><w:sz w:val=\"20\"/><w:u w:val=\"single\"/>"));
            foot += &run(", ", "<w:i/><w:color w:val=\"666666\"/><w:sz w:val=\"20\"/>");
        }
        foot += &run(&when(n.at, tz), "<w:i/><w:color w:val=\"666666\"/><w:sz w:val=\"20\"/>");
        body += &format!("<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"6\" w:color=\"CCCCCC\"/></w:pBdr><w:spacing w:after=\"200\"/></w:pPr>{foot}</w:p>");
    }
    let head = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
    let files = [
        ("[Content_Types].xml", format!("{head}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/></Types>")),
        ("_rels/.rels", format!("{head}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>")),
        ("word/_rels/document.xml.rels", format!("{head}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"s1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>{rels}</Relationships>")),
        ("word/styles.xml", format!("{head}<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Times New Roman\" w:hAnsi=\"Times New Roman\" w:cs=\"Times New Roman\" w:eastAsia=\"Times New Roman\"/><w:sz w:val=\"26\"/><w:lang w:val=\"vi-VN\"/></w:rPr></w:rPrDefault></w:docDefaults></w:styles>")),
        ("word/document.xml", format!("{head}<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1134\" w:right=\"1134\" w:bottom=\"1134\" w:left=\"1701\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>")),
    ];
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (n, t) in files {
        z.start_file(n, zip::write::SimpleFileOptions::default()).map_err(|e| e.to_string())?;
        z.write_all(t.as_bytes()).map_err(|e| e.to_string())?;
    }
    z.finish().map(|c| c.into_inner()).map_err(|e| e.to_string())
}

/// Trộn ghi chú từ bản sao lưu, bỏ những cái đã có.
pub fn merge(v: &mut Vec<Note>, from: Vec<Note>) -> usize {
    let mut n = 0;
    for x in from {
        if v.len() < MAX && !v.iter().any(|y| y.text == x.text && y.url == x.url) {
            let id = v.iter().map(|n| n.id).max().unwrap_or(0) + 1;
            v.push(Note { id, text: clean_text(&x.text), url: if urls::is_web(&x.url) { x.url } else { String::new() }, space: 0, ..x });
            n += 1;
        }
    }
    v.sort_by_key(|n| std::cmp::Reverse(n.at));
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn add_and_link() {
        let mut v = vec![];
        let a = add(&mut v, "  Điều 5. Chi phí\r\n dự phòng \u{7}", "https://thuvienphapluat.vn/a?x=1", "Thông tư", 1_798_732_800, 2).unwrap();
        assert_eq!((v[0].text.as_str(), v[0].space), ("Điều 5. Chi phí\n dự phòng", 2));
        assert!(add(&mut v, "  \n", "https://a.vn/", "", 1, 0).is_none(), "bôi đen khoảng trắng thì không lưu");
        let b = add(&mut v, "", "", "", 2, 0).unwrap();
        assert!(b > a && v[0].id == b, "ghi chú mới nằm trên, ghi chú trống tự gõ thì được");
        assert_eq!(link(&v[1]), "https://thuvienphapluat.vn/a?x=1#:~:text=%C4%90i%E1%BB%81u%205.%20Chi%20ph%C3%AD,d%E1%BB%B1%20ph%C3%B2ng");
        let one = |q: &str, u: &str| link(&Note { quote: q.into(), url: u.into(), ..Default::default() });
        assert_eq!(one("a-b, c", "https://a.vn/#x"), "https://a.vn/#x:~:text=a%2Db%2C%20c");
        assert_eq!(one("1 2 3 4 5 6 7 8 9 10 11 12", "https://a.vn/"), "https://a.vn/#:~:text=1%202%203%204%205,8%209%2010%2011%2012");
        assert_eq!(one("", "https://a.vn/"), "https://a.vn/");
        assert!(add(&mut v, "x", "javascript:alert(1)", "", 1, 0).is_some() && v[0].url.is_empty());
    }
    #[test]
    fn dates() {
        assert_eq!(when(0, 0), "01/01/1970 00:00");
        assert_eq!(when(1_798_736_820, 420), "01/01/2027 00:07");
        assert_eq!(when(1_709_164_800, 420), "29/02/2024 07:00");
    }
    #[test]
    fn word_file() {
        let mut v = vec![];
        add(&mut v, "Giá <thép> & \"xi măng\"\nDòng hai \u{1}", "https://a.vn/?a=1&b=2", "Trang \u{b} A", 1_798_736_820, 0);
        add(&mut v, "Tự gõ", "", "", 1_798_736_820, 0);
        let b = docx(&v, "Ghi chú", "Nguồn", 420).unwrap();
        if let Ok(p) = std::env::var("NOTES_OUT") {
            std::fs::write(p, &b).unwrap();
        }
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(b)).unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut z.by_name("word/document.xml").unwrap(), &mut s).unwrap();
        assert!(s.contains("Giá &lt;thép&gt; &amp; &quot;xi măng&quot;") && s.contains("01/01/2027 00:07") && !s.contains('\u{1}') && !s.contains('\u{b}'));
        assert_eq!(plain(&v[1], 420, "Nguồn"), "Giá <thép> & \"xi măng\"\r\nDòng hai\r\n\r\nNguồn: Trang  A, https://a.vn/?a=1&b=2 (01/01/2027 00:07)".replace("  A", " \u{b} A"));
    }
    #[test]
    fn merging() {
        let n = |t: &str, at| Note { id: 1, text: t.into(), at, ..Default::default() };
        let mut v = vec![n("a", 5)];
        assert_eq!(merge(&mut v, vec![n("a", 9), n("b", 7), Note { url: "file:///c".into(), ..n("c", 1) }]), 2);
        assert_eq!(v.iter().map(|n| (n.id, n.text.as_str(), n.url.as_str())).collect::<Vec<_>>(), [(2, "b", ""), (1, "a", ""), (3, "c", "")]);
    }
}
