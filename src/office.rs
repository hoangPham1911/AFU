use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Cursor, Read},
};

use quick_xml::{
    events::{BytesStart, Event},
    Reader,
};
use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

const MAX_XML: u64 = 8 * 1024 * 1024;
const MAX_READ: u64 = 32 * 1024 * 1024;
const MAX_OUTPUT: usize = 2 * 1024 * 1024;
const MAX_WORKBOOK_XML: u64 = 128 * 1024 * 1024;
const MAX_WORKBOOK_TEXT: usize = 64 * 1024 * 1024;
const INVALID: &str = "Tệp Office hỏng, có mật khẩu hoặc vượt giới hạn trích xuất";
const WORKBOOK_LIMIT: &str = "Nội dung Excel vượt giới hạn lập chỉ mục";

pub(crate) fn supports(format: &str) -> bool {
    matches!(
        format,
        "docx" | "docm" | "xlsx" | "xlsm" | "pptx" | "pptm" | "odt" | "ods" | "odp"
    )
}

pub(crate) fn extract(bytes: &[u8], format: &str) -> Result<(String, bool), &'static str> {
    let workbook = matches!(format, "xlsx" | "xlsm");
    let mut package = Package {
        zip: ZipArchive::new(Cursor::new(bytes)).map_err(|_| INVALID)?,
        remaining: if workbook { MAX_WORKBOOK_XML } else { MAX_READ },
    };
    if package.zip.len() > 4096 {
        return Err(INVALID);
    }
    let mut text = LimitedText(
        String::new(),
        if workbook {
            MAX_WORKBOOK_TEXT
        } else {
            MAX_OUTPUT
        },
    );
    let paged = match format {
        "docx" | "docm" => {
            let xml = package.read("word/document.xml")?;
            let document = parse(&xml)?;
            for paragraph in document.descendants().filter(|node| is_element(*node, "p")) {
                append_paragraph(paragraph, &mut text)?;
            }
            false
        }
        "xlsx" | "xlsm" => {
            spreadsheet(&mut package, &mut text)?;
            false
        }
        "pptx" | "pptm" => {
            presentation(&mut package, &mut text)?;
            true
        }
        "odt" | "ods" | "odp" => {
            let xml = package.read("content.xml")?;
            let document = parse(&xml)?;
            for node in document
                .descendants()
                .filter(|node| is_element(*node, "p") || is_element(*node, "h"))
            {
                for part in node.descendants().filter(Node::is_text) {
                    text.push(part.text().unwrap_or_default())?;
                }
                text.push("\n")?;
            }
            false
        }
        _ => return Err(INVALID),
    };
    Ok((text.0, paged))
}

struct Package<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    remaining: u64,
}

impl Package<'_> {
    fn stream(&mut self, name: &str) -> Result<Box<dyn BufRead + '_>, &'static str> {
        let entry = self.zip.by_name(name).map_err(|_| INVALID)?;
        let size = entry.size();
        if size > self.remaining {
            return Err(WORKBOOK_LIMIT);
        }
        self.remaining -= size;
        Ok(Box::new(BufReader::new(entry.take(size + 1))))
    }

    fn read(&mut self, name: &str) -> Result<String, &'static str> {
        let entry = self.zip.by_name(name).map_err(|_| INVALID)?;
        let limit = self.remaining.min(MAX_XML);
        if entry.size() > limit {
            return Err(INVALID);
        }
        let mut text = String::new();
        entry
            .take(limit + 1)
            .read_to_string(&mut text)
            .map_err(|_| INVALID)?;
        if text.len() as u64 > limit {
            return Err(INVALID);
        }
        self.remaining -= text.len() as u64;
        Ok(text)
    }
}

struct LimitedText(String, usize);

impl LimitedText {
    fn push(&mut self, fragment: &str) -> Result<(), &'static str> {
        if self.0.len() + fragment.len() > self.1 {
            return Err(if self.1 == MAX_WORKBOOK_TEXT {
                WORKBOOK_LIMIT
            } else {
                INVALID
            });
        }
        for ch in fragment.chars().filter(|ch| !matches!(*ch, '\0' | '\u{c}')) {
            self.0.push(ch);
        }
        Ok(())
    }
}

fn parse(raw: &str) -> Result<Document<'_>, &'static str> {
    Document::parse_with_options(
        raw,
        ParsingOptions {
            nodes_limit: 400_000,
            ..Default::default()
        },
    )
    .map_err(|_| INVALID)
}

fn is_element(node: Node<'_, '_>, local_name: &str) -> bool {
    node.is_element() && node.tag_name().name() == local_name
}

fn append_paragraph(node: Node<'_, '_>, text: &mut LimitedText) -> Result<(), &'static str> {
    for run in node.descendants().filter(|run| is_element(*run, "t")) {
        text.push(run.text().unwrap_or_default())?;
    }
    text.push("\n")
}

