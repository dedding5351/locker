use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::connectors::matcher::{
    match_assignment_with_external_id, match_course_with_external_id, CanvasAssignmentCandidate,
    CanvasCourseCandidate,
};
use crate::db::Database;
use crate::error::{LockerError, LockerResult};
use crate::models::SearchEntityKind;
use crate::search::{
    extract_text_from_bytes, extract_text_from_file, upsert_search_document, SearchDocument,
};
use crate::vault::fs_ops::{prune_empty_dirs, resolve_vault_path, sha256_file};
use crate::vault::layout::{
    compute_course_disambiguators, disambiguate_filename, external_submission_feedback_path,
    external_submission_file_path, normalize_rel_path, platform_display_folder, CoursePathInfo,
};

/// Summary of automatic two-way external reconciliation work performed for one or more courses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconciliationOutcome {
    pub courses_matched: usize,
    pub submissions_backfilled: usize,
    pub assignments_matched: usize,
    pub files_relocated: usize,
    pub fts_refreshed: usize,
    pub pruned_dirs: usize,
    pub warnings: Vec<String>,
}

/// Builds deterministic `CanvasCourseCandidate` entries for all local Canvas courses
/// (including discovered `course_external_tools` and assignment LTI tool URLs).
pub fn build_canvas_course_candidates(db: &Database) -> LockerResult<Vec<CanvasCourseCandidate>> {
    let courses = db.list_courses()?;
    let mut candidates = Vec::with_capacity(courses.len());
    for c in courses {
        let mut tool_urls: Vec<String> = db
            .list_course_external_tools(c.id)?
            .into_iter()
            .filter_map(|t| t.launch_url)
            .collect();
        for a in db.list_course_assignment_records(c.id)? {
            if let Ok(Some(meta)) = db.get_assignment_external_metadata(a.id) {
                if let Some(url) = meta.external_tool_url {
                    tool_urls.push(url);
                }
            }
        }
        candidates.push(CanvasCourseCandidate {
            id: c.id,
            course_code: c.course_code,
            name: c.name,
            term_name: c.term_name,
            external_tool_urls: tool_urls,
        });
    }
    Ok(candidates)
}

/// Performs Step A only (DB-only course link auto-matching, zero filesystem I/O).
///
/// Safe to invoke early (e.g., in `sync_add_courses` or Stage 1 right after course metadata is
/// inserted) without racing concurrent sync tasks or moving files twice before Canvas assignments
/// are fetched. Never overwrites links with `match_confidence = 'manual'`.
pub fn reconcile_course_links_only(
    db: &Database,
    target_course_id: Option<i64>,
) -> LockerResult<usize> {
    let candidates = build_canvas_course_candidates(db)?;
    if candidates.is_empty() {
        return Ok(0);
    }
    if let Some(cid) = target_course_id {
        if !candidates.iter().any(|c| c.id == cid) {
            return Ok(0);
        }
    }

    let mut matched = 0usize;
    let unmatched_links = db.list_unmatched_auto_external_course_links()?;
    for link in unmatched_links {
        if let Some((matched_cid, confidence)) = match_course_with_external_id(
            Some(&link.external_course_id),
            link.external_code.as_deref(),
            &link.external_name,
            link.external_term.as_deref(),
            &candidates,
        ) {
            if target_course_id.is_some_and(|cid| matched_cid != cid) {
                continue;
            }
            if db.auto_match_external_course_link(&link.id, matched_cid, confidence.as_str())? {
                matched += 1;
            }
        }
    }
    Ok(matched)
}

/// Runs automatic two-way external reconciliation scoped to a single local Canvas `course_id`:
/// - Step A: Matches unmatched non-manual `external_course_links` (`course_id IS NULL` and
///   `match_confidence != 'manual'`) whose best Canvas match across all local courses is `course_id`.
/// - Step B: Backfills `course_id` + auto-matched `assignment_id` on previously synced
///   `external_submissions` and `external_submission_files`, safely relocates standalone vault
///   files into the Canvas course's canonical `My Submission/<Platform>/` (or course `External/`)
///   folder, prunes emptied standalone directories, and refreshes FTS5 index entries.
pub fn reconcile_external_links_for_course(
    db: &Database,
    vault_root: &Path,
    course_id: i64,
) -> LockerResult<ReconciliationOutcome> {
    reconcile_external_links_for_course_opt_vault(db, Some(vault_root), course_id)
}

