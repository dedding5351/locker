//! Deterministic 3-tier smart bundling planner, Split-into-2 balancer,
//! and incremental Append delta planner for Gemini Notebook exports.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::Utc;

use crate::db::{Database, GeminiNotebookItemRecord};
use crate::error::{LockerError, LockerResult};
use crate::models::{
    GeminiPlanTier, ModifiedExportedItem, NotebookAppendPlan, NotebookBucket, NotebookClassQaMode,
    NotebookContentRecipe, NotebookExportPlan, NotebookExportPlanRequest, NotebookOverflowStrategy,
    NotebookPlanWarning, NotebookPlanWarningCode, NotebookScopeKind, NotebookScopeSelection,
    PlannedSourceItem, PlannedSourceKind, SkippedCourseItem, SkippedCourseItemReason,
    SplitNotebookPreview,
};
use crate::notebook::converters::{
    estimate_word_count, DIGEST_SPLIT_BYTES, DIGEST_SPLIT_WORDS, STUDENT_WORK_FRAMING_BANNER,
};
use crate::notebook::inventory::{
    collect_course_inventory, collect_course_inventory_with_mode, CandidatePayload,
    CourseCandidateItem, CourseInventory, CourseMeta, InventoryMode, ModuleInfo,
};
use crate::notebook::pdf_merge::{
    partition_pdf_merge_chunks, PdfMergeInput, MERGED_PDF_MAX_BYTES, MERGED_PDF_MAX_WORDS,
};
use crate::notebook::{PreparedSourceConstituent, StoredNotebookRecipe};
use crate::vault::fs_ops::sha256_bytes;

/// Threshold below which `.xlsx`/`.csv` files are merged into `Course Data & Tables.md` in Tier 1.
const TIER1_SMALL_TABLE_MAX_BYTES: u64 = 200 * 1024;

/// Default group size for unassigned standalone PDFs during Tier-2 PDF merging.
const UNASSIGNED_PDF_GROUP_SIZE: usize = 5;

/// Concrete materialization recipe attached to every planned source so `plan_export`
/// and `materialize_export` share 100% identical bundling logic.
#[derive(Debug, Clone)]
pub enum MaterializationSpec {
    /// Existing local file on disk uploaded directly.
    StandaloneFile { path: PathBuf },
    /// Pre-rendered UTF-8 Markdown content (digest or converted file).
    InlineMarkdown { content: String },
    /// Public YouTube or web URL.
    WebUrl { url: String },
    /// Ordered list of local PDFs to merge via `lopdf`.
    MergedPdf { inputs: Vec<PdfMergeInput> },
}

/// Internal planned source pairing the public DTO with its materialization recipe and constituents.
#[derive(Debug, Clone)]
pub struct PlannedSourceSpec {
    pub item: PlannedSourceItem,
    pub materialization: MaterializationSpec,
    pub constituents: Vec<PreparedSourceConstituent>,
}

/// Complete internal batch plan (one notebook).
#[derive(Debug, Clone)]
pub struct DetailedBatchPlan {
    pub title: String,
    pub scope: NotebookScopeSelection,
    pub recipe: NotebookContentRecipe,
    pub plan_tier: GeminiPlanTier,
    pub overflow_strategy: NotebookOverflowStrategy,
    pub sources: Vec<PlannedSourceSpec>,
    pub skipped_items: Vec<SkippedCourseItem>,
    pub warnings: Vec<NotebookPlanWarning>,
}

/// Complete internal export plan (DTO + concrete materialization batches).
#[derive(Debug, Clone)]
pub struct DetailedExportPlan {
    pub plan: NotebookExportPlan,
    pub batches: Vec<DetailedBatchPlan>,
}

/// Complete internal append plan (DTO + materializable specs for new + optional modified items).
#[derive(Debug, Clone)]
pub struct DetailedAppendPlan {
    pub plan: NotebookAppendPlan,
    pub course_id: i64,
    pub stored_recipe: StoredNotebookRecipe,
    pub plan_tier: GeminiPlanTier,
    pub new_source_specs: Vec<PlannedSourceSpec>,
    pub modified_candidates: HashMap<String, (CourseCandidateItem, ModifiedExportedItem)>,
}

/// Builds a deterministic preview + materialization plan for a course export request
/// using full materialization mode (exact content hashes & full file conversions).
pub fn build_detailed_export_plan(
    db: &Database,
    vault_root: &Path,
    request: &NotebookExportPlanRequest,
) -> LockerResult<DetailedExportPlan> {
    build_detailed_export_plan_with_mode(db, vault_root, request, InventoryMode::FullMaterialize)
}

/// Builds a deterministic preview + materialization plan using the requested `InventoryMode`.
pub fn build_detailed_export_plan_with_mode(
    db: &Database,
    vault_root: &Path,
    request: &NotebookExportPlanRequest,
    mode: InventoryMode,
) -> LockerResult<DetailedExportPlan> {
    let plan_tier = match request.plan_tier {
        Some(t) => t,
        None => db.get_gemini_plan_tier().unwrap_or_default(),
    };
    let source_cap = plan_tier.source_cap();
    let requested_strategy = request.overflow_strategy.unwrap_or_default();

    let inventory = collect_course_inventory_with_mode(
        db,
        vault_root,
        request.course_id,
        &request.scope,
        &request.recipe,
        mode,
    )?;

    let suggested_title = resolve_suggested_title(
        request.title.as_deref(),
        &inventory.course,
        &inventory.modules,
        &request.scope,
    );

    // Tier 0: Optimal citation mode (standalone PDFs/PPTX/DOCX + module-scoped digests).
    let tier0_sources =
        build_tier0_sources(&inventory.course, &inventory.modules, &inventory.items);
    let raw_standalone_count = count_raw_standalone_items(&inventory.items, &tier0_sources);

    let (
        escalation_tier,
        overflow_choice_required,
        active_strategy,
        chosen_sources,
        split_preview,
        batches,
    ) = if tier0_sources.len() <= source_cap {
        let warnings = collect_plan_warnings(
            &inventory.items,
            &inventory.skipped_items,
            &tier0_sources,
            false,
            source_cap,
        );
        let batch = DetailedBatchPlan {
            title: suggested_title.clone(),
            scope: request.scope.clone(),
            recipe: request.recipe.clone(),
            plan_tier,
            overflow_strategy: NotebookOverflowStrategy::Auto,
            sources: tier0_sources.clone(),
            skipped_items: inventory.skipped_items.clone(),
            warnings,
        };
        (
            0u8,
            false,
            NotebookOverflowStrategy::Auto,
            tier0_sources,
            None,
            vec![batch],
        )
    } else {
        // Tier 1: Compacted text mode (collapse module pages + syllabus; merge small tables).
        let tier1_sources =
            build_tier1_sources(&inventory.course, &inventory.modules, &inventory.items);
        if tier1_sources.len() <= source_cap {
            let warnings = collect_plan_warnings(
                &inventory.items,
                &inventory.skipped_items,
                &tier1_sources,
                false,
                source_cap,
            );
            let batch = DetailedBatchPlan {
                title: suggested_title.clone(),
                scope: request.scope.clone(),
                recipe: request.recipe.clone(),
                plan_tier,
                overflow_strategy: NotebookOverflowStrategy::Auto,
                sources: tier1_sources.clone(),
                skipped_items: inventory.skipped_items.clone(),
                warnings,
            };
            (
                1u8,
                false,
                NotebookOverflowStrategy::Auto,
                tier1_sources,
                None,
                vec![batch],
            )
        } else {
            // Tier 2: Heavy PDF overflow escalation — always compute Split preview AND apply chosen strategy.
            let active = match requested_strategy {
                NotebookOverflowStrategy::Auto => NotebookOverflowStrategy::MergePdfsByModule,
                other => other,
            };

            let (split_preview, split_batches) = build_split_two_notebooks(
                &suggested_title,
                &inventory,
                &request.scope,
                &request.recipe,
                plan_tier,
                source_cap,
            );

            match active {
                NotebookOverflowStrategy::SplitTwoNotebooks => {
                    let combined_sources: Vec<PlannedSourceSpec> = split_batches
                        .iter()
                        .flat_map(|b| b.sources.clone())
                        .collect();
                    (
                        2u8,
                        true,
                        NotebookOverflowStrategy::SplitTwoNotebooks,
                        combined_sources,
                        Some(split_preview),
                        split_batches,
                    )
                }
                NotebookOverflowStrategy::MergePdfsByModule | NotebookOverflowStrategy::Auto => {
                    let merged_sources = build_tier2_merged_pdf_sources(
                        &inventory.course,
                        &inventory.modules,
                        &inventory.items,
                        source_cap,
                    );
                    let warnings = collect_plan_warnings(
                        &inventory.items,
                        &inventory.skipped_items,
                        &merged_sources,
                        true,
                        source_cap,
                    );
                    let batch = DetailedBatchPlan {
                        title: suggested_title.clone(),
                        scope: request.scope.clone(),
                        recipe: request.recipe.clone(),
                        plan_tier,
                        overflow_strategy: NotebookOverflowStrategy::MergePdfsByModule,
                        sources: merged_sources.clone(),
                        skipped_items: inventory.skipped_items.clone(),
                        warnings,
                    };
                    (
                        2u8,
                        true,
                        NotebookOverflowStrategy::MergePdfsByModule,
                        merged_sources,
                        Some(split_preview),
                        vec![batch],
                    )
                }
            }
        }
    };

    let warnings = collect_plan_warnings(
        &inventory.items,
        &inventory.skipped_items,
        &chosen_sources,
        overflow_choice_required,
        source_cap,
    );

    let planned_source_count = chosen_sources.len();
    let total_estimated_words: u64 = chosen_sources.iter().map(|s| s.item.estimated_words).sum();
    let total_estimated_bytes: u64 = chosen_sources.iter().map(|s| s.item.estimated_bytes).sum();
    let estimated_upload_seconds = if planned_source_count == 0 {
        0
    } else {
        (planned_source_count as f64 * 3.1).ceil() as u64
    };

    let plan = NotebookExportPlan {
        course_id: request.course_id,
        suggested_title,
        plan_tier,
        source_cap,
        escalation_tier,
        overflow_choice_required,
        active_overflow_strategy: active_strategy,
        raw_standalone_count,
        planned_source_count,
        total_estimated_words,
        total_estimated_bytes,
        estimated_upload_seconds,
        bucket_counts: inventory.bucket_counts,
        sources: chosen_sources.into_iter().map(|s| s.item).collect(),
        skipped_items: inventory.skipped_items,
        warnings,
        split_preview,
    };

    Ok(DetailedExportPlan { plan, batches })
}

