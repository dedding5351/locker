//! Atomic flat Local Notebook Pack writer with strict path-traversal protection
//! and SQLite delta tracking (`gemini_notebooks`, `gemini_notebook_items`, `gemini_notebook_exports`).

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use chrono::Utc;
use uuid::Uuid;

use crate::db::{Database, GeminiExportRunRecord, GeminiNotebookItemRecord, GeminiNotebookRecord};
use crate::error::{LockerError, LockerResult};
use crate::models::NotebookDeliveryMode;
use crate::notebook::{
    LocalPackWriteResult, PreparedNotebookBatch, PreparedSourceContent, StoredNotebookRecipe,
};
use crate::vault::fs_ops::{
    atomic_write_bytes, atomic_write_str, resolve_vault_path, validate_directory_target_path,
};
use crate::vault::layout::{resolve_collision, sanitize_segment};

/// Writes a materialized `PreparedNotebookBatch` atomically as a flat, drag-and-drop-ready
/// Notebook Pack folder (`<= cap` study files + `README-UPLOAD.txt`, zero subdirectories)
/// and persists SQLite tracking rows for future incremental delta syncs.
pub fn write_local_notebook_pack(
    db: &Database,
    vault_root: &Path,
    course_id: i64,
    batch: &PreparedNotebookBatch,
    target_dir: Option<&Path>,
    existing_notebook_record_id: Option<&str>,
) -> LockerResult<LocalPackWriteResult> {
    let output_dir = resolve_pack_output_dir(vault_root, &batch.title, target_dir)?;

    let mut used_names_lower: HashSet<String> = HashSet::new();
    used_names_lower.insert("readme-upload.txt".to_string());

    let has_web_links = batch
        .sources
        .iter()
        .any(|s| matches!(s.content, PreparedSourceContent::WebUrl { .. }));
    if has_web_links {
        used_names_lower.insert("youtube & web links.md".to_string());
    }

    let now = Utc::now().to_rfc3339();
    let notebook_record_id = existing_notebook_record_id
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    let mut written_filenames: Vec<String> = Vec::new();
    let mut web_links: Vec<(String, String)> = Vec::new();
    let mut tracked_items: Vec<GeminiNotebookItemRecord> = Vec::new();
    let mut files_written: usize = 0;

    for (idx, source) in batch.sources.iter().enumerate() {
        match &source.content {
            PreparedSourceContent::InlineText { content } => {
                let desired = ensure_md_extension(&sanitize_segment(&source.display_name));
                let short_id = format!("{}", idx + 1);
                let flat_name = resolve_collision(&desired, &mut used_names_lower, &short_id);
                let dest = safe_flat_child_path(&output_dir, &flat_name)?;
                atomic_write_str(&dest, content)?;
                written_filenames.push(flat_name.clone());
                files_written += 1;

                push_tracked_constituents(
                    &mut tracked_items,
                    &notebook_record_id,
                    &source.constituents,
                    &flat_name,
                    &now,
                );
            }
            PreparedSourceContent::BinaryFile { path, .. } => {
                let desired = sanitize_segment(&source.display_name);
                let short_id = format!("{}", idx + 1);
                let flat_name = resolve_collision(&desired, &mut used_names_lower, &short_id);
                let dest = safe_flat_child_path(&output_dir, &flat_name)?;
                let bytes = fs::read(path).map_err(|e| {
                    LockerError::vault_io(format!(
                        "Failed to read source file `{}` for local pack",
                        source.display_name
                    ))
                    .with_details(e.to_string())
                })?;
                atomic_write_bytes(&dest, &bytes)?;
                written_filenames.push(flat_name.clone());
                files_written += 1;

                push_tracked_constituents(
                    &mut tracked_items,
                    &notebook_record_id,
                    &source.constituents,
                    &flat_name,
                    &now,
                );
            }
            PreparedSourceContent::WebUrl { url } => {
                web_links.push((source.display_name.clone(), url.clone()));
                push_tracked_constituents(
                    &mut tracked_items,
                    &notebook_record_id,
                    &source.constituents,
                    "YouTube & Web Links.md",
                    &now,
                );
            }
        }
    }

    if !web_links.is_empty() {
        let links_filename = "YouTube & Web Links.md";
        let dest = safe_flat_child_path(&output_dir, links_filename)?;
        let mut md = String::from("# YouTube & Web Links\n\nPaste these public URLs into Gemini Notebook via **Add Source > Website / YouTube** for automatic transcript indexing:\n\n");
        for (title, url) in &web_links {
            md.push_str(&format!("- [{}]({url})\n", title.trim()));
        }
        atomic_write_str(&dest, &md)?;
        written_filenames.push(links_filename.to_string());
        files_written += 1;
    }

    // Write README-UPLOAD.txt atomically
    let readme_path = safe_flat_child_path(&output_dir, "README-UPLOAD.txt")?;
    let readme_content = build_readme_upload_txt(batch, &written_filenames, &web_links, &now);
    atomic_write_str(&readme_path, &readme_content)?;

    // Persist SQLite tracking rows
    let output_dir_str = output_dir.to_string_lossy().to_string();
    let warnings_json = if batch.warnings.is_empty() {
        None
    } else {
        serde_json::to_string(&batch.warnings).ok()
    };

    let run_id = Uuid::new_v4().to_string();
    let operation = if existing_notebook_record_id.is_some() {
        "append"
    } else {
        "local_pack"
    };

    if let Some(existing_id) = existing_notebook_record_id {
        let existing = db.get_gemini_notebook(existing_id)?.ok_or_else(|| {
            LockerError::invalid_input(format!("Notebook record `{existing_id}` not found"))
        })?;
        let new_source_count = existing
            .source_count
            .saturating_add(batch.sources.len() as i64);
        let new_words = existing
            .total_word_estimate
            .saturating_add(batch.total_estimated_words as i64);
        db.update_gemini_notebook_status(
            existing_id,
            "synced",
            None,
            None,
            None,
            Some(&output_dir_str),
            new_source_count,
            new_words,
            Some(&now),
        )?;
    } else {
        let stored_recipe = StoredNotebookRecipe {
            scope: batch.scope.clone(),
            recipe: batch.recipe.clone(),
            overflow_strategy: batch.overflow_strategy,
        };
        let scope_json = serde_json::to_string(&stored_recipe)?;
        db.insert_gemini_notebook(&GeminiNotebookRecord {
            id: notebook_record_id.clone(),
            course_id,
            gemini_account_id: None,
            delivery_mode: NotebookDeliveryMode::LocalPack,
            remote_notebook_name: None,
            remote_notebook_id: None,
            web_url: None,
            local_pack_path: Some(output_dir_str),
            title: batch.title.clone(),
            scope_kind: batch.scope.kind,
            scope_json,
            plan_tier: batch.plan_tier,
            source_count: batch.sources.len() as i64,
            total_word_estimate: batch.total_estimated_words as i64,
            status: "synced".to_string(),
            last_exported_at: Some(now.clone()),
            created_at: now.clone(),
        })?;
    }

    db.upsert_gemini_notebook_items(&notebook_record_id, &tracked_items)?;

    db.insert_gemini_export_run(&GeminiExportRunRecord {
        id: run_id.clone(),
        notebook_record_id: notebook_record_id.clone(),
        course_id,
        operation: operation.to_string(),
        status: "running".to_string(),
        sources_planned: batch.sources.len() as i64,
        sources_uploaded: 0,
        sources_failed: 0,
        warnings_json: warnings_json.clone(),
        error_message: None,
        started_at: now.clone(),
        finished_at: None,
    })?;
    db.finish_gemini_export_run(
        &run_id,
        "completed",
        files_written as i64,
        0,
        warnings_json.as_deref(),
        None,
        &now,
    )?;

    Ok(LocalPackWriteResult {
        notebook_record_id,
        output_dir,
        files_written,
        total_estimated_words: batch.total_estimated_words,
        warnings: batch.warnings.clone(),
    })
}