/// Variant of `reconcile_external_links_for_course` that operates cleanly when `vault_root`
/// is unavailable (e.g., pure in-memory SQLite tests): still performs course matching,
/// submission/assignment backfilling, and non-file FTS5 updates without touching disk.
pub fn reconcile_external_links_for_course_opt_vault(
    db: &Database,
    vault_root: Option<&Path>,
    course_id: i64,
) -> LockerResult<ReconciliationOutcome> {
    let mut outcome = ReconciliationOutcome::default();

    // Step A: Course Auto-Match (strictly skipping `match_confidence == 'manual'`)
    outcome.courses_matched += reconcile_course_links_only(db, Some(course_id))?;

    // Step B: Submission Auto-Match + Atomic Vault File Relocation + FTS5 Refresh
    reconcile_course_submissions_and_files(db, vault_root, course_id, &mut outcome)?;

    Ok(outcome)
}

/// Runs automatic two-way reconciliation across ALL unmatched non-manual `external_course_links`
/// and all linked courses that have unbackfilled or unrelocated external submissions.
pub fn reconcile_all_unmatched_links(
    db: &Database,
    vault_root: &Path,
) -> LockerResult<ReconciliationOutcome> {
    let mut outcome = ReconciliationOutcome::default();
    let candidates = build_canvas_course_candidates(db)?;
    if candidates.is_empty() {
        return Ok(outcome);
    }

    let mut courses_to_reconcile: BTreeSet<i64> = BTreeSet::new();

    // Step A: Match all unmatched non-manual external course links
    let unmatched_links = db.list_unmatched_auto_external_course_links()?;
    for link in unmatched_links {
        if let Some((matched_cid, confidence)) = match_course_with_external_id(
            Some(&link.external_course_id),
            link.external_code.as_deref(),
            &link.external_name,
            link.external_term.as_deref(),
            &candidates,
        ) {
            if db.auto_match_external_course_link(&link.id, matched_cid, confidence.as_str())? {
                outcome.courses_matched += 1;
                courses_to_reconcile.insert(matched_cid);
            }
        }
    }

    // Also inspect any Canvas courses that already have linked external courses so previously
    // unbackfilled submissions or newly synced assignments get reconciled too.
    for link in db.list_external_course_links(None, None)? {
        if let Some(cid) = link.course_id {
            courses_to_reconcile.insert(cid);
        }
    }

    // Step B: Reconcile submissions & relocate files for each affected course
    for cid in courses_to_reconcile {
        reconcile_course_submissions_and_files(db, Some(vault_root), cid, &mut outcome)?;
    }

    Ok(outcome)
}

