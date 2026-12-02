use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{params, OptionalExtension};
use tauri::State;

use crate::db::{
    deterministic_external_submission_file_id, deterministic_external_submission_id,
    UpsertExternalSubmission, UpsertExternalSubmissionFile,
};
use crate::error::{LockerError, LockerResult};
use crate::models::{
    AssignmentDetail, AssignmentWithSubmissionSummary, CourseOverview, CourseSummary,
    DashboardSummary, GlobalSubmissionEntry, LibraryFilter, LibraryItem, LinkedResourceDetail,
    ModuleWithItems, MyWorkFilter, PageDetail, PostDetail, PostSummary, PostType, SearchEntityKind,
    TextFileContent,
};
use crate::search::extractor::{extract_text_from_bytes, extract_text_from_file};
use crate::search::fts::{index_single_linked_resource, upsert_search_document, SearchDocument};
use crate::vault::fs_ops::{
    atomic_write_bytes, is_in_os_app_data_dir, read_file_capped, read_text_file, resolve_vault_path,
};
use crate::vault::layout::{
    compute_course_disambiguators, disambiguate_filename, external_reading_path,
    external_submission_file_path, sanitize_segment, CoursePathInfo,
};
use crate::AppState;

/// Hard upper bound for user-attached local files (200 MiB) enforced before reading into memory.
pub const MAX_LOCAL_ATTACHMENT_BYTES: u64 = 200 * 1024 * 1024;

#[tauri::command]
pub async fn library_get_dashboard(state: State<'_, AppState>) -> LockerResult<DashboardSummary> {
    state.database().get_dashboard_summary()
}

#[tauri::command]
pub async fn library_list_courses(state: State<'_, AppState>) -> LockerResult<Vec<CourseSummary>> {
    state.database().list_courses()
}

#[tauri::command]
pub async fn library_get_course_overview(
    state: State<'_, AppState>,
    course_id: i64,
) -> LockerResult<CourseOverview> {
    let db = state.database();
    let vault_root = state.vault_root();
    db.get_course_overview_with_vault(course_id, Some(&vault_root))?
        .ok_or_else(|| LockerError::invalid_input(format!("Course {course_id} not found")))
}

#[tauri::command]
pub async fn library_get_course_modules(
    state: State<'_, AppState>,
    course_id: i64,
) -> LockerResult<Vec<ModuleWithItems>> {
    state.database().get_course_modules(course_id)
}

#[tauri::command]
pub async fn library_get_course_library(
    state: State<'_, AppState>,
    course_id: i64,
    filter: Option<LibraryFilter>,
) -> LockerResult<Vec<LibraryItem>> {
    state
        .database()
        .list_course_library(course_id, filter.as_ref())
}

#[tauri::command]
pub async fn library_get_page_detail(
    state: State<'_, AppState>,
    page_id: String,
) -> LockerResult<PageDetail> {
    state
        .database()
        .get_page_detail(&page_id)?
        .ok_or_else(|| LockerError::invalid_input(format!("Page `{page_id}` not found")))
}

#[tauri::command]
pub async fn library_get_course_assignments(
    state: State<'_, AppState>,
    course_id: i64,
) -> LockerResult<Vec<AssignmentWithSubmissionSummary>> {
    state.database().get_course_assignments(course_id)
}

