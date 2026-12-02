use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;

use chrono::Utc;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::auth::{CredentialStore, StoredCredential};
use crate::connectors::gradescope::{
    render_gradescope_feedback_markdown, GradescopeClient, GradescopeClientConfig,
};
use crate::connectors::matcher::{match_assignment_with_external_id, CanvasAssignmentCandidate};
use crate::connectors::ConnectorPlatform;
use crate::db::{
    deterministic_external_submission_file_id, deterministic_external_submission_id, CourseRecord,
    Database, UpsertExternalSubmission, UpsertExternalSubmissionFile,
};
use crate::error::{LockerError, LockerResult};
use crate::models::{
    ExternalAccount, ExternalCourseLink, ExternalSyncResult, SearchEntityKind, VaultSettings,
};
use crate::search::{
    extract_text_from_bytes, extract_text_from_file, upsert_search_document, SearchDocument,
};
use crate::vault::fs_ops::{atomic_write_bytes, atomic_write_str, resolve_vault_path};
use crate::vault::layout::{
    compute_course_disambiguators, disambiguate_filename, external_submission_feedback_path,
    external_submission_file_path, sanitize_segment, standalone_external_submission_feedback_path,
    standalone_external_submission_file_path, CoursePathInfo,
};

/// Runtime options controlling an external platform sync invocation.
#[derive(Debug, Clone, Default)]
pub struct ExternalSyncOptions {
    pub account_id: Option<String>,
    pub course_id: Option<i64>,
    pub allow_localhost_http: bool,
    pub gradescope_request_delay_ms: Option<u64>,
}

/// Live progress snapshot emitted by the external sync engine at every course & item step.
#[derive(Debug, Clone)]
pub struct ExternalSyncProgressUpdate {
    pub platform: Option<String>,
    pub account_id: Option<String>,
    pub account_name: Option<String>,
    pub active_course_name: Option<String>,
    pub active_item_label: Option<String>,
    pub courses_done: u64,
    pub courses_total: u64,
    pub items_done: u64,
    pub items_total: u64,
    pub files_downloaded: u64,
    pub submissions_synced: u64,
    pub message: String,
}

/// Callback receiving live external sync progress & warnings from `run_external_sync_with_control`.
pub trait ExternalSyncProgressCallback: Send + Sync {
    fn on_progress(&self, update: ExternalSyncProgressUpdate);
    fn on_warning(&self, warning: String);
}

struct ExternalSyncRunCtx<'a> {
    cancel_token: CancellationToken,
    progress: Option<&'a dyn ExternalSyncProgressCallback>,
    courses_total: u64,
}

impl<'a> ExternalSyncRunCtx<'a> {
    fn check_cancelled(&self) -> LockerResult<()> {
        if self.cancel_token.is_cancelled() {
            Err(LockerError::cancelled("External sync cancelled by user"))
        } else {
            Ok(())
        }
    }

