use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OptionalExtension};

use crate::db::{asset_url_for_relative_path, strip_yaml_frontmatter, Database};
use crate::error::LockerResult;
use crate::models::{
    LinkedResourceStatus, LinkedResourceTier, SearchEntityKind, SearchFilters, SearchHit,
    SearchResponse,
};
use crate::search::extractor::{extract_html_text, extract_text_from_file};

/// A single document indexed into SQLite's `search_index` FTS5 virtual table.
#[derive(Debug, Clone)]
pub struct SearchDocument {
    pub entity_kind: SearchEntityKind,
    pub entity_id: String,
    pub course_id: i64,
    pub course_label: String,
    pub title: String,
    pub body: String,
}

pub fn search_entity_kind_to_str(kind: SearchEntityKind) -> &'static str {
    match kind {
        SearchEntityKind::Course => "course",
        SearchEntityKind::Page => "page",
        SearchEntityKind::File => "file",
        SearchEntityKind::Assignment => "assignment",
        SearchEntityKind::Submission => "submission",
        SearchEntityKind::Post => "post",
        SearchEntityKind::Article => "article",
    }
}

pub fn search_entity_kind_from_str(s: &str) -> SearchEntityKind {
    match s {
        "course" => SearchEntityKind::Course,
        "page" => SearchEntityKind::Page,
        "file" => SearchEntityKind::File,
        "assignment" => SearchEntityKind::Assignment,
        "submission" => SearchEntityKind::Submission,
        "post" => SearchEntityKind::Post,
        _ => SearchEntityKind::Article,
    }
}

/// Inserts or replaces a document in the SQLite FTS5 `search_index` table.
pub fn upsert_search_document(db: &Database, doc: &SearchDocument) -> LockerResult<()> {
    let kind_str = search_entity_kind_to_str(doc.entity_kind);
    db.with_tx(|tx| {
        tx.execute(
            "DELETE FROM search_index WHERE entity_kind = ?1 AND entity_id = ?2",
            params![kind_str, doc.entity_id],
        )?;
        tx.execute(
            "INSERT INTO search_index (entity_kind, entity_id, course_id, course_label, title, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                kind_str,
                doc.entity_id,
                doc.course_id,
                doc.course_label,
                doc.title,
                doc.body,
            ],
        )?;
        Ok(())
    })
}

/// Removes a document from the SQLite FTS5 `search_index` table.
pub fn delete_search_document(
    db: &Database,
    entity_kind: SearchEntityKind,
    entity_id: &str,
) -> LockerResult<()> {
    let kind_str = search_entity_kind_to_str(entity_kind);
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM search_index WHERE entity_kind = ?1 AND entity_id = ?2",
            params![kind_str, entity_id],
        )?;
        Ok(())
    })
}