fn relations(
    document: &Document<'_>,
    source: &str,
    permitted_subdir: &str,
) -> HashMap<String, String> {
    document
        .descendants()
        .filter(|node| {
            is_element(*node, "Relationship") && node.attribute("TargetMode") != Some("External")
        })
        .filter_map(|node| {
            let id = node.attribute("Id")?;
            let target = node.attribute("Target")?;
            let path = match target.strip_prefix('/') {
                Some(target) => target.to_owned(),
                None => format!("{source}/{target}"),
            };
            if !path.starts_with(permitted_subdir)
                || !path.ends_with(".xml")
                || path
                    .split('/')
                    .any(|part| part.is_empty() || matches!(part, "." | ".."))
            {
                return None;
            }
            Some((id.to_owned(), path))
        })
        .collect()
}

fn relationship_id<'a>(node: Node<'a, 'a>) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| {
            attribute.name() == "id"
                && attribute
                    .namespace()
                    .is_some_and(|ns| ns.ends_with("/relationships"))
        })
        .map(|attribute| attribute.value())
}

fn spreadsheet(package: &mut Package<'_>, text: &mut LimitedText) -> Result<(), &'static str> {
    let shared = if package
        .zip
        .file_names()
        .flatten()
        .any(|name| name == "xl/sharedStrings.xml")
    {
        shared_strings(package.stream("xl/sharedStrings.xml")?)?
    } else {
        Vec::new()
    };
    let workbook = package.read("xl/workbook.xml")?;
    let links = package.read("xl/_rels/workbook.xml.rels")?;
    let links = relations(&parse(&links)?, "xl", "xl/worksheets/");
    let definition = parse(&workbook)?;
    let sheets: Vec<_> = definition
        .descendants()
        .filter(|node| is_element(*node, "sheet"))
        .filter_map(|node| Some((node.attribute("name")?, links.get(relationship_id(node)?)?)))
        .collect();
    if sheets.is_empty() || sheets.len() > 100 {
        return Err(INVALID);
    }
    for (title, path) in sheets {
        worksheet(package.stream(path)?, title, &shared, text)?;
    }
    Ok(())
}

fn shared_strings(input: impl BufRead) -> Result<Vec<String>, &'static str> {
    let mut reader = Reader::from_reader(input);
    let mut buffer = Vec::new();
    let mut strings = Vec::new();
    let mut current = String::new();
    let mut capture = false;
    let mut total = 0;
    let mut closed = false;
    loop {
        let event = reader.read_event_into(&mut buffer).map_err(|_| INVALID)?;
        match event {
            Event::Start(ref tag) if tag.local_name().as_ref() == b"t" => capture = true,
            Event::End(ref tag) if tag.local_name().as_ref() == b"t" => capture = false,
            Event::End(ref tag) if tag.local_name().as_ref() == b"si" => {
                total += current.len();
                if total > MAX_WORKBOOK_TEXT || strings.len() >= 1_000_000 {
                    return Err(WORKBOOK_LIMIT);
                }
                strings.push(std::mem::take(&mut current));
            }
            Event::Empty(ref tag) if tag.local_name().as_ref() == b"si" => {
                if strings.len() >= 1_000_000 {
                    return Err(WORKBOOK_LIMIT);
                }
                strings.push(String::new());
            }
            Event::DocType(_) => return Err(INVALID),
            Event::End(ref tag) if tag.local_name().as_ref() == b"sst" => closed = true,
            Event::Eof => break,
            _ if capture => append_event(&event, &mut current)?,
            _ => {}
        }
        buffer.clear();
    }
    if closed {
        Ok(strings)
    } else {
        Err(INVALID)
    }
}

struct Cell {
    address: String,
    kind: String,
    value: String,
}

fn worksheet(
    input: impl BufRead,
    title: &str,
    shared: &[String],
    text: &mut LimitedText,
) -> Result<(), &'static str> {
    let mut reader = Reader::from_reader(input);
    let mut buffer = Vec::new();
    let mut cell = None::<Cell>;
    let mut capture = false;
    let mut closed = false;
    loop {
        let event = reader.read_event_into(&mut buffer).map_err(|_| INVALID)?;
        match event {
            Event::Start(tag) => match tag.local_name().as_ref() {
                b"row" => {
                    let row = attribute(&tag, b"r")?;
                    text.push(&format!(
                        "Sheet {title} · Row {}: ",
                        if row.is_empty() { "—" } else { &row }
                    ))?;
                }
                b"c" => {
                    cell = Some(Cell {
                        address: attribute(&tag, b"r")?,
                        kind: attribute(&tag, b"t")?,
                        value: String::new(),
                    })
                }
                b"v" | b"t" if cell.is_some() => capture = true,
                _ => {}
            },
            Event::End(tag) => match tag.local_name().as_ref() {
                b"v" | b"t" => capture = false,
                b"c" => {
                    if let Some(cell) = cell.take().filter(|cell| !cell.value.is_empty()) {
                        let value = match cell.kind.as_str() {
                            "s" => shared
                                .get(cell.value.parse::<usize>().map_err(|_| INVALID)?)
                                .ok_or(INVALID)?
                                .as_str(),
                            "b" if cell.value == "1" => "TRUE",
                            "b" => "FALSE",
                            _ => &cell.value,
                        };
                        if !cell.address.is_empty() {
                            text.push(&cell.address)?;
                            text.push("=")?;
                        }
                        text.push(value)?;
                        text.push(" | ")?;
                    }
                }
                b"row" => text.push("\n")?,
                b"worksheet" => closed = true,
                _ => {}
            },
            Event::DocType(_) => return Err(INVALID),
            Event::Eof => break,
            _ if capture => {
                if let Some(cell) = &mut cell {
                    append_event(&event, &mut cell.value)?;
                }
            }
            _ => {}
        }
        buffer.clear();
    }
    if closed {
        Ok(())
    } else {
        Err(INVALID)
    }
}

