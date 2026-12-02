//! Pure-Rust PDF merger via `lopdf` with strict 180 MiB / 420,000-word guards
//! and graceful per-file fallback when an individual PDF is malformed or encrypted.

use std::collections::HashSet;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use lopdf::{dictionary, Document, Object, ObjectId};

use crate::error::{LockerError, LockerResult};
use crate::vault::fs_ops::atomic_write_bytes;

/// Safe byte cap per merged PDF (180 MiB, leaving headroom below Gemini Notebook's 200 MiB cap).
pub const MERGED_PDF_MAX_BYTES: u64 = 180 * 1024 * 1024;

/// Safe word cap per merged PDF (420,000 words, leaving headroom below the 500,000-word cap).
pub const MERGED_PDF_MAX_WORDS: u64 = 420_000;

/// Single input PDF queued for Tier-2 merging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfMergeInput {
    pub item_key: String,
    pub title: String,
    pub path: PathBuf,
    pub estimated_bytes: u64,
    pub estimated_words: u64,
}

/// Output of merging a group of PDFs into one combined PDF.
#[derive(Debug, Clone)]
pub struct PdfMergeResult {
    pub merged_bytes: Vec<u8>,
    pub total_pages: usize,
    pub included_item_keys: Vec<String>,
    /// Input keys that failed `lopdf` loading/merging and should be left standalone instead.
    pub fallback_standalone_keys: Vec<String>,
}

