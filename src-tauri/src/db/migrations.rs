use rusqlite::Connection;

use crate::error::LockerResult;

/// Pragmas applied to every SQLite connection opened by Locker.
pub const CONNECTION_PRAGMAS: &str = "
PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA busy_timeout = 5000;
";

/// A versioned schema migration.
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
    /// Set to `true` when the migration rebuilds tables referenced by foreign keys and
    /// therefore requires `PRAGMA foreign_keys = OFF` outside the transaction (followed by
    /// `PRAGMA foreign_keys = ON` and `PRAGMA foreign_key_check` after commit).
    pub disable_foreign_keys: bool,
}

/// Ordered list of all database migrations.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "0001_initial_schema",
        sql: MIGRATION_0001_INITIAL_SCHEMA,
        disable_foreign_keys: false,
    },
    Migration {
        version: 2,
        name: "0002_multi_account",
        sql: MIGRATION_0002_MULTI_ACCOUNT,
        disable_foreign_keys: true,
    },
    Migration {
        version: 3,
        name: "0003_external_platforms",
        sql: MIGRATION_0003_EXTERNAL_PLATFORMS,
        disable_foreign_keys: false,
    },
    Migration {
        version: 4,
        name: "0004_gemini_notebooks",
        sql: MIGRATION_0004_GEMINI_NOTEBOOKS,
        disable_foreign_keys: false,
    },
    Migration {
        version: 5,
        name: "0005_auto_sync_and_fast_resync",
        sql: MIGRATION_0005_AUTO_SYNC_AND_FAST_RESYNC,
        disable_foreign_keys: false,
    },
];

/// Initial Locker v1 SQLite + FTS5 schema.
pub const MIGRATION_0001_INITIAL_SCHEMA: &str = r#"
-- 1. Institutions & Settings
CREATE TABLE institutions (
    id              TEXT PRIMARY KEY,          -- deterministic hash of normalized base_url
    base_url        TEXT NOT NULL UNIQUE,      -- e.g. "https://canvas.university.edu"
    display_name    TEXT NOT NULL,
    auth_method     TEXT NOT NULL,             -- "sso_cookie" | "pat" | "demo"
    canvas_user_id  INTEGER,
    user_name       TEXT,
    user_email      TEXT,
    user_avatar_url TEXT,
    last_verified_at TEXT,
    created_at      TEXT NOT NULL
);

CREATE TABLE vault_settings (
    key             TEXT PRIMARY KEY,
    value_json      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);

-- 2. Courses
CREATE TABLE courses (
    id               INTEGER PRIMARY KEY,      -- Canvas course ID
    institution_id   TEXT NOT NULL REFERENCES institutions(id) ON DELETE CASCADE,
    course_code      TEXT NOT NULL,
    name             TEXT NOT NULL,
    term_id          INTEGER,
    term_name        TEXT NOT NULL DEFAULT 'Undated',
    enrollment_state TEXT NOT NULL,            -- "active" | "completed" | "invited" | "other"
    workflow_state   TEXT NOT NULL,            -- "available" | "completed" | "unpublished"
    start_at         TEXT,
    end_at           TEXT,
    instructor_names TEXT,                     -- JSON array of strings
    syllabus_html    TEXT,
    syllabus_md_path TEXT,                     -- Vault-relative path
    accent_hue       INTEGER NOT NULL DEFAULT 220, -- Deterministic Aurora palette seed
    selected_for_sync INTEGER NOT NULL DEFAULT 1,
    sync_status      TEXT NOT NULL DEFAULT 'pending', -- "pending" | "syncing" | "synced" | "partial" | "error"
    last_synced_at   TEXT,
    raw_json         TEXT
);