fn attribute(tag: &BytesStart<'_>, key: &[u8]) -> Result<String, &'static str> {
    for attribute in tag.attributes() {
        let attribute = attribute.map_err(|_| INVALID)?;
        if attribute.key.as_ref() == key {
            return attribute
                .unescape_value()
                .map(|value| value.into_owned())
                .map_err(|_| INVALID);
        }
    }
    Ok(String::new())
}

fn append_event(event: &Event<'_>, target: &mut String) -> Result<(), &'static str> {
    match event {
        Event::Text(text) => target.push_str(&text.decode().map_err(|_| INVALID)?),
        Event::CData(text) => target.push_str(&text.decode().map_err(|_| INVALID)?),
        Event::GeneralRef(reference) => {
            let encoded = format!("&{};", reference.decode().map_err(|_| INVALID)?);
            target.push_str(&quick_xml::escape::unescape(&encoded).map_err(|_| INVALID)?);
        }
        _ => {}
    }
    if target.len() > MAX_OUTPUT {
        return Err(WORKBOOK_LIMIT);
    }
    Ok(())
}

fn presentation(package: &mut Package<'_>, text: &mut LimitedText) -> Result<(), &'static str> {
    let raw = package.read("ppt/presentation.xml")?;
    let links = package.read("ppt/_rels/presentation.xml.rels")?;
    let links = relations(&parse(&links)?, "ppt", "ppt/slides/");
    let definition = parse(&raw)?;
    let slides: Vec<_> = definition
        .descendants()
        .filter(|node| is_element(*node, "sldId"))
        .filter_map(|node| links.get(relationship_id(node)?))
        .collect();
    if slides.is_empty() || slides.len() > 200 {
        return Err(INVALID);
    }
    for (index, path) in slides.into_iter().enumerate() {
        if index > 0 {
            text.0.push('\u{c}');
        }
        let xml = package.read(path)?;
        let slide = parse(&xml)?;
        for paragraph in slide.descendants().filter(|node| is_element(*node, "p")) {
            append_paragraph(paragraph, text)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn archive(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in parts {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn word_runs_and_xml_entities_are_extracted() {
        let zip = archive(&[("word/document.xml", "<w:document xmlns:w='word'><w:p><w:r><w:t>Đọc &amp; đối chiếu</w:t></w:r></w:p></w:document>")]);
        assert_eq!(
            extract(&zip, "docx"),
            Ok(("Đọc & đối chiếu\n".into(), false))
        );
    }

    #[test]
    fn excel_retains_sheet_cell_and_shared_string() {
        let zip = archive(&[
            ("xl/workbook.xml", "<w xmlns:r='http://schemas.openxmlformats.org/officeDocument/2006/relationships'><sheet name='Kho &amp; thiết bị' r:id='rId1'/></w>"),
            ("xl/_rels/workbook.xml.rels", "<rels><Relationship Id='rId1' Target='worksheets/sheet1.xml'/></rels>"),
            ("xl/sharedStrings.xml", "<sst><si><t>ELT-0005</t></si></sst>"),
            ("xl/worksheets/sheet1.xml", "<worksheet><row r='2'><c r='A2' t='s'><v>0</v></c><c r='B2'><v>42</v></c></row></worksheet>"),
        ]);
        let (text, paged) = extract(&zip, "xlsx").unwrap();
        assert!(!paged);
        assert!(text.contains("Sheet Kho & thiết bị · Row 2: A2=ELT-0005 | B2=42"));
    }

    #[test]
    fn excel_reads_through_the_end_of_a_large_worksheet() {
        use std::fmt::Write as _;
        let mut xml = String::from("<worksheet>");
        for row in 1..=120_000 {
            write!(xml, "<row r='{row}'><c r='A{row}' t='inlineStr'><is><t>inventory item with description &amp; status</t></is></c></row>").unwrap();
        }
        xml.push_str("</worksheet>");
        assert!(xml.len() as u64 > MAX_XML);
        let zip = archive(&[
            ("xl/workbook.xml", "<w xmlns:r='http://schemas.openxmlformats.org/officeDocument/2006/relationships'><sheet name='Stock' r:id='rId1'/></w>"),
            ("xl/_rels/workbook.xml.rels", "<rels><Relationship Id='rId1' Target='worksheets/sheet1.xml'/></rels>"),
            ("xl/worksheets/sheet1.xml", &xml),
        ]);
        let (text, _) = extract(&zip, "xlsx").unwrap();
        assert!(text.contains("Row 120000: A120000=inventory item with description & status"));
    }
}
