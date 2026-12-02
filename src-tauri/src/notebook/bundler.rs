//! Concrete `SmartNotebookBundler` implementing `NotebookBundlerBackend`.
//!
//! Bridges `inventory.rs`, `converters.rs`, `pdf_merge.rs`, `planner.rs`, and `local_export.rs`
//! into a single thread-safe (`Send + Sync`) engine wired into `AppState`
//! and `NotebookExportManager`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use uuid::Uuid;

use crate::db::Database;
use crate::error::{LockerError, LockerResult};
use crate::models::{
    NotebookAppendPlan, NotebookAppendStartRequest, NotebookContentRecipe, NotebookExportPlan,
    NotebookExportPlanRequest, NotebookExportStartRequest, NotebookScopeSelection,
    PlannedSourceKind,
};
use crate::notebook::inventory::InventoryMode;
use crate::notebook::local_export::write_local_notebook_pack;
use crate::notebook::pdf_merge::merge_pdfs_to_file;
use crate::notebook::planner::{
    build_detailed_append_plan, build_detailed_export_plan, build_detailed_export_plan_with_mode,
    build_modified_item_append_spec, DetailedBatchPlan, MaterializationSpec, PlannedSourceSpec,
};
use crate::notebook::{
    LocalPackWriteResult, NotebookBundlerBackend, PreparedNotebookBatch, PreparedNotebookBundle,
    PreparedSourceContent, PreparedSourcePayload,
};
use crate::vault::layout::sanitize_segment;

/// Pure-Rust Smart Bundler & Local Notebook Pack backend implementing `NotebookBundlerBackend`.
#[derive(Debug, Clone)]
pub struct SmartNotebookBundler {
    db: Database,
    vault_root: PathBuf,
    /// Serializes cold interactive planning bursts so concurrent UI requests share warm
    /// file-metadata preflight caches instead of redundantly parsing the same PDFs in parallel.
    plan_gate: Arc<Mutex<()>>,
}

impl SmartNotebookBundler {
    /// Creates a new `SmartNotebookBundler` bound to a Locker `Database` and vault directory.
    pub fn new(db: Database, vault_root: impl Into<PathBuf>) -> Self {
        Self {
            db,
            vault_root: vault_root.into(),
            plan_gate: Arc::new(Mutex::new(())),
        }
    }

    /// Creates a `SmartNotebookBundler` using the vault root stored on `db`.
    pub fn from_db(db: Database) -> LockerResult<Self> {
        let vault_root = db
            .vault_root()
            .ok_or_else(|| {
                LockerError::invalid_input(
                    "Cannot initialize SmartNotebookBundler from in-memory DB without vault_root",
                )
            })?
            .to_path_buf();
        Ok(Self {
            db,
            vault_root,
            plan_gate: Arc::new(Mutex::new(())),
        })
    }

    /// Returns a reference to the underlying `Database`.
    pub fn db(&self) -> &Database {
        &self.db
    }

    /// Returns the vault root directory used to resolve course files and write default packs.
    pub fn vault_root(&self) -> &Path {
        &self.vault_root
    }