/// Splits a sequence of PDF inputs into deterministic chunks that each stay within
/// `MERGED_PDF_MAX_BYTES` (180 MiB) and `MERGED_PDF_MAX_WORDS` (420,000 words).
pub fn partition_pdf_merge_chunks<T>(
    items: Vec<T>,
    size_fn: impl Fn(&T) -> u64,
    words_fn: impl Fn(&T) -> u64,
    max_per_chunk: Option<usize>,
) -> Vec<Vec<T>> {
    let mut chunks: Vec<Vec<T>> = Vec::new();
    let mut current: Vec<T> = Vec::new();
    let mut cur_bytes: u64 = 0;
    let mut cur_words: u64 = 0;

    for item in items {
        let item_bytes = size_fn(&item);
        let item_words = words_fn(&item);
        let would_exceed_count = max_per_chunk.is_some_and(|cap| current.len() >= cap);
        let would_exceed_size = !current.is_empty()
            && (cur_bytes.saturating_add(item_bytes) > MERGED_PDF_MAX_BYTES
                || cur_words.saturating_add(item_words) > MERGED_PDF_MAX_WORDS
                || would_exceed_count);

        if would_exceed_size {
            chunks.push(std::mem::take(&mut current));
            cur_bytes = 0;
            cur_words = 0;
        }

        cur_bytes = cur_bytes.saturating_add(item_bytes);
        cur_words = cur_words.saturating_add(item_words);
        current.push(item);
    }

    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Merges multiple PDF files on disk into one validated PDF document.
/// Any individual malformed/encrypted PDF is returned in `fallback_standalone_keys`
/// rather than failing the whole merge batch.
pub fn merge_pdf_files(inputs: &[PdfMergeInput]) -> LockerResult<PdfMergeResult> {
    let mut loaded_buffers: Vec<(String, Vec<u8>)> = Vec::with_capacity(inputs.len());
    let mut fallback_keys: Vec<String> = Vec::new();

    for input in inputs {
        match fs::read(&input.path) {
            Ok(bytes) if !bytes.is_empty() => loaded_buffers.push((input.item_key.clone(), bytes)),
            _ => fallback_keys.push(input.item_key.clone()),
        }
    }

    let borrowed: Vec<(&str, &[u8])> = loaded_buffers
        .iter()
        .map(|(k, b)| (k.as_str(), b.as_slice()))
        .collect();

    let mut result = merge_pdf_bytes_list(&borrowed)?;
    // Prepend any files that failed disk read to fallback_standalone_keys
    if !fallback_keys.is_empty() {
        fallback_keys.extend(result.fallback_standalone_keys);
        result.fallback_standalone_keys = fallback_keys;
    }
    Ok(result)
}

/// Merges PDFs on disk and writes the verified merged PDF atomically to `dest_path`.
pub fn merge_pdfs_to_file(
    inputs: &[PdfMergeInput],
    dest_path: &Path,
) -> LockerResult<PdfMergeResult> {
    let result = merge_pdf_files(inputs)?;
    if !result.merged_bytes.is_empty() {
        atomic_write_bytes(dest_path, &result.merged_bytes)?;
    }
    Ok(result)
}

/// Pure in-memory PDF merger using `lopdf`.
///
/// Renumbers every input PDF's object IDs, flattens inherited page attributes (`Resources`,
/// `MediaBox`, `CropBox`, `Rotate`) onto each `Page` dictionary before re-parenting, builds a
/// single clean `/Pages` tree and `/Catalog`, saves, and verifies the resulting PDF reloads
/// cleanly via `lopdf::Document::load_mem`.
pub fn merge_pdf_bytes_list(inputs: &[(&str, &[u8])]) -> LockerResult<PdfMergeResult> {
    let mut merged = Document::with_version("1.5");
    let mut next_id: u32 = 1;
    let mut page_ids: Vec<ObjectId> = Vec::new();
    let mut included_item_keys: Vec<String> = Vec::new();
    let mut fallback_standalone_keys: Vec<String> = Vec::new();

    for (key, bytes) in inputs {
        let parsed = catch_unwind(AssertUnwindSafe(|| load_and_prepare_doc(bytes, next_id)));
        let Some((doc, doc_page_ids, new_next_id)) = parsed.ok().flatten() else {
            fallback_standalone_keys.push((*key).to_string());
            continue;
        };

        if doc_page_ids.is_empty() {
            fallback_standalone_keys.push((*key).to_string());
            continue;
        }

        let skip_ids = collect_catalog_and_pages_ids(&doc);
        for (obj_id, obj) in doc.objects {
            if skip_ids.contains(&obj_id) {
                continue;
            }
            merged.objects.insert(obj_id, obj);
        }

        page_ids.extend(doc_page_ids);
        included_item_keys.push((*key).to_string());
        next_id = new_next_id;
    }

    if page_ids.is_empty() {
        return Ok(PdfMergeResult {
            merged_bytes: Vec::new(),
            total_pages: 0,
            included_item_keys,
            fallback_standalone_keys,
        });
    }

    let pages_id: ObjectId = (next_id, 0);
    next_id += 1;
    let catalog_id: ObjectId = (next_id, 0);
    next_id += 1;

    // Re-parent every page dictionary to the new unified /Pages root.
    for &pid in &page_ids {
        if let Some(Object::Dictionary(ref mut page_dict)) = merged.objects.get_mut(&pid) {
            page_dict.set("Parent", pages_id);
        }
    }

    let kids: Vec<Object> = page_ids.iter().copied().map(Object::Reference).collect();
    let total_pages = page_ids.len();

    merged.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => total_pages as i64,
        }),
    );

    merged.objects.insert(
        catalog_id,
        Object::Dictionary(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        }),
    );

    merged.trailer.set("Root", catalog_id);
    merged.max_id = next_id;
    merged.compress();

    let mut out_bytes = Vec::new();
    merged.save_to(&mut out_bytes).map_err(|e| {
        LockerError::internal("Failed to serialize merged PDF").with_details(e.to_string())
    })?;

    // Post-merge verification: confirm the serialized bytes reload cleanly and preserve page count.
    let verified_pages = catch_unwind(AssertUnwindSafe(|| {
        Document::load_mem(&out_bytes).map(|d| d.get_pages().len())
    }));
    match verified_pages {
        Ok(Ok(count)) if count == total_pages => {}
        Ok(Ok(count)) => {
            return Err(LockerError::internal(format!(
                "Merged PDF verification failed: expected {total_pages} pages, reloaded {count}"
            )));
        }
        Ok(Err(err)) => {
            return Err(
                LockerError::internal("Merged PDF failed reload verification")
                    .with_details(err.to_string()),
            );
        }
        Err(_) => {
            return Err(LockerError::internal(
                "Merged PDF reload verification panicked",
            ));
        }
    }

    Ok(PdfMergeResult {
        merged_bytes: out_bytes,
        total_pages,
        included_item_keys,
        fallback_standalone_keys,
    })
}

