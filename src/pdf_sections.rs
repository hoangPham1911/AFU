//! Section-aware chunking for PDF text from `pdftotext` (pages separated by
//! form feeds). No layout model: structure comes from the text itself.
//!
//! 1. Lines are cleaned (broken glyphs, control characters, spacing).
//! 2. Running headers and footers (the same short line at the top or bottom
//!    of several pages), page numbers and table-of-contents entries go.
//! 3. In a Vietnamese–Korean bilingual document the Korean lines and words go,
//!    so chunks carry more Vietnamese per token.
//! 4. Numbered headings (`1.`, `1.1`, `2.3.1`) and part headings (`Phần 2 ·
//!    …`) are found; numbered candidates are kept only when they form a
//!    plausible outline (the best-weighted increasing chain), so list items
//!    and table-of-contents lines are not taken for headings.
//! 5. Chunks follow sections, not pages, and start with the heading path,
//!    like the Word and PowerPoint chunks.

use std::collections::{HashMap, HashSet};

/// Chunker name stored with each version; changing the algorithm means a new
/// name so old PDFs are split again on the next scan.
pub(crate) const CHUNKER: &str = "pdf-sections-1";

const CHUNK_CHARS: usize = 2_000;
const HEADING_CHARS: usize = 100;
/// Lines this close to the top or bottom of a page can be running headers.
const EDGE_LINES: usize = 4;

/// A cleaned line and its 1-based page.
#[derive(Clone, Debug)]
struct Line {
    page: i32,
    text: String,
}

/// Cleans the text, then chunks it by section. When no heading is found the
/// cleaned pages are returned instead (form-feed separated) for the plain
/// page chunker.
pub(crate) fn chunk(text: &str) -> Result<Vec<(Option<i32>, String)>, String> {
    let lines = clean(text);
    match sections(&lines) {
        Some(chunks) => Ok(chunks),
        None => {
            let pages = lines.last().map_or(0, |line| line.page);
            let mut out = vec![String::new(); pages.max(0) as usize];
            for line in &lines {
                let page = &mut out[line.page as usize - 1];
                if !page.is_empty() {
                    page.push('\n');
                }
                page.push_str(&line.text);
            }
            Err(out.join("\u{c}"))
        }
    }
}

fn clean(text: &str) -> Vec<Line> {
    let mut pages: Vec<Vec<String>> = text
        .split('\u{c}')
        .map(|page| page.lines().filter_map(tidy).collect())
        .collect();
    // pdftotext ends the last page with a form feed.
    while pages.last().is_some_and(|page| page.is_empty()) {
        pages.pop();
    }
    drop_running_lines(&mut pages);
    if bilingual(&pages) {
        for page in &mut pages {
            page.retain_mut(|line| match without_korean(line) {
                Some(kept) => {
                    *line = kept;
                    true
                }
                None => false,
            });
        }
    }
    // After the Korean step, so "Mục lục · 목차" is recognised as a title.
    for page in &mut pages {
        drop_contents(page);
    }
    pages
        .into_iter()
        .enumerate()
        .flat_map(|(index, page)| {
            page.into_iter().map(move |text| Line {
                page: index as i32 + 1,
                text,
            })
        })
        .collect()
}

/// One line with spacing collapsed, broken glyphs and control characters
/// removed and absurdly long "words" cut. Lines without a letter (page
/// numbers, callout numbers, separators) are dropped.
fn tidy(line: &str) -> Option<String> {
    let words: Vec<String> = line
        .split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|c| *c != '\u{fffd}' && !c.is_control())
                .take(300)
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect();
    let line = words.join(" ");
    line.chars().any(char::is_alphabetic).then_some(line)
}

/// Key under which repeated lines are compared: lowercase, digits folded.
fn shape(line: &str) -> String {
    line.chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .flat_map(char::to_lowercase)
        .collect()
}

fn edge(index: usize, len: usize) -> bool {
    index < EDGE_LINES || index + EDGE_LINES >= len
}