fn reconcile_course_submissions_and_files(
    db: &Database,
    vault_root: Option<&Path>,
    course_id: i64,
    outcome: &mut ReconciliationOutcome,
) -> LockerResult<()> {
    let Some(course) = db.get_course_record(course_id)? else {
        return Ok(());
    };

    let settings = db.get_vault_settings()?;
    let owners = db.list_course_root_owners()?;
    let disambiguators = compute_course_disambiguators(
        &owners,
        settings.layout_preset,
        Some(&settings.layout_template),
        true,
    );
    let cinfo = CoursePathInfo {
        term_name: &course.term_name,
        course_code: &course.course_code,
        course_name: &course.name,
        institution_name: Some(&course.institution_name),
        disambiguator: disambiguators.get(&course.id).map(String::as_str),
    };
    let course_label = format!("{} · {}", course.term_name, course.course_code);

    let canvas_assignments = db.list_course_assignment_records(course_id)?;
    let mut assignment_candidates = Vec::with_capacity(canvas_assignments.len());
    let mut assignment_name_by_id: HashMap<i64, String> = HashMap::new();
    for ca in &canvas_assignments {
        let meta = db.get_assignment_external_metadata(ca.id)?;
        assignment_candidates.push(CanvasAssignmentCandidate {
            id: ca.id,
            name: ca.name.clone(),
            external_tool_url: meta.and_then(|m| m.external_tool_url),
            external_assignment_id: None,
        });
        assignment_name_by_id.insert(ca.id, ca.name.clone());
    }

    let submissions = db.list_external_submissions_for_reconciliation(course_id)?;
    let mut old_parent_dirs: Vec<PathBuf> = Vec::new();

    for sub in submissions {
        let course_changed = sub.course_id != Some(course_id);

        // Never overwrite an already-assigned Canvas `assignment_id`.
        let newly_matched_aid = if sub.assignment_id.is_some() || assignment_candidates.is_empty() {
            None
        } else {
            match_assignment_with_external_id(
                sub.external_assignment_id.as_deref(),
                sub.source_url.as_deref(),
                &sub.title,
                &assignment_candidates,
            )
            .map(|(aid, _)| aid)
        };

        let effective_assignment_id = sub.assignment_id.or(newly_matched_aid);
        let effective_assignment_name = effective_assignment_id
            .and_then(|aid| assignment_name_by_id.get(&aid))
            .map(String::as_str);

        let mut any_file_relocated = false;
        let mut final_feedback_rel = sub.feedback_md_path.clone();

        // 1. Relocate `feedback_md_path` (e.g. `Gradescope Feedback.md`)
        if let (Some(root), Some(ref current_fb_rel)) = (vault_root, &sub.feedback_md_path) {
            let desired_fb_rel = external_submission_feedback_path(
                settings.layout_preset,
                Some(&settings.layout_template),
                cinfo,
                None,
                effective_assignment_name,
                Some(&sub.title),
                &sub.platform,
            );
            match relocate_vault_file_safely(root, current_fb_rel, &desired_fb_rel, &sub.id) {
                Ok(RelocateOutcome::Moved {
                    final_rel,
                    old_parent,
                }) => {
                    final_feedback_rel = Some(final_rel);
                    any_file_relocated = true;
                    outcome.files_relocated += 1;
                    if let Some(p) = old_parent {
                        old_parent_dirs.push(p);
                    }
                }
                Ok(RelocateOutcome::AlreadyAtDest(rel)) => {
                    if sub.feedback_md_path.as_deref() != Some(rel.as_str()) {
                        final_feedback_rel = Some(rel);
                        any_file_relocated = true;
                    }
                }
                Ok(RelocateOutcome::Unchanged) => {}
                Ok(RelocateOutcome::SourceMissing) => {
                    outcome.warnings.push(format!(
                        "Reconciliation skipped missing feedback file `{current_fb_rel}`"
                    ));
                }
                Err(err) => {
                    outcome.warnings.push(format!(
                        "Reconciliation failed relocating `{current_fb_rel}`: {err}"
                    ));
                }
            }
        }

        // 2. Persist submission `course_id`, `assignment_id`, and relocated `feedback_md_path`
        let feedback_path_changed = final_feedback_rel != sub.feedback_md_path;
        if course_changed || newly_matched_aid.is_some() || feedback_path_changed {
            db.update_external_submission_reconciliation(
                &sub.id,
                course_id,
                effective_assignment_id,
                final_feedback_rel.as_deref(),
            )?;
            if course_changed {
                outcome.submissions_backfilled += 1;
            }
            if newly_matched_aid.is_some() {
                outcome.assignments_matched += 1;
            }
        }

        // 3. Relocate individual `external_submission_files` and update SQLite + FTS5
        for file in &sub.files {
            let file_course_changed = file.course_id != Some(course_id);
            let mut final_file_rel = file.local_path.clone();
            let mut this_file_relocated = false;

            if let (Some(root), Some(ref current_rel)) = (vault_root, &file.local_path) {
                let desired_rel = external_submission_file_path(
                    settings.layout_preset,
                    Some(&settings.layout_template),
                    cinfo,
                    None,
                    effective_assignment_name,
                    Some(&sub.title),
                    &sub.platform,
                    &file.filename,
                );
                match relocate_vault_file_safely(root, current_rel, &desired_rel, &file.id) {
                    Ok(RelocateOutcome::Moved {
                        final_rel,
                        old_parent,
                    }) => {
                        db.update_external_submission_file_reconciliation(
                            &file.id, course_id, &final_rel,
                        )?;
                        final_file_rel = Some(final_rel);
                        this_file_relocated = true;
                        any_file_relocated = true;
                        outcome.files_relocated += 1;
                        if let Some(p) = old_parent {
                            old_parent_dirs.push(p);
                        }
                    }
                    Ok(RelocateOutcome::AlreadyAtDest(rel)) => {
                        if file.local_path.as_deref() != Some(rel.as_str()) || file_course_changed {
                            db.update_external_submission_file_reconciliation(
                                &file.id, course_id, &rel,
                            )?;
                            final_file_rel = Some(rel);
                            this_file_relocated = true;
                        }
                    }
                    Ok(RelocateOutcome::Unchanged) => {
                        if file_course_changed {
                            if let Some(ref rel) = final_file_rel {
                                db.update_external_submission_file_reconciliation(
                                    &file.id, course_id, rel,
                                )?;
                            }
                        }
                    }
                    Ok(RelocateOutcome::SourceMissing) => {
                        outcome.warnings.push(format!(
                            "Reconciliation skipped missing submission file `{current_rel}`"
                        ));
                    }
                    Err(err) => {
                        outcome.warnings.push(format!(
                            "Reconciliation failed relocating `{current_rel}`: {err}"
                        ));
                    }
                }
            }

            if course_changed
                || newly_matched_aid.is_some()
                || file_course_changed
                || this_file_relocated
            {
                if let (Some(root), Some(ref rel)) = (vault_root, &final_file_rel) {
                    if let Ok(abs) = resolve_vault_path(root, rel) {
                        if abs.is_file() {
                            refresh_external_file_fts(
                                db,
                                course_id,
                                &course_label,
                                &file.id,
                                &format!("{} — {}", sub.title, file.display_name),
                                &abs,
                                &file.content_type,
                            );
                            outcome.fts_refreshed += 1;
                        }
                    }
                }
            }
        }

        // 4. Refresh FTS5 row for feedback Markdown if anything on this submission changed
        if course_changed || newly_matched_aid.is_some() || any_file_relocated {
            if let (Some(root), Some(ref fb_rel)) = (vault_root, &final_feedback_rel) {
                if let Ok(abs) = resolve_vault_path(root, fb_rel) {
                    if let Ok(body) = fs::read_to_string(&abs) {
                        let plat_label = platform_display_folder(&sub.platform);
                        let title = format!("{} — {plat_label} Feedback", sub.title);
                        let _ = upsert_search_document(
                            db,
                            &SearchDocument {
                                entity_kind: SearchEntityKind::Submission,
                                entity_id: format!("external_submission_feedback:{}", sub.id),
                                course_id,
                                course_label: course_label.clone(),
                                title,
                                body,
                            },
                        );
                        outcome.fts_refreshed += 1;
                    }
                }
            }
        }
    }

    // 5. Clean up emptied standalone directories safely inside `vault_root`
    if let Some(root) = vault_root {
        if !old_parent_dirs.is_empty() {
            if let Ok(pruned) = prune_empty_dirs(root, &old_parent_dirs) {
                outcome.pruned_dirs += pruned;
            }
        }
    }

    Ok(())
}

