use std::io::{Cursor, Write};
use std::path::PathBuf;

use opensearch_docs::files::{extract_file, FileKind, SUPPORTED_EXTENSIONS};
use opensearch_docs::DocsError;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str, bytes: &[u8]) -> Self {
        let dir =
            std::env::temp_dir().join(format!("osdocs-{}-{}", std::process::id(), name.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn zip_of(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn read(name: &str, bytes: &[u8]) -> Result<opensearch_docs::files::ExtractedFile, DocsError> {
    extract_file(&Scratch::new(name, bytes).0)
}

fn core(title: &str) -> String {
    format!(
        r#"<cp:coreProperties xmlns:cp="c" xmlns:dc="d"><dc:title>{title}</dc:title></cp:coreProperties>"#
    )
}

#[test]
fn plain_text_formats() {
    let md = read("notes.md", b"intro\n# The Heading\nbody").unwrap();
    assert_eq!(
        (md.title.as_str(), md.kind),
        ("The Heading", FileKind::Markdown)
    );
    assert!(md.text.contains("body"));
    let csv = read("data.CSV", b"a,b\n1,2").unwrap();
    assert_eq!(
        (csv.title.as_str(), csv.kind, csv.text.as_str()),
        ("data", FileKind::Csv, "a,b\n1,2")
    );
    let code = read("main.rs", b"fn main() {}").unwrap();
    assert_eq!(code.kind, FileKind::Code);
    let utf16: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain("hi there".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    assert_eq!(read("wide.txt", &utf16).unwrap().text, "hi there");
}

#[test]
fn html_drops_script_and_style() {
    let html = b"<title>Page &amp; Co</title><style>p{}</style><body><p>Shown</p><script>hidden()</script><noscript>no</noscript><div>Also</div>";
    let file = read("page.html", html).unwrap();
    assert_eq!(file.title, "Page & Co");
    assert_eq!(file.text, "Shown\nAlso");
    assert_eq!(file.kind, FileKind::Html);
}

#[test]
fn docx_paragraphs_tabs_and_entities() {
    let doc = r#"<w:document xmlns:w="w"><w:body><w:p><w:r><w:t>Fish &amp; </w:t></w:r><w:r><w:t>chips &#233;</w:t></w:r></w:p>
<w:p><w:r><w:t>one</w:t><w:tab/><w:t>two</w:t><w:br/><w:t>three</w:t></w:r><w:r><w:instrText>HYPERLINK</w:instrText></w:r></w:p></w:body></w:document>"#;
    let file = read(
        "a.docx",
        &zip_of(&[
            ("word/document.xml", doc),
            ("docProps/core.xml", &core("Menu")),
        ]),
    )
    .unwrap();
    assert_eq!(file.title, "Menu");
    assert_eq!(file.text, "Fish & chips é\none\ttwo\nthree");
}

#[test]
fn pptx_slides_in_numeric_order() {
    let slide = |t: &str| {
        format!(r#"<p:sld xmlns:a="a" xmlns:p="p"><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:sld>"#)
    };
    let (two, ten) = (slide("second"), slide("tenth"));
    let bytes = zip_of(&[
        ("ppt/slides/slide10.xml", &ten),
        ("ppt/slides/slide2.xml", &two),
    ]);
    let file = read("deck.pptx", &bytes).unwrap();
    assert_eq!(file.text, "second\ntenth");
    assert_eq!(file.title, "deck");
}

#[test]
fn xlsx_shared_and_inline_strings() {
    let shared = r#"<sst><si><t>Name</t></si><si><r><t>Qu</t></r><r><t>ay</t></r><rPh><t>ignored</t></rPh></si></sst>"#;
    let sheet = r#"<worksheet><sheetData><row><c t="s"><v>0</v></c><c t="inlineStr"><is><t>Depth</t></is></c></row>
<row><c t="s"><v>1</v></c><c><v>4.5</v></c><c t="s"><v>99</v></c><c><f>SUM(A1)</f><v>7</v></c></row></sheetData></worksheet>"#;
    let file = read(
        "s.xlsx",
        &zip_of(&[
            ("xl/sharedStrings.xml", shared),
            ("xl/worksheets/sheet1.xml", sheet),
        ]),
    )
    .unwrap();
    assert_eq!(file.text, "Name\tDepth\nQuay\t4.5\t7");
}

#[test]
fn odt_headings_spaces_and_title() {
    let content = r#"<office:document-content xmlns:office="o" xmlns:text="t"><office:automatic-styles>skip</office:automatic-styles>
<office:body><office:text><text:h>Head</text:h><text:p>a<text:s text:c="3"/>b<text:span> c</text:span><text:line-break/>d</text:p></office:text></office:body></office:document-content>"#;
    let meta = r#"<office:document-meta xmlns:office="o" xmlns:dc="d"><dc:title>Report</dc:title></office:document-meta>"#;
    let file = read(
        "r.odt",
        &zip_of(&[("content.xml", content), ("meta.xml", meta)]),
    )
    .unwrap();
    assert_eq!(file.title, "Report");
    assert_eq!(file.text, "Head\na   b c\nd");
}

#[test]
fn epub_follows_spine_order() {
    let container =
        r#"<container><rootfiles><rootfile full-path="OPS/book.opf"/></rootfiles></container>"#;
    let opf = r#"<package xmlns:dc="d"><metadata><dc:title>Tides</dc:title></metadata><manifest>
<item id="b" href="text/two%20b.xhtml" media-type="application/xhtml+xml"/>
<item id="a" href="text/one.xhtml" media-type="application/xhtml+xml"/></manifest>
<spine><itemref idref="a"/><itemref idref="b"/><itemref idref="missing"/></spine></package>"#;
    let bytes = zip_of(&[
        ("META-INF/container.xml", container),
        ("OPS/book.opf", opf),
        (
            "OPS/text/two b.xhtml",
            "<html><body><p>Chapter two</p></body></html>",
        ),
        (
            "OPS/text/one.xhtml",
            "<html><body><p>Chapter one</p><script>x</script></body></html>",
        ),
    ]);
    let file = read("b.epub", &bytes).unwrap();
    assert_eq!(file.title, "Tides");
    assert_eq!(file.text, "Chapter one\nChapter two");
}

fn pdf_with(text: &str, title: &str) -> Vec<u8> {
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Object, Stream};
    let mut doc = lopdf::Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(
        dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier" },
    );
    let resources = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font } });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Tj", vec![Object::string_literal(text)]),
            Operation::new("ET", vec![]),
        ],
    };
    let stream = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page = doc
        .add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => stream });
    let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1, "Resources" => resources };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    let info = doc.add_object(dictionary! { "Title" => Object::string_literal(title) });
    doc.trailer.set("Root", catalog);
    doc.trailer.set("Info", info);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn pdf_text_and_title() {
    let file = read("p.pdf", &pdf_with("Hello harbour", "Survey")).unwrap();
    assert_eq!((file.title.as_str(), file.kind), ("Survey", FileKind::Pdf));
    assert_eq!(file.text, "Hello harbour");
}