-- 3. Modules & Module Items
CREATE TABLE modules (
    id              INTEGER PRIMARY KEY,       -- Canvas module ID
    course_id       INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    position        INTEGER NOT NULL DEFAULT 0,
    published       INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE module_items (
    id              INTEGER PRIMARY KEY,       -- Canvas module item ID
    module_id       INTEGER NOT NULL REFERENCES modules(id) ON DELETE CASCADE,
    course_id       INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    title           TEXT NOT NULL,
    item_type       TEXT NOT NULL,             -- "File" | "Page" | "Assignment" | "Discussion" | "Quiz" | "ExternalUrl" | "ExternalTool" | "SubHeader"
    position        INTEGER NOT NULL DEFAULT 0,
    indent          INTEGER NOT NULL DEFAULT 0,
    content_id      INTEGER,                   -- Canvas ID for File/Assignment/Discussion/Quiz
    page_url        TEXT,                      -- Slug for Page items
    external_url    TEXT,
    linked_resource_id TEXT REFERENCES linked_resources(id) ON DELETE SET NULL
);

-- 4. Canvas Pages
CREATE TABLE pages (
    id              TEXT PRIMARY KEY,          -- "{course_id}:{page_slug}"
    course_id       INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    canvas_page_id  INTEGER,
    slug            TEXT NOT NULL,
    title           TEXT NOT NULL,
    html_url        TEXT,
    updated_at      TEXT,
    local_md_path   TEXT,                      -- Vault-relative path
    snapshot_path   TEXT,                      -- .locker/snapshots/... relative path
    body_markdown   TEXT,
    is_front_page   INTEGER NOT NULL DEFAULT 0,
    UNIQUE(course_id, slug)
);

-- 5. Canvas Files (native + discovered in HTML)
CREATE TABLE files (
    id              INTEGER PRIMARY KEY,       -- Canvas file ID
    course_id       INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    folder_path     TEXT,                      -- Original Canvas folder path
    display_name    TEXT NOT NULL,
    filename        TEXT NOT NULL,
    content_type    TEXT NOT NULL DEFAULT 'application/octet-stream',
    size_bytes      INTEGER NOT NULL DEFAULT 0,
    source_url      TEXT,
    canvas_updated_at TEXT,
    discovered_via  TEXT NOT NULL DEFAULT 'files_api', -- "files_api" | "module" | "html_link" | "submission"
    local_path      TEXT,                      -- Vault-relative path once downloaded
    sha256          TEXT,
    download_status TEXT NOT NULL DEFAULT 'pending', -- "pending" | "downloaded" | "failed" | "skipped"
    error_message   TEXT,
    extracted_text_indexed INTEGER NOT NULL DEFAULT 0
);

-- 6. Assignments, Student Submissions & Comments
CREATE TABLE assignments (
    id              INTEGER PRIMARY KEY,       -- Canvas assignment ID
    course_id       INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    html_url        TEXT,
    due_at          TEXT,
    points_possible REAL,
    submission_types TEXT,                     -- JSON array
    rubric_json     TEXT,                      -- JSON rubric criteria
    updated_at      TEXT,
    local_md_path   TEXT,                      -- Assignment prompt .md
    snapshot_path   TEXT,
    description_md  TEXT
);

CREATE TABLE submissions (
    id              INTEGER PRIMARY KEY,       -- Canvas submission ID (or negative synthetic ID if missing)
    assignment_id   INTEGER NOT NULL REFERENCES assignments(id) ON DELETE CASCADE,
    course_id       INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    attempt         INTEGER,
    workflow_state  TEXT,                      -- "submitted" | "graded" | "unsubmitted" | "pending_review"
    submission_type TEXT,                      -- "online_upload" | "online_text_entry" | "online_url" | "media_recording" | "none"
    submitted_at    TEXT,
    graded_at       TEXT,
    score           REAL,
    grade           TEXT,
    late            INTEGER NOT NULL DEFAULT 0,
    missing         INTEGER NOT NULL DEFAULT 0,
    body_html       TEXT,                      -- For online_text_entry
    body_md         TEXT,
    submitted_url   TEXT,                      -- For online_url
    rubric_assessment_json TEXT,
    feedback_md_path TEXT                      -- Vault-relative Feedback.md
);

CREATE TABLE submission_attachments (
    id              INTEGER PRIMARY KEY,       -- Canvas attachment ID
    submission_id   INTEGER NOT NULL REFERENCES submissions(id) ON DELETE CASCADE,
    assignment_id   INTEGER NOT NULL REFERENCES assignments(id) ON DELETE CASCADE,
    course_id       INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    display_name    TEXT NOT NULL,
    filename        TEXT NOT NULL,
    content_type    TEXT NOT NULL DEFAULT 'application/octet-stream',
    size_bytes      INTEGER NOT NULL DEFAULT 0,
    source_url      TEXT,
    local_path      TEXT,
    sha256          TEXT,
    download_status TEXT NOT NULL DEFAULT 'pending',
    error_message   TEXT
);

CREATE TABLE submission_comments (
    id              INTEGER PRIMARY KEY,       -- Canvas comment ID
    submission_id   INTEGER NOT NULL REFERENCES submissions(id) ON DELETE CASCADE,
    author_name     TEXT NOT NULL,
    author_id       INTEGER,
    created_at      TEXT,
    comment_text    TEXT NOT NULL
);

-- 7. Announcements & Discussions
CREATE TABLE posts (
    id              INTEGER PRIMARY KEY,       -- Canvas discussion topic ID
    course_id       INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    post_type       TEXT NOT NULL,             -- "announcement" | "discussion"
    title           TEXT NOT NULL,
    author_name     TEXT,
    posted_at       TEXT,
    html_url        TEXT,
    body_markdown   TEXT,
    local_md_path   TEXT,
    snapshot_path   TEXT,
    reply_count     INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE post_replies (
    id              INTEGER PRIMARY KEY,       -- Canvas entry ID
    post_id         INTEGER NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
    parent_reply_id INTEGER,
    author_name     TEXT,
    created_at      TEXT,
    message_md      TEXT NOT NULL
);

-- 8. Deep-Harvested External & Linked Resources
CREATE TABLE linked_resources (
    id              TEXT PRIMARY KEY,          -- SHA-256 hex of (course_id + normalized_url)
    course_id       INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    original_url    TEXT NOT NULL,
    final_url       TEXT,
    title           TEXT,
    anchor_text     TEXT,
    tier            TEXT NOT NULL,             -- "canvas_internal" | "external_file" | "web_article" | "bookmark"
    status          TEXT NOT NULL,             -- "pending" | "downloaded" | "archived" | "auth_required" | "streaming_embed" | "paywalled" | "too_large" | "unreachable" | "manual_attached"
    content_type    TEXT,
    size_bytes      INTEGER,
    local_path      TEXT,                      -- Vault-relative path for downloaded PDF/doc or archived article .md
    snapshot_path   TEXT,                      -- .locker/snapshots/articles/<id>.html
    reading_time_min INTEGER,
    http_status     INTEGER,
    error_message   TEXT,
    fetched_at      TEXT,
    UNIQUE(course_id, original_url)
);

-- Many-to-many map: which Canvas pages/assignments/posts reference which linked_resources or canvas files
CREATE TABLE content_references (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    course_id        INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    source_kind      TEXT NOT NULL,            -- "page" | "syllabus" | "assignment" | "post" | "module_item"
    source_id        TEXT NOT NULL,
    target_kind      TEXT NOT NULL,            -- "canvas_file" | "linked_resource" | "canvas_page"
    target_id        TEXT NOT NULL,
    link_label       TEXT,
    UNIQUE(source_kind, source_id, target_kind, target_id)
);

-- 9. Sync Runs & Checkpoints
CREATE TABLE sync_runs (
    id              TEXT PRIMARY KEY,          -- UUID
    started_at      TEXT NOT NULL,
    finished_at     TEXT,
    status          TEXT NOT NULL,             -- "running" | "paused_auth" | "completed" | "partial" | "cancelled" | "failed"
    courses_total   INTEGER NOT NULL DEFAULT 0,
    courses_done    INTEGER NOT NULL DEFAULT 0,
    files_downloaded INTEGER NOT NULL DEFAULT 0,
    articles_archived INTEGER NOT NULL DEFAULT 0,
    bookmarks_saved INTEGER NOT NULL DEFAULT 0,
    warnings_json   TEXT                       -- JSON array of non-fatal warnings
);

CREATE TABLE sync_checkpoints (
    course_id       INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    stage           TEXT NOT NULL,             -- "syllabus" | "modules" | "pages" | "files" | "assignments" | "posts" | "harvester" | "index"
    completed_at    TEXT NOT NULL,
    PRIMARY KEY (course_id, stage)
);

-- 10. Unified Full-Text Search (FTS5)
CREATE VIRTUAL TABLE search_index USING fts5(
    entity_kind,     -- "course" | "page" | "file" | "assignment" | "submission" | "post" | "article"
    entity_id,       -- stringified ID
    course_id UNINDEXED,
    course_label,    -- "2025 Fall · CS 101"
    title,
    body,            -- Markdown, extracted PDF/DOCX/PPTX text, submission comments, etc.
    tokenize = 'porter unicode61'
);

CREATE INDEX idx_files_course ON files(course_id);
CREATE INDEX idx_assignments_course ON assignments(course_id);
CREATE INDEX idx_submissions_course ON submissions(course_id);
CREATE INDEX idx_linked_resources_course ON linked_resources(course_id);
CREATE INDEX idx_content_refs_source ON content_references(source_kind, source_id);
"#;

/// Migration v2: Multi-account Canvas support, per-account session/hidden flags,
/// collision-free Canvas ID tracking across accounts, and per-account sync run metadata.
pub const MIGRATION_0002_MULTI_ACCOUNT: &str = r#"
-- 1. Rebuild `institutions` without `UNIQUE(base_url)` so multiple users on the same
--    Canvas host can coexist, and add per-account disconnect/expiry/soft-remove flags.
CREATE TABLE institutions_v2 (
    id               TEXT PRIMARY KEY,
    base_url         TEXT NOT NULL,
    display_name     TEXT NOT NULL,
    auth_method      TEXT NOT NULL,
    canvas_user_id   INTEGER,
    user_name        TEXT,
    user_email       TEXT,
    user_avatar_url  TEXT,
    last_verified_at TEXT,
    created_at       TEXT NOT NULL,
    is_disconnected  INTEGER NOT NULL DEFAULT 0,
    session_expired  INTEGER NOT NULL DEFAULT 0,
    is_hidden        INTEGER NOT NULL DEFAULT 0
);

INSERT INTO institutions_v2 (
    id, base_url, display_name, auth_method, canvas_user_id,
    user_name, user_email, user_avatar_url, last_verified_at, created_at,
    is_disconnected, session_expired, is_hidden
)
SELECT
    id, base_url, display_name, auth_method, canvas_user_id,
    user_name, user_email, user_avatar_url, last_verified_at, created_at,
    CASE
        WHEN auth_method != 'demo'
         AND EXISTS (
             SELECT 1 FROM vault_settings
             WHERE key = 'auth_disconnected' AND value_json = 'true'
         )
        THEN 1
        ELSE 0
    END,
    0,
    0
FROM institutions;

DROP TABLE institutions;
ALTER TABLE institutions_v2 RENAME TO institutions;

CREATE UNIQUE INDEX idx_institutions_base_url_user
    ON institutions(base_url, canvas_user_id)
    WHERE canvas_user_id IS NOT NULL;

-- 2. Track raw Canvas IDs separately from Locker local IDs so two Canvas instances
--    with overlapping course/file/assignment/module/post IDs never collide.
ALTER TABLE courses ADD COLUMN canvas_course_id INTEGER;
UPDATE courses SET canvas_course_id = id WHERE canvas_course_id IS NULL;
CREATE UNIQUE INDEX idx_courses_inst_canvas_id ON courses(institution_id, canvas_course_id);
CREATE INDEX idx_courses_institution ON courses(institution_id);

ALTER TABLE modules ADD COLUMN canvas_module_id INTEGER;
UPDATE modules SET canvas_module_id = id WHERE canvas_module_id IS NULL;
CREATE UNIQUE INDEX idx_modules_course_canvas_id ON modules(course_id, canvas_module_id);

ALTER TABLE module_items ADD COLUMN canvas_item_id INTEGER;
UPDATE module_items SET canvas_item_id = id WHERE canvas_item_id IS NULL;
CREATE UNIQUE INDEX idx_module_items_course_canvas_id ON module_items(course_id, canvas_item_id);

ALTER TABLE files ADD COLUMN canvas_file_id INTEGER;
UPDATE files SET canvas_file_id = id WHERE canvas_file_id IS NULL;
CREATE UNIQUE INDEX idx_files_course_canvas_id ON files(course_id, canvas_file_id);

ALTER TABLE assignments ADD COLUMN canvas_assignment_id INTEGER;
UPDATE assignments SET canvas_assignment_id = id WHERE canvas_assignment_id IS NULL;
CREATE UNIQUE INDEX idx_assignments_course_canvas_id ON assignments(course_id, canvas_assignment_id);

ALTER TABLE submissions ADD COLUMN canvas_submission_id INTEGER;
UPDATE submissions SET canvas_submission_id = id WHERE canvas_submission_id IS NULL;
CREATE UNIQUE INDEX idx_submissions_assign_canvas_id ON submissions(assignment_id, canvas_submission_id);

ALTER TABLE submission_attachments ADD COLUMN canvas_attachment_id INTEGER;
UPDATE submission_attachments SET canvas_attachment_id = id WHERE canvas_attachment_id IS NULL;
CREATE UNIQUE INDEX idx_sub_attachments_sub_canvas_id ON submission_attachments(submission_id, canvas_attachment_id);

ALTER TABLE submission_comments ADD COLUMN canvas_comment_id INTEGER;
UPDATE submission_comments SET canvas_comment_id = id WHERE canvas_comment_id IS NULL;
CREATE UNIQUE INDEX idx_sub_comments_sub_canvas_id ON submission_comments(submission_id, canvas_comment_id);

ALTER TABLE posts ADD COLUMN canvas_post_id INTEGER;
UPDATE posts SET canvas_post_id = id WHERE canvas_post_id IS NULL;
CREATE UNIQUE INDEX idx_posts_course_canvas_id ON posts(course_id, canvas_post_id);

ALTER TABLE post_replies ADD COLUMN canvas_reply_id INTEGER;
UPDATE post_replies SET canvas_reply_id = id WHERE canvas_reply_id IS NULL;
CREATE UNIQUE INDEX idx_post_replies_post_canvas_id ON post_replies(post_id, canvas_reply_id);

-- 3. Persistent collision-free local ID reservation map across accounts and pause/resume.
CREATE TABLE entity_id_map (
    entity_kind TEXT NOT NULL,
    scope_id    INTEGER NOT NULL,
    canvas_id   INTEGER NOT NULL,
    local_id    INTEGER NOT NULL,
    PRIMARY KEY (entity_kind, scope_id, canvas_id),
    UNIQUE (entity_kind, local_id)
);
CREATE INDEX idx_entity_id_map_scope ON entity_id_map(entity_kind, scope_id);

-- 4. Optional owning account on sync runs (NULL for cross-account "Sync All" runs).
ALTER TABLE sync_runs ADD COLUMN institution_id TEXT REFERENCES institutions(id) ON DELETE SET NULL;
"#;

/// Migration v3: External platform discovery, multi-platform accounts/links/submissions,
/// native Canvas submission comment attachments, and additive Canvas metadata columns.
pub const MIGRATION_0003_EXTERNAL_PLATFORMS: &str = r#"
-- 1. Connected external platform accounts (e.g. Gradescope)
CREATE TABLE external_accounts (
    id               TEXT PRIMARY KEY,          -- deterministic hash of (platform, base_url, external_user_id)
    platform         TEXT NOT NULL,             -- e.g. "gradescope"
    base_url         TEXT NOT NULL,             -- e.g. "https://www.gradescope.com"
    display_name     TEXT NOT NULL,             -- e.g. "Gradescope"
    auth_method      TEXT NOT NULL,             -- "sso_cookie" | "pat"
    external_user_id TEXT,
    user_name        TEXT,
    user_email       TEXT,
    metadata_json    TEXT,                      -- region, host metadata
    is_disconnected  INTEGER NOT NULL DEFAULT 0,
    session_expired  INTEGER NOT NULL DEFAULT 0,
    last_verified_at TEXT,
    created_at       TEXT NOT NULL
);

-- 2. Course-level external tools discovered from Canvas (/tabs, /visible_course_nav_tools, LTI iframes)
CREATE TABLE course_external_tools (
    id               TEXT PRIMARY KEY,          -- SHA-256 of (course_id + source + tool_key)
    course_id        INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    tool_id          TEXT,                      -- e.g. numeric Canvas external tool ID
    label            TEXT NOT NULL,             -- e.g. "Gradescope", "Piazza", "Harvard Business Publishing"
    platform_kind    TEXT NOT NULL,             -- "gradescope" | "google_drive" | "github" | "ed_discussion" | "piazza" | "new_quizzes" | "hbsp" | "video_stream" | "courseware" | "other"
    launch_url       TEXT,                      -- resolved target/domain URL or Canvas /external_tools/:id path
    domain           TEXT,
    source           TEXT NOT NULL,             -- "canvas_tab" | "visible_nav_tool" | "assignment_lti" | "module_item" | "iframe_embed"
    raw_json         TEXT
);
CREATE INDEX idx_course_ext_tools_course ON course_external_tools(course_id);

-- 3. Mapping between a Canvas course and an external platform course
CREATE TABLE external_course_links (
    id                  TEXT PRIMARY KEY,       -- SHA-256 of (external_account_id + external_course_id)
    course_id           INTEGER REFERENCES courses(id) ON DELETE SET NULL, -- nullable for standalone/unmatched external courses
    external_account_id TEXT NOT NULL REFERENCES external_accounts(id) ON DELETE CASCADE,
    platform            TEXT NOT NULL,
    external_course_id  TEXT NOT NULL,          -- e.g. Gradescope course ID
    external_code       TEXT,                   -- e.g. "CS 3100"
    external_name       TEXT NOT NULL,
    external_term       TEXT,
    match_confidence    TEXT NOT NULL DEFAULT 'manual', -- "exact" | "fuzzy" | "url_discovered" | "manual" | "unmatched"
    sync_enabled        INTEGER NOT NULL DEFAULT 1,
    last_synced_at      TEXT,
    UNIQUE(external_account_id, external_course_id)
);
CREATE INDEX idx_ext_course_links_course ON external_course_links(course_id);

-- 4. External submissions (Gradescope submissions and manual local attachments)
CREATE TABLE external_submissions (
    id                      TEXT PRIMARY KEY,   -- SHA-256 of (platform + external_account_id + external_submission_id)
    course_id               INTEGER REFERENCES courses(id) ON DELETE CASCADE,
    assignment_id           INTEGER REFERENCES assignments(id) ON DELETE SET NULL, -- auto-matched or user-linked Canvas assignment
    external_course_link_id TEXT REFERENCES external_course_links(id) ON DELETE CASCADE,
    platform                TEXT NOT NULL,      -- "gradescope" | "manual_local"
    external_assignment_id  TEXT,
    external_submission_id  TEXT,
    title                   TEXT NOT NULL,
    source_url              TEXT,
    status                  TEXT,               -- "graded" | "submitted" | "archived" | "manual"
    score                   REAL,
    max_score               REAL,
    submitted_at            TEXT,
    rubric_json             TEXT,               -- Gradescope rubric breakdown + grader comments
    autograder_json         TEXT,               -- Gradescope results.json test outputs
    regrades_json           TEXT,               -- Gradescope regrade request/response history
    feedback_md_path        TEXT,               -- Vault-relative Markdown summary
    synced_at               TEXT NOT NULL
);
CREATE INDEX idx_ext_submissions_assignment ON external_submissions(assignment_id);
CREATE INDEX idx_ext_submissions_course ON external_submissions(course_id);

-- 5. Individual downloaded files belonging to an external submission (original PDF, graded PDF, code files, code archive, manual attachment)
CREATE TABLE external_submission_files (
    id                     TEXT PRIMARY KEY,    -- SHA-256 of (external_submission_id + role + relative_name)
    external_submission_id TEXT NOT NULL REFERENCES external_submissions(id) ON DELETE CASCADE,
    course_id              INTEGER REFERENCES courses(id) ON DELETE CASCADE,
    file_role              TEXT NOT NULL,       -- "original_pdf" | "graded_pdf" | "code_file" | "code_archive" | "autograder_log" | "manual_attachment"
    display_name           TEXT NOT NULL,
    filename               TEXT NOT NULL,
    content_type           TEXT NOT NULL DEFAULT 'application/octet-stream',
    size_bytes             INTEGER NOT NULL DEFAULT 0,
    source_url             TEXT,
    local_path             TEXT,
    sha256                 TEXT,
    download_status        TEXT NOT NULL DEFAULT 'pending',
    error_message          TEXT
);
CREATE INDEX idx_ext_sub_files_sub ON external_submission_files(external_submission_id);

-- 6. Native Canvas submission comment attachments
CREATE TABLE submission_comment_attachments (
    id                   INTEGER PRIMARY KEY,
    canvas_attachment_id INTEGER,
    comment_id           INTEGER NOT NULL REFERENCES submission_comments(id) ON DELETE CASCADE,
    submission_id        INTEGER NOT NULL REFERENCES submissions(id) ON DELETE CASCADE,
    assignment_id        INTEGER NOT NULL REFERENCES assignments(id) ON DELETE CASCADE,
    course_id            INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    display_name         TEXT NOT NULL,
    filename             TEXT NOT NULL,
    content_type         TEXT NOT NULL DEFAULT 'application/octet-stream',
    size_bytes           INTEGER NOT NULL DEFAULT 0,
    source_url           TEXT,
    local_path           TEXT,
    sha256               TEXT,
    download_status      TEXT NOT NULL DEFAULT 'pending',
    error_message        TEXT
);
CREATE INDEX idx_sub_comment_att_comment ON submission_comment_attachments(comment_id);
CREATE INDEX idx_sub_comment_att_submission ON submission_comment_attachments(submission_id);
CREATE INDEX idx_sub_comment_att_course ON submission_comment_attachments(course_id);

-- 7. Additive columns on existing Canvas tables (all nullable / safe defaults)
ALTER TABLE assignments ADD COLUMN external_tool_url TEXT;
ALTER TABLE assignments ADD COLUMN external_platform TEXT;
ALTER TABLE assignments ADD COLUMN is_quiz_lti INTEGER NOT NULL DEFAULT 0;
ALTER TABLE assignments ADD COLUMN quiz_id INTEGER;
ALTER TABLE assignments ADD COLUMN assignment_group_name TEXT;

ALTER TABLE module_items ADD COLUMN html_url TEXT;
ALTER TABLE module_items ADD COLUMN sessionless_launch_url TEXT;

ALTER TABLE posts ADD COLUMN source_platform TEXT NOT NULL DEFAULT 'canvas';
ALTER TABLE posts ADD COLUMN external_thread_id TEXT;
"#;

/// Migration v4: Gemini Notebook personal Google accounts, linked notebooks, export runs,
/// and per-item content-hash tracking for zero-duplication incremental append.
pub const MIGRATION_0004_GEMINI_NOTEBOOKS: &str = r#"
-- 1. Connected personal Google account metadata (tokens stored in OS Keychain / credentials.enc)
CREATE TABLE gemini_accounts (
    id              TEXT PRIMARY KEY,          -- deterministic hash of normalized lowercase email
    email           TEXT NOT NULL UNIQUE,      -- personal @gmail.com address
    display_name    TEXT,
    avatar_url      TEXT,
    plan_tier       TEXT NOT NULL DEFAULT 'free', -- "free" | "plus" | "pro" | "ultra"
    is_disconnected INTEGER NOT NULL DEFAULT 0,
    session_expired INTEGER NOT NULL DEFAULT 0,
    last_verified_at TEXT,
    created_at      TEXT NOT NULL
);

-- 2. Notebooks created or exported per course (1-to-many per course)
CREATE TABLE gemini_notebooks (
    id                   TEXT PRIMARY KEY,     -- local UUID
    course_id            INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    gemini_account_id    TEXT REFERENCES gemini_accounts(id) ON DELETE SET NULL,
    delivery_mode        TEXT NOT NULL,        -- "gemini_api" | "local_pack"
    remote_notebook_name TEXT,                 -- e.g. "notebooks/550e8400-..." (NULL for local_pack)
    remote_notebook_id   TEXT,                 -- UUID suffix for https://notebook.google.com/notebook/{id}
    web_url              TEXT,                 -- "https://notebook.google.com/notebook/{id}"
    local_pack_path      TEXT,                 -- absolute or vault-relative folder path for local_pack exports
    title                TEXT NOT NULL,
    scope_kind           TEXT NOT NULL,        -- "full_course" | "modules" | "custom"
    scope_json           TEXT NOT NULL,        -- serialized NotebookScope + study bucket recipe JSON
    plan_tier            TEXT NOT NULL DEFAULT 'free',
    source_count         INTEGER NOT NULL DEFAULT 0,
    total_word_estimate  INTEGER NOT NULL DEFAULT 0,
    status               TEXT NOT NULL DEFAULT 'synced', -- "creating" | "synced" | "partial" | "failed"
    last_exported_at     TEXT,
    created_at           TEXT NOT NULL
);
CREATE INDEX idx_gemini_notebooks_course ON gemini_notebooks(course_id);

-- 3. Individual export / append run audit history
CREATE TABLE gemini_notebook_exports (
    id                 TEXT PRIMARY KEY,       -- run UUID
    notebook_record_id TEXT NOT NULL REFERENCES gemini_notebooks(id) ON DELETE CASCADE,
    course_id          INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    operation          TEXT NOT NULL,          -- "create" | "append" | "local_pack"
    status             TEXT NOT NULL,          -- "running" | "completed" | "partial" | "cancelled" | "failed"
    sources_planned    INTEGER NOT NULL DEFAULT 0,
    sources_uploaded   INTEGER NOT NULL DEFAULT 0,
    sources_failed     INTEGER NOT NULL DEFAULT 0,
    warnings_json      TEXT,                   -- JSON array of NotebookPlanWarning
    error_message      TEXT,
    started_at         TEXT NOT NULL,
    finished_at        TEXT
);
CREATE INDEX idx_gemini_exports_notebook ON gemini_notebook_exports(notebook_record_id);

-- 4. Tracked source items already inside a notebook (powers zero-duplication incremental Append)
CREATE TABLE gemini_notebook_items (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    notebook_record_id TEXT NOT NULL REFERENCES gemini_notebooks(id) ON DELETE CASCADE,
    item_kind          TEXT NOT NULL,          -- "syllabus" | "page" | "file" | "linked_resource" | "assignment" | "submission" | "submission_attachment" | "post" | "external_submission" | "external_file"
    item_id            TEXT NOT NULL,          -- stringified DB ID (e.g. "5001", "101:week-1", "ext-file-1")
    content_hash       TEXT NOT NULL,          -- SHA-256 hex of content/bytes at export time
    bundle_group_key   TEXT,                   -- e.g. "module:10", "qa_digest", "standalone"
    remote_source_name TEXT,                   -- "notebooks/{nb}/sources/{src}" when uploaded via API
    exported_filename  TEXT NOT NULL,          -- displayName or flat pack filename
    exported_at        TEXT NOT NULL,
    UNIQUE(notebook_record_id, item_kind, item_id)
);
CREATE INDEX idx_gemini_items_notebook ON gemini_notebook_items(notebook_record_id);
"#;

/// Migration v5: Per-course auto-sync policy, HTTP conditional caching (ETag / Last-Modified),
/// discovered course dismissals, post reply timestamp tracking, and binary FTS5 index flags
/// for fast incremental re-syncs.
pub const MIGRATION_0005_AUTO_SYNC_AND_FAST_RESYNC: &str = r#"
-- 1. Per-course auto-sync override policy: "auto" | "always" | "manual"
ALTER TABLE courses ADD COLUMN auto_sync_policy TEXT NOT NULL DEFAULT 'auto';

-- 2. Track discussion `last_reply_at` so unchanged threads skip redundant /view HTTP fetches
ALTER TABLE posts ADD COLUMN last_reply_at TEXT;

-- 3. Track binary FTS5 indexing on submission/comment attachments & harvested external files
--    so incremental re-syncs never re-parse unchanged PDFs on disk
ALTER TABLE submission_attachments ADD COLUMN extracted_text_indexed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE submission_comment_attachments ADD COLUMN extracted_text_indexed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE linked_resources ADD COLUMN extracted_text_indexed INTEGER NOT NULL DEFAULT 0;

-- 4. Per-course Canvas API HTTP ETag / Last-Modified cache (cleared on Hard Sync)
CREATE TABLE sync_endpoint_cache (
    course_id     INTEGER NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    endpoint      TEXT NOT NULL,
    etag          TEXT,
    last_modified TEXT,
    updated_at    TEXT NOT NULL,
    PRIMARY KEY (course_id, endpoint)
);

-- 5. Persisted dismissals for auto-discovered Canvas courses so users aren't re-prompted
CREATE TABLE discovered_course_dismissals (
    account_id       TEXT NOT NULL REFERENCES institutions(id) ON DELETE CASCADE,
    canvas_course_id INTEGER NOT NULL,
    dismissed_at     TEXT NOT NULL,
    PRIMARY KEY (account_id, canvas_course_id)
);

-- 6. Supporting indexes for fast latest-activity queries
CREATE INDEX idx_posts_course ON posts(course_id);
CREATE INDEX idx_pages_course ON pages(course_id);
"#;

/// Applies standard Locker SQLite connection pragmas (foreign keys, WAL, synchronous=NORMAL).
pub fn configure_connection(conn: &Connection) -> LockerResult<()> {
    conn.execute_batch(CONNECTION_PRAGMAS)?;
    Ok(())
}

/// Runs all pending schema migrations inside transactions and records applied versions in `_migrations`.
pub fn run_migrations(conn: &mut Connection) -> LockerResult<i64> {
    configure_connection(conn)?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS _migrations (
            version     INTEGER PRIMARY KEY,
            name        TEXT NOT NULL,
            applied_at  TEXT NOT NULL
        );",
    )?;

    let mut current_version: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM _migrations",
        [],
        |row| row.get(0),
    )?;

    for migration in MIGRATIONS {
        if migration.version <= current_version {
            continue;
        }
        if migration.disable_foreign_keys {
            conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
        }

        let apply_result: LockerResult<()> = (|| {
            let tx = conn.transaction()?;
            tx.execute_batch(migration.sql)?;
            let now = chrono::Utc::now().to_rfc3339();
            tx.execute(
                "INSERT INTO _migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![migration.version, migration.name, now],
            )?;
            tx.commit()?;
            Ok(())
        })();

        if migration.disable_foreign_keys {
            // Always restore foreign key enforcement even if the migration fails.
            let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
        }
        apply_result?;

        if migration.disable_foreign_keys {
            let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
            let fk_violations: Vec<String> = stmt
                .query_map([], |row| {
                    let table: String = row.get(0)?;
                    let rowid: Option<i64> = row.get(1)?;
                    let parent: String = row.get(2)?;
                    Ok(format!("{table}(rowid={rowid:?}) -> {parent}"))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            if !fk_violations.is_empty() {
                return Err(crate::error::LockerError::db(format!(
                    "Foreign key check failed after migration {}: {}",
                    migration.name,
                    fk_violations.join(", ")
                )));
            }
        }

        current_version = migration.version;
    }

    Ok(current_version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_apply_cleanly_and_fts5_works() {
        let mut conn = Connection::open_in_memory().expect("open in-memory sqlite");
        let v1 = run_migrations(&mut conn).expect("run initial migrations");
        assert_eq!(v1, 5);

        // Idempotency check
        let v2 = run_migrations(&mut conn).expect("re-run migrations idempotently");
        assert_eq!(v2, 5);

        // Foreign keys pragma enabled
        let fk_enabled: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .expect("read foreign_keys pragma");
        assert_eq!(fk_enabled, 1);

        // Verify all expected tables exist
        let expected_tables = [
            "institutions",
            "vault_settings",
            "courses",
            "modules",
            "module_items",
            "pages",
            "files",
            "assignments",
            "submissions",
            "submission_attachments",
            "submission_comments",
            "submission_comment_attachments",
            "posts",
            "post_replies",
            "linked_resources",
            "content_references",
            "sync_runs",
            "sync_checkpoints",
            "entity_id_map",
            "external_accounts",
            "course_external_tools",
            "external_course_links",
            "external_submissions",
            "external_submission_files",
            "gemini_accounts",
            "gemini_notebooks",
            "gemini_notebook_exports",
            "gemini_notebook_items",
            "sync_endpoint_cache",
            "discovered_course_dismissals",
            "search_index",
        ];

        for table in expected_tables {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = ?1 AND type IN ('table', 'view')",
                    [table],
                    |r| r.get(0),
                )
                .expect("query sqlite_master");
            assert_eq!(exists, 1, "expected table `{table}` to exist");
        }

        // Verify FTS5 insert + MATCH + snippet() + bm25()
        conn.execute(
            "INSERT INTO search_index (entity_kind, entity_id, course_id, course_label, title, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                "file",
                "5001",
                101_i64,
                "2025 Fall · CS 101",
                "Attention Paper",
                "We compute scaled dot-product attention across queries and keys."
            ],
        )
        .expect("insert into FTS5 search_index");

        let (title, snippet): (String, String) = conn
            .query_row(
                "SELECT title, snippet(search_index, 5, '<mark>', '</mark>', '…', 12)
                 FROM search_index
                 WHERE search_index MATCH ?1
                 ORDER BY bm25(search_index)",
                ["attention"],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("query FTS5 search_index");

        assert_eq!(title, "Attention Paper");
        assert!(snippet.contains("<mark>attention</mark>"));
    }

    #[test]
    fn v1_to_v2_migration_preserves_existing_data_and_backfills_multi_account_columns() {
        let mut conn = Connection::open_in_memory().expect("open in-memory sqlite");
        configure_connection(&conn).unwrap();
        conn.execute_batch(
            "CREATE TABLE _migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        conn.execute_batch(MIGRATION_0001_INITIAL_SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO _migrations (version, name, applied_at) VALUES (1, '0001_initial_schema', '2025-10-01T00:00:00Z')",
            [],
        )
        .unwrap();

        // Populate legacy v1 data including legacy global auth_disconnected flag
        conn.execute(
            "INSERT INTO institutions (id, base_url, display_name, auth_method, canvas_user_id, user_name, created_at)
             VALUES ('inst_v1', 'https://canvas.school.edu', 'canvas.school.edu', 'sso_cookie', 42, 'Ada', '2025-10-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO vault_settings (key, value_json, updated_at) VALUES ('auth_disconnected', 'true', '2025-10-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO courses (id, institution_id, course_code, name, term_name, enrollment_state, workflow_state)
             VALUES (101, 'inst_v1', 'CS 101', 'Systems', '2025 Fall', 'active', 'available')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO files (id, course_id, display_name, filename) VALUES (5001, 101, 'slides.pdf', 'slides.pdf')",
            [],
        )
        .unwrap();

        // Upgrade v1 -> latest (v5)
        let ver = run_migrations(&mut conn).expect("migrate v1 -> v5");
        assert_eq!(ver, 5);
        // Re-run idempotently
        assert_eq!(run_migrations(&mut conn).expect("idempotent v5"), 5);

        // Verify legacy disconnected flag migrated onto institution row
        let (is_disc, is_exp, is_hid): (i64, i64, i64) = conn
            .query_row(
                "SELECT is_disconnected, session_expired, is_hidden FROM institutions WHERE id = 'inst_v1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((is_disc, is_exp, is_hid), (1, 0, 0));

        // Verify canvas_*_id backfilled cleanly
        let canvas_cid: i64 = conn
            .query_row(
                "SELECT canvas_course_id FROM courses WHERE id = 101",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(canvas_cid, 101);
        let canvas_fid: i64 = conn
            .query_row(
                "SELECT canvas_file_id FROM files WHERE id = 5001",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(canvas_fid, 5001);

        // Verify second user on the SAME base_url is now permitted!
        conn.execute(
            "INSERT INTO institutions (id, base_url, display_name, auth_method, canvas_user_id, user_name, created_at)
             VALUES ('inst_v1_u2', 'https://canvas.school.edu', 'canvas.school.edu', 'pat', 99, 'Grace', '2025-10-02T00:00:00Z')",
            [],
        )
        .expect("second user on same Canvas host should succeed after v2 migration");
    }

    #[test]
    fn v2_to_v3_migration_preserves_data_and_adds_external_platform_tables_and_columns() {
        let mut conn = Connection::open_in_memory().expect("open in-memory sqlite");
        configure_connection(&conn).unwrap();
        conn.execute_batch(
            "CREATE TABLE _migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        conn.execute_batch(MIGRATION_0001_INITIAL_SCHEMA).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        conn.execute_batch(MIGRATION_0002_MULTI_ACCOUNT).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn.execute(
            "INSERT INTO _migrations (version, name, applied_at) VALUES (1, '0001_initial_schema', '2025-10-01T00:00:00Z'), (2, '0002_multi_account', '2025-10-02T00:00:00Z')",
            [],
        )
        .unwrap();

        // Seed existing v2 records across courses, modules, module_items, assignments, submissions, comments, and posts
        conn.execute(
            "INSERT INTO institutions (id, base_url, display_name, auth_method, canvas_user_id, user_name, created_at)
             VALUES ('inst_v2', 'https://canvas.northstate.edu', 'Northstate University', 'sso_cookie', 100, 'Alex Rivera', '2025-10-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO courses (id, canvas_course_id, institution_id, course_code, name, term_name, enrollment_state, workflow_state)
             VALUES (3100, 3100, 'inst_v2', 'CS-3100-A', 'Automata & Complexity', 'Fall 2019', 'completed', 'completed')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO modules (id, canvas_module_id, course_id, name, position, published)
             VALUES (10, 10, 3100, 'Week 1', 1, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_items (id, canvas_item_id, module_id, course_id, title, item_type, position, indent, external_url)
             VALUES (20, 20, 10, 3100, 'HBSP Case 1', 'ExternalTool', 1, 0, 'https://services.hbsp.harvard.edu/lti/links/content-launch')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO assignments (id, canvas_assignment_id, course_id, name, submission_types)
             VALUES (30, 30, 3100, 'HW 1', '[\"external_tool\"]')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO submissions (id, canvas_submission_id, assignment_id, course_id, workflow_state, score)
             VALUES (40, 40, 30, 3100, 'graded', 95.0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO submission_comments (id, canvas_comment_id, submission_id, author_name, comment_text)
             VALUES (50, 50, 40, 'TA Ada', 'See annotated PDF attached.')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO posts (id, canvas_post_id, course_id, post_type, title)
             VALUES (60, 60, 3100, 'announcement', 'Welcome to CS 3100')",
            [],
        )
        .unwrap();

        // Run v2 -> latest (v5) upgrade
        let ver = run_migrations(&mut conn).expect("migrate v2 -> v5");
        assert_eq!(ver, 5);
        // Verify idempotency
        assert_eq!(run_migrations(&mut conn).expect("idempotent v5"), 5);

        // Existing rows preserved with expected defaults on new columns
        let (is_quiz_lti, ext_platform): (i64, Option<String>) = conn
            .query_row(
                "SELECT is_quiz_lti, external_platform FROM assignments WHERE id = 30",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(is_quiz_lti, 0);
        assert_eq!(ext_platform, None);

        let (src_platform, ext_thread): (String, Option<String>) = conn
            .query_row(
                "SELECT source_platform, external_thread_id FROM posts WHERE id = 60",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(src_platform, "canvas");
        assert_eq!(ext_thread, None);

        // New v3 tables accept relational inserts and pass PRAGMA foreign_key_check
        conn.execute(
            "INSERT INTO course_external_tools (id, course_id, tool_id, label, platform_kind, launch_url, domain, source)
             VALUES ('tool-gs-1', 3100, '999', 'Gradescope', 'gradescope', 'https://www.gradescope.com/lti', 'www.gradescope.com', 'canvas_tab')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO submission_comment_attachments (id, canvas_attachment_id, comment_id, submission_id, assignment_id, course_id, display_name, filename)
             VALUES (70, 70, 50, 40, 30, 3100, 'graded.pdf', 'graded.pdf')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO external_submissions (id, course_id, assignment_id, platform, title, status, synced_at)
             VALUES ('ext-sub-1', 3100, 30, 'manual_local', 'HW 1 Local PDF', 'manual', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO external_submission_files (id, external_submission_id, course_id, file_role, display_name, filename)
             VALUES ('ext-file-1', 'ext-sub-1', 3100, 'manual_attachment', 'hw1.pdf', 'hw1.pdf')",
            [],
        )
        .unwrap();

        let fk_violations: i64 = conn
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query_map([], |_| Ok(1_i64))
            .unwrap()
            .count() as i64;
        assert_eq!(fk_violations, 0);
    }

    #[test]
    fn v3_to_v4_migration_preserves_data_and_adds_gemini_notebook_tables() {
        let mut conn = Connection::open_in_memory().expect("open in-memory sqlite");
        configure_connection(&conn).unwrap();
        conn.execute_batch(
            "CREATE TABLE _migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        conn.execute_batch(MIGRATION_0001_INITIAL_SCHEMA).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        conn.execute_batch(MIGRATION_0002_MULTI_ACCOUNT).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn.execute_batch(MIGRATION_0003_EXTERNAL_PLATFORMS)
            .unwrap();
        conn.execute(
            "INSERT INTO _migrations (version, name, applied_at) VALUES
             (1, '0001_initial_schema', '2025-10-01T00:00:00Z'),
             (2, '0002_multi_account', '2025-10-02T00:00:00Z'),
             (3, '0003_external_platforms', '2025-10-03T00:00:00Z')",
            [],
        )
        .unwrap();

        // Seed existing v3 records (Canvas + External Platforms)
        conn.execute(
            "INSERT INTO institutions (id, base_url, display_name, auth_method, canvas_user_id, user_name, created_at)
             VALUES ('inst_v3', 'https://canvas.northstate.edu', 'Northstate University', 'sso_cookie', 100, 'Alex Rivera', '2025-10-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO courses (id, canvas_course_id, institution_id, course_code, name, term_name, enrollment_state, workflow_state)
             VALUES (101, 101, 'inst_v3', 'CS 101', 'Intro to Systems', '2025 Fall', 'active', 'available')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO files (id, canvas_file_id, course_id, display_name, filename)
             VALUES (5001, 5001, 101, 'Lecture 01.pdf', 'Lecture 01.pdf')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO external_accounts (id, platform, base_url, display_name, auth_method, created_at)
             VALUES ('ext_gs_1', 'gradescope', 'https://www.gradescope.com', 'Gradescope', 'sso_cookie', '2025-10-03T00:00:00Z')",
            [],
        )
        .unwrap();

        // Upgrade v3 -> latest (v5)
        let ver = run_migrations(&mut conn).expect("migrate v3 -> v5");
        assert_eq!(ver, 5);
        assert_eq!(run_migrations(&mut conn).expect("idempotent v5"), 5);

        // Existing v3 data preserved
        let existing_course_name: String = conn
            .query_row("SELECT name FROM courses WHERE id = 101", [], |r| r.get(0))
            .unwrap();
        assert_eq!(existing_course_name, "Intro to Systems");
        let existing_ext: String = conn
            .query_row(
                "SELECT platform FROM external_accounts WHERE id = 'ext_gs_1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(existing_ext, "gradescope");

        // Verify all 4 new tables and 3 indexes exist
        for table in [
            "gemini_accounts",
            "gemini_notebooks",
            "gemini_notebook_exports",
            "gemini_notebook_items",
        ] {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = ?1 AND type = 'table'",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 1, "expected v4 table `{table}`");
        }
        for idx in [
            "idx_gemini_notebooks_course",
            "idx_gemini_exports_notebook",
            "idx_gemini_items_notebook",
        ] {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = ?1 AND type = 'index'",
                    [idx],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 1, "expected v4 index `{idx}`");
        }

        // Insert relational rows across all 4 tables
        conn.execute(
            "INSERT INTO gemini_accounts (id, email, display_name, plan_tier, created_at)
             VALUES ('gacct_1', 'student@gmail.com', 'Student', 'pro', '2026-12-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO gemini_notebooks (id, course_id, gemini_account_id, delivery_mode, remote_notebook_name, remote_notebook_id, web_url, title, scope_kind, scope_json, plan_tier, source_count, total_word_estimate, status, last_exported_at, created_at)
             VALUES ('nb_1', 101, 'gacct_1', 'gemini_api', 'notebooks/abc-123', 'abc-123', 'https://notebook.google.com/notebook/abc-123', 'CS 101 · Intro to Systems', 'full_course', '{}', 'pro', 4, 8200, 'synced', '2026-12-01T01:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO gemini_notebook_exports (id, notebook_record_id, course_id, operation, status, sources_planned, sources_uploaded, sources_failed, started_at, finished_at)
             VALUES ('run_1', 'nb_1', 101, 'create', 'completed', 4, 4, 0, '2026-12-01T00:00:00Z', '2026-12-01T01:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO gemini_notebook_items (notebook_record_id, item_kind, item_id, content_hash, bundle_group_key, remote_source_name, exported_filename, exported_at)
             VALUES ('nb_1', 'file', '5001', 'deadbeef', 'standalone', 'notebooks/abc-123/sources/src-1', 'Lecture 01.pdf', '2026-12-01T00:30:00Z')",
            [],
        )
        .unwrap();

        let fk_violations: i64 = conn
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query_map([], |_| Ok(1_i64))
            .unwrap()
            .count() as i64;
        assert_eq!(fk_violations, 0);

        // Deleting gemini_account sets gemini_account_id = NULL without deleting the notebook
        conn.execute("DELETE FROM gemini_accounts WHERE id = 'gacct_1'", [])
            .unwrap();
        let acct_ref: Option<String> = conn
            .query_row(
                "SELECT gemini_account_id FROM gemini_notebooks WHERE id = 'nb_1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(acct_ref, None);

        // Deleting course cascades through gemini_notebooks -> exports & items
        conn.execute("DELETE FROM courses WHERE id = 101", [])
            .unwrap();
        let nb_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM gemini_notebooks", [], |r| r.get(0))
            .unwrap();
        let export_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM gemini_notebook_exports", [], |r| {
                r.get(0)
            })
            .unwrap();
        let item_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM gemini_notebook_items", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!((nb_count, export_count, item_count), (0, 0, 0));

        let fk_violations_after: i64 = conn
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query_map([], |_| Ok(1_i64))
            .unwrap()
            .count() as i64;
        assert_eq!(fk_violations_after, 0);
    }
}