/// Re-indexes all content belonging to a single course into SQLite FTS5:
/// course syllabus, pages, downloaded Canvas files (PDF/DOCX/PPTX/MD/code/text),
/// assignments + rubrics, student submissions + attachments + instructor comments,
/// announcements/discussions + nested replies, and harvested external files & web articles.
pub fn reindex_course(db: &Database, vault_root: &Path, course_id: i64) -> LockerResult<usize> {
    let Some(course) = db.get_course_record(course_id)? else {
        return Ok(0);
    };

    let course_label = format!("{} · {}", course.term_name, course.course_code);
    let mut docs: Vec<SearchDocument> = Vec::new();
    let mut indexed_file_ids: Vec<i64> = Vec::new();

    // 1. Course & syllabus
    {
        let mut body_parts = Vec::new();
        if !course.instructor_names.is_empty() {
            body_parts.push(format!(
                "Instructors: {}",
                course.instructor_names.join(", ")
            ));
        }
        if let Some(ref rel) = course.syllabus_md_path {
            if let Ok(raw) = fs::read_to_string(vault_root.join(rel)) {
                body_parts.push(strip_yaml_frontmatter(&raw).to_string());
            }
        } else if let Some(ref html) = course.syllabus_html {
            let text = extract_html_text(html);
            if !text.is_empty() {
                body_parts.push(text);
            }
        }
        docs.push(SearchDocument {
            entity_kind: SearchEntityKind::Course,
            entity_id: course.id.to_string(),
            course_id,
            course_label: course_label.clone(),
            title: format!("{} - {}", course.course_code, course.name),
            body: body_parts.join("\n\n"),
        });
    }

    // 2. Canvas Pages
    for page in db.list_course_pages(course_id)? {
        let body = page
            .body_markdown
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                page.local_md_path.as_deref().and_then(|rel| {
                    fs::read_to_string(vault_root.join(rel))
                        .ok()
                        .map(|raw| strip_yaml_frontmatter(&raw).to_string())
                })
            })
            .unwrap_or_default();

        docs.push(SearchDocument {
            entity_kind: SearchEntityKind::Page,
            entity_id: page.id,
            course_id,
            course_label: course_label.clone(),
            title: page.title,
            body,
        });
    }

    // 3. Canvas Files (including extracted PDF/DOCX/PPTX/text content)
    for file in db.list_course_files(course_id)? {
        let mut body_parts = vec![file.filename.clone()];
        if let Some(ref folder) = file.folder_path {
            if !folder.trim().is_empty() {
                body_parts.push(folder.clone());
            }
        }
        if let Some(ref rel) = file.local_path {
            let abs = vault_root.join(rel);
            if let Ok(Some(extracted)) = extract_text_from_file(&abs) {
                body_parts.push(extracted);
            }
            indexed_file_ids.push(file.id);
        }

        docs.push(SearchDocument {
            entity_kind: SearchEntityKind::File,
            entity_id: file.id.to_string(),
            course_id,
            course_label: course_label.clone(),
            title: file.display_name,
            body: body_parts.join("\n\n"),
        });
    }

    // 4. Assignments (prompts + rubric criteria)
    let assignments = db.list_course_assignment_records(course_id)?;
    let assignment_names: HashMap<i64, String> =
        assignments.iter().map(|a| (a.id, a.name.clone())).collect();

    for assign in &assignments {
        let mut body_parts = Vec::new();
        if let Some(ref desc) = assign.description_md {
            if !desc.trim().is_empty() {
                body_parts.push(desc.clone());
            }
        } else if let Some(ref rel) = assign.local_md_path {
            if let Ok(raw) = fs::read_to_string(vault_root.join(rel)) {
                body_parts.push(strip_yaml_frontmatter(&raw).to_string());
            }
        }
        if let Some(ref rubric_raw) = assign.rubric_json {
            if let Ok(criteria) =
                serde_json::from_str::<Vec<crate::models::RubricCriterion>>(rubric_raw)
            {
                for c in criteria {
                    body_parts.push(c.description);
                    if let Some(ld) = c.long_description {
                        body_parts.push(ld);
                    }
                }
            }
        }

        docs.push(SearchDocument {
            entity_kind: SearchEntityKind::Assignment,
            entity_id: assign.id.to_string(),
            course_id,
            course_label: course_label.clone(),
            title: assign.name.clone(),
            body: body_parts.join("\n\n"),
        });
    }

    // 5. Student Submissions (submitted text, URL, attachment filenames + extracted text, comments)
    for sub in db.list_course_submission_records(course_id)? {
        let mut body_parts = Vec::new();
        if let Some(ref md) = sub.body_md {
            if !md.trim().is_empty() {
                body_parts.push(md.clone());
            }
        } else if let Some(ref html) = sub.body_html {
            let text = extract_html_text(html);
            if !text.is_empty() {
                body_parts.push(text);
            }
        }
        if let Some(ref url) = sub.submitted_url {
            body_parts.push(url.clone());
        }

        let attachments = db.list_submission_attachments(sub.id)?;
        for att in &attachments {
            body_parts.push(att.display_name.clone());
            if att.filename != att.display_name {
                body_parts.push(att.filename.clone());
            }
            if let Some(ref rel) = att.local_path {
                if let Ok(Some(extracted)) = extract_text_from_file(&vault_root.join(rel)) {
                    body_parts.push(extracted);
                }
            }
        }

        let comments = db.list_submission_comments(sub.id)?;
        for c in &comments {
            body_parts.push(format!("{}: {}", c.author_name, c.comment_text));
        }

        if body_parts.is_empty() && sub.workflow_state.as_deref() == Some("unsubmitted") {
            continue;
        }

        let assign_title = assignment_names
            .get(&sub.assignment_id)
            .cloned()
            .unwrap_or_else(|| format!("Assignment #{}", sub.assignment_id));

        docs.push(SearchDocument {
            entity_kind: SearchEntityKind::Submission,
            entity_id: sub.id.to_string(),
            course_id,
            course_label: course_label.clone(),
            title: format!("My Submission: {assign_title}"),
            body: body_parts.join("\n\n"),
        });
    }

    // 6. Posts (Announcements & Discussions + Replies)
    for post in db.list_course_post_records(course_id)? {
        let mut body_parts = Vec::new();
        if let Some(ref md) = post.body_markdown {
            if !md.trim().is_empty() {
                body_parts.push(md.clone());
            }
        }
        for reply in db.list_post_replies(post.id)? {
            let author = reply
                .author_name
                .unwrap_or_else(|| "Participant".to_string());
            body_parts.push(format!("{author}: {}", reply.message_md));
        }

        docs.push(SearchDocument {
            entity_kind: SearchEntityKind::Post,
            entity_id: post.id.to_string(),
            course_id,
            course_label: course_label.clone(),
            title: post.title,
            body: body_parts.join("\n\n"),
        });
    }

    // 7. Harvested Linked Resources (external PDFs/docs, archived web articles, manual attachments)
    for lr in db.list_course_linked_resources(course_id)? {
        if !matches!(
            lr.status,
            LinkedResourceStatus::Archived
                | LinkedResourceStatus::Downloaded
                | LinkedResourceStatus::ManualAttached
        ) {
            continue;
        }

        let entity_kind = if lr.status == LinkedResourceStatus::Archived
            || lr.tier == LinkedResourceTier::WebArticle
        {
            SearchEntityKind::Article
        } else {
            SearchEntityKind::File
        };

        let mut body_parts = Vec::new();
        if let Some(ref anchor) = lr.anchor_text {
            body_parts.push(anchor.clone());
        }
        if let Some(ref domain) = lr.domain {
            body_parts.push(domain.clone());
        }
        if let Some(ref rel) = lr.local_path {
            if let Ok(Some(extracted)) = extract_text_from_file(&vault_root.join(rel)) {
                body_parts.push(extracted);
            }
        }

        let title = lr
            .title
            .clone()
            .or_else(|| lr.anchor_text.clone())
            .unwrap_or_else(|| lr.original_url.clone());

        docs.push(SearchDocument {
            entity_kind,
            entity_id: lr.id,
            course_id,
            course_label: course_label.clone(),
            title,
            body: body_parts.join("\n\n"),
        });
    }

    // 8. External Submissions & Files (Gradescope, Manual Local)
    for ext_sub in db.list_external_submissions_for_course(course_id)? {
        if let Some(ref rel) = ext_sub.feedback_md_path {
            if let Ok(raw) = fs::read_to_string(vault_root.join(rel)) {
                let platform_label =
                    crate::vault::layout::platform_display_folder(&ext_sub.platform);
                docs.push(SearchDocument {
                    entity_kind: SearchEntityKind::Submission,
                    entity_id: format!("external_submission_feedback:{}", ext_sub.id),
                    course_id,
                    course_label: course_label.clone(),
                    title: format!("{} — {platform_label} Feedback", ext_sub.title),
                    body: raw,
                });
            }
        }
        for ef in &ext_sub.files {
            if let Some(ref rel) = ef.local_path {
                let abs = vault_root.join(rel);
                let mut parts = vec![format!("{} — {}", ext_sub.title, ef.display_name)];
                if let Ok(Some(extracted)) = extract_text_from_file(&abs) {
                    if !extracted.trim().is_empty() {
                        parts.push(extracted);
                    }
                }
                docs.push(SearchDocument {
                    entity_kind: SearchEntityKind::Submission,
                    entity_id: format!("external_submission_file:{}", ef.id),
                    course_id,
                    course_label: course_label.clone(),
                    title: format!("{} — {}", ext_sub.title, ef.display_name),
                    body: parts.join("\n\n"),
                });
            }
        }
    }

    let indexed_count = docs.len();
    db.with_tx(|tx| {
        tx.execute(
            "DELETE FROM search_index WHERE course_id = ?1",
            params![course_id],
        )?;
        for doc in &docs {
            tx.execute(
                "INSERT INTO search_index (entity_kind, entity_id, course_id, course_label, title, body)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    search_entity_kind_to_str(doc.entity_kind),
                    doc.entity_id,
                    doc.course_id,
                    doc.course_label,
                    doc.title,
                    doc.body,
                ],
            )?;
        }
        for fid in &indexed_file_ids {
            tx.execute(
                "UPDATE files SET extracted_text_indexed = 1 WHERE id = ?1",
                params![fid],
            )?;
        }
        Ok(())
    })?;

    Ok(indexed_count)
}

