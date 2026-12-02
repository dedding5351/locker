use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use percent_encoding::{
    percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS, NON_ALPHANUMERIC,
};
use regex::Regex;
use uuid::Uuid;

use crate::db::{Database, TrackedVaultFile};
use crate::error::{LockerError, LockerResult};
use crate::models::{LayoutPreset, PathMove, PostType, ReorganizePlan, ReorganizeResult};
use crate::vault::fs_ops::{atomic_write_str, prune_empty_dirs, resolve_vault_path};
use crate::vault::layout::{
    announcement_path, assignment_prompt_path, compute_course_disambiguators, discussion_path,
    effective_template, external_reading_path, external_submission_feedback_path,
    external_submission_file_path, file_path, normalize_rel_path, page_path, resolve_collision,
    submission_attachment_path, submission_comment_attachment_path, submission_feedback_path,
    syllabus_path, validate_layout_template, CoursePathInfo, ModulePathInfo,
};

/// Percent-encoding set for `locker-asset` URL path segments (matches `db::asset_url_for_relative_path`).
const ASSET_SEGMENT_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Percent-encoding set for rewritten local Markdown relative links.
const MD_LINK_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'(')
    .add(b')')
    .add(b'#')
    .add(b'?')
    .add(b'%')
    .add(b'<')
    .add(b'>');

/// Computes a non-destructive dry-run reorganization plan without modifying disk or database.
pub fn plan_reorganize(
    db: &Database,
    vault_root: &Path,
    preset: LayoutPreset,
    custom_template: Option<&str>,
) -> LockerResult<ReorganizePlan> {
    validate_layout_template(preset, custom_template)?;
    let settings = db.get_vault_settings()?;
    let to_template = effective_template(preset, custom_template).to_string();
    let tracked = db.list_all_tracked_vault_files()?;
    let owners = db.list_course_root_owners()?;
    let course_disambiguators =
        compute_course_disambiguators(&owners, preset, Some(&to_template), false);

    let mut used_paths_lower: HashSet<String> = HashSet::new();
    let mut moves = Vec::new();
    let mut warnings = Vec::new();
    let mut unchanged_files = 0usize;

    for item in &tracked {
        let from_norm = normalize_rel_path(&item.current_path);
        let disambiguator = course_disambiguators
            .get(&item.course_id)
            .map(String::as_str);
        let desired = compute_desired_path(item, preset, Some(&to_template), disambiguator);
        let short_id = short_collision_id(&item.entity_id);
        let to_norm = resolve_collision(&desired, &mut used_paths_lower, &short_id);

        let from_abs = resolve_vault_path(vault_root, &from_norm);
        match from_abs {
            Ok(abs) if abs.is_file() => {
                if from_norm == to_norm {
                    unchanged_files += 1;
                } else {
                    moves.push(PathMove {
                        entity_kind: item.entity_kind.clone(),
                        entity_id: item.entity_id.clone(),
                        from_path: from_norm,
                        to_path: to_norm,
                    });
                }
            }
            Ok(_) => {
                warnings.push(format!("Skipped missing file on disk: {from_norm}"));
            }
            Err(err) => {
                warnings.push(format!("Skipped unsafe path `{from_norm}`: {err}"));
            }
        }
    }

    let total_files = moves.len() + unchanged_files;

    Ok(ReorganizePlan {
        from_preset: settings.layout_preset,
        to_preset: preset,
        to_template,
        moves,
        total_files,
        unchanged_files,
        warnings,
    })
}