    async fn cancellable<T, F>(&self, fut: F) -> LockerResult<T>
    where
        F: Future<Output = LockerResult<T>>,
    {
        if self.cancel_token.is_cancelled() {
            return Err(LockerError::cancelled("External sync cancelled by user"));
        }
        tokio::select! {
            biased;
            _ = self.cancel_token.cancelled() => {
                Err(LockerError::cancelled("External sync cancelled by user"))
            }
            res = fut => res,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_progress(
        &self,
        account: &ExternalAccount,
        active_course_name: Option<String>,
        active_item_label: Option<String>,
        items_done: u64,
        items_total: u64,
        result: &ExternalSyncResult,
        message: String,
    ) {
        if let Some(cb) = self.progress {
            cb.on_progress(ExternalSyncProgressUpdate {
                platform: Some(account.platform.clone()),
                account_id: Some(account.id.clone()),
                account_name: Some(account.display_name.clone()),
                active_course_name,
                active_item_label,
                courses_done: result.courses_synced,
                courses_total: self.courses_total.max(result.courses_synced),
                items_done,
                items_total,
                files_downloaded: result.files_downloaded,
                submissions_synced: result.submissions_synced,
                message,
            });
        }
    }

    fn push_warning(&self, result: &mut ExternalSyncResult, warning: String) {
        result.warnings.push(warning.clone());
        if let Some(cb) = self.progress {
            cb.on_warning(warning);
        }
    }
}

/// Runs a strictly read-only external platform sync (currently Gradescope), writing
/// artifacts into Locker's local Vault, persisting SQLite records, and indexing downloaded
/// PDFs, feedback Markdown, and code files into FTS5.
pub async fn run_external_sync(
    db: &Database,
    vault_root: &Path,
    credential_store: &dyn CredentialStore,
    options: &ExternalSyncOptions,
) -> LockerResult<ExternalSyncResult> {
    match run_external_sync_with_control(
        db,
        vault_root,
        credential_store,
        options,
        None,
        CancellationToken::new(),
        None,
    )
    .await
    {
        Ok(res) => Ok(res),
        Err(boxed) => Err(boxed.0),
    }
}

/// Runs external platform sync with cooperative `CancellationToken`, live progress callbacks,
/// standalone (unlinked) course support, and partial summary preservation on error/cancel.
pub async fn run_external_sync_with_control(
    db: &Database,
    vault_root: &Path,
    credential_store: &dyn CredentialStore,
    options: &ExternalSyncOptions,
    run_id: Option<String>,
    cancel_token: CancellationToken,
    progress: Option<&dyn ExternalSyncProgressCallback>,
) -> Result<ExternalSyncResult, Box<(LockerError, ExternalSyncResult)>> {
    let mut result = ExternalSyncResult {
        run_id: Some(run_id.unwrap_or_else(|| Uuid::new_v4().to_string())),
        ..Default::default()
    };

    let all_accounts = match db.list_external_accounts() {
        Ok(a) => a,
        Err(err) => return Err(Box::new((err, result))),
    };
    let target_accounts: Vec<ExternalAccount> = if let Some(ref target_id) = options.account_id {
        let Some(acct) = all_accounts.into_iter().find(|a| a.id == *target_id) else {
            return Err(Box::new((
                LockerError::invalid_input(format!("External account `{target_id}` not found")),
                result,
            )));
        };
        if acct.is_disconnected {
            return Err(Box::new((
                LockerError::auth_required(format!(
                    "{} is disconnected. Reconnect it in Settings before syncing.",
                    acct.display_name
                )),
                result,
            )));
        }
        vec![acct]
    } else {
        all_accounts
            .into_iter()
            .filter(|a| !a.is_disconnected)
            .collect()
    };

    let settings = match db.get_vault_settings() {
        Ok(s) => s,
        Err(err) => return Err(Box::new((err, result))),
    };
    let owners = match db.list_course_root_owners() {
        Ok(o) => o,
        Err(err) => return Err(Box::new((err, result))),
    };
    let disambiguators = compute_course_disambiguators(
        &owners,
        settings.layout_preset,
        Some(&settings.layout_template),
        true,
    );

    // Pre-compute total enabled course links across target accounts for smooth progress reporting.
    let mut courses_total = 0u64;
    for account in &target_accounts {
        if let Ok(links) = db.list_external_course_links(Some(&account.id), options.course_id) {
            courses_total += filter_enabled_links(links, options.course_id).len() as u64;
        }
    }

    let ctx = ExternalSyncRunCtx {
        cancel_token,
        progress,
        courses_total,
    };

    let single_account_mode = options.account_id.is_some();

    for account in &target_accounts {
        if let Err(err) = ctx.check_cancelled() {
            return Err(Box::new((err, result)));
        }

        let Some(platform) = ConnectorPlatform::from_str_opt(&account.platform) else {
            ctx.push_warning(
                &mut result,
                format!(
                    "Skipped unsupported external platform `{}` on account `{}`",
                    account.platform, account.display_name
                ),
            );
            continue;
        };

        if account.auth_method.eq_ignore_ascii_case("demo") {
            let links = db
                .list_external_course_links(Some(&account.id), options.course_id)
                .unwrap_or_default();
            let enabled_links = filter_enabled_links(links, options.course_id);
            let now_iso = Utc::now().to_rfc3339();
            for link in &enabled_links {
                if let Err(err) = ctx.check_cancelled() {
                    return Err(Box::new((err, result)));
                }
                let course_label = link_display_name(link);
                ctx.emit_progress(
                    account,
                    Some(course_label),
                    Some("Offline demo archive up to date".to_string()),
                    1,
                    1,
                    &result,
                    format!("Verified {} (offline demo)", link.external_name),
                );
                let _ = db.mark_external_course_link_synced(&link.id, &now_iso);
                result.courses_synced += 1;
            }
            let _ = db.set_external_account_session_expired(&account.id, false);
            result.accounts_synced += 1;
            continue;
        }

        ctx.emit_progress(
            account,
            None,
            None,
            0,
            0,
            &result,
            format!("Syncing {}…", account.display_name),
        );

        let account_res = match platform {
            ConnectorPlatform::Gradescope => {
                sync_gradescope_account(
                    db,
                    vault_root,
                    credential_store,
                    account,
                    &settings,
                    &disambiguators,
                    options,
                    &ctx,
                    &mut result,
                )
                .await
            }
        };

        match account_res {
            Ok(()) => {
                let _ = db.set_external_account_session_expired(&account.id, false);
                result.accounts_synced += 1;
            }
            Err(err @ LockerError::Cancelled { .. }) => {
                return Err(Box::new((err, result)));
            }
            Err(err @ LockerError::AuthRequired { .. }) => {
                let _ = db.set_external_account_session_expired(&account.id, true);
                if single_account_mode {
                    return Err(Box::new((err, result)));
                }
                ctx.push_warning(
                    &mut result,
                    format!(
                        "{} session expired — reconnect in Settings ({err})",
                        account.display_name
                    ),
                );
            }
            Err(err) => {
                if single_account_mode {
                    return Err(Box::new((err, result)));
                }
                ctx.push_warning(
                    &mut result,
                    format!("{} sync failed: {err}", account.display_name),
                );
            }
        }
    }

    Ok(result)
}

fn course_path_info<'a>(
    course: &'a CourseRecord,
    disambiguators: &'a HashMap<i64, String>,
) -> CoursePathInfo<'a> {
    CoursePathInfo {
        term_name: &course.term_name,
        course_code: &course.course_code,
        course_name: &course.name,
        institution_name: Some(&course.institution_name),
        disambiguator: disambiguators.get(&course.id).map(String::as_str),
    }
}

