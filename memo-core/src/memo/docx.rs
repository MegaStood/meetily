//! The Word format: a minimal `.docx` with the title, the date and length,
//! and one paragraph per row.

use super::zip::ZipWriter;
use super::{entry_label, header_lines, Clock, Memo, MemoOptions};

const CONTENT_TYPES: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
    r#"<Default Extension="xml" ContentType="application/xml"/>"#,
    r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
    r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#,
    r#"</Types>"#
);

const ROOT_RELS: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>"#,
    r#"</Relationships>"#
);

const DOCUMENT_RELS: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
    r#"</Relationships>"#
);

/// Document-wide defaults: 11 pt text and some air between paragraphs. No
/// East Asian font is named, so Word picks the one that suits the reader's
/// system for Chinese text.
const STYLES: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults>"#,
    r#"<w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:rPrDefault>"#,
    r#"<w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="276" w:lineRule="auto"/></w:pPr></w:pPrDefault>"#,
    r#"</w:docDefaults></w:styles>"#
);

const DOCUMENT_OPEN: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#
);

/// A4 page with 2.54 cm margins. Sizes are in twentieths of a point.
const DOCUMENT_CLOSE: &str = concat!(
    r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/>"#,
    r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/>"#,
    r#"</w:sectPr></w:body></w:document>"#
);

/// Run formatting. Font sizes are in half-points.
const TITLE_STYLE: &str = r#"<w:b/><w:sz w:val="36"/><w:szCs w:val="36"/>"#;
const HEADER_STYLE: &str = r#"<w:color w:val="666666"/>"#;
const LABEL_STYLE: &str = r#"<w:b/><w:color w:val="666666"/>"#;

/// Paragraph formatting for the date and length lines, which sit together.
const TIGHT: &str = r#"<w:spacing w:after="0"/>"#;
/// The last line above the transcript gets extra room below it.
const ROOMY: &str = r#"<w:spacing w:after="320"/>"#;

/// Writes the memo as a Word document and returns the bytes of the file.
pub fn to_docx(memo: &Memo, options: &MemoOptions) -> Vec<u8> {
    let mut zip = ZipWriter::new();
    zip.add("[Content_Types].xml", CONTENT_TYPES.as_bytes());
    zip.add("_rels/.rels", ROOT_RELS.as_bytes());
    zip.add("word/document.xml", document_xml(memo, options).as_bytes());
    zip.add("word/_rels/document.xml.rels", DOCUMENT_RELS.as_bytes());
    zip.add("word/styles.xml", STYLES.as_bytes());
    zip.finish()
}

fn document_xml(memo: &Memo, options: &MemoOptions) -> String {
    let clock = Clock::for_memo(memo);
    let mut xml = String::from(DOCUMENT_OPEN);

    let title = memo.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let header = header_lines(memo);
    let title_spacing = if header.is_empty() { ROOMY } else { "" };
    xml.push_str(&paragraph(&[run(&title, TITLE_STYLE)], title_spacing));
    for (index, line) in header.iter().enumerate() {
        let spacing = if index + 1 == header.len() {
            ROOMY
        } else {
            TIGHT
        };
        xml.push_str(&paragraph(&[run(line, HEADER_STYLE)], spacing));
    }

    for entry in memo.spoken() {
        let mut runs = Vec::new();
        if let Some(label) = entry_label(entry, clock, options) {
            runs.push(run(&format!("{label} "), LABEL_STYLE));
        }
        runs.push(run(&entry.line(), ""));
        xml.push_str(&paragraph(&runs, ""));
    }

    xml.push_str(DOCUMENT_CLOSE);
    xml
}

/// A paragraph. `formatting` is its paragraph properties, empty for the
/// document defaults.
fn paragraph(runs: &[String], formatting: &str) -> String {
    let properties = if formatting.is_empty() {
        String::new()
    } else {
        format!("<w:pPr>{formatting}</w:pPr>")
    };
    format!("<w:p>{properties}{}</w:p>", runs.concat())
}

fn run(text: &str, style: &str) -> String {
    let properties = if style.is_empty() {
        String::new()
    } else {
        format!("<w:rPr>{style}</w:rPr>")
    };
    format!(
        r#"<w:r>{properties}<w:t xml:space="preserve">{}</w:t></w:r>"#,
        escape_xml(text)
    )
}

/// Escapes markup characters and drops the few characters XML cannot carry.
fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if is_xml_char(c) => out.push(c),
            _ => {}
        }
    }
    out
}

