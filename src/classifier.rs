use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

#[derive(Deserialize)]
pub struct Sample {
    pub group_id: String,
    pub question: String,
    pub route: String,
}

#[derive(Clone, Serialize, Deserialize, Default)]
struct Class {
    examples: u64,
    tokens: u64,
    words: BTreeMap<String, u64>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Model {
    schema: u32,
    vocabulary: BTreeSet<String>,
    classes: BTreeMap<String, Class>,
}

pub fn normalize(input: &str) -> String {
    input
        .nfd()
        .filter(|ch| !is_combining_mark(*ch))
        .flat_map(char::to_lowercase)
        .map(|ch| if ch == 'đ' { 'd' } else { ch })
        .collect()
}

fn words(input: &str) -> BTreeSet<String> {
    normalize(input)
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| word.len() >= 2)
        .take(100)
        .map(str::to_owned)
        .collect()
}

/// Baseline used before a trained router: the keyword rules of the backend.
/// An error code means a catalog lookup, guide words mean a document search,
/// both mean a mixed answer and neither means the question needs clarifying.
pub fn rule_route(question: &str) -> &'static str {
    let normalized = normalize(question);
    let code = question
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-'))
        .any(|word| {
            word.split_once('-').is_some_and(|(prefix, number)| {
                (2..=8).contains(&prefix.len())
                    && prefix.bytes().all(|c| c.is_ascii_alphabetic())
                    && (3..=8).contains(&number.len())
                    && number.bytes().all(|c| c.is_ascii_digit())
            })
        });
    let guide = [
        "huong dan",
        "tai lieu",
        "quy trinh",
        "cach sua",
        "tim tep",
        "tim file",
    ]
    .iter()
    .any(|word| normalized.contains(word));
    match (code, guide) {
        (true, true) => "mixed",
        (true, false) => "catalog",
        (false, true) => "documents",
        (false, false) => "clarify",
    }
}

impl Model {
    pub fn train(samples: &[Sample]) -> Result<Self, &'static str> {
        let mut model = Self {
            schema: 1,
            vocabulary: BTreeSet::new(),
            classes: BTreeMap::new(),
        };
        for sample in samples {
            if !matches!(
                sample.route.as_str(),
                "catalog" | "documents" | "mixed" | "clarify"
            ) {
                return Err("Dataset contains an unknown route label");
            }
            let class = model.classes.entry(sample.route.clone()).or_default();
            class.examples += 1;
            for word in words(&sample.question) {
                class.tokens += 1;
                *class.words.entry(word.clone()).or_default() += 1;
                model.vocabulary.insert(word);
            }
        }
        if model.classes.len() < 2 || model.vocabulary.is_empty() {
            return Err("Training requires approved examples for at least two routes");
        }
        Ok(model)
    }

    pub fn predict(&self, text: &str) -> Option<(&str, f64)> {
        if self.schema != 1 || self.vocabulary.is_empty() {
            return None;
        }
        let words: Vec<_> = words(text)
            .into_iter()
            .filter(|word| self.vocabulary.contains(word))
            .collect();
        if words.is_empty() {
            return None;
        }
        let scores: Vec<_> = self
            .classes
            .iter()
            .map(|(label, class)| {
                let den = (class.tokens as f64 + self.vocabulary.len() as f64).ln();
                let score = (class.examples as f64).ln()
                    + words
                        .iter()
                        .map(|word| (1.0 + *class.words.get(word).unwrap_or(&0) as f64).ln() - den)
                        .sum::<f64>();
                (label.as_str(), score)
            })
            .collect();
        let (best, maximum) = *scores.iter().max_by(|(_, a), (_, b)| a.total_cmp(b))?;
        let total: f64 = scores
            .iter()
            .map(|(_, score)| (score - maximum).exp())
            .sum();
        Some((best, 1.0 / total))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_baseline_matches_backend_keywords() {
        assert_eq!(rule_route("ELT-0005 là gì?"), "catalog");
        assert_eq!(rule_route("Hướng dẫn sửa ELT-0005"), "mixed");
        assert_eq!(rule_route("Tìm tài liệu bảo trì"), "documents");
        assert_eq!(rule_route("Xin chào"), "clarify");
    }

    #[test]
    fn learns_two_routes_and_abstains_on_unknown_words() {
        let model = Model::train(&[
            Sample {
                group_id: "A".into(),
                question: "Hướng dẫn, quy trình thay bộ lọc".into(),
                route: "documents".into(),
            },
            Sample {
                group_id: "B".into(),
                question: "Tra mã lỗi AZ-123".into(),
                route: "catalog".into(),
            },
        ])
        .unwrap();
        assert_eq!(model.predict("quy trinh huong dan").unwrap().0, "documents");
        assert_eq!(model.predict("mã lỗi").unwrap().0, "catalog");
        assert!(model.predict("unseen").is_none());
    }
}