    fn create_staging_dir(&self) -> LockerResult<PathBuf> {
        let base = self.vault_root.join(".locker/tmp");
        let dir = if fs::create_dir_all(&base).is_ok() {
            base.join(format!("notebook-stage-{}", Uuid::new_v4()))
        } else {
            std::env::temp_dir().join(format!("locker-notebook-stage-{}", Uuid::new_v4()))
        };
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    fn materialize_batch(
        &self,
        batch: &DetailedBatchPlan,
        staging_dir: &mut Option<PathBuf>,
    ) -> LockerResult<PreparedNotebookBatch> {
        let mut prepared_sources: Vec<PreparedSourcePayload> =
            Vec::with_capacity(batch.sources.len());

        for (idx, spec) in batch.sources.iter().enumerate() {
            let mut payloads = self.materialize_source_spec(spec, idx, staging_dir)?;
            prepared_sources.append(&mut payloads);
        }

        let total_estimated_words: u64 = prepared_sources.iter().map(|s| s.estimated_words).sum();

        Ok(PreparedNotebookBatch {
            title: batch.title.clone(),
            scope: batch.scope.clone(),
            recipe: batch.recipe.clone(),
            plan_tier: batch.plan_tier,
            overflow_strategy: batch.overflow_strategy,
            sources: prepared_sources,
            skipped_items: batch.skipped_items.clone(),
            warnings: batch.warnings.clone(),
            total_estimated_words,
        })
    }

    fn materialize_source_spec(
        &self,
        spec: &PlannedSourceSpec,
        index: usize,
        staging_dir: &mut Option<PathBuf>,
    ) -> LockerResult<Vec<PreparedSourcePayload>> {
        match &spec.materialization {
            MaterializationSpec::StandaloneFile { path } => Ok(vec![PreparedSourcePayload {
                plan_item_id: spec.item.id.clone(),
                display_name: spec.item.display_name.clone(),
                kind: spec.item.kind,
                mime_type: spec.item.mime_type.clone(),
                estimated_words: spec.item.estimated_words,
                estimated_bytes: spec.item.estimated_bytes,
                content: PreparedSourceContent::BinaryFile {
                    path: path.clone(),
                    is_temp_artifact: false,
                },
                constituents: spec.constituents.clone(),
            }]),
            MaterializationSpec::InlineMarkdown { content } => Ok(vec![PreparedSourcePayload {
                plan_item_id: spec.item.id.clone(),
                display_name: spec.item.display_name.clone(),
                kind: spec.item.kind,
                mime_type: "text/markdown".to_string(),
                estimated_words: spec.item.estimated_words,
                estimated_bytes: content.len() as u64,
                content: PreparedSourceContent::InlineText {
                    content: content.clone(),
                },
                constituents: spec.constituents.clone(),
            }]),
            MaterializationSpec::WebUrl { url } => Ok(vec![PreparedSourcePayload {
                plan_item_id: spec.item.id.clone(),
                display_name: spec.item.display_name.clone(),
                kind: spec.item.kind,
                mime_type: spec.item.mime_type.clone(),
                estimated_words: spec.item.estimated_words,
                estimated_bytes: url.len() as u64,
                content: PreparedSourceContent::WebUrl { url: url.clone() },
                constituents: spec.constituents.clone(),
            }]),
            MaterializationSpec::MergedPdf { inputs } => {
                let stage = match staging_dir {
                    Some(existing) => existing.clone(),
                    None => {
                        let created = self.create_staging_dir()?;
                        *staging_dir = Some(created.clone());
                        created
                    }
                };

                let safe_name = sanitize_segment(&spec.item.display_name);
                let staged_filename = format!("{:03}-{safe_name}", index + 1);
                let dest_path = stage.join(staged_filename);

                let merge_res = merge_pdfs_to_file(inputs, &dest_path)?;
                let mut out: Vec<PreparedSourcePayload> = Vec::new();

                if !merge_res.merged_bytes.is_empty() {
                    let included_set: HashSet<&str> = merge_res
                        .included_item_keys
                        .iter()
                        .map(String::as_str)
                        .collect();
                    let merged_constituents = spec
                        .constituents
                        .iter()
                        .filter(|c| {
                            let key = format!("{}:{}", c.item_kind, c.item_id);
                            included_set.contains(key.as_str())
                        })
                        .cloned()
                        .collect();

                    out.push(PreparedSourcePayload {
                        plan_item_id: spec.item.id.clone(),
                        display_name: spec.item.display_name.clone(),
                        kind: PlannedSourceKind::MergedPdf,
                        mime_type: "application/pdf".to_string(),
                        estimated_words: spec.item.estimated_words,
                        estimated_bytes: merge_res.merged_bytes.len() as u64,
                        content: PreparedSourceContent::BinaryFile {
                            path: dest_path,
                            is_temp_artifact: true,
                        },
                        constituents: merged_constituents,
                    });
                }

                // Gracefully emit any PDF that failed `lopdf` merging as a standalone file
                // instead of failing the entire notebook export.
                if !merge_res.fallback_standalone_keys.is_empty() {
                    let fallback_set: HashSet<&str> = merge_res
                        .fallback_standalone_keys
                        .iter()
                        .map(String::as_str)
                        .collect();
                    for input in inputs {
                        if !fallback_set.contains(input.item_key.as_str()) {
                            continue;
                        }
                        let matching_constituents: Vec<_> = spec
                            .constituents
                            .iter()
                            .filter(|c| format!("{}:{}", c.item_kind, c.item_id) == input.item_key)
                            .cloned()
                            .collect();
                        out.push(PreparedSourcePayload {
                            plan_item_id: format!("{}-fallback-{}", spec.item.id, input.item_key),
                            display_name: input.title.clone(),
                            kind: PlannedSourceKind::StandaloneFile,
                            mime_type: "application/pdf".to_string(),
                            estimated_words: input.estimated_words,
                            estimated_bytes: input.estimated_bytes,
                            content: PreparedSourceContent::BinaryFile {
                                path: input.path.clone(),
                                is_temp_artifact: false,
                            },
                            constituents: matching_constituents,
                        });
                    }
                }

                Ok(out)
            }
        }
    }
}

impl NotebookBundlerBackend for SmartNotebookBundler {
    fn plan_export(&self, request: &NotebookExportPlanRequest) -> LockerResult<NotebookExportPlan> {
        let _gate = self.plan_gate.lock().unwrap_or_else(|e| e.into_inner());
        let detailed = build_detailed_export_plan_with_mode(
            &self.db,
            &self.vault_root,
            request,
            InventoryMode::PlanPreview,
        )?;
        Ok(detailed.plan)
    }