/// Removes lines repeated at the top or bottom of at least three pages (a
/// running title, "Trang 3/44"). A repeated part heading keeps its first
/// occurrence: it marks where the part starts.
fn drop_running_lines(pages: &mut [Vec<String>]) {
    let mut seen: HashMap<String, HashSet<usize>> = HashMap::new();
    for (number, page) in pages.iter().enumerate() {
        for (index, line) in page.iter().enumerate() {
            if edge(index, page.len()) && line.chars().count() <= HEADING_CHARS {
                seen.entry(shape(line)).or_default().insert(number);
            }
        }
    }
    let repeated: HashSet<String> = seen
        .into_iter()
        .filter(|(_, pages)| pages.len() >= 3)
        .map(|(key, _)| key)
        .collect();
    let mut kept_part = HashSet::new();
    for page in pages.iter_mut() {
        let len = page.len();
        let mut index = 0;
        page.retain(|line| {
            let at_edge = edge(index, len);
            index += 1;
            let key = shape(line);
            if !at_edge || !repeated.contains(&key) {
                return true;
            }
            part_heading(line).is_some() && kept_part.insert(key)
        });
    }
}

/// Removes a table of contents: a "Mục lục" / "Contents" title and the
/// numbered or page-numbered entries right after it.
fn drop_contents(page: &mut Vec<String>) {
    let title = |line: &str| {
        let key = line
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        matches!(
            key.as_str(),
            "mục lục" | "muc luc" | "nội dung" | "contents" | "table of contents" | "목차"
        )
    };
    let entry = |line: &str| {
        let first = line.split_whitespace().next().unwrap_or_default();
        line.starts_with(|c: char| c.is_ascii_digit())
            || part_word(first)
            || line.contains("....")
            || line
                .split_whitespace()
                .last()
                .is_some_and(|word| word.chars().all(|c| c.is_ascii_digit()))
    };
    let Some(start) = page.iter().position(|line| title(line)) else {
        return;
    };
    let end = page[start + 1..]
        .iter()
        .position(|line| !entry(line))
        .map_or(page.len(), |offset| start + 1 + offset);
    page.drain(start..end);
}

fn hangul(c: char) -> bool {
    matches!(c, '\u{ac00}'..='\u{d7a3}' | '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}')
}

fn vietnamese(c: char) -> bool {
    c.is_alphabetic() && matches!(c, '\u{c0}'..='\u{1ef9}')
}

/// Share of the letters that are Hangul.
fn hangul_share(line: &str) -> f32 {
    let letters = line.chars().filter(|c| c.is_alphabetic()).count();
    if letters == 0 {
        return 0.0;
    }
    line.chars().filter(|c| hangul(*c)).count() as f32 / letters as f32
}

/// A document is bilingual when at least a fifth of its lines are Vietnamese
/// and at least a fifth are mostly Korean.
fn bilingual(pages: &[Vec<String>]) -> bool {
    let lines: Vec<&String> = pages.iter().flatten().collect();
    if lines.is_empty() {
        return false;
    }
    let korean = lines.iter().filter(|line| hangul_share(line) > 0.5).count();
    let vietnamese = lines
        .iter()
        .filter(|line| line.chars().any(vietnamese))
        .count();
    korean * 5 >= lines.len() && vietnamese * 5 >= lines.len()
}

fn separator(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| "·•—–-/|:;,()[]→".contains(c))
}

/// The line without its Korean words; `None` when nothing Vietnamese is left.
fn without_korean(line: &str) -> Option<String> {
    if hangul_share(line) > 0.5 {
        return None;
    }
    if !line.chars().any(hangul) {
        return Some(line.to_owned());
    }
    let mut words: Vec<&str> = Vec::new();
    for word in line.split(' ').filter(|word| !word.chars().any(hangul)) {
        // Collapse the separators left between removed words.
        if separator(word) && words.last().is_some_and(|last| separator(last)) {
            continue;
        }
        words.push(word);
    }
    while words.last().is_some_and(|word| separator(word)) {
        words.pop();
    }
    while words.first().is_some_and(|word| separator(word)) {
        words.remove(0);
    }
    let line = words.join(" ");
    line.chars().any(char::is_alphabetic).then_some(line)
}

fn part_word(word: &str) -> bool {
    matches!(
        word,
        "PHẦN" | "Phần" | "CHƯƠNG" | "Chương" | "PART" | "Part" | "CHAPTER" | "Chapter"
    )
}