fn course_label_for(course: &CourseRecord) -> String {
    format!("{} · {}", course.term_name, course.course_code)
}

fn standalone_course_label(link: &ExternalCourseLink, platform_display: &str) -> String {
    let term = link
        .external_term
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Standalone");
    let code = link
        .external_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&link.external_name);
    format!("{term} · {code} ({platform_display})")
}

fn link_display_name(link: &ExternalCourseLink) -> String {
    match link
        .external_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(code) if !link.external_name.eq_ignore_ascii_case(code) => {
            format!("{code} — {}", link.external_name)
        }
        _ => link.external_name.clone(),
    }
}

fn gradescope_client_config(options: &ExternalSyncOptions) -> GradescopeClientConfig {
    let mut cfg = GradescopeClientConfig {
        allow_localhost_http: options.allow_localhost_http,
        ..GradescopeClientConfig::default()
    };
    if let Some(delay) = options.gradescope_request_delay_ms {
        cfg.request_delay_ms = delay;
        if delay == 0 {
            cfg.request_jitter_ms = 0;
        }
    } else if options.allow_localhost_http {
        cfg.request_delay_ms = 0;
        cfg.request_jitter_ms = 0;
        cfg.initial_backoff_ms = 10;
        cfg.max_backoff_ms = 50;
    }
    cfg
}

fn load_required_platform_credential(
    credential_store: &dyn CredentialStore,
    platform: &str,
    account: &ExternalAccount,
) -> LockerResult<StoredCredential> {
    credential_store
        .load_platform(platform, &account.id)?
        .ok_or_else(|| {
            LockerError::auth_required(format!(
                "No stored credentials found for {}. Reconnect it in Settings.",
                account.display_name
            ))
        })
}

fn filter_enabled_links(
    links: Vec<ExternalCourseLink>,
    course_filter: Option<i64>,
) -> Vec<ExternalCourseLink> {
    links
        .into_iter()
        .filter(|l| l.sync_enabled && (course_filter.is_none() || l.course_id == course_filter))
        .collect()
}