    fn materialize_export(
        &self,
        request: &NotebookExportStartRequest,
    ) -> LockerResult<PreparedNotebookBundle> {
        let plan_req = NotebookExportPlanRequest {
            course_id: request.course_id,
            title: Some(request.title.clone()),
            scope: request.scope.clone(),
            recipe: request.recipe.clone(),
            plan_tier: request.plan_tier,
            overflow_strategy: request.overflow_strategy,
        };
        let detailed = build_detailed_export_plan(&self.db, &self.vault_root, &plan_req)?;

        let mut staging_dir: Option<PathBuf> = None;
        let mut prepared_batches: Vec<PreparedNotebookBatch> =
            Vec::with_capacity(detailed.batches.len());

        for batch in &detailed.batches {
            let prepared = self.materialize_batch(batch, &mut staging_dir)?;
            prepared_batches.push(prepared);
        }

        Ok(PreparedNotebookBundle {
            course_id: request.course_id,
            batches: prepared_batches,
            staging_dir,
        })
    }

    fn plan_append(
        &self,
        notebook_record_id: &str,
        scope_override: Option<&NotebookScopeSelection>,
        recipe_override: Option<&NotebookContentRecipe>,
    ) -> LockerResult<NotebookAppendPlan> {
        let detailed = build_detailed_append_plan(
            &self.db,
            &self.vault_root,
            notebook_record_id,
            scope_override,
            recipe_override,
        )?;
        Ok(detailed.plan)
    }