/// Re-saves a one-page PDF after `change` has edited it.
fn pdf_edited(change: impl FnOnce(&mut lopdf::Document)) -> Vec<u8> {
    let mut doc = lopdf::Document::load_mem(&pdf_with("Hello", "T")).unwrap();
    change(&mut doc);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn pdf_with_an_absurd_page_count_is_survived() {
    use lopdf::{dictionary, Object};
    let bytes = pdf_edited(|doc| {
        let root = doc
            .catalog()
            .unwrap()
            .get(b"Pages")
            .unwrap()
            .as_reference()
            .unwrap();
        let liar = doc
            .add_object(dictionary! { "Type" => "Pages", "Kids" => vec![], "Count" => i64::MAX });
        let root = doc.get_object_mut(root).unwrap().as_dict_mut().unwrap();
        let mut kids = root.get(b"Kids").unwrap().as_array().unwrap().clone();
        kids.extend([
            Object::Reference(liar),
            Object::Reference(liar),
            Object::Reference(liar),
        ]);
        root.set("Kids", kids);
    });
    assert_eq!(read("count.pdf", &bytes).unwrap().text, "Hello");
}

#[test]
fn pdf_with_a_four_billion_code_cmap_finishes_quickly() {
    use lopdf::{dictionary, Stream};
    let bytes = pdf_edited(|doc| {
        let cmap = b"/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
/CIDSystemInfo <</Registry (Adobe) /Ordering (UCS) /Supplement 0>> def\n\
/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
1 begincodespacerange\n<00000000> <FFFFFFFF>\nendcodespacerange\n\
1 beginbfrange\n<00000000> <FFFFFFFF> [<0041> <0042>]\nendbfrange\n\
endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";
        let cmap = doc.add_object(Stream::new(dictionary! {}, cmap.to_vec()));
        for object in doc.objects.values_mut() {
            if let Ok(font) = object.as_dict_mut() {
                if font.has_type(b"Font") {
                    font.set("ToUnicode", cmap);
                }
            }
        }
    });
    let started = std::time::Instant::now();
    let _ = read("cmap.pdf", &bytes);
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

#[test]
fn office_xml_with_a_huge_attribute_list_finishes_quickly() {
    let attributes: String = (0..200_000).map(|i| format!(" a{i}=\"1\"")).collect();
    let doc = format!("<office:body><text:p>x<text:s{attributes}/>y</text:p></office:body>");
    let started = std::time::Instant::now();
    assert_eq!(
        read("wide.odt", &zip_of(&[("content.xml", &doc)]))
            .unwrap()
            .text,
        "x y"
    );
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
}

fn jpeg_with_exif() -> Vec<u8> {
    use exif::{experimental::Writer, Field, In, Tag, Value};
    let description = Field {
        tag: Tag::ImageDescription,
        ifd_num: In::PRIMARY,
        value: Value::Ascii(vec![b"Low tide".to_vec()]),
    };
    let taken = Field {
        tag: Tag::DateTime,
        ifd_num: In::PRIMARY,
        value: Value::Ascii(vec![b"2026:05:04 10:00:00".to_vec()]),
    };
    let mut writer = Writer::new();
    writer.push_field(&description);
    writer.push_field(&taken);
    let mut tiff = Cursor::new(Vec::new());
    writer.write(&mut tiff, false).unwrap();
    let tiff = tiff.into_inner();
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
    jpeg.extend(((tiff.len() + 8) as u16).to_be_bytes());
    jpeg.extend(b"Exif\0\0");
    jpeg.extend(tiff);
    jpeg.extend([
        0xFF, 0xC0, 0x00, 0x0B, 8, 0x00, 0x30, 0x00, 0x40, 1, 1, 0x11, 0, 0xFF, 0xD9,
    ]);
    jpeg
}

#[test]
fn image_metadata_text() {
    let file = read("harbour_low-tide.jpg", &jpeg_with_exif()).unwrap();
    assert_eq!(file.kind, FileKind::Image);
    for part in [
        "harbour low tide",
        "64x48",
        "Low tide",
        "2026-05-04 10:00:00",
    ] {
        assert!(file.text.contains(part), "{part} not in {}", file.text);
    }
    assert!(read("fake.png", b"not an image").is_err());
}

#[test]
fn unsupported_binary_and_missing() {
    assert!(matches!(
        read("x.exe", b"MZ"),
        Err(DocsError::UnsupportedType(_))
    ));
    assert!(matches!(
        read("blob.txt", b"a\0b"),
        Err(DocsError::Malformed(_))
    ));
    assert!(matches!(
        extract_file("/nonexistent/x.txt"),
        Err(DocsError::Io(_))
    ));
    for ext in [
        "pdf", "docx", "pptx", "xlsx", "odt", "epub", "md", "txt", "csv", "html", "png", "jpg",
        "webp", "rs",
    ] {
        assert!(SUPPORTED_EXTENSIONS.contains(&ext), "{ext}");
    }
}

#[test]
fn every_supported_extension_tolerates_garbage() {
    for ext in SUPPORTED_EXTENSIONS {
        for garbage in [
            &b""[..],
            b"PK\x03\x04junk",
            b"%PDF-1.7\njunk",
            b"\x89PNG\r\n\x1a\n",
            b"\xff\xd8\xff\xe1\x00",
            b"RIFF\x00\x00\x00\x00WEBPVP8X",
        ] {
            let result = read(&format!("garbage.{ext}"), garbage);
            assert!(
                !matches!(result, Err(DocsError::UnsupportedType(_))),
                "{ext}"
            );
        }
    }
}

#[test]
fn decompression_bombs_are_cut_off() {
    let huge = format!(
        "<w:document><w:p><w:t>{}</w:t></w:p></w:document>",
        "A".repeat(40 << 20)
    );
    let bytes = zip_of(&[("word/document.xml", &huge)]);
    assert!(bytes.len() < 1 << 20);
    assert!(matches!(
        read("bomb.docx", &bytes),
        Err(DocsError::TooLarge(_))
    ));
}

#[test]
fn amplified_output_is_capped() {
    let shared = format!("<sst><si><t>{}</t></si></sst>", "B".repeat(100_000));
    let sheet = format!(
        "<worksheet><sheetData>{}</sheetData></worksheet>",
        r#"<row><c t="s"><v>0</v></c></row>"#.repeat(10_000)
    );
    let file = read(
        "amp.xlsx",
        &zip_of(&[
            ("xl/sharedStrings.xml", &shared),
            ("xl/worksheets/sheet1.xml", &sheet),
        ]),
    )
    .unwrap();
    assert!(file.text.len() <= 4 << 20, "{}", file.text.len());
}

/// Byte-level mutations of valid documents must produce a result or an error, never a panic or hang.
#[test]
fn mutated_documents_never_panic() {
    let docx = zip_of(&[(
        "word/document.xml",
        "<w:document><w:p><w:t>hi &amp; bye</w:t></w:p></w:document>",
    )]);
    let seeds: [(&str, Vec<u8>); 3] = [
        ("m.pdf", pdf_with("Hello", "T")),
        ("m.docx", docx),
        ("m.jpg", jpeg_with_exif()),
    ];
    for (name, seed) in seeds {
        let mut state = 0x9E37_79B9_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as usize
        };
        let scratch = Scratch::new(name, &seed);
        for round in 0..1500 {
            let mut mutated = seed.clone();
            for _ in 0..=next() % 6 {
                let at = next() % mutated.len();
                match next() % 4 {
                    0 => mutated[at] = next() as u8,
                    1 => mutated.truncate(at.max(1)),
                    2 => mutated.insert(at, b"0123456789<>[]()/ "[next() % 18]),
                    _ => mutated[at] = b'9',
                }
            }
            std::fs::write(&scratch.0, &mutated).unwrap();
            let started = std::time::Instant::now();
            let _ = extract_file(&scratch.0);
            assert!(
                started.elapsed().as_secs() < 10,
                "{name} round {round} was slow"
            );
        }
    }
}
