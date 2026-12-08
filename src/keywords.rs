//! Sparse keyword vectors for hybrid search, stored next to the dense vector in
//! Qdrant. Dense vectors understand meaning ("robot không chạy" ~ "robot
//! dừng") but miss exact codes such as `Q3-600D` or `IRC350N-8K`; keyword
//! vectors match those exactly.
//!
//! - Text is lowercased without accents, so "Định vị" equals "dinh vi".
//! - Codes joined by `-./@` are kept whole and also split into their parts.
//! - Pairs of neighbouring words are added, since most Vietnamese words have
//!   two syllables.
//! - Each token is hashed to an index. Document weights use BM25-style term
//!   frequency saturation; Qdrant multiplies by IDF (`modifier: idf`), so rare
//!   tokens such as machine codes weigh more than common ones.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::documents::normalize;

const K1: f32 = 1.2;
const STOPWORDS: &[&str] = &[
    "va", "la", "cua", "co", "cho", "cac", "trong", "duoc", "mot", "nhung", "khi", "thi", "de",
    "voi", "tai", "nay", "do", "nao", "gi", "bao", "nhieu", "the", "nhu", "sao", "ra", "lam", "bi",
    "da", "dang", "se", "khong", "hay", "hoac", "tu", "den", "ve", "theo",
];

fn joiner(ch: char) -> bool {
    matches!(ch, '-' | '.' | '/' | '@')
}

/// Words, whole codes with their parts, and neighbouring word pairs.
pub(crate) fn tokens(text: &str) -> Vec<String> {
    let normalized = normalize(text);
    let chars: Vec<char> = normalized.chars().collect();
    let mut words = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if !chars[index].is_ascii_alphanumeric() {
            index += 1;
            continue;
        }
        // A run of alphanumerics, joined by single separators followed by
        // another alphanumeric: `q3-600d`, `1.000`, `a/b`.
        let start = index;
        let mut end = index;
        while end < chars.len() {
            if chars[end].is_ascii_alphanumeric()
                || (joiner(chars[end])
                    && chars.get(end + 1).is_some_and(char::is_ascii_alphanumeric))
            {
                end += 1;
            } else {
                break;
            }
        }
        let token: String = chars[start..end].iter().collect();
        let parts: Vec<&str> = token
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .collect();
        if parts.len() > 1 {
            words.push(token.clone());
        }
        words.extend(parts.into_iter().map(str::to_owned));
        index = end;
    }
    words.retain(|word| !STOPWORDS.contains(&word.as_str()));
    let singles: Vec<&String> = words
        .iter()
        .filter(|word| !word.chars().any(joiner))
        .collect();
    let pairs: Vec<String> = singles
        .windows(2)
        .map(|pair| format!("{} {}", pair[0], pair[1]))
        .collect();
    words.extend(pairs);
    words
}

/// CRC-32 (IEEE), stable across runs and platforms.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn vector(tokens: Vec<String>, saturate: bool) -> Value {
    let mut counts: BTreeMap<String, f32> = BTreeMap::new();
    for token in tokens {
        *counts.entry(token).or_default() += 1.0;
    }
    let mut weights: BTreeMap<u32, f32> = BTreeMap::new();
    for (token, tf) in counts {
        let weight = if saturate {
            tf * (K1 + 1.0) / (tf + K1)
        } else {
            1.0
        };
        let slot = weights.entry(crc32(token.as_bytes())).or_default();
        *slot = slot.max(weight);
    }
    json!({
        "indices": weights.keys().collect::<Vec<_>>(),
        "values": weights.values().collect::<Vec<_>>(),
    })
}

/// Sparse vector of a document chunk.
pub(crate) fn document(text: &str) -> Value {
    vector(tokens(text), true)
}

/// Sparse vector of a question: each distinct token weighs 1, Qdrant adds IDF.
pub(crate) fn query(text: &str) -> Value {
    let mut tokens = tokens(text);
    tokens.sort();
    tokens.dedup();
    vector(tokens, false)
}

/// True when the question has at least one token worth a keyword search.
pub(crate) fn searchable(text: &str) -> bool {
    !tokens(text).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_codes_whole_and_split_and_adds_pairs() {
        let words = tokens("Tải định mức Q3-600D là bao nhiêu?");
        for expected in ["q3-600d", "q3", "600d", "dinh", "muc", "dinh muc"] {
            assert!(
                words.iter().any(|w| w == expected),
                "{expected} in {words:?}"
            );
        }
        assert!(!words.iter().any(|w| w == "la" || w == "bao" || w == "tai"));
        assert!(!words.iter().any(|w| w.contains("q3-600d ")));
    }

    #[test]
    fn crc32_matches_the_reference_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn query_weights_are_one_and_document_weights_saturate() {
        let q = query("robot robot");
        assert_eq!(q["values"], json!([1.0, 1.0]));
        let d = document("robot robot");
        let max = d["values"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_f64)
            .fold(0.0, f64::max);
        // tf 2 saturates to 2 * 2.2 / 3.2
        assert!((max - 1.375).abs() < 1e-6);
    }
}