    fn materialize_append(
        &self,
        request: &NotebookAppendStartRequest,
    ) -> LockerResult<PreparedNotebookBatch> {
        let detailed = build_detailed_append_plan(
            &self.db,
            &self.vault_root,
            &request.notebook_record_id,
            request.scope_override.as_ref(),
            request.recipe_override.as_ref(),
        )?;

        let mut specs = detailed.new_source_specs;

        if let Some(ref approved_keys) = request.include_modified_item_keys {
            for key in approved_keys {
                if let Some((candidate, mod_info)) = detailed.modified_candidates.get(key) {
                    specs.push(build_modified_item_append_spec(candidate, mod_info));
                }
            }
        }

        let batch_plan = DetailedBatchPlan {
            title: detailed.plan.notebook_title.clone(),
            scope: detailed.plan.effective_scope.clone(),
            recipe: detailed.plan.effective_recipe.clone(),
            plan_tier: detailed.plan_tier,
            overflow_strategy: detailed.stored_recipe.overflow_strategy,
            sources: specs,
            skipped_items: Vec::new(),
            warnings: detailed.plan.warnings.clone(),
        };

        let mut staging_dir = None;
        self.materialize_batch(&batch_plan, &mut staging_dir)
    }

    fn write_local_pack(
        &self,
        course_id: i64,
        batch: &PreparedNotebookBatch,
        target_dir: Option<&Path>,
        existing_notebook_record_id: Option<&str>,
    ) -> LockerResult<LocalPackWriteResult> {
        write_local_notebook_pack(
            &self.db,
            &self.vault_root,
            course_id,
            batch,
            target_dir,
            existing_notebook_record_id,
        )
    }