/// The characters XML 1.0 allows in a document.
fn is_xml_char(c: char) -> bool {
    matches!(c,
        '\t' | '\n' | '\r'
        | '\u{20}'..='\u{D7FF}'
        | '\u{E000}'..='\u{FFFD}'
        | '\u{10000}'..='\u{10FFFF}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memo::zip::read_stored;
    use crate::memo::{sample_memo, MemoEntry};

    /// The text of every paragraph, with markup removed and entities decoded.
    fn paragraphs(document: &str) -> Vec<String> {
        document
            .split("<w:p>")
            .skip(1)
            .map(|p| {
                p.split("<w:t xml:space=\"preserve\">")
                    .skip(1)
                    .map(|t| t.split("</w:t>").next().unwrap())
                    .collect::<String>()
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&quot;", "\"")
                    .replace("&amp;", "&")
            })
            .collect()
    }

    fn document_of(docx: &[u8]) -> String {
        let files = read_stored(docx);
        let (_, data) = files
            .iter()
            .find(|(name, _)| name == "word/document.xml")
            .unwrap();
        String::from_utf8(data.clone()).unwrap()
    }

    #[test]
    fn the_package_has_the_parts_word_needs() {
        let files = read_stored(&to_docx(&sample_memo(), &MemoOptions::default()));
        let names: Vec<_> = files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "[Content_Types].xml",
                "_rels/.rels",
                "word/document.xml",
                "word/_rels/document.xml.rels",
                "word/styles.xml"
            ]
        );
        let part = |index: usize| String::from_utf8(files[index].1.clone()).unwrap();
        assert!(part(1).contains(r#"Target="word/document.xml""#));
        assert!(part(3).contains(r#"Target="styles.xml""#));
        // Both Word parts are declared in the content types.
        assert!(part(0).contains(r#"PartName="/word/document.xml""#));
        assert!(part(0).contains(r#"PartName="/word/styles.xml""#));
    }

    #[test]
    fn the_document_holds_the_title_the_header_and_one_paragraph_per_row() {
        let document = document_of(&to_docx(&sample_memo(), &MemoOptions::default()));
        assert_eq!(
            paragraphs(&document),
            [
                "Weekly sync",
                "Date: 2026-12-10",
                "Length: 01:35",
                "[00:05] Good morning everyone.",
                "[01:03] 这个 feature 我们下个 sprint 再做，因为 backend 还没 ready。",
                "[01:21] Alice: 我哋聽日再傾 budget 嘅問題。 OK?",
            ]
        );
        assert!(document.starts_with("<?xml"));
        assert!(document.ends_with("</w:body></w:document>"));
    }

    #[test]
    fn times_can_be_left_out() {
        let document = document_of(&to_docx(&sample_memo(), &MemoOptions { timestamps: false }));
        let paragraphs = paragraphs(&document);
        assert_eq!(paragraphs[3], "Good morning everyone.");
        assert_eq!(paragraphs[5], "Alice: 我哋聽日再傾 budget 嘅問題。 OK?");
    }

    #[test]
    fn markup_characters_in_the_transcript_are_escaped_not_lost() {
        let memo = Memo {
            title: "R&D <weekly>".to_string(),
            date: None,
            entries: vec![MemoEntry::new(0, 1_000, r#"if a < b && b > c, say "ok""#)],
        };
        let document = document_of(&to_docx(&memo, &MemoOptions::default()));

        assert!(document.contains("R&amp;D &lt;weekly&gt;"));
        assert!(!document.contains("<weekly>"));
        assert_eq!(
            paragraphs(&document),
            [
                "R&D <weekly>",
                "Length: 00:01",
                r#"[00:00] if a < b && b > c, say "ok""#
            ]
        );
    }

    #[test]
    fn characters_xml_cannot_carry_are_dropped() {
        assert_eq!(escape_xml("a\u{0}b\u{8}c\u{FFFE}d\te"), "abcd\te");
        assert_eq!(escape_xml("emoji \u{1F600} stays"), "emoji \u{1F600} stays");
    }

    #[test]
    fn tags_are_balanced() {
        let document = document_of(&to_docx(&sample_memo(), &MemoOptions::default()));
        for tag in [
            "w:p",
            "w:pPr",
            "w:r",
            "w:rPr",
            "w:t",
            "w:body",
            "w:document",
            "w:sectPr",
        ] {
            let opened = document.matches(&format!("<{tag}>")).count()
                + document.matches(&format!("<{tag} ")).count();
            let closed = document.matches(&format!("</{tag}>")).count();
            assert_eq!(opened, closed, "{tag}");
        }
    }
}