fn load_and_prepare_doc(bytes: &[u8], start_id: u32) -> Option<(Document, Vec<ObjectId>, u32)> {
    let mut doc = Document::load_mem(bytes).ok()?;
    if doc.is_encrypted() && doc.decrypt("").is_err() {
        return None;
    }

    // Renumber all objects starting at `start_id` so zero IDs collide across inputs.
    doc.renumber_objects_with(start_id);
    let next_id = doc.max_id.saturating_add(1).max(start_id.saturating_add(1));

    let ordered_pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if ordered_pages.is_empty() {
        return None;
    }

    // Materialize inherited attributes onto each Page dictionary before stripping original /Pages.
    const INHERITABLE_KEYS: &[&[u8]] = &[b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
    for &page_id in &ordered_pages {
        let inherited = resolve_inherited_page_attrs(&doc, page_id, INHERITABLE_KEYS);
        if let Some(Object::Dictionary(ref mut dict)) = doc.objects.get_mut(&page_id) {
            for (key, value) in inherited {
                if !dict.has(key) {
                    dict.set(key, value);
                }
            }
        }
    }

    Some((doc, ordered_pages, next_id))
}

fn resolve_inherited_page_attrs(
    doc: &Document,
    page_id: ObjectId,
    keys: &[&'static [u8]],
) -> Vec<(&'static [u8], Object)> {
    let mut found: Vec<(&'static [u8], Object)> = Vec::new();
    let Ok(page_dict) = doc.get_dictionary(page_id) else {
        return found;
    };

    for &key in keys {
        if page_dict.has(key) {
            continue;
        }
        let mut cursor = page_dict.get(b"Parent").and_then(Object::as_reference).ok();
        let mut depth = 0usize;
        while let Some(parent_id) = cursor {
            depth += 1;
            if depth > 32 {
                break;
            }
            let Ok(parent_dict) = doc.get_dictionary(parent_id) else {
                break;
            };
            if let Ok(val) = parent_dict.get(key) {
                found.push((key, val.clone()));
                break;
            }
            cursor = parent_dict
                .get(b"Parent")
                .and_then(Object::as_reference)
                .ok();
        }
    }

    found
}

fn collect_catalog_and_pages_ids(doc: &Document) -> HashSet<ObjectId> {
    let mut skip = HashSet::new();
    for (&obj_id, obj) in &doc.objects {
        if let Ok(dict) = obj.as_dict() {
            if let Ok(type_name) = dict.get(b"Type").and_then(Object::as_name) {
                if type_name == b"Catalog" || type_name == b"Pages" {
                    skip.insert(obj_id);
                }
            }
        }
    }
    skip
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::extractor::create_simple_pdf_bytes;

    #[test]
    fn merges_multiple_pdfs_preserving_all_pages_and_text() {
        let pdf1 = create_simple_pdf_bytes("Lecture 1: Memory Hierarchy and L1 Cache");
        let pdf2 = create_simple_pdf_bytes("Lecture 2: Virtual Memory and Page Tables");
        let pdf3 = create_simple_pdf_bytes("Lecture 3: Multi-core Coherence Protocols");

        let res = merge_pdf_bytes_list(&[("file:1", &pdf1), ("file:2", &pdf2), ("file:3", &pdf3)])
            .expect("merge 3 pdfs");

        assert_eq!(res.total_pages, 3);
        assert_eq!(res.included_item_keys, vec!["file:1", "file:2", "file:3"]);
        assert!(res.fallback_standalone_keys.is_empty());

        let reloaded = Document::load_mem(&res.merged_bytes).expect("reload merged pdf");
        assert_eq!(reloaded.get_pages().len(), 3);

        let extracted =
            pdf_extract::extract_text_from_mem(&res.merged_bytes).expect("extract merged text");
        assert!(extracted.contains("Memory Hierarchy"));
        assert!(extracted.contains("Virtual Memory"));
        assert!(extracted.contains("Coherence Protocols"));
    }

    #[test]
    fn malformed_pdf_falls_back_standalone_without_failing_batch() {
        let good1 = create_simple_pdf_bytes("Valid Lecture A");
        let bad = b"%PDF-1.7 corrupted garbage bytes";
        let good2 = create_simple_pdf_bytes("Valid Lecture B");

        let res = merge_pdf_bytes_list(&[
            ("file:10", &good1),
            ("file:bad", bad.as_slice()),
            ("file:20", &good2),
        ])
        .expect("merge with fallback");

        assert_eq!(res.total_pages, 2);
        assert_eq!(res.included_item_keys, vec!["file:10", "file:20"]);
        assert_eq!(res.fallback_standalone_keys, vec!["file:bad"]);
    }

    #[test]
    fn partition_pdf_merge_chunks_respects_byte_and_word_caps() {
        let items = vec![
            ("a", 100 * 1024 * 1024, 100_000),
            ("b", 100 * 1024 * 1024, 100_000), // 100 + 100 = 200 MiB > 180 MiB -> new chunk
            ("c", 10 * 1024 * 1024, 350_000),  // 100k + 350k = 450k > 420k -> new chunk
        ];
        let chunks = partition_pdf_merge_chunks(items, |x| x.1, |x| x.2, None);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].len(), 1);
        assert_eq!(chunks[1].len(), 1);
        assert_eq!(chunks[2].len(), 1);
    }
}