// ============================================================================
// Connector #1: Gradescope Sync
// ============================================================================

enum GradescopeCourseTarget<'a> {
    Linked {
        course: &'a CourseRecord,
        cinfo: CoursePathInfo<'a>,
        course_label: String,
    },
    Standalone {
        link: &'a ExternalCourseLink,
        course_label: String,
    },
}

impl<'a> GradescopeCourseTarget<'a> {
    fn course_id_opt(&self) -> Option<i64> {
        match self {
            Self::Linked { course, .. } => Some(course.id),
            Self::Standalone { .. } => None,
        }
    }

    fn fts_course_id(&self) -> i64 {
        match self {
            Self::Linked { course, .. } => course.id,
            Self::Standalone { .. } => 0,
        }
    }

    fn course_label(&self) -> &str {
        match self {
            Self::Linked { course_label, .. } | Self::Standalone { course_label, .. } => {
                course_label
            }
        }
    }

    fn feedback_path(
        &self,
        settings: &VaultSettings,
        matched_assignment_name: Option<&str>,
        title: &str,
    ) -> String {
        match self {
            Self::Linked { cinfo, .. } => external_submission_feedback_path(
                settings.layout_preset,
                Some(&settings.layout_template),
                *cinfo,
                None,
                matched_assignment_name,
                Some(title),
                "gradescope",
            ),
            Self::Standalone { link, .. } => standalone_external_submission_feedback_path(
                "gradescope",
                link.external_term.as_deref(),
                link.external_code.as_deref(),
                &link.external_name,
                title,
            ),
        }
    }