/// Builds an incremental Append plan comparing current course inventory against
/// previously exported `(item_kind, item_id, content_hash)` rows in `gemini_notebook_items`.
///
/// When `scope_override` and/or `recipe_override` are supplied ("Add sources…"), computes an
/// additive effective scope/recipe so previously covered modules/items/buckets are preserved
/// while newly covered items (not yet in `gemini_notebook_items`) are queued for upload with
/// zero duplication.
pub fn build_detailed_append_plan(
    db: &Database,
    vault_root: &Path,
    notebook_record_id: &str,
    scope_override: Option<&NotebookScopeSelection>,
    recipe_override: Option<&NotebookContentRecipe>,
) -> LockerResult<DetailedAppendPlan> {
    let record = db.get_gemini_notebook(notebook_record_id)?.ok_or_else(|| {
        LockerError::invalid_input(format!("Notebook record `{notebook_record_id}` not found"))
    })?;

    let stored_recipe: StoredNotebookRecipe = serde_json::from_str(&record.scope_json)
        .unwrap_or_else(|_| StoredNotebookRecipe {
            scope: NotebookScopeSelection {
                kind: record.scope_kind,
                module_ids: None,
                included_item_keys: None,
                excluded_item_keys: None,
            },
            recipe: NotebookContentRecipe::default(),
            overflow_strategy: NotebookOverflowStrategy::Auto,
        });

    let existing_rows = db.list_gemini_notebook_items(notebook_record_id)?;
    let mut existing_by_key: HashMap<(String, String), GeminiNotebookItemRecord> =
        HashMap::with_capacity(existing_rows.len());
    let mut existing_groups: HashSet<String> = HashSet::new();
    let mut exported_item_keys: Vec<String> = Vec::with_capacity(existing_rows.len());

    for row in existing_rows {
        if let Some(ref grp) = row.bundle_group_key {
            existing_groups.insert(grp.clone());
        }
        exported_item_keys.push(format!("{}:{}", row.item_kind, row.item_id));
        existing_by_key.insert((row.item_kind.clone(), row.item_id.clone()), row);
    }
    exported_item_keys.sort();
    exported_item_keys.dedup();

    let current_scope = normalize_scope_selection(&stored_recipe.scope);
    let current_recipe = stored_recipe.recipe.clone();
    let effective_scope =
        compute_effective_append_scope(&current_scope, scope_override, &exported_item_keys);
    let effective_recipe = compute_effective_append_recipe(&current_recipe, recipe_override);
    let scope_changed = effective_scope != current_scope || effective_recipe != current_recipe;

    let inventory = collect_course_inventory(
        db,
        vault_root,
        record.course_id,
        &effective_scope,
        &effective_recipe,
    )?;

    let date_iso = Utc::now().format("%Y-%m-%d").to_string();
    let date_human = Utc::now().format("%b %-d").to_string();

    let mut new_items: Vec<CourseCandidateItem> = Vec::new();
    let mut modified_items: Vec<ModifiedExportedItem> = Vec::new();
    let mut modified_candidates: HashMap<String, (CourseCandidateItem, ModifiedExportedItem)> =
        HashMap::new();

    for candidate in inventory.items {
        let lookup_key = (candidate.item_kind.clone(), candidate.item_id.clone());
        match existing_by_key.get(&lookup_key) {
            Some(existing) if existing.content_hash == candidate.content_hash => {
                // Unchanged: skip completely for zero duplication.
            }
            Some(existing) => {
                let suggested_append_name = suggest_modified_append_name(
                    &candidate,
                    &existing.exported_filename,
                    &date_human,
                );
                let mod_dto = ModifiedExportedItem {
                    item_key: candidate.item_key.clone(),
                    title: candidate.title.clone(),
                    previous_exported_filename: existing.exported_filename.clone(),
                    suggested_append_name,
                };
                modified_candidates
                    .insert(candidate.item_key.clone(), (candidate, mod_dto.clone()));
                modified_items.push(mod_dto);
            }
            None => {
                new_items.push(candidate);
            }
        }
    }

    let new_source_specs = build_incremental_new_sources(
        &inventory.course,
        &inventory.modules,
        &new_items,
        &existing_groups,
        &date_iso,
    );

    let source_cap = record.plan_tier.source_cap();
    let current_source_count = record.source_count.max(0);
    let would_exceed_cap = (current_source_count as usize) + new_source_specs.len() > source_cap;

    let mut warnings = collect_plan_warnings(
        &new_items,
        &inventory.skipped_items,
        &new_source_specs,
        false,
        source_cap,
    );
    // Remove EmptySelection warning when there are modified items available or nothing new is expected
    if new_source_specs.is_empty() {
        warnings.retain(|w| w.code != NotebookPlanWarningCode::EmptySelection);
    }
    if would_exceed_cap {
        warnings.push(NotebookPlanWarning {
            code: NotebookPlanWarningCode::OverflowEscalationNeeded,
            message: format!(
                "Appending {} new sources would exceed the {}-source cap for this notebook (currently {current_source_count}).",
                new_source_specs.len(),
                source_cap
            ),
            item_keys: Vec::new(),
        });
    }

    let plan = NotebookAppendPlan {
        notebook_record_id: record.id.clone(),
        notebook_title: record.title.clone(),
        current_source_count,
        source_cap,
        current_scope,
        current_recipe,
        effective_scope,
        effective_recipe,
        exported_item_keys,
        scope_changed,
        new_sources: new_source_specs.iter().map(|s| s.item.clone()).collect(),
        modified_items,
        would_exceed_cap,
        warnings,
    };

    Ok(DetailedAppendPlan {
        plan,
        course_id: record.course_id,
        stored_recipe,
        plan_tier: record.plan_tier,
        new_source_specs,
        modified_candidates,
    })
}

