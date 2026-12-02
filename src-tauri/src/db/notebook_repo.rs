use chrono::Utc;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::Database;
use crate::error::LockerResult;
use crate::models::{GeminiAccountInfo, GeminiPlanTier, NotebookDeliveryMode, NotebookScopeKind};

/// `vault_settings` key storing the user's selected Gemini Notebook plan tier
/// (`"free" | "plus" | "pro" | "ultra"`) even before connecting a Google account.
pub const VAULT_SETTING_GEMINI_NOTEBOOK_TIER: &str = "gemini_notebook_tier";

/// Derives a deterministic 32-character lowercase SHA-256 hex account identifier
/// from a normalized lowercase Gmail address.
pub fn gemini_account_id_for_email(email: &str) -> String {
    let canonical = email.trim().to_ascii_lowercase();
    let digest = Sha256::digest(canonical.as_bytes());
    let full_hex = hex::encode(digest);
    full_hex[..32].to_string()
}

// ============================================================================
// Repository Record Structs
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeminiAccountRecord {
    pub id: String,
    pub email: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub plan_tier: GeminiPlanTier,
    pub is_disconnected: bool,
    pub session_expired: bool,
    pub last_verified_at: Option<String>,
    pub created_at: String,
}

impl GeminiAccountRecord {
    pub fn to_account_info(&self) -> GeminiAccountInfo {
        GeminiAccountInfo {
            id: self.id.clone(),
            email: self.email.clone(),
            display_name: self.display_name.clone(),
            avatar_url: self.avatar_url.clone(),
            session_expired: self.session_expired,
            last_verified_at: self.last_verified_at.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeminiNotebookRecord {
    pub id: String,
    pub course_id: i64,
    pub gemini_account_id: Option<String>,
    pub delivery_mode: NotebookDeliveryMode,
    pub remote_notebook_name: Option<String>,
    pub remote_notebook_id: Option<String>,
    pub web_url: Option<String>,
    pub local_pack_path: Option<String>,
    pub title: String,
    pub scope_kind: NotebookScopeKind,
    pub scope_json: String,
    pub plan_tier: GeminiPlanTier,
    pub source_count: i64,
    pub total_word_estimate: i64,
    pub status: String,
    pub last_exported_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeminiNotebookItemRecord {
    pub id: i64,
    pub notebook_record_id: String,
    pub item_kind: String,
    pub item_id: String,
    pub content_hash: String,
    pub bundle_group_key: Option<String>,
    pub remote_source_name: Option<String>,
    pub exported_filename: String,
    pub exported_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeminiExportRunRecord {
    pub id: String,
    pub notebook_record_id: String,
    pub course_id: i64,
    pub operation: String,
    pub status: String,
    pub sources_planned: i64,
    pub sources_uploaded: i64,
    pub sources_failed: i64,
    pub warnings_json: Option<String>,
    pub error_message: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

// ============================================================================
// Row Mappers
// ============================================================================

fn map_gemini_account_row(row: &Row<'_>) -> rusqlite::Result<GeminiAccountRecord> {
    let tier_str: String = row.get(4)?;
    Ok(GeminiAccountRecord {
        id: row.get(0)?,
        email: row.get(1)?,
        display_name: row.get(2)?,
        avatar_url: row.get(3)?,
        plan_tier: GeminiPlanTier::from_str_lossy(&tier_str),
        is_disconnected: row.get::<_, i64>(5)? != 0,
        session_expired: row.get::<_, i64>(6)? != 0,
        last_verified_at: row.get(7)?,
        created_at: row.get(8)?,
    })
}

fn map_gemini_notebook_row(row: &Row<'_>) -> rusqlite::Result<GeminiNotebookRecord> {
    let delivery_str: String = row.get(3)?;
    let scope_str: String = row.get(9)?;
    let tier_str: String = row.get(11)?;
    Ok(GeminiNotebookRecord {
        id: row.get(0)?,
        course_id: row.get(1)?,
        gemini_account_id: row.get(2)?,
        delivery_mode: NotebookDeliveryMode::from_str_lossy(&delivery_str),
        remote_notebook_name: row.get(4)?,
        remote_notebook_id: row.get(5)?,
        web_url: row.get(6)?,
        local_pack_path: row.get(7)?,
        title: row.get(8)?,
        scope_kind: NotebookScopeKind::from_str_lossy(&scope_str),
        scope_json: row.get(10)?,
        plan_tier: GeminiPlanTier::from_str_lossy(&tier_str),
        source_count: row.get(12)?,
        total_word_estimate: row.get(13)?,
        status: row.get(14)?,
        last_exported_at: row.get(15)?,
        created_at: row.get(16)?,
    })
}

fn map_gemini_notebook_item_row(row: &Row<'_>) -> rusqlite::Result<GeminiNotebookItemRecord> {
    Ok(GeminiNotebookItemRecord {
        id: row.get(0)?,
        notebook_record_id: row.get(1)?,
        item_kind: row.get(2)?,
        item_id: row.get(3)?,
        content_hash: row.get(4)?,
        bundle_group_key: row.get(5)?,
        remote_source_name: row.get(6)?,
        exported_filename: row.get(7)?,
        exported_at: row.get(8)?,
    })
}

// ============================================================================
// Database Methods
// ============================================================================

impl Database {
    /// Inserts or updates a personal Google account row.
    /// When the upserted account is active (`!account.is_disconnected`), any other
    /// previously connected account is marked disconnected so only one active personal
    /// Google account is returned by `get_active_gemini_account`.
    pub fn upsert_gemini_account(&self, account: &GeminiAccountRecord) -> LockerResult<()> {
        let normalized_email = account.email.trim().to_ascii_lowercase();
        self.with_tx(|tx| {
            if !account.is_disconnected {
                tx.execute(
                    "UPDATE gemini_accounts SET is_disconnected = 1 WHERE id != ?1",
                    params![account.id],
                )?;
            }

            tx.execute(
                "INSERT INTO gemini_accounts (
                    id, email, display_name, avatar_url, plan_tier,
                    is_disconnected, session_expired, last_verified_at, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                ON CONFLICT(id) DO UPDATE SET
                    email = excluded.email,
                    display_name = excluded.display_name,
                    avatar_url = excluded.avatar_url,
                    plan_tier = excluded.plan_tier,
                    is_disconnected = excluded.is_disconnected,
                    session_expired = excluded.session_expired,
                    last_verified_at = excluded.last_verified_at",
                params![
                    account.id,
                    normalized_email,
                    account.display_name,
                    account.avatar_url,
                    account.plan_tier.as_str(),
                    i64::from(account.is_disconnected),
                    i64::from(account.session_expired),
                    account.last_verified_at,
                    account.created_at,
                ],
            )?;
            Ok(())
        })
    }

    /// Returns the currently active (non-disconnected) personal Google account, if any.
    pub fn get_active_gemini_account(&self) -> LockerResult<Option<GeminiAccountRecord>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, email, display_name, avatar_url, plan_tier,
                            is_disconnected, session_expired, last_verified_at, created_at
                     FROM gemini_accounts
                     WHERE is_disconnected = 0
                     ORDER BY COALESCE(last_verified_at, created_at) DESC, created_at DESC
                     LIMIT 1",
                    [],
                    map_gemini_account_row,
                )
                .optional()?;
            Ok(row)
        })
    }

    /// Marks the specified personal Google account as disconnected while preserving local history.
    pub fn mark_gemini_account_disconnected(&self, account_id: &str) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE gemini_accounts
                 SET is_disconnected = 1, session_expired = 0
                 WHERE id = ?1",
                params![account_id],
            )?;
            Ok(())
        })
    }

    /// Updates the `session_expired` flag for a personal Google account.
    pub fn mark_gemini_account_session_expired(
        &self,
        account_id: &str,
        expired: bool,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE gemini_accounts SET session_expired = ?2 WHERE id = ?1",
                params![account_id, i64::from(expired)],
            )?;
            Ok(())
        })
    }

    /// Persists the user's Gemini Notebook plan tier preference into both `vault_settings`
    /// (`"gemini_notebook_tier"`) and any active `gemini_accounts` row.
    pub fn set_gemini_plan_tier(&self, tier: GeminiPlanTier) -> LockerResult<()> {
        let now = Utc::now().to_rfc3339();
        let tier_json = serde_json::to_string(&tier)?;
        self.with_tx(|tx| {
            tx.execute(
                "INSERT INTO vault_settings (key, value_json, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET
                     value_json = excluded.value_json,
                     updated_at = excluded.updated_at",
                params![VAULT_SETTING_GEMINI_NOTEBOOK_TIER, tier_json, now],
            )?;
            tx.execute(
                "UPDATE gemini_accounts SET plan_tier = ?1 WHERE is_disconnected = 0",
                params![tier.as_str()],
            )?;
            Ok(())
        })
    }

    /// Reads the user's Gemini Notebook plan tier preference from `vault_settings`
    /// (falling back to the active `gemini_accounts` row, then `GeminiPlanTier::Free`).
    pub fn get_gemini_plan_tier(&self) -> LockerResult<GeminiPlanTier> {
        self.with_conn(|conn| {
            let setting_val: Option<String> = conn
                .query_row(
                    "SELECT value_json FROM vault_settings WHERE key = ?1",
                    params![VAULT_SETTING_GEMINI_NOTEBOOK_TIER],
                    |row| row.get(0),
                )
                .optional()?;

            if let Some(raw_json) = setting_val {
                if let Ok(parsed) = serde_json::from_str::<GeminiPlanTier>(&raw_json) {
                    return Ok(parsed);
                }
                if let Ok(raw_str) = serde_json::from_str::<String>(&raw_json) {
                    return Ok(GeminiPlanTier::from_str_lossy(&raw_str));
                }
                return Ok(GeminiPlanTier::from_str_lossy(&raw_json));
            }

            let acct_tier: Option<String> = conn
                .query_row(
                    "SELECT plan_tier FROM gemini_accounts
                     WHERE is_disconnected = 0
                     ORDER BY COALESCE(last_verified_at, created_at) DESC
                     LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;

            Ok(acct_tier
                .as_deref()
                .map(GeminiPlanTier::from_str_lossy)
                .unwrap_or_default())
        })
    }

    /// Inserts a new `gemini_notebooks` tracking row.
    pub fn insert_gemini_notebook(&self, rec: &GeminiNotebookRecord) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO gemini_notebooks (
                    id, course_id, gemini_account_id, delivery_mode,
                    remote_notebook_name, remote_notebook_id, web_url, local_pack_path,
                    title, scope_kind, scope_json, plan_tier,
                    source_count, total_word_estimate, status, last_exported_at, created_at
                ) VALUES (
                    ?1, ?2, ?3, ?4,
                    ?5, ?6, ?7, ?8,
                    ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17
                )",
                params![
                    rec.id,
                    rec.course_id,
                    rec.gemini_account_id,
                    rec.delivery_mode.as_str(),
                    rec.remote_notebook_name,
                    rec.remote_notebook_id,
                    rec.web_url,
                    rec.local_pack_path,
                    rec.title,
                    rec.scope_kind.as_str(),
                    rec.scope_json,
                    rec.plan_tier.as_str(),
                    rec.source_count,
                    rec.total_word_estimate,
                    rec.status,
                    rec.last_exported_at,
                    rec.created_at,
                ],
            )?;
            Ok(())
        })
    }

    /// Updates status, remote/local pointers, counts, and timestamp on an existing notebook record.
    /// Optional metadata arguments (`remote_name`, `remote_id`, `web_url`, `local_pack_path`,
    /// `last_exported_at`) preserve existing values when `None` is passed.
    #[allow(clippy::too_many_arguments)]
    pub fn update_gemini_notebook_status(
        &self,
        id: &str,
        status: &str,
        remote_name: Option<&str>,
        remote_id: Option<&str>,
        web_url: Option<&str>,
        local_pack_path: Option<&str>,
        source_count: i64,
        total_words: i64,
        last_exported_at: Option<&str>,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE gemini_notebooks
                 SET status = ?1,
                     remote_notebook_name = COALESCE(?2, remote_notebook_name),
                     remote_notebook_id = COALESCE(?3, remote_notebook_id),
                     web_url = COALESCE(?4, web_url),
                     local_pack_path = COALESCE(?5, local_pack_path),
                     source_count = ?6,
                     total_word_estimate = ?7,
                     last_exported_at = COALESCE(?8, last_exported_at)
                 WHERE id = ?9",
                params![
                    status,
                    remote_name,
                    remote_id,
                    web_url,
                    local_pack_path,
                    source_count,
                    total_words,
                    last_exported_at,
                    id,
                ],
            )?;
            Ok(())
        })
    }

    /// Updates the persisted title of a linked `gemini_notebooks` record.
    pub fn update_gemini_notebook_title(&self, id: &str, title: &str) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE gemini_notebooks SET title = ?1 WHERE id = ?2",
                params![title, id],
            )?;
            Ok(())
        })
    }

    /// Updates the persisted scope metadata (`scope_kind` + serialized `scope_json`) of a linked
    /// `gemini_notebooks` record when its scope or 5-bucket recipe is expanded.
    /// (`scope_label` is derived dynamically from `scope_json` when building summaries.)
    pub fn update_gemini_notebook_scope(
        &self,
        id: &str,
        scope_kind: NotebookScopeKind,
        _scope_label: &str,
        scope_json: &str,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE gemini_notebooks
                 SET scope_kind = ?1,
                     scope_json = ?2
                 WHERE id = ?3",
                params![scope_kind.as_str(), scope_json, id],
            )?;
            Ok(())
        })
    }

    /// Fetches a single `gemini_notebooks` record by local UUID.
    pub fn get_gemini_notebook(&self, id: &str) -> LockerResult<Option<GeminiNotebookRecord>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, course_id, gemini_account_id, delivery_mode,
                            remote_notebook_name, remote_notebook_id, web_url, local_pack_path,
                            title, scope_kind, scope_json, plan_tier,
                            source_count, total_word_estimate, status, last_exported_at, created_at
                     FROM gemini_notebooks
                     WHERE id = ?1",
                    params![id],
                    map_gemini_notebook_row,
                )
                .optional()?;
            Ok(row)
        })
    }

    /// Lists all linked Gemini Notebooks (API & Local Pack) for a course, most recently exported first.
    pub fn list_course_gemini_notebooks(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<GeminiNotebookRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, course_id, gemini_account_id, delivery_mode,
                        remote_notebook_name, remote_notebook_id, web_url, local_pack_path,
                        title, scope_kind, scope_json, plan_tier,
                        source_count, total_word_estimate, status, last_exported_at, created_at
                 FROM gemini_notebooks
                 WHERE course_id = ?1
                 ORDER BY COALESCE(last_exported_at, created_at) DESC, created_at DESC",
            )?;
            let rows = stmt
                .query_map(params![course_id], map_gemini_notebook_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Removes a local `gemini_notebooks` record (cascading to exports & tracked items).
    /// Does not delete any remote notebook in Google.
    pub fn delete_gemini_notebook(&self, id: &str) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute("DELETE FROM gemini_notebooks WHERE id = ?1", params![id])?;
            Ok(())
        })
    }

    /// Validates whether `raw_path` matches a `local_pack_path` recorded in `gemini_notebooks`.
    ///
    /// Matches either exact normalized string equality or canonicalized path equality (handling
    /// OS symlinks such as `/var` vs `/private/var` on macOS or trailing slashes). Returns the
    /// DB-recorded path (canonicalized when present on disk) if matched, or `Ok(None)` otherwise.
    pub fn find_local_pack_path_match(
        &self,
        raw_path: &str,
    ) -> LockerResult<Option<std::path::PathBuf>> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Ok(None);
        }

        let input_path = std::path::Path::new(trimmed);
        let input_canonical = std::fs::canonicalize(input_path).ok();

        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT local_pack_path
                 FROM gemini_notebooks
                 WHERE local_pack_path IS NOT NULL AND TRIM(local_pack_path) != ''",
            )?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;

            for stored in rows {
                let stored_trimmed = stored.trim();
                let stored_path = std::path::Path::new(stored_trimmed);
                let stored_canonical = std::fs::canonicalize(stored_path).ok();

                if let (Some(ref c_in), Some(ref c_stored)) = (&input_canonical, &stored_canonical)
                {
                    if c_in == c_stored {
                        return Ok(Some(c_stored.clone()));
                    }
                }

                if stored_trimmed == trimmed
                    || stored_trimmed.trim_end_matches(['/', '\\'])
                        == trimmed.trim_end_matches(['/', '\\'])
                {
                    return Ok(Some(
                        stored_canonical.unwrap_or_else(|| stored_path.to_path_buf()),
                    ));
                }
            }

            Ok(None)
        })
    }

    /// Atomically inserts or updates exported item content-hash rows for a notebook.
    pub fn upsert_gemini_notebook_items(
        &self,
        notebook_record_id: &str,
        items: &[GeminiNotebookItemRecord],
    ) -> LockerResult<()> {
        if items.is_empty() {
            return Ok(());
        }
        self.with_tx(|tx| {
            let mut stmt = tx.prepare(
                "INSERT INTO gemini_notebook_items (
                    notebook_record_id, item_kind, item_id, content_hash,
                    bundle_group_key, remote_source_name, exported_filename, exported_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ON CONFLICT(notebook_record_id, item_kind, item_id) DO UPDATE SET
                    content_hash = excluded.content_hash,
                    bundle_group_key = excluded.bundle_group_key,
                    remote_source_name = COALESCE(excluded.remote_source_name, gemini_notebook_items.remote_source_name),
                    exported_filename = excluded.exported_filename,
                    exported_at = excluded.exported_at",
            )?;
            for item in items {
                stmt.execute(params![
                    notebook_record_id,
                    item.item_kind,
                    item.item_id,
                    item.content_hash,
                    item.bundle_group_key,
                    item.remote_source_name,
                    item.exported_filename,
                    item.exported_at,
                ])?;
            }
            Ok(())
        })
    }

    /// Lists all tracked exported source items for a notebook (ordered by insertion ID).
    pub fn list_gemini_notebook_items(
        &self,
        notebook_record_id: &str,
    ) -> LockerResult<Vec<GeminiNotebookItemRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, notebook_record_id, item_kind, item_id, content_hash,
                        bundle_group_key, remote_source_name, exported_filename, exported_at
                 FROM gemini_notebook_items
                 WHERE notebook_record_id = ?1
                 ORDER BY id ASC",
            )?;
            let rows = stmt
                .query_map(params![notebook_record_id], map_gemini_notebook_item_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Records the start of a notebook export / append / local-pack run.
    pub fn insert_gemini_export_run(&self, run: &GeminiExportRunRecord) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO gemini_notebook_exports (
                    id, notebook_record_id, course_id, operation, status,
                    sources_planned, sources_uploaded, sources_failed,
                    warnings_json, error_message, started_at, finished_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    run.id,
                    run.notebook_record_id,
                    run.course_id,
                    run.operation,
                    run.status,
                    run.sources_planned,
                    run.sources_uploaded,
                    run.sources_failed,
                    run.warnings_json,
                    run.error_message,
                    run.started_at,
                    run.finished_at,
                ],
            )?;
            Ok(())
        })
    }

    /// Finalizes a notebook export run row with terminal status, counts, warnings, and error details.
    #[allow(clippy::too_many_arguments)]
    pub fn finish_gemini_export_run(
        &self,
        run_id: &str,
        status: &str,
        uploaded: i64,
        failed: i64,
        warnings_json: Option<&str>,
        error_message: Option<&str>,
        finished_at: &str,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE gemini_notebook_exports
                 SET status = ?1,
                     sources_uploaded = ?2,
                     sources_failed = ?3,
                     warnings_json = ?4,
                     error_message = ?5,
                     finished_at = ?6
                 WHERE id = ?7",
                params![
                    status,
                    uploaded,
                    failed,
                    warnings_json,
                    error_message,
                    finished_at,
                    run_id,
                ],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{UpsertCourse, UpsertInstitution};
    use crate::models::{AuthMethod, CourseSyncStatus, EnrollmentState};

    fn seed_course(db: &Database, course_id: i64) {
        db.upsert_institution(&UpsertInstitution {
            id: "inst_test".into(),
            base_url: "https://canvas.test.edu".into(),
            display_name: "Test Univ".into(),
            auth_method: AuthMethod::Pat,
            canvas_user_id: Some(1),
            user_name: Some("Tester".into()),
            user_email: Some("tester@test.edu".into()),
            user_avatar_url: None,
            last_verified_at: Some("2026-12-01T00:00:00Z".into()),
        })
        .unwrap();
        db.upsert_course(&UpsertCourse {
            id: course_id,
            institution_id: "inst_test".into(),
            course_code: format!("CS {course_id}"),
            name: "Intro to Systems".into(),
            term_id: Some(1),
            term_name: "2026 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec!["Prof. Vance".into()],
            syllabus_html: None,
            syllabus_md_path: None,
            accent_hue: Some(220),
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: Some("2026-12-01T00:00:00Z".into()),
            raw_json: None,
        })
        .unwrap();
    }

    #[test]
    fn gemini_account_and_plan_tier_lifecycle() {
        let db = Database::open_in_memory().unwrap();

        // Default tier before any account or setting is Free
        assert_eq!(db.get_gemini_plan_tier().unwrap(), GeminiPlanTier::Free);
        assert_eq!(db.get_active_gemini_account().unwrap(), None);

        // Tier works before connecting a Google account (Local Pack users)
        db.set_gemini_plan_tier(GeminiPlanTier::Pro).unwrap();
        assert_eq!(db.get_gemini_plan_tier().unwrap(), GeminiPlanTier::Pro);

        let acct_id = gemini_account_id_for_email("Student@Gmail.com");
        assert_eq!(acct_id, gemini_account_id_for_email("  student@gmail.com "));
        assert_eq!(acct_id.len(), 32);

        let acct = GeminiAccountRecord {
            id: acct_id.clone(),
            email: "Student@Gmail.com".into(),
            display_name: Some("Demo Student".into()),
            avatar_url: Some("https://example.com/avatar.png".into()),
            plan_tier: GeminiPlanTier::Pro,
            is_disconnected: false,
            session_expired: false,
            last_verified_at: Some("2026-12-01T01:00:00Z".into()),
            created_at: "2026-12-01T00:00:00Z".into(),
        };
        db.upsert_gemini_account(&acct).unwrap();

        let active = db
            .get_active_gemini_account()
            .unwrap()
            .expect("active account");
        assert_eq!(active.email, "student@gmail.com");
        assert_eq!(active.plan_tier, GeminiPlanTier::Pro);
        assert!(!active.session_expired);

        // Updating tier updates both vault_settings and active account row
        db.set_gemini_plan_tier(GeminiPlanTier::Ultra).unwrap();
        assert_eq!(db.get_gemini_plan_tier().unwrap(), GeminiPlanTier::Ultra);
        assert_eq!(
            db.get_active_gemini_account().unwrap().unwrap().plan_tier,
            GeminiPlanTier::Ultra
        );

        // Session expired toggle
        db.mark_gemini_account_session_expired(&acct_id, true)
            .unwrap();
        assert!(
            db.get_active_gemini_account()
                .unwrap()
                .unwrap()
                .session_expired
        );
        db.mark_gemini_account_session_expired(&acct_id, false)
            .unwrap();
        assert!(
            !db.get_active_gemini_account()
                .unwrap()
                .unwrap()
                .session_expired
        );

        // Disconnect clears active account while keeping tier preference
        db.mark_gemini_account_disconnected(&acct_id).unwrap();
        assert_eq!(db.get_active_gemini_account().unwrap(), None);
        assert_eq!(db.get_gemini_plan_tier().unwrap(), GeminiPlanTier::Ultra);
    }

    #[test]
    fn notebooks_items_and_export_runs_crud_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        seed_course(&db, 101);

        let acct_id = gemini_account_id_for_email("alice@gmail.com");
        db.upsert_gemini_account(&GeminiAccountRecord {
            id: acct_id.clone(),
            email: "alice@gmail.com".into(),
            display_name: Some("Alice".into()),
            avatar_url: None,
            plan_tier: GeminiPlanTier::Free,
            is_disconnected: false,
            session_expired: false,
            last_verified_at: Some("2026-12-01T00:00:00Z".into()),
            created_at: "2026-12-01T00:00:00Z".into(),
        })
        .unwrap();

        let rec = GeminiNotebookRecord {
            id: "nb-uuid-1".into(),
            course_id: 101,
            gemini_account_id: Some(acct_id),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            remote_notebook_name: None,
            remote_notebook_id: None,
            web_url: None,
            local_pack_path: None,
            title: "CS 101 · Intro to Systems".into(),
            scope_kind: NotebookScopeKind::FullCourse,
            scope_json: r#"{"scope":{"kind":"full_course"}}"#.into(),
            plan_tier: GeminiPlanTier::Free,
            source_count: 0,
            total_word_estimate: 0,
            status: "creating".into(),
            last_exported_at: None,
            created_at: "2026-12-01T01:00:00Z".into(),
        };
        db.insert_gemini_notebook(&rec).unwrap();

        db.update_gemini_notebook_status(
            "nb-uuid-1",
            "synced",
            Some("notebooks/remote-1"),
            Some("remote-1"),
            Some("https://notebook.google.com/notebook/remote-1"),
            None,
            6,
            12_500,
            Some("2026-12-01T01:05:00Z"),
        )
        .unwrap();

        // Second status update passing None for remote fields preserves existing URL
        db.update_gemini_notebook_status(
            "nb-uuid-1",
            "partial",
            None,
            None,
            None,
            None,
            8,
            15_000,
            Some("2026-12-01T02:00:00Z"),
        )
        .unwrap();

        let loaded = db
            .get_gemini_notebook("nb-uuid-1")
            .unwrap()
            .expect("notebook");
        assert_eq!(loaded.status, "partial");
        assert_eq!(
            loaded.web_url.as_deref(),
            Some("https://notebook.google.com/notebook/remote-1")
        );
        assert_eq!(loaded.source_count, 8);
        assert_eq!(loaded.total_word_estimate, 15_000);

        // List by course
        let list = db.list_course_gemini_notebooks(101).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "nb-uuid-1");

        // Upsert items & verify conflict update (zero duplication)
        let items = vec![
            GeminiNotebookItemRecord {
                id: 0,
                notebook_record_id: "nb-uuid-1".into(),
                item_kind: "file".into(),
                item_id: "5001".into(),
                content_hash: "hash-v1".into(),
                bundle_group_key: Some("standalone".into()),
                remote_source_name: Some("notebooks/remote-1/sources/s1".into()),
                exported_filename: "Lecture 01.pdf".into(),
                exported_at: "2026-12-01T01:02:00Z".into(),
            },
            GeminiNotebookItemRecord {
                id: 0,
                notebook_record_id: "nb-uuid-1".into(),
                item_kind: "page".into(),
                item_id: "101:week-1".into(),
                content_hash: "hash-p1".into(),
                bundle_group_key: Some("module:10".into()),
                remote_source_name: Some("notebooks/remote-1/sources/s2".into()),
                exported_filename: "Module 01 - Foundations (Pages & Notes).md".into(),
                exported_at: "2026-12-01T01:03:00Z".into(),
            },
        ];
        db.upsert_gemini_notebook_items("nb-uuid-1", &items)
            .unwrap();
        assert_eq!(db.list_gemini_notebook_items("nb-uuid-1").unwrap().len(), 2);

        // Update content_hash for file:5001 while preserving remote_source_name when None
        db.upsert_gemini_notebook_items(
            "nb-uuid-1",
            &[GeminiNotebookItemRecord {
                id: 0,
                notebook_record_id: "nb-uuid-1".into(),
                item_kind: "file".into(),
                item_id: "5001".into(),
                content_hash: "hash-v2".into(),
                bundle_group_key: Some("standalone".into()),
                remote_source_name: None,
                exported_filename: "Lecture 01 (Updated).pdf".into(),
                exported_at: "2026-12-01T02:00:00Z".into(),
            }],
        )
        .unwrap();
        let after_upsert = db.list_gemini_notebook_items("nb-uuid-1").unwrap();
        assert_eq!(after_upsert.len(), 2);
        assert_eq!(after_upsert[0].content_hash, "hash-v2");
        assert_eq!(
            after_upsert[0].remote_source_name.as_deref(),
            Some("notebooks/remote-1/sources/s1")
        );

        // Export run insert + finish
        db.insert_gemini_export_run(&GeminiExportRunRecord {
            id: "run-1".into(),
            notebook_record_id: "nb-uuid-1".into(),
            course_id: 101,
            operation: "create".into(),
            status: "running".into(),
            sources_planned: 6,
            sources_uploaded: 0,
            sources_failed: 0,
            warnings_json: None,
            error_message: None,
            started_at: "2026-12-01T01:00:00Z".into(),
            finished_at: None,
        })
        .unwrap();
        db.finish_gemini_export_run(
            "run-1",
            "completed",
            6,
            0,
            Some("[]"),
            None,
            "2026-12-01T01:05:00Z",
        )
        .unwrap();

        let (run_status, uploaded): (String, i64) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status, sources_uploaded FROM gemini_notebook_exports WHERE id = 'run-1'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!(run_status, "completed");
        assert_eq!(uploaded, 6);

        // Delete notebook cascades to items & runs
        db.delete_gemini_notebook("nb-uuid-1").unwrap();
        assert_eq!(db.get_gemini_notebook("nb-uuid-1").unwrap(), None);
        assert!(db
            .list_gemini_notebook_items("nb-uuid-1")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn update_gemini_notebook_title_and_scope_persist_cleanly() {
        let db = Database::open_in_memory().unwrap();
        seed_course(&db, 202);

        let rec = GeminiNotebookRecord {
            id: "nb-rename-scope".into(),
            course_id: 202,
            gemini_account_id: None,
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            remote_notebook_name: Some("notebooks/remote-202".into()),
            remote_notebook_id: Some("remote-202".into()),
            web_url: Some("https://notebook.google.com/notebook/remote-202".into()),
            local_pack_path: None,
            title: "CS 202 · Module 1".into(),
            scope_kind: NotebookScopeKind::Modules,
            scope_json: r#"{"scope":{"kind":"modules","moduleIds":[1]},"recipe":{"includeCourseMaterials":true,"includeAssignments":false,"classQaMode":"off","includeMyWork":false,"includeCode":false}}"#.into(),
            plan_tier: GeminiPlanTier::Free,
            source_count: 3,
            total_word_estimate: 4_200,
            status: "synced".into(),
            last_exported_at: Some("2026-12-01T01:00:00Z".into()),
            created_at: "2026-12-01T01:00:00Z".into(),
        };
        db.insert_gemini_notebook(&rec).unwrap();

        db.update_gemini_notebook_title("nb-rename-scope", "CS 202 · Midterm Prep")
            .unwrap();
        let after_title = db
            .get_gemini_notebook("nb-rename-scope")
            .unwrap()
            .expect("notebook after title update");
        assert_eq!(after_title.title, "CS 202 · Midterm Prep");
        assert_eq!(after_title.scope_kind, NotebookScopeKind::Modules);
        assert_eq!(after_title.source_count, 3);

        let expanded_json = r#"{"scope":{"kind":"modules","moduleIds":[1,2]},"recipe":{"includeCourseMaterials":true,"includeAssignments":true,"classQaMode":"high_signal","includeMyWork":false,"includeCode":false}}"#;
        db.update_gemini_notebook_scope(
            "nb-rename-scope",
            NotebookScopeKind::Modules,
            "2 modules",
            expanded_json,
        )
        .unwrap();
        let after_scope = db
            .get_gemini_notebook("nb-rename-scope")
            .unwrap()
            .expect("notebook after scope update");
        assert_eq!(after_scope.title, "CS 202 · Midterm Prep");
        assert_eq!(after_scope.scope_kind, NotebookScopeKind::Modules);
        assert_eq!(after_scope.scope_json, expanded_json);

        let full_course_json = r#"{"scope":{"kind":"full_course"},"recipe":{"includeCourseMaterials":true,"includeAssignments":true,"classQaMode":"high_signal","includeMyWork":true,"includeCode":false}}"#;
        db.update_gemini_notebook_scope(
            "nb-rename-scope",
            NotebookScopeKind::FullCourse,
            "Full course",
            full_course_json,
        )
        .unwrap();
        let after_full = db
            .get_gemini_notebook("nb-rename-scope")
            .unwrap()
            .expect("notebook after full course upgrade");
        assert_eq!(after_full.scope_kind, NotebookScopeKind::FullCourse);
        assert_eq!(after_full.scope_json, full_course_json);
        assert_eq!(
            after_full.remote_notebook_name.as_deref(),
            Some("notebooks/remote-202")
        );
    }
}