/// Executes a vault reorganization:
/// 1. Atomically stages and moves files on disk (safely handling swaps/cycles)
/// 2. Updates all tracked `local_path` columns + layout settings in a single SQLite transaction
/// 3. Rewrites relative Markdown links inside affected `.md` files so local links never break
/// 4. Prunes emptied old directories inside the vault
pub fn execute_reorganize(
    db: &Database,
    vault_root: &Path,
    preset: LayoutPreset,
    custom_template: Option<&str>,
) -> LockerResult<ReorganizeResult> {
    let plan = plan_reorganize(db, vault_root, preset, custom_template)?;
    let tracked = db.list_all_tracked_vault_files()?;
    let mut warnings = plan.warnings.clone();

    if plan.moves.is_empty() {
        // Still persist updated layout settings if user switched preset on an empty vault
        db.apply_vault_path_moves(&[], preset, &plan.to_template)?;
        return Ok(ReorganizeResult {
            moved_files: 0,
            pruned_dirs: 0,
            rewritten_markdown_files: 0,
            warnings,
        });
    }

    // Validate all source and destination paths upfront before moving a single byte
    let mut validated_pairs: Vec<(&PathMove, PathBuf, PathBuf)> =
        Vec::with_capacity(plan.moves.len());
    let source_set_lower: HashSet<String> = plan
        .moves
        .iter()
        .map(|m| m.from_path.to_ascii_lowercase())
        .collect();

    for mv in &plan.moves {
        let from_abs = resolve_vault_path(vault_root, &mv.from_path)?;
        let to_abs = resolve_vault_path(vault_root, &mv.to_path)?;
        if !from_abs.is_file() {
            warnings.push(format!("Source disappeared before move: {}", mv.from_path));
            continue;
        }
        // Check for an untracked file occupying the destination that is not itself being moved
        if to_abs.exists() && !source_set_lower.contains(&mv.to_path.to_ascii_lowercase()) {
            return Err(LockerError::vault_io(format!(
                "Destination already exists and is untracked: {}",
                mv.to_path
            )));
        }
        validated_pairs.push((mv, from_abs, to_abs));
    }

    // Two-phase move via temporary staging directory under `.locker/` to safely handle swaps/cycles
    let staging_dir = vault_root
        .join(".locker")
        .join(format!(".reorg-staging-{}", Uuid::new_v4()));
    fs::create_dir_all(&staging_dir)?;

    let mut staged: Vec<(PathBuf, PathBuf, PathBuf, PathMove)> =
        Vec::with_capacity(validated_pairs.len());

    // Phase 1: Move sources -> staging
    for (idx, (mv, from_abs, to_abs)) in validated_pairs.into_iter().enumerate() {
        let staged_path = staging_dir.join(format!("{idx:06}.item"));
        if let Err(err) = move_file_resilient(&from_abs, &staged_path) {
            rollback_staged(&staged);
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(LockerError::vault_io(format!(
                "Failed staging `{}` during reorganize",
                mv.from_path
            ))
            .with_details(err.to_string()));
        }
        staged.push((staged_path, from_abs, to_abs, mv.clone()));
    }

    // Phase 2: Move staging -> final destinations
    let mut completed: Vec<(PathBuf, PathBuf, PathMove)> = Vec::with_capacity(staged.len());
    let mut old_parent_dirs: Vec<PathBuf> = Vec::with_capacity(staged.len());

    for idx in 0..staged.len() {
        let (staged_path, from_abs, to_abs, mv) = &staged[idx];
        if let Some(parent) = to_abs.parent() {
            if let Err(err) = fs::create_dir_all(parent) {
                rollback_completed(&completed);
                rollback_staged(&staged[idx..]);
                let _ = fs::remove_dir_all(&staging_dir);
                return Err(LockerError::vault_io(format!(
                    "Failed creating destination directory for `{}`",
                    mv.to_path
                ))
                .with_details(err.to_string()));
            }
        }
        if let Err(err) = move_file_resilient(staged_path, to_abs) {
            rollback_completed(&completed);
            rollback_staged(&staged[idx..]);
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(LockerError::vault_io(format!(
                "Failed moving `{}` to `{}`",
                mv.from_path, mv.to_path
            ))
            .with_details(err.to_string()));
        }
        if let Some(old_parent) = from_abs.parent() {
            old_parent_dirs.push(old_parent.to_path_buf());
        }
        completed.push((from_abs.clone(), to_abs.clone(), mv.clone()));
    }

    let _ = fs::remove_dir_all(&staging_dir);

    let executed_moves: Vec<PathMove> = completed.iter().map(|(_, _, mv)| mv.clone()).collect();
    let moved_files = executed_moves.len();

    // Update SQLite paths + settings atomically in one transaction
    db.apply_vault_path_moves(&executed_moves, preset, &plan.to_template)?;

    // Build complete old_path -> new_path lookup maps (exact + lowercase)
    let mut path_map_exact: HashMap<String, String> = HashMap::new();
    let mut path_map_lower: HashMap<String, String> = HashMap::new();
    for mv in &executed_moves {
        path_map_exact.insert(mv.from_path.clone(), mv.to_path.clone());
        path_map_lower.insert(mv.from_path.to_ascii_lowercase(), mv.to_path.clone());
    }

    // Rewrite relative links (and any locker-asset URLs) inside every tracked `.md` file
    let mut rewritten_markdown_files = 0usize;
    for item in &tracked {
        if !item.is_markdown {
            continue;
        }
        let old_md = normalize_rel_path(&item.current_path);
        let new_md = path_map_exact
            .get(&old_md)
            .cloned()
            .unwrap_or_else(|| old_md.clone());

        let Ok(abs_md) = resolve_vault_path(vault_root, &new_md) else {
            continue;
        };
        if !abs_md.is_file() {
            continue;
        }
        let Ok(original_content) = fs::read_to_string(&abs_md) else {
            continue;
        };

        let rewritten_rel =
            rewrite_markdown_relative_links(&original_content, &old_md, &new_md, &path_map_lower);
        let rewritten = rewrite_html_locker_asset_urls(&rewritten_rel, &path_map_lower);

        if rewritten != original_content {
            atomic_write_str(&abs_md, &rewritten)?;
            rewritten_markdown_files += 1;
        }
    }

    // Sync rewritten Markdown & HTML content back into SQLite (`pages.body_markdown`,
    // `assignments.description_md`, `posts.body_markdown`, `submissions.body_md`, `courses.syllabus_html`)
    db.rewrite_vault_text_columns(
        &tracked,
        &path_map_exact,
        |md, old_md, new_md| {
            let rewritten_rel =
                rewrite_markdown_relative_links(md, old_md, new_md, &path_map_lower);
            rewrite_html_locker_asset_urls(&rewritten_rel, &path_map_lower)
        },
        |html| rewrite_html_locker_asset_urls(html, &path_map_lower),
    )?;

    // Rewrite moved `locker-asset://` and `http(s)://locker-asset.localhost/` URLs inside `.locker/snapshots/**/*.html`
    rewrite_snapshot_html_files(vault_root, &path_map_lower)?;

    // Prune now-empty old directories within vault_root
    let pruned_dirs = prune_empty_dirs(vault_root, &old_parent_dirs)?;

    Ok(ReorganizeResult {
        moved_files,
        pruned_dirs,
        rewritten_markdown_files,
        warnings,
    })
}

