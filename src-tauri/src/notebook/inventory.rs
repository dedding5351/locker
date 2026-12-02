//! Course inventory collector, 5-bucket classifier, high-signal Q&A filter,
//! and deterministic SHA-256 content hasher across Canvas + External Platforms.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::db::Database;
use crate::error::{LockerError, LockerResult};
use crate::models::{
    BucketInventoryCounts, NotebookBucket, NotebookClassQaMode, NotebookContentRecipe,
    NotebookScopeKind, NotebookScopeSelection, SkippedCourseItem, SkippedCourseItemReason,
};
use crate::notebook::converters::{
    cached_sha256_file, canonicalize_youtube_url, classify_file, clean_markdown_body,
    convert_html_to_clean_markdown, convert_ipynb_file_to_markdown, convert_xlsx_file_to_markdown,
    estimate_file_words, estimate_word_count, extension_lower, fast_byte_word_estimate,
    format_code_file_as_markdown, is_code_extension, is_ignored_code_path, preflight_pdf_file,
    FileDisposition, PdfPreflightOutcome,
};
use crate::vault::fs_ops::{resolve_vault_path, sha256_bytes};

/// Controls how aggressively local files are parsed/hashed during inventory collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryMode {
    /// Interactive live planning (`plan_export`): skips disk SHA-256 hashing when the DB has no
    /// hash and uses fast size estimates for huge `.xlsx`/`.ipynb` files (> 4 MiB).
    PlanPreview,
    /// Full materialization & append delta tracking: computes exact content hashes and full
    /// Markdown conversions for every enabled in-scope item.
    FullMaterialize,
}

/// Threshold above which `.xlsx`/`.ipynb` conversion is deferred during `InventoryMode::PlanPreview`.
const PREVIEW_CONVERT_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// Course metadata needed for titles, syllabus framing, and instructor Q&A matching.
#[derive(Debug, Clone)]
pub struct CourseMeta {
    pub id: i64,
    pub course_code: String,
    pub name: String,
    pub term_name: String,
    pub instructor_names: Vec<String>,
    pub syllabus_html: Option<String>,
    pub syllabus_md_path: Option<String>,
}

/// Ordered Canvas module descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    pub id: i64,
    pub position: i64,
    pub name: String,
}

/// Concrete payload backing a single `CourseCandidateItem`.
#[derive(Debug, Clone)]
pub enum CandidatePayload {
    /// Local binary/native file on disk (PDF, PPTX, DOCX, EPUB, CSV, audio, image).
    LocalFile {
        path: PathBuf,
        filename: String,
        rel_path: String,
        mime_type: String,
        size_bytes: u64,
        is_pdf: bool,
        page_count: Option<usize>,
    },
    /// Converted Markdown derived from a local file (`.xlsx`, `.ipynb`, `.html`) or standalone text.
    ConvertedMarkdown {
        markdown: String,
        source_filename: String,
        source_ext: String,
        source_bytes: u64,
    },
    /// Normalized Markdown section destined for a digest (syllabus, page, article, assignment, Q&A, my_work).
    DigestMarkdown {
        markdown: String,
        is_syllabus: bool,
        is_high_signal_qa: bool,
        is_announcement: bool,
        sort_timestamp: Option<String>,
    },
    /// Source code file destined for `Course Code Reference.md`.
    CodeMarkdown {
        rel_path: String,
        language: &'static str,
        markdown: String,
        source_bytes: u64,
    },
    /// Public YouTube or web URL delivered via `webContent`.
    WebUrl { url: String, is_youtube: bool },
}

/// Normalized exportable candidate item collected from SQLite + the local vault.
#[derive(Debug, Clone)]
pub struct CourseCandidateItem {
    pub item_kind: String,
    pub item_id: String,
    pub item_key: String,
    pub title: String,
    pub bucket: NotebookBucket,
    pub module_id: Option<i64>,
    pub module_position: Option<i64>,
    pub module_name: Option<String>,
    pub content_hash: String,
    pub estimated_words: u64,
    pub estimated_bytes: u64,
    pub payload: CandidatePayload,
    pub warnings: Vec<String>,
    pub is_scanned_pdf: bool,
    pub sort_order: (i64, i64, String),
}

/// Full collected and scope/recipe-filtered inventory for a single course.
#[derive(Debug, Clone)]
pub struct CourseInventory {
    pub course: CourseMeta,
    pub modules: Vec<ModuleInfo>,
    pub items: Vec<CourseCandidateItem>,
    pub skipped_items: Vec<SkippedCourseItem>,
    pub bucket_counts: BucketInventoryCounts,
}

#[derive(Debug, Clone)]
struct ModuleRef {
    module_id: i64,
    module_position: i64,
    module_name: String,
    item_position: i64,
}

struct CollectContext<'a> {
    vault_root: &'a Path,
    scope: &'a NotebookScopeSelection,
    recipe: &'a NotebookContentRecipe,
    mode: InventoryMode,
}

struct PageDbRow {
    id: String,
    slug: String,
    title: String,
    updated_at: Option<String>,
    local_md_path: Option<String>,
    body_markdown: Option<String>,
}

struct CanvasFileDbRow {
    id: i64,
    folder_path: Option<String>,
    display_name: String,
    filename: String,
    content_type: String,
    size_bytes: i64,
    local_path: Option<String>,
    sha256_col: Option<String>,
    download_status: String,
}

struct LinkedResourceDbRow {
    id: String,
    original_url: String,
    final_url: Option<String>,
    title_opt: Option<String>,
    anchor_text: Option<String>,
    status: String,
    content_type: Option<String>,
    size_bytes_opt: Option<i64>,
    local_path: Option<String>,
}

struct AssignmentDbRow {
    id: i64,
    name: String,
    due_at: Option<String>,
    points_possible: Option<f64>,
    rubric_json: Option<String>,
    local_md_path: Option<String>,
    description_md: Option<String>,
}

struct PostDbRow {
    id: i64,
    post_type: String,
    title: String,
    author_name: Option<String>,
    posted_at: Option<String>,
    body_markdown: Option<String>,
    local_md_path: Option<String>,
    reply_count: i64,
}

struct SubmissionDbRow {
    sub_id: i64,
    assignment_id: i64,
    assignment_name: String,
    points_possible: Option<f64>,
    workflow_state: Option<String>,
    submitted_at: Option<String>,
    score: Option<f64>,
    grade: Option<String>,
    body_html: Option<String>,
    body_md: Option<String>,
    submitted_url: Option<String>,
    feedback_md_path: Option<String>,
}

struct SubmissionAttachmentDbRow {
    id: i64,
    assignment_id: i64,
    display_name: String,
    filename: String,
    content_type: String,
    size_bytes: i64,
    local_path: Option<String>,
    sha256_col: Option<String>,
    download_status: String,
}

struct ExternalSubmissionDbRow {
    id: String,
    assignment_id: Option<i64>,
    platform: String,
    title: String,
    status: Option<String>,
    score: Option<f64>,
    max_score: Option<f64>,
    submitted_at: Option<String>,
    rubric_json: Option<String>,
    regrades_json: Option<String>,
    feedback_md_path: Option<String>,
}

struct ExternalSubmissionFileDbRow {
    id: String,
    ext_sub_id: String,
    file_role: String,
    display_name: String,
    filename: String,
    content_type: String,
    size_bytes: i64,
    local_path: Option<String>,
    sha256_col: Option<String>,
    download_status: String,
}

type PostRepliesMap = HashMap<i64, Vec<PostReplyRow>>;
type SubmissionCommentsMap = HashMap<i64, Vec<(String, Option<String>, String)>>;

/// Complete SQLite metadata snapshot for a course loaded in a SINGLE short `db.with_conn` call.
/// Holding zero pooled connections during subsequent disk I/O and document pre-flight guarantees
/// we can never exhaust or stall Locker's `r2d2` connection pool.
struct CourseDbSnapshot {
    course: CourseMeta,
    modules: Vec<ModuleInfo>,
    module_map: ModuleMembershipMap,
    assignment_file_ids: HashSet<i64>,
    pages: Vec<PageDbRow>,
    files: Vec<CanvasFileDbRow>,
    linked_resources: Vec<LinkedResourceDbRow>,
    assignments: Vec<AssignmentDbRow>,
    posts: Vec<PostDbRow>,
    replies_by_post: PostRepliesMap,
    submissions: Vec<SubmissionDbRow>,
    comments_by_sub: SubmissionCommentsMap,
    submission_attachments: Vec<SubmissionAttachmentDbRow>,
    submission_comment_attachments: Vec<SubmissionAttachmentDbRow>,
    external_submissions: Vec<ExternalSubmissionDbRow>,
    external_submission_files: Vec<ExternalSubmissionFileDbRow>,
}

/// Collects, classifies, hashes, and filters all exportable items in `course_id`
/// using full materialization mode (exact SHA-256 hashes and full conversions).
pub fn collect_course_inventory(
    db: &Database,
    vault_root: &Path,
    course_id: i64,
    scope: &NotebookScopeSelection,
    recipe: &NotebookContentRecipe,
) -> LockerResult<CourseInventory> {
    collect_course_inventory_with_mode(
        db,
        vault_root,
        course_id,
        scope,
        recipe,
        InventoryMode::FullMaterialize,
    )
}

/// Collects, classifies, and filters all exportable items in `course_id` using the given
/// `InventoryMode`. All SQLite queries finish in one fast checkout before any filesystem I/O runs.
pub fn collect_course_inventory_with_mode(
    db: &Database,
    vault_root: &Path,
    course_id: i64,
    scope: &NotebookScopeSelection,
    recipe: &NotebookContentRecipe,
    mode: InventoryMode,
) -> LockerResult<CourseInventory> {
    // Load all course rows in one sub-millisecond pooled checkout and drop the connection
    // immediately before touching the filesystem or parsing any document.
    let mut snapshot = load_course_db_snapshot(db, course_id)?;

    let ctx = CollectContext {
        vault_root,
        scope,
        recipe,
        mode,
    };

    let mut items: Vec<CourseCandidateItem> = Vec::new();
    let mut skipped_items: Vec<SkippedCourseItem> = Vec::new();
    let mut bucket_counts = BucketInventoryCounts::default();

    // 1. Course Syllabus
    collect_syllabus(&snapshot.course, &ctx, &mut items, &mut bucket_counts);

    // 2. Canvas Pages
    collect_pages(
        snapshot.pages,
        &snapshot.module_map,
        &ctx,
        &mut items,
        &mut skipped_items,
        &mut bucket_counts,
    );

    // 3. Canvas Files
    collect_canvas_files(
        snapshot.files,
        &snapshot.module_map,
        &snapshot.assignment_file_ids,
        &ctx,
        &mut items,
        &mut skipped_items,
        &mut bucket_counts,
    );

    // 4. Deep-Harvested Linked Resources & Public YouTube URLs
    collect_linked_resources(
        snapshot.linked_resources,
        &snapshot.module_map,
        &ctx,
        &mut items,
        &mut skipped_items,
        &mut bucket_counts,
    );

    // 5. Assignments & Rubrics
    collect_assignments(
        snapshot.assignments,
        &snapshot.module_map,
        &ctx,
        &mut items,
        &mut skipped_items,
        &mut bucket_counts,
    );

    // 6. Announcements & Canvas Discussions
    collect_posts(
        snapshot.posts,
        &mut snapshot.replies_by_post,
        &snapshot.course,
        &snapshot.module_map,
        &ctx,
        &mut items,
        &mut skipped_items,
        &mut bucket_counts,
    );

    // 7. Student Canvas Submissions, Attachments & Instructor Comments
    collect_canvas_submissions(
        snapshot.submissions,
        &mut snapshot.comments_by_sub,
        snapshot.submission_attachments,
        snapshot.submission_comment_attachments,
        &snapshot.module_map,
        &ctx,
        &mut items,
        &mut skipped_items,
        &mut bucket_counts,
    );

    // 8. External Platform Submissions & Files (Gradescope, Manual Local Attachments)
    collect_external_submissions(
        snapshot.external_submissions,
        snapshot.external_submission_files,
        &snapshot.module_map,
        &ctx,
        &mut items,
        &mut skipped_items,
        &mut bucket_counts,
    );

    items.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.item_key.cmp(&b.item_key))
    });

    skipped_items.sort_by(|a, b| a.item_key.cmp(&b.item_key));
    skipped_items.dedup_by(|a, b| a.item_key == b.item_key);

    Ok(CourseInventory {
        course: snapshot.course,
        modules: snapshot.modules,
        items,
        skipped_items,
        bucket_counts,
    })
}