#[tauri::command]
pub async fn library_get_assignment_detail(
    state: State<'_, AppState>,
    assignment_id: i64,
) -> LockerResult<AssignmentDetail> {
    let db = state.database();
    if let Some(detail) = db.get_assignment_detail(assignment_id)? {
        return Ok(detail);
    }

    // Fallback: callers jumping from FTS5 `submission` hits may pass a `submission.id`
    // or `submission_attachments.id`; resolve its owning `assignment_id` cleanly.
    let resolved_aid: Option<i64> = db.with_conn(|conn| {
        let from_sub: Option<i64> = conn
            .query_row(
                "SELECT assignment_id FROM submissions WHERE id = ?1",
                params![assignment_id],
                |r| r.get(0),
            )
            .optional()?;
        if from_sub.is_some() {
            return Ok(from_sub);
        }
        let from_att: Option<i64> = conn
            .query_row(
                "SELECT assignment_id FROM submission_attachments WHERE id = ?1",
                params![assignment_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(from_att)
    })?;

    if let Some(aid) = resolved_aid {
        if let Some(detail) = db.get_assignment_detail(aid)? {
            return Ok(detail);
        }
    }

    Err(LockerError::invalid_input(format!(
        "Assignment {assignment_id} not found"
    )))
}

#[tauri::command]
pub async fn library_get_global_my_work(
    state: State<'_, AppState>,
    filter: Option<MyWorkFilter>,
) -> LockerResult<Vec<GlobalSubmissionEntry>> {
    state.database().get_global_my_work(filter.as_ref())
}

#[tauri::command]
pub async fn library_get_course_posts(
    state: State<'_, AppState>,
    course_id: i64,
    post_type: Option<PostType>,
) -> LockerResult<Vec<PostSummary>> {
    state.database().list_course_posts(course_id, post_type)
}

#[tauri::command]
pub async fn library_get_post_detail(
    state: State<'_, AppState>,
    post_id: i64,
) -> LockerResult<PostDetail> {
    state
        .database()
        .get_post_detail(post_id)?
        .ok_or_else(|| LockerError::invalid_input(format!("Post {post_id} not found")))
}

#[tauri::command]
pub async fn library_get_linked_resource_detail(
    state: State<'_, AppState>,
    resource_id: String,
) -> LockerResult<LinkedResourceDetail> {
    let db = state.database();
    let vault_root = state.vault_root();
    db.get_linked_resource_detail_with_vault(&resource_id, Some(&vault_root))?
        .ok_or_else(|| {
            LockerError::invalid_input(format!("Linked resource `{resource_id}` not found"))
        })
}

#[tauri::command]
pub async fn library_attach_local_file_to_resource(
    state: State<'_, AppState>,
    resource_id: String,
    source_file_path: String,
) -> LockerResult<LinkedResourceDetail> {
    let protected = state.protected_dirs();
    let protected_refs: Vec<&Path> = protected.iter().map(PathBuf::as_path).collect();
    validate_local_attachment_source(&source_file_path, &protected_refs)?;
    let db = state.database();
    let vault_root = state.vault_root();
    attach_local_file_to_resource_inner(&db, &vault_root, &resource_id, &source_file_path)
}

/// Validates a caller-supplied local file path before reading it into memory:
/// - Rejects empty/NUL paths, directories, and non-regular files
/// - Rejects files inside OS application data/config directories (including Locker credentials)
/// - Enforces `MAX_LOCAL_ATTACHMENT_BYTES` (200 MiB) upfront before reading
fn validate_local_attachment_source(
    source_file_path: &str,
    extra_protected_dirs: &[&Path],
) -> LockerResult<PathBuf> {
    let trimmed = source_file_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(LockerError::invalid_input(
            "Source file path is empty or invalid",
        ));
    }
    let src_path = Path::new(trimmed);
    let meta = fs::metadata(src_path).map_err(|err| {
        LockerError::invalid_input(format!("Cannot access file `{trimmed}`"))
            .with_details(err.to_string())
    })?;
    if !meta.is_file() {
        return Err(LockerError::invalid_input(format!(
            "`{trimmed}` is not a regular file"
        )));
    }
    let canonical = fs::canonicalize(src_path).map_err(|err| {
        LockerError::invalid_input(format!("Cannot resolve file `{trimmed}`"))
            .with_details(err.to_string())
    })?;
    if is_in_os_app_data_dir(&canonical, extra_protected_dirs) {
        return Err(LockerError::canvas_forbidden(
            "Attaching files from OS application data directories is not allowed",
        ));
    }
    if meta.len() > MAX_LOCAL_ATTACHMENT_BYTES {
        return Err(LockerError::invalid_input(format!(
            "Local attachment `{trimmed}` exceeds the {} MiB maximum file size ({} bytes)",
            MAX_LOCAL_ATTACHMENT_BYTES / (1024 * 1024),
            meta.len()
        )));
    }
    Ok(canonical)
}

/// Core implementation separated from `tauri::State` so it can also be integration-tested directly.
pub fn attach_local_file_to_resource_inner(
    db: &crate::db::Database,
    vault_root: &Path,
    resource_id: &str,
    source_file_path: &str,
) -> LockerResult<LinkedResourceDetail> {
    let src_path = validate_local_attachment_source(source_file_path, &[])?;

    let resource = db.get_linked_resource_by_id(resource_id)?.ok_or_else(|| {
        LockerError::invalid_input(format!("Linked resource `{resource_id}` not found"))
    })?;
    let course = db.get_course_record(resource.course_id)?.ok_or_else(|| {
        LockerError::invalid_input(format!("Course {} not found", resource.course_id))
    })?;
    let settings = db.get_vault_settings()?;

    let raw_filename = src_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("attached-reading.pdf");
    let safe_name = sanitize_segment(raw_filename);

    let owners = db.list_course_root_owners()?;
    let disambiguators = compute_course_disambiguators(
        &owners,
        settings.layout_preset,
        Some(&settings.layout_template),
        true,
    );
    let course_info = CoursePathInfo {
        term_name: &course.term_name,
        course_code: &course.course_code,
        course_name: &course.name,
        institution_name: Some(&course.institution_name),
        disambiguator: disambiguators.get(&course.id).map(String::as_str),
    };

    let mut rel_path = external_reading_path(
        settings.layout_preset,
        Some(&settings.layout_template),
        course_info,
        None,
        &safe_name,
    );

    // Avoid overwriting an unrelated existing file with the same name
    let existing_same = resource.local_path.as_deref() == Some(rel_path.as_str());
    if !existing_same && vault_root.join(&rel_path).exists() {
        let short_id: String = resource_id.chars().take(8).collect();
        let disambiguated = disambiguate_filename(&safe_name, &short_id);
        rel_path = external_reading_path(
            settings.layout_preset,
            Some(&settings.layout_template),
            course_info,
            None,
            &disambiguated,
        );
    }

    let dest_abs = resolve_vault_path(vault_root, &rel_path)?;
    let bytes = read_file_capped(&src_path, MAX_LOCAL_ATTACHMENT_BYTES, "Local attachment")?;
    atomic_write_bytes(&dest_abs, &bytes)?;

    let content_type = mime_guess::from_path(&dest_abs)
        .first_or_octet_stream()
        .essence_str()
        .to_string();

    let title_override = resource
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| Some(safe_name.clone()));

    db.upgrade_linked_resource_manual_attachment(
        resource_id,
        &rel_path,
        &content_type,
        bytes.len() as i64,
        title_override.as_deref(),
    )?;

    // Immediately extract text (PDF/DOCX/PPTX/MD/text) and index in SQLite FTS5!
    index_single_linked_resource(db, vault_root, resource_id)?;

    db.get_linked_resource_detail_with_vault(resource_id, Some(vault_root))?
        .ok_or_else(|| LockerError::internal("Attached linked resource disappeared after update"))
}