fn compute_desired_path(
    item: &TrackedVaultFile,
    preset: LayoutPreset,
    custom_template: Option<&str>,
    disambiguator: Option<&str>,
) -> String {
    let course = CoursePathInfo {
        term_name: &item.term_name,
        course_code: &item.course_code,
        course_name: &item.course_name,
        institution_name: Some(&item.institution_name),
        disambiguator,
    };
    let module = item.module_name.as_deref().map(|name| ModulePathInfo {
        position: item.module_position.unwrap_or(1),
        name,
    });

    match item.entity_kind.as_str() {
        "syllabus" => syllabus_path(preset, custom_template, course),
        "page" => page_path(preset, custom_template, course, module, &item.title),
        "file" => file_path(
            preset,
            custom_template,
            course,
            module,
            item.folder_path.as_deref(),
            &item.filename,
        ),
        "assignment" => assignment_prompt_path(
            preset,
            custom_template,
            course,
            module,
            item.assignment_name.as_deref().unwrap_or(&item.title),
        ),
        "submission_feedback" => submission_feedback_path(
            preset,
            custom_template,
            course,
            module,
            item.assignment_name.as_deref().unwrap_or(&item.title),
        ),
        "submission_attachment" => submission_attachment_path(
            preset,
            custom_template,
            course,
            module,
            item.assignment_name.as_deref().unwrap_or(&item.title),
            &item.filename,
        ),
        "post" => match item.post_type.unwrap_or(PostType::Discussion) {
            PostType::Announcement => announcement_path(
                preset,
                custom_template,
                course,
                item.posted_at.as_deref(),
                &item.title,
            ),
            PostType::Discussion => {
                discussion_path(preset, custom_template, course, module, &item.title)
            }
        },
        "linked_resource" => {
            external_reading_path(preset, custom_template, course, module, &item.filename)
        }
        "submission_comment_attachment" => submission_comment_attachment_path(
            preset,
            custom_template,
            course,
            module,
            item.assignment_name.as_deref().unwrap_or(&item.title),
            &item.filename,
        ),
        "external_submission_feedback" => external_submission_feedback_path(
            preset,
            custom_template,
            course,
            module,
            item.assignment_name.as_deref(),
            Some(&item.title),
            item.platform.as_deref().unwrap_or("external"),
        ),
        "external_submission_file" => external_submission_file_path(
            preset,
            custom_template,
            course,
            module,
            item.assignment_name.as_deref(),
            Some(&item.title),
            item.platform.as_deref().unwrap_or("external"),
            &item.filename,
        ),
        _ => item.current_path.clone(),
    }
}

fn short_collision_id(entity_id: &str) -> String {
    let cleaned: String = entity_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    if cleaned.is_empty() {
        "dup".to_string()
    } else {
        cleaned
    }
}

fn move_file_resilient(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Fallback for cross-device / case-only renames
            fs::copy(from, to)?;
            fs::remove_file(from)?;
            Ok(())
        }
    }
}

fn rollback_staged(staged: &[(PathBuf, PathBuf, PathBuf, PathMove)]) {
    for (staged_path, from_abs, _, _) in staged.iter().rev() {
        if staged_path.exists() {
            if let Some(parent) = from_abs.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = move_file_resilient(staged_path, from_abs);
        }
    }
}

fn rollback_completed(completed: &[(PathBuf, PathBuf, PathMove)]) {
    for (from_abs, to_abs, _) in completed.iter().rev() {
        if to_abs.exists() {
            if let Some(parent) = from_abs.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = move_file_resilient(to_abs, from_abs);
        }
    }
}

/// Rewrites relative local Markdown links `[text](path)` and `![alt](path)` inside `content`
/// when files have moved from `old_md_path` / `old_to_new_lower` to `new_md_path` / new paths.
/// Preserves fenced code blocks, external URLs, anchors, and query/fragment suffixes.
pub fn rewrite_markdown_relative_links(
    content: &str,
    old_md_path: &str,
    new_md_path: &str,
    old_to_new_lower: &HashMap<String, String>,
) -> String {
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    let re = LINK_RE.get_or_init(|| {
        Regex::new(r#"(!?\[[^\]]*\]\()([^)\r\n]+)(\))"#).expect("valid markdown link regex")
    });

    let old_dir = parent_dir_rel(old_md_path);
    let new_dir = parent_dir_rel(new_md_path);

    let mut out = String::with_capacity(content.len());
    let mut in_fence = false;
    let mut fence_marker: Option<char> = None;

    for segment in content.split_inclusive('\n') {
        let trimmed = segment.trim_start();
        if let Some(first) = trimmed.chars().next() {
            if (first == '`' && trimmed.starts_with("```"))
                || (first == '~' && trimmed.starts_with("~~~"))
            {
                if !in_fence {
                    in_fence = true;
                    fence_marker = Some(first);
                } else if fence_marker == Some(first) {
                    in_fence = false;
                    fence_marker = None;
                }
                out.push_str(segment);
                continue;
            }
        }

        if in_fence {
            out.push_str(segment);
            continue;
        }

        let replaced_line = re.replace_all(segment, |caps: &regex::Captures<'_>| {
            let prefix = &caps[1];
            let raw_dest = &caps[2];
            let suffix = &caps[3];

            match rewrite_single_destination(raw_dest, &old_dir, &new_dir, old_to_new_lower) {
                Some(updated) => format!("{prefix}{updated}{suffix}"),
                None => caps[0].to_string(),
            }
        });
        out.push_str(&replaced_line);
    }

    out
}

fn rewrite_single_destination(
    raw_dest: &str,
    old_dir: &str,
    new_dir: &str,
    old_to_new_lower: &HashMap<String, String>,
) -> Option<String> {
    let trimmed = raw_dest.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Separate optional Markdown link title (e.g. `path.pdf "Title"`)
    let (target_part, title_suffix, angle_wrapped) = split_md_dest_and_title(trimmed);

    // Skip external schemes, protocol-relative URLs, anchors, and absolute paths
    let lower = target_part.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
        || lower.starts_with("data:")
        || lower.starts_with("javascript:")
        || crate::harvester::html_parser::is_locker_asset_url(&lower)
        || lower.starts_with("locker://")
        || lower.starts_with('#')
        || lower.starts_with('/')
    {
        return None;
    }

    // Separate optional ?query / #fragment
    let (path_only, query_frag) = split_query_and_fragment(target_part);
    if path_only.is_empty() {
        return None;
    }

    let decoded = percent_decode_str(path_only).decode_utf8_lossy();
    let old_resolved = resolve_relative_posix(old_dir, &decoded)?;
    let target_moved = old_to_new_lower.get(&old_resolved.to_ascii_lowercase());

    // If neither the markdown file's folder nor the target moved, leave the link untouched
    if target_moved.is_none() && old_dir == new_dir {
        return None;
    }

    let new_target = target_moved
        .cloned()
        .unwrap_or_else(|| old_resolved.clone());

    let new_rel = compute_relative_posix(new_dir, &new_target);
    let encoded_rel = if angle_wrapped {
        format!("<{new_rel}{query_frag}>")
    } else {
        let encoded_path = encode_md_relative_path(&new_rel);
        format!("{encoded_path}{query_frag}")
    };

    Some(format!("{encoded_rel}{title_suffix}"))
}

