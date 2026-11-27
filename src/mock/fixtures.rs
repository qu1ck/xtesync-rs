//! The bytes the mock servers hand out: a real JPEG cover and a hand-built stored-zip
//! EPUB.

use base64::Engine as _;

pub fn cover_bytes(w: u32, h: u32, seed: u32) -> Vec<u8> {
    // JPEG cannot carry the alpha channel, so build an Rgb8 buffer.
    let mut img: image::ImageBuffer<image::Rgb<u8>, Vec<u8>> = image::ImageBuffer::new(w, h);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let r = ((x + seed * 17) % 256) as u8;
        let g = ((y + seed * 29) % 256) as u8;
        let b = ((x * y + seed) % 256) as u8;
        *pixel = image::Rgb([r, g, b]);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Jpeg)
        .expect("encoding the mock cover as JPEG");
    out.into_inner()
}

// ---------------------------------------------------------------------------
// Sample EPUB (stored, uncompressed zip built by hand)
// ---------------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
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

pub fn sample_epub() -> Vec<u8> {
    let files: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", b"<?xml version=\"1.0\"?><container version=\"1.0\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>"),
        ("OEBPS/content.opf", b"<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\"><metadata><dc:title xmlns:dc=\"http://purl.org/dc/elements/1.1/\">Sample</dc:title></metadata><manifest><item id=\"x\" href=\"content.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine><itemref idref=\"x\"/></spine></package>"),
        ("OEBPS/content.xhtml", b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>Sample</title></head><body><h1>Sample book</h1><p>xtesync fixture text.</p></body></html>"),
    ];
    zip_store(&files)
}

/// A FictionBook 2 book that hits every part of the fb2 → epub step: meta (genre,
/// author, title, lang, publisher, year, document-id), two top-level sections, a
/// nested section, an `epigraph`-styled paragraph, `empty-line`, `poem`/`stanza`,
/// `strong`, an inline `<image>`, and a base64 PNG big enough for the image step to
/// resize and convert.
pub fn fb2_book() -> Vec<u8> {
    let cover = base64::engine::general_purpose::STANDARD.encode(cover_png(900, 1500, 7));
    format!(
        r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:xlink="http://www.w3.org/1999/xlink">
<description>
<title-info><genre>science fiction</genre><author><first-name>Isaac</first-name><last-name>Asimov</last-name></author><book-title>Fb2 Fixture</book-title><lang>ru</lang><sequence name="Mock Series" number="02"/></title-info>
<coverpage><image xlink:href="#cover.png"/></coverpage>
<publish-info><publisher>Mock Press</publisher><year>1956</year></publish-info>
<document-info><id>urn:uuid:fb2-fixture</id></document-info>
</description>
<body>
<title><p>Title page</p></title>
<section><title><p>Chapter One</p></title><epigraph><p>First paragraph.</p><text-author>Isaac Asimov</text-author></epigraph><empty-line/><p>Second paragraph with <strong>bold</strong>.</p><image xlink:href="#cover.png"/></section>
<section><title><p>Chapter Two</p></title><poem><v>Line one</v><v>Line two</v><text-author>Isaac Asimov</text-author></poem><stanza><v>Stanza line</v></stanza><section><title><p>Nested</p></title><p>Nested text.</p></section><section><title><p>***</p></title><p>Punctuation chapter.</p></section></section>
</body>
<binary id="cover.png" content-type="image/jpg">{cover}</binary>
</FictionBook>"##
    )
    .into_bytes()
}

/// The fixture the way a Cyrillic export writes it: the XML declaration says
/// `windows-1251` and every byte is windows-1251.
pub fn fb2_book_windows1251() -> Vec<u8> {
    let text = String::from_utf8_lossy(&fb2_book())
        .replace("encoding=\"utf-8\"", "encoding=\"windows-1251\"")
        .replace("Fb2 Fixture", "Покоритель");
    encoding_rs::WINDOWS_1251
        .encode(text.as_str())
        .0
        .into_owned()
}

/// A book that exercises every pipeline step: a RGB cover PNG that needs resize +
/// JPEG conversion, a progressive-style color JPEG, CSS with store cruft
/// (`@font-face`, colors, shadows, animations, letter-spacing), an embedded font,
/// decorative attributes and empty paragraphs in the chapter, store metadata in the
/// OPF, and a TOC whose anchors point at nonexistent ids.
pub fn rich_epub() -> Vec<u8> {
    let files = rich_epub_files();
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    zip_store(&refs)
}

