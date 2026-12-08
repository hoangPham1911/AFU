//! Document retrieval: keyword search in PostgreSQL, plus dense and keyword
//! vectors in Qdrant when semantic search is configured, fused by reciprocal
//! rank (RRF). PostgreSQL stays the source of truth for what is live.

use std::collections::HashMap;

use crate::{
    documents::{self, Match},
    ApiError, App,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// PostgreSQL full-text search only.
    Lexical,
    /// Qdrant dense vectors only.
    Semantic,
    /// PostgreSQL keyword search and both Qdrant lists fused by RRF. Measured
    /// worse than `Vectors` on tests/eval/retrieval.jsonl: the PostgreSQL list
    /// pushes partial keyword matches up.
    Hybrid,
    /// Qdrant dense and keyword vectors fused by RRF (default); PostgreSQL
    /// only when Qdrant is unavailable.
    Vectors,
}

impl Mode {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "lexical" => Some(Self::Lexical),
            "semantic" => Some(Self::Semantic),
            "hybrid" => Some(Self::Hybrid),
            "vectors" => Some(Self::Vectors),
            _ => None,
        }
    }
}

/// RRF constant: ranks deeper in a list still count, but less.
const RRF_K: f64 = 60.0;

/// Finds the chunks for a question. With an error code, only the code lookup
/// in PostgreSQL is used. With `general` (no code, no explicit guide request),
/// keyword hits must cover most search words and dense hits must reach the
/// configured similarity, so small talk does not pick up random excerpts.
pub(crate) async fn retrieve(
    app: &App,
    workspace: &str,
    question: &str,
    code: Option<&str>,
    general: bool,
    mode: Mode,
    limit: usize,
) -> Result<Vec<Match>, ApiError> {
    let semantic = app
        .semantic
        .as_ref()
        .filter(|_| code.is_none() && mode != Mode::Lexical);
    let lexical = async {
        if mode == Mode::Semantic && semantic.is_some() {
            Ok(None)
        } else {
            documents::search(&app.db, workspace, question, code, limit as i64)
                .await
                .map(Some)
        }
    };
    let vectors = async {
        match semantic {
            Some(semantic) => {
                // Qdrant or the embedding service being down must not break
                // the answer: keyword search in PostgreSQL still works.
                match semantic
                    .candidates(&app.db, workspace, question, general, limit * 2)
                    .await
                {
                    Ok(found) => Some(found),
                    Err((_, message)) => {
                        eprintln!("Semantic search unavailable: {message}");
                        None
                    }
                }
            }
            None => None,
        }
    };
    let (lexical, vectors) = tokio::join!(lexical, vectors);
    let terms = documents::query_terms(question);
    let mut lists = Vec::new();
    let lexical = lexical?.filter(|_| mode != Mode::Vectors || vectors.is_none());
    if let Some(mut found) = lexical {
        if general {
            found.retain(|item| documents::covers(item, &terms));
        }
        lists.push(found);
    }
    if let Some(found) = vectors {
        lists.push(found.dense);
        if matches!(mode, Mode::Hybrid | Mode::Vectors) {
            let mut keywords = found.keywords;
            if general {
                keywords.retain(|item| documents::covers(item, &terms));
            }
            lists.push(keywords);
        }
    }
    Ok(fuse(lists, limit))
}

/// Reciprocal rank fusion: each list adds 1 / (k + rank) to a chunk's score.
/// Chunks found by several lists rise to the top.
fn fuse(lists: Vec<Vec<Match>>, limit: usize) -> Vec<Match> {
    if lists.len() == 1 {
        let mut only = lists.into_iter().next().unwrap_or_default();
        only.truncate(limit);
        return only;
    }
    let mut scores: HashMap<(uuid::Uuid, Option<i32>, String), (f64, usize)> = HashMap::new();
    let mut items = Vec::new();
    for list in lists {
        for (rank, item) in list.into_iter().enumerate() {
            let key = (item.version, item.page, item.content.clone());
            let gain = 1.0 / (RRF_K + rank as f64 + 1.0);
            match scores.get_mut(&key) {
                Some((score, _)) => *score += gain,
                None => {
                    scores.insert(key, (gain, items.len()));
                    items.push(item);
                }
            }
        }
    }
    let mut ranked: Vec<(f64, usize)> = scores.into_values().collect();
    // Ties keep the order of first appearance, so the first list wins.
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut slots: Vec<Option<Match>> = items.into_iter().map(Some).collect();
    ranked
        .into_iter()
        .take(limit)
        .filter_map(|(_, index)| slots[index].take())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> Match {
        Match {
            path: name.into(),
            version: uuid::Uuid::nil(),
            page: None,
            content: name.into(),
            index_mode: "content".into(),
        }
    }

    fn names(found: &[Match]) -> Vec<&str> {
        found.iter().map(|m| m.path.as_str()).collect()
    }

    #[test]
    fn chunks_found_by_several_lists_rank_first() {
        let fused = fuse(
            vec![
                vec![item("a"), item("b"), item("c")],
                vec![item("c"), item("d")],
                vec![item("e"), item("c")],
            ],
            3,
        );
        assert_eq!(names(&fused), ["c", "a", "e"]);
    }

    #[test]
    fn a_single_list_keeps_its_order() {
        let fused = fuse(vec![vec![item("b"), item("a"), item("c")]], 2);
        assert_eq!(names(&fused), ["b", "a"]);
    }
}