fn roman(value: &str) -> Option<u32> {
    let mut total = 0;
    let mut last = 0;
    for c in value.chars().rev() {
        let digit = match c {
            'I' => 1,
            'V' => 5,
            'X' => 10,
            _ => return None,
        };
        if digit < last {
            total -= digit;
        } else {
            total += digit;
            last = digit;
        }
    }
    (total > 0).then_some(total)
}

/// `Phần 2 · AMR Fleet Web` → (2, line). The title must have words and must
/// not name another part (a contents line such as `Phần 2 Phần 3`).
fn part_heading(line: &str) -> Option<u32> {
    if line.chars().count() > HEADING_CHARS {
        return None;
    }
    let mut words = line.split_whitespace();
    if !part_word(words.next()?) {
        return None;
    }
    let number = words.next()?.trim_end_matches(['.', ':', '·']);
    let number = number.parse().ok().or_else(|| roman(number))?;
    let rest: Vec<&str> = words.collect();
    let letters = rest
        .iter()
        .flat_map(|word| word.chars())
        .filter(|c| c.is_alphabetic())
        .count();
    (letters >= 3 && !rest.iter().any(|word| part_word(word))).then_some(number)
}

/// `1.2 Quét bản đồ` → [1, 2]. A single number needs its dot (`1. Giới
/// thiệu`): `1 Bấm …` is a numbered step.
fn numbered_heading(line: &str) -> Option<Vec<u32>> {
    if line.chars().count() > HEADING_CHARS
        || line.ends_with(['.', ',', ';', ':'])
        || line.ends_with(" —")
    {
        return None;
    }
    let (label, title) = line.split_once(' ')?;
    let dotted = label.ends_with('.');
    let parts: Vec<u32> = label
        .trim_end_matches('.')
        .split('.')
        .map(|part| part.parse().ok().filter(|value| (1..=40).contains(value)))
        .collect::<Option<_>>()?;
    if parts.len() > 4 || (parts.len() == 1 && !dotted) {
        return None;
    }
    title
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() && !c.is_lowercase())
        .then_some(parts)
}

/// Whether `next` can follow `previous` in an outline: a first child (`1.2` →
/// `1.2.1`), the next sibling at some level (`1.2` → `1.3`, `2`, `2.1`), with
/// one missed heading tolerated.
fn follows(previous: &[u32], next: &[u32]) -> bool {
    let first = |rest: &[u32]| {
        rest.iter()
            .enumerate()
            .all(|(i, v)| *v == 1 || (i == 0 && *v == 2))
    };
    if next.len() > previous.len() && next.starts_with(previous) {
        return next.len() - previous.len() <= 2 && first(&next[previous.len()..]);
    }
    (1..=previous.len().min(next.len())).any(|level| {
        next[..level - 1] == previous[..level - 1]
            && (next[level - 1] == previous[level - 1] + 1
                || next[level - 1] == previous[level - 1] + 2)
            && next[level..].iter().all(|v| *v == 1)
    })
}

/// A plausible outline start: `1`, `1.1`, `2.1` (a part's first section).
fn starts(number: &[u32]) -> bool {
    number[1..].iter().all(|v| *v <= 2) && number[0] <= 9
}

/// Picks the numbered headings: among candidates, the chain of valid
/// successors with the most weight, where a candidate weighs more the more
/// text follows it before the next candidate. Contents entries and list
/// items, followed by little text and breaking the sequence, lose.
fn outline(lines: &[Line]) -> HashSet<usize> {
    let candidates: Vec<(usize, Vec<u32>)> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| numbered_heading(&line.text).map(|number| (index, number)))
        .collect();
    let weight = |position: usize| {
        let start = candidates[position].0 + 1;
        let end = candidates
            .get(position + 1)
            .map_or(lines.len(), |(index, _)| *index);
        let body: usize = lines[start..end]
            .iter()
            .map(|line| line.text.chars().count())
            .sum();
        0.1 + body.min(1_500) as f64 / 1_500.0
    };
    let mut best: Vec<(f64, Option<usize>)> = Vec::with_capacity(candidates.len());
    for position in 0..candidates.len() {
        let own = weight(position);
        let mut choice = if starts(&candidates[position].1) {
            (own, None)
        } else {
            (f64::MIN, None)
        };
        for before in 0..position {
            if best[before].0 > f64::MIN
                && follows(&candidates[before].1, &candidates[position].1)
                && best[before].0 + own > choice.0
            {
                choice = (best[before].0 + own, Some(before));
            }
        }
        best.push(choice);
    }
    let mut end = best
        .iter()
        .enumerate()
        .filter(|(_, (score, _))| *score > f64::MIN)
        .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))
        .map(|(position, _)| position);
    let mut chosen = HashSet::new();
    while let Some(position) = end {
        chosen.insert(candidates[position].0);
        end = best[position].1;
    }
    chosen
}

