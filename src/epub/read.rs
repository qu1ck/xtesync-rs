//! Reading via a zip reader plus an in-memory overlay of every zip entry, and
//! repacking with the zip writer. Nothing is extracted to disk, so there is no
//! zip-slip surface. The OPF is found through `META-INF/container.xml`; the
//! strict lib-epub parser rejects many real-world EPUB3 books (`meta` elements
//! without `property`), so the container lookup is done on the raw XML.

use anyhow::{Context as _, Result};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

pub const OS_ARTIFACTS: [&str; 4] = [".DS_Store", "Thumbs.db", "desktop.ini", "._.DS_Store"];
pub const OS_ARTIFACT_DIRS: [&str; 3] = ["__MACOSX", ".git", ".svn"];

const FONT_OBFUSCATION_METHODS: [&str; 2] = [
    "http://www.idpf.org/2008/embedding",
    "http://ns.adobe.com/pdf/enc#RC",
];

pub struct Book {
    /// Zip name of the OPF package file, from `container.xml`'s rootfile.
    pub opf_key: String,
    /// Every zip entry, keyed by its zip name, as the overlay the pipeline edits.
    pub entries: BTreeMap<String, Vec<u8>>,
}

impl Book {
    pub fn open(path: &Path) -> Result<Book> {
        let file =
            std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
        let mut archive =
            zip::ZipArchive::new(file).with_context(|| format!("unzipping {}", path.display()))?;
        let mut entries = BTreeMap::new();
        for i in 0..archive.len() {
            let mut f = archive.by_index(i).with_context(|| format!("entry {i}"))?;
            let name = f.name().to_string();
            let mut data = Vec::new();
            f.read_to_end(&mut data).context("reading entry bytes")?;
            entries.insert(name, data);
        }
        let container = entries
            .get("META-INF/container.xml")
            .context("no META-INF/container.xml in EPUB")?;
        let croot = super::dom::parse_xml(container).context("parsing container.xml")?;
        let opf_key = croot
            .find_all_local("rootfile")
            .into_iter()
            .find_map(|r| r.attr("full-path"))
            .context("container.xml has no rootfile full-path")?
            .to_string();
        entries
            .get(&opf_key)
            .with_context(|| format!("rootfile {opf_key} missing from zip"))?;
        Ok(Book { opf_key, entries })
    }

    pub fn opf_key(&self) -> String {
        self.opf_key.clone()
    }
}

/// Repackage the overlay as a valid EPUB: `mimetype` first Stored,
/// `META-INF/container.xml` second, every remaining entry Deflated in sorted order.
pub fn package_epub(entries: &BTreeMap<String, Vec<u8>>, out: &Path) -> Result<()> {
    let file = std::fs::File::create(out).with_context(|| format!("creating {}", out.display()))?;
    let mut writer = zip::ZipWriter::new(file);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mimetype = entries
        .get("mimetype")
        .map(|b| String::from_utf8_lossy(b).trim().to_string())
        .unwrap_or_else(|| "application/epub+zip".to_string());
    writer
        .start_file("mimetype", stored)
        .context("writing mimetype")?;
    writer
        .write_all(mimetype.as_bytes())
        .context("mimetype bytes")?;

    if let Some(container) = entries.get("META-INF/container.xml") {
        writer
            .start_file("META-INF/container.xml", deflated)
            .context("writing container.xml")?;
        writer.write_all(container).context("container bytes")?;
    }

    for (name, bytes) in entries {
        if name == "mimetype" || name == "META-INF/container.xml" {
            continue;
        }
        writer
            .start_file(name.as_str(), deflated)
            .with_context(|| format!("writing {name}"))?;
        writer
            .write_all(bytes)
            .with_context(|| format!("entry bytes for {name}"))?;
    }
    writer.finish().context("finishing zip")?;
    Ok(())
}

/// Remove artifact files and everything under artifact directories; count entries removed.
pub fn remove_os_artifacts(entries: &mut BTreeMap<String, Vec<u8>>) -> usize {
    let mut removed = 0;
    let keys: Vec<String> = entries.keys().cloned().collect();
    for key in keys {
        let name = key.rsplit('/').next().unwrap_or(&key);
        let under_dir = key.split('/').any(|seg| OS_ARTIFACT_DIRS.contains(&seg));
        if OS_ARTIFACTS.contains(&name) || under_dir {
            entries.remove(&key);
            removed += 1;
        }
    }
    removed
}

/// `has_drm` from epubkit, reading `META-INF/encryption.xml` directly: `EncryptedData`
/// elements (root included) carry `EncryptionMethod@Algorithm` and `CipherReference@URI`.
/// Font obfuscation (idpf embedding, adobe pdf) is not DRM; xmlenc/adept methods
/// on a non-font resource are.
pub fn has_drm(entries: &BTreeMap<String, Vec<u8>>) -> bool {
    let Some(bytes) = entries.get("META-INF/encryption.xml") else {
        return false;
    };
    let Ok(root) = super::dom::parse_xml(bytes) else {
        return true; // encryption info present but unparsable: epubkit's fallback
    };
    let mut items: Vec<(String, String)> = Vec::new();
    collect_encrypted(&root, &mut items);
    if items.is_empty() {
        // xmlenc mentioned with no parsable EncryptedData: treat as DRM.
        return String::from_utf8_lossy(bytes).contains("xmlenc");
    }
    for (algo, uri) in items {
        if FONT_OBFUSCATION_METHODS.contains(&algo.as_str()) {
            // Font-obfuscation method applied to a non-font resource is DRM.
            let suffix = Path::new(&uri)
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if !matches!(suffix.as_str(), "ttf" | "otf" | "woff" | "woff2" | "eot") {
                return true;
            }
        } else {
            return true;
        }
    }
    false
}

fn collect_encrypted(node: &super::dom::Node, out: &mut Vec<(String, String)>) {
    if node.local() == "EncryptedData" {
        let algo = node
            .find_local("EncryptionMethod")
            .and_then(|m| m.attr("Algorithm"))
            .unwrap_or("")
            .to_string();
        let uri = node
            .find_local("CipherReference")
            .and_then(|c| c.attr("URI"))
            .unwrap_or("")
            .to_string();
        out.push((algo, uri));
    }
    for c in node.children.iter() {
        if let super::dom::Child::El(el) = c {
            collect_encrypted(el, out);
        }
    }
}