#[tauri::command]
pub async fn library_attach_local_submission(
    state: State<'_, AppState>,
    assignment_id: i64,
    file_paths: Vec<String>,
) -> LockerResult<AssignmentDetail> {
    let protected = state.protected_dirs();
    let protected_refs: Vec<&Path> = protected.iter().map(PathBuf::as_path).collect();
    for raw in &file_paths {
        validate_local_attachment_source(raw, &protected_refs)?;
    }
    let db = state.database();
    let vault_root = state.vault_root();
    attach_local_submission_inner(&db, &vault_root, assignment_id, &file_paths)
}

/// Core implementation separated from `tauri::State` so it can also be integration-tested directly.
/// Copies user-selected local files into `.../Assignments/<name>/My Submission/`, inserts
/// `external_submissions(platform = 'manual_local')` + `external_submission_files`, and indexes
/// extracted text into SQLite FTS5.
pub fn attach_local_submission_inner(
    db: &crate::db::Database,
    vault_root: &Path,
    assignment_id: i64,
    file_paths: &[String],
) -> LockerResult<AssignmentDetail> {
    if file_paths.is_empty() {
        return Err(LockerError::invalid_input(
            "Select at least one local file to attach",
        ));
    }

    let assignment = db.get_assignment_record(assignment_id)?.ok_or_else(|| {
        LockerError::invalid_input(format!("Assignment {assignment_id} not found"))
    })?;
    let course = db.get_course_record(assignment.course_id)?.ok_or_else(|| {
        LockerError::invalid_input(format!("Course {} not found", assignment.course_id))
    })?;
    let settings = db.get_vault_settings()?;

    // Validate all input paths upfront before mutating disk or DB.
    let mut validated_sources: Vec<(PathBuf, String)> = Vec::with_capacity(file_paths.len());
    for raw in file_paths {
        let canonical_src = validate_local_attachment_source(raw, &[])?;
        let safe_name = sanitize_segment(
            canonical_src
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("submission.pdf"),
        );
        validated_sources.push((canonical_src, safe_name));
    }

    let owners = db.list_course_root_owners()?;
    let disambiguators = compute_course_disambiguators(
        &owners,
        settings.layout_preset,
        Some(&settings.layout_template),
        true,
    );
    let course_info = CoursePathInfo {
        term_name: &course.term_name,
        course_code: &course.course_code,
        course_name: &course.name,
        institution_name: Some(&course.institution_name),
        disambiguator: disambiguators.get(&course.id).map(String::as_str),
    };

    let now = chrono::Utc::now().to_rfc3339();
    let ext_sub_id = deterministic_external_submission_id(
        "manual_local",
        &course.id.to_string(),
        &assignment.id.to_string(),
    );

    db.upsert_external_submission(&UpsertExternalSubmission {
        id: ext_sub_id.clone(),
        course_id: Some(course.id),
        assignment_id: Some(assignment.id),
        external_course_link_id: None,
        platform: "manual_local".to_string(),
        external_assignment_id: Some(assignment.id.to_string()),
        external_submission_id: Some(format!("manual-{}", assignment.id)),
        title: format!("{} — Local Submission", assignment.name),
        source_url: None,
        status: Some("manual".to_string()),
        score: None,
        max_score: assignment.points_possible,
        submitted_at: Some(now.clone()),
        rubric_json: None,
        autograder_json: None,
        regrades_json: None,
        feedback_md_path: None,
        synced_at: now,
    })?;

    let course_label = format!("{} · {}", course.term_name, course.course_code);

    for (src_path, safe_name) in validated_sources {
        let bytes = read_file_capped(
            &src_path,
            MAX_LOCAL_ATTACHMENT_BYTES,
            "Local submission file",
        )?;
        let mut chosen_name = safe_name.clone();
        let mut rel_path = external_submission_file_path(
            settings.layout_preset,
            Some(&settings.layout_template),
            course_info,
            None,
            Some(&assignment.name),
            None,
            "manual_local",
            &chosen_name,
        );

        let dest_candidate = resolve_vault_path(vault_root, &rel_path)?;
        if dest_candidate.exists() {
            let existing_bytes = fs::read(&dest_candidate).ok();
            if existing_bytes.as_deref() != Some(bytes.as_slice()) {
                let short_hash: String = {
                    use sha2::{Digest, Sha256};
                    hex::encode(Sha256::digest(&bytes))
                        .chars()
                        .take(8)
                        .collect()
                };
                chosen_name = disambiguate_filename(&safe_name, &short_hash);
                rel_path = external_submission_file_path(
                    settings.layout_preset,
                    Some(&settings.layout_template),
                    course_info,
                    None,
                    Some(&assignment.name),
                    None,
                    "manual_local",
                    &chosen_name,
                );
            }
        }

        let dest_abs = resolve_vault_path(vault_root, &rel_path)?;
        let sha256 = atomic_write_bytes(&dest_abs, &bytes)?;

        let content_type = mime_guess::from_path(&dest_abs)
            .first_or_octet_stream()
            .essence_str()
            .to_string();

        let file_id = deterministic_external_submission_file_id(
            &ext_sub_id,
            "manual_attachment",
            &chosen_name,
        );

        db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
            id: file_id.clone(),
            external_submission_id: ext_sub_id.clone(),
            course_id: Some(course.id),
            file_role: "manual_attachment".to_string(),
            display_name: safe_name.clone(),
            filename: chosen_name.clone(),
            content_type: content_type.clone(),
            size_bytes: bytes.len() as i64,
            source_url: None,
            local_path: Some(rel_path),
            sha256: Some(sha256),
            download_status: "downloaded".to_string(),
            error_message: None,
        })?;

        // Extract text (PDF/DOCX/PPTX/MD/code/text) and index into SQLite FTS5 immediately!
        let mut extracted = extract_text_from_file(&dest_abs).ok().flatten();
        if extracted.is_none() {
            extracted = extract_text_from_bytes(&bytes, &content_type)
                .ok()
                .flatten();
        }
        let mut body_parts = vec![assignment.name.clone(), safe_name.clone()];
        if chosen_name != safe_name {
            body_parts.push(chosen_name);
        }
        if let Some(text) = extracted {
            if !text.trim().is_empty() {
                body_parts.push(text);
            }
        }
        upsert_search_document(
            db,
            &SearchDocument {
                entity_kind: SearchEntityKind::Submission,
                entity_id: format!("external_submission_file:{file_id}"),
                course_id: course.id,
                course_label: course_label.clone(),
                title: format!("{} — {}", assignment.name, safe_name),
                body: body_parts.join("\n\n"),
            },
        )?;
    }

    db.get_assignment_detail(assignment_id)?
        .ok_or_else(|| LockerError::internal("Assignment disappeared after attaching local files"))
}