/// Section chunks with heading paths, or `None` when the text has fewer than
/// two headings.
fn sections(lines: &[Line]) -> Option<Vec<(Option<i32>, String)>> {
    let numbered = outline(lines);
    let mut parts = HashMap::new();
    let mut last_part = 0;
    for (index, line) in lines.iter().enumerate() {
        if let Some(number) = part_heading(&line.text) {
            if number > last_part {
                last_part = number;
                parts.insert(index, ());
            }
        }
    }
    if numbered.len() + parts.len() < 2 {
        return None;
    }
    // Heading path: (depth, text); parts are depth 0.
    let mut path: Vec<(usize, String)> = Vec::new();
    let mut chunks = Vec::new();
    let mut body = String::new();
    let mut page = None;
    let flush = |path: &[(usize, String)],
                 body: &mut String,
                 page: &mut Option<i32>,
                 chunks: &mut Vec<(Option<i32>, String)>| {
        if body.is_empty() {
            return;
        }
        let heading: Vec<&str> = path.iter().map(|(_, text)| text.as_str()).collect();
        let text = if heading.is_empty() {
            std::mem::take(body)
        } else {
            format!("{}\n{}", heading.join("\n"), std::mem::take(body))
        };
        chunks.push((page.take(), text));
    };
    for (index, line) in lines.iter().enumerate() {
        let depth = if parts.contains_key(&index) {
            Some(0)
        } else if numbered.contains(&index) {
            numbered_heading(&line.text).map(|number| number.len())
        } else {
            None
        };
        if let Some(depth) = depth {
            flush(&path, &mut body, &mut page, &mut chunks);
            path.retain(|(level, _)| *level < depth);
            path.push((depth, line.text.clone()));
            continue;
        }
        let room =
            CHUNK_CHARS.saturating_sub(path.iter().map(|(_, text)| text.chars().count() + 1).sum());
        for piece in crate::documents::pieces(&line.text, room.max(200)) {
            let length = piece.chars().count();
            if !body.is_empty() && body.chars().count() + length + 1 > room {
                flush(&path, &mut body, &mut page, &mut chunks);
            }
            if body.is_empty() {
                page = Some(line.page);
            } else {
                body.push('\n');
            }
            body.push_str(&piece);
        }
    }
    flush(&path, &mut body, &mut page, &mut chunks);
    Some(chunks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(pages: &[&str]) -> String {
        pages.join("\u{c}") + "\u{c}"
    }

    #[test]
    fn sections_carry_heading_paths_across_pages() {
        let text = pages(&[
            "Hướng dẫn sử dụng\nMục lục\n1. Giới thiệu\n2. Vận hành\nCách đọc tài liệu: chữ đậm là nút.\nTrang 1/4",
            "Hướng dẫn sử dụng\n1. Giới thiệu\nHệ thống chạy 24/7 trên trình duyệt.\n1.1 Đăng nhập\nNhập tài khoản do IT cấp.\n1 Bấm Đăng nhập\n2. Kéo xuống cuối trang\nTrang 2/4",
            "Hướng dẫn sử dụng\nMật khẩu tối thiểu 6 ký tự.\n1.2 Đổi mật khẩu\nVào menu tài khoản.\nTrang 3/4",
            "Hướng dẫn sử dụng\n2. Vận hành\nBật máy trước 7 giờ.\nTrang 4/4",
        ]);
        let chunks = chunk(&text).expect("sections");
        let all = chunks
            .iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
            .join("\n---\n");
        assert!(!all.contains("Trang "), "{all}");
        assert!(!all.contains("Hướng dẫn sử dụng"), "{all}");
        // The contents page lost its entries but kept the reading note.
        assert!(all.contains("Cách đọc tài liệu"), "{all}");
        let login = chunks
            .iter()
            .find(|(_, text)| text.contains("Nhập tài khoản"))
            .expect("login chunk");
        assert!(
            login.1.starts_with("1. Giới thiệu\n1.1 Đăng nhập\n"),
            "{}",
            login.1
        );
        // The section continues on page 3 but keeps its start page, and the
        // list item "2. Kéo xuống" is not a heading.
        assert_eq!(login.0, Some(2));
        assert!(login.1.contains("2. Kéo xuống cuối trang"));
        assert!(login.1.contains("Mật khẩu tối thiểu"));
        let password = chunks
            .iter()
            .find(|(_, text)| text.contains("Vào menu"))
            .unwrap();
        assert!(password.1.starts_with("1. Giới thiệu\n1.2 Đổi mật khẩu\n"));
        let run = chunks
            .iter()
            .find(|(_, text)| text.contains("Bật máy"))
            .unwrap();
        assert_eq!(
            run,
            &(Some(4), "2. Vận hành\nBật máy trước 7 giờ.".to_owned())
        );
    }

    #[test]
    fn bilingual_documents_drop_korean() {
        let text = pages(&[
            "Phần 1 · Robot 로봇\n1.1 Kết nối robot AMR 로봇 연결\nBấm Connect để đăng nhập.\n연결 버튼을 누릅니다.\nHệ thống · 시스템 AMR Fleet",
            "1.2 Quét bản đồ\nDùng phím W A S D.\nW A S D 키로 이동합니다.",
        ]);
        let chunks = chunk(&text).expect("sections");
        let all = chunks
            .iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!all.chars().any(hangul), "{all}");
        assert!(
            all.contains("Phần 1 · Robot\n1.1 Kết nối robot AMR\nBấm Connect"),
            "{all}"
        );
        assert!(all.contains("Hệ thống · AMR Fleet"), "{all}");
    }

    #[test]
    fn korean_only_documents_are_kept() {
        let text = pages(&["1. 소개\n로봇을 연결합니다.\n1.1 연결\n버튼을 누릅니다."]);
        let all = match chunk(&text) {
            Ok(chunks) => chunks
                .into_iter()
                .map(|(_, text)| text)
                .collect::<Vec<_>>()
                .join("\n"),
            Err(text) => text,
        };
        assert!(all.contains("로봇을 연결합니다."), "{all}");
    }

    #[test]
    fn text_without_headings_falls_back_to_pages() {
        let text = pages(&[
            "Biên bản họp\nNội dung trao đổi",
            "\u{fffd}\u{fffd} Kết luận\n12",
        ]);
        assert_eq!(
            chunk(&text).unwrap_err(),
            "Biên bản họp\nNội dung trao đổi\u{c}Kết luận"
        );
    }

    #[test]
    fn outline_rules() {
        assert!(follows(&[1, 2], &[1, 3]));
        assert!(follows(&[1, 2], &[1, 2, 1]));
        assert!(follows(&[1, 10], &[2, 1]));
        assert!(follows(&[1], &[1, 1]));
        assert!(follows(&[1, 4], &[1, 6]));
        assert!(!follows(&[1, 4], &[1, 1]));
        assert!(!follows(&[2], &[1, 5]));
        assert_eq!(numbered_heading("1.2 Quét bản đồ SLAM"), Some(vec![1, 2]));
        assert_eq!(numbered_heading("3. Cấu hình thiết bị"), Some(vec![3]));
        assert_eq!(numbered_heading("1 Bấm Connect"), None);
        assert_eq!(numbered_heading("1.0 — 19/11/2026"), None);
        assert_eq!(numbered_heading("2. Nhập tài khoản rồi bấm Lưu."), None);
        assert_eq!(part_heading("Phần 2 · AMR Fleet Web"), Some(2));
        assert_eq!(part_heading("Phần 2 Phần 3 Phần 4"), None);
        assert_eq!(part_heading("Phần 1 1.1 1.2 1.3"), None);
        assert_eq!(part_heading("Chương IV: Bảo trì"), Some(4));
    }
}