/// Indexes (or re-indexes) a single linked resource (e.g., right after manual PDF attachment).
pub fn index_single_linked_resource(
    db: &Database,
    vault_root: &Path,
    resource_id: &str,
) -> LockerResult<bool> {
    let Some(lr) = db.get_linked_resource_by_id(resource_id)? else {
        return Ok(false);
    };
    let Some(course) = db.get_course_record(lr.course_id)? else {
        return Ok(false);
    };

    let course_label = format!("{} · {}", course.term_name, course.course_code);
    let entity_kind = if lr.status == LinkedResourceStatus::Archived
        || lr.tier == LinkedResourceTier::WebArticle
    {
        SearchEntityKind::Article
    } else {
        SearchEntityKind::File
    };

    let mut body_parts = Vec::new();
    if let Some(ref anchor) = lr.anchor_text {
        body_parts.push(anchor.clone());
    }
    if let Some(ref domain) = lr.domain {
        body_parts.push(domain.clone());
    }
    if let Some(ref rel) = lr.local_path {
        if let Ok(Some(extracted)) = extract_text_from_file(&vault_root.join(rel)) {
            body_parts.push(extracted);
        }
    }

    let title = lr
        .title
        .clone()
        .or_else(|| lr.anchor_text.clone())
        .unwrap_or_else(|| lr.original_url.clone());

    upsert_search_document(
        db,
        &SearchDocument {
            entity_kind,
            entity_id: lr.id,
            course_id: lr.course_id,
            course_label,
            title,
            body: body_parts.join("\n\n"),
        },
    )?;

    Ok(true)
}

/// Safely transforms arbitrary user search input into a valid SQLite FTS5 `MATCH` expression.
///
/// Supports:
/// - Quoted exact phrases (`"scaled dot-product"`)
/// - Multi-word natural queries with prefix matching (`virtual mem` -> `"virtual"* "mem"*`)
/// - Special characters and punctuation (`C++`, `CS-101`, `O(n log n)`, `foo:bar`, `AND`, `NOT`)
///   without ever triggering SQLite FTS5 syntax errors.
///
/// Returns `None` if the input contains no searchable alphanumeric tokens.
pub fn build_fts5_query(raw: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut chars = raw.chars().peekable();

    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }

        if ch == '"' {
            // Quoted phrase
            chars.next();
            let mut phrase = String::new();
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                phrase.push(c);
            }
            let trimmed = phrase.trim();
            if trimmed.chars().any(char::is_alphanumeric) {
                let escaped = trimmed.replace('"', "\"\"");
                terms.push(format!("\"{escaped}\""));
            }
        } else {
            // Unquoted token
            let mut token = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == '"' {
                    break;
                }
                token.push(c);
                chars.next();
            }

            // Trim outer punctuation (e.g. `C++` -> `C`, `(attention)` -> `attention`, `foo:` -> `foo`)
            let cleaned = token.trim_matches(|c: char| !c.is_alphanumeric());
            if cleaned.is_empty() || !cleaned.chars().any(char::is_alphanumeric) {
                continue;
            }
            let escaped = cleaned.replace('"', "\"\"");
            if cleaned.chars().count() >= 2 {
                terms.push(format!("\"{escaped}\"*"));
            } else {
                terms.push(format!("\"{escaped}\""));
            }
        }
    }

    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