fn load_course_db_snapshot(db: &Database, course_id: i64) -> LockerResult<CourseDbSnapshot> {
    db.with_conn(|conn| {
        let course = load_course_meta_conn(conn, course_id)?;
        let modules = load_modules_conn(conn, course_id)?;
        let module_map = build_module_membership_map_conn(conn, course_id, &modules)?;
        let assignment_file_ids = load_assignment_referenced_file_ids_conn(conn, course_id)?;

        let pages = load_pages_conn(conn, course_id)?;
        let files = load_canvas_files_conn(conn, course_id)?;
        let linked_resources = load_linked_resources_conn(conn, course_id)?;
        let assignments = load_assignments_conn(conn, course_id)?;
        let (posts, replies_by_post) = load_posts_conn(conn, course_id)?;
        let (submissions, comments_by_sub, submission_attachments, submission_comment_attachments) =
            load_canvas_submissions_conn(conn, course_id)?;
        let (external_submissions, external_submission_files) =
            load_external_submissions_conn(conn, course_id)?;

        Ok(CourseDbSnapshot {
            course,
            modules,
            module_map,
            assignment_file_ids,
            pages,
            files,
            linked_resources,
            assignments,
            posts,
            replies_by_post,
            submissions,
            comments_by_sub,
            submission_attachments,
            submission_comment_attachments,
            external_submissions,
            external_submission_files,
        })
    })
}

fn load_course_meta_conn(conn: &Connection, course_id: i64) -> LockerResult<CourseMeta> {
    let row = conn
        .query_row(
            "SELECT id, course_code, name, term_name, instructor_names, syllabus_html, syllabus_md_path
             FROM courses
             WHERE id = ?1",
            params![course_id],
            |r| {
                let instr_json: Option<String> = r.get(4)?;
                let instructor_names = instr_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
                    .unwrap_or_default();
                Ok(CourseMeta {
                    id: r.get(0)?,
                    course_code: r.get(1)?,
                    name: r.get(2)?,
                    term_name: r.get(3)?,
                    instructor_names,
                    syllabus_html: r.get(5)?,
                    syllabus_md_path: r.get(6)?,
                })
            },
        )
        .optional()?;
    row.ok_or_else(|| LockerError::invalid_input(format!("Course {course_id} not found")))
}