    fn file_path(
        &self,
        settings: &VaultSettings,
        matched_assignment_name: Option<&str>,
        title: &str,
        filename: &str,
    ) -> String {
        match self {
            Self::Linked { cinfo, .. } => external_submission_file_path(
                settings.layout_preset,
                Some(&settings.layout_template),
                *cinfo,
                None,
                matched_assignment_name,
                Some(title),
                "gradescope",
                filename,
            ),
            Self::Standalone { link, .. } => standalone_external_submission_file_path(
                "gradescope",
                link.external_term.as_deref(),
                link.external_code.as_deref(),
                &link.external_name,
                title,
                filename,
            ),
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn sync_gradescope_account(
    db: &Database,
    vault_root: &Path,
    credential_store: &dyn CredentialStore,
    account: &ExternalAccount,
    settings: &VaultSettings,
    disambiguators: &HashMap<i64, String>,
    options: &ExternalSyncOptions,
    ctx: &ExternalSyncRunCtx<'_>,
    result: &mut ExternalSyncResult,
) -> LockerResult<()> {
    ctx.check_cancelled()?;
    let cred = load_required_platform_credential(credential_store, "gradescope", account)?;
    let client = GradescopeClient::with_config(cred, gradescope_client_config(options))?;

    let links = filter_enabled_links(
        db.list_external_course_links(Some(&account.id), options.course_id)?,
        options.course_id,
    );

    for link in links {
        ctx.check_cancelled()?;
        let display_course = link_display_name(&link);
        ctx.emit_progress(
            account,
            Some(display_course.clone()),
            None,
            0,
            0,
            result,
            format!("Fetching Gradescope assignments for {display_course}…"),
        );

        let linked_course = match link.course_id {
            Some(local_course_id) => match db.get_course_record(local_course_id)? {
                Some(course) => Some(course),
                None => {
                    ctx.push_warning(
                        result,
                        format!(
                            "Gradescope course `{}` points to missing local course {local_course_id}",
                            link.external_name
                        ),
                    );
                    continue;
                }
            },
            None => None,
        };

        let target = match linked_course.as_ref() {
            Some(course) => GradescopeCourseTarget::Linked {
                course,
                cinfo: course_path_info(course, disambiguators),
                course_label: course_label_for(course),
            },
            None => GradescopeCourseTarget::Standalone {
                link: &link,
                course_label: standalone_course_label(&link, "Gradescope"),
            },
        };

        sync_gradescope_course_link(
            db, vault_root, &client, account, &link, &target, settings, ctx, result,
        )
        .await?;

        let now = Utc::now().to_rfc3339();
        db.mark_external_course_link_synced(&link.id, &now)?;
        result.courses_synced += 1;
        ctx.emit_progress(
            account,
            Some(display_course.clone()),
            None,
            0,
            0,
            result,
            format!("Finished Gradescope sync for {display_course}"),
        );
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn sync_gradescope_course_link(
    db: &Database,
    vault_root: &Path,
    client: &GradescopeClient,
    account: &ExternalAccount,
    link: &ExternalCourseLink,
    target: &GradescopeCourseTarget<'_>,
    settings: &VaultSettings,
    ctx: &ExternalSyncRunCtx<'_>,
    result: &mut ExternalSyncResult,
) -> LockerResult<()> {
    let gs_assignments = ctx
        .cancellable(client.list_course_assignments(&link.external_course_id))
        .await?;

    let mut assignment_candidates = Vec::new();
    let mut assignment_name_by_id: HashMap<i64, String> = HashMap::new();
    if let Some(course_id) = target.course_id_opt() {
        let canvas_assignments = db.list_course_assignment_records(course_id)?;
        assignment_candidates.reserve(canvas_assignments.len());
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
    }

    let display_course = link_display_name(link);
    let items_total = gs_assignments
        .iter()
        .filter(|a| a.active_submission_id.is_some())
        .count() as u64;
    let mut items_done = 0u64;

    for gs_assign in gs_assignments {
        let Some(ref submission_id) = gs_assign.active_submission_id else {
            continue;
        };

        ctx.check_cancelled()?;
        ctx.emit_progress(
            account,
            Some(display_course.clone()),
            Some(gs_assign.title.clone()),
            items_done,
            items_total,
            result,
            format!("Fetching {} submission…", gs_assign.title),
        );

        let detail = match ctx
            .cancellable(client.fetch_submission_detail(
                &link.external_course_id,
                &gs_assign.assignment_id,
                submission_id,
            ))
            .await
        {
            Ok(d) => d,
            Err(err @ LockerError::Cancelled { .. })
            | Err(err @ LockerError::AuthRequired { .. }) => {
                return Err(err);
            }
            Err(err) => {
                ctx.push_warning(
                    result,
                    format!(
                        "Gradescope `{}` ({}) submission fetch warning: {err}",
                        link.external_name, gs_assign.title
                    ),
                );
                items_done += 1;
                continue;
            }
        };

        let matched_assignment_id = if assignment_candidates.is_empty() {
            None
        } else {
            match_assignment_with_external_id(
                Some(&gs_assign.assignment_id),
                gs_assign.submission_url.as_deref(),
                &gs_assign.title,
                &assignment_candidates,
            )
            .map(|(aid, _)| aid)
        };

        let matched_assignment_name = matched_assignment_id
            .and_then(|aid| assignment_name_by_id.get(&aid))
            .map(String::as_str);

        let ext_sub_id = deterministic_external_submission_id(
            "gradescope",
            &account.id,
            &format!(
                "{}:{}:{}",
                link.external_course_id, gs_assign.assignment_id, submission_id
            ),
        );

        let title = detail
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&gs_assign.title)
            .to_string();

        // Write Gradescope Feedback.md
        let feedback_md = render_gradescope_feedback_markdown(&gs_assign, &detail);
        let feedback_rel = target.feedback_path(settings, matched_assignment_name, &title);
        let feedback_abs = resolve_vault_path(vault_root, &feedback_rel)?;
        atomic_write_str(&feedback_abs, &feedback_md)?;

        let rubric_json = if !detail.rubric_items.is_empty() || !detail.grader_comments.is_empty() {
            serde_json::to_string(&serde_json::json!({
                "items": detail.rubric_items,
                "comments": detail.grader_comments,
            }))
            .ok()
        } else {
            None
        };
        let autograder_json = detail
            .autograder
            .as_ref()
            .and_then(|ag| serde_json::to_string(ag).ok());
        let regrades_json = if !detail.regrade_requests.is_empty() {
            serde_json::to_string(&detail.regrade_requests).ok()
        } else {
            None
        };

        let status = if detail.score.or(gs_assign.score).is_some() {
            "graded".to_string()
        } else if !gs_assign.status.trim().is_empty() {
            gs_assign.status.to_ascii_lowercase()
        } else {
            "submitted".to_string()
        };

        let now = Utc::now().to_rfc3339();
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: ext_sub_id.clone(),
            course_id: target.course_id_opt(),
            assignment_id: matched_assignment_id,
            external_course_link_id: Some(link.id.clone()),
            platform: "gradescope".to_string(),
            external_assignment_id: Some(gs_assign.assignment_id.clone()),
            external_submission_id: Some(submission_id.clone()),
            title: title.clone(),
            source_url: gs_assign.submission_url.clone(),
            status: Some(status),
            score: detail.score.or(gs_assign.score),
            max_score: detail.max_score.or(gs_assign.max_score),
            submitted_at: detail.submitted_at.clone(),
            rubric_json,
            autograder_json,
            regrades_json,
            feedback_md_path: Some(feedback_rel.clone()),
            synced_at: now,
        })?;

        // Index Gradescope Feedback.md in FTS5!
        let _ = upsert_search_document(
            db,
            &SearchDocument {
                entity_kind: SearchEntityKind::Submission,
                entity_id: format!("external_submission_feedback:{ext_sub_id}"),
                course_id: target.fts_course_id(),
                course_label: target.course_label().to_string(),
                title: format!("{title} — Gradescope Feedback"),
                body: feedback_md,
            },
        );

        // Download Graded Copy PDF
        if let Some(ref graded_url) = detail.graded_pdf_url {
            ctx.check_cancelled()?;
            ctx.emit_progress(
                account,
                Some(display_course.clone()),
                Some(title.clone()),
                items_done,
                items_total,
                result,
                format!("Downloading {title} graded PDF…"),
            );
            match download_and_store_gradescope_file(
                db,
                vault_root,
                client,
                target,
                &ext_sub_id,
                &title,
                settings,
                matched_assignment_name,
                "graded_pdf",
                "Graded Copy.pdf",
                graded_url,
                ctx,
            )
            .await
            {
                Ok(()) => result.files_downloaded += 1,
                Err(err @ LockerError::Cancelled { .. })
                | Err(err @ LockerError::AuthRequired { .. }) => return Err(err),
                Err(err) => ctx.push_warning(
                    result,
                    format!("Gradescope graded PDF download failed for `{title}`: {err}"),
                ),
            }
        }

        // Download Original Submitted PDF
        if let Some(ref original_url) = detail.original_pdf_url {
            if detail.graded_pdf_url.as_deref() != Some(original_url.as_str()) {
                ctx.check_cancelled()?;
                ctx.emit_progress(
                    account,
                    Some(display_course.clone()),
                    Some(title.clone()),
                    items_done,
                    items_total,
                    result,
                    format!("Downloading {title} original PDF…"),
                );
                match download_and_store_gradescope_file(
                    db,
                    vault_root,
                    client,
                    target,
                    &ext_sub_id,
                    &title,
                    settings,
                    matched_assignment_name,
                    "original_pdf",
                    "Original.pdf",
                    original_url,
                    ctx,
                )
                .await
                {
                    Ok(()) => result.files_downloaded += 1,
                    Err(err @ LockerError::Cancelled { .. })
                    | Err(err @ LockerError::AuthRequired { .. }) => return Err(err),
                    Err(err) => ctx.push_warning(
                        result,
                        format!("Gradescope original PDF download failed for `{title}`: {err}"),
                    ),
                }
            }
        }

        // Download Programming Code ZIP Archive
        if let Some(ref archive_url) = detail.code_archive_url {
            ctx.check_cancelled()?;
            ctx.emit_progress(
                account,
                Some(display_course.clone()),
                Some(title.clone()),
                items_done,
                items_total,
                result,
                format!("Downloading {title} code archive…"),
            );
            match download_and_store_gradescope_file(
                db,
                vault_root,
                client,
                target,
                &ext_sub_id,
                &title,
                settings,
                matched_assignment_name,
                "code_archive",
                "submission_code.zip",
                archive_url,
                ctx,
            )
            .await
            {
                Ok(()) => result.files_downloaded += 1,
                Err(err @ LockerError::Cancelled { .. })
                | Err(err @ LockerError::AuthRequired { .. }) => return Err(err),
                Err(err) => ctx.push_warning(
                    result,
                    format!("Gradescope code archive download failed for `{title}`: {err}"),
                ),
            }
        }

        // Store individual submitted code files (inline or via download_url)
        let mut used_code_filenames: HashSet<String> = HashSet::new();
        for cf in &detail.code_files {
            ctx.check_cancelled()?;
            let safe_name = gradescope_code_file_vault_name(&cf.path, &mut used_code_filenames);
            let bytes_opt = if let Some(ref inline_content) = cf.content {
                Some(inline_content.as_bytes().to_vec())
            } else if !cf.download_url.trim().is_empty() {
                match ctx
                    .cancellable(client.download_submission_file(&cf.download_url))
                    .await
                {
                    Ok((b, _)) => Some(b),
                    Err(err @ LockerError::Cancelled { .. })
                    | Err(err @ LockerError::AuthRequired { .. }) => return Err(err),
                    Err(err) => {
                        ctx.push_warning(
                            result,
                            format!(
                                "Gradescope code file `{}` download failed for `{title}`: {err}",
                                cf.path
                            ),
                        );
                        None
                    }
                }
            } else {
                None
            };

            if let Some(bytes) = bytes_opt {
                let rel_path =
                    target.file_path(settings, matched_assignment_name, &title, &safe_name);
                let dest_abs = resolve_vault_path(vault_root, &rel_path)?;
                let sha256 = atomic_write_bytes(&dest_abs, &bytes)?;
                let content_type = mime_guess::from_path(&dest_abs)
                    .first_or_octet_stream()
                    .essence_str()
                    .to_string();
                let file_id =
                    deterministic_external_submission_file_id(&ext_sub_id, "code_file", &cf.path);
                db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
                    id: file_id.clone(),
                    external_submission_id: ext_sub_id.clone(),
                    course_id: target.course_id_opt(),
                    file_role: "code_file".to_string(),
                    display_name: cf.path.clone(),
                    filename: safe_name.clone(),
                    content_type: content_type.clone(),
                    size_bytes: bytes.len() as i64,
                    source_url: Some(cf.download_url.clone()),
                    local_path: Some(rel_path),
                    sha256: Some(sha256),
                    download_status: "downloaded".to_string(),
                    error_message: None,
                })?;
                index_external_submission_file(
                    db,
                    target.fts_course_id(),
                    target.course_label(),
                    &file_id,
                    &format!("{title} — {}", cf.path),
                    &dest_abs,
                    &bytes,
                    &content_type,
                );
                result.files_downloaded += 1;
            }
        }

        result.submissions_synced += 1;
        items_done += 1;
        ctx.emit_progress(
            account,
            Some(display_course.clone()),
            Some(title.clone()),
            items_done,
            items_total,
            result,
            format!("Synced {title} ({items_done}/{items_total})"),
        );
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn download_and_store_gradescope_file(
    db: &Database,
    vault_root: &Path,
    client: &GradescopeClient,
    target: &GradescopeCourseTarget<'_>,
    ext_sub_id: &str,
    submission_title: &str,
    settings: &VaultSettings,
    matched_assignment_name: Option<&str>,
    file_role: &str,
    default_filename: &str,
    url: &str,
    ctx: &ExternalSyncRunCtx<'_>,
) -> LockerResult<()> {
    let downloaded = ctx
        .cancellable(client.download_submission_file_detailed(url))
        .await?;
    let chosen_name = downloaded
        .filename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("download"))
        .map(sanitize_segment)
        .filter(|s| {
            // Keep canonical friendly filenames ("Graded Copy.pdf" / "Original.pdf") for PDFs when
            // server filename is a generic numeric submission ID like "444001.pdf".
            if matches!(file_role, "graded_pdf" | "original_pdf") {
                false
            } else {
                !s.is_empty()
            }
        })
        .unwrap_or_else(|| sanitize_segment(default_filename));

    let rel_path = target.file_path(
        settings,
        matched_assignment_name,
        submission_title,
        &chosen_name,
    );
    let dest_abs = resolve_vault_path(vault_root, &rel_path)?;
    let sha256 = atomic_write_bytes(&dest_abs, &downloaded.bytes)?;
    let content_type = if downloaded.bytes.starts_with(b"%PDF-") {
        "application/pdf".to_string()
    } else {
        downloaded
            .content_type
            .as_deref()
            .and_then(|ct| ct.split(';').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                mime_guess::from_path(&dest_abs)
                    .first_or_octet_stream()
                    .essence_str()
                    .to_string()
            })
    };