#[tauri::command]
pub async fn library_read_text_file(
    state: State<'_, AppState>,
    relative_path: String,
) -> LockerResult<TextFileContent> {
    let vault_root = state.vault_root();
    read_text_file(&vault_root, &relative_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::LockerErrorCode;
    use tempfile::TempDir;

    #[test]
    fn local_attachment_guard_blocks_dirs_app_data_and_oversized_files() {
        let tmp = TempDir::new().unwrap();
        let protected_app_data = tmp.path().join("protected-app-data");
        fs::create_dir_all(&protected_app_data).unwrap();
        let cred_file = protected_app_data.join("credentials.enc");
        fs::write(&cred_file, b"encrypted").unwrap();

        // 1. Directory rejected as non-regular file
        let err = validate_local_attachment_source(&tmp.path().to_string_lossy(), &[]).unwrap_err();
        assert_eq!(err.code(), LockerErrorCode::InvalidInput);

        // 2. File inside protected OS app-data dir rejected with CanvasForbidden
        let err = validate_local_attachment_source(
            &cred_file.to_string_lossy(),
            &[protected_app_data.as_path()],
        )
        .unwrap_err();
        assert_eq!(err.code(), LockerErrorCode::CanvasForbidden);

        // 3. Normal file inside user folder passes validation, and read_file_capped enforces cap
        let ok_file = tmp.path().join("reading.pdf");
        fs::write(&ok_file, b"%PDF-1.4\nhello world").unwrap();
        assert!(validate_local_attachment_source(&ok_file.to_string_lossy(), &[]).is_ok());

        let cap_err = read_file_capped(&ok_file, 8, "Test attachment").unwrap_err();
        assert_eq!(cap_err.code(), LockerErrorCode::InvalidInput);
    }
}