fn load_modules_conn(conn: &Connection, course_id: i64) -> LockerResult<Vec<ModuleInfo>> {
    let mut stmt = conn.prepare(
        "SELECT id, position, name
         FROM modules
         WHERE course_id = ?1
         ORDER BY position ASC, id ASC",
    )?;
    let rows = stmt
        .query_map(params![course_id], |r| {
            Ok(ModuleInfo {
                id: r.get(0)?,
                position: r.get(1)?,
                name: r.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[derive(Default)]
struct ModuleMembershipMap {
    by_file_id: HashMap<i64, ModuleRef>,
    by_page_slug: HashMap<String, ModuleRef>,
    by_assignment_id: HashMap<i64, ModuleRef>,
    by_post_id: HashMap<i64, ModuleRef>,
    by_linked_resource_id: HashMap<String, ModuleRef>,
}

fn build_module_membership_map_conn(
    conn: &Connection,
    course_id: i64,
    modules: &[ModuleInfo],
) -> LockerResult<ModuleMembershipMap> {
    let mod_lookup: HashMap<i64, &ModuleInfo> = modules.iter().map(|m| (m.id, m)).collect();
    let mut map = ModuleMembershipMap::default();
    let mut by_module_item_id: HashMap<i64, ModuleRef> = HashMap::new();

    let mut stmt = conn.prepare(
        "SELECT id, module_id, item_type, position, content_id, page_url, linked_resource_id
         FROM module_items
         WHERE course_id = ?1
         ORDER BY module_id ASC, position ASC, id ASC",
    )?;
    let rows = stmt.query_map(params![course_id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<i64>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
        ))
    })?;

    for row in rows {
        let (mi_id, mod_id, item_type, item_pos, content_id, page_url, lr_id) = row?;
        let Some(m) = mod_lookup.get(&mod_id) else {
            continue;
        };
        let mref = ModuleRef {
            module_id: m.id,
            module_position: m.position,
            module_name: m.name.clone(),
            item_position: item_pos,
        };
        by_module_item_id.insert(mi_id, mref.clone());

        match item_type.as_str() {
            "File" => {
                if let Some(cid) = content_id {
                    map.by_file_id.entry(cid).or_insert_with(|| mref.clone());
                }
            }
            "Page" => {
                if let Some(ref slug) = page_url {
                    map.by_page_slug
                        .entry(slug.clone())
                        .or_insert_with(|| mref.clone());
                }
            }
            "Assignment" => {
                if let Some(cid) = content_id {
                    map.by_assignment_id
                        .entry(cid)
                        .or_insert_with(|| mref.clone());
                }
            }
            "Discussion" => {
                if let Some(cid) = content_id {
                    map.by_post_id.entry(cid).or_insert_with(|| mref.clone());
                }
            }
            _ => {}
        }

        if let Some(ref lrid) = lr_id {
            map.by_linked_resource_id
                .entry(lrid.clone())
                .or_insert(mref);
        }
    }

    // Propagate module membership across `content_references` (e.g. a Page inside Module 2
    // linking to a Canvas File or deep-harvested Linked Resource).
    let mut ref_stmt = conn.prepare(
        "SELECT source_kind, source_id, target_kind, target_id
         FROM content_references
         WHERE course_id = ?1",
    )?;
    let ref_rows = ref_stmt.query_map(params![course_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;

    for row in ref_rows {
        let (source_kind, source_id, target_kind, target_id) = row?;
        let inherited = match source_kind.as_str() {
            "page" => {
                let slug = source_id
                    .split_once(':')
                    .map(|(_, s)| s)
                    .unwrap_or(source_id.as_str());
                map.by_page_slug.get(slug).cloned()
            }
            "assignment" => source_id
                .parse::<i64>()
                .ok()
                .and_then(|aid| map.by_assignment_id.get(&aid).cloned()),
            "post" => source_id
                .parse::<i64>()
                .ok()
                .and_then(|pid| map.by_post_id.get(&pid).cloned()),
            "module_item" => source_id
                .parse::<i64>()
                .ok()
                .and_then(|mid| by_module_item_id.get(&mid).cloned()),
            _ => None,
        };

        let Some(mref) = inherited else {
            continue;
        };
        match target_kind.as_str() {
            "canvas_file" => {
                if let Ok(fid) = target_id.parse::<i64>() {
                    map.by_file_id.entry(fid).or_insert(mref);
                }
            }
            "linked_resource" => {
                map.by_linked_resource_id.entry(target_id).or_insert(mref);
            }
            _ => {}
        }
    }

    Ok(map)
}

fn load_assignment_referenced_file_ids_conn(
    conn: &Connection,
    course_id: i64,
) -> LockerResult<HashSet<i64>> {
    let mut stmt = conn.prepare(
        "SELECT target_id
         FROM content_references
         WHERE course_id = ?1
           AND source_kind = 'assignment'
           AND target_kind = 'canvas_file'",
    )?;
    let rows = stmt
        .query_map(params![course_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|s| s.parse::<i64>().ok())
        .collect())
}

fn load_pages_conn(conn: &Connection, course_id: i64) -> LockerResult<Vec<PageDbRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, slug, title, updated_at, local_md_path, body_markdown
         FROM pages
         WHERE course_id = ?1
         ORDER BY is_front_page DESC, title ASC, id ASC",
    )?;
    let rows = stmt
        .query_map(params![course_id], |r| {
            Ok(PageDbRow {
                id: r.get(0)?,
                slug: r.get(1)?,
                title: r.get(2)?,
                updated_at: r.get(3)?,
                local_md_path: r.get(4)?,
                body_markdown: r.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn load_canvas_files_conn(conn: &Connection, course_id: i64) -> LockerResult<Vec<CanvasFileDbRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, folder_path, display_name, filename, content_type, size_bytes, local_path, sha256, download_status
         FROM files
         WHERE course_id = ?1
         ORDER BY id ASC",
    )?;
    let rows = stmt
        .query_map(params![course_id], |r| {
            Ok(CanvasFileDbRow {
                id: r.get(0)?,
                folder_path: r.get(1)?,
                display_name: r.get(2)?,
                filename: r.get(3)?,
                content_type: r.get(4)?,
                size_bytes: r.get(5)?,
                local_path: r.get(6)?,
                sha256_col: r.get(7)?,
                download_status: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn load_linked_resources_conn(
    conn: &Connection,
    course_id: i64,
) -> LockerResult<Vec<LinkedResourceDbRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, original_url, final_url, title, anchor_text, status, content_type, size_bytes, local_path
         FROM linked_resources
         WHERE course_id = ?1
         ORDER BY id ASC",
    )?;
    let rows = stmt
        .query_map(params![course_id], |r| {
            Ok(LinkedResourceDbRow {
                id: r.get(0)?,
                original_url: r.get(1)?,
                final_url: r.get(2)?,
                title_opt: r.get(3)?,
                anchor_text: r.get(4)?,
                status: r.get(5)?,
                content_type: r.get(6)?,
                size_bytes_opt: r.get(7)?,
                local_path: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn load_assignments_conn(conn: &Connection, course_id: i64) -> LockerResult<Vec<AssignmentDbRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, due_at, points_possible, rubric_json, local_md_path, description_md
         FROM assignments
         WHERE course_id = ?1
         ORDER BY COALESCE(due_at, '9999') ASC, name ASC, id ASC",
    )?;
    let rows = stmt
        .query_map(params![course_id], |r| {
            Ok(AssignmentDbRow {
                id: r.get(0)?,
                name: r.get(1)?,
                due_at: r.get(2)?,
                points_possible: r.get(3)?,
                rubric_json: r.get(4)?,
                local_md_path: r.get(5)?,
                description_md: r.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn load_posts_conn(
    conn: &Connection,
    course_id: i64,
) -> LockerResult<(Vec<PostDbRow>, PostRepliesMap)> {
    let mut replies_by_post: HashMap<i64, Vec<PostReplyRow>> = HashMap::new();
    {
        let mut rstmt = conn.prepare(
            "SELECT pr.post_id, pr.author_name, pr.created_at, pr.message_md
             FROM post_replies pr
             JOIN posts p ON p.id = pr.post_id
             WHERE p.course_id = ?1
             ORDER BY COALESCE(pr.created_at, '') ASC, pr.id ASC",
        )?;
        let rrows = rstmt.query_map(params![course_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                PostReplyRow {
                    author_name: r.get(1)?,
                    created_at: r.get(2)?,
                    message_md: r.get(3)?,
                },
            ))
        })?;
        for rrow in rrows {
            let (post_id, reply) = rrow?;
            replies_by_post.entry(post_id).or_default().push(reply);
        }
    }

    let mut stmt = conn.prepare(
        "SELECT id, post_type, title, author_name, posted_at, body_markdown, local_md_path, reply_count
         FROM posts
         WHERE course_id = ?1
         ORDER BY COALESCE(posted_at, '') DESC, id DESC",
    )?;
    let posts = stmt
        .query_map(params![course_id], |r| {
            Ok(PostDbRow {
                id: r.get(0)?,
                post_type: r.get(1)?,
                title: r.get(2)?,
                author_name: r.get(3)?,
                posted_at: r.get(4)?,
                body_markdown: r.get(5)?,
                local_md_path: r.get(6)?,
                reply_count: r.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok((posts, replies_by_post))
}

#[allow(clippy::type_complexity)]
fn load_canvas_submissions_conn(
    conn: &Connection,
    course_id: i64,
) -> LockerResult<(
    Vec<SubmissionDbRow>,
    HashMap<i64, Vec<(String, Option<String>, String)>>,
    Vec<SubmissionAttachmentDbRow>,
    Vec<SubmissionAttachmentDbRow>,
)> {
    let mut comments_by_sub: HashMap<i64, Vec<(String, Option<String>, String)>> = HashMap::new();
    {
        let mut cstmt = conn.prepare(
            "SELECT sc.submission_id, sc.author_name, sc.created_at, sc.comment_text
             FROM submission_comments sc
             JOIN submissions s ON s.id = sc.submission_id
             WHERE s.course_id = ?1
             ORDER BY COALESCE(sc.created_at, '') ASC, sc.id ASC",
        )?;
        let crows = cstmt.query_map(params![course_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for crow in crows {
            let (sid, author, created_at, text) = crow?;
            comments_by_sub
                .entry(sid)
                .or_default()
                .push((author, created_at, text));
        }
    }

    let mut stmt = conn.prepare(
        "SELECT s.id, s.assignment_id, a.name, a.points_possible, s.workflow_state,
                s.submitted_at, s.score, s.grade, s.body_html, s.body_md,
                s.submitted_url, s.feedback_md_path
         FROM submissions s
         JOIN assignments a ON a.id = s.assignment_id
         WHERE s.course_id = ?1
         ORDER BY a.name ASC, s.id ASC",
    )?;
    let submissions = stmt
        .query_map(params![course_id], |r| {
            Ok(SubmissionDbRow {
                sub_id: r.get(0)?,
                assignment_id: r.get(1)?,
                assignment_name: r.get(2)?,
                points_possible: r.get(3)?,
                workflow_state: r.get(4)?,
                submitted_at: r.get(5)?,
                score: r.get(6)?,
                grade: r.get(7)?,
                body_html: r.get(8)?,
                body_md: r.get(9)?,
                submitted_url: r.get(10)?,
                feedback_md_path: r.get(11)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut att_stmt = conn.prepare(
        "SELECT id, assignment_id, display_name, filename, content_type, size_bytes, local_path, sha256, download_status
         FROM submission_attachments
         WHERE course_id = ?1
         ORDER BY id ASC",
    )?;
    let submission_attachments = att_stmt
        .query_map(params![course_id], |r| {
            Ok(SubmissionAttachmentDbRow {
                id: r.get(0)?,
                assignment_id: r.get(1)?,
                display_name: r.get(2)?,
                filename: r.get(3)?,
                content_type: r.get(4)?,
                size_bytes: r.get(5)?,
                local_path: r.get(6)?,
                sha256_col: r.get(7)?,
                download_status: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut catt_stmt = conn.prepare(
        "SELECT id, assignment_id, display_name, filename, content_type, size_bytes, local_path, sha256, download_status
         FROM submission_comment_attachments
         WHERE course_id = ?1
         ORDER BY id ASC",
    )?;
    let submission_comment_attachments = catt_stmt
        .query_map(params![course_id], |r| {
            Ok(SubmissionAttachmentDbRow {
                id: r.get(0)?,
                assignment_id: r.get(1)?,
                display_name: r.get(2)?,
                filename: r.get(3)?,
                content_type: r.get(4)?,
                size_bytes: r.get(5)?,
                local_path: r.get(6)?,
                sha256_col: r.get(7)?,
                download_status: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok((
        submissions,
        comments_by_sub,
        submission_attachments,
        submission_comment_attachments,
    ))
}

fn load_external_submissions_conn(
    conn: &Connection,
    course_id: i64,
) -> LockerResult<(
    Vec<ExternalSubmissionDbRow>,
    Vec<ExternalSubmissionFileDbRow>,
)> {
    let mut stmt = conn.prepare(
        "SELECT id, assignment_id, platform, title, status, score, max_score, submitted_at,
                rubric_json, regrades_json, feedback_md_path
         FROM external_submissions
         WHERE course_id = ?1
         ORDER BY title ASC, id ASC",
    )?;
    let external_submissions = stmt
        .query_map(params![course_id], |r| {
            Ok(ExternalSubmissionDbRow {
                id: r.get(0)?,
                assignment_id: r.get(1)?,
                platform: r.get(2)?,
                title: r.get(3)?,
                status: r.get(4)?,
                score: r.get(5)?,
                max_score: r.get(6)?,
                submitted_at: r.get(7)?,
                rubric_json: r.get(8)?,
                regrades_json: r.get(9)?,
                feedback_md_path: r.get(10)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut fstmt = conn.prepare(
        "SELECT id, external_submission_id, file_role, display_name, filename, content_type,
                size_bytes, local_path, sha256, download_status
         FROM external_submission_files
         WHERE course_id = ?1
         ORDER BY id ASC",
    )?;
    let external_submission_files = fstmt
        .query_map(params![course_id], |r| {
            Ok(ExternalSubmissionFileDbRow {
                id: r.get(0)?,
                ext_sub_id: r.get(1)?,
                file_role: r.get(2)?,
                display_name: r.get(3)?,
                filename: r.get(4)?,
                content_type: r.get(5)?,
                size_bytes: r.get(6)?,
                local_path: r.get(7)?,
                sha256_col: r.get(8)?,
                download_status: r.get(9)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok((external_submissions, external_submission_files))
}

fn read_vault_markdown_if_exists(vault_root: &Path, rel_path: Option<&str>) -> Option<String> {
    let rel = rel_path.map(str::trim).filter(|s| !s.is_empty())?;
    let resolved = resolve_vault_path(vault_root, rel).ok()?;
    let raw = fs::read_to_string(resolved).ok()?;
    let cleaned = clean_markdown_body(&raw);
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn collect_syllabus(
    course: &CourseMeta,
    ctx: &CollectContext<'_>,
    out: &mut Vec<CourseCandidateItem>,
    bucket_counts: &mut BucketInventoryCounts,
) {
    let item_id = course.id.to_string();
    let item_key = format!("syllabus:{item_id}");
    if !matches_scope_raw(&item_key, None, ctx.scope) {
        return;
    }

    let body = read_vault_markdown_if_exists(ctx.vault_root, course.syllabus_md_path.as_deref())
        .or_else(|| {
            course
                .syllabus_html
                .as_deref()
                .map(convert_html_to_clean_markdown)
                .filter(|s| !s.is_empty())
        });

    let Some(markdown) = body else {
        return;
    };

    bucket_counts.course_materials_pages += 1;
    if !ctx.recipe.include_course_materials {
        return;
    }

    let content_hash = sha256_bytes(markdown.as_bytes());
    let words = estimate_word_count(&markdown);
    let bytes = markdown.len() as u64;

    out.push(CourseCandidateItem {
        item_kind: "syllabus".to_string(),
        item_id,
        item_key,
        title: "Course Syllabus".to_string(),
        bucket: NotebookBucket::CourseMaterials,
        module_id: None,
        module_position: None,
        module_name: None,
        content_hash,
        estimated_words: words,
        estimated_bytes: bytes,
        payload: CandidatePayload::DigestMarkdown {
            markdown,
            is_syllabus: true,
            is_high_signal_qa: false,
            is_announcement: false,
            sort_timestamp: None,
        },
        warnings: Vec::new(),
        is_scanned_pdf: false,
        sort_order: (0, 0, "syllabus".to_string()),
    });
}

fn collect_pages(
    pages: Vec<PageDbRow>,
    module_map: &ModuleMembershipMap,
    ctx: &CollectContext<'_>,
    out: &mut Vec<CourseCandidateItem>,
    skipped: &mut Vec<SkippedCourseItem>,
    bucket_counts: &mut BucketInventoryCounts,
) {
    for row in pages {
        let PageDbRow {
            id,
            slug,
            title,
            updated_at,
            local_md_path,
            body_markdown,
        } = row;
        let mref = module_map.by_page_slug.get(&slug);
        let module_id = mref.map(|m| m.module_id);
        let item_key = format!("page:{id}");
        if !matches_scope_raw(&item_key, module_id, ctx.scope) {
            continue;
        }

        let body =
            read_vault_markdown_if_exists(ctx.vault_root, local_md_path.as_deref()).or_else(|| {
                body_markdown
                    .as_deref()
                    .map(clean_markdown_body)
                    .filter(|s| !s.is_empty())
            });

        let Some(markdown) = body else {
            if ctx.recipe.include_course_materials {
                skipped.push(SkippedCourseItem {
                    item_key,
                    title,
                    reason: SkippedCourseItemReason::EmptyContent,
                    message: "Page has no readable text content.".to_string(),
                });
            }
            continue;
        };

        bucket_counts.course_materials_pages += 1;
        if !ctx.recipe.include_course_materials {
            continue;
        }

        let content_hash = sha256_bytes(markdown.as_bytes());
        let words = estimate_word_count(&markdown);
        let bytes = markdown.len() as u64;
        let sort_order = (
            mref.map(|m| m.module_position).unwrap_or(i64::MAX / 2),
            mref.map(|m| m.item_position).unwrap_or(i64::MAX / 2),
            title.to_ascii_lowercase(),
        );

        out.push(CourseCandidateItem {
            item_kind: "page".to_string(),
            item_id: id,
            item_key,
            title,
            bucket: NotebookBucket::CourseMaterials,
            module_id,
            module_position: mref.map(|m| m.module_position),
            module_name: mref.map(|m| m.module_name.clone()),
            content_hash,
            estimated_words: words,
            estimated_bytes: bytes,
            payload: CandidatePayload::DigestMarkdown {
                markdown,
                is_syllabus: false,
                is_high_signal_qa: false,
                is_announcement: false,
                sort_timestamp: updated_at,
            },
            warnings: Vec::new(),
            is_scanned_pdf: false,
            sort_order,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_canvas_files(
    files: Vec<CanvasFileDbRow>,
    module_map: &ModuleMembershipMap,
    assignment_file_ids: &HashSet<i64>,
    ctx: &CollectContext<'_>,
    out: &mut Vec<CourseCandidateItem>,
    skipped: &mut Vec<SkippedCourseItem>,
    bucket_counts: &mut BucketInventoryCounts,
) {
    for row in files {
        let CanvasFileDbRow {
            id,
            folder_path,
            display_name,
            filename,
            content_type,
            size_bytes,
            local_path,
            sha256_col,
            download_status,
        } = row;

        let mref = module_map.by_file_id.get(&id);
        let effective_name = if display_name.trim().is_empty() {
            filename.clone()
        } else {
            display_name.clone()
        };
        let ext = extension_lower(&filename);
        let combined_rel = match (&folder_path, &local_path) {
            (_, Some(lp)) if !lp.trim().is_empty() => lp.clone(),
            (Some(fp), _) if !fp.trim().is_empty() => format!("{fp}/{filename}"),
            _ => filename.clone(),
        };

        let bucket = if is_code_extension(&ext) {
            if is_ignored_code_path(&combined_rel) {
                continue;
            }
            NotebookBucket::Code
        } else if assignment_file_ids.contains(&id)
            && !matches!(ext.as_str(), "zip" | "tar" | "gz" | "tgz" | "7z" | "rar")
        {
            NotebookBucket::Assignments
        } else {
            NotebookBucket::CourseMaterials
        };

        let item_id = id.to_string();
        let item_key = format!("file:{item_id}");
        let module_id = mref.map(|m| m.module_id);
        if !matches_scope_raw(&item_key, module_id, ctx.scope) {
            continue;
        }

        if download_status != "downloaded" {
            if bucket_enabled_in_recipe(bucket, ctx.recipe) {
                skipped.push(SkippedCourseItem {
                    item_key,
                    title: effective_name,
                    reason: SkippedCourseItemReason::NotDownloaded,
                    message: "File has not been downloaded to the local vault yet.".to_string(),
                });
            }
            continue;
        }

        ingest_local_file_candidate(
            LocalFileIngestSpec {
                ctx,
                item_kind: "file",
                item_id,
                title: effective_name,
                filename,
                rel_path_opt: local_path,
                display_rel_path: combined_rel,
                content_type: Some(content_type),
                size_bytes: size_bytes.max(0) as u64,
                sha256_col,
                bucket,
                mref,
            },
            out,
            skipped,
            bucket_counts,
        );
    }
}

fn collect_linked_resources(
    linked_resources: Vec<LinkedResourceDbRow>,
    module_map: &ModuleMembershipMap,
    ctx: &CollectContext<'_>,
    out: &mut Vec<CourseCandidateItem>,
    skipped: &mut Vec<SkippedCourseItem>,
    bucket_counts: &mut BucketInventoryCounts,
) {
    for row in linked_resources {
        let LinkedResourceDbRow {
            id,
            original_url,
            final_url,
            title_opt,
            anchor_text,
            status,
            content_type,
            size_bytes_opt,
            local_path,
        } = row;

        let mref = module_map.by_linked_resource_id.get(&id);
        let module_id = mref.map(|m| m.module_id);
        let item_key = format!("linked_resource:{id}");
        if !matches_scope_raw(&item_key, module_id, ctx.scope) {
            continue;
        }

        let best_url = final_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(original_url.as_str());
        let title = title_opt
            .as_deref()
            .or(anchor_text.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(best_url)
            .to_string();

        // 1. Public YouTube URLs pass directly as `webContent` sources (transcript ingested by Gemini).
        if let Some(canonical_yt) = canonicalize_youtube_url(best_url) {
            bucket_counts.course_materials_files += 1;
            if !ctx.recipe.include_course_materials {
                continue;
            }
            let content_hash = sha256_bytes(canonical_yt.as_bytes());
            let sort_order = (
                mref.map(|m| m.module_position).unwrap_or(i64::MAX / 2),
                mref.map(|m| m.item_position).unwrap_or(i64::MAX / 2),
                title.to_ascii_lowercase(),
            );
            out.push(CourseCandidateItem {
                item_kind: "linked_resource".to_string(),
                item_id: id,
                item_key,
                title,
                bucket: NotebookBucket::CourseMaterials,
                module_id,
                module_position: mref.map(|m| m.module_position),
                module_name: mref.map(|m| m.module_name.clone()),
                content_hash,
                estimated_words: 1_500,
                estimated_bytes: canonical_yt.len() as u64,
                payload: CandidatePayload::WebUrl {
                    url: canonical_yt,
                    is_youtube: true,
                },
                warnings: Vec::new(),
                is_scanned_pdf: false,
                sort_order,
            });
            continue;
        }

        // 2. Deep-harvested external files & archived articles on disk.
        if !matches!(
            status.as_str(),
            "downloaded" | "archived" | "manual_attached"
        ) {
            continue;
        }
        let Some(rel_path) = local_path.as_deref().filter(|s| !s.trim().is_empty()) else {
            continue;
        };

        let filename = Path::new(rel_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("resource")
            .to_string();
        let ext = extension_lower(&filename);

        if status == "archived" || matches!(ext.as_str(), "md" | "markdown") {
            if let Some(markdown) = read_vault_markdown_if_exists(ctx.vault_root, Some(rel_path)) {
                bucket_counts.course_materials_pages += 1;
                if !ctx.recipe.include_course_materials {
                    continue;
                }
                let content_hash = sha256_bytes(markdown.as_bytes());
                let words = estimate_word_count(&markdown);
                let bytes = markdown.len() as u64;
                let sort_order = (
                    mref.map(|m| m.module_position).unwrap_or(i64::MAX / 2),
                    mref.map(|m| m.item_position).unwrap_or(i64::MAX / 2),
                    title.to_ascii_lowercase(),
                );
                out.push(CourseCandidateItem {
                    item_kind: "linked_resource".to_string(),
                    item_id: id,
                    item_key,
                    title,
                    bucket: NotebookBucket::CourseMaterials,
                    module_id,
                    module_position: mref.map(|m| m.module_position),
                    module_name: mref.map(|m| m.module_name.clone()),
                    content_hash,
                    estimated_words: words,
                    estimated_bytes: bytes,
                    payload: CandidatePayload::DigestMarkdown {
                        markdown,
                        is_syllabus: false,
                        is_high_signal_qa: false,
                        is_announcement: false,
                        sort_timestamp: None,
                    },
                    warnings: Vec::new(),
                    is_scanned_pdf: false,
                    sort_order,
                });
            }
            continue;
        }

        let bucket = if is_code_extension(&ext) {
            if is_ignored_code_path(rel_path) {
                continue;
            }
            NotebookBucket::Code
        } else {
            NotebookBucket::CourseMaterials
        };

        ingest_local_file_candidate(
            LocalFileIngestSpec {
                ctx,
                item_kind: "linked_resource",
                item_id: id,
                title,
                filename,
                rel_path_opt: Some(rel_path.to_string()),
                display_rel_path: rel_path.to_string(),
                content_type,
                size_bytes: size_bytes_opt.unwrap_or(0).max(0) as u64,
                sha256_col: None,
                bucket,
                mref,
            },
            out,
            skipped,
            bucket_counts,
        );
    }
}

fn collect_assignments(
    assignments: Vec<AssignmentDbRow>,
    module_map: &ModuleMembershipMap,
    ctx: &CollectContext<'_>,
    out: &mut Vec<CourseCandidateItem>,
    skipped: &mut Vec<SkippedCourseItem>,
    bucket_counts: &mut BucketInventoryCounts,
) {
    for row in assignments {
        let AssignmentDbRow {
            id,
            name,
            due_at,
            points_possible,
            rubric_json,
            local_md_path,
            description_md,
        } = row;
        let mref = module_map.by_assignment_id.get(&id);
        let module_id = mref.map(|m| m.module_id);
        let item_id = id.to_string();
        let item_key = format!("assignment:{item_id}");
        if !matches_scope_raw(&item_key, module_id, ctx.scope) {
            continue;
        }

        let prompt_body = read_vault_markdown_if_exists(ctx.vault_root, local_md_path.as_deref())
            .or_else(|| {
                description_md
                    .as_deref()
                    .map(clean_markdown_body)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_default();

        let rubric_md = rubric_json
            .as_deref()
            .and_then(format_rubric_json_as_markdown)
            .unwrap_or_default();

        if prompt_body.is_empty() && rubric_md.is_empty() {
            if ctx.recipe.include_assignments {
                skipped.push(SkippedCourseItem {
                    item_key,
                    title: name,
                    reason: SkippedCourseItemReason::EmptyContent,
                    message: "Assignment has no prompt text or rubric criteria.".to_string(),
                });
            }
            continue;
        }

        bucket_counts.assignments_count += 1;
        if !ctx.recipe.include_assignments {
            continue;
        }

        let mut md = format!("## {name}\n\n");
        let mut meta_parts: Vec<String> = Vec::new();
        if let Some(ref due) = due_at {
            if !due.trim().is_empty() {
                meta_parts.push(format!("**Due:** {}", due.trim()));
            }
        }
        if let Some(pts) = points_possible {
            meta_parts.push(format!("**Points:** {pts}"));
        }
        if !meta_parts.is_empty() {
            md.push_str(&meta_parts.join(" | "));
            md.push_str("\n\n");
        }
        if !prompt_body.is_empty() {
            md.push_str(&prompt_body);
            md.push_str("\n\n");
        }
        if !rubric_md.is_empty() && !prompt_body.contains("### Rubric") {
            md.push_str(&rubric_md);
            md.push('\n');
        }

        let markdown = md.trim().to_string();
        let content_hash = sha256_bytes(markdown.as_bytes());
        let words = estimate_word_count(&markdown);
        let bytes = markdown.len() as u64;
        let sort_order = (
            mref.map(|m| m.module_position).unwrap_or(i64::MAX / 2),
            mref.map(|m| m.item_position).unwrap_or(i64::MAX / 2),
            name.to_ascii_lowercase(),
        );

        out.push(CourseCandidateItem {
            item_kind: "assignment".to_string(),
            item_id,
            item_key,
            title: name,
            bucket: NotebookBucket::Assignments,
            module_id,
            module_position: mref.map(|m| m.module_position),
            module_name: mref.map(|m| m.module_name.clone()),
            content_hash,
            estimated_words: words,
            estimated_bytes: bytes,
            payload: CandidatePayload::DigestMarkdown {
                markdown,
                is_syllabus: false,
                is_high_signal_qa: false,
                is_announcement: false,
                sort_timestamp: due_at,
            },
            warnings: Vec::new(),
            is_scanned_pdf: false,
            sort_order,
        });
    }
}

fn format_rubric_json_as_markdown(raw: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    let arr = val.as_array()?;
    if arr.is_empty() {
        return None;
    }

    let mut out =
        String::from("### Rubric\n\n| Criterion | Points | Details |\n| --- | --- | --- |\n");
    let mut count = 0usize;
    for item in arr {
        let desc = item
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("Criterion")
            .replace('|', "\\|")
            .replace('\n', " ");
        let pts = item
            .get("points")
            .and_then(|v| v.as_f64())
            .map(|p| format!("{p}"))
            .unwrap_or_else(|| "-".to_string());
        let long_desc = item
            .get("longDescription")
            .or_else(|| item.get("long_description"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .replace('|', "\\|")
            .replace('\n', " ");
        out.push_str(&format!("| {desc} | {pts} | {long_desc} |\n"));
        count += 1;
    }

    if count == 0 {
        None
    } else {
        Some(out)
    }
}

struct PostReplyRow {
    author_name: Option<String>,
    created_at: Option<String>,
    message_md: String,
}

#[allow(clippy::too_many_arguments)]
fn collect_posts(
    posts: Vec<PostDbRow>,
    replies_by_post: &mut PostRepliesMap,
    course: &CourseMeta,
    module_map: &ModuleMembershipMap,
    ctx: &CollectContext<'_>,
    out: &mut Vec<CourseCandidateItem>,
    skipped: &mut Vec<SkippedCourseItem>,
    bucket_counts: &mut BucketInventoryCounts,
) {
    for row in posts {
        let PostDbRow {
            id,
            post_type,
            title,
            author_name,
            posted_at,
            body_markdown,
            local_md_path,
            reply_count,
        } = row;

        let mref = module_map.by_post_id.get(&id);
        let module_id = mref.map(|m| m.module_id);
        let item_id = id.to_string();
        let item_key = format!("post:{item_id}");
        if !matches_scope_raw(&item_key, module_id, ctx.scope) {
            continue;
        }

        let raw_disk = local_md_path
            .as_deref()
            .and_then(|rel| resolve_vault_path(ctx.vault_root, rel).ok())
            .and_then(|abs| fs::read_to_string(abs).ok());

        let body = raw_disk
            .as_deref()
            .map(clean_markdown_body)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                body_markdown
                    .as_deref()
                    .map(clean_markdown_body)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_default();

        let replies = replies_by_post.remove(&id).unwrap_or_default();
        if body.is_empty() && replies.is_empty() {
            if ctx.recipe.class_qa_mode != NotebookClassQaMode::Off {
                skipped.push(SkippedCourseItem {
                    item_key,
                    title,
                    reason: SkippedCourseItemReason::EmptyContent,
                    message: "Post has no readable body or replies.".to_string(),
                });
            }
            continue;
        }

        let is_announcement = post_type.eq_ignore_ascii_case("announcement");
        let is_high_signal = evaluate_high_signal_post(
            is_announcement,
            author_name.as_deref(),
            &body,
            raw_disk.as_deref(),
            reply_count,
            &replies,
            &course.instructor_names,
        );

        bucket_counts.class_qa_total_count += 1;
        if is_high_signal {
            bucket_counts.class_qa_high_signal_count += 1;
        }

        let include_this_post = match ctx.recipe.class_qa_mode {
            NotebookClassQaMode::Off => false,
            NotebookClassQaMode::All => true,
            NotebookClassQaMode::HighSignal => is_high_signal,
        };
        if !include_this_post {
            continue;
        }

        let badge = if is_announcement {
            "Announcement"
        } else {
            "Discussion"
        };

        let mut md = format!("## [{badge}] {title}\n\n");
        let mut meta = Vec::new();
        if let Some(ref author) = author_name {
            if !author.trim().is_empty() {
                let tag = if is_instructor_author(author, &course.instructor_names) {
                    format!("{} (Instructor)", author.trim())
                } else {
                    author.trim().to_string()
                };
                meta.push(format!("**Author:** {tag}"));
            }
        }
        if let Some(ref ts) = posted_at {
            if !ts.trim().is_empty() {
                meta.push(format!("**Posted:** {}", ts.trim()));
            }
        }
        if !meta.is_empty() {
            md.push_str(&meta.join(" | "));
            md.push_str("\n\n");
        }
        if !body.is_empty() {
            md.push_str(&body);
            md.push_str("\n\n");
        }
        if !replies.is_empty() {
            md.push_str("### Replies\n\n");
            for reply in &replies {
                let r_author = reply
                    .author_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Participant");
                let instructor_badge = if is_instructor_author(r_author, &course.instructor_names) {
                    " **[Instructor]**"
                } else {
                    ""
                };
                let ts_part = reply
                    .created_at
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|t| format!(" ({})", t.trim()))
                    .unwrap_or_default();
                let r_body = clean_markdown_body(&reply.message_md);
                if !r_body.is_empty() {
                    md.push_str(&format!(
                        "- **{r_author}**{instructor_badge}{ts_part}:\n  {}\n",
                        r_body.replace('\n', "\n  ")
                    ));
                }
            }
        }

        let markdown = md.trim().to_string();
        let content_hash = sha256_bytes(markdown.as_bytes());
        let words = estimate_word_count(&markdown);
        let bytes = markdown.len() as u64;
        let sort_order = (
            if is_announcement { 0 } else { 1 },
            0,
            posted_at.clone().unwrap_or_default(),
        );

        out.push(CourseCandidateItem {
            item_kind: "post".to_string(),
            item_id,
            item_key,
            title,
            bucket: NotebookBucket::ClassQa,
            module_id,
            module_position: mref.map(|m| m.module_position),
            module_name: mref.map(|m| m.module_name.clone()),
            content_hash,
            estimated_words: words,
            estimated_bytes: bytes,
            payload: CandidatePayload::DigestMarkdown {
                markdown,
                is_syllabus: false,
                is_high_signal_qa: is_high_signal,
                is_announcement,
                sort_timestamp: posted_at,
            },
            warnings: Vec::new(),
            is_scanned_pdf: false,
            sort_order,
        });
    }
}

fn evaluate_high_signal_post(
    is_announcement: bool,
    author_name: Option<&str>,
    body: &str,
    raw_disk_with_frontmatter: Option<&str>,
    reply_count: i64,
    replies: &[PostReplyRow],
    instructor_names: &[String],
) -> bool {
    if is_announcement {
        return true;
    }

    // (a) Authored by course instructor / staff
    if let Some(author) = author_name {
        if is_instructor_author(author, instructor_names) {
            return true;
        }
    }

    // (b) Instructor/staff reply or endorsed/pinned markers in frontmatter/body/replies
    if replies.iter().any(|r| {
        r.author_name
            .as_deref()
            .is_some_and(|a| is_instructor_author(a, instructor_names))
            || has_staff_or_endorsed_marker(&r.message_md)
    }) {
        return true;
    }
    if has_staff_or_endorsed_marker(body)
        || raw_disk_with_frontmatter.is_some_and(has_staff_or_endorsed_marker)
    {
        return true;
    }

    // (c) Multi-reply substantive discussion (`reply_count >= 2` and body >= 120 chars)
    let effective_replies = (reply_count.max(0) as usize).max(replies.len());
    effective_replies >= 2 && body.chars().count() >= 120
}

fn is_instructor_author(author: &str, instructor_names: &[String]) -> bool {
    let norm_author = normalize_person_name(author);
    if norm_author.is_empty() {
        return false;
    }
    if norm_author.contains("instructor")
        || norm_author.contains("professor")
        || norm_author.contains("course staff")
        || norm_author.starts_with("prof ")
        || norm_author.starts_with("ta ")
    {
        return true;
    }
    for instr in instructor_names {
        let norm_instr = normalize_person_name(instr);
        if norm_instr.is_empty() {
            continue;
        }
        if norm_author == norm_instr
            || norm_author.contains(&norm_instr)
            || norm_instr.contains(&norm_author)
        {
            return true;
        }
    }
    false
}

fn normalize_person_name(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let stripped = lower
        .trim_start_matches("prof.")
        .trim_start_matches("prof ")
        .trim_start_matches("dr.")
        .trim_start_matches("dr ")
        .trim_start_matches("ta:")
        .trim_start_matches("ta ");
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn has_staff_or_endorsed_marker(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("is_endorsed: true")
        || lower.contains("endorsed: true")
        || lower.contains("is_pinned: true")
        || lower.contains("pinned: true")
        || lower.contains("is_staff: true")
        || lower.contains("[instructor]")
        || lower.contains("[staff]")
        || lower.contains("[ta]")
        || lower.contains("instructor answer")
        || lower.contains("staff answer")
        || lower.contains("endorsed answer")
        || lower.contains("pinned thread")
}

#[allow(clippy::too_many_arguments)]
fn collect_canvas_submissions(
    submissions: Vec<SubmissionDbRow>,
    comments_by_sub: &mut SubmissionCommentsMap,
    submission_attachments: Vec<SubmissionAttachmentDbRow>,
    submission_comment_attachments: Vec<SubmissionAttachmentDbRow>,
    module_map: &ModuleMembershipMap,
    ctx: &CollectContext<'_>,
    out: &mut Vec<CourseCandidateItem>,
    skipped: &mut Vec<SkippedCourseItem>,
    bucket_counts: &mut BucketInventoryCounts,
) {
    for row in submissions {
        let SubmissionDbRow {
            sub_id,
            assignment_id,
            assignment_name,
            points_possible,
            workflow_state,
            submitted_at,
            score,
            grade,
            body_html,
            body_md,
            submitted_url,
            feedback_md_path,
        } = row;

        let mref = module_map.by_assignment_id.get(&assignment_id);
        let module_id = mref.map(|m| m.module_id);
        let item_id = sub_id.to_string();
        let item_key = format!("submission:{item_id}");
        if !matches_scope_raw(&item_key, module_id, ctx.scope) {
            continue;
        }

        let comments = comments_by_sub.remove(&sub_id).unwrap_or_default();

        let text_body = body_md
            .as_deref()
            .map(clean_markdown_body)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                body_html
                    .as_deref()
                    .map(convert_html_to_clean_markdown)
                    .filter(|s| !s.is_empty())
            });
        let feedback_body =
            read_vault_markdown_if_exists(ctx.vault_root, feedback_md_path.as_deref());

        // Skip completely empty unsubmitted rows
        if text_body.is_none()
            && feedback_body.is_none()
            && comments.is_empty()
            && score.is_none()
            && submitted_url.as_deref().unwrap_or("").trim().is_empty()
        {
            continue;
        }

        bucket_counts.my_work_count += 1;
        if !ctx.recipe.include_my_work {
            continue;
        }

        let score_label = format_score_header(score, points_possible, grade.as_deref());
        let mut md = format!("## Student Submission: {assignment_name}");
        if let Some(ref sl) = score_label {
            md.push_str(&format!(" ({sl})"));
        }
        md.push_str("\n\n");

        let mut meta = Vec::new();
        if let Some(ref wf) = workflow_state {
            meta.push(format!("**Status:** {wf}"));
        }
        if let Some(ref sub_at) = submitted_at {
            meta.push(format!("**Submitted:** {sub_at}"));
        }
        if let Some(ref sl) = score_label {
            meta.push(format!("**{sl}**"));
        }
        if !meta.is_empty() {
            md.push_str(&meta.join(" | "));
            md.push_str("\n\n");
        }
        if let Some(ref url) = submitted_url {
            if !url.trim().is_empty() {
                md.push_str(&format!("**Submitted URL:** {}\n\n", url.trim()));
            }
        }
        if let Some(ref body) = text_body {
            md.push_str("### Student Response\n\n");
            md.push_str(body);
            md.push_str("\n\n");
        }
        if let Some(ref fb) = feedback_body {
            md.push_str("### Graded Feedback\n\n");
            md.push_str(fb);
            md.push_str("\n\n");
        } else if !comments.is_empty() {
            md.push_str("### Instructor & Submission Comments\n\n");
            for (author, created_at, text) in &comments {
                let ts = created_at
                    .as_deref()
                    .map(|t| format!(" ({t})"))
                    .unwrap_or_default();
                md.push_str(&format!("- **{author}**{ts}: {}\n", text.trim()));
            }
            md.push('\n');
        }

        let markdown = md.trim().to_string();
        let content_hash = sha256_bytes(markdown.as_bytes());
        let words = estimate_word_count(&markdown);
        let bytes = markdown.len() as u64;

        out.push(CourseCandidateItem {
            item_kind: "submission".to_string(),
            item_id,
            item_key,
            title: format!("My Work: {assignment_name}"),
            bucket: NotebookBucket::MyWork,
            module_id,
            module_position: mref.map(|m| m.module_position),
            module_name: mref.map(|m| m.module_name.clone()),
            content_hash,
            estimated_words: words,
            estimated_bytes: bytes,
            payload: CandidatePayload::DigestMarkdown {
                markdown,
                is_syllabus: false,
                is_high_signal_qa: false,
                is_announcement: false,
                sort_timestamp: submitted_at,
            },
            warnings: Vec::new(),
            is_scanned_pdf: false,
            sort_order: (
                mref.map(|m| m.module_position).unwrap_or(i64::MAX / 2),
                mref.map(|m| m.item_position).unwrap_or(i64::MAX / 2),
                assignment_name.to_ascii_lowercase(),
            ),
        });
    }

    // Canvas submission attachments
    for row in submission_attachments {
        let SubmissionAttachmentDbRow {
            id,
            assignment_id,
            display_name,
            filename,
            content_type,
            size_bytes,
            local_path,
            sha256_col,
            download_status,
        } = row;
        let mref = module_map.by_assignment_id.get(&assignment_id);
        let module_id = mref.map(|m| m.module_id);
        let rel_for_ignore = local_path
            .as_deref()
            .unwrap_or(filename.as_str())
            .to_string();
        let ext = extension_lower(&filename);
        let bucket = if is_code_extension(&ext) {
            if is_ignored_code_path(&rel_for_ignore) {
                continue;
            }
            NotebookBucket::Code
        } else {
            NotebookBucket::MyWork
        };

        let item_id = id.to_string();
        let item_key = format!("submission_attachment:{item_id}");
        if !matches_scope_raw(&item_key, module_id, ctx.scope) {
            continue;
        }
        let title = if display_name.trim().is_empty() {
            filename.clone()
        } else {
            display_name
        };

        if download_status != "downloaded" {
            if bucket_enabled_in_recipe(bucket, ctx.recipe) {
                skipped.push(SkippedCourseItem {
                    item_key,
                    title,
                    reason: SkippedCourseItemReason::NotDownloaded,
                    message: "Submission attachment has not been downloaded yet.".to_string(),
                });
            }
            continue;
        }

        ingest_local_file_candidate(
            LocalFileIngestSpec {
                ctx,
                item_kind: "submission_attachment",
                item_id,
                title,
                filename,
                rel_path_opt: local_path,
                display_rel_path: rel_for_ignore,
                content_type: Some(content_type),
                size_bytes: size_bytes.max(0) as u64,
                sha256_col,
                bucket,
                mref,
            },
            out,
            skipped,
            bucket_counts,
        );
    }

    // Canvas submission comment attachments (instructor annotated PDFs/feedback files)
    for row in submission_comment_attachments {
        let SubmissionAttachmentDbRow {
            id,
            assignment_id,
            display_name,
            filename,
            content_type,
            size_bytes,
            local_path,
            sha256_col,
            download_status,
        } = row;
        if download_status != "downloaded" {
            continue;
        }
        let mref = module_map.by_assignment_id.get(&assignment_id);
        let module_id = mref.map(|m| m.module_id);
        let item_id = format!("comment-{id}");
        let item_key = format!("submission_attachment:{item_id}");
        if !matches_scope_raw(&item_key, module_id, ctx.scope) {
            continue;
        }
        let rel_for_ignore = local_path
            .as_deref()
            .unwrap_or(filename.as_str())
            .to_string();
        let ext = extension_lower(&filename);
        let bucket = if is_code_extension(&ext) {
            if is_ignored_code_path(&rel_for_ignore) {
                continue;
            }
            NotebookBucket::Code
        } else {
            NotebookBucket::MyWork
        };
        let title = if display_name.trim().is_empty() {
            filename.clone()
        } else {
            display_name
        };
        ingest_local_file_candidate(
            LocalFileIngestSpec {
                ctx,
                item_kind: "submission_attachment",
                item_id,
                title,
                filename,
                rel_path_opt: local_path,
                display_rel_path: rel_for_ignore,
                content_type: Some(content_type),
                size_bytes: size_bytes.max(0) as u64,
                sha256_col,
                bucket,
                mref,
            },
            out,
            skipped,
            bucket_counts,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_external_submissions(
    external_submissions: Vec<ExternalSubmissionDbRow>,
    external_submission_files: Vec<ExternalSubmissionFileDbRow>,
    module_map: &ModuleMembershipMap,
    ctx: &CollectContext<'_>,
    out: &mut Vec<CourseCandidateItem>,
    skipped: &mut Vec<SkippedCourseItem>,
    bucket_counts: &mut BucketInventoryCounts,
) {
    let mut assignment_by_ext_sub: HashMap<String, Option<i64>> = HashMap::new();

    for row in external_submissions {
        let ExternalSubmissionDbRow {
            id,
            assignment_id,
            platform,
            title,
            status,
            score,
            max_score,
            submitted_at,
            rubric_json,
            regrades_json,
            feedback_md_path,
        } = row;

        assignment_by_ext_sub.insert(id.clone(), assignment_id);
        let mref = assignment_id.and_then(|aid| module_map.by_assignment_id.get(&aid));
        let module_id = mref.map(|m| m.module_id);
        let item_key = format!("external_submission:{id}");
        if !matches_scope_raw(&item_key, module_id, ctx.scope) {
            continue;
        }

        let feedback_md =
            read_vault_markdown_if_exists(ctx.vault_root, feedback_md_path.as_deref());
        let rubric_summary = rubric_json
            .as_deref()
            .and_then(format_external_json_summary);
        let regrades_summary = regrades_json
            .as_deref()
            .and_then(format_external_json_summary);

        if feedback_md.is_none()
            && rubric_summary.is_none()
            && regrades_summary.is_none()
            && score.is_none()
        {
            continue;
        }

        bucket_counts.my_work_count += 1;
        if !ctx.recipe.include_my_work {
            continue;
        }

        let score_label = format_score_header(score, max_score, None);
        let mut md = format!("## [{platform}] {title}");
        if let Some(ref sl) = score_label {
            md.push_str(&format!(" ({sl})"));
        }
        md.push_str("\n\n");

        let mut meta = Vec::new();
        if let Some(ref st) = status {
            meta.push(format!("**Status:** {st}"));
        }
        if let Some(ref ts) = submitted_at {
            meta.push(format!("**Submitted:** {ts}"));
        }
        if let Some(ref sl) = score_label {
            meta.push(format!("**{sl}**"));
        }
        if !meta.is_empty() {
            md.push_str(&meta.join(" | "));
            md.push_str("\n\n");
        }
        if let Some(ref fb) = feedback_md {
            md.push_str(fb);
            md.push_str("\n\n");
        }
        if let Some(ref rub) = rubric_summary {
            if feedback_md.is_none() {
                md.push_str("### Rubric Breakdown\n\n");
                md.push_str(rub);
                md.push_str("\n\n");
            }
        }
        if let Some(ref reg) = regrades_summary {
            md.push_str("### Regrade History\n\n");
            md.push_str(reg);
            md.push_str("\n\n");
        }

        let markdown = md.trim().to_string();
        let content_hash = sha256_bytes(markdown.as_bytes());
        let words = estimate_word_count(&markdown);
        let bytes = markdown.len() as u64;

        out.push(CourseCandidateItem {
            item_kind: "external_submission".to_string(),
            item_id: id,
            item_key,
            title: format!("{platform}: {title}"),
            bucket: NotebookBucket::MyWork,
            module_id,
            module_position: mref.map(|m| m.module_position),
            module_name: mref.map(|m| m.module_name.clone()),
            content_hash,
            estimated_words: words,
            estimated_bytes: bytes,
            payload: CandidatePayload::DigestMarkdown {
                markdown,
                is_syllabus: false,
                is_high_signal_qa: false,
                is_announcement: false,
                sort_timestamp: submitted_at,
            },
            warnings: Vec::new(),
            is_scanned_pdf: false,
            sort_order: (
                mref.map(|m| m.module_position).unwrap_or(i64::MAX / 2),
                mref.map(|m| m.item_position).unwrap_or(i64::MAX / 2),
                title.to_ascii_lowercase(),
            ),
        });
    }

    // External submission files (Gradescope graded/original PDFs, code archives, manual attachments)
    for row in external_submission_files {
        let ExternalSubmissionFileDbRow {
            id,
            ext_sub_id,
            file_role,
            display_name,
            filename,
            content_type,
            size_bytes,
            local_path,
            sha256_col,
            download_status,
        } = row;

        // Explicitly skip raw autograder log JSON dumps.
        if file_role == "autograder_log" {
            continue;
        }

        let mref = assignment_by_ext_sub
            .get(&ext_sub_id)
            .and_then(|opt| *opt)
            .and_then(|aid| module_map.by_assignment_id.get(&aid));
        let module_id = mref.map(|m| m.module_id);

        let rel_for_ignore = local_path
            .as_deref()
            .unwrap_or(filename.as_str())
            .to_string();
        let ext = extension_lower(&filename);

        let bucket = if file_role == "code_file" || is_code_extension(&ext) {
            if is_ignored_code_path(&rel_for_ignore) {
                continue;
            }
            NotebookBucket::Code
        } else if matches!(
            file_role.as_str(),
            "graded_pdf"
                | "original_pdf"
                | "manual_attachment"
                | "code_archive"
                | "submission_archive"
                | "repo_archive"
        ) {
            NotebookBucket::MyWork
        } else {
            continue;
        };

        let item_key = format!("external_file:{id}");
        if !matches_scope_raw(&item_key, module_id, ctx.scope) {
            continue;
        }
        let title = if display_name.trim().is_empty() {
            filename.clone()
        } else {
            display_name
        };

        if download_status != "downloaded" {
            if bucket_enabled_in_recipe(bucket, ctx.recipe) {
                skipped.push(SkippedCourseItem {
                    item_key,
                    title,
                    reason: SkippedCourseItemReason::NotDownloaded,
                    message: "External submission file has not been downloaded yet.".to_string(),
                });
            }
            continue;
        }

        ingest_local_file_candidate(
            LocalFileIngestSpec {
                ctx,
                item_kind: "external_file",
                item_id: id,
                title,
                filename,
                rel_path_opt: local_path,
                display_rel_path: rel_for_ignore,
                content_type: Some(content_type),
                size_bytes: size_bytes.max(0) as u64,
                sha256_col,
                bucket,
                mref,
            },
            out,
            skipped,
            bucket_counts,
        );
    }
}

fn format_score_header(
    score: Option<f64>,
    max_score: Option<f64>,
    grade: Option<&str>,
) -> Option<String> {
    match (score, max_score, grade.filter(|g| !g.trim().is_empty())) {
        (Some(s), Some(m), Some(g)) => Some(format!("Score: {s}/{m} ({g})")),
        (Some(s), Some(m), None) => Some(format!("Score: {s}/{m}")),
        (Some(s), None, Some(g)) => Some(format!("Score: {s} ({g})")),
        (Some(s), None, None) => Some(format!("Score: {s}")),
        (None, _, Some(g)) => Some(format!("Grade: {g}")),
        (None, _, None) => None,
    }
}

fn format_external_json_summary(raw: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    match val {
        serde_json::Value::Array(items) if !items.is_empty() => {
            let mut lines = Vec::new();
            for item in items {
                if let Some(obj) = item.as_object() {
                    let label = obj
                        .get("description")
                        .or_else(|| obj.get("title"))
                        .or_else(|| obj.get("question"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Item");
                    let pts = obj
                        .get("points")
                        .or_else(|| obj.get("score"))
                        .and_then(|v| v.as_f64())
                        .map(|p| format!(" ({p} pts)"))
                        .unwrap_or_default();
                    let note = obj
                        .get("comment")
                        .or_else(|| obj.get("comments"))
                        .or_else(|| obj.get("response"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(|c| format!(": {}", c.trim()))
                        .unwrap_or_default();
                    lines.push(format!("- {label}{pts}{note}"));
                } else if let Some(s) = item.as_str() {
                    lines.push(format!("- {s}"));
                }
            }
            if lines.is_empty() {
                None
            } else {
                Some(lines.join("\n"))
            }
        }
        serde_json::Value::Object(map) if !map.is_empty() => {
            serde_json::to_string_pretty(&map).ok()
        }
        _ => None,
    }
}

struct LocalFileIngestSpec<'a> {
    ctx: &'a CollectContext<'a>,
    item_kind: &'static str,
    item_id: String,
    title: String,
    filename: String,
    rel_path_opt: Option<String>,
    display_rel_path: String,
    content_type: Option<String>,
    size_bytes: u64,
    sha256_col: Option<String>,
    bucket: NotebookBucket,
    mref: Option<&'a ModuleRef>,
}

fn record_bucket_count(
    bucket_counts: &mut BucketInventoryCounts,
    bucket: NotebookBucket,
    is_course_material_file: bool,
) {
    match bucket {
        NotebookBucket::CourseMaterials => {
            if is_course_material_file {
                bucket_counts.course_materials_files += 1;
            } else {
                bucket_counts.course_materials_pages += 1;
            }
        }
        NotebookBucket::Assignments => bucket_counts.assignments_count += 1,
        NotebookBucket::ClassQa => bucket_counts.class_qa_total_count += 1,
        NotebookBucket::MyWork => bucket_counts.my_work_count += 1,
        NotebookBucket::Code => bucket_counts.code_files_count += 1,
    }
}

fn ingest_local_file_candidate(
    spec: LocalFileIngestSpec<'_>,
    out: &mut Vec<CourseCandidateItem>,
    skipped: &mut Vec<SkippedCourseItem>,
    bucket_counts: &mut BucketInventoryCounts,
) {
    let item_key = format!("{}:{}", spec.item_kind, spec.item_id);
    let module_id = spec.mref.map(|m| m.module_id);

    let abs_path = spec
        .rel_path_opt
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .and_then(|rel| resolve_vault_path(spec.ctx.vault_root, rel).ok())
        .filter(|p| p.is_file());

    let Some(abs_path) = abs_path else {
        if bucket_enabled_in_recipe(spec.bucket, spec.ctx.recipe) {
            skipped.push(SkippedCourseItem {
                item_key,
                title: spec.title,
                reason: SkippedCourseItemReason::NotDownloaded,
                message: "Local file is missing from the vault directory.".to_string(),
            });
        }
        return;
    };

    let actual_size = fs::metadata(&abs_path)
        .map(|m| m.len())
        .unwrap_or(spec.size_bytes);
    let effective_size = if actual_size > 0 {
        actual_size
    } else {
        spec.size_bytes
    };

    let disposition = classify_file(&spec.filename, spec.content_type.as_deref(), effective_size);

    let effective_bucket = match &disposition {
        FileDisposition::ConvertIpynb | FileDisposition::CodeFile { .. } => NotebookBucket::Code,
        _ => spec.bucket,
    };

    // Fast path for disabled buckets (e.g. `MyWork` / `Code` are OFF by default):
    // update `bucket_counts` from lightweight classification metadata without reading or parsing
    // PDFs, Office docs, spreadsheets, or source code files on disk!
    if !bucket_enabled_in_recipe(effective_bucket, spec.ctx.recipe) {
        match disposition {
            FileDisposition::Skip { .. } => {}
            FileDisposition::StandaloneNative { .. } | FileDisposition::ConvertXlsx => {
                record_bucket_count(bucket_counts, effective_bucket, true);
            }
            FileDisposition::ConvertIpynb | FileDisposition::CodeFile { .. } => {
                if effective_size > 0 {
                    record_bucket_count(bucket_counts, NotebookBucket::Code, false);
                }
            }
            FileDisposition::ConvertHtml | FileDisposition::MarkdownOrText => {
                if effective_size > 0 {
                    let is_large_standalone = effective_size > 480_000;
                    record_bucket_count(bucket_counts, effective_bucket, is_large_standalone);
                }
            }
        }
        return;
    }

    let content_hash = spec
        .sha256_col
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| match spec.ctx.mode {
            InventoryMode::PlanPreview => format!("preview:{item_key}:{effective_size}"),
            InventoryMode::FullMaterialize => cached_sha256_file(&abs_path).unwrap_or_else(|_| {
                sha256_bytes(format!("{item_key}:{effective_size}").as_bytes())
            }),
        });

    let sort_order = (
        spec.mref.map(|m| m.module_position).unwrap_or(i64::MAX / 2),
        spec.mref.map(|m| m.item_position).unwrap_or(i64::MAX / 2),
        spec.title.to_ascii_lowercase(),
    );

    match disposition {
        FileDisposition::Skip { reason, message } => {
            skipped.push(SkippedCourseItem {
                item_key,
                title: spec.title,
                reason,
                message,
            });
        }
        FileDisposition::StandaloneNative { mime_type } => {
            let is_pdf = mime_type == "application/pdf" || extension_lower(&spec.filename) == "pdf";
            let mut warnings = Vec::new();
            let mut is_scanned_pdf = false;
            let mut page_count = None;

            let estimated_words = if is_pdf {
                match preflight_pdf_file(&abs_path) {
                    PdfPreflightOutcome::Ok {
                        page_count: pages,
                        estimated_words,
                        ..
                    } => {
                        page_count = Some(pages);
                        estimated_words
                    }
                    PdfPreflightOutcome::Scanned {
                        page_count: pages,
                        estimated_words,
                        ..
                    } => {
                        page_count = Some(pages);
                        is_scanned_pdf = true;
                        warnings.push(
                            "Appears to be a scanned/image PDF; text indexing in Gemini Notebook may be limited."
                                .to_string(),
                        );
                        estimated_words
                    }
                    PdfPreflightOutcome::Encrypted => {
                        skipped.push(SkippedCourseItem {
                            item_key,
                            title: spec.title,
                            reason: SkippedCourseItemReason::EncryptedPdf,
                            message: "Password-protected or encrypted PDF skipped.".to_string(),
                        });
                        return;
                    }
                    PdfPreflightOutcome::Corrupted(reason) => {
                        skipped.push(SkippedCourseItem {
                            item_key,
                            title: spec.title,
                            reason: SkippedCourseItemReason::UnsupportedBinary,
                            message: format!("Unreadable or corrupted PDF skipped ({reason})."),
                        });
                        return;
                    }
                }
            } else {
                estimate_file_words(&abs_path, &spec.filename, effective_size)
            };

            record_bucket_count(bucket_counts, effective_bucket, true);
            out.push(CourseCandidateItem {
                item_kind: spec.item_kind.to_string(),
                item_id: spec.item_id,
                item_key,
                title: spec.title,
                bucket: effective_bucket,
                module_id,
                module_position: spec.mref.map(|m| m.module_position),
                module_name: spec.mref.map(|m| m.module_name.clone()),
                content_hash,
                estimated_words,
                estimated_bytes: effective_size,
                payload: CandidatePayload::LocalFile {
                    path: abs_path,
                    filename: spec.filename,
                    rel_path: spec.display_rel_path,
                    mime_type,
                    size_bytes: effective_size,
                    is_pdf,
                    page_count,
                },
                warnings,
                is_scanned_pdf,
                sort_order,
            });
        }
        FileDisposition::ConvertXlsx => {
            if spec.ctx.mode == InventoryMode::PlanPreview
                && effective_size > PREVIEW_CONVERT_MAX_BYTES
            {
                let words = fast_byte_word_estimate(&spec.filename, effective_size);
                record_bucket_count(bucket_counts, effective_bucket, true);
                out.push(CourseCandidateItem {
                    item_kind: spec.item_kind.to_string(),
                    item_id: spec.item_id,
                    item_key,
                    title: spec.title,
                    bucket: effective_bucket,
                    module_id,
                    module_position: spec.mref.map(|m| m.module_position),
                    module_name: spec.mref.map(|m| m.module_name.clone()),
                    content_hash,
                    estimated_words: words,
                    estimated_bytes: effective_size,
                    payload: CandidatePayload::ConvertedMarkdown {
                        markdown: String::new(),
                        source_filename: spec.filename,
                        source_ext: "xlsx".to_string(),
                        source_bytes: effective_size,
                    },
                    warnings: Vec::new(),
                    is_scanned_pdf: false,
                    sort_order,
                });
                return;
            }
            match convert_xlsx_file_to_markdown(&abs_path, &spec.title) {
                Ok(markdown) => {
                    let words = estimate_word_count(&markdown);
                    let bytes = markdown.len() as u64;
                    record_bucket_count(bucket_counts, effective_bucket, true);
                    out.push(CourseCandidateItem {
                        item_kind: spec.item_kind.to_string(),
                        item_id: spec.item_id,
                        item_key,
                        title: spec.title,
                        bucket: effective_bucket,
                        module_id,
                        module_position: spec.mref.map(|m| m.module_position),
                        module_name: spec.mref.map(|m| m.module_name.clone()),
                        content_hash,
                        estimated_words: words,
                        estimated_bytes: bytes,
                        payload: CandidatePayload::ConvertedMarkdown {
                            markdown,
                            source_filename: spec.filename,
                            source_ext: "xlsx".to_string(),
                            source_bytes: effective_size,
                        },
                        warnings: Vec::new(),
                        is_scanned_pdf: false,
                        sort_order,
                    });
                }
                Err(err) => {
                    skipped.push(SkippedCourseItem {
                        item_key,
                        title: spec.title,
                        reason: SkippedCourseItemReason::UnsupportedBinary,
                        message: format!("Spreadsheet could not be converted ({err})."),
                    });
                }
            }
        }
        FileDisposition::ConvertIpynb => {
            if spec.ctx.mode == InventoryMode::PlanPreview
                && effective_size > PREVIEW_CONVERT_MAX_BYTES
            {
                let words = fast_byte_word_estimate(&spec.filename, effective_size);
                record_bucket_count(bucket_counts, NotebookBucket::Code, false);
                out.push(CourseCandidateItem {
                    item_kind: spec.item_kind.to_string(),
                    item_id: spec.item_id,
                    item_key,
                    title: spec.title,
                    bucket: NotebookBucket::Code,
                    module_id,
                    module_position: spec.mref.map(|m| m.module_position),
                    module_name: spec.mref.map(|m| m.module_name.clone()),
                    content_hash,
                    estimated_words: words,
                    estimated_bytes: effective_size,
                    payload: CandidatePayload::CodeMarkdown {
                        rel_path: spec.display_rel_path,
                        language: "markdown",
                        markdown: String::new(),
                        source_bytes: effective_size,
                    },
                    warnings: Vec::new(),
                    is_scanned_pdf: false,
                    sort_order,
                });
                return;
            }
            match convert_ipynb_file_to_markdown(&abs_path, &spec.title) {
                Ok(markdown) => {
                    let words = estimate_word_count(&markdown);
                    let bytes = markdown.len() as u64;
                    record_bucket_count(bucket_counts, NotebookBucket::Code, false);
                    out.push(CourseCandidateItem {
                        item_kind: spec.item_kind.to_string(),
                        item_id: spec.item_id,
                        item_key,
                        title: spec.title,
                        bucket: NotebookBucket::Code,
                        module_id,
                        module_position: spec.mref.map(|m| m.module_position),
                        module_name: spec.mref.map(|m| m.module_name.clone()),
                        content_hash,
                        estimated_words: words,
                        estimated_bytes: bytes,
                        payload: CandidatePayload::CodeMarkdown {
                            rel_path: spec.display_rel_path,
                            language: "markdown",
                            markdown,
                            source_bytes: effective_size,
                        },
                        warnings: Vec::new(),
                        is_scanned_pdf: false,
                        sort_order,
                    });
                }
                Err(err) => {
                    skipped.push(SkippedCourseItem {
                        item_key,
                        title: spec.title,
                        reason: SkippedCourseItemReason::UnsupportedBinary,
                        message: format!("Jupyter notebook could not be parsed ({err})."),
                    });
                }
            }
        }
        FileDisposition::ConvertHtml => {
            let Ok(raw_html) = fs::read_to_string(&abs_path) else {
                skipped.push(SkippedCourseItem {
                    item_key,
                    title: spec.title,
                    reason: SkippedCourseItemReason::UnsupportedBinary,
                    message: "HTML file is not readable UTF-8 text.".to_string(),
                });
                return;
            };
            let markdown = convert_html_to_clean_markdown(&raw_html);
            if markdown.is_empty() {
                skipped.push(SkippedCourseItem {
                    item_key,
                    title: spec.title,
                    reason: SkippedCourseItemReason::EmptyContent,
                    message: "HTML file has no visible text.".to_string(),
                });
                return;
            }
            let words = estimate_word_count(&markdown);
            let bytes = markdown.len() as u64;
            record_bucket_count(bucket_counts, effective_bucket, false);
            out.push(CourseCandidateItem {
                item_kind: spec.item_kind.to_string(),
                item_id: spec.item_id,
                item_key,
                title: spec.title,
                bucket: effective_bucket,
                module_id,
                module_position: spec.mref.map(|m| m.module_position),
                module_name: spec.mref.map(|m| m.module_name.clone()),
                content_hash,
                estimated_words: words,
                estimated_bytes: bytes,
                payload: CandidatePayload::DigestMarkdown {
                    markdown,
                    is_syllabus: false,
                    is_high_signal_qa: false,
                    is_announcement: false,
                    sort_timestamp: None,
                },
                warnings: Vec::new(),
                is_scanned_pdf: false,
                sort_order,
            });
        }
        FileDisposition::MarkdownOrText => {
            let Ok(bytes_raw) = fs::read(&abs_path) else {
                return;
            };
            let text = String::from_utf8_lossy(&bytes_raw);
            let markdown = clean_markdown_body(&text);
            if markdown.is_empty() {
                skipped.push(SkippedCourseItem {
                    item_key,
                    title: spec.title,
                    reason: SkippedCourseItemReason::EmptyContent,
                    message: "Text file is empty.".to_string(),
                });
                return;
            }
            let words = estimate_word_count(&markdown);
            let bytes = markdown.len() as u64;
            let ext = extension_lower(&spec.filename);
            let is_standalone = words > crate::notebook::converters::STANDALONE_TEXT_WORD_THRESHOLD;
            let payload = if is_standalone {
                CandidatePayload::ConvertedMarkdown {
                    markdown,
                    source_filename: spec.filename,
                    source_ext: ext,
                    source_bytes: effective_size,
                }
            } else {
                CandidatePayload::DigestMarkdown {
                    markdown,
                    is_syllabus: false,
                    is_high_signal_qa: false,
                    is_announcement: false,
                    sort_timestamp: None,
                }
            };
            record_bucket_count(bucket_counts, effective_bucket, is_standalone);
            out.push(CourseCandidateItem {
                item_kind: spec.item_kind.to_string(),
                item_id: spec.item_id,
                item_key,
                title: spec.title,
                bucket: effective_bucket,
                module_id,
                module_position: spec.mref.map(|m| m.module_position),
                module_name: spec.mref.map(|m| m.module_name.clone()),
                content_hash,
                estimated_words: words,
                estimated_bytes: bytes,
                payload,
                warnings: Vec::new(),
                is_scanned_pdf: false,
                sort_order,
            });
        }
        FileDisposition::CodeFile { language } => {
            let Ok(bytes_raw) = fs::read(&abs_path) else {
                return;
            };
            let raw = String::from_utf8_lossy(&bytes_raw);
            if raw.trim().is_empty() {
                return;
            }
            let markdown = format_code_file_as_markdown(&spec.display_rel_path, &raw, language);
            let words = estimate_word_count(&markdown);
            let bytes = markdown.len() as u64;
            record_bucket_count(bucket_counts, NotebookBucket::Code, false);
            out.push(CourseCandidateItem {
                item_kind: spec.item_kind.to_string(),
                item_id: spec.item_id,
                item_key,
                title: spec.title,
                bucket: NotebookBucket::Code,
                module_id,
                module_position: spec.mref.map(|m| m.module_position),
                module_name: spec.mref.map(|m| m.module_name.clone()),
                content_hash,
                estimated_words: words,
                estimated_bytes: bytes,
                payload: CandidatePayload::CodeMarkdown {
                    rel_path: spec.display_rel_path,
                    language,
                    markdown,
                    source_bytes: effective_size,
                },
                warnings: Vec::new(),
                is_scanned_pdf: false,
                sort_order,
            });
        }
    }
}

fn matches_scope_raw(
    item_key: &str,
    module_id: Option<i64>,
    scope: &NotebookScopeSelection,
) -> bool {
    if let Some(ref excluded) = scope.excluded_item_keys {
        if excluded.iter().any(|k| k == item_key) {
            return false;
        }
    }

    match scope.kind {
        NotebookScopeKind::FullCourse => true,
        NotebookScopeKind::Modules => {
            let Some(ref allowed_modules) = scope.module_ids else {
                return false;
            };
            if allowed_modules.is_empty() {
                return false;
            }
            module_id.is_some_and(|mid| allowed_modules.contains(&mid))
        }
        NotebookScopeKind::Custom => scope
            .included_item_keys
            .as_ref()
            .is_some_and(|keys| keys.iter().any(|k| k == item_key)),
    }
}

fn bucket_enabled_in_recipe(bucket: NotebookBucket, recipe: &NotebookContentRecipe) -> bool {
    match bucket {
        NotebookBucket::CourseMaterials => recipe.include_course_materials,
        NotebookBucket::Assignments => recipe.include_assignments,
        NotebookBucket::ClassQa => recipe.class_qa_mode != NotebookClassQaMode::Off,
        NotebookBucket::MyWork => recipe.include_my_work,
        NotebookBucket::Code => recipe.include_code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        UpsertAssignment, UpsertCourse, UpsertFile, UpsertInstitution, UpsertModule,
        UpsertModuleItem, UpsertPage, UpsertPost, UpsertPostReply, UpsertSubmission,
    };
    use crate::models::{AuthMethod, CourseSyncStatus, EnrollmentState, PostType};
    use crate::search::extractor::create_simple_pdf_bytes;
    use crate::vault::fs_ops::{atomic_write_bytes, atomic_write_str};
    use tempfile::TempDir;

    fn seed_test_course(db: &Database, vault: &Path) -> i64 {
        db.upsert_institution(&UpsertInstitution {
            id: "inst_inv".into(),
            base_url: "https://canvas.test.edu".into(),
            display_name: "Test Univ".into(),
            auth_method: AuthMethod::Pat,
            canvas_user_id: Some(1),
            user_name: Some("Student".into()),
            user_email: Some("student@test.edu".into()),
            user_avatar_url: None,
            last_verified_at: Some("2026-12-01T00:00:00Z".into()),
        })
        .unwrap();

        let syl_rel = "CS 101/Syllabus.md";
        atomic_write_str(
            &vault.join(syl_rel),
            "---\nlocker_type: syllabus\n---\n# CS 101 Syllabus\nSystems programming foundations.\n",
        )
        .unwrap();

        db.upsert_course(&UpsertCourse {
            id: 101,
            institution_id: "inst_inv".into(),
            course_code: "CS 101".into(),
            name: "Intro to Systems".into(),
            term_id: Some(1),
            term_name: "2026 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec!["Prof. Elena Vance".into()],
            syllabus_html: None,
            syllabus_md_path: Some(syl_rel.into()),
            accent_hue: Some(220),
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: Some("2026-12-01T00:00:00Z".into()),
            raw_json: None,
        })
        .unwrap();

        // Lecture PDF in module 10
        let pdf_rel = "CS 101/Lecture01.pdf";
        let pdf_bytes = create_simple_pdf_bytes(
            "Virtual memory translation, page tables, and TLB shootdown behavior in modern CPUs.",
        );
        let pdf_sha = atomic_write_bytes(&vault.join(pdf_rel), &pdf_bytes).unwrap();
        db.upsert_file(&UpsertFile {
            id: 5001,
            course_id: 101,
            folder_path: Some("Lectures".into()),
            display_name: "Lecture 01.pdf".into(),
            filename: "Lecture01.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: pdf_bytes.len() as i64,
            source_url: None,
            canvas_updated_at: None,
            discovered_via: "module".into(),
            local_path: Some(pdf_rel.into()),
            sha256: Some(pdf_sha),
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        // Page in module 10
        db.upsert_page(&UpsertPage {
            id: "101:week-1".into(),
            course_id: 101,
            canvas_page_id: Some(1),
            slug: "week-1".into(),
            title: "Week 1 Reading Guide".into(),
            html_url: None,
            updated_at: Some("2026-12-01T00:00:00Z".into()),
            local_md_path: None,
            snapshot_path: None,
            body_markdown: Some("Read chapters 1 and 2 on virtual address spaces.".into()),
            is_front_page: false,
        })
        .unwrap();

        db.replace_course_modules(
            101,
            &[UpsertModule {
                id: 10,
                course_id: 101,
                name: "Memory & Pointers".into(),
                position: 1,
                published: true,
            }],
            &[
                UpsertModuleItem {
                    id: 100,
                    module_id: 10,
                    course_id: 101,
                    title: "Lecture 01.pdf".into(),
                    item_type: "File".into(),
                    position: 1,
                    indent: 0,
                    content_id: Some(5001),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 101,
                    module_id: 10,
                    course_id: 101,
                    title: "Week 1 Reading Guide".into(),
                    item_type: "Page".into(),
                    position: 2,
                    indent: 0,
                    content_id: None,
                    page_url: Some("week-1".into()),
                    external_url: None,
                    linked_resource_id: None,
                },
            ],
        )
        .unwrap();

        // Code files: one valid .py, one ignored node_modules .js
        let py_rel = "CS 101/lab1/allocator.py";
        atomic_write_str(
            &vault.join(py_rel),
            "def malloc(n):\n    return bytearray(n)\n",
        )
        .unwrap();
        db.upsert_file(&UpsertFile {
            id: 5002,
            course_id: 101,
            folder_path: Some("lab1".into()),
            display_name: "allocator.py".into(),
            filename: "allocator.py".into(),
            content_type: "text/x-python".into(),
            size_bytes: 40,
            source_url: None,
            canvas_updated_at: None,
            discovered_via: "files_api".into(),
            local_path: Some(py_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        let nm_rel = "CS 101/node_modules/pkg/index.js";
        atomic_write_str(&vault.join(nm_rel), "module.exports = {};").unwrap();
        db.upsert_file(&UpsertFile {
            id: 5003,
            course_id: 101,
            folder_path: Some("node_modules/pkg".into()),
            display_name: "index.js".into(),
            filename: "index.js".into(),
            content_type: "application/javascript".into(),
            size_bytes: 20,
            source_url: None,
            canvas_updated_at: None,
            discovered_via: "files_api".into(),
            local_path: Some(nm_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        // Assignment + student submission
        db.upsert_assignment(&UpsertAssignment {
            id: 201,
            course_id: 101,
            name: "HW 1: Custom Allocator".into(),
            html_url: None,
            due_at: Some("2026-12-10T23:59:00Z".into()),
            points_possible: Some(100.0),
            submission_types: vec!["online_upload".into()],
            rubric_json: Some(r#"[{"id":"r1","description":"Coalescing","points":40}]"#.into()),
            updated_at: None,
            local_md_path: None,
            snapshot_path: None,
            description_md: Some("Implement explicit free list coalescing.".into()),
        })
        .unwrap();

        db.upsert_submission(&UpsertSubmission {
            id: 301,
            assignment_id: 201,
            course_id: 101,
            attempt: Some(1),
            workflow_state: Some("graded".into()),
            submission_type: Some("online_text_entry".into()),
            submitted_at: Some("2026-12-09T18:00:00Z".into()),
            graded_at: Some("2026-12-12T10:00:00Z".into()),
            score: Some(84.0),
            grade: Some("B".into()),
            late: false,
            missing: false,
            body_html: None,
            body_md: Some("I implemented boundary tags for O(1) coalescing.".into()),
            submitted_url: None,
            rubric_assessment_json: None,
            feedback_md_path: None,
        })
        .unwrap();

        // Posts: 1 announcement, 1 instructor-answered discussion, 1 low-signal chatter
        db.upsert_post(&UpsertPost {
            id: 401,
            course_id: 101,
            post_type: PostType::Announcement,
            title: "Midterm Review Session".into(),
            author_name: Some("Prof. Elena Vance".into()),
            posted_at: Some("2026-12-01T12:00:00Z".into()),
            html_url: None,
            body_markdown: Some("Review session Friday at 3pm in Gates 104.".into()),
            local_md_path: None,
            snapshot_path: None,
            reply_count: 0,
        })
        .unwrap();

        db.upsert_post(&UpsertPost {
            id: 402,
            course_id: 101,
            post_type: PostType::Discussion,
            title: "Clarification on TLB invalidation".into(),
            author_name: Some("Student Bob".into()),
            posted_at: Some("2026-12-01T13:00:00Z".into()),
            html_url: None,
            body_markdown: Some("Does context switch flush global pages?".into()),
            local_md_path: None,
            snapshot_path: None,
            reply_count: 1,
        })
        .unwrap();
        db.replace_post_replies(
            402,
            &[UpsertPostReply {
                id: 9001,
                post_id: 402,
                parent_reply_id: None,
                author_name: Some("Elena Vance".into()),
                created_at: Some("2026-12-01T13:15:00Z".into()),
                message_md: "No, pages with the Global (G) bit remain across CR3 reloads.".into(),
            }],
        )
        .unwrap();

        db.upsert_post(&UpsertPost {
            id: 403,
            course_id: 101,
            post_type: PostType::Discussion,
            title: "Anyone want coffee?".into(),
            author_name: Some("Student Sam".into()),
            posted_at: Some("2026-12-01T14:00:00Z".into()),
            html_url: None,
            body_markdown: Some("Heading to the cafe now!".into()),
            local_md_path: None,
            snapshot_path: None,
            reply_count: 0,
        })
        .unwrap();

        101
    }

    #[test]
    fn default_recipe_classifies_five_buckets_and_filters_high_signal_qa() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();
        let course_id = seed_test_course(&db, tmp.path());

        let inv = collect_course_inventory(
            &db,
            tmp.path(),
            course_id,
            &NotebookScopeSelection::default(),
            &NotebookContentRecipe::default(),
        )
        .expect("collect inventory");

        // Bucket counts reflect all 5 buckets in scope (ignoring node_modules!)
        assert_eq!(inv.bucket_counts.course_materials_files, 1);
        assert_eq!(inv.bucket_counts.course_materials_pages, 2); // syllabus + page
        assert_eq!(inv.bucket_counts.assignments_count, 1);
        assert_eq!(inv.bucket_counts.class_qa_total_count, 3);
        assert_eq!(inv.bucket_counts.class_qa_high_signal_count, 2);
        assert_eq!(inv.bucket_counts.my_work_count, 1);
        assert_eq!(inv.bucket_counts.code_files_count, 1); // allocator.py only, node_modules ignored

        // Default recipe excludes my_work, code, and low-signal chatter post:403
        let keys: HashSet<&str> = inv.items.iter().map(|i| i.item_key.as_str()).collect();
        assert!(keys.contains("syllabus:101"));
        assert!(keys.contains("file:5001"));
        assert!(keys.contains("page:101:week-1"));
        assert!(keys.contains("assignment:201"));
        assert!(keys.contains("post:401"));
        assert!(keys.contains("post:402"));
        assert!(!keys.contains("post:403"));
        assert!(!keys.contains("submission:301"));
        assert!(!keys.contains("file:5002"));
        assert!(!keys.contains("file:5003"));

        // Enabling All Q&A + MyWork + Code includes post:403, submission:301, allocator.py (still skips node_modules!)
        let full_inv = collect_course_inventory(
            &db,
            tmp.path(),
            course_id,
            &NotebookScopeSelection::default(),
            &NotebookContentRecipe {
                include_course_materials: true,
                include_assignments: true,
                class_qa_mode: NotebookClassQaMode::All,
                include_my_work: true,
                include_code: true,
            },
        )
        .expect("collect full inventory");

        let full_keys: HashSet<&str> = full_inv.items.iter().map(|i| i.item_key.as_str()).collect();
        assert!(full_keys.contains("post:403"));
        assert!(full_keys.contains("submission:301"));
        assert!(full_keys.contains("file:5002"));
        assert!(!full_keys.contains("file:5003"));
    }

    #[test]
    fn collects_external_submissions_youtube_links_and_honest_skips() {
        use crate::db::{
            UpsertExternalSubmission, UpsertExternalSubmissionFile, UpsertLinkedResource,
        };
        use crate::models::{LinkedResourceStatus, LinkedResourceTier};

        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();
        let course_id = seed_test_course(&db, tmp.path());

        // Add public YouTube linked resource
        db.upsert_linked_resource(&UpsertLinkedResource {
            id: "lr-yt-1".into(),
            course_id,
            original_url: "https://youtu.be/abc123XYZ00?t=10".into(),
            final_url: Some("https://www.youtube.com/watch?v=abc123XYZ00".into()),
            title: Some("Memory Hierarchy Lecture Video".into()),
            anchor_text: None,
            tier: LinkedResourceTier::Bookmark,
            status: LinkedResourceStatus::StreamingEmbed,
            content_type: None,
            size_bytes: None,
            local_path: None,
            snapshot_path: None,
            reading_time_min: None,
            http_status: None,
            error_message: None,
            fetched_at: None,
        })
        .unwrap();

        // Add .zip archive and .mp4 video (must be skipped honestly, never silently dropped!)
        let zip_rel = "CS 101/starter.zip";
        atomic_write_bytes(&tmp.path().join(zip_rel), b"PK\x03\x04fakezip").unwrap();
        db.upsert_file(&UpsertFile {
            id: 5010,
            course_id,
            folder_path: None,
            display_name: "starter.zip".into(),
            filename: "starter.zip".into(),
            content_type: "application/zip".into(),
            size_bytes: 11,
            source_url: None,
            canvas_updated_at: None,
            discovered_via: "files_api".into(),
            local_path: Some(zip_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        let mp4_rel = "CS 101/recording.mp4";
        atomic_write_bytes(&tmp.path().join(mp4_rel), b"\x00\x00\x00\x18ftypmp42").unwrap();
        db.upsert_file(&UpsertFile {
            id: 5011,
            course_id,
            folder_path: None,
            display_name: "recording.mp4".into(),
            filename: "recording.mp4".into(),
            content_type: "video/mp4".into(),
            size_bytes: 12,
            source_url: None,
            canvas_updated_at: None,
            discovered_via: "files_api".into(),
            local_path: Some(mp4_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        // Add Gradescope external submission + graded PDF + code file + autograder_log (skipped)
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "ext-sub-1".into(),
            course_id: Some(course_id),
            assignment_id: Some(201),
            external_course_link_id: None,
            platform: "gradescope".into(),
            external_assignment_id: Some("gs-a1".into()),
            external_submission_id: Some("gs-s1".into()),
            title: "HW 1 Graded".into(),
            source_url: None,
            status: Some("graded".into()),
            score: Some(92.0),
            max_score: Some(100.0),
            submitted_at: Some("2026-12-09T19:00:00Z".into()),
            rubric_json: Some(
                r#"[{"description":"Memory leaks","points":-8,"comment":"Free tail node"}]"#.into(),
            ),
            autograder_json: Some(r#"{"tests":[{"name":"huge_dump"}]}"#.into()),
            regrades_json: None,
            feedback_md_path: None,
            synced_at: "2026-12-09T19:05:00Z".into(),
        })
        .unwrap();

        let gs_pdf_rel = "CS 101/gs_graded.pdf";
        let gs_pdf_bytes = create_simple_pdf_bytes(
            "Gradescope Graded Submission: Excellent pointer arithmetic, minor leak on exit.",
        );
        atomic_write_bytes(&tmp.path().join(gs_pdf_rel), &gs_pdf_bytes).unwrap();
        db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
            id: "ext-f-pdf".into(),
            external_submission_id: "ext-sub-1".into(),
            course_id: Some(course_id),
            file_role: "graded_pdf".into(),
            display_name: "HW1 Graded.pdf".into(),
            filename: "gs_graded.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: gs_pdf_bytes.len() as i64,
            source_url: None,
            local_path: Some(gs_pdf_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        let ag_rel = "CS 101/results.json";
        atomic_write_str(&tmp.path().join(ag_rel), r#"{"score":92}"#).unwrap();
        db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
            id: "ext-f-ag".into(),
            external_submission_id: "ext-sub-1".into(),
            course_id: Some(course_id),
            file_role: "autograder_log".into(),
            display_name: "results.json".into(),
            filename: "results.json".into(),
            content_type: "application/json".into(),
            size_bytes: 12,
            source_url: None,
            local_path: Some(ag_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        let inv = collect_course_inventory(
            &db,
            tmp.path(),
            course_id,
            &NotebookScopeSelection::default(),
            &NotebookContentRecipe {
                include_course_materials: true,
                include_assignments: true,
                class_qa_mode: NotebookClassQaMode::HighSignal,
                include_my_work: true,
                include_code: true,
            },
        )
        .expect("collect inventory");

        let keys: HashSet<&str> = inv.items.iter().map(|i| i.item_key.as_str()).collect();
        assert!(keys.contains("linked_resource:lr-yt-1"));
        assert!(keys.contains("external_submission:ext-sub-1"));
        assert!(keys.contains("external_file:ext-f-pdf"));
        assert!(!keys.contains("external_file:ext-f-ag")); // autograder_log skipped

        // Verify .zip and .mp4 appear in skipped_items honestly
        assert!(inv
            .skipped_items
            .iter()
            .any(|s| s.item_key == "file:5010" && s.reason == SkippedCourseItemReason::ArchiveZip));
        assert!(inv
            .skipped_items
            .iter()
            .any(|s| s.item_key == "file:5011" && s.reason == SkippedCourseItemReason::LocalVideo));
    }
}