    let file_id = deterministic_external_submission_file_id(ext_sub_id, file_role, &chosen_name);
    db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
        id: file_id.clone(),
        external_submission_id: ext_sub_id.to_string(),
        course_id: target.course_id_opt(),
        file_role: file_role.to_string(),
        display_name: default_filename.to_string(),
        filename: chosen_name.clone(),
        content_type: content_type.clone(),
        size_bytes: downloaded.bytes.len() as i64,
        source_url: Some(url.to_string()),
        local_path: Some(rel_path),
        sha256: Some(sha256),
        download_status: "downloaded".to_string(),
        error_message: None,
    })?;

    index_external_submission_file(
        db,
        target.fts_course_id(),
        target.course_label(),
        &file_id,
        &format!("{submission_title} — {default_filename}"),
        &dest_abs,
        &downloaded.bytes,
        &content_type,
    );

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn index_external_submission_file(
    db: &Database,
    course_id: i64,
    course_label: &str,
    file_id: &str,
    title: &str,
    dest_abs: &Path,
    bytes: &[u8],
    content_type: &str,
) {
    let mut extracted = extract_text_from_file(dest_abs).ok().flatten();
    if extracted.is_none() {
        extracted = extract_text_from_bytes(bytes, content_type).ok().flatten();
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

/// Maps a Gradescope submitted code file path (e.g. `src/utils.py`, `tests/utils.py`) to a
/// collision-free vault filename, preserving directory components and disambiguating any
/// residual or case-insensitive collisions with a deterministic SHA-256 hash suffix.
fn gradescope_code_file_vault_name(
    raw_path: &str,
    used_lower_names: &mut HashSet<String>,
) -> String {
    let normalized = raw_path.replace('\\', "/");
    let segments: Vec<String> = normalized
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .map(sanitize_segment)
        .filter(|s| !s.is_empty())
        .collect();

    let flattened = if segments.is_empty() {
        "code_file.txt".to_string()
    } else {
        segments.join("__")
    };
    let base_candidate = sanitize_segment(&flattened);
    let mut chosen = base_candidate.clone();

    if !used_lower_names.insert(chosen.to_ascii_lowercase()) {
        let short_hash: String = hex::encode(Sha256::digest(raw_path.as_bytes()))
            .chars()
            .take(8)
            .collect();
        chosen = disambiguate_filename(&base_candidate, &short_hash);
        let mut attempt = 2u32;
        while !used_lower_names.insert(chosen.to_ascii_lowercase()) {
            chosen = disambiguate_filename(&base_candidate, &format!("{short_hash}_{attempt}"));
            attempt = attempt.saturating_add(1);
        }
    }

    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradescope_code_file_vault_name_prevents_duplicate_basename_overwrites() {
        let mut used = HashSet::new();
        let a = gradescope_code_file_vault_name("src/utils.py", &mut used);
        let b = gradescope_code_file_vault_name("tests/utils.py", &mut used);
        let c = gradescope_code_file_vault_name("src__utils.py", &mut used);
        let d = gradescope_code_file_vault_name("SRC/Utils.py", &mut used);

        assert_eq!(a, "src__utils.py");
        assert_eq!(b, "tests__utils.py");
        assert_ne!(a.to_ascii_lowercase(), b.to_ascii_lowercase());
        assert_ne!(a.to_ascii_lowercase(), c.to_ascii_lowercase());
        assert_ne!(a.to_ascii_lowercase(), d.to_ascii_lowercase());
        assert_ne!(c.to_ascii_lowercase(), d.to_ascii_lowercase());
        assert!(a.ends_with(".py"));
        assert!(b.ends_with(".py"));
        assert!(c.ends_with(".py"));
        assert!(d.ends_with(".py"));
        assert_eq!(used.len(), 4);
    }
}