fn resolve_pack_output_dir(
    vault_root: &Path,
    title: &str,
    target_dir: Option<&Path>,
) -> LockerResult<PathBuf> {
    if let Some(custom) = target_dir {
        validate_directory_target_path(custom, "Local pack target directory", &[])?;
        fs::create_dir_all(custom)?;
        let canonical = fs::canonicalize(custom)?;
        if !canonical.is_dir() {
            return Err(LockerError::invalid_input("Target path is not a directory"));
        }
        return Ok(canonical);
    }

    // Default location inside `<vault_root>/.locker/notebook-packs/<slug>-<YYYYMMDD-HHMM>/`
    let slug = sanitize_slug(title);
    let stamp = Utc::now().format("%Y%m%d-%H%M").to_string();
    let base_folder = format!("{slug}-{stamp}");

    fs::create_dir_all(vault_root.join(".locker/notebook-packs"))?;

    let mut candidate_rel = format!(".locker/notebook-packs/{base_folder}");
    let mut candidate_path = resolve_vault_path(vault_root, &candidate_rel)?;
    if candidate_path.exists() {
        let suffix = &Uuid::new_v4().simple().to_string()[..6];
        candidate_rel = format!(".locker/notebook-packs/{base_folder}-{suffix}");
        candidate_path = resolve_vault_path(vault_root, &candidate_rel)?;
    }

    fs::create_dir_all(&candidate_path)?;
    Ok(fs::canonicalize(&candidate_path)?)
}