fn refresh_external_file_fts(
    db: &Database,
    course_id: i64,
    course_label: &str,
    file_id: &str,
    title: &str,
    abs_path: &Path,
    content_type: &str,
) {
    let mut extracted = extract_text_from_file(abs_path).ok().flatten();
    if extracted.is_none() {
        if let Ok(bytes) = fs::read(abs_path) {
            extracted = extract_text_from_bytes(&bytes, content_type).ok().flatten();
        }
    }
    let mut parts = vec![title.to_string()];
    if let Some(text) = extracted {
        if !text.trim().is_empty() {
            parts.push(text);
        }
    }
    let _ = upsert_search_document(
        db,
        &SearchDocument {
            entity_kind: SearchEntityKind::Submission,
            entity_id: format!("external_submission_file:{file_id}"),
            course_id,
            course_label: course_label.to_string(),
            title: title.to_string(),
            body: parts.join("\n\n"),
        },
    );
}

#[derive(Debug, PartialEq, Eq)]
enum RelocateOutcome {
    Unchanged,
    AlreadyAtDest(String),
    SourceMissing,
    Moved {
        final_rel: String,
        old_parent: Option<PathBuf>,
    },
}

/// Returns `true` when `a` and `b` refer to the exact same underlying file on disk
/// (crucial on case-insensitive filesystems such as macOS APFS and Windows NTFS so a
/// case-only path difference NEVER deletes the only copy of a file).
fn paths_refer_to_same_file(a: &Path, b: &Path, a_norm: &str, b_norm: &str) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) {
            if ma.dev() == mb.dev() && ma.ino() == mb.ino() {
                return true;
            }
        }
        let _ = (a_norm, b_norm);
        false
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        a_norm.eq_ignore_ascii_case(b_norm)
    }
}

