//! Zip container handling for `.gdtf` and `.mvr` files.

use crate::GdtfError;
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

/// Read all files of a zip archive into memory (path → bytes).
/// Directory entries are skipped; paths use `/` separators.
pub fn read_zip(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, GdtfError> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| GdtfError::Zip(e.to_string()))?;
    let mut files = BTreeMap::new();
    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| GdtfError::Zip(e.to_string()))?;
        if file.is_dir() {
            continue;
        }
        let name = file
            .name()
            .map_err(|e| GdtfError::Zip(e.to_string()))?
            .replace('\\', "/");
        let mut data = Vec::with_capacity(file.size() as usize);
        file.read_to_end(&mut data)
            .map_err(|e| GdtfError::Zip(format!("{name}: {e}")))?;
        files.insert(name, data);
    }
    Ok(files)
}

/// Find a file case-insensitively (some tools write `Description.xml`).
pub(crate) fn take_ci(files: &mut BTreeMap<String, Vec<u8>>, name: &str) -> Option<Vec<u8>> {
    let key = files
        .keys()
        .find(|k| k.eq_ignore_ascii_case(name))
        .cloned()?;
    files.remove(&key)
}

/// Write a reproducible zip archive (fixed timestamps, deflate, entries in
/// the given order). Used to build `.gdtf` / `.mvr` files.
pub fn write_zip(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, GdtfError> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    for (name, data) in entries {
        w.start_file(*name, opts)
            .map_err(|e| GdtfError::Zip(e.to_string()))?;
        w.write_all(data)
            .map_err(|e| GdtfError::Zip(e.to_string()))?;
    }
    let cursor = w.finish().map_err(|e| GdtfError::Zip(e.to_string()))?;
    Ok(cursor.into_inner())
}

/// Build a `.gdtf` archive from a `description.xml` and resource files
/// (e.g. `("wheels/gobo1.png", bytes)`).
pub fn write_gdtf(
    description_xml: &str,
    resources: &[(&str, &[u8])],
) -> Result<Vec<u8>, GdtfError> {
    let mut entries: Vec<(&str, &[u8])> = vec![("description.xml", description_xml.as_bytes())];
    entries.extend_from_slice(resources);
    write_zip(&entries)
}