fn normalize_opt_i64s(ids: Option<&[i64]>) -> Option<Vec<i64>> {
    let mut out: Vec<i64> = ids?.to_vec();
    out.sort_unstable();
    out.dedup();
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn normalize_opt_strings(keys: Option<&[String]>) -> Option<Vec<String>> {
    let mut out: Vec<String> = keys?
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn normalize_scope_selection(scope: &NotebookScopeSelection) -> NotebookScopeSelection {
    match scope.kind {
        NotebookScopeKind::FullCourse => NotebookScopeSelection {
            kind: NotebookScopeKind::FullCourse,
            module_ids: None,
            included_item_keys: None,
            excluded_item_keys: normalize_opt_strings(scope.excluded_item_keys.as_deref()),
        },
        NotebookScopeKind::Modules => NotebookScopeSelection {
            kind: NotebookScopeKind::Modules,
            module_ids: normalize_opt_i64s(scope.module_ids.as_deref()),
            included_item_keys: None,
            excluded_item_keys: normalize_opt_strings(scope.excluded_item_keys.as_deref()),
        },
        NotebookScopeKind::Custom => NotebookScopeSelection {
            kind: NotebookScopeKind::Custom,
            module_ids: None,
            included_item_keys: normalize_opt_strings(scope.included_item_keys.as_deref()),
            excluded_item_keys: normalize_opt_strings(scope.excluded_item_keys.as_deref()),
        },
    }
}

fn compute_effective_append_scope(
    current: &NotebookScopeSelection,
    override_opt: Option<&NotebookScopeSelection>,
    exported_item_keys: &[String],
) -> NotebookScopeSelection {
    let Some(raw_override) = override_opt else {
        return current.clone();
    };
    let ov = normalize_scope_selection(raw_override);

    match (current.kind, ov.kind) {
        (_, NotebookScopeKind::FullCourse) => ov,
        (NotebookScopeKind::Modules, NotebookScopeKind::Modules) => {
            let mut merged: Vec<i64> = current.module_ids.clone().unwrap_or_default();
            if let Some(ref extra) = ov.module_ids {
                merged.extend(extra.iter().copied());
            }
            NotebookScopeSelection {
                kind: NotebookScopeKind::Modules,
                module_ids: normalize_opt_i64s(Some(&merged)),
                included_item_keys: None,
                excluded_item_keys: ov.excluded_item_keys,
            }
        }
        (NotebookScopeKind::Custom, NotebookScopeKind::Custom) => {
            let mut merged: Vec<String> = current.included_item_keys.clone().unwrap_or_default();
            if let Some(ref extra) = ov.included_item_keys {
                merged.extend(extra.iter().cloned());
            }
            NotebookScopeSelection {
                kind: NotebookScopeKind::Custom,
                module_ids: None,
                included_item_keys: normalize_opt_strings(Some(&merged)),
                excluded_item_keys: ov.excluded_item_keys,
            }
        }
        (_, NotebookScopeKind::Custom) => {
            let mut merged: Vec<String> = exported_item_keys.to_vec();
            if let Some(ref extra) = ov.included_item_keys {
                merged.extend(extra.iter().cloned());
            }
            NotebookScopeSelection {
                kind: NotebookScopeKind::Custom,
                module_ids: None,
                included_item_keys: normalize_opt_strings(Some(&merged)),
                excluded_item_keys: ov.excluded_item_keys,
            }
        }
        (NotebookScopeKind::FullCourse | NotebookScopeKind::Custom, NotebookScopeKind::Modules) => {
            ov
        }
    }
}

fn qa_mode_rank(mode: NotebookClassQaMode) -> u8 {
    match mode {
        NotebookClassQaMode::Off => 0,
        NotebookClassQaMode::HighSignal => 1,
        NotebookClassQaMode::All => 2,
    }
}

fn compute_effective_append_recipe(
    current: &NotebookContentRecipe,
    override_opt: Option<&NotebookContentRecipe>,
) -> NotebookContentRecipe {
    let Some(ov) = override_opt else {
        return current.clone();
    };
    let class_qa_mode = if qa_mode_rank(ov.class_qa_mode) > qa_mode_rank(current.class_qa_mode) {
        ov.class_qa_mode
    } else {
        current.class_qa_mode
    };
    NotebookContentRecipe {
        include_course_materials: current.include_course_materials || ov.include_course_materials,
        include_assignments: current.include_assignments || ov.include_assignments,
        class_qa_mode,
        include_my_work: current.include_my_work || ov.include_my_work,
        include_code: current.include_code || ov.include_code,
    }
}

/// Converts a single user-approved modified item into a standalone `PlannedSourceSpec` for append.
pub fn build_modified_item_append_spec(
    candidate: &CourseCandidateItem,
    mod_info: &ModifiedExportedItem,
) -> PlannedSourceSpec {
    let display_name = mod_info.suggested_append_name.clone();
    let constituent = PreparedSourceConstituent {
        item_kind: candidate.item_kind.clone(),
        item_id: candidate.item_id.clone(),
        content_hash: candidate.content_hash.clone(),
        bundle_group_key: Some("modified_append".to_string()),
    };

    match &candidate.payload {
        CandidatePayload::LocalFile {
            path,
            mime_type,
            size_bytes,
            ..
        } => PlannedSourceSpec {
            item: PlannedSourceItem {
                id: deterministic_plan_id("mod", &candidate.item_key),
                display_name,
                kind: PlannedSourceKind::StandaloneFile,
                mime_type: mime_type.clone(),
                estimated_words: candidate.estimated_words,
                estimated_bytes: *size_bytes,
                constituent_item_keys: vec![candidate.item_key.clone()],
                constituent_count: 1,
                module_name: candidate.module_name.clone(),
                bucket: candidate.bucket,
                excludable: true,
                warnings: candidate.warnings.clone(),
            },
            materialization: MaterializationSpec::StandaloneFile { path: path.clone() },
            constituents: vec![constituent],
        },
        CandidatePayload::WebUrl { url, is_youtube } => PlannedSourceSpec {
            item: PlannedSourceItem {
                id: deterministic_plan_id("mod", &candidate.item_key),
                display_name,
                kind: if *is_youtube {
                    PlannedSourceKind::YoutubeUrl
                } else {
                    PlannedSourceKind::WebUrl
                },
                mime_type: "text/uri-list".to_string(),
                estimated_words: candidate.estimated_words,
                estimated_bytes: url.len() as u64,
                constituent_item_keys: vec![candidate.item_key.clone()],
                constituent_count: 1,
                module_name: candidate.module_name.clone(),
                bucket: candidate.bucket,
                excludable: true,
                warnings: candidate.warnings.clone(),
            },
            materialization: MaterializationSpec::WebUrl { url: url.clone() },
            constituents: vec![constituent],
        },
        CandidatePayload::ConvertedMarkdown { markdown, .. }
        | CandidatePayload::DigestMarkdown { markdown, .. }
        | CandidatePayload::CodeMarkdown { markdown, .. } => {
            let content = if candidate.bucket == NotebookBucket::MyWork {
                format!(
                    "{STUDENT_WORK_FRAMING_BANNER}\n\n# {}\n\n{markdown}\n",
                    candidate.title
                )
            } else {
                format!("# {}\n\n{markdown}\n", candidate.title)
            };
            let words = estimate_word_count(&content);
            let bytes = content.len() as u64;
            PlannedSourceSpec {
                item: PlannedSourceItem {
                    id: deterministic_plan_id("mod", &candidate.item_key),
                    display_name,
                    kind: PlannedSourceKind::ConvertedMarkdown,
                    mime_type: "text/markdown".to_string(),
                    estimated_words: words,
                    estimated_bytes: bytes,
                    constituent_item_keys: vec![candidate.item_key.clone()],
                    constituent_count: 1,
                    module_name: candidate.module_name.clone(),
                    bucket: candidate.bucket,
                    excludable: true,
                    warnings: candidate.warnings.clone(),
                },
                materialization: MaterializationSpec::InlineMarkdown { content },
                constituents: vec![constituent],
            }
        }
    }
}

fn resolve_suggested_title(
    override_title: Option<&str>,
    course: &CourseMeta,
    modules: &[ModuleInfo],
    scope: &NotebookScopeSelection,
) -> String {
    if let Some(custom) = override_title.map(str::trim).filter(|s| !s.is_empty()) {
        return custom.to_string();
    }

    let base = if !course.course_code.trim().is_empty()
        && !course.name.trim().is_empty()
        && !course
            .name
            .trim()
            .eq_ignore_ascii_case(course.course_code.trim())
    {
        format!("{} · {}", course.course_code.trim(), course.name.trim())
    } else if !course.name.trim().is_empty() {
        course.name.trim().to_string()
    } else {
        course.course_code.trim().to_string()
    };

    match scope.kind {
        NotebookScopeKind::FullCourse => base,
        NotebookScopeKind::Modules => {
            let selected_ids: HashSet<i64> = scope
                .module_ids
                .as_ref()
                .map(|ids| ids.iter().copied().collect())
                .unwrap_or_default();
            let chosen: Vec<&ModuleInfo> = modules
                .iter()
                .filter(|m| selected_ids.contains(&m.id))
                .collect();
            let code = if course.course_code.trim().is_empty() {
                base.as_str()
            } else {
                course.course_code.trim()
            };
            match chosen.as_slice() {
                [] => format!("{code} · Selected Modules"),
                [only] => format!("{code} · {}", only.name.trim()),
                many => {
                    let first_pos = many.first().map(|m| m.position.max(1)).unwrap_or(1);
                    let last_pos = many
                        .last()
                        .map(|m| m.position.max(first_pos))
                        .unwrap_or(first_pos);
                    format!("{code} · Modules {first_pos}-{last_pos}")
                }
            }
        }
        NotebookScopeKind::Custom => {
            let code = if course.course_code.trim().is_empty() {
                base.as_str()
            } else {
                course.course_code.trim()
            };
            format!("{code} · Custom Selection")
        }
    }
}

fn count_raw_standalone_items(
    items: &[CourseCandidateItem],
    tier0_sources: &[PlannedSourceSpec],
) -> usize {
    let standalone_count = items
        .iter()
        .filter(|i| {
            matches!(
                i.payload,
                CandidatePayload::LocalFile { .. }
                    | CandidatePayload::ConvertedMarkdown { .. }
                    | CandidatePayload::WebUrl { .. }
            )
        })
        .count();
    standalone_count.max(tier0_sources.len())
}

// ============================================================================
// Tier 0: Optimal Citation Mode
// ============================================================================

fn build_tier0_sources(
    course: &CourseMeta,
    modules: &[ModuleInfo],
    items: &[CourseCandidateItem],
) -> Vec<PlannedSourceSpec> {
    let mut sources: Vec<PlannedSourceSpec> = Vec::new();

    let mut syllabus_items: Vec<&CourseCandidateItem> = Vec::new();
    let mut pages_by_module: BTreeMap<(i64, i64, String), Vec<&CourseCandidateItem>> =
        BTreeMap::new();
    let mut unassigned_pages: Vec<&CourseCandidateItem> = Vec::new();
    let mut assignment_digests: Vec<&CourseCandidateItem> = Vec::new();
    let mut qa_posts: Vec<&CourseCandidateItem> = Vec::new();
    let mut my_work_digests: Vec<&CourseCandidateItem> = Vec::new();
    let mut code_items: Vec<&CourseCandidateItem> = Vec::new();

    for item in items {
        match &item.payload {
            CandidatePayload::LocalFile { .. } | CandidatePayload::WebUrl { .. } => {
                sources.push(make_standalone_spec(item, "standalone"));
            }
            CandidatePayload::ConvertedMarkdown { .. } => {
                sources.push(make_converted_markdown_spec(item, "standalone"));
            }
            CandidatePayload::CodeMarkdown { .. } => {
                code_items.push(item);
            }
            CandidatePayload::DigestMarkdown { is_syllabus, .. } => match item.bucket {
                NotebookBucket::CourseMaterials => {
                    if *is_syllabus {
                        syllabus_items.push(item);
                    } else if let Some(mid) = item.module_id {
                        let mpos = item.module_position.unwrap_or(mid);
                        let mname = item
                            .module_name
                            .clone()
                            .unwrap_or_else(|| format!("Module {mpos}"));
                        pages_by_module
                            .entry((mpos, mid, mname))
                            .or_default()
                            .push(item);
                    } else {
                        unassigned_pages.push(item);
                    }
                }
                NotebookBucket::Assignments => assignment_digests.push(item),
                NotebookBucket::ClassQa => qa_posts.push(item),
                NotebookBucket::MyWork => my_work_digests.push(item),
                NotebookBucket::Code => code_items.push(item),
            },
        }
    }

    // 1. Course Overview & Syllabus.md
    if !syllabus_items.is_empty() {
        let preamble = build_course_overview_preamble(course, modules);
        sources.extend(build_chunked_digest_specs(
            "Course Overview & Syllabus.md",
            Some(&preamble),
            &syllabus_items,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::CourseMaterials,
            None,
            "syllabus",
        ));
    }

    // 2. Per-Module Page Digests (`Module 01 - Name (Pages & Notes).md`)
    for ((mpos, mid, mname), mod_pages) in pages_by_module {
        let display_pos = mpos.max(1);
        let base_name = format!(
            "Module {display_pos:02} - {} (Pages & Notes).md",
            mname.trim()
        );
        let header = format!("# Module {display_pos:02}: {}\n", mname.trim());
        let group_key = format!("module:{mid}");
        sources.extend(build_chunked_digest_specs(
            &base_name,
            Some(&header),
            &mod_pages,
            PlannedSourceKind::ModuleDigest,
            NotebookBucket::CourseMaterials,
            Some(mname),
            &group_key,
        ));
    }

    // 3. Unassigned Course Pages & Articles
    if !unassigned_pages.is_empty() {
        sources.extend(build_chunked_digest_specs(
            "Unassigned Course Pages & Articles.md",
            Some("# Unassigned Course Pages & Articles\n"),
            &unassigned_pages,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::CourseMaterials,
            None,
            "pages_unassigned",
        ));
    }

    // 4. Assignments & Rubrics
    if !assignment_digests.is_empty() {
        sources.extend(build_chunked_digest_specs(
            "Assignments & Rubrics.md",
            Some("# Assignments & Rubrics\n"),
            &assignment_digests,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::Assignments,
            None,
            "assignments_digest",
        ));
    }

    // 5. Class Q&A & Announcements (announcements + newest first)
    if !qa_posts.is_empty() {
        sort_qa_posts(&mut qa_posts);
        sources.extend(build_chunked_digest_specs(
            "Class Q&A & Announcements Digest.md",
            Some("# Class Q&A & Announcements\n"),
            &qa_posts,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::ClassQa,
            None,
            "qa_digest",
        ));
    }

    // 6. My Work & Graded Feedback (explicit student-work framing banner!)
    if !my_work_digests.is_empty() {
        let header = format!("{STUDENT_WORK_FRAMING_BANNER}\n\n# My Work & Graded Feedback\n");
        sources.extend(build_chunked_digest_specs(
            "My Work & Graded Feedback.md",
            Some(&header),
            &my_work_digests,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::MyWork,
            None,
            "my_work_digest",
        ));
    }

    // 7. Course Code Reference
    if !code_items.is_empty() {
        sources.extend(build_chunked_digest_specs(
            "Course Code Reference.md",
            Some("# Course Code Reference\n"),
            &code_items,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::Code,
            None,
            "code_digest",
        ));
    }

    sources
}

// ============================================================================
// Tier 1: Compacted Text Mode (Preserve Standalone PDFs/Slides)
// ============================================================================

fn build_tier1_sources(
    course: &CourseMeta,
    modules: &[ModuleInfo],
    items: &[CourseCandidateItem],
) -> Vec<PlannedSourceSpec> {
    let mut sources: Vec<PlannedSourceSpec> = Vec::new();

    let mut all_course_pages: Vec<&CourseCandidateItem> = Vec::new();
    let mut small_data_tables: Vec<&CourseCandidateItem> = Vec::new();
    let mut assignment_digests: Vec<&CourseCandidateItem> = Vec::new();
    let mut qa_posts: Vec<&CourseCandidateItem> = Vec::new();
    let mut my_work_digests: Vec<&CourseCandidateItem> = Vec::new();
    let mut code_items: Vec<&CourseCandidateItem> = Vec::new();

    for item in items {
        match &item.payload {
            CandidatePayload::LocalFile {
                filename,
                size_bytes,
                ..
            } => {
                let ext = crate::notebook::converters::extension_lower(filename);
                if ext == "csv" && *size_bytes < TIER1_SMALL_TABLE_MAX_BYTES {
                    small_data_tables.push(item);
                } else {
                    sources.push(make_standalone_spec(item, "standalone"));
                }
            }
            CandidatePayload::WebUrl { .. } => {
                sources.push(make_standalone_spec(item, "standalone"));
            }
            CandidatePayload::ConvertedMarkdown {
                source_bytes,
                source_ext,
                ..
            } => {
                if matches!(source_ext.as_str(), "xlsx" | "csv" | "txt")
                    && *source_bytes < TIER1_SMALL_TABLE_MAX_BYTES
                {
                    small_data_tables.push(item);
                } else {
                    sources.push(make_converted_markdown_spec(item, "standalone"));
                }
            }
            CandidatePayload::CodeMarkdown { .. } => code_items.push(item),
            CandidatePayload::DigestMarkdown { .. } => match item.bucket {
                NotebookBucket::CourseMaterials => all_course_pages.push(item),
                NotebookBucket::Assignments => assignment_digests.push(item),
                NotebookBucket::ClassQa => qa_posts.push(item),
                NotebookBucket::MyWork => my_work_digests.push(item),
                NotebookBucket::Code => code_items.push(item),
            },
        }
    }

    // 1. Compacted Course Syllabus & Module Pages.md
    if !all_course_pages.is_empty() {
        let preamble = build_course_overview_preamble(course, modules);
        sources.extend(build_chunked_digest_specs(
            "Course Syllabus & Module Pages.md",
            Some(&preamble),
            &all_course_pages,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::CourseMaterials,
            None,
            "course_pages_compacted",
        ));
    }

    // 2. Small converted spreadsheets & CSV tables merged into Course Data & Tables.md
    if !small_data_tables.is_empty() {
        sources.extend(build_chunked_digest_specs(
            "Course Data & Tables.md",
            Some("# Course Data & Tables\n"),
            &small_data_tables,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::CourseMaterials,
            None,
            "data_tables_compacted",
        ));
    }

    // 3. Assignments, Q&A, My Work, Code digests
    if !assignment_digests.is_empty() {
        sources.extend(build_chunked_digest_specs(
            "Assignments & Rubrics.md",
            Some("# Assignments & Rubrics\n"),
            &assignment_digests,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::Assignments,
            None,
            "assignments_digest",
        ));
    }

    if !qa_posts.is_empty() {
        sort_qa_posts(&mut qa_posts);
        sources.extend(build_chunked_digest_specs(
            "Class Q&A & Announcements Digest.md",
            Some("# Class Q&A & Announcements\n"),
            &qa_posts,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::ClassQa,
            None,
            "qa_digest",
        ));
    }

    if !my_work_digests.is_empty() {
        let header = format!("{STUDENT_WORK_FRAMING_BANNER}\n\n# My Work & Graded Feedback\n");
        sources.extend(build_chunked_digest_specs(
            "My Work & Graded Feedback.md",
            Some(&header),
            &my_work_digests,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::MyWork,
            None,
            "my_work_digest",
        ));
    }

    if !code_items.is_empty() {
        sources.extend(build_chunked_digest_specs(
            "Course Code Reference.md",
            Some("# Course Code Reference\n"),
            &code_items,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::Code,
            None,
            "code_digest",
        ));
    }

    sources
}

// ============================================================================
// Tier 2: Heavy PDF Merging (`lopdf`) & Balanced Split-into-2
// ============================================================================

fn build_tier2_merged_pdf_sources(
    course: &CourseMeta,
    modules: &[ModuleInfo],
    items: &[CourseCandidateItem],
    source_cap: usize,
) -> Vec<PlannedSourceSpec> {
    // Separate mergeable standalone PDFs from all other items (which go through Tier-1 compaction).
    let mut non_pdf_items: Vec<CourseCandidateItem> = Vec::new();
    let mut pdfs_by_module: BTreeMap<(i64, i64, String), Vec<&CourseCandidateItem>> =
        BTreeMap::new();
    let mut unassigned_pdfs: Vec<&CourseCandidateItem> = Vec::new();

    for item in items {
        let is_pdf = matches!(
            item.payload,
            CandidatePayload::LocalFile { is_pdf: true, .. }
        );
        if is_pdf {
            if let Some(mid) = item.module_id {
                let mpos = item.module_position.unwrap_or(mid);
                let mname = item
                    .module_name
                    .clone()
                    .unwrap_or_else(|| format!("Module {mpos}"));
                pdfs_by_module
                    .entry((mpos, mid, mname))
                    .or_default()
                    .push(item);
            } else {
                unassigned_pdfs.push(item);
            }
        } else {
            non_pdf_items.push(item.clone());
        }
    }

    let mut base_sources = build_tier1_sources(course, modules, &non_pdf_items);

    // Step 2a: Build per-module merged PDF groups (respecting 180 MiB / 420k words).
    let mut pdf_groups: Vec<(String, Option<String>, String, Vec<&CourseCandidateItem>)> =
        Vec::new();

    for ((mpos, mid, mname), mod_pdfs) in pdfs_by_module {
        let display_pos = mpos.max(1);
        let chunks = partition_pdf_merge_chunks(
            mod_pdfs,
            |i| i.estimated_bytes,
            |i| i.estimated_words,
            None,
        );
        let total_chunks = chunks.len();
        for (idx, chunk) in chunks.into_iter().enumerate() {
            let title = if total_chunks == 1 {
                format!(
                    "Module {display_pos:02} - {} (Merged PDFs).pdf",
                    mname.trim()
                )
            } else {
                format!(
                    "Module {display_pos:02} - {} (Merged PDFs Part {}).pdf",
                    mname.trim(),
                    idx + 1
                )
            };
            pdf_groups.push((
                title,
                Some(mname.clone()),
                format!("pdf_module:{mid}:{}", idx + 1),
                chunk,
            ));
        }
    }

    // Unassigned PDFs grouped in chunks of ~5 (or wider if needed to fit source_cap).
    if !unassigned_pdfs.is_empty() {
        let remaining_budget = source_cap
            .saturating_sub(base_sources.len() + pdf_groups.len())
            .max(1);
        let min_chunk_size = unassigned_pdfs
            .len()
            .div_ceil(remaining_budget)
            .max(UNASSIGNED_PDF_GROUP_SIZE);
        let chunks = partition_pdf_merge_chunks(
            unassigned_pdfs,
            |i| i.estimated_bytes,
            |i| i.estimated_words,
            Some(min_chunk_size),
        );
        let total_chunks = chunks.len();
        for (idx, chunk) in chunks.into_iter().enumerate() {
            let title = if total_chunks == 1 {
                "Course PDFs (Merged).pdf".to_string()
            } else {
                format!("Course PDFs (Merged Part {}).pdf", idx + 1)
            };
            pdf_groups.push((title, None, format!("pdf_unassigned:{}", idx + 1), chunk));
        }
    }

    // Step 2b: If per-module PDF groups STILL exceed `source_cap` (e.g., 60 modules with 1 PDF each),
    // coalesce adjacent PDF groups while strictly respecting 180 MiB / 420,000 words!
    let target_pdf_slots = source_cap.saturating_sub(base_sources.len()).max(1);
    if pdf_groups.len() > target_pdf_slots {
        let all_pdfs_ordered: Vec<&CourseCandidateItem> = pdf_groups
            .into_iter()
            .flat_map(|(_, _, _, items)| items)
            .collect();
        let target_per_pack = all_pdfs_ordered.len().div_ceil(target_pdf_slots).max(2);
        let coalesced = partition_pdf_merge_chunks(
            all_pdfs_ordered,
            |i| i.estimated_bytes,
            |i| i.estimated_words,
            Some(target_per_pack),
        );
        pdf_groups = coalesced
            .into_iter()
            .enumerate()
            .map(|(idx, chunk)| {
                let first_mod = chunk.first().and_then(|c| c.module_position);
                let last_mod = chunk.last().and_then(|c| c.module_position);
                let label = match (first_mod, last_mod) {
                    (Some(a), Some(b)) if a != b => {
                        format!("Modules {:02}-{:02} (Merged PDFs).pdf", a.max(1), b.max(1))
                    }
                    (Some(a), _) => {
                        format!("Module {:02} (Merged PDFs Part {}).pdf", a.max(1), idx + 1)
                    }
                    _ => format!("Course PDFs Pack {} (Merged).pdf", idx + 1),
                };
                (label, None, format!("pdf_pack:{}", idx + 1), chunk)
            })
            .collect();
    }

    // Materialize specs for each PDF group (1-item group stays standalone; >=2 becomes MergedPdf).
    let mut merged_specs: Vec<PlannedSourceSpec> = Vec::with_capacity(pdf_groups.len());
    for (display_name, module_name, group_key, group_items) in pdf_groups {
        if group_items.len() == 1 {
            merged_specs.push(make_standalone_spec(group_items[0], "standalone"));
            continue;
        }
        merged_specs.push(make_merged_pdf_spec(
            &display_name,
            module_name,
            &group_key,
            &group_items,
        ));
    }

    // Put PDF sources first, followed by compacted text digests.
    merged_specs.append(&mut base_sources);
    merged_specs
}

fn build_split_two_notebooks(
    base_title: &str,
    inventory: &CourseInventory,
    scope: &NotebookScopeSelection,
    recipe: &NotebookContentRecipe,
    plan_tier: GeminiPlanTier,
    source_cap: usize,
) -> (SplitNotebookPreview, Vec<DetailedBatchPlan>) {
    // Partition items into two disjoint sets (zero missing, zero duplicated items!).
    let (part1_items, part1_range, part2_items, part2_range) =
        partition_items_for_split(&inventory.modules, &inventory.items);

    let part1_title = format!("{base_title} (Part 1)");
    let part2_title = format!("{base_title} (Part 2)");

    let part1_sources = plan_half_within_cap(
        &inventory.course,
        &inventory.modules,
        &part1_items,
        source_cap,
    );
    let part2_sources = plan_half_within_cap(
        &inventory.course,
        &inventory.modules,
        &part2_items,
        source_cap,
    );

    let preview = SplitNotebookPreview {
        part1_title: part1_title.clone(),
        part1_module_range: part1_range,
        part1_source_count: part1_sources.len(),
        part2_title: part2_title.clone(),
        part2_module_range: part2_range,
        part2_source_count: part2_sources.len(),
    };

    let part1_warnings = collect_plan_warnings(
        &part1_items,
        &inventory.skipped_items,
        &part1_sources,
        false,
        source_cap,
    );
    let part2_warnings =
        collect_plan_warnings(&part2_items, &[], &part2_sources, false, source_cap);

    let part1_scope = NotebookScopeSelection {
        kind: NotebookScopeKind::Custom,
        module_ids: None,
        included_item_keys: Some(part1_items.iter().map(|i| i.item_key.clone()).collect()),
        excluded_item_keys: scope.excluded_item_keys.clone(),
    };
    let part2_scope = NotebookScopeSelection {
        kind: NotebookScopeKind::Custom,
        module_ids: None,
        included_item_keys: Some(part2_items.iter().map(|i| i.item_key.clone()).collect()),
        excluded_item_keys: scope.excluded_item_keys.clone(),
    };

    let batches = vec![
        DetailedBatchPlan {
            title: part1_title,
            scope: part1_scope,
            recipe: recipe.clone(),
            plan_tier,
            overflow_strategy: NotebookOverflowStrategy::SplitTwoNotebooks,
            sources: part1_sources,
            skipped_items: inventory.skipped_items.clone(),
            warnings: part1_warnings,
        },
        DetailedBatchPlan {
            title: part2_title,
            scope: part2_scope,
            recipe: recipe.clone(),
            plan_tier,
            overflow_strategy: NotebookOverflowStrategy::SplitTwoNotebooks,
            sources: part2_sources,
            skipped_items: Vec::new(),
            warnings: part2_warnings,
        },
    ];

    (preview, batches)
}

fn partition_items_for_split(
    modules: &[ModuleInfo],
    items: &[CourseCandidateItem],
) -> (
    Vec<CourseCandidateItem>,
    String,
    Vec<CourseCandidateItem>,
    String,
) {
    // Identify modules that actually have items assigned.
    let mut items_by_mod: HashMap<i64, Vec<CourseCandidateItem>> = HashMap::new();
    let mut unassigned: Vec<CourseCandidateItem> = Vec::new();
    for item in items {
        if let Some(mid) = item.module_id {
            items_by_mod.entry(mid).or_default().push(item.clone());
        } else {
            unassigned.push(item.clone());
        }
    }

    let populated_modules: Vec<&ModuleInfo> = modules
        .iter()
        .filter(|m| items_by_mod.contains_key(&m.id))
        .collect();

    if populated_modules.len() >= 2 {
        // Compute standalone-heavy weight per module so the split balances source count cleanly.
        let weights: Vec<usize> = populated_modules
            .iter()
            .map(|m| {
                items_by_mod
                    .get(&m.id)
                    .map(|v| {
                        v.iter()
                            .filter(|i| {
                                matches!(
                                    i.payload,
                                    CandidatePayload::LocalFile { .. }
                                        | CandidatePayload::ConvertedMarkdown { .. }
                                        | CandidatePayload::WebUrl { .. }
                                )
                            })
                            .count()
                            .max(1)
                    })
                    .unwrap_or(1)
            })
            .collect();

        let total_w: usize = weights.iter().sum();
        let mut best_cut = 1usize;
        let mut best_diff = usize::MAX;
        let mut running = 0usize;
        for (idx, &w) in weights.iter().enumerate() {
            if idx == weights.len() - 1 {
                break;
            }
            running += w;
            let right = total_w.saturating_sub(running);
            let diff = running.abs_diff(right);
            if diff < best_diff {
                best_diff = diff;
                best_cut = idx + 1;
            }
        }

        let (left_mods, right_mods) = populated_modules.split_at(best_cut);
        let mut part1: Vec<CourseCandidateItem> = Vec::new();
        let mut part2: Vec<CourseCandidateItem> = Vec::new();

        for m in left_mods {
            if let Some(mut v) = items_by_mod.remove(&m.id) {
                part1.append(&mut v);
            }
        }
        for m in right_mods {
            if let Some(mut v) = items_by_mod.remove(&m.id) {
                part2.append(&mut v);
            }
        }

        // Distribute unassigned items deterministically to balance standalone counts without duplication.
        let mut p1_standalone = count_standalone_candidates(&part1);
        let mut p2_standalone = count_standalone_candidates(&part2);
        for item in unassigned {
            let is_standalone = matches!(
                item.payload,
                CandidatePayload::LocalFile { .. }
                    | CandidatePayload::ConvertedMarkdown { .. }
                    | CandidatePayload::WebUrl { .. }
            );
            if !is_standalone {
                // Keep syllabus / overview digests in Part 1, or split evenly
                part1.push(item);
            } else if p1_standalone <= p2_standalone {
                part1.push(item);
                p1_standalone += 1;
            } else {
                part2.push(item);
                p2_standalone += 1;
            }
        }

        let range1 = format_module_range(left_mods);
        let range2 = format_module_range(right_mods);
        return (part1, range1, part2, range2);
    }

    // Fallback when course has 0 or 1 modules: split ordered items cleanly at the midpoint.
    let mid = items.len().div_ceil(2);
    let part1 = items[..mid].to_vec();
    let part2 = items[mid..].to_vec();
    let range1 = format!("Items 1-{}", part1.len());
    let range2 = if part2.is_empty() {
        "Remaining items".to_string()
    } else {
        format!("Items {}-{}", part1.len() + 1, items.len())
    };
    (part1, range1, part2, range2)
}

fn count_standalone_candidates(items: &[CourseCandidateItem]) -> usize {
    items
        .iter()
        .filter(|i| {
            matches!(
                i.payload,
                CandidatePayload::LocalFile { .. }
                    | CandidatePayload::ConvertedMarkdown { .. }
                    | CandidatePayload::WebUrl { .. }
            )
        })
        .count()
}

fn format_module_range(mods: &[&ModuleInfo]) -> String {
    match mods {
        [] => "General".to_string(),
        [only] => format!("Module {}", only.position.max(1)),
        many => {
            let first = many.first().map(|m| m.position.max(1)).unwrap_or(1);
            let last = many.last().map(|m| m.position.max(first)).unwrap_or(first);
            format!("Modules {first}-{last}")
        }
    }
}

fn plan_half_within_cap(
    course: &CourseMeta,
    modules: &[ModuleInfo],
    half_items: &[CourseCandidateItem],
    source_cap: usize,
) -> Vec<PlannedSourceSpec> {
    let t0 = build_tier0_sources(course, modules, half_items);
    if t0.len() <= source_cap {
        return t0;
    }
    let t1 = build_tier1_sources(course, modules, half_items);
    if t1.len() <= source_cap {
        return t1;
    }
    // Even if a single half has > source_cap PDFs (e.g., 120 PDFs on Free 50 cap),
    // safely merge PDFs within that half so each notebook still respects source_cap.
    build_tier2_merged_pdf_sources(course, modules, half_items, source_cap)
}

// ============================================================================
// Incremental Append New-Item Router (Zero Duplication)
// ============================================================================

fn build_incremental_new_sources(
    course: &CourseMeta,
    modules: &[ModuleInfo],
    new_items: &[CourseCandidateItem],
    existing_groups: &HashSet<String>,
    date_iso: &str,
) -> Vec<PlannedSourceSpec> {
    if new_items.is_empty() {
        return Vec::new();
    }

    let mut sources: Vec<PlannedSourceSpec> = Vec::new();

    let mut new_syllabus: Vec<&CourseCandidateItem> = Vec::new();
    let mut new_pages_by_module: BTreeMap<(i64, i64, String), Vec<&CourseCandidateItem>> =
        BTreeMap::new();
    let mut new_unassigned_pages: Vec<&CourseCandidateItem> = Vec::new();
    let mut new_assignments: Vec<&CourseCandidateItem> = Vec::new();
    let mut new_qa: Vec<&CourseCandidateItem> = Vec::new();
    let mut new_my_work: Vec<&CourseCandidateItem> = Vec::new();
    let mut new_code: Vec<&CourseCandidateItem> = Vec::new();

    for item in new_items {
        match &item.payload {
            CandidatePayload::LocalFile { .. } | CandidatePayload::WebUrl { .. } => {
                sources.push(make_standalone_spec(item, "standalone"));
            }
            CandidatePayload::ConvertedMarkdown { .. } => {
                sources.push(make_converted_markdown_spec(item, "standalone"));
            }
            CandidatePayload::CodeMarkdown { .. } => new_code.push(item),
            CandidatePayload::DigestMarkdown { is_syllabus, .. } => match item.bucket {
                NotebookBucket::CourseMaterials => {
                    if *is_syllabus {
                        new_syllabus.push(item);
                    } else if let Some(mid) = item.module_id {
                        let mpos = item.module_position.unwrap_or(mid);
                        let mname = item
                            .module_name
                            .clone()
                            .unwrap_or_else(|| format!("Module {mpos}"));
                        new_pages_by_module
                            .entry((mpos, mid, mname))
                            .or_default()
                            .push(item);
                    } else {
                        new_unassigned_pages.push(item);
                    }
                }
                NotebookBucket::Assignments => new_assignments.push(item),
                NotebookBucket::ClassQa => new_qa.push(item),
                NotebookBucket::MyWork => new_my_work.push(item),
                NotebookBucket::Code => new_code.push(item),
            },
        }
    }

    if !new_syllabus.is_empty() {
        let preamble = build_course_overview_preamble(course, modules);
        sources.extend(build_chunked_digest_specs(
            "Course Overview & Syllabus.md",
            Some(&preamble),
            &new_syllabus,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::CourseMaterials,
            None,
            "syllabus",
        ));
    }

    for ((mpos, mid, mname), mod_pages) in new_pages_by_module {
        let display_pos = mpos.max(1);
        let group_key = format!("module:{mid}");
        let already_exported_module = existing_groups.contains(&group_key)
            || existing_groups.contains("course_pages_compacted");

        let (base_name, header) = if already_exported_module {
            (
                format!(
                    "Module {display_pos:02} - {} Update ({date_iso}).md",
                    mname.trim()
                ),
                format!(
                    "# Module {display_pos:02}: {} Update ({date_iso})\n",
                    mname.trim()
                ),
            )
        } else {
            (
                format!(
                    "Module {display_pos:02} - {} (Pages & Notes).md",
                    mname.trim()
                ),
                format!("# Module {display_pos:02}: {}\n", mname.trim()),
            )
        };

        sources.extend(build_chunked_digest_specs(
            &base_name,
            Some(&header),
            &mod_pages,
            PlannedSourceKind::ModuleDigest,
            NotebookBucket::CourseMaterials,
            Some(mname),
            &group_key,
        ));
    }

    if !new_unassigned_pages.is_empty() {
        let already = existing_groups.contains("pages_unassigned")
            || existing_groups.contains("course_pages_compacted");
        let base_name = if already {
            format!("Course Pages Update ({date_iso}).md")
        } else {
            "Unassigned Course Pages & Articles.md".to_string()
        };
        sources.extend(build_chunked_digest_specs(
            &base_name,
            Some(&format!("# {}\n", base_name.trim_end_matches(".md"))),
            &new_unassigned_pages,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::CourseMaterials,
            None,
            "pages_unassigned",
        ));
    }

    if !new_assignments.is_empty() {
        let already = existing_groups.contains("assignments_digest");
        let base_name = if already {
            format!("Assignments & Rubrics Update ({date_iso}).md")
        } else {
            "Assignments & Rubrics.md".to_string()
        };
        sources.extend(build_chunked_digest_specs(
            &base_name,
            Some(&format!("# {}\n", base_name.trim_end_matches(".md"))),
            &new_assignments,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::Assignments,
            None,
            "assignments_digest",
        ));
    }

    if !new_qa.is_empty() {
        sort_qa_posts(&mut new_qa);
        let already = existing_groups.contains("qa_digest");
        let base_name = if already {
            format!("Class Q&A & Announcements Update ({date_iso}).md")
        } else {
            "Class Q&A & Announcements Digest.md".to_string()
        };
        sources.extend(build_chunked_digest_specs(
            &base_name,
            Some(&format!("# {}\n", base_name.trim_end_matches(".md"))),
            &new_qa,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::ClassQa,
            None,
            "qa_digest",
        ));
    }

    if !new_my_work.is_empty() {
        let already = existing_groups.contains("my_work_digest");
        let base_name = if already {
            format!("My Work & Graded Feedback Update ({date_iso}).md")
        } else {
            "My Work & Graded Feedback.md".to_string()
        };
        let header = format!(
            "{STUDENT_WORK_FRAMING_BANNER}\n\n# {}\n",
            base_name.trim_end_matches(".md")
        );
        sources.extend(build_chunked_digest_specs(
            &base_name,
            Some(&header),
            &new_my_work,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::MyWork,
            None,
            "my_work_digest",
        ));
    }

    if !new_code.is_empty() {
        let already = existing_groups.contains("code_digest");
        let base_name = if already {
            format!("Course Code Update ({date_iso}).md")
        } else {
            "Course Code Reference.md".to_string()
        };
        sources.extend(build_chunked_digest_specs(
            &base_name,
            Some(&format!("# {}\n", base_name.trim_end_matches(".md"))),
            &new_code,
            PlannedSourceKind::CourseDigest,
            NotebookBucket::Code,
            None,
            "code_digest",
        ));
    }

    sources
}

fn suggest_modified_append_name(
    candidate: &CourseCandidateItem,
    previous_exported_filename: &str,
    date_human: &str,
) -> String {
    match &candidate.payload {
        CandidatePayload::LocalFile { filename, .. } => append_updated_suffix(filename, date_human),
        CandidatePayload::WebUrl { .. } => {
            format!("{} (Updated {date_human})", candidate.title.trim())
        }
        _ => {
            // If previously bundled in a multi-item digest, use the item's own title cleanly.
            let base = if candidate.item_kind == "syllabus" {
                "Syllabus.md".to_string()
            } else if previous_exported_filename
                .to_ascii_lowercase()
                .ends_with(".md")
                && !previous_exported_filename.contains("Pages & Notes")
                && !previous_exported_filename.contains("Digest")
            {
                previous_exported_filename.to_string()
            } else {
                format!("{}.md", candidate.title.trim())
            };
            append_updated_suffix(&base, date_human)
        }
    }
}

fn append_updated_suffix(filename: &str, date_human: &str) -> String {
    if let Some((stem, ext)) = filename.rsplit_once('.') {
        if !stem.is_empty() && !ext.is_empty() && ext.len() <= 10 && !ext.contains(' ') {
            return format!("{stem} (Updated {date_human}).{ext}");
        }
    }
    format!("{filename} (Updated {date_human})")
}

// ============================================================================
// Spec Constructors & Markdown Digest Chunker
// ============================================================================

fn make_standalone_spec(item: &CourseCandidateItem, group_key: &str) -> PlannedSourceSpec {
    let constituent = PreparedSourceConstituent {
        item_kind: item.item_kind.clone(),
        item_id: item.item_id.clone(),
        content_hash: item.content_hash.clone(),
        bundle_group_key: Some(group_key.to_string()),
    };

    match &item.payload {
        CandidatePayload::LocalFile {
            path,
            filename,
            mime_type,
            size_bytes,
            ..
        } => {
            let display_name = if item.title.contains('.') {
                item.title.clone()
            } else {
                filename.clone()
            };
            PlannedSourceSpec {
                item: PlannedSourceItem {
                    id: deterministic_plan_id("file", &item.item_key),
                    display_name,
                    kind: PlannedSourceKind::StandaloneFile,
                    mime_type: mime_type.clone(),
                    estimated_words: item.estimated_words,
                    estimated_bytes: *size_bytes,
                    constituent_item_keys: vec![item.item_key.clone()],
                    constituent_count: 1,
                    module_name: item.module_name.clone(),
                    bucket: item.bucket,
                    excludable: true,
                    warnings: item.warnings.clone(),
                },
                materialization: MaterializationSpec::StandaloneFile { path: path.clone() },
                constituents: vec![constituent],
            }
        }
        CandidatePayload::WebUrl { url, is_youtube } => PlannedSourceSpec {
            item: PlannedSourceItem {
                id: deterministic_plan_id("web", &item.item_key),
                display_name: item.title.clone(),
                kind: if *is_youtube {
                    PlannedSourceKind::YoutubeUrl
                } else {
                    PlannedSourceKind::WebUrl
                },
                mime_type: "text/uri-list".to_string(),
                estimated_words: item.estimated_words,
                estimated_bytes: url.len() as u64,
                constituent_item_keys: vec![item.item_key.clone()],
                constituent_count: 1,
                module_name: item.module_name.clone(),
                bucket: item.bucket,
                excludable: true,
                warnings: item.warnings.clone(),
            },
            materialization: MaterializationSpec::WebUrl { url: url.clone() },
            constituents: vec![constituent],
        },
        _ => make_converted_markdown_spec(item, group_key),
    }
}

fn make_converted_markdown_spec(item: &CourseCandidateItem, group_key: &str) -> PlannedSourceSpec {
    let raw_md = extract_item_markdown(item);
    let content = if item.bucket == NotebookBucket::MyWork {
        format!("{STUDENT_WORK_FRAMING_BANNER}\n\n{raw_md}")
    } else {
        raw_md
    };
    let stem = item
        .title
        .rsplit_once('.')
        .map(|(s, _)| s)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(item.title.as_str())
        .trim();
    let display_name = format!("{stem}.md");
    let words = if content.is_empty() {
        item.estimated_words
    } else {
        estimate_word_count(&content)
    };
    let bytes = if content.is_empty() {
        item.estimated_bytes
    } else {
        content.len() as u64
    };

    PlannedSourceSpec {
        item: PlannedSourceItem {
            id: deterministic_plan_id("conv", &item.item_key),
            display_name,
            kind: PlannedSourceKind::ConvertedMarkdown,
            mime_type: "text/markdown".to_string(),
            estimated_words: words,
            estimated_bytes: bytes,
            constituent_item_keys: vec![item.item_key.clone()],
            constituent_count: 1,
            module_name: item.module_name.clone(),
            bucket: item.bucket,
            excludable: true,
            warnings: item.warnings.clone(),
        },
        materialization: MaterializationSpec::InlineMarkdown { content },
        constituents: vec![PreparedSourceConstituent {
            item_kind: item.item_kind.clone(),
            item_id: item.item_id.clone(),
            content_hash: item.content_hash.clone(),
            bundle_group_key: Some(group_key.to_string()),
        }],
    }
}

fn make_merged_pdf_spec(
    display_name: &str,
    module_name: Option<String>,
    group_key: &str,
    items: &[&CourseCandidateItem],
) -> PlannedSourceSpec {
    let mut inputs: Vec<PdfMergeInput> = Vec::with_capacity(items.len());
    let mut constituents: Vec<PreparedSourceConstituent> = Vec::with_capacity(items.len());
    let mut keys: Vec<String> = Vec::with_capacity(items.len());
    let mut warnings: Vec<String> = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut total_words: u64 = 0;

    for item in items {
        if let CandidatePayload::LocalFile {
            path, size_bytes, ..
        } = &item.payload
        {
            inputs.push(PdfMergeInput {
                item_key: item.item_key.clone(),
                title: item.title.clone(),
                path: path.clone(),
                estimated_bytes: *size_bytes,
                estimated_words: item.estimated_words,
            });
            total_bytes = total_bytes.saturating_add(*size_bytes);
            total_words = total_words.saturating_add(item.estimated_words);
        }
        keys.push(item.item_key.clone());
        constituents.push(PreparedSourceConstituent {
            item_kind: item.item_kind.clone(),
            item_id: item.item_id.clone(),
            content_hash: item.content_hash.clone(),
            bundle_group_key: Some(group_key.to_string()),
        });
        for w in &item.warnings {
            if !warnings.contains(w) {
                warnings.push(w.clone());
            }
        }
    }

    PlannedSourceSpec {
        item: PlannedSourceItem {
            id: deterministic_plan_id("pdfmerge", &keys.join(",")),
            display_name: display_name.to_string(),
            kind: PlannedSourceKind::MergedPdf,
            mime_type: "application/pdf".to_string(),
            estimated_words: total_words.min(MERGED_PDF_MAX_WORDS),
            estimated_bytes: total_bytes.min(MERGED_PDF_MAX_BYTES),
            constituent_item_keys: keys,
            constituent_count: constituents.len(),
            module_name,
            bucket: NotebookBucket::CourseMaterials,
            excludable: false,
            warnings,
        },
        materialization: MaterializationSpec::MergedPdf { inputs },
        constituents,
    }
}

fn build_chunked_digest_specs(
    base_display_name: &str,
    preamble: Option<&str>,
    items: &[&CourseCandidateItem],
    kind: PlannedSourceKind,
    bucket: NotebookBucket,
    module_name: Option<String>,
    bundle_group_key: &str,
) -> Vec<PlannedSourceSpec> {
    if items.is_empty() {
        return Vec::new();
    }

    let preamble_text = preamble.unwrap_or("").trim();
    let preamble_bytes = preamble_text.len();
    let preamble_words = estimate_word_count(preamble_text);

    let mut chunks: Vec<(String, Vec<&CourseCandidateItem>)> = Vec::new();
    let mut cur_body = String::new();
    let mut cur_items: Vec<&CourseCandidateItem> = Vec::new();
    let mut cur_words: u64 = 0;

    for &item in items {
        let section = render_digest_section(item);
        let sec_bytes = section.len() + 6;
        let sec_words = estimate_word_count(&section);

        let projected_bytes = preamble_bytes + cur_body.len() + sec_bytes;
        let projected_words = preamble_words + cur_words + sec_words;

        if !cur_items.is_empty()
            && (projected_bytes > DIGEST_SPLIT_BYTES || projected_words > DIGEST_SPLIT_WORDS)
        {
            chunks.push((
                std::mem::take(&mut cur_body),
                std::mem::take(&mut cur_items),
            ));
            cur_words = 0;
        }

        if !cur_body.is_empty() {
            cur_body.push_str("\n\n---\n\n");
        }
        cur_body.push_str(&section);
        cur_words = cur_words.saturating_add(sec_words);
        cur_items.push(item);
    }

    if !cur_items.is_empty() {
        chunks.push((cur_body, cur_items));
    }

    let total_chunks = chunks.len();
    let stem = base_display_name.trim_end_matches(".md");

    chunks
        .into_iter()
        .enumerate()
        .map(|(idx, (body, chunk_items))| {
            let display_name = if total_chunks == 1 {
                base_display_name.to_string()
            } else {
                format!("{stem} (Part {}).md", idx + 1)
            };

            let content = if preamble_text.is_empty() {
                format!("{body}\n")
            } else {
                format!("{preamble_text}\n\n{body}\n")
            };

            let words = estimate_word_count(&content);
            let bytes = content.len() as u64;
            let keys: Vec<String> = chunk_items.iter().map(|i| i.item_key.clone()).collect();
            let constituents: Vec<PreparedSourceConstituent> = chunk_items
                .iter()
                .map(|i| PreparedSourceConstituent {
                    item_kind: i.item_kind.clone(),
                    item_id: i.item_id.clone(),
                    content_hash: i.content_hash.clone(),
                    bundle_group_key: Some(bundle_group_key.to_string()),
                })
                .collect();

            PlannedSourceSpec {
                item: PlannedSourceItem {
                    id: deterministic_plan_id(
                        "digest",
                        &format!("{display_name}:{}", keys.join(",")),
                    ),
                    display_name,
                    kind,
                    mime_type: "text/markdown".to_string(),
                    estimated_words: words,
                    estimated_bytes: bytes,
                    constituent_item_keys: keys,
                    constituent_count: constituents.len(),
                    module_name: module_name.clone(),
                    bucket,
                    excludable: chunk_items.len() == 1,
                    warnings: Vec::new(),
                },
                materialization: MaterializationSpec::InlineMarkdown { content },
                constituents,
            }
        })
        .collect()
}

fn render_digest_section(item: &CourseCandidateItem) -> String {
    let raw = extract_item_markdown(item);
    let trimmed = raw.trim();
    // Avoid duplicating a heading if the section already starts with a heading.
    if trimmed.starts_with('#') {
        if let Some(ref mname) = item.module_name {
            if item.bucket == NotebookBucket::CourseMaterials {
                return format!("_Module: {}_\n\n{trimmed}", mname.trim());
            }
        }
        return trimmed.to_string();
    }
    let mut header = format!("## {}\n\n", item.title.trim());
    if let Some(ref mname) = item.module_name {
        if item.bucket == NotebookBucket::CourseMaterials {
            header.push_str(&format!("_Module: {}_\n\n", mname.trim()));
        }
    }
    format!("{header}{trimmed}")
}

fn extract_item_markdown(item: &CourseCandidateItem) -> String {
    match &item.payload {
        CandidatePayload::DigestMarkdown { markdown, .. }
        | CandidatePayload::ConvertedMarkdown { markdown, .. }
        | CandidatePayload::CodeMarkdown { markdown, .. } => markdown.clone(),
        CandidatePayload::LocalFile { path, filename, .. } => {
            if let Ok(raw) = std::fs::read_to_string(path) {
                format!("## {filename}\n\n```csv\n{}\n```", raw.trim())
            } else {
                format!("## {filename}\n\n_(Binary file)_")
            }
        }
        CandidatePayload::WebUrl { url, .. } => format!("- [{}]({url})", item.title),
    }
}

fn build_course_overview_preamble(course: &CourseMeta, modules: &[ModuleInfo]) -> String {
    let mut out = format!(
        "# {} - {}\n\n",
        course.course_code.trim(),
        course.name.trim()
    );
    let mut meta = Vec::new();
    if !course.term_name.trim().is_empty() {
        meta.push(format!("**Term:** {}", course.term_name.trim()));
    }
    if !course.instructor_names.is_empty() {
        meta.push(format!(
            "**Instructors:** {}",
            course.instructor_names.join(", ")
        ));
    }
    if !meta.is_empty() {
        out.push_str(&meta.join(" | "));
        out.push_str("\n\n");
    }
    if !modules.is_empty() {
        out.push_str("## Course Module Outline\n\n");
        for m in modules {
            out.push_str(&format!("{}. {}\n", m.position.max(1), m.name.trim()));
        }
    }
    out.trim().to_string()
}

fn sort_qa_posts(posts: &mut [&CourseCandidateItem]) {
    posts.sort_by(|a, b| {
        let (a_ann, a_ts) = match &a.payload {
            CandidatePayload::DigestMarkdown {
                is_announcement,
                sort_timestamp,
                ..
            } => (*is_announcement, sort_timestamp.as_deref().unwrap_or("")),
            _ => (false, ""),
        };
        let (b_ann, b_ts) = match &b.payload {
            CandidatePayload::DigestMarkdown {
                is_announcement,
                sort_timestamp,
                ..
            } => (*is_announcement, sort_timestamp.as_deref().unwrap_or("")),
            _ => (false, ""),
        };
        // Announcements first, then newest timestamp descending
        b_ann
            .cmp(&a_ann)
            .then_with(|| b_ts.cmp(a_ts))
            .then_with(|| a.item_key.cmp(&b.item_key))
    });
}

fn collect_plan_warnings(
    items: &[CourseCandidateItem],
    skipped: &[SkippedCourseItem],
    planned_sources: &[PlannedSourceSpec],
    overflow_escalation: bool,
    source_cap: usize,
) -> Vec<NotebookPlanWarning> {
    let mut warnings: Vec<NotebookPlanWarning> = Vec::new();

    let scanned_keys: Vec<String> = items
        .iter()
        .filter(|i| i.is_scanned_pdf)
        .map(|i| i.item_key.clone())
        .collect();
    if !scanned_keys.is_empty() {
        warnings.push(NotebookPlanWarning {
            code: NotebookPlanWarningCode::ScannedPdf,
            message: format!(
                "{} PDF(s) appear to be scanned or image-only; text indexing in Gemini Notebook may be limited.",
                scanned_keys.len()
            ),
            item_keys: scanned_keys,
        });
    }

    let encrypted_keys: Vec<String> = skipped
        .iter()
        .filter(|s| s.reason == SkippedCourseItemReason::EncryptedPdf)
        .map(|s| s.item_key.clone())
        .collect();
    if !encrypted_keys.is_empty() {
        warnings.push(NotebookPlanWarning {
            code: NotebookPlanWarningCode::EncryptedPdf,
            message: format!(
                "{} encrypted or password-protected PDF(s) were skipped.",
                encrypted_keys.len()
            ),
            item_keys: encrypted_keys,
        });
    }

    let oversized_keys: Vec<String> = skipped
        .iter()
        .filter(|s| s.reason == SkippedCourseItemReason::TooLarge)
        .map(|s| s.item_key.clone())
        .collect();
    if !oversized_keys.is_empty() {
        warnings.push(NotebookPlanWarning {
            code: NotebookPlanWarningCode::OversizedFile,
            message: format!(
                "{} file(s) exceed the 200 MiB per-source limit and were skipped.",
                oversized_keys.len()
            ),
            item_keys: oversized_keys,
        });
    }

    let archive_keys: Vec<String> = skipped
        .iter()
        .filter(|s| s.reason == SkippedCourseItemReason::ArchiveZip)
        .map(|s| s.item_key.clone())
        .collect();
    if !archive_keys.is_empty() {
        warnings.push(NotebookPlanWarning {
            code: NotebookPlanWarningCode::SkippedArchives,
            message: format!(
                "{} archive file(s) (.zip/.tar) were skipped.",
                archive_keys.len()
            ),
            item_keys: archive_keys,
        });
    }

    let video_keys: Vec<String> = skipped
        .iter()
        .filter(|s| s.reason == SkippedCourseItemReason::LocalVideo)
        .map(|s| s.item_key.clone())
        .collect();
    if !video_keys.is_empty() {
        warnings.push(NotebookPlanWarning {
            code: NotebookPlanWarningCode::SkippedVideos,
            message: format!(
                "{} local video file(s) were skipped (audio or transcript required).",
                video_keys.len()
            ),
            item_keys: video_keys,
        });
    }

    if overflow_escalation {
        warnings.push(NotebookPlanWarning {
            code: NotebookPlanWarningCode::OverflowEscalationNeeded,
            message: format!(
                "Course exceeds the {source_cap}-source limit; choose Merge PDFs by module or Split into 2 notebooks."
            ),
            item_keys: Vec::new(),
        });
    }

    if planned_sources.is_empty() {
        warnings.push(NotebookPlanWarning {
            code: NotebookPlanWarningCode::EmptySelection,
            message: "No exportable sources match the current scope and study signal settings."
                .to_string(),
            item_keys: Vec::new(),
        });
    }

    warnings
}

fn deterministic_plan_id(prefix: &str, seed: &str) -> String {
    let hash = sha256_bytes(format!("{prefix}:{seed}").as_bytes());
    format!("{prefix}-{}", &hash[..12])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        GeminiNotebookItemRecord, GeminiNotebookRecord, UpsertCourse, UpsertFile,
        UpsertInstitution, UpsertModule, UpsertModuleItem, UpsertPage, UpsertPost,
    };
    use crate::models::{
        AuthMethod, CourseSyncStatus, EnrollmentState, NotebookDeliveryMode, PostType,
    };
    use crate::search::extractor::create_simple_pdf_bytes;
    use crate::vault::fs_ops::{atomic_write_bytes, atomic_write_str};
    use tempfile::TempDir;

    fn seed_course_with_pdfs_and_modules(
        db: &Database,
        vault: &Path,
        module_count: usize,
        pdfs_per_module: usize,
        pages_per_module: usize,
    ) -> i64 {
        db.upsert_institution(&UpsertInstitution {
            id: "inst_plan".into(),
            base_url: "https://canvas.plan.edu".into(),
            display_name: "Plan Univ".into(),
            auth_method: AuthMethod::Pat,
            canvas_user_id: Some(1),
            user_name: Some("Tester".into()),
            user_email: Some("tester@plan.edu".into()),
            user_avatar_url: None,
            last_verified_at: Some("2026-12-01T00:00:00Z".into()),
        })
        .unwrap();

        let syl_rel = "CS 200/Syllabus.md";
        atomic_write_str(
            &vault.join(syl_rel),
            "# CS 200 Syllabus\nAdvanced systems architecture.\n",
        )
        .unwrap();

        db.upsert_course(&UpsertCourse {
            id: 200,
            institution_id: "inst_plan".into(),
            course_code: "CS 200".into(),
            name: "Advanced Systems".into(),
            term_id: Some(1),
            term_name: "2026 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec!["Prof. Turing".into()],
            syllabus_html: None,
            syllabus_md_path: Some(syl_rel.into()),
            accent_hue: Some(220),
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: Some("2026-12-01T00:00:00Z".into()),
            raw_json: None,
        })
        .unwrap();

        let mut next_file_id = 1000i64;
        let mut next_mi_id = 5000i64;
        let mut upsert_mods: Vec<UpsertModule> = Vec::new();
        let mut upsert_items: Vec<UpsertModuleItem> = Vec::new();

        for m_idx in 1..=module_count {
            let mod_id = m_idx as i64;
            upsert_mods.push(UpsertModule {
                id: mod_id,
                course_id: 200,
                name: format!("Week {m_idx} Topic"),
                position: mod_id,
                published: true,
            });

            for p_idx in 1..=pdfs_per_module {
                next_file_id += 1;
                next_mi_id += 1;
                let rel = format!("CS 200/m{m_idx}_lec{p_idx}.pdf");
                let bytes = create_simple_pdf_bytes(&format!(
                    "Module {m_idx} Lecture {p_idx}: Detailed systems concepts and architectural trade-offs."
                ));
                let sha = atomic_write_bytes(&vault.join(&rel), &bytes).unwrap();
                db.upsert_file(&UpsertFile {
                    id: next_file_id,
                    course_id: 200,
                    folder_path: Some("Lectures".into()),
                    display_name: format!("M{m_idx:02} Lecture {p_idx:02}.pdf"),
                    filename: format!("m{m_idx}_lec{p_idx}.pdf"),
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

                upsert_items.push(UpsertModuleItem {
                    id: next_mi_id,
                    module_id: mod_id,
                    course_id: 200,
                    title: format!("M{m_idx:02} Lecture {p_idx:02}.pdf"),
                    item_type: "File".into(),
                    position: p_idx as i64,
                    indent: 0,
                    content_id: Some(next_file_id),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                });
            }

            for pg_idx in 1..=pages_per_module {
                next_mi_id += 1;
                let slug = format!("m{m_idx}-page-{pg_idx}");
                db.upsert_page(&UpsertPage {
                    id: format!("200:{slug}"),
                    course_id: 200,
                    canvas_page_id: Some(next_mi_id),
                    slug: slug.clone(),
                    title: format!("Module {m_idx} Note {pg_idx}"),
                    html_url: None,
                    updated_at: None,
                    local_md_path: None,
                    snapshot_path: None,
                    body_markdown: Some(format!(
                        "Detailed notes for module {m_idx}, reading {pg_idx}."
                    )),
                    is_front_page: false,
                })
                .unwrap();
                upsert_items.push(UpsertModuleItem {
                    id: next_mi_id,
                    module_id: mod_id,
                    course_id: 200,
                    title: format!("Module {m_idx} Note {pg_idx}"),
                    item_type: "Page".into(),
                    position: (pdfs_per_module + pg_idx) as i64,
                    indent: 0,
                    content_id: None,
                    page_url: Some(slug),
                    external_url: None,
                    linked_resource_id: None,
                });
            }
        }

        db.replace_course_modules(200, &upsert_mods, &upsert_items)
            .unwrap();

        200
    }

    #[test]
    fn tier0_small_course_keeps_pdfs_standalone_and_module_digests_separate() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();
        // 4 modules * 3 PDFs = 12 PDFs, 4 modules * 5 pages = 20 pages -> 12 PDFs + 4 module digests + 1 syllabus = 17 <= 50
        let course_id = seed_course_with_pdfs_and_modules(&db, tmp.path(), 4, 3, 5);

        let detailed = build_detailed_export_plan(
            &db,
            tmp.path(),
            &NotebookExportPlanRequest {
                course_id,
                title: None,
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: Some(GeminiPlanTier::Free),
                overflow_strategy: None,
            },
        )
        .unwrap();

        assert_eq!(detailed.plan.escalation_tier, 0);
        assert!(!detailed.plan.overflow_choice_required);
        assert_eq!(detailed.plan.planned_source_count, 17);
        assert_eq!(
            detailed
                .plan
                .sources
                .iter()
                .filter(|s| s.kind == PlannedSourceKind::StandaloneFile)
                .count(),
            12
        );
        assert_eq!(
            detailed
                .plan
                .sources
                .iter()
                .filter(|s| s.kind == PlannedSourceKind::ModuleDigest)
                .count(),
            4
        );
    }

    #[test]
    fn tier1_compacts_module_digests_while_preserving_all_42_standalone_pdfs() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();
        // 14 modules * 3 PDFs = 42 PDFs + 14 module digests + 1 syllabus = 57 > 50 -> Tier 1 compacts text into 1 file -> 43 <= 50!
        let course_id = seed_course_with_pdfs_and_modules(&db, tmp.path(), 14, 3, 1);

        let detailed = build_detailed_export_plan(
            &db,
            tmp.path(),
            &NotebookExportPlanRequest {
                course_id,
                title: None,
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: Some(GeminiPlanTier::Free),
                overflow_strategy: None,
            },
        )
        .unwrap();

        assert_eq!(detailed.plan.escalation_tier, 1);
        assert!(!detailed.plan.overflow_choice_required);
        assert_eq!(detailed.plan.planned_source_count, 43);
        assert_eq!(
            detailed
                .plan
                .sources
                .iter()
                .filter(|s| s.kind == PlannedSourceKind::StandaloneFile)
                .count(),
            42
        );
    }

    #[test]
    fn tier2_heavy_pdf_course_supports_both_pdf_merge_and_split_two_notebooks() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();
        // 17 modules * 4 PDFs = 68 PDFs on Free (50 cap) -> Tier 2!
        let course_id = seed_course_with_pdfs_and_modules(&db, tmp.path(), 17, 4, 1);

        // Default (Auto -> MergePdfsByModule)
        let merged = build_detailed_export_plan(
            &db,
            tmp.path(),
            &NotebookExportPlanRequest {
                course_id,
                title: Some("CS 200 Full".into()),
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: Some(GeminiPlanTier::Free),
                overflow_strategy: Some(NotebookOverflowStrategy::Auto),
            },
        )
        .unwrap();

        assert_eq!(merged.plan.escalation_tier, 2);
        assert!(merged.plan.overflow_choice_required);
        assert_eq!(
            merged.plan.active_overflow_strategy,
            NotebookOverflowStrategy::MergePdfsByModule
        );
        assert!(merged.plan.planned_source_count <= 50);
        assert!(merged.plan.split_preview.is_some());
        assert_eq!(
            merged
                .plan
                .sources
                .iter()
                .filter(|s| s.kind == PlannedSourceKind::MergedPdf)
                .count(),
            17
        );

        // SplitTwoNotebooks strategy
        let split = build_detailed_export_plan(
            &db,
            tmp.path(),
            &NotebookExportPlanRequest {
                course_id,
                title: Some("CS 200 Full".into()),
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: Some(GeminiPlanTier::Free),
                overflow_strategy: Some(NotebookOverflowStrategy::SplitTwoNotebooks),
            },
        )
        .unwrap();

        assert_eq!(split.batches.len(), 2);
        assert!(split.batches[0].sources.len() <= 50);
        assert!(split.batches[1].sources.len() <= 50);

        // Zero missing and zero duplicated items across Part 1 & Part 2!
        let mut seen: HashSet<String> = HashSet::new();
        let mut total_constituents = 0usize;
        for batch in &split.batches {
            for src in &batch.sources {
                for c in &src.constituents {
                    let key = format!("{}:{}", c.item_kind, c.item_id);
                    assert!(
                        seen.insert(key.clone()),
                        "duplicate item across split: {key}"
                    );
                    total_constituents += 1;
                }
            }
        }
        // 68 PDFs + 17 pages + 1 syllabus = 86 items
        assert_eq!(total_constituents, 86);
    }

    #[test]
    fn incremental_append_emits_zero_duplicates_new_module_dated_qa_and_modified_syllabus() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(tmp.path()).unwrap();
        let course_id = seed_course_with_pdfs_and_modules(&db, tmp.path(), 1, 1, 1);

        // Seed 1 initial announcement so qa_digest exists
        db.upsert_post(&UpsertPost {
            id: 700,
            course_id,
            post_type: PostType::Announcement,
            title: "Welcome".into(),
            author_name: Some("Prof. Turing".into()),
            posted_at: Some("2026-11-01T10:00:00Z".into()),
            html_url: None,
            body_markdown: Some("Welcome to CS 200!".into()),
            local_md_path: None,
            snapshot_path: None,
            reply_count: 0,
        })
        .unwrap();

        // Initial export plan & record exported items in SQLite
        let initial = build_detailed_export_plan(
            &db,
            tmp.path(),
            &NotebookExportPlanRequest {
                course_id,
                title: Some("CS 200".into()),
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: Some(GeminiPlanTier::Free),
                overflow_strategy: None,
            },
        )
        .unwrap();

        let stored = StoredNotebookRecipe {
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            overflow_strategy: NotebookOverflowStrategy::Auto,
        };
        db.insert_gemini_notebook(&GeminiNotebookRecord {
            id: "nb-1".into(),
            course_id,
            gemini_account_id: None,
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            remote_notebook_name: Some("notebooks/remote-1".into()),
            remote_notebook_id: Some("remote-1".into()),
            web_url: Some("https://notebook.google.com/notebook/remote-1".into()),
            local_pack_path: None,
            title: "CS 200".into(),
            scope_kind: NotebookScopeKind::FullCourse,
            scope_json: serde_json::to_string(&stored).unwrap(),
            plan_tier: GeminiPlanTier::Free,
            source_count: initial.plan.planned_source_count as i64,
            total_word_estimate: initial.plan.total_estimated_words as i64,
            status: "synced".into(),
            last_exported_at: Some("2026-11-02T00:00:00Z".into()),
            created_at: "2026-11-02T00:00:00Z".into(),
        })
        .unwrap();

        let mut tracked = Vec::new();
        for src in &initial.batches[0].sources {
            for c in &src.constituents {
                tracked.push(GeminiNotebookItemRecord {
                    id: 0,
                    notebook_record_id: "nb-1".into(),
                    item_kind: c.item_kind.clone(),
                    item_id: c.item_id.clone(),
                    content_hash: c.content_hash.clone(),
                    bundle_group_key: c.bundle_group_key.clone(),
                    remote_source_name: None,
                    exported_filename: src.item.display_name.clone(),
                    exported_at: "2026-11-02T00:00:00Z".into(),
                });
            }
        }
        db.upsert_gemini_notebook_items("nb-1", &tracked).unwrap();

        // Check with zero changes -> 0 new, 0 modified
        let noop_append = build_detailed_append_plan(&db, tmp.path(), "nb-1", None, None).unwrap();
        assert_eq!(noop_append.plan.new_sources.len(), 0);
        assert_eq!(noop_append.plan.modified_items.len(), 0);
        assert!(!noop_append.plan.scope_changed);
        assert!(!noop_append.plan.exported_item_keys.is_empty());

        // Now add: 1 new PDF + 1 new Module with 3 pages + 2 new Ed threads + modify Syllabus.md
        let new_pdf_rel = "CS 200/new_lec.pdf";
        let new_pdf_bytes = create_simple_pdf_bytes(
            "New distributed consensus lecture covering Paxos and Raft algorithms.",
        );
        let new_pdf_sha =
            atomic_write_bytes(&tmp.path().join(new_pdf_rel), &new_pdf_bytes).unwrap();
        db.upsert_file(&UpsertFile {
            id: 9999,
            course_id,
            folder_path: Some("Lectures".into()),
            display_name: "Lecture New.pdf".into(),
            filename: "new_lec.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: new_pdf_bytes.len() as i64,
            source_url: None,
            canvas_updated_at: None,
            discovered_via: "files_api".into(),
            local_path: Some(new_pdf_rel.into()),
            sha256: Some(new_pdf_sha),
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO modules (id, course_id, name, position, published, canvas_module_id)
                 VALUES (2, ?1, 'Distributed Consensus', 2, 1, 2)",
                rusqlite::params![course_id],
            )?;
            Ok(())
        })
        .unwrap();
        for p in 1..=3 {
            let slug = format!("consensus-{p}");
            db.upsert_page(&UpsertPage {
                id: format!("200:{slug}"),
                course_id,
                canvas_page_id: Some(800 + p),
                slug: slug.clone(),
                title: format!("Consensus Note {p}"),
                html_url: None,
                updated_at: None,
                local_md_path: None,
                snapshot_path: None,
                body_markdown: Some(format!("Raft consensus invariant {p}.")),
                is_front_page: false,
            })
            .unwrap();
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO module_items (id, module_id, course_id, title, item_type, position, indent, page_url, canvas_item_id)
                     VALUES (?1, 2, ?2, ?3, 'Page', ?4, 0, ?5, ?1)",
                    rusqlite::params![8000 + p, course_id, format!("Consensus Note {p}"), p, slug],
                )?;
                Ok(())
            })
            .unwrap();
        }

        for tid in [701, 702] {
            db.upsert_post(&UpsertPost {
                id: tid,
                course_id,
                post_type: PostType::Discussion,
                title: format!("Discussion Thread {tid}"),
                author_name: Some("Prof. Turing".into()),
                posted_at: Some("2026-12-01T15:00:00Z".into()),
                html_url: None,
                body_markdown: Some("Important clarification on leader election.".into()),
                local_md_path: None,
                snapshot_path: None,
                reply_count: 1,
            })
            .unwrap();
        }

        // Modify Syllabus.md on disk
        atomic_write_str(
            &tmp.path().join("CS 200/Syllabus.md"),
            "# CS 200 Syllabus (Updated)\nFinal exam moved to Dec 18.\n",
        )
        .unwrap();

        let delta = build_detailed_append_plan(&db, tmp.path(), "nb-1", None, None).unwrap();
        // Exactly 3 new sources: new PDF + new Module 02 digest + 1 dated Q&A update digest
        assert_eq!(delta.plan.new_sources.len(), 3);
        assert!(delta
            .plan
            .new_sources
            .iter()
            .any(|s| s.display_name == "Lecture New.pdf"));
        assert!(delta.plan.new_sources.iter().any(|s| s.display_name
            == "Module 02 - Distributed Consensus (Pages & Notes).md"
            && s.constituent_count == 3));
        assert!(delta.plan.new_sources.iter().any(|s| s
            .display_name
            .starts_with("Class Q&A & Announcements Update (")
            && s.constituent_count == 2));

        // Exactly 1 modified item: Syllabus
        assert_eq!(delta.plan.modified_items.len(), 1);
        assert_eq!(delta.plan.modified_items[0].item_key, "syllabus:200");
        assert!(delta.plan.modified_items[0]
            .suggested_append_name
            .contains("Updated"));
    }
}