fn sanitize_slug(title: &str) -> String {
    let clean = sanitize_segment(title);
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in clean.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "notebook-pack".to_string()
    } else {
        trimmed.to_string()
    }
}

fn ensure_md_extension(filename: &str) -> String {
    if filename.to_ascii_lowercase().ends_with(".md")
        || filename.to_ascii_lowercase().ends_with(".txt")
    {
        filename.to_string()
    } else {
        format!("{filename}.md")
    }
}

/// Validates that `flat_name` is a single normal filename (no path separators or `..`)
/// and resolves directly inside `canonical_output_dir`.
fn safe_flat_child_path(canonical_output_dir: &Path, flat_name: &str) -> LockerResult<PathBuf> {
    if flat_name.is_empty()
        || flat_name.contains('\0')
        || flat_name.contains('/')
        || flat_name.contains('\\')
        || flat_name == "."
        || flat_name == ".."
    {
        return Err(LockerError::canvas_forbidden(format!(
            "Unsafe flat pack filename rejected: `{flat_name}`"
        )));
    }

    let mut comps = Path::new(flat_name).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(part)), None) => {
            let dest = canonical_output_dir.join(part);
            if dest.parent() != Some(canonical_output_dir) {
                return Err(LockerError::canvas_forbidden(
                    "Resolved output file escapes pack directory",
                ));
            }
            Ok(dest)
        }
        _ => Err(LockerError::canvas_forbidden(format!(
            "Nested or traversal filename rejected: `{flat_name}`"
        ))),
    }
}

fn push_tracked_constituents(
    out: &mut Vec<GeminiNotebookItemRecord>,
    notebook_record_id: &str,
    constituents: &[crate::notebook::PreparedSourceConstituent],
    exported_filename: &str,
    exported_at: &str,
) {
    for c in constituents {
        out.push(GeminiNotebookItemRecord {
            id: 0,
            notebook_record_id: notebook_record_id.to_string(),
            item_kind: c.item_kind.clone(),
            item_id: c.item_id.clone(),
            content_hash: c.content_hash.clone(),
            bundle_group_key: c.bundle_group_key.clone(),
            remote_source_name: None,
            exported_filename: exported_filename.to_string(),
            exported_at: exported_at.to_string(),
        });
    }
}