/// Runs a ranked full-text search across SQLite FTS5 `search_index`, returning highlighted
/// `<mark>` snippets and hydrated `local_path` / `asset_url` links.
pub fn search_query(
    db: &Database,
    query: &str,
    filters: Option<&SearchFilters>,
) -> LockerResult<SearchResponse> {
    let start = Instant::now();
    let Some(fts_query) = build_fts5_query(query) else {
        return Ok(SearchResponse {
            query: query.to_string(),
            total_hits: 0,
            elapsed_ms: start.elapsed().as_millis() as u64,
            hits: Vec::new(),
        });
    };

    let limit = filters.and_then(|f| f.limit).unwrap_or(50).clamp(1, 200) as i64;
    let offset = filters.and_then(|f| f.offset).unwrap_or(0) as i64;

    let mut where_clauses = vec!["search_index MATCH ?".to_string()];
    let mut filter_params: Vec<SqlValue> = vec![SqlValue::Text(fts_query)];

    if let Some(f) = filters {
        if let Some(ref kinds) = f.entity_kinds {
            if !kinds.is_empty() {
                let placeholders = vec!["?"; kinds.len()].join(", ");
                where_clauses.push(format!("entity_kind IN ({placeholders})"));
                for k in kinds {
                    filter_params.push(SqlValue::Text(search_entity_kind_to_str(*k).to_string()));
                }
            }
        }
        if let Some(cid) = f.course_id {
            where_clauses.push("course_id = ?".to_string());
            filter_params.push(SqlValue::Integer(cid));
        }
        if let Some(ref terms) = f.term_names {
            let cleaned: Vec<&str> = terms
                .iter()
                .map(String::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if !cleaned.is_empty() {
                let placeholders = vec!["LOWER(?)"; cleaned.len()].join(", ");
                where_clauses.push(format!(
                    "course_id IN (SELECT id FROM courses WHERE LOWER(term_name) IN ({placeholders}))"
                ));
                for t in cleaned {
                    filter_params.push(SqlValue::Text(t.to_string()));
                }
            }
        } else if let Some(ref term) = f.term_name {
            if !term.trim().is_empty() {
                where_clauses.push(
                    "course_id IN (SELECT id FROM courses WHERE LOWER(term_name) = LOWER(?))"
                        .to_string(),
                );
                filter_params.push(SqlValue::Text(term.trim().to_string()));
            }
        }
    }

    let where_sql = where_clauses.join(" AND ");

    let (total_hits, hits) = db.with_conn(|conn| {
        let count_sql = format!("SELECT COUNT(*) FROM search_index WHERE {where_sql}");
        let total: i64 = conn.query_row(
            &count_sql,
            rusqlite::params_from_iter(filter_params.iter()),
            |r| r.get(0),
        )?;

        let select_sql = format!(
            "SELECT
                entity_kind,
                entity_id,
                course_id,
                course_label,
                title,
                snippet(search_index, 5, '<mark>', '</mark>', '…', 24) AS body_snippet,
                snippet(search_index, 4, '<mark>', '</mark>', '…', 24) AS title_snippet,
                bm25(search_index, 0.0, 0.0, 0.0, 1.0, 5.0, 1.0) AS rank
             FROM search_index
             WHERE {where_sql}
             ORDER BY rank ASC
             LIMIT ? OFFSET ?"
        );

        let mut select_params = filter_params.clone();
        select_params.push(SqlValue::Integer(limit));
        select_params.push(SqlValue::Integer(offset));

        let mut stmt = conn.prepare(&select_sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(select_params.iter()), |row| {
            let kind_str: String = row.get(0)?;
            let entity_kind = search_entity_kind_from_str(&kind_str);
            let entity_id: String = row.get(1)?;
            let course_id: i64 = row.get(2)?;
            let course_label: String = row.get(3)?;
            let title: String = row.get(4)?;
            let body_snippet: String = row.get(5)?;
            let title_snippet: String = row.get(6)?;
            let rank: f64 = row.get(7)?;

            let snippet = if body_snippet.contains("<mark>") || !body_snippet.trim().is_empty() {
                body_snippet
            } else {
                title_snippet
            };

            Ok((
                entity_kind,
                entity_id,
                course_id,
                course_label,
                title,
                snippet,
                rank,
            ))
        })?;

        let mut hydrated = Vec::new();
        for r in rows {
            let (entity_kind, entity_id, course_id, course_label, title, snippet, rank) = r?;
            let meta = hydrate_search_hit_metadata(conn, entity_kind, &entity_id)?;
            let asset_url = meta.local_path.as_deref().map(asset_url_for_relative_path);
            hydrated.push(SearchHit {
                entity_kind,
                entity_id,
                course_id,
                course_label,
                title,
                snippet,
                rank,
                local_path: meta.local_path,
                asset_url,
                target_assignment_id: meta.target_assignment_id,
                external_submission_id: meta.external_submission_id,
            });
        }

        Ok((total.max(0) as usize, hydrated))
    })?;

    Ok(SearchResponse {
        query: query.to_string(),
        total_hits,
        elapsed_ms: start.elapsed().as_millis() as u64,
        hits,
    })
}

#[derive(Debug, Default)]
struct HydratedSearchMeta {
    local_path: Option<String>,
    target_assignment_id: Option<i64>,
    external_submission_id: Option<String>,
}

fn hydrate_search_hit_metadata(
    conn: &Connection,
    entity_kind: SearchEntityKind,
    entity_id: &str,
) -> LockerResult<HydratedSearchMeta> {
    match entity_kind {
        SearchEntityKind::Course => {
            let local_path = if let Ok(cid) = entity_id.parse::<i64>() {
                conn.query_row(
                    "SELECT syllabus_md_path FROM courses WHERE id = ?1",
                    params![cid],
                    |r| r.get(0),
                )
                .optional()?
                .flatten()
            } else {
                None
            };
            Ok(HydratedSearchMeta {
                local_path,
                ..Default::default()
            })
        }
        SearchEntityKind::Page => {
            let local_path = conn
                .query_row(
                    "SELECT local_md_path FROM pages WHERE id = ?1",
                    params![entity_id],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            Ok(HydratedSearchMeta {
                local_path,
                ..Default::default()
            })
        }
        SearchEntityKind::File => {
            if let Ok(fid) = entity_id.parse::<i64>() {
                if let Some(p) = conn
                    .query_row(
                        "SELECT local_path FROM files WHERE id = ?1",
                        params![fid],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten()
                {
                    return Ok(HydratedSearchMeta {
                        local_path: Some(p),
                        ..Default::default()
                    });
                }
            }
            let local_path = conn
                .query_row(
                    "SELECT local_path FROM linked_resources WHERE id = ?1",
                    params![entity_id],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            Ok(HydratedSearchMeta {
                local_path,
                ..Default::default()
            })
        }
        SearchEntityKind::Assignment => {
            if let Ok(aid) = entity_id.parse::<i64>() {
                let local_path = conn
                    .query_row(
                        "SELECT local_md_path FROM assignments WHERE id = ?1",
                        params![aid],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                Ok(HydratedSearchMeta {
                    local_path,
                    target_assignment_id: Some(aid),
                    external_submission_id: None,
                })
            } else {
                Ok(HydratedSearchMeta::default())
            }
        }
        SearchEntityKind::Submission => {
            if let Some(att_str) = entity_id.strip_prefix("attachment:") {
                if let Ok(att_or_assign_id) = att_str.parse::<i64>() {
                    if let Some((local_path, assignment_id)) = conn
                        .query_row(
                            "SELECT sa.local_path, sa.assignment_id
                             FROM submission_attachments sa
                             WHERE sa.id = ?1",
                            params![att_or_assign_id],
                            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?)),
                        )
                        .optional()?
                    {
                        return Ok(HydratedSearchMeta {
                            local_path,
                            target_assignment_id: Some(assignment_id),
                            external_submission_id: None,
                        });
                    }
                    return Ok(HydratedSearchMeta {
                        local_path: None,
                        target_assignment_id: Some(att_or_assign_id),
                        external_submission_id: None,
                    });
                }
                return Ok(HydratedSearchMeta::default());
            }
            if let Some(catt_str) = entity_id.strip_prefix("comment_attachment:") {
                if let Ok(catt_id) = catt_str.parse::<i64>() {
                    if let Some((local_path, assignment_id_opt)) = conn
                        .query_row(
                            "SELECT sca.local_path, COALESCE(s.assignment_id, sca.assignment_id)
                             FROM submission_comment_attachments sca
                             LEFT JOIN submission_comments sc ON sc.id = sca.comment_id
                             LEFT JOIN submissions s ON s.id = COALESCE(sc.submission_id, sca.submission_id)
                             WHERE sca.id = ?1",
                            params![catt_id],
                            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<i64>>(1)?)),
                        )
                        .optional()?
                    {
                        return Ok(HydratedSearchMeta {
                            local_path,
                            target_assignment_id: assignment_id_opt,
                            external_submission_id: None,
                        });
                    }
                }
                return Ok(HydratedSearchMeta::default());
            }
            if let Some(ext_file_id) = entity_id.strip_prefix("external_submission_file:") {
                if let Some((local_path, assignment_id_opt, ext_sub_id)) = conn
                    .query_row(
                        "SELECT esf.local_path, es.assignment_id, es.id
                         FROM external_submission_files esf
                         JOIN external_submissions es ON es.id = esf.external_submission_id
                         WHERE esf.id = ?1",
                        params![ext_file_id],
                        |r| {
                            Ok((
                                r.get::<_, Option<String>>(0)?,
                                r.get::<_, Option<i64>>(1)?,
                                r.get::<_, String>(2)?,
                            ))
                        },
                    )
                    .optional()?
                {
                    return Ok(HydratedSearchMeta {
                        local_path,
                        target_assignment_id: assignment_id_opt,
                        external_submission_id: Some(ext_sub_id),
                    });
                }
                return Ok(HydratedSearchMeta::default());
            }
            if let Some(ext_sub_id) = entity_id.strip_prefix("external_submission_feedback:") {
                if let Some((local_path, assignment_id_opt, resolved_id)) = conn
                    .query_row(
                        "SELECT feedback_md_path, assignment_id, id
                         FROM external_submissions
                         WHERE id = ?1",
                        params![ext_sub_id],
                        |r| {
                            Ok((
                                r.get::<_, Option<String>>(0)?,
                                r.get::<_, Option<i64>>(1)?,
                                r.get::<_, String>(2)?,
                            ))
                        },
                    )
                    .optional()?
                {
                    return Ok(HydratedSearchMeta {
                        local_path,
                        target_assignment_id: assignment_id_opt,
                        external_submission_id: Some(resolved_id),
                    });
                }
                return Ok(HydratedSearchMeta::default());
            }
            if let Ok(sid) = entity_id.parse::<i64>() {
                let sub_row: Option<(i64, Option<String>)> = conn
                    .query_row(
                        "SELECT assignment_id, feedback_md_path FROM submissions WHERE id = ?1",
                        params![sid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let att_path: Option<String> = conn
                    .query_row(
                        "SELECT local_path FROM submission_attachments
                         WHERE submission_id = ?1 AND local_path IS NOT NULL
                         ORDER BY id ASC LIMIT 1",
                        params![sid],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                let (target_assignment_id, feedback_path) = match sub_row {
                    Some((aid, fb)) => (Some(aid), fb),
                    None => (None, None),
                };
                Ok(HydratedSearchMeta {
                    local_path: att_path.or(feedback_path),
                    target_assignment_id,
                    external_submission_id: None,
                })
            } else {
                Ok(HydratedSearchMeta::default())
            }
        }
        SearchEntityKind::Post => {
            let local_path = if let Ok(pid) = entity_id.parse::<i64>() {
                conn.query_row(
                    "SELECT local_md_path FROM posts WHERE id = ?1",
                    params![pid],
                    |r| r.get(0),
                )
                .optional()?
                .flatten()
            } else {
                None
            };
            Ok(HydratedSearchMeta {
                local_path,
                ..Default::default()
            })
        }
        SearchEntityKind::Article => {
            let local_path = conn
                .query_row(
                    "SELECT COALESCE(local_path, snapshot_path) FROM linked_resources WHERE id = ?1",
                    params![entity_id],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            Ok(HydratedSearchMeta {
                local_path,
                ..Default::default()
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        deterministic_institution_id, deterministic_linked_resource_id, UpsertAssignment,
        UpsertCourse, UpsertFile, UpsertInstitution, UpsertLinkedResource, UpsertPage, UpsertPost,
        UpsertPostReply, UpsertSubmission, UpsertSubmissionAttachment, UpsertSubmissionComment,
    };
    use crate::models::{AuthMethod, CourseSyncStatus, EnrollmentState, PostType};
    use crate::search::extractor::create_simple_pdf_bytes;
    use crate::vault::fs_ops::{atomic_write_bytes, atomic_write_str};
    use std::io::{Cursor, Write};
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn make_docx(text: &str) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut w = ZipWriter::new(&mut buf);
            w.start_file("word/document.xml", SimpleFileOptions::default())
                .unwrap();
            let xml = format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body></w:document>"#
            );
            w.write_all(xml.as_bytes()).unwrap();
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn fts5_query_sanitizer_never_errors_on_special_inputs() {
        let db = Database::open_in_memory().unwrap();
        upsert_search_document(
            &db,
            &SearchDocument {
                entity_kind: SearchEntityKind::Page,
                entity_id: "101:intro".into(),
                course_id: 101,
                course_label: "2025 Fall · CS-101".into(),
                title: "CS-101 C++ Pointers".into(),
                body: "Learning C++ templates and O(n log n) sorting in CS-101.".into(),
            },
        )
        .unwrap();

        let tricky_inputs = [
            "C++",
            "CS-101",
            "O(n log n)",
            "\"scaled dot-product\"",
            "\"unmatched quote",
            "AND OR NOT NEAR",
            "foo:bar baz* (test)",
            "*** --- ??? \"\"",
            "",
            "   ",
        ];

        for q in tricky_inputs {
            let res = search_query(&db, q, None)
                .unwrap_or_else(|e| panic!("query `{q}` should not fail: {e}"));
            if q == "C++" || q == "CS-101" {
                assert_eq!(res.total_hits, 1, "expected match for `{q}`");
            }
        }
    }

    #[test]
    fn reindex_course_and_search_pdf_docx_markdown_and_submissions() {
        let vault = TempDir::new().expect("vault");
        let db = Database::open(vault.path()).expect("db");

        let inst_id = deterministic_institution_id("https://canvas.university.edu");
        db.upsert_institution(&UpsertInstitution {
            id: inst_id.clone(),
            base_url: "https://canvas.university.edu".into(),
            display_name: "State U".into(),
            auth_method: AuthMethod::Demo,
            canvas_user_id: Some(7),
            user_name: Some("Student".into()),
            user_email: None,
            user_avatar_url: None,
            last_verified_at: None,
        })
        .unwrap();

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
            instructor_names: vec!["Prof. Turing".into()],
            syllabus_html: Some("<p>Course policies and grading rubric.</p>".into()),
            syllabus_md_path: None,
            accent_hue: None,
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: None,
            raw_json: None,
        })
        .unwrap();

        // 1. Real synthesized PDF on disk
        let pdf_rel = "2025 Fall/CS 101 - Intro to Systems/Readings/attention.pdf";
        let pdf_bytes = create_simple_pdf_bytes(
            "Transformers replace recurrence with scaled dot-product attention.",
        );
        atomic_write_bytes(&vault.path().join(pdf_rel), &pdf_bytes).unwrap();
        let lr_pdf_id =
            deterministic_linked_resource_id(101, "https://arxiv.org/pdf/1706.03762.pdf");
        db.upsert_linked_resource(&UpsertLinkedResource {
            id: lr_pdf_id.clone(),
            course_id: 101,
            original_url: "https://arxiv.org/pdf/1706.03762.pdf".into(),
            final_url: None,
            title: Some("Attention Paper".into()),
            anchor_text: None,
            tier: LinkedResourceTier::ExternalFile,
            status: LinkedResourceStatus::Downloaded,
            content_type: Some("application/pdf".into()),
            size_bytes: Some(pdf_bytes.len() as i64),
            local_path: Some(pdf_rel.into()),
            snapshot_path: None,
            reading_time_min: None,
            http_status: Some(200),
            error_message: None,
            fetched_at: None,
        })
        .unwrap();

        // 2. Real DOCX Canvas file on disk
        let docx_rel = "2025 Fall/CS 101 - Intro to Systems/Files/study-guide.docx";
        let docx_bytes = make_docx("Multi-level page tables and inverted page table hashing.");
        atomic_write_bytes(&vault.path().join(docx_rel), &docx_bytes).unwrap();
        db.upsert_file(&UpsertFile {
            id: 5002,
            course_id: 101,
            folder_path: None,
            display_name: "Midterm Study Guide.docx".into(),
            filename: "study-guide.docx".into(),
            content_type: "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                .into(),
            size_bytes: docx_bytes.len() as i64,
            source_url: None,
            canvas_updated_at: None,
            discovered_via: "files_api".into(),
            local_path: Some(docx_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        // 3. Markdown Canvas page
        let page_rel = "2025 Fall/CS 101 - Intro to Systems/Pages/Week 4.md";
        atomic_write_str(
            &vault.path().join(page_rel),
            "# Week 4\nRead about cache coherence protocols.",
        )
        .unwrap();
        db.upsert_page(&UpsertPage {
            id: "101:week-4".into(),
            course_id: 101,
            canvas_page_id: Some(1),
            slug: "week-4".into(),
            title: "Week 4 Readings".into(),
            html_url: None,
            updated_at: None,
            local_md_path: Some(page_rel.into()),
            snapshot_path: None,
            body_markdown: Some("Read about cache coherence protocols.".into()),
            is_front_page: false,
        })
        .unwrap();

        // 4. Assignment + Student Submission + Submitted PDF + Instructor Comment
        let report_rel =
            "2025 Fall/CS 101 - Intro to Systems/Assignments/HW 01/My Submission/report.pdf";
        let report_pdf = create_simple_pdf_bytes(
            "Our segregated free list allocator achieved 94 percent memory utilization.",
        );
        atomic_write_bytes(&vault.path().join(report_rel), &report_pdf).unwrap();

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
            local_md_path: None,
            snapshot_path: None,
            description_md: Some("Write a dynamic memory allocator in C.".into()),
        })
        .unwrap();

        db.upsert_submission(&UpsertSubmission {
            id: 6101,
            assignment_id: 6001,
            course_id: 101,
            attempt: Some(1),
            workflow_state: Some("graded".into()),
            submission_type: Some("online_upload".into()),
            submitted_at: Some("2025-10-10T12:00:00Z".into()),
            graded_at: None,
            score: Some(98.0),
            grade: Some("A+".into()),
            late: false,
            missing: false,
            body_html: None,
            body_md: None,
            submitted_url: None,
            rubric_assessment_json: None,
            feedback_md_path: None,
        })
        .unwrap();

        db.upsert_submission_attachment(&UpsertSubmissionAttachment {
            id: 6201,
            submission_id: 6101,
            assignment_id: 6001,
            course_id: 101,
            display_name: "report.pdf".into(),
            filename: "report.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: report_pdf.len() as i64,
            source_url: None,
            local_path: Some(report_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        db.replace_submission_comments(
            6101,
            &[UpsertSubmissionComment {
                id: 6301,
                submission_id: 6101,
                author_name: "Prof. Turing".into(),
                author_id: Some(1),
                created_at: None,
                comment_text: "Outstanding boundary-tag coalescing implementation!".into(),
            }],
        )
        .unwrap();

        // 5. Discussion Post + Reply
        db.upsert_post(&UpsertPost {
            id: 8001,
            course_id: 101,
            post_type: PostType::Discussion,
            title: "Project Ideas".into(),
            author_name: Some("Prof. Turing".into()),
            posted_at: None,
            html_url: None,
            body_markdown: Some("Share your kernel project proposals.".into()),
            local_md_path: None,
            snapshot_path: None,
            reply_count: 1,
        })
        .unwrap();
        db.replace_post_replies(
            8001,
            &[UpsertPostReply {
                id: 8101,
                post_id: 8001,
                parent_reply_id: None,
                author_name: Some("Student".into()),
                created_at: None,
                message_md: "I want to build a lock-free ringbuffer.".into(),
            }],
        )
        .unwrap();

        // Reindex entire course!
        let count = reindex_course(&db, vault.path(), 101).expect("reindex course");
        assert_eq!(count, 7);
        assert!(db.get_file(5002).unwrap().unwrap().extracted_text_indexed);

        // Search phrase that exists ONLY inside the external PDF!
        let pdf_hits = search_query(&db, "\"scaled dot-product attention\"", None).unwrap();
        assert_eq!(pdf_hits.total_hits, 1);
        assert_eq!(pdf_hits.hits[0].entity_kind, SearchEntityKind::File);
        assert_eq!(pdf_hits.hits[0].entity_id, lr_pdf_id);
        assert!(pdf_hits.hits[0].snippet.contains("<mark>"));
        assert_eq!(pdf_hits.hits[0].local_path.as_deref(), Some(pdf_rel));
        assert!(pdf_hits.hits[0].asset_url.is_some());

        // Search phrase inside DOCX file!
        let docx_hits = search_query(&db, "inverted page table", None).unwrap();
        assert_eq!(docx_hits.total_hits, 1);
        assert_eq!(docx_hits.hits[0].entity_id, "5002");
        assert!(docx_hits.hits[0].snippet.contains("<mark>"));

        // Search phrase inside student submission comment AND submitted PDF!
        let sub_comment_hits = search_query(
            &db,
            "coalescing",
            Some(&SearchFilters {
                entity_kinds: Some(vec![SearchEntityKind::Submission]),
                term_name: Some("2025 Fall".into()),
                ..Default::default()
            }),
        )
        .unwrap();
        assert_eq!(sub_comment_hits.total_hits, 1);
        assert_eq!(sub_comment_hits.hits[0].entity_id, "6101");
        assert!(sub_comment_hits.hits[0]
            .snippet
            .contains("<mark>coalescing</mark>"));

        let sub_pdf_hits = search_query(&db, "segregated free list", None).unwrap();
        assert_eq!(sub_pdf_hits.total_hits, 1);
        assert_eq!(
            sub_pdf_hits.hits[0].entity_kind,
            SearchEntityKind::Submission
        );
        assert_eq!(sub_pdf_hits.hits[0].local_path.as_deref(), Some(report_rel));

        // Search inside discussion reply!
        let reply_hits = search_query(&db, "ringbuffer", None).unwrap();
        assert_eq!(reply_hits.total_hits, 1);
        assert_eq!(reply_hits.hits[0].entity_kind, SearchEntityKind::Post);

        // Term filter excluding hits
        let wrong_term = search_query(
            &db,
            "attention",
            Some(&SearchFilters {
                term_name: Some("2024 Spring".into()),
                ..Default::default()
            }),
        )
        .unwrap();
        assert_eq!(wrong_term.total_hits, 0);

        // Manual attachment upgrade + single linked resource indexing makes PDF immediately searchable
        let locked_id =
            deterministic_linked_resource_id(101, "https://journal.example.org/paywalled");
        db.upsert_linked_resource(&UpsertLinkedResource {
            id: locked_id.clone(),
            course_id: 101,
            original_url: "https://journal.example.org/paywalled".into(),
            final_url: None,
            title: Some("Paywalled Paper".into()),
            anchor_text: Some("Paywalled Paper".into()),
            tier: LinkedResourceTier::Bookmark,
            status: LinkedResourceStatus::Paywalled,
            content_type: None,
            size_bytes: None,
            local_path: None,
            snapshot_path: None,
            reading_time_min: None,
            http_status: Some(403),
            error_message: None,
            fetched_at: None,
        })
        .unwrap();

        let manual_rel = "2025 Fall/CS 101 - Intro to Systems/Readings/paywalled-manual.pdf";
        let manual_pdf =
            create_simple_pdf_bytes("Zero-copy ring buffers eliminate kernel bounces.");
        atomic_write_bytes(&vault.path().join(manual_rel), &manual_pdf).unwrap();
        db.upgrade_linked_resource_manual_attachment(
            &locked_id,
            manual_rel,
            "application/pdf",
            manual_pdf.len() as i64,
            None,
        )
        .unwrap();
        assert!(index_single_linked_resource(&db, vault.path(), &locked_id).unwrap());

        let manual_hits = search_query(&db, "kernel bounces", None).unwrap();
        assert_eq!(manual_hits.total_hits, 1);
        assert_eq!(manual_hits.hits[0].entity_id, locked_id);
        assert_eq!(manual_hits.hits[0].local_path.as_deref(), Some(manual_rel));

        // Delete document removes it cleanly
        delete_search_document(&db, SearchEntityKind::Post, "8001").unwrap();
        assert_eq!(search_query(&db, "ringbuffer", None).unwrap().total_hits, 0);
    }

    #[test]
    fn search_query_hydrates_target_assignment_and_external_submission_paths() {
        use crate::db::{
            UpsertExternalSubmission, UpsertExternalSubmissionFile,
            UpsertSubmissionCommentAttachment,
        };

        let vault = TempDir::new().expect("vault");
        let db = Database::open(vault.path()).expect("db");

        let inst_id = deterministic_institution_id("https://canvas.university.edu");
        db.upsert_institution(&UpsertInstitution {
            id: inst_id.clone(),
            base_url: "https://canvas.university.edu".into(),
            display_name: "State U".into(),
            auth_method: AuthMethod::Demo,
            canvas_user_id: Some(7),
            user_name: Some("Student".into()),
            user_email: None,
            user_avatar_url: None,
            last_verified_at: None,
        })
        .unwrap();

        db.upsert_course(&UpsertCourse {
            id: 101,
            institution_id: inst_id,
            course_code: "CS 4510".into(),
            name: "Automata".into(),
            term_id: Some(1),
            term_name: "2025 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec!["Prof. Turing".into()],
            syllabus_html: None,
            syllabus_md_path: None,
            accent_hue: None,
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: None,
            raw_json: None,
        })
        .unwrap();

        let assign_md = "2025 Fall/CS 4510 - Automata/Assignments/HW 1/HW 1.md";
        db.upsert_assignment(&UpsertAssignment {
            id: 5001,
            course_id: 101,
            name: "HW 1".into(),
            html_url: None,
            due_at: None,
            points_possible: Some(100.0),
            submission_types: vec!["online_upload".into()],
            rubric_json: None,
            updated_at: None,
            local_md_path: Some(assign_md.into()),
            snapshot_path: None,
            description_md: Some("NFA to DFA conversion".into()),
        })
        .unwrap();

        let sub_fb = "2025 Fall/CS 4510 - Automata/Assignments/HW 1/My Submission/Feedback.md";
        db.upsert_submission(&UpsertSubmission {
            id: 6001,
            assignment_id: 5001,
            course_id: 101,
            attempt: Some(1),
            workflow_state: Some("graded".into()),
            submission_type: Some("online_upload".into()),
            submitted_at: Some("2025-10-01T12:00:00Z".into()),
            graded_at: Some("2025-10-02T12:00:00Z".into()),
            score: Some(95.0),
            grade: Some("A".into()),
            late: false,
            missing: false,
            body_html: None,
            body_md: None,
            submitted_url: None,
            rubric_assessment_json: None,
            feedback_md_path: Some(sub_fb.into()),
        })
        .unwrap();

        let att_rel = "2025 Fall/CS 4510 - Automata/Assignments/HW 1/My Submission/hw1_sol.pdf";
        db.upsert_submission_attachment(&UpsertSubmissionAttachment {
            id: 7001,
            submission_id: 6001,
            assignment_id: 5001,
            course_id: 101,
            display_name: "hw1_sol.pdf".into(),
            filename: "hw1_sol.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 1234,
            source_url: None,
            local_path: Some(att_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        db.replace_submission_comments(
            6001,
            &[UpsertSubmissionComment {
                id: 8001,
                submission_id: 6001,
                author_name: "TA Ada".into(),
                author_id: Some(99),
                created_at: Some("2025-10-02T12:00:00Z".into()),
                comment_text: "See annotated proof PDF".into(),
            }],
        )
        .unwrap();

        let catt_rel =
            "2025 Fall/CS 4510 - Automata/Assignments/HW 1/My Submission/Comments/ta_notes.pdf";
        db.upsert_submission_comment_attachment_with_canvas_id(
            &UpsertSubmissionCommentAttachment {
                id: 8101,
                comment_id: 8001,
                submission_id: 6001,
                assignment_id: 5001,
                course_id: 101,
                display_name: "ta_notes.pdf".into(),
                filename: "ta_notes.pdf".into(),
                content_type: "application/pdf".into(),
                size_bytes: 2048,
                source_url: None,
                local_path: Some(catt_rel.into()),
                sha256: None,
                download_status: "downloaded".into(),
                error_message: None,
            },
            8101,
        )
        .unwrap();

        // External submission (linked to assignment 5001) + unmatched external submission (assignment_id = None)
        let ext_fb_rel =
            "2025 Fall/CS 4510 - Automata/Assignments/HW 1/My Submission/Gradescope Feedback.md";
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "ext-sub-linked".into(),
            course_id: Some(101),
            assignment_id: Some(5001),
            external_course_link_id: None,
            platform: "gradescope".into(),
            external_assignment_id: Some("gs-a1".into()),
            external_submission_id: Some("gs-s1".into()),
            title: "HW 1 Gradescope".into(),
            source_url: None,
            status: Some("graded".into()),
            score: Some(92.0),
            max_score: Some(100.0),
            submitted_at: None,
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: Some(ext_fb_rel.into()),
            synced_at: "2025-10-03T00:00:00Z".into(),
        })
        .unwrap();

        let ext_file_rel =
            "2025 Fall/CS 4510 - Automata/Assignments/HW 1/My Submission/Gradescope/HW 1 Graded.pdf";
        db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
            id: "ext-file-linked".into(),
            external_submission_id: "ext-sub-linked".into(),
            course_id: Some(101),
            file_role: "graded_pdf".into(),
            display_name: "HW 1 Graded.pdf".into(),
            filename: "HW 1 Graded.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 4096,
            source_url: None,
            local_path: Some(ext_file_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "ext-sub-unmatched".into(),
            course_id: Some(101),
            assignment_id: None,
            external_course_link_id: None,
            platform: "gradescope".into(),
            external_assignment_id: Some("801099".into()),
            external_submission_id: Some("901099".into()),
            title: "Project 1".into(),
            source_url: None,
            status: Some("graded".into()),
            score: None,
            max_score: None,
            submitted_at: None,
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: None,
            synced_at: "2025-10-03T00:00:00Z".into(),
        })
        .unwrap();

        let unmatched_file_rel =
            "2025 Fall/CS 4510 - Automata/External/Gradescope/Project 1/dfa.rs";
        db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
            id: "ext-file-unmatched".into(),
            external_submission_id: "ext-sub-unmatched".into(),
            course_id: Some(101),
            file_role: "code_file".into(),
            display_name: "dfa.rs".into(),
            filename: "dfa.rs".into(),
            content_type: "text/plain".into(),
            size_bytes: 512,
            source_url: None,
            local_path: Some(unmatched_file_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        // Index one document for every entity_id format
        for doc in [
            SearchDocument {
                entity_kind: SearchEntityKind::Submission,
                entity_id: "attachment:7001".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 4510".into(),
                title: "hw1_sol.pdf".into(),
                body: "unique_native_attachment_token_alpha".into(),
            },
            SearchDocument {
                entity_kind: SearchEntityKind::Submission,
                entity_id: "comment_attachment:8101".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 4510".into(),
                title: "ta_notes.pdf".into(),
                body: "unique_comment_attachment_token_beta".into(),
            },
            SearchDocument {
                entity_kind: SearchEntityKind::Submission,
                entity_id: "external_submission_file:ext-file-linked".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 4510".into(),
                title: "HW 1 Graded.pdf".into(),
                body: "unique_ext_file_linked_token_gamma".into(),
            },
            SearchDocument {
                entity_kind: SearchEntityKind::Submission,
                entity_id: "external_submission_file:ext-file-unmatched".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 4510".into(),
                title: "Project 1: dfa.rs".into(),
                body: "unique_ext_file_unmatched_token_delta".into(),
            },
            SearchDocument {
                entity_kind: SearchEntityKind::Submission,
                entity_id: "external_submission_feedback:ext-sub-linked".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 4510".into(),
                title: "HW 1 Gradescope Feedback".into(),
                body: "unique_ext_feedback_token_epsilon".into(),
            },
            SearchDocument {
                entity_kind: SearchEntityKind::Submission,
                entity_id: "6001".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 4510".into(),
                title: "My Submission: HW 1".into(),
                body: "unique_numeric_submission_token_zeta".into(),
            },
            SearchDocument {
                entity_kind: SearchEntityKind::Assignment,
                entity_id: "5001".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 4510".into(),
                title: "HW 1".into(),
                body: "unique_assignment_token_theta".into(),
            },
        ] {
            upsert_search_document(&db, &doc).unwrap();
        }

        let expected_prefix = format!("{}/", crate::db::LOCKER_ASSET_ORIGIN);

        // 1. attachment:<att_id>
        let h_att = &search_query(&db, "unique_native_attachment_token_alpha", None)
            .unwrap()
            .hits[0];
        assert_eq!(h_att.target_assignment_id, Some(5001));
        assert_eq!(h_att.external_submission_id, None);
        assert_eq!(h_att.local_path.as_deref(), Some(att_rel));
        assert!(h_att
            .asset_url
            .as_deref()
            .unwrap_or("")
            .starts_with(&expected_prefix));

        // 2. comment_attachment:<sca_id>
        let h_catt = &search_query(&db, "unique_comment_attachment_token_beta", None)
            .unwrap()
            .hits[0];
        assert_eq!(h_catt.target_assignment_id, Some(5001));
        assert_eq!(h_catt.external_submission_id, None);
        assert_eq!(h_catt.local_path.as_deref(), Some(catt_rel));
        assert!(h_catt
            .asset_url
            .as_deref()
            .unwrap_or("")
            .starts_with(&expected_prefix));

        // 3. external_submission_file:<file_id> (linked to Canvas assignment)
        let h_ef = &search_query(&db, "unique_ext_file_linked_token_gamma", None)
            .unwrap()
            .hits[0];
        assert_eq!(h_ef.target_assignment_id, Some(5001));
        assert_eq!(
            h_ef.external_submission_id.as_deref(),
            Some("ext-sub-linked")
        );
        assert_eq!(h_ef.local_path.as_deref(), Some(ext_file_rel));
        assert!(h_ef
            .asset_url
            .as_deref()
            .unwrap_or("")
            .starts_with(&expected_prefix));

        // 4. external_submission_file:<file_id> (unmatched assignment_id = None)
        let h_ef_un = &search_query(&db, "unique_ext_file_unmatched_token_delta", None)
            .unwrap()
            .hits[0];
        assert_eq!(h_ef_un.target_assignment_id, None);
        assert_eq!(
            h_ef_un.external_submission_id.as_deref(),
            Some("ext-sub-unmatched")
        );
        assert_eq!(h_ef_un.local_path.as_deref(), Some(unmatched_file_rel));
        assert!(h_ef_un
            .asset_url
            .as_deref()
            .unwrap_or("")
            .starts_with(&expected_prefix));

        // 5. external_submission_feedback:<sub_id>
        let h_fb = &search_query(&db, "unique_ext_feedback_token_epsilon", None)
            .unwrap()
            .hits[0];
        assert_eq!(h_fb.target_assignment_id, Some(5001));
        assert_eq!(
            h_fb.external_submission_id.as_deref(),
            Some("ext-sub-linked")
        );
        assert_eq!(h_fb.local_path.as_deref(), Some(ext_fb_rel));
        assert!(h_fb
            .asset_url
            .as_deref()
            .unwrap_or("")
            .starts_with(&expected_prefix));

        // 6. numeric submission id -> resolves target_assignment_id cleanly
        let h_num = &search_query(&db, "unique_numeric_submission_token_zeta", None)
            .unwrap()
            .hits[0];
        assert_eq!(h_num.target_assignment_id, Some(5001));
        assert_eq!(h_num.external_submission_id, None);
        assert_eq!(h_num.local_path.as_deref(), Some(att_rel));

        // 7. Assignment hit backward-compatibility
        let h_asgn = &search_query(&db, "unique_assignment_token_theta", None)
            .unwrap()
            .hits[0];
        assert_eq!(h_asgn.entity_kind, SearchEntityKind::Assignment);
        assert_eq!(h_asgn.target_assignment_id, Some(5001));
        assert_eq!(h_asgn.local_path.as_deref(), Some(assign_md));
    }
}
