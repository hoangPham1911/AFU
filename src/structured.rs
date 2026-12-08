//! Structure-aware reading of Word and PowerPoint files with docling.rs:
//! headings, lists and tables are recognised, chunks follow sections up to a
//! token budget, and each chunk starts with its heading path, so a passage
//! like "nhấn Reset 3 giây" still says it belongs to "Xử lý lỗi > Mất định vị".
//!
//! Configured by `APP_CHUNK_TOKENIZER` (a HuggingFace `tokenizer.json`, ideally
//! the embedding model's own) and `APP_CHUNK_MAX_TOKENS` (default 512). Without
//! a tokenizer the caller keeps the plain extractor.

use std::{env, sync::OnceLock};

use docling::{DocumentConverter, InputFormat, SourceDocument};
use docling_core::chunker::{contextualize, ChunkTokenizer, HuggingFaceTokenizer, HybridChunker};
use serde_json::Value;

/// Version stored with each document version; bump it to have scans re-chunk
/// documents indexed by an older chunker.
pub(crate) const CHUNKER: &str = "docling-1";

/// Total text a converted document may produce, like the plain extractor.
const MAX_TEXT: usize = 4 * 1024 * 1024;

static CHUNKER_STATE: OnceLock<Option<HybridChunker<HuggingFaceTokenizer>>> = OnceLock::new();

fn chunker() -> Option<&'static HybridChunker<HuggingFaceTokenizer>> {
    CHUNKER_STATE
        .get_or_init(|| {
            let path = env::var("APP_CHUNK_TOKENIZER").ok()?;
            let max_tokens = env::var("APP_CHUNK_MAX_TOKENS")
                .ok()
                .and_then(|value| value.parse().ok())
                .filter(|tokens| (64..=8192).contains(tokens))
                .unwrap_or(512);
            match HuggingFaceTokenizer::from_file(&path, max_tokens) {
                Ok(tokenizer) => Some(HybridChunker::new(tokenizer)),
                Err(error) => {
                    eprintln!("Chunk tokenizer {path} not loaded, using plain chunks: {error}");
                    None
                }
            }
        })
        .as_ref()
}

/// True when structured chunking is configured and handles this format.
pub(crate) fn handles(format: &str) -> bool {
    matches!(format, "docx" | "docm" | "pptx" | "pptm") && chunker().is_some()
}

/// Converts a file and splits it into `(page, text)` chunks. The page is the
/// slide number for presentations and `None` for Word documents. Blocking:
/// call it from `spawn_blocking`.
pub(crate) fn chunk(
    bytes: Vec<u8>,
    name: &str,
    format: &str,
) -> Result<Vec<(Option<i32>, String)>, String> {
    let chunker = chunker().ok_or("structured chunking is not configured")?;
    chunk_with(chunker, bytes, name, format)
}

fn chunk_with<T: ChunkTokenizer>(
    chunker: &HybridChunker<T>,
    bytes: Vec<u8>,
    name: &str,
    format: &str,
) -> Result<Vec<(Option<i32>, String)>, String> {
    let input = match format {
        "docx" | "docm" => InputFormat::Docx,
        "pptx" | "pptm" => InputFormat::Pptx,
        other => return Err(format!("unsupported format {other}")),
    };
    let result = DocumentConverter::new()
        .convert(SourceDocument::from_bytes(name, input, bytes))
        .map_err(|error| error.to_string())?;
    let document = result.document;
    // Page numbers live in the items' provenance in the JSON form.
    let paged = input == InputFormat::Pptx;
    let json: Value = if paged {
        serde_json::from_str(&document.export_to_json()).unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let mut total = 0;
    let mut chunks = Vec::new();
    for chunk in chunker.chunk(&document) {
        let text = contextualize(&chunk).trim().to_owned();
        if text.is_empty() {
            continue;
        }
        total += text.len();
        if total > MAX_TEXT {
            return Err("document text exceeds the limit".into());
        }
        let page = if paged {
            chunk
                .doc_items
                .iter()
                .find_map(|item| page_of(&json, &item.self_ref))
        } else {
            None
        };
        chunks.push((page, text));
    }
    if chunks.is_empty() {
        return Err("no text found".into());
    }
    Ok(chunks)
}

/// Page of an item from its ref (`#/texts/12` → `/texts/12/prov/0/page_no`).
fn page_of(json: &Value, self_ref: &str) -> Option<i32> {
    let pointer = format!("{}/prov/0/page_no", self_ref.strip_prefix('#')?);
    json.pointer(&pointer)?.as_i64()?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Cursor, Write};

    /// Counts words, so tests need no tokenizer file.
    struct Words(usize);

    impl ChunkTokenizer for Words {
        fn count_tokens(&self, text: &str) -> usize {
            text.split_whitespace().count()
        }
        fn max_tokens(&self) -> usize {
            self.0
        }
    }

    fn docx(body: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let parts = [
            ("[Content_Types].xml", r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_owned()),
            ("_rels/.rels", r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned()),
            ("word/document.xml", format!(r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#)),
        ];
        for (name, text) in parts {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn heading(level: u8, text: &str) -> String {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading{level}"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    }

    fn paragraph(text: &str) -> String {
        format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    fn cell(text: &str) -> String {
        format!("<w:tc>{}</w:tc>", paragraph(text))
    }

    #[test]
    fn word_chunks_carry_their_heading_path_and_table_rows() {
        let body = [
            heading(1, "Hướng dẫn AMR"),
            heading(2, "Xử lý lỗi"),
            paragraph("Khi robot mất định vị, nhấn Reset 3 giây."),
            heading(2, "Thông số"),
            format!(
                "<w:tbl><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>",
                cell("Model"),
                cell("Tải định mức"),
                cell("Q3-600D"),
                cell("600 kg"),
            ),
        ]
        .concat();
        let chunks = chunk_with(
            &HybridChunker::new(Words(200)),
            docx(&body),
            "t.docx",
            "docx",
        )
        .unwrap();
        let reset = chunks
            .iter()
            .find(|(_, text)| text.contains("Reset"))
            .expect("reset chunk");
        assert!(
            reset.1.starts_with("Hướng dẫn AMR\nXử lý lỗi\n"),
            "{}",
            reset.1
        );
        assert_eq!(reset.0, None);
        let table = chunks
            .iter()
            .find(|(_, text)| text.contains("Q3-600D"))
            .expect("table chunk");
        assert!(table.1.contains("Thông số"), "{}", table.1);
        assert!(table.1.contains("600 kg"), "{}", table.1);
        assert!(
            !table.1.contains("Reset"),
            "sections stay apart: {}",
            table.1
        );
    }

    #[test]
    fn broken_files_are_reported_not_panicking() {
        let result = chunk_with(
            &HybridChunker::new(Words(200)),
            b"not a zip".to_vec(),
            "x.docx",
            "docx",
        );
        assert!(result.is_err());
    }

    #[test]
    fn page_comes_from_the_item_provenance() {
        let doc = json!({"texts": [{"prov": []}, {"prov": [{"page_no": 3}]}]});
        assert_eq!(page_of(&doc, "#/texts/1"), Some(3));
        assert_eq!(page_of(&doc, "#/texts/0"), None);
        assert_eq!(page_of(&doc, "texts/1"), None);
    }
}