fn build_readme_upload_txt(
    batch: &PreparedNotebookBatch,
    written_filenames: &[String],
    web_links: &[(String, String)],
    timestamp: &str,
) -> String {
    let mut out = String::new();
    out.push_str("LOCKER - LOCAL NOTEBOOK PACK\n");
    out.push_str("============================================================\n\n");
    out.push_str(&format!("Notebook Title: {}\n", batch.title));
    out.push_str(&format!(
        "Plan Tier Cap:  {} ({} sources)\n",
        batch.plan_tier.as_str(),
        batch.plan_tier.source_cap()
    ));
    out.push_str(&format!("Files Included: {}\n", written_filenames.len()));
    out.push_str(&format!(
        "Estimated Words: {}\n",
        batch.total_estimated_words
    ));
    out.push_str(&format!("Generated At:   {timestamp}\n\n"));

    out.push_str("HOW TO UPLOAD TO GEMINI NOTEBOOK\n");
    out.push_str("------------------------------------------------------------\n");
    out.push_str("1. Open https://notebook.google.com and click \"Create new notebook\".\n");
    out.push_str("2. Select all study files in this folder (except README-UPLOAD.txt)\n");
    out.push_str("   and drag-and-drop them into the Sources panel.\n");
    if !web_links.is_empty() {
        out.push_str(
            "3. Paste the YouTube / Web URLs listed below via Add Source > Website / YouTube.\n",
        );
    }
    out.push('\n');

    if !web_links.is_empty() {
        out.push_str("PUBLIC YOUTUBE & WEB LINKS\n");
        out.push_str("------------------------------------------------------------\n");
        for (title, url) in web_links {
            out.push_str(&format!("- {}: {url}\n", title.trim()));
        }
        out.push('\n');
    }

    if !batch.warnings.is_empty() {
        out.push_str("NOTES & WARNINGS\n");
        out.push_str("------------------------------------------------------------\n");
        for w in &batch.warnings {
            out.push_str(&format!("- {}\n", w.message));
        }
        out.push('\n');
    }

    if !batch.skipped_items.is_empty() {
        out.push_str("SKIPPED ITEMS\n");
        out.push_str("------------------------------------------------------------\n");
        for s in &batch.skipped_items {
            out.push_str(&format!("- {} ({:?}): {}\n", s.title, s.reason, s.message));
        }
        out.push('\n');
    }

    out.push_str("INCLUDED FILES\n");
    out.push_str("------------------------------------------------------------\n");
    for name in written_filenames {
        out.push_str(&format!("- {name}\n"));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{UpsertCourse, UpsertInstitution};
    use crate::error::LockerErrorCode;
    use crate::models::{
        AuthMethod, CourseSyncStatus, EnrollmentState, GeminiPlanTier, NotebookContentRecipe,
        NotebookOverflowStrategy, NotebookScopeSelection, PlannedSourceKind,
    };
    use crate::notebook::{PreparedSourceConstituent, PreparedSourcePayload};
    use tempfile::TempDir;

    fn seed_course(db: &Database) {
        db.upsert_institution(&UpsertInstitution {
            id: "inst_pack".into(),
            base_url: "https://canvas.pack.edu".into(),
            display_name: "Pack Univ".into(),
            auth_method: AuthMethod::Pat,
            canvas_user_id: Some(1),
            user_name: Some("Tester".into()),
            user_email: Some("tester@pack.edu".into()),
            user_avatar_url: None,
            last_verified_at: None,
        })
        .unwrap();
        db.upsert_course(&UpsertCourse {
            id: 55,
            institution_id: "inst_pack".into(),
            course_code: "CS 55".into(),
            name: "Compilers".into(),
            term_id: Some(1),
            term_name: "2026 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec![],
            syllabus_html: None,
            syllabus_md_path: None,
            accent_hue: Some(200),
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: None,
            raw_json: None,
        })
        .unwrap();
    }

    #[test]
    fn writes_atomic_flat_pack_persists_db_rows_and_blocks_traversal() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();
        seed_course(&db);

        let pdf_src = tmp.path().join("lecture.pdf");
        fs::write(&pdf_src, b"%PDF-1.5 mock").unwrap();

        let batch = PreparedNotebookBatch {
            title: "CS 55 · Compilers".into(),
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: GeminiPlanTier::Free,
            overflow_strategy: NotebookOverflowStrategy::Auto,
            sources: vec![
                PreparedSourcePayload {
                    plan_item_id: "p1".into(),
                    display_name: "../../evil/Syllabus.md".into(),
                    kind: PlannedSourceKind::CourseDigest,
                    mime_type: "text/markdown".into(),
                    estimated_words: 50,
                    estimated_bytes: 300,
                    content: PreparedSourceContent::InlineText {
                        content: "# Syllabus\nCompiler design.\n".into(),
                    },
                    constituents: vec![PreparedSourceConstituent {
                        item_kind: "syllabus".into(),
                        item_id: "55".into(),
                        content_hash: "abc123".into(),
                        bundle_group_key: Some("syllabus".into()),
                    }],
                },
                PreparedSourcePayload {
                    plan_item_id: "p2".into(),
                    display_name: "Lecture 01.pdf".into(),
                    kind: PlannedSourceKind::StandaloneFile,
                    mime_type: "application/pdf".into(),
                    estimated_words: 200,
                    estimated_bytes: 13,
                    content: PreparedSourceContent::BinaryFile {
                        path: pdf_src,
                        is_temp_artifact: false,
                    },
                    constituents: vec![PreparedSourceConstituent {
                        item_kind: "file".into(),
                        item_id: "10".into(),
                        content_hash: "def456".into(),
                        bundle_group_key: Some("standalone".into()),
                    }],
                },
                PreparedSourcePayload {
                    plan_item_id: "p3".into(),
                    display_name: "LLVM Overview Video".into(),
                    kind: PlannedSourceKind::YoutubeUrl,
                    mime_type: "text/uri-list".into(),
                    estimated_words: 1500,
                    estimated_bytes: 43,
                    content: PreparedSourceContent::WebUrl {
                        url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
                    },
                    constituents: vec![PreparedSourceConstituent {
                        item_kind: "linked_resource".into(),
                        item_id: "yt-1".into(),
                        content_hash: "yt789".into(),
                        bundle_group_key: Some("standalone".into()),
                    }],
                },
            ],
            skipped_items: vec![],
            warnings: vec![],
            total_estimated_words: 1750,
        };

        // Target dir with `..` traversal must be rejected!
        let err = write_local_notebook_pack(
            &db,
            tmp.path(),
            55,
            &batch,
            Some(Path::new("/tmp/../etc/evil")),
            None,
        )
        .unwrap_err();
        assert_eq!(err.code(), LockerErrorCode::CanvasForbidden);

        // Default pack inside vault/.locker/notebook-packs/<slug>-<timestamp>/
        let res = write_local_notebook_pack(&db, tmp.path(), 55, &batch, None, None)
            .expect("write local pack");
        assert_eq!(res.files_written, 3); // sanitized syllabus + Lecture 01.pdf + YouTube & Web Links.md
        assert!(res.output_dir.join("README-UPLOAD.txt").is_file());
        assert!(res.output_dir.join("YouTube & Web Links.md").is_file());

        // Confirm ZERO subdirectories inside output_dir
        let entries: Vec<_> = fs::read_dir(&res.output_dir)
            .unwrap()
            .map(|e| e.unwrap())
            .collect();
        assert_eq!(entries.len(), 4); // 3 study files + README-UPLOAD.txt
        assert!(entries.iter().all(|e| e.path().is_file()));

        // Verify SQLite persistence
        let nb = db
            .get_gemini_notebook(&res.notebook_record_id)
            .unwrap()
            .expect("persisted notebook");
        assert_eq!(nb.delivery_mode, NotebookDeliveryMode::LocalPack);
        assert_eq!(nb.source_count, 3);
        let tracked = db
            .list_gemini_notebook_items(&res.notebook_record_id)
            .unwrap();
        assert_eq!(tracked.len(), 3);

        // Guard rejects filesystem root, home root, and OS app-data dir as custom pack targets
        #[cfg(unix)]
        {
            let root_err =
                resolve_pack_output_dir(tmp.path(), "Pack", Some(Path::new("/"))).unwrap_err();
            assert_eq!(root_err.code(), LockerErrorCode::CanvasForbidden);
        }
        if let Some(home) = dirs::home_dir() {
            let home_err =
                resolve_pack_output_dir(tmp.path(), "Pack", Some(home.as_path())).unwrap_err();
            assert_eq!(home_err.code(), LockerErrorCode::CanvasForbidden);
        }
        if let Some(data_dir) = dirs::data_local_dir() {
            let app_data_target = data_dir.join("io.github.dedding5351.locker");
            let data_err =
                resolve_pack_output_dir(tmp.path(), "Pack", Some(app_data_target.as_path()))
                    .unwrap_err();
            assert_eq!(data_err.code(), LockerErrorCode::CanvasForbidden);
        }
    }
}