pub fn rich_epub_files() -> Vec<(String, Vec<u8>)> {
    let cover = cover_png(900, 1500, 7);
    let gray = cover_png(240, 320, 3);
    let color = cover_jpeg(500, 400, 11);
    let files: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", b"<?xml version=\"1.0\"?><container version=\"1.0\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>"),
        ("OEBPS/content.opf", b"\
<?xml version=\"1.0\"?>\
<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"2.0\">\
<metadata>\
<dc:title xmlns:dc=\"http://purl.org/dc/elements/1.1/\">The Sample Book</dc:title>\
<dc:creator xmlns:dc=\"http://purl.org/dc/elements/1.1/\">Ann Author</dc:creator>\
<dc:language xmlns:dc=\"http://purl.org/dc/elements/1.1/\">en</dc:language>\
<dc:identifier xmlns:dc=\"http://purl.org/dc/elements/1.1/\">urn:uuid:xtesync-fixture</dc:identifier>\
<dc:date xmlns:dc=\"http://purl.org/dc/elements/1.1/\">2026-01-01</dc:date>\
<meta name=\"cover\" content=\"cover.png\"/>\
<meta name=\"series:group\" content=\"My Series\"/>\
<meta name=\"calibre:rating\" content=\"5\"/>\
<meta name=\"calibre:user_metadata\" content=\"{}\"/>\
<meta name=\"ibooks:version\" content=\"1\"/>\
<meta name=\"amazon:asin\" content=\"B000000000\"/>\
<meta name=\"kindle:position\" content=\"3101\"/>\
<meta name=\"Sigil version\" content=\"3.3.2\"/>\
<meta name=\"dtb:uid\" content=\"urn:uuid:xtesync-fixture\"/>\
</metadata>\
<manifest>\
<item id=\"c1\" href=\"chapter1.xhtml\" media-type=\"application/xhtml+xml\"/>\
<item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\
<item id=\"cover\" href=\"cover.png\" media-type=\"image/png\"/>\
<item id=\"gray\" href=\"gray.png\" media-type=\"image/png\"/>\
<item id=\"color\" href=\"color.jpg\" media-type=\"image/jpeg\"/>\
<item id=\"font\" href=\"font.otf\" media-type=\"application/vnd.ms-opentype\"/>\
<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\
<item id=\"toc\" href=\"toc.xhtml\" media-type=\"application/xhtml+xml\"/>\
</manifest>\
<spine toc=\"ncx\">\
<itemref idref=\"c1\"/>\
<itemref idref=\"toc\"/>\
</spine>\
<guide>\
<reference type=\"toc\" title=\"Contents\" href=\"toc.xhtml\"/>\
</guide>\
</package>",
        ),
        ("OEBPS/chapter1.xhtml", b"\
<?xml version=\"1.0\"?>\
<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"en\">\
<head>\
<title>Chapter 1</title>\
<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\
<style type=\"text/css\">.drop { color: #008000; text-shadow: 0 2px 2px #000; }</style>\
</head>\
<body>\
<div style=\"font-family: 'Noto'; margin: 1em\" class=\"chapter\" align=\"center\">\
<h1 style=\"color: red\">Chapter One</h1>\
<p>&nbsp;&nbsp;&nbsp;&nbsp;First paragraph with leading spaces.</p>\
<p><span style=\"font-size: 0.9em\"><strong>Nested span strong</strong></span></p>\
<p><em>Emphasis</em> <span>Span</span> <strong>Strong</strong></p>\
<p align=\"center\" width=\"600\" height=\"200\" bgcolor=\"#ffeecc\" valign=\"top\" role=\"plain\" tabindex=\"2\" data-custom=\"x\" ifd-uuid=\"7\" onmouseover=\"boom()\">Decorated</p>\
<p class=\"empty\"></p>\
<div class=\"empty\"></div>\
<div class=\"pagebreak\"/>\
<p>Second paragraph, \xe2\x80\x9cquoted\xe2\x80\x9d \xe2\x80\x98single\xe2\x80\x99 \xe2\x80\x93dash\xe2\x80\x94.</p>\
<img src=\"gray.png\" width=\"240\" height=\"320\"/>\
<img src=\"color.jpg\" width=\"500\"/>\
<p id=\"chapter1\">\xc2\xa0<br/>\xc2\xa0</p>\
</div>\
</body>\
</html>",
        ),
        ("OEBPS/style.css", b"\
@charset \"UTF-8\";\
@font-face { font-family: 'Noto'; src: url('font.otf'); font-weight: normal; }\
p { margin: 0; text-indent: 1em; line-height: 1.3em; }\
h1 { font-family: 'Noto', serif; color: #008000; background-color: #f0f0f0; letter-spacing: 2px; word-spacing: 1em; }\
.box { border-radius: 4px; box-shadow: 0 2px 4px #000; text-shadow: 0 2px 2px #000; }\
.anim { transition: all 0.5s ease; animation: fade 2s; opacity: 0.5; }\
.unused-rule { color: crimson; font-weight: bold; }\
p.drop { text-transform: lowercase; }\
@keyframes fade { from { opacity: 0 } to { opacity: 1 } }\
",
        ),
        ("OEBPS/gray.png", &gray),
        ("OEBPS/color.jpg", &color),
        ("OEBPS/cover.png", &cover),
        ("OEBPS/font.otf", b"OTTO\0\0\0\0"),
        ("OEBPS/toc.ncx", b"\
<?xml version=\"1.0\"?>\
<ncx xmlns=\"urn:oisp:spec:ncx:04\" version=\"2005-1\">\
<head>\
<meta name=\"dtb:uid\" content=\"urn:uuid:xtesync-fixture\"/>\
<meta name=\"dtb:depth\" content=\"1\"/>\
<meta name=\"dtb:totalPageCount\" content=\"0\"/>\
<meta name=\"dtb:maxPageNumber\" content=\"0\"/>\
<meta name=\"dtb:document-title\" content=\"The Sample Book\"/>\
<meta name=\"dtb:document-author\" content=\"Ann Author\"/>\
</head>\
<docbook level=\"0\" side=\"left\"/>\
<navMap>\
<content src=\"chapter1.xhtml\"/>\
<navinfo>\
<meta name=\"level-type\" content=\"normal\"/>\
<navPoint class=\"level1\" id=\"nav1\" play-content=\"chapter1.xhtml\">\
<content><text>Chapter One</text></content>\
</navPoint>\
</navinfo>\
</navMap>\
</ncx>",
        ),
        ("OEBPS/toc.xhtml", b"\
<?xml version=\"1.0\"?>\
<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/epub/\">\
<head><title>Contents</title></head>\
<body>\
<nav epub:type=\"toc\" id=\"toc\">\
<ol>\
<li><a href=\"chapter1.xhtml#chapter1\">Chapter One</a></li>\
<li><a href=\"chapter1.xhtml#missing\">Chapter Two</a></li>\
</ol>\
</nav>\
</body>\
</html>",
        ),
    ];
    files
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_vec()))
        .collect()
}

/// An RGB PNG built by the image crate (the fixture needs real image bytes).
fn cover_png(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let mut img: image::ImageBuffer<image::Rgb<u8>, Vec<u8>> = image::ImageBuffer::new(w, h);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let r = ((x + seed * 17) % 256) as u8;
        let g = ((y + seed * 29) % 256) as u8;
        let b = ((x * y + seed) % 256) as u8;
        *pixel = image::Rgb([r, g, b]);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .expect("encoding the mock PNG");
    out.into_inner()
}

fn cover_jpeg(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let mut img: image::ImageBuffer<image::Rgb<u8>, Vec<u8>> = image::ImageBuffer::new(w, h);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let r = ((x + seed * 17) % 256) as u8;
        let g = ((y + seed * 29) % 256) as u8;
        let b = ((x * y + seed) % 256) as u8;
        *pixel = image::Rgb([r, g, b]);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Jpeg)
        .expect("encoding the mock JPEG");
    out.into_inner()
}

pub fn zip_store(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for &(name, data) in files {
        let local_offset = out.len() as u32;
        let crc = crc32(data);
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    let cd_size = central.len() as u32;
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}