/// Safely relocates a single file inside `vault_root` from `from_rel` to `to_rel`.
///
/// Safety guarantees:
/// - Both paths are sandbox-validated through `resolve_vault_path`.
/// - Detects same-inode / case-only path aliases on APFS/NTFS BEFORE any deletion, performing a
///   two-step temp rename for same-directory case updates and never removing the sole copy.
/// - Uses `fs::create_dir_all` + `fs::rename`, falling back to verified temp-file copy + rename
///   + source removal (NEVER deleting the source file if copy, SHA-256 verification, or rename fails!).
/// - Handles destination collisions cleanly: identical content on distinct inodes deduplicates
///   safely, while distinct content disambiguates the target filename rather than clobbering.
fn relocate_vault_file_safely(
    vault_root: &Path,
    from_rel: &str,
    to_rel: &str,
    collision_key: &str,
) -> LockerResult<RelocateOutcome> {
    let from_norm = normalize_rel_path(from_rel);
    let to_norm = normalize_rel_path(to_rel);
    if from_norm == to_norm {
        return Ok(RelocateOutcome::Unchanged);
    }

    let from_abs = resolve_vault_path(vault_root, &from_norm)?;
    let initial_to_abs = resolve_vault_path(vault_root, &to_norm)?;

    if !from_abs.is_file() {
        if initial_to_abs.is_file() {
            return Ok(RelocateOutcome::AlreadyAtDest(to_norm));
        }
        return Ok(RelocateOutcome::SourceMissing);
    }

    let old_parent = from_abs.parent().map(Path::to_path_buf);

    // Resolve destination collision without clobbering distinct existing files — and NEVER
    // deleting a file that aliases itself on a case-insensitive filesystem (APFS/NTFS)!
    let mut final_rel = to_norm.clone();
    let mut final_to_abs = initial_to_abs;
    if final_to_abs.exists() {
        if paths_refer_to_same_file(&from_abs, &final_to_abs, &from_norm, &final_rel) {
            if let (Some(src_parent), Some(dst_parent)) = (from_abs.parent(), final_to_abs.parent())
            {
                if src_parent == dst_parent {
                    // Same directory, filename differs only in casing (e.g. `graded copy.pdf` ->
                    // `Graded Copy.pdf`): perform a crash-safe 2-step temp rename!
                    let tmp_path = src_parent.join(format!(".locker-case-{}", Uuid::new_v4()));
                    fs::rename(&from_abs, &tmp_path)?;
                    if let Err(err) = fs::rename(&tmp_path, &final_to_abs) {
                        let _ = fs::rename(&tmp_path, &from_abs);
                        return Err(err.into());
                    }
                    return Ok(RelocateOutcome::Moved {
                        final_rel,
                        old_parent: None,
                    });
                }
            }
            // Different parent path segments differing only in casing on a case-insensitive FS:
            // the file already lives at that exact inode; record canonical path without deleting!
            return Ok(RelocateOutcome::AlreadyAtDest(final_rel));
        }

        let same_content = match (sha256_file(&from_abs), sha256_file(&final_to_abs)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if same_content {
            let _ = fs::remove_file(&from_abs);
            return Ok(RelocateOutcome::Moved {
                final_rel,
                old_parent,
            });
        }

        let short_hash: String = hex::encode(Sha256::digest(collision_key.as_bytes()))
            .chars()
            .take(8)
            .collect();
        let (parent_opt, leaf) = match to_norm.rsplit_once('/') {
            Some((p, f)) => (Some(p), f),
            None => (None, to_norm.as_str()),
        };
        let mut attempt = 0u32;
        loop {
            let suffix = if attempt == 0 {
                short_hash.clone()
            } else {
                format!("{short_hash}-{attempt}")
            };
            let disamb = disambiguate_filename(leaf, &suffix);
            let candidate_rel = match parent_opt {
                Some(p) if !p.is_empty() => format!("{p}/{disamb}"),
                _ => disamb,
            };
            let candidate_abs = resolve_vault_path(vault_root, &candidate_rel)?;
            if !candidate_abs.exists() {
                final_rel = candidate_rel;
                final_to_abs = candidate_abs;
                break;
            }
            attempt = attempt.saturating_add(1);
        }
    }

    let to_parent = final_to_abs.parent().ok_or_else(|| {
        LockerError::vault_io(format!(
            "Target relocation path has no parent directory: {}",
            final_to_abs.display()
        ))
    })?;
    fs::create_dir_all(to_parent)?;

    move_file_never_lose_data(&from_abs, &final_to_abs)?;

    Ok(RelocateOutcome::Moved {
        final_rel,
        old_parent,
    })
}

/// Moves `src` to `dst` using `fs::rename`, with a crash-safe copy + SHA-256 verify + atomic
/// temp rename fallback. Never deletes `src` unless `dst` is verified safely in place.
fn move_file_never_lose_data(src: &Path, dst: &Path) -> LockerResult<()> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }

    let parent = dst.parent().ok_or_else(|| {
        LockerError::vault_io(format!("Destination has no parent: {}", dst.display()))
    })?;
    let src_hash = sha256_file(src)?;
    let tmp_path = parent.join(format!(".locker-reloc-{}", Uuid::new_v4()));

    if let Err(err) = fs::copy(src, &tmp_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    // Verify copied bytes match source SHA-256 before swapping into place or touching source!
    let tmp_hash = match sha256_file(&tmp_path) {
        Ok(h) => h,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };
    if tmp_hash != src_hash {
        let _ = fs::remove_file(&tmp_path);
        return Err(LockerError::vault_io(
            "File relocation copy verification failed (SHA-256 mismatch); original preserved",
        ));
    }

    if let Err(err) = fs::rename(&tmp_path, dst) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    // Destination is verified in place — now safe to remove the original source file.
    if let Err(err) = fs::remove_file(src) {
        tracing::warn!(
            src = %src.display(),
            dst = %dst.display(),
            error = %err,
            "Relocated file safely to destination, but failed to clean up original copy"
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        UpsertAssignment, UpsertCourse, UpsertExternalAccount, UpsertExternalCourseLink,
        UpsertExternalSubmission, UpsertExternalSubmissionFile, UpsertInstitution,
    };
    use crate::models::{AuthMethod, CourseSyncStatus, EnrollmentState};
    use crate::search::search_query;
    use crate::vault::fs_ops::atomic_write_str;
    use tempfile::TempDir;

    fn seed_canvas_course(db: &Database, course_id: i64, code: &str, name: &str, term: &str) {
        db.upsert_institution(&UpsertInstitution {
            id: "inst_ns".into(),
            base_url: "https://canvas.northstate.edu".into(),
            display_name: "Northstate University".into(),
            auth_method: AuthMethod::Pat,
            canvas_user_id: Some(1),
            user_name: Some("Alex Rivera".into()),
            user_email: None,
            user_avatar_url: None,
            last_verified_at: None,
        })
        .unwrap();
        db.upsert_course(&UpsertCourse {
            id: course_id,
            institution_id: "inst_ns".into(),
            course_code: code.into(),
            name: name.into(),
            term_id: Some(20251),
            term_name: term.into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec![],
            syllabus_html: None,
            syllabus_md_path: None,
            accent_hue: None,
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: None,
            raw_json: None,
        })
        .unwrap();
    }

    #[test]
    fn manual_course_links_are_never_overwritten_by_reconciliation() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();

        seed_canvas_course(
            &db,
            3100,
            "CS-3100-A",
            "Automata and Complexity",
            "2025 Fall",
        );
        db.upsert_external_account(&UpsertExternalAccount {
            id: "acct_gs".into(),
            platform: "gradescope".into(),
            base_url: "https://www.gradescope.com".into(),
            display_name: "Gradescope".into(),
            auth_method: "sso_cookie".into(),
            external_user_id: Some("u1".into()),
            user_name: None,
            user_email: None,
            metadata_json: None,
            last_verified_at: None,
        })
        .unwrap();

        // Manually pin link to NULL (manual confidence) — reconciliation MUST NOT touch it!
        db.upsert_external_course_link(&UpsertExternalCourseLink {
            id: "link_manual".into(),
            course_id: None,
            external_account_id: "acct_gs".into(),
            platform: "gradescope".into(),
            external_course_id: "701001".into(),
            external_code: Some("CS 3100".into()),
            external_name: "Automata and Complexity".into(),
            external_term: Some("Fall 2025".into()),
            match_confidence: "manual".into(),
            sync_enabled: true,
        })
        .unwrap();

        let outcome = reconcile_external_links_for_course(&db, tmp.path(), 3100).unwrap();
        assert_eq!(outcome.courses_matched, 0);
        let link = db.get_external_course_link("link_manual").unwrap().unwrap();
        assert_eq!(link.course_id, None);
        assert_eq!(link.match_confidence, "manual");
    }

    #[test]
    fn reconciliation_relocates_standalone_files_prunes_dirs_and_refreshes_fts() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();

        db.upsert_external_account(&UpsertExternalAccount {
            id: "acct_gs".into(),
            platform: "gradescope".into(),
            base_url: "https://www.gradescope.com".into(),
            display_name: "Gradescope".into(),
            auth_method: "sso_cookie".into(),
            external_user_id: Some("u1".into()),
            user_name: None,
            user_email: None,
            metadata_json: None,
            last_verified_at: None,
        })
        .unwrap();

        db.upsert_external_course_link(&UpsertExternalCourseLink {
            id: "link_3100".into(),
            course_id: None,
            external_account_id: "acct_gs".into(),
            platform: "gradescope".into(),
            external_course_id: "701001".into(),
            external_code: Some("CS 3100".into()),
            external_name: "Automata and Complexity".into(),
            external_term: Some("Fall 2025".into()),
            match_confidence: "unmatched".into(),
            sync_enabled: true,
        })
        .unwrap();

        let old_fb = "External/Gradescope/Fall 2025/CS 3100 - Automata and Complexity/HW 1/Gradescope Feedback.md";
        let old_code =
            "External/Gradescope/Fall 2025/CS 3100 - Automata and Complexity/HW 1/solution.py";
        atomic_write_str(
            &tmp.path().join(old_fb),
            "# HW 1 Feedback\n\nPumping lemma verified.",
        )
        .unwrap();
        atomic_write_str(
            &tmp.path().join(old_code),
            "def solve_dfa(): return 'quantum_marker_3100'\n",
        )
        .unwrap();

        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "sub_hw1".into(),
            course_id: None,
            assignment_id: None,
            external_course_link_id: Some("link_3100".into()),
            platform: "gradescope".into(),
            external_assignment_id: Some("801001".into()),
            external_submission_id: Some("901001".into()),
            title: "HW 1".into(),
            source_url: None,
            status: Some("graded".into()),
            score: Some(92.0),
            max_score: Some(100.0),
            submitted_at: Some("2025-09-15T20:00:00Z".into()),
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: Some(old_fb.into()),
            synced_at: "2025-09-16T00:00:00Z".into(),
        })
        .unwrap();
        db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
            id: "file_hw1_code".into(),
            external_submission_id: "sub_hw1".into(),
            course_id: None,
            file_role: "code_file".into(),
            display_name: "solution.py".into(),
            filename: "solution.py".into(),
            content_type: "text/x-python".into(),
            size_bytes: 48,
            source_url: None,
            local_path: Some(old_code.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        // Later Canvas course + HW 1 assignment arrive!
        seed_canvas_course(
            &db,
            3100,
            "CS-3100-A",
            "Automata and Complexity",
            "2025 Fall",
        );
        db.upsert_assignment(&UpsertAssignment {
            id: 31001,
            course_id: 3100,
            name: "HW 1".into(),
            html_url: None,
            due_at: None,
            points_possible: Some(100.0),
            submission_types: vec!["external_tool".into()],
            rubric_json: None,
            updated_at: None,
            local_md_path: None,
            snapshot_path: None,
            description_md: None,
        })
        .unwrap();

        let outcome = reconcile_external_links_for_course(&db, tmp.path(), 3100).unwrap();
        assert_eq!(outcome.courses_matched, 1);
        assert_eq!(outcome.submissions_backfilled, 1);
        assert_eq!(outcome.assignments_matched, 1);
        assert_eq!(outcome.files_relocated, 2);
        assert!(outcome.fts_refreshed >= 2);
        assert!(outcome.pruned_dirs >= 1);

        // Old standalone files gone, old standalone tree pruned!
        assert!(!tmp.path().join(old_fb).exists());
        assert!(!tmp.path().join(old_code).exists());
        assert!(!tmp.path().join("External").exists());

        // New canonical Canvas files exist & DB updated!
        let detail = db.get_assignment_detail(31001).unwrap().unwrap();
        assert_eq!(detail.external_submissions.len(), 1);
        let sub = &detail.external_submissions[0];
        let new_fb = sub.feedback_md_path.as_deref().unwrap();
        assert!(new_fb.ends_with("Assignments/HW 1/My Submission/Gradescope Feedback.md"));
        assert!(tmp.path().join(new_fb).is_file());
        let new_code = sub.files[0].local_path.as_deref().unwrap();
        assert!(new_code.ends_with("Assignments/HW 1/My Submission/Gradescope/solution.py"));
        assert!(tmp.path().join(new_code).is_file());

        // FTS5 now points to Canvas course 3100!
        let hits = search_query(&db, "quantum_marker_3100", None).unwrap();
        assert!(hits
            .hits
            .iter()
            .any(|h| h.course_id == 3100 && h.local_path.as_deref() == Some(new_code)));
    }

    #[test]
    fn relocate_vault_file_safely_preserves_data_on_case_only_rename() {
        let tmp = TempDir::new().unwrap();
        let original_bytes = b"%PDF-1.5\nCase-sensitive preservation test payload\n";

        // 1. Same-directory filename case-only rename (`graded copy.pdf` -> `Graded Copy.pdf`)
        let lower_rel = "2025 Fall/CS 3100/My Submission/Gradescope/graded copy.pdf";
        let title_rel = "2025 Fall/CS 3100/My Submission/Gradescope/Graded Copy.pdf";
        crate::vault::fs_ops::atomic_write_bytes(&tmp.path().join(lower_rel), original_bytes)
            .unwrap();

        let outcome =
            relocate_vault_file_safely(tmp.path(), lower_rel, title_rel, "file-case-1").unwrap();
        assert!(
            matches!(
                outcome,
                RelocateOutcome::Moved { .. } | RelocateOutcome::AlreadyAtDest(_)
            ),
            "unexpected outcome for filename case rename: {outcome:?}"
        );
        let read_back = fs::read(tmp.path().join(title_rel))
            .expect("file must NEVER be deleted on case-only rename");
        assert_eq!(read_back, original_bytes);

        // 2. Parent-directory case-only difference (`external/gradescope/hw 1/notes.txt` -> `External/Gradescope/HW 1/notes.txt`)
        let lower_dir_rel = "external/gradescope/hw 1/notes.txt";
        let upper_dir_rel = "External/Gradescope/HW 1/notes.txt";
        let notes_bytes = b"Important standalone feedback notes\n";
        crate::vault::fs_ops::atomic_write_bytes(&tmp.path().join(lower_dir_rel), notes_bytes)
            .unwrap();

        let dir_outcome =
            relocate_vault_file_safely(tmp.path(), lower_dir_rel, upper_dir_rel, "file-case-2")
                .unwrap();
        assert!(
            matches!(
                dir_outcome,
                RelocateOutcome::Moved { .. } | RelocateOutcome::AlreadyAtDest(_)
            ),
            "unexpected outcome for dir case alias: {dir_outcome:?}"
        );
        let notes_back = fs::read(tmp.path().join(upper_dir_rel))
            .expect("file must NEVER be deleted on directory case alias");
        assert_eq!(notes_back, notes_bytes);
    }

    #[test]
    fn manual_unlink_to_standalone_is_preserved_across_reconciliation() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();

        seed_canvas_course(
            &db,
            3100,
            "CS-3100-A",
            "Automata and Complexity",
            "2025 Fall",
        );
        db.upsert_external_account(&UpsertExternalAccount {
            id: "acct_gs".into(),
            platform: "gradescope".into(),
            base_url: "https://www.gradescope.com".into(),
            display_name: "Gradescope".into(),
            auth_method: "sso_cookie".into(),
            external_user_id: Some("u1".into()),
            user_name: None,
            user_email: None,
            metadata_json: None,
            last_verified_at: None,
        })
        .unwrap();

        // 1. Auto-matched course link (`Some(3100)`, `"exact"`) -> user explicitly unlinks to `None`
        db.upsert_external_course_link(&UpsertExternalCourseLink {
            id: "link_unlink_test".into(),
            course_id: Some(3100),
            external_account_id: "acct_gs".into(),
            platform: "gradescope".into(),
            external_course_id: "701001".into(),
            external_code: Some("CS 3100".into()),
            external_name: "Automata and Complexity".into(),
            external_term: Some("Fall 2025".into()),
            match_confidence: "exact".into(),
            sync_enabled: true,
        })
        .unwrap();

        let unlinked = crate::commands::connector_cmds::connector_link_course_inner(
            &db,
            "link_unlink_test",
            None,
            true,
        )
        .unwrap();
        assert_eq!(unlinked.course_id, None);
        assert_eq!(unlinked.match_confidence, "manual");
        assert!(unlinked.sync_enabled);

        // Neither single-course reconciliation nor global reconciliation may re-link it!
        let r1 = reconcile_external_links_for_course(&db, tmp.path(), 3100).unwrap();
        assert_eq!(r1.courses_matched, 0);
        let r2 = reconcile_all_unmatched_links(&db, tmp.path()).unwrap();
        assert_eq!(r2.courses_matched, 0);

        let after = db
            .get_external_course_link("link_unlink_test")
            .unwrap()
            .unwrap();
        assert_eq!(after.course_id, None);
        assert_eq!(after.match_confidence, "manual");

        // 2. Contrast: toggling `sync_enabled` on an `"unmatched"` standalone link preserves
        // `"unmatched"` so automatic reconciliation STILL links it when the Canvas course arrives!
        db.upsert_external_course_link(&UpsertExternalCourseLink {
            id: "link_unmatched_toggle".into(),
            course_id: None,
            external_account_id: "acct_gs".into(),
            platform: "gradescope".into(),
            external_course_id: "701999".into(),
            external_code: Some("CS 3100".into()),
            external_name: "Automata and Complexity".into(),
            external_term: Some("Fall 2025".into()),
            match_confidence: "unmatched".into(),
            sync_enabled: false,
        })
        .unwrap();
        let toggled = crate::commands::connector_cmds::connector_link_course_inner(
            &db,
            "link_unmatched_toggle",
            None,
            true,
        )
        .unwrap();
        assert_eq!(toggled.course_id, None);
        assert_eq!(toggled.match_confidence, "unmatched");
        assert!(toggled.sync_enabled);

        let r3 = reconcile_external_links_for_course(&db, tmp.path(), 3100).unwrap();
        assert_eq!(r3.courses_matched, 1);
        let auto_matched = db
            .get_external_course_link("link_unmatched_toggle")
            .unwrap()
            .unwrap();
        assert_eq!(auto_matched.course_id, Some(3100));
        assert_eq!(auto_matched.match_confidence, "exact");
    }
}