fn split_md_dest_and_title(dest: &str) -> (&str, &str, bool) {
    if let Some(rest) = dest.strip_prefix('<') {
        if let Some(close) = rest.find('>') {
            return (&rest[..close], &rest[close + 1..], true);
        }
    }

    // Check for trailing title in quotes: ` ... "title"` or ` ... 'title'`
    if let Some(idx) = dest.find(" \"") {
        if dest.ends_with('"') && idx + 2 < dest.len() {
            return (&dest[..idx], &dest[idx..], false);
        }
    }
    if let Some(idx) = dest.find(" '") {
        if dest.ends_with('\'') && idx + 2 < dest.len() {
            return (&dest[..idx], &dest[idx..], false);
        }
    }

    (dest, "", false)
}

fn split_query_and_fragment(target: &str) -> (&str, &str) {
    let q = target.find('?');
    let f = target.find('#');
    let split_idx = match (q, f) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    match split_idx {
        Some(idx) => (&target[..idx], &target[idx..]),
        None => (target, ""),
    }
}

fn parent_dir_rel(rel_file: &str) -> String {
    match rel_file.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

fn resolve_relative_posix(base_dir: &str, rel_target: &str) -> Option<String> {
    let mut stack: Vec<&str> = base_dir
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();

    let normalized_target = rel_target.replace('\\', "/");
    for seg in normalized_target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            other => stack.push(other),
        }
    }

    if stack.is_empty() {
        None
    } else {
        Some(stack.join("/"))
    }
}

/// Computes a POSIX relative path from `from_dir` (a directory relative to vault root)
/// to `to_file` (a file relative to vault root).
pub fn compute_relative_posix(from_dir: &str, to_file: &str) -> String {
    let from_parts: Vec<&str> = from_dir.split('/').filter(|s| !s.is_empty()).collect();
    let to_parts: Vec<&str> = to_file.split('/').filter(|s| !s.is_empty()).collect();

    let mut common = 0usize;
    while common < from_parts.len()
        && common < to_parts.len().saturating_sub(1)
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }

    let up_count = from_parts.len() - common;
    let mut rel_parts: Vec<String> = Vec::new();
    if up_count == 0 {
        rel_parts.push(".".to_string());
    } else {
        for _ in 0..up_count {
            rel_parts.push("..".to_string());
        }
    }
    for part in &to_parts[common..] {
        rel_parts.push((*part).to_string());
    }

    rel_parts.join("/")
}