    fn compute_pending_delta(&self, notebook_record_id: &str) -> LockerResult<(usize, usize)> {
        let detailed =
            build_detailed_append_plan(&self.db, &self.vault_root, notebook_record_id, None, None)?;
        Ok((
            detailed.plan.new_sources.len(),
            detailed.plan.modified_items.len(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        UpsertAssignment, UpsertCourse, UpsertFile, UpsertInstitution, UpsertModule,
        UpsertModuleItem, UpsertSubmission,
    };
    use crate::models::{
        AuthMethod, CourseSyncStatus, EnrollmentState, GeminiPlanTier, NotebookClassQaMode,
        NotebookContentRecipe, NotebookDeliveryMode, NotebookOverflowStrategy,
        NotebookScopeSelection,
    };
    use crate::notebook::converters::STUDENT_WORK_FRAMING_BANNER;
    use crate::search::extractor::create_simple_pdf_bytes;
    use crate::vault::fs_ops::{atomic_write_bytes, atomic_write_str};
    use tempfile::TempDir;

    #[test]
    fn end_to_end_smart_bundler_my_work_framing_merged_pdf_and_local_pack_delta() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();

        db.upsert_institution(&UpsertInstitution {
            id: "inst_b".into(),
            base_url: "https://canvas.b.edu".into(),
            display_name: "B Univ".into(),
            auth_method: AuthMethod::Pat,
            canvas_user_id: Some(1),
            user_name: Some("Tester".into()),
            user_email: Some("tester@b.edu".into()),
            user_avatar_url: None,
            last_verified_at: None,
        })
        .unwrap();

        let syl_rel = "CS 301/Syllabus.md";
        atomic_write_str(
            &tmp.path().join(syl_rel),
            "# CS 301\nDistributed systems.\n",
        )
        .unwrap();

        db.upsert_course(&UpsertCourse {
            id: 301,
            institution_id: "inst_b".into(),
            course_code: "CS 301".into(),
            name: "Distributed Systems".into(),
            term_id: Some(1),
            term_name: "2026 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec!["Prof. Lamport".into()],
            syllabus_html: None,
            syllabus_md_path: Some(syl_rel.into()),
            accent_hue: Some(200),
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: None,
            raw_json: None,
        })
        .unwrap();

        db.upsert_assignment(&UpsertAssignment {
            id: 1,
            course_id: 301,
            name: "Lab 1: Raft".into(),
            html_url: None,
            due_at: None,
            points_possible: Some(100.0),
            submission_types: vec![],
            rubric_json: None,
            updated_at: None,
            local_md_path: None,
            snapshot_path: None,
            description_md: Some("Implement Raft leader election.".into()),
        })
        .unwrap();

        db.upsert_submission(&UpsertSubmission {
            id: 10,
            assignment_id: 1,
            course_id: 301,
            attempt: Some(1),
            workflow_state: Some("graded".into()),
            submission_type: Some("online_text_entry".into()),
            submitted_at: Some("2026-11-10T10:00:00Z".into()),
            graded_at: Some("2026-11-12T10:00:00Z".into()),
            score: Some(78.0),
            grade: Some("C+".into()),
            late: false,
            missing: false,
            body_html: None,
            body_md: Some("My Raft election timeout was too short causing split votes.".into()),
            submitted_url: None,
            rubric_assessment_json: None,
            feedback_md_path: None,
        })
        .unwrap();

        // Seed 14 modules * 4 PDFs = 56 PDFs to exercise Tier-2 `lopdf` merge materialization!
        let mut fid = 100i64;
        let mut mid_item = 1000i64;
        let mut mods = Vec::new();
        let mut mod_items = Vec::new();
        for m in 1..=14 {
            mods.push(UpsertModule {
                id: m,
                course_id: 301,
                name: format!("Topic {m}"),
                position: m,
                published: true,
            });
            for p in 1..=4 {
                fid += 1;
                mid_item += 1;
                let rel = format!("CS 301/m{m}_p{p}.pdf");
                let bytes = create_simple_pdf_bytes(&format!(
                    "CS 301 Module {m} Lecture {p}: Consensus, replication, and fault tolerance."
                ));
                let sha = atomic_write_bytes(&tmp.path().join(&rel), &bytes).unwrap();
                db.upsert_file(&UpsertFile {
                    id: fid,
                    course_id: 301,
                    folder_path: None,
                    display_name: format!("M{m:02} L{p}.pdf"),
                    filename: format!("m{m}_p{p}.pdf"),
                    content_type: "application/pdf".into(),
                    size_bytes: bytes.len() as i64,
                    source_url: None,
                    canvas_updated_at: None,
                    discovered_via: "module".into(),
                    local_path: Some(rel),
                    sha256: Some(sha),
                    download_status: "downloaded".into(),
                    error_message: None,
                })
                .unwrap();
                mod_items.push(UpsertModuleItem {
                    id: mid_item,
                    module_id: m,
                    course_id: 301,
                    title: format!("M{m:02} L{p}.pdf"),
                    item_type: "File".into(),
                    position: p,
                    indent: 0,
                    content_id: Some(fid),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                });
            }
        }
        db.replace_course_modules(301, &mods, &mod_items).unwrap();

        let bundler = SmartNotebookBundler::from_db(db.clone()).unwrap();
        let recipe = NotebookContentRecipe {
            include_course_materials: true,
            include_assignments: true,
            class_qa_mode: NotebookClassQaMode::HighSignal,
            include_my_work: true,
            include_code: false,
        };

        let bundle = bundler
            .materialize_export(&NotebookExportStartRequest {
                course_id: 301,
                title: "CS 301 Distributed".into(),
                delivery_mode: NotebookDeliveryMode::LocalPack,
                scope: NotebookScopeSelection::default(),
                recipe,
                plan_tier: Some(GeminiPlanTier::Free),
                overflow_strategy: Some(NotebookOverflowStrategy::MergePdfsByModule),
                local_target_dir: None,
            })
            .expect("materialize export");

        assert_eq!(bundle.batches.len(), 1);
        let batch = &bundle.batches[0];
        assert!(batch.sources.len() <= 50);

        // Verify explicit STUDENT SUBMITTED WORK framing banner & score on My Work digest
        let my_work = batch
            .sources
            .iter()
            .find(|s| s.display_name == "My Work & Graded Feedback.md")
            .expect("my work digest");
        match &my_work.content {
            PreparedSourceContent::InlineText { content } => {
                assert!(content.starts_with(STUDENT_WORK_FRAMING_BANNER));
                assert!(content.contains("Score: 78/100"));
            }
            other => panic!("expected inline markdown, got {other:?}"),
        }

        // Verify merged PDFs reload cleanly with 4 pages per module
        let merged_pdf = batch
            .sources
            .iter()
            .find(|s| s.kind == PlannedSourceKind::MergedPdf)
            .expect("merged pdf");
        match &merged_pdf.content {
            PreparedSourceContent::BinaryFile {
                path,
                is_temp_artifact,
            } => {
                assert!(*is_temp_artifact);
                let doc = lopdf::Document::load(path).expect("reload merged pdf");
                assert_eq!(doc.get_pages().len(), 4);
            }
            other => panic!("expected binary merged pdf, got {other:?}"),
        }

        // Write Local Pack and verify pending delta drops to (0, 0)
        let pack_res = bundler
            .write_local_pack(301, batch, None, None)
            .expect("write local pack");
        assert!(pack_res.files_written <= 50);
        assert!(pack_res.output_dir.join("README-UPLOAD.txt").is_file());

        let (pending_new, pending_mod) = bundler
            .compute_pending_delta(&pack_res.notebook_record_id)
            .expect("compute pending delta");
        assert_eq!((pending_new, pending_mod), (0, 0));

        // Clean up staging temp dir
        bundle.cleanup_staging();
        if let Some(ref stage) = bundle.staging_dir {
            assert!(!stage.exists());
        }
    }

    #[test]
    fn smart_bundler_handles_seeded_demo_vault_and_modified_append() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();
        crate::demo::seed_demo_vault(tmp.path(), &db).expect("seed demo vault");

        let bundler = SmartNotebookBundler::from_db(db.clone()).unwrap();
        let plan = bundler
            .plan_export(&NotebookExportPlanRequest {
                course_id: 101,
                title: None,
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: Some(GeminiPlanTier::Free),
                overflow_strategy: None,
            })
            .expect("plan demo CS 101");

        assert!(plan.planned_source_count > 0);
        assert!(plan.planned_source_count <= 50);
        assert_eq!(plan.escalation_tier, 0);

        let bundle = bundler
            .materialize_export(&NotebookExportStartRequest {
                course_id: 101,
                title: plan.suggested_title.clone(),
                delivery_mode: NotebookDeliveryMode::LocalPack,
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: Some(GeminiPlanTier::Free),
                overflow_strategy: None,
                local_target_dir: None,
            })
            .expect("materialize demo CS 101");

        let pack = bundler
            .write_local_pack(101, &bundle.batches[0], None, None)
            .expect("write demo pack");
        assert!(pack.files_written > 0);
        assert_eq!(
            bundler
                .compute_pending_delta(&pack.notebook_record_id)
                .unwrap(),
            (0, 0)
        );

        // Modify syllabus in SQLite + disk and verify materialize_append includes approved modified item
        let syl_path: Option<String> = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT syllabus_md_path FROM courses WHERE id = 101",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        let rel = syl_path.expect("demo syllabus path");
        atomic_write_str(
            &tmp.path().join(rel),
            "# CS 101 Updated Syllabus\nOffice hours moved to Tuesdays.\n",
        )
        .unwrap();

        let append_plan = bundler
            .plan_append(&pack.notebook_record_id, None, None)
            .unwrap();
        assert_eq!(append_plan.new_sources.len(), 0);
        assert_eq!(append_plan.modified_items.len(), 1);
        assert_eq!(append_plan.modified_items[0].item_key, "syllabus:101");

        let append_batch = bundler
            .materialize_append(&NotebookAppendStartRequest {
                notebook_record_id: pack.notebook_record_id.clone(),
                include_modified_item_keys: Some(vec!["syllabus:101".into()]),
                scope_override: None,
                recipe_override: None,
                delivery_mode_override: Some(NotebookDeliveryMode::LocalPack),
                local_target_dir: None,
            })
            .expect("materialize modified append");
        assert_eq!(append_batch.sources.len(), 1);
        assert!(append_batch.sources[0].display_name.contains("Updated"));

        bundle.cleanup_staging();
    }
}
