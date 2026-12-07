//! Checks an AI answer written from document excerpts before it is shown as
//! final: cited sources must exist and figures must come from the excerpts.

use std::collections::HashSet;

/// Returns the reason the answer needs an expert check, if any.
pub(crate) fn check(answer: &str, context: &str, sources: usize) -> Option<&'static str> {
    if cited(answer).any(|index| index == 0 || index > sources) {
        return Some("AI dẫn nguồn không có trong danh sách căn cứ");
    }
    let known: HashSet<String> = numbers(context).collect();
    if numbers(answer).any(|number| !known.contains(&number)) {
        return Some("AI đưa ra số liệu không có trong căn cứ, cần đối chiếu");
    }
    None
}

/// Source markers such as `[2]`.
fn cited(text: &str) -> impl Iterator<Item = usize> + '_ {
    text.split('[').skip(1).filter_map(|part| {
        let (inside, _) = part.split_once(']')?;
        (!inside.is_empty() && inside.len() <= 3 && inside.bytes().all(|b| b.is_ascii_digit()))
            .then(|| inside.parse().ok())
            .flatten()
    })
}

/// Figures with at least two digits, with thousands separators removed so
/// `40.843.000` and `40,843,000` compare equal. Citation markers are skipped.
fn numbers(text: &str) -> impl Iterator<Item = String> + '_ {
    let mut current = String::new();
    let mut found = Vec::new();
    let mut previous = ' ';
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_ascii_digit() {
            if current.is_empty() && previous == '[' {
                // citation marker: skip to the closing bracket
                while chars.peek().is_some_and(|next| next.is_ascii_digit()) {
                    chars.next();
                }
                previous = ch;
                continue;
            }
            current.push(ch);
        } else if matches!(ch, '.' | ',')
            && !current.is_empty()
            && chars.peek().is_some_and(|next| next.is_ascii_digit())
        {
            // separator inside a number
        } else if !current.is_empty() {
            found.push(std::mem::take(&mut current));
        }
        previous = ch;
    }
    if !current.is_empty() {
        found.push(current);
    }
    found.into_iter().filter(|number| number.len() >= 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTEXT: &str =
        "[1] HoaDon.pdf\nMa chung tu: PX-2026-000005 Thanh Tien (VND) 40,843,000 SL 47";

    #[test]
    fn accepts_figures_from_the_excerpts() {
        assert_eq!(
            check(
                "Hóa đơn PX-2026-000005 có thành tiền 40.843.000 đồng, 47 sản phẩm [1].",
                CONTEXT,
                1
            ),
            None
        );
    }

    #[test]
    fn flags_invented_figures_and_sources() {
        assert!(check("Thành tiền 41.000.000 đồng [1].", CONTEXT, 1).is_some());
        assert!(check("Theo tài liệu [3], thành tiền 40,843,000.", CONTEXT, 1).is_some());
    }
}