fn encode_md_relative_path(rel_path: &str) -> String {
    rel_path
        .split('/')
        .map(|seg| {
            if seg == "." || seg == ".." {
                seg.to_string()
            } else {
                utf8_percent_encode(seg, MD_LINK_ENCODE_SET).to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Rewrites moved `locker-asset://localhost/...`, `http://locker-asset.localhost/...`, and
/// `https://locker-asset.localhost/...` URLs inside HTML (or Markdown) documents so snapshot
/// previews and inline asset references never 404 after vault reorganization.
pub fn rewrite_html_locker_asset_urls(
    content: &str,
    old_to_new_lower: &HashMap<String, String>,
) -> String {
    if old_to_new_lower.is_empty() {
        return content.to_string();
    }
    static ASSET_URL_RE: OnceLock<Regex> = OnceLock::new();
    let re = ASSET_URL_RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(locker-asset://localhost/|https?://locker-asset\.localhost/)([^"'<>()\s?#]+)"#,
        )
        .expect("valid locker-asset URL regex")
    });

    re.replace_all(content, |caps: &regex::Captures<'_>| {
        let origin_prefix = &caps[1];
        let raw_encoded_path = &caps[2];
        let unescaped = raw_encoded_path.replace("&amp;", "&");
        let decoded = percent_decode_str(&unescaped).decode_utf8_lossy();
        let old_norm = normalize_rel_path(&decoded);
        if let Some(new_rel) = old_to_new_lower.get(&old_norm.to_ascii_lowercase()) {
            let encoded_new = encode_asset_relative_path(new_rel);
            format!("{origin_prefix}{encoded_new}")
        } else {
            caps[0].to_string()
        }
    })
    .into_owned()
}

fn encode_asset_relative_path(rel_path: &str) -> String {
    rel_path
        .replace('\\', "/")
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .map(|seg| utf8_percent_encode(seg, ASSET_SEGMENT_ENCODE_SET).to_string())
        .collect::<Vec<_>>()
        .join("/")
}

fn rewrite_snapshot_html_files(
    vault_root: &Path,
    old_to_new_lower: &HashMap<String, String>,
) -> LockerResult<usize> {
    let snapshots_root = vault_root.join(".locker").join("snapshots");
    if !snapshots_root.is_dir() {
        return Ok(0);
    }

    let mut rewritten_count = 0usize;
    let mut stack = vec![snapshots_root];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let is_html = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
                .unwrap_or(false);
            if !is_html {
                continue;
            }
            let Ok(original) = fs::read_to_string(&path) else {
                continue;
            };
            let rewritten = rewrite_html_locker_asset_urls(&original, old_to_new_lower);
            if rewritten != original {
                atomic_write_str(&path, &rewritten)?;
                rewritten_count += 1;
            }
        }
    }

    Ok(rewritten_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        deterministic_institution_id, deterministic_linked_resource_id, UpsertAssignment,
        UpsertContentReference, UpsertCourse, UpsertFile, UpsertInstitution, UpsertLinkedResource,
        UpsertModule, UpsertModuleItem, UpsertPage, UpsertPost, UpsertSubmission,
        UpsertSubmissionAttachment,
    };
    use crate::models::{
        AuthMethod, CourseSyncStatus, EnrollmentState, LinkedResourceStatus, LinkedResourceTier,
    };
    use crate::vault::fs_ops::atomic_write_bytes;
    use tempfile::TempDir;

    #[test]
    fn reorganize_moves_files_prunes_empty_dirs_updates_db_and_rewrites_markdown_links() {
        let vault = TempDir::new().expect("vault temp dir");
        let db = Database::open(vault.path()).expect("open db");

        let inst_id = deterministic_institution_id("https://canvas.university.edu");
        db.upsert_institution(&UpsertInstitution {
            id: inst_id.clone(),
            base_url: "https://canvas.university.edu".into(),
            display_name: "Test Univ".into(),
            auth_method: AuthMethod::Demo,
            canvas_user_id: Some(1),
            user_name: Some("Tester".into()),
            user_email: None,
            user_avatar_url: None,
            last_verified_at: None,
        })
        .unwrap();

        let syllabus_rel = "2025 Fall/CS 101 - Intro to Systems/Syllabus.md";
        db.upsert_course(&UpsertCourse {
            id: 101,
            institution_id: inst_id,
            course_code: "CS 101".into(),
            name: "Intro to Systems".into(),
            term_id: Some(1),
            term_name: "2025 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec![],
            syllabus_html: None,
            syllabus_md_path: Some(syllabus_rel.into()),
            accent_hue: None,
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: None,
            raw_json: None,
        })
        .unwrap();

        let page_rel =
            "2025 Fall/CS 101 - Intro to Systems/Modules/01 - Memory & Pointers/Week 4 Readings.md";
        let pdf_rel = "2025 Fall/CS 101 - Intro to Systems/Files/Lecture 01 Slides.pdf";
        let ext_pdf_rel =
            "2025 Fall/CS 101 - Intro to Systems/Modules/01 - Memory & Pointers/Readings/attention.pdf";
        let article_rel =
            "2025 Fall/CS 101 - Intro to Systems/Modules/01 - Memory & Pointers/Readings/pointers-explained.md";
        let assign_rel =
            "2025 Fall/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Allocator/Assignment.md";
        let sub_att_rel =
            "2025 Fall/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Allocator/My Submission/allocator.c";
        let feedback_rel =
            "2025 Fall/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Allocator/My Submission/Feedback.md";
        let post_rel =
            "2025 Fall/CS 101 - Intro to Systems/Posts/Announcements/2025-09-02 - Welcome.md";

        let ext_pdf_id =
            deterministic_linked_resource_id(101, "https://arxiv.org/pdf/1706.03762.pdf");
        let article_id =
            deterministic_linked_resource_id(101, "https://systems.example.org/pointers-explained");

        db.upsert_page(&UpsertPage {
            id: "101:week-4-readings".into(),
            course_id: 101,
            canvas_page_id: Some(11),
            slug: "week-4-readings".into(),
            title: "Week 4 Readings".into(),
            html_url: None,
            updated_at: None,
            local_md_path: Some(page_rel.into()),
            snapshot_path: None,
            body_markdown: Some("# Week 4 Readings".into()),
            is_front_page: false,
        })
        .unwrap();

        db.upsert_file(&UpsertFile {
            id: 5001,
            course_id: 101,
            folder_path: None,
            display_name: "Lecture 01 Slides.pdf".into(),
            filename: "Lecture 01 Slides.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 128,
            source_url: None,
            canvas_updated_at: None,
            discovered_via: "files_api".into(),
            local_path: Some(pdf_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        db.upsert_linked_resource(&UpsertLinkedResource {
            id: ext_pdf_id.clone(),
            course_id: 101,
            original_url: "https://arxiv.org/pdf/1706.03762.pdf".into(),
            final_url: None,
            title: Some("Attention Paper".into()),
            anchor_text: None,
            tier: LinkedResourceTier::ExternalFile,
            status: LinkedResourceStatus::Downloaded,
            content_type: Some("application/pdf".into()),
            size_bytes: Some(256),
            local_path: Some(ext_pdf_rel.into()),
            snapshot_path: None,
            reading_time_min: None,
            http_status: Some(200),
            error_message: None,
            fetched_at: None,
        })
        .unwrap();

        db.upsert_linked_resource(&UpsertLinkedResource {
            id: article_id.clone(),
            course_id: 101,
            original_url: "https://systems.example.org/pointers-explained".into(),
            final_url: None,
            title: Some("Pointers Explained".into()),
            anchor_text: None,
            tier: LinkedResourceTier::WebArticle,
            status: LinkedResourceStatus::Archived,
            content_type: Some("text/markdown".into()),
            size_bytes: Some(512),
            local_path: Some(article_rel.into()),
            snapshot_path: None,
            reading_time_min: Some(6),
            http_status: Some(200),
            error_message: None,
            fetched_at: None,
        })
        .unwrap();

        db.upsert_content_reference(&UpsertContentReference {
            course_id: 101,
            source_kind: "page".into(),
            source_id: "101:week-4-readings".into(),
            target_kind: "linked_resource".into(),
            target_id: ext_pdf_id.clone(),
            link_label: None,
        })
        .unwrap();
        db.upsert_content_reference(&UpsertContentReference {
            course_id: 101,
            source_kind: "page".into(),
            source_id: "101:week-4-readings".into(),
            target_kind: "linked_resource".into(),
            target_id: article_id.clone(),
            link_label: None,
        })
        .unwrap();

        db.replace_course_modules(
            101,
            &[UpsertModule {
                id: 3001,
                course_id: 101,
                name: "Memory & Pointers".into(),
                position: 1,
                published: true,
            }],
            &[UpsertModuleItem {
                id: 3101,
                module_id: 3001,
                course_id: 101,
                title: "Week 4 Readings".into(),
                item_type: "Page".into(),
                position: 1,
                indent: 0,
                content_id: None,
                page_url: Some("week-4-readings".into()),
                external_url: None,
                linked_resource_id: None,
            }],
        )
        .unwrap();

        db.upsert_assignment(&UpsertAssignment {
            id: 6001,
            course_id: 101,
            name: "HW 01 - Custom Allocator".into(),
            html_url: None,
            due_at: None,
            points_possible: Some(100.0),
            submission_types: vec!["online_upload".into()],
            rubric_json: None,
            updated_at: None,
            local_md_path: Some(assign_rel.into()),
            snapshot_path: None,
            description_md: Some("Build an allocator.".into()),
        })
        .unwrap();

        db.upsert_submission(&UpsertSubmission {
            id: 6101,
            assignment_id: 6001,
            course_id: 101,
            attempt: Some(1),
            workflow_state: Some("graded".into()),
            submission_type: Some("online_upload".into()),
            submitted_at: None,
            graded_at: None,
            score: Some(95.0),
            grade: Some("A".into()),
            late: false,
            missing: false,
            body_html: None,
            body_md: None,
            submitted_url: None,
            rubric_assessment_json: None,
            feedback_md_path: Some(feedback_rel.into()),
        })
        .unwrap();

        db.upsert_submission_attachment(&UpsertSubmissionAttachment {
            id: 6201,
            submission_id: 6101,
            assignment_id: 6001,
            course_id: 101,
            display_name: "allocator.c".into(),
            filename: "allocator.c".into(),
            content_type: "text/x-c".into(),
            size_bytes: 32,
            source_url: None,
            local_path: Some(sub_att_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        db.upsert_post(&UpsertPost {
            id: 8001,
            course_id: 101,
            post_type: PostType::Announcement,
            title: "Welcome".into(),
            author_name: None,
            posted_at: Some("2025-09-02T09:00:00Z".into()),
            html_url: None,
            body_markdown: Some("Hello class".into()),
            local_md_path: Some(post_rel.into()),
            snapshot_path: None,
            reply_count: 0,
        })
        .unwrap();

        // Write actual files on disk under TermCourseCategory
        let page_content = "\
# Week 4 Readings

- Slides: [Lecture 01 Slides](../../Files/Lecture%2001%20Slides.pdf)
- Paper: [Attention Paper](./Readings/attention.pdf#page=2)
- Article: [Pointers Explained](./Readings/pointers-explained.md)
- External: [External Site](https://example.org/docs)

```markdown
[Do Not Rewrite](../../Files/Lecture%2001%20Slides.pdf)
```
";
        atomic_write_str(&vault.path().join(syllabus_rel), "# Syllabus\n").unwrap();
        atomic_write_str(&vault.path().join(page_rel), page_content).unwrap();
        atomic_write_str(&vault.path().join(pdf_rel), "%PDF-1.5 fake").unwrap();
        atomic_write_str(&vault.path().join(ext_pdf_rel), "%PDF-1.5 ext").unwrap();
        atomic_write_str(&vault.path().join(article_rel), "# Pointers Explained\n").unwrap();
        atomic_write_str(&vault.path().join(assign_rel), "# HW 01\n").unwrap();
        atomic_write_str(
            &vault.path().join(sub_att_rel),
            "int main() { return 0; }\n",
        )
        .unwrap();
        atomic_write_str(&vault.path().join(feedback_rel), "# Feedback\n").unwrap();
        atomic_write_str(&vault.path().join(post_rel), "# Welcome\n").unwrap();

        // 1. Dry-run plan to CourseModule must NOT move anything yet
        let plan = plan_reorganize(&db, vault.path(), LayoutPreset::CourseModule, None)
            .expect("plan reorganize");
        assert_eq!(plan.from_preset, LayoutPreset::TermCourseCategory);
        assert_eq!(plan.to_preset, LayoutPreset::CourseModule);
        assert_eq!(plan.moves.len(), 9);
        assert!(vault.path().join(page_rel).is_file());

        // 2. Execute reorganize to CourseModule
        let res = execute_reorganize(&db, vault.path(), LayoutPreset::CourseModule, None)
            .expect("execute reorganize");
        assert_eq!(res.moved_files, 9);
        assert!(res.pruned_dirs > 0);
        assert_eq!(res.rewritten_markdown_files, 1);
        assert!(res.warnings.is_empty());

        // Old `2025 Fall/` tree should be completely pruned!
        assert!(!vault.path().join("2025 Fall").exists());

        // DB paths updated cleanly
        let moved_page = db.get_page_by_id("101:week-4-readings").unwrap().unwrap();
        let moved_pdf = db.get_file(5001).unwrap().unwrap();
        let moved_ext = db.get_linked_resource_by_id(&ext_pdf_id).unwrap().unwrap();
        let moved_art = db.get_linked_resource_by_id(&article_id).unwrap().unwrap();

        let new_page_path = moved_page.local_md_path.as_deref().unwrap();
        let new_pdf_path = moved_pdf.local_path.as_deref().unwrap();
        let new_ext_path = moved_ext.local_path.as_deref().unwrap();
        let new_art_path = moved_art.local_path.as_deref().unwrap();

        assert_eq!(
            new_page_path,
            "CS 101 - Intro to Systems/01 - Memory & Pointers/Week 4 Readings.md"
        );
        assert_eq!(
            new_pdf_path,
            "CS 101 - Intro to Systems/Files/Lecture 01 Slides.pdf"
        );
        assert!(vault.path().join(new_page_path).is_file());
        assert!(vault.path().join(new_pdf_path).is_file());
        assert!(vault.path().join(new_ext_path).is_file());
        assert!(vault.path().join(new_art_path).is_file());

        // Verify rewritten relative Markdown links resolve accurately on disk!
        let updated_md = fs::read_to_string(vault.path().join(new_page_path)).unwrap();
        assert!(
            updated_md.contains("[Lecture 01 Slides](../Files/Lecture%2001%20Slides.pdf)"),
            "expected rewritten relative link to slides, got:\n{updated_md}"
        );
        assert!(updated_md.contains("[Attention Paper](./Readings/attention.pdf#page=2)"));
        assert!(updated_md.contains("[Pointers Explained](./Readings/pointers-explained.md)"));
        assert!(updated_md.contains("[External Site](https://example.org/docs)"));
        assert!(updated_md.contains("[Do Not Rewrite](../../Files/Lecture%2001%20Slides.pdf)"));

        // Verify resolving the rewritten relative link from new_page_path lands on the actual file!
        let new_page_dir = vault
            .path()
            .join(new_page_path)
            .parent()
            .unwrap()
            .to_path_buf();
        assert!(
            new_page_dir
                .join("../Files/Lecture 01 Slides.pdf")
                .canonicalize()
                .unwrap()
                == vault.path().join(new_pdf_path).canonicalize().unwrap()
        );

        // Settings persisted
        assert_eq!(
            db.get_vault_settings().unwrap().layout_preset,
            LayoutPreset::CourseModule
        );

        // Running reorganize again with the same preset is a no-op
        let noop = execute_reorganize(&db, vault.path(), LayoutPreset::CourseModule, None).unwrap();
        assert_eq!(noop.moved_files, 0);

        // Reorganizing again into a Custom template updates paths & links cleanly a second time
        let custom_res = execute_reorganize(
            &db,
            vault.path(),
            LayoutPreset::Custom,
            Some("{term_year}/{course_code}/{category}"),
        )
        .expect("reorganize to custom");
        assert_eq!(custom_res.moved_files, 9);
        assert!(!vault.path().join("CS 101 - Intro to Systems").exists());
        let custom_page = db.get_page_by_id("101:week-4-readings").unwrap().unwrap();
        let custom_page_path = custom_page.local_md_path.as_deref().unwrap();
        assert_eq!(
            custom_page_path,
            "2025/CS 101/Modules/01 - Memory & Pointers/Week 4 Readings.md"
        );
        let custom_md = fs::read_to_string(vault.path().join(custom_page_path)).unwrap();
        assert!(
            custom_md.contains("[Lecture 01 Slides](../../Files/Lecture%2001%20Slides.pdf)"),
            "expected restored relative link under custom layout, got:\n{custom_md}"
        );
    }

    #[test]
    fn reorganize_keeps_colliding_cross_account_courses_separated() {
        let vault = TempDir::new().expect("tempdir");
        let db = Database::open(vault.path()).expect("open db");

        let inst_a = deterministic_institution_id("https://canvas.schoola.edu");
        let inst_b = deterministic_institution_id("https://canvas.schoolb.edu");

        db.upsert_institution(&UpsertInstitution {
            id: inst_a.clone(),
            base_url: "https://canvas.schoola.edu".into(),
            display_name: "School A".into(),
            auth_method: AuthMethod::Pat,
            canvas_user_id: Some(1),
            user_name: Some("Ada".into()),
            user_email: None,
            user_avatar_url: None,
            last_verified_at: Some("2025-10-01T00:00:00Z".into()),
        })
        .unwrap();
        db.upsert_institution(&UpsertInstitution {
            id: inst_b.clone(),
            base_url: "https://canvas.schoolb.edu".into(),
            display_name: "School B".into(),
            auth_method: AuthMethod::Pat,
            canvas_user_id: Some(2),
            user_name: Some("Ada".into()),
            user_email: None,
            user_avatar_url: None,
            last_verified_at: Some("2025-10-01T00:00:00Z".into()),
        })
        .unwrap();

        let cid_a = db.resolve_or_allocate_course_id(&inst_a, 101).unwrap();
        let cid_b = db.resolve_or_allocate_course_id(&inst_b, 101).unwrap();
        assert_ne!(cid_a, cid_b);

        let syl_a = "2025 Fall/CS 101 - Intro to Systems/Syllabus.md";
        let syl_b = "2025 Fall/CS 101 - Intro to Systems (School B)/Syllabus.md";
        let file_a = "2025 Fall/CS 101 - Intro to Systems/Files/Notes.pdf";
        let file_b = "2025 Fall/CS 101 - Intro to Systems (School B)/Files/Notes.pdf";
        atomic_write_str(
            &vault.path().join(syl_a),
            "# School A\n[Notes](./Files/Notes.pdf)\n",
        )
        .unwrap();
        atomic_write_str(
            &vault.path().join(syl_b),
            "# School B\n[Notes](./Files/Notes.pdf)\n",
        )
        .unwrap();
        atomic_write_bytes(&vault.path().join(file_a), b"%PDF-1.4 SCHOOL A").unwrap();
        atomic_write_bytes(&vault.path().join(file_b), b"%PDF-1.4 SCHOOL B").unwrap();

        for (cid, inst_id, syl, fpath, body) in [
            (cid_a, &inst_a, syl_a, file_a, "SCHOOL A"),
            (cid_b, &inst_b, syl_b, file_b, "SCHOOL B"),
        ] {
            db.upsert_course_with_canvas_id(
                &UpsertCourse {
                    id: cid,
                    institution_id: inst_id.clone(),
                    course_code: "CS 101".into(),
                    name: "Intro to Systems".into(),
                    term_id: Some(1),
                    term_name: "2025 Fall".into(),
                    enrollment_state: EnrollmentState::Active,
                    workflow_state: "available".into(),
                    start_at: None,
                    end_at: None,
                    instructor_names: vec![],
                    syllabus_html: Some(format!("<p>{body}</p>")),
                    syllabus_md_path: Some(syl.into()),
                    accent_hue: None,
                    selected_for_sync: true,
                    sync_status: CourseSyncStatus::Synced,
                    last_synced_at: Some("2025-10-01T00:00:00Z".into()),
                    raw_json: None,
                },
                101,
            )
            .unwrap();
            let fid = db.resolve_or_allocate_child_id("file", cid, 5001).unwrap();
            db.upsert_file_with_canvas_id(
                &UpsertFile {
                    id: fid,
                    course_id: cid,
                    folder_path: None,
                    display_name: "Notes.pdf".into(),
                    filename: "Notes.pdf".into(),
                    content_type: "application/pdf".into(),
                    size_bytes: 17,
                    source_url: None,
                    canvas_updated_at: None,
                    discovered_via: "files_api".into(),
                    local_path: Some(fpath.into()),
                    sha256: None,
                    download_status: "downloaded".into(),
                    error_message: None,
                },
                5001,
            )
            .unwrap();
        }

        // Reorganize to CourseModule -> still colliding on `CS 101 - Intro to Systems`, so School B must remain disambiguated!
        let res = execute_reorganize(&db, vault.path(), LayoutPreset::CourseModule, None)
            .expect("multi-account reorganize");
        assert_eq!(res.moved_files, 4);

        let rec_a = db.get_course_record(cid_a).unwrap().unwrap();
        let rec_b = db.get_course_record(cid_b).unwrap().unwrap();
        let new_syl_a = rec_a.syllabus_md_path.as_deref().unwrap();
        let new_syl_b = rec_b.syllabus_md_path.as_deref().unwrap();
        assert_ne!(new_syl_a, new_syl_b);
        assert_eq!(new_syl_a, "CS 101 - Intro to Systems/Syllabus.md");
        assert_eq!(
            new_syl_b,
            "CS 101 - Intro to Systems (School B)/Syllabus.md"
        );
        assert!(fs::read_to_string(vault.path().join(new_syl_a))
            .unwrap()
            .contains("# School A"));
        assert!(fs::read_to_string(vault.path().join(new_syl_b))
            .unwrap()
            .contains("# School B"));

        let files_a = db.list_course_files(cid_a).unwrap();
        let files_b = db.list_course_files(cid_b).unwrap();
        let bytes_a =
            fs::read(vault.path().join(files_a[0].local_path.as_deref().unwrap())).unwrap();
        let bytes_b =
            fs::read(vault.path().join(files_b[0].local_path.as_deref().unwrap())).unwrap();
        assert_eq!(bytes_a, b"%PDF-1.4 SCHOOL A");
        assert_eq!(bytes_b, b"%PDF-1.4 SCHOOL B");
    }

    #[test]
    fn rewrite_html_locker_asset_urls_updates_macos_and_windows_origins_and_preserves_fragments() {
        let mut map = HashMap::new();
        map.insert(
            "2026 fall/cs 101 - intro to systems/modules/01 - memory & pointers/lecture 01 slides.pdf"
                .to_string(),
            "CS 101 - Intro to Systems/01 - Memory & Pointers/Lecture 01 Slides.pdf".to_string(),
        );

        let html = r#"<article>
<a href="locker-asset://localhost/2026%20Fall/CS%20101%20-%20Intro%20to%20Systems/Modules/01%20-%20Memory%20%26%20Pointers/Lecture%2001%20Slides.pdf#page=2">Slides</a>
<a href="http://locker-asset.localhost/2026%20Fall/CS%20101%20-%20Intro%20to%20Systems/Modules/01%20-%20Memory%20%26%20Pointers/Lecture%2001%20Slides.pdf?v=1">Win Slides</a>
<img src="locker-asset://localhost/.locker/blobs/abc123.png" />
</article>"#;

        let rewritten = rewrite_html_locker_asset_urls(html, &map);
        assert!(rewritten.contains(
            r#"href="locker-asset://localhost/CS%20101%20-%20Intro%20to%20Systems/01%20-%20Memory%20%26%20Pointers/Lecture%2001%20Slides.pdf#page=2""#
        ));
        assert!(rewritten.contains(
            r#"href="http://locker-asset.localhost/CS%20101%20-%20Intro%20to%20Systems/01%20-%20Memory%20%26%20Pointers/Lecture%2001%20Slides.pdf?v=1""#
        ));
        assert!(rewritten.contains(r#"src="locker-asset://localhost/.locker/blobs/abc123.png""#));
    }

    #[test]
    fn reorganize_rejects_invalid_custom_templates_before_touching_disk() {
        let vault = TempDir::new().expect("temp vault");
        let db = Database::open(vault.path()).expect("open db");

        for bad in [
            "../../etc/{course_code}/{unknown}",
            "/etc/{course_code}",
            "C:/Users/{course_code}",
            "{course_code}/{unknown_token}",
        ] {
            let err = plan_reorganize(&db, vault.path(), LayoutPreset::Custom, Some(bad))
                .expect_err("invalid template must be rejected");
            assert_eq!(
                err.code(),
                crate::error::LockerErrorCode::InvalidInput,
                "expected InvalidInput for `{bad}`, got {err:?}"
            );
        }
    }
}
