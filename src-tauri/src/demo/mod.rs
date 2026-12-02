use std::collections::HashMap;
use std::fs;
use std::path::Path;

use chrono::{Datelike, Duration, Utc};
use serde_json::json;

use crate::auth::institution_id_for_url;
use crate::db::{
    asset_url_for_relative_path, deterministic_linked_resource_id, Database, GeminiNotebookRecord,
    UpsertAssignment, UpsertContentReference, UpsertCourse, UpsertCourseExternalTool,
    UpsertExternalAccount, UpsertExternalCourseLink, UpsertExternalSubmission,
    UpsertExternalSubmissionFile, UpsertFile, UpsertInstitution, UpsertLinkedResource,
    UpsertModule, UpsertModuleItem, UpsertPage, UpsertPost, UpsertPostReply, UpsertSubmission,
    UpsertSubmissionAttachment, UpsertSubmissionComment,
};
use crate::error::{LockerError, LockerResult};
use crate::models::{
    AuthMethod, CourseSummary, CourseSyncStatus, DemoSeedResult, EnrollmentState,
    ExternalPlatformKind, GeminiPlanTier, LinkedResourceStatus, LinkedResourceTier,
    NotebookContentRecipe, NotebookDeliveryMode, NotebookExportStartRequest,
    NotebookScopeSelection, PostType, RemoteCourseSummary, RubricCriterion, RubricRating,
    VaultSettingsPatch,
};
use crate::notebook::local_export::write_local_notebook_pack;
use crate::notebook::{NotebookBundlerBackend, SmartNotebookBundler, StoredNotebookRecipe};
use crate::search::extractor::{create_formatted_pdf_bytes, FormattedPdfDocument, PdfSection};
use crate::search::fts::reindex_course;
use crate::vault::fs_ops::{atomic_write_bytes, atomic_write_str, sha256_bytes};
use crate::vault::layout::{
    announcement_path, article_snapshot_path, assignment_prompt_path, assignment_snapshot_path,
    build_frontmatter, discussion_path, external_reading_path, external_submission_feedback_path,
    external_submission_file_path, file_path, page_path, page_snapshot_path, post_snapshot_path,
    submission_attachment_path, submission_feedback_path, syllabus_path, syllabus_snapshot_path,
    CoursePathInfo, Frontmatter, ModulePathInfo,
};
use crate::vault::organizer::compute_relative_posix;

const DEMO_BASE_URL: &str = "https://demo.pacifictech.edu";
const DEMO_DISPLAY_NAME: &str = "Pacific Tech University (Demo)";
const DEMO_GRADESCOPE_ACCOUNT_ID: &str = "demo-ext-gradescope";
const DEMO_GRADESCOPE_COURSE_LINK_ID: &str = "demo-link-gs-cs101";
const DEMO_GRADESCOPE_SUBMISSION_ID: &str = "demo-gs-sub-cs101-hw1";
const DEMO_NOTEBOOK_CS101_ID: &str = "demo-nb-cs101";

const DEMO_BENCHMARKS_CSV: &str = "\
algorithm,matrix_size,runtime_ms,l1_miss_rate,memory_mb
naive_matmul,512,184.2,14.8%,6.0
blocked_matmul,512,41.6,2.1%,6.1
naive_matmul,1024,1690.5,19.4%,24.0
blocked_matmul,1024,312.8,2.6%,24.2
strassen_hybrid,1024,264.1,3.0%,31.5
segregated_allocator,1024,18.4,1.3%,12.8
";

/// Relative calendar context computed around `Utc::now()` so active Demo Vault courses
/// always sit cleanly inside the current academic term while concluded courses remain in
/// a past term regardless of when Locker is launched.
#[derive(Debug, Clone)]
struct DemoTimeContext {
    synced_at: String,
    run_started_at: String,
    active_term_name: String,
    active_term_id: i64,
    active_start_at: String,
    active_end_at: String,
    past_term_name: String,
    past_term_id: i64,
    past_start_at: String,
    past_end_at: String,
    past_synced_at: String,
    hw1_due_at: String,
    hw1_submitted_at: String,
    hw1_graded_at: String,
    hw2_due_at: String,
    essay_due_at: String,
    essay_submitted_at: String,
    essay_graded_at: String,
    recent_updated_at: String,
    earlier_updated_at: String,
    past_due_at: String,
    past_submitted_at: String,
    past_graded_at: String,
    past_post_at: String,
}

impl DemoTimeContext {
    fn now() -> Self {
        let now = Utc::now();
        let year = now.year() as i64;
        let month = now.month();
        let (active_term_name, active_term_id, past_term_name, past_term_id) = match month {
            1..=4 => (
                format!("{year} Spring"),
                year * 10 + 1,
                format!("{} Fall", year - 1),
                (year - 1) * 10 + 3,
            ),
            5..=7 => (
                format!("{year} Summer"),
                year * 10 + 2,
                format!("{year} Spring"),
                year * 10 + 1,
            ),
            _ => (
                format!("{year} Fall"),
                year * 10 + 3,
                format!("{year} Spring"),
                year * 10 + 1,
            ),
        };

        Self {
            synced_at: (now - Duration::minutes(12)).to_rfc3339(),
            run_started_at: (now - Duration::minutes(13)).to_rfc3339(),
            active_term_name,
            active_term_id,
            active_start_at: (now - Duration::days(45)).to_rfc3339(),
            active_end_at: (now + Duration::days(60)).to_rfc3339(),
            past_term_name,
            past_term_id,
            past_start_at: (now - Duration::days(320)).to_rfc3339(),
            past_end_at: (now - Duration::days(200)).to_rfc3339(),
            past_synced_at: (now - Duration::days(195)).to_rfc3339(),
            hw1_due_at: (now - Duration::days(14)).to_rfc3339(),
            hw1_submitted_at: (now - Duration::days(15)).to_rfc3339(),
            hw1_graded_at: (now - Duration::days(11)).to_rfc3339(),
            hw2_due_at: (now + Duration::days(12)).to_rfc3339(),
            essay_due_at: (now - Duration::days(10)).to_rfc3339(),
            essay_submitted_at: (now - Duration::days(10) - Duration::hours(4)).to_rfc3339(),
            essay_graded_at: (now - Duration::days(6)).to_rfc3339(),
            recent_updated_at: (now - Duration::days(3)).to_rfc3339(),
            earlier_updated_at: (now - Duration::days(28)).to_rfc3339(),
            past_due_at: (now - Duration::days(220)).to_rfc3339(),
            past_submitted_at: (now - Duration::days(221)).to_rfc3339(),
            past_graded_at: (now - Duration::days(216)).to_rfc3339(),
            past_post_at: (now - Duration::days(198)).to_rfc3339(),
        }
    }
}

/// Seeds a rich, portable, deterministic offline Demo Vault on disk, in SQLite, and in FTS5.
///
/// Safe to re-run (idempotent): updates existing records in place, writes real valid PDFs and
/// Markdown/HTML snapshots using the active vault layout template from `db.get_vault_settings()`,
/// and indexes every course into FTS5.
pub fn seed_demo_vault(vault_root: &Path, db: &Database) -> LockerResult<DemoSeedResult> {
    fs::create_dir_all(vault_root)?;

    let vault_root_str = vault_root.to_string_lossy().to_string();
    let settings = db.update_vault_settings(&VaultSettingsPatch {
        vault_root: Some(vault_root_str.clone()),
        onboarding_completed: Some(true),
        ..Default::default()
    })?;

    let preset = settings.layout_preset;
    let tpl = Some(settings.layout_template.as_str());
    let ctx = DemoTimeContext::now();

    // ------------------------------------------------------------------------
    // 1. Institution Record (Demo Mode)
    // ------------------------------------------------------------------------
    let institution_id = institution_id_for_url(DEMO_BASE_URL);
    db.upsert_institution(&UpsertInstitution {
        id: institution_id.clone(),
        base_url: DEMO_BASE_URL.to_string(),
        display_name: DEMO_DISPLAY_NAME.to_string(),
        auth_method: AuthMethod::Demo,
        canvas_user_id: Some(4201),
        user_name: Some("Maya Lin".to_string()),
        user_email: Some("maya.lin@pacifictech.edu".to_string()),
        user_avatar_url: None,
        last_verified_at: Some(ctx.synced_at.clone()),
    })?;

    // ------------------------------------------------------------------------
    // 2. Seed All 3 Demo Courses Across 2 Terms
    // ------------------------------------------------------------------------
    seed_cs101(vault_root, db, &institution_id, preset, tpl, &ctx)?;
    seed_phil204(vault_root, db, &institution_id, preset, tpl, &ctx)?;
    seed_math240(vault_root, db, &institution_id, preset, tpl, &ctx)?;

    // Record a realistic completed/partial sync run noting PHIL 204's Files-tab recovery.
    db.with_conn(|conn| {
        let warnings_json = serde_json::to_string(&vec![
            "PHIL 204: Files tab restricted by instructor (HTTP 403) — recovered 2 files directly from Modules and Pages.".to_string(),
        ])?;
        conn.execute(
            "INSERT INTO sync_runs (
                id, institution_id, started_at, finished_at, status, courses_total, courses_done,
                files_downloaded, articles_archived, bookmarks_saved, warnings_json
             ) VALUES ('demo-seed-run-v1', ?1, ?2, ?3, 'partial', 3, 3, 8, 1, 2, ?4)
             ON CONFLICT(id) DO UPDATE SET
                institution_id = excluded.institution_id,
                started_at = excluded.started_at,
                finished_at = excluded.finished_at,
                status = excluded.status,
                courses_total = excluded.courses_total,
                courses_done = excluded.courses_done,
                files_downloaded = excluded.files_downloaded,
                articles_archived = excluded.articles_archived,
                bookmarks_saved = excluded.bookmarks_saved,
                warnings_json = excluded.warnings_json",
            rusqlite::params![institution_id, ctx.run_started_at, ctx.synced_at, warnings_json],
        )?;
        Ok(())
    })?;

    // ------------------------------------------------------------------------
    // 3. Full FTS5 Indexing Across All 3 Courses (including real PDF text!)
    // ------------------------------------------------------------------------
    reindex_course(db, vault_root, 101)?;
    reindex_course(db, vault_root, 204)?;
    reindex_course(db, vault_root, 240)?;

    Ok(DemoSeedResult {
        vault_root: vault_root_str,
        courses_count: 3,
    })
}

// ============================================================================
// Course 101: Active Term — CS 101: Intro to Systems (Active, Synced)
// ============================================================================

fn seed_cs101(
    vault_root: &Path,
    db: &Database,
    institution_id: &str,
    preset: crate::models::LayoutPreset,
    tpl: Option<&str>,
    ctx: &DemoTimeContext,
) -> LockerResult<()> {
    let course_id = 101;
    let term_name = ctx.active_term_name.as_str();
    let course = CoursePathInfo {
        term_name,
        course_code: "CS 101",
        course_name: "Intro to Systems",
        institution_name: Some(DEMO_DISPLAY_NAME),
        disambiguator: None,
    };
    let course_label = "CS 101 - Intro to Systems";
    let mod1 = ModulePathInfo {
        position: 1,
        name: "Memory & Pointers",
    };
    let mod2 = ModulePathInfo {
        position: 2,
        name: "Caching & Deep Readings",
    };

    // Syllabus
    let syl_rel = syllabus_path(preset, tpl, course);
    let syl_snap_rel = syllabus_snapshot_path(course_id);
    let syl_html = format!(
        r#"<article>
<h1>CS 101 — Intro to Systems</h1>
<p><strong>Term:</strong> {term_name} &middot; <strong>Instructor:</strong> Prof. Elena Vance &middot; <strong>TA:</strong> Marcus Chen</p>
<h2>Course Overview</h2>
<p>This course explores how modern software runs on real hardware: virtual memory, dynamic memory allocators, CPU cache hierarchies, concurrency, and systems-level performance engineering in C.</p>
<h2>Grading Breakdown</h2>
<table>
<thead><tr><th>Component</th><th>Weight</th><th>Notes</th></tr></thead>
<tbody>
<tr><td>Programming Assignments (HW 01 – HW 04)</td><td>55%</td><td>Submitted via Canvas &amp; Gradescope with automated benchmark harness</td></tr>
<tr><td>Weekly Reading Reflections</td><td>15%</td><td>Based on Canvas pages and curated systems papers</td></tr>
<tr><td>Midterm &amp; Final Exam</td><td>30%</td><td>Closed-book conceptual + trace problems</td></tr>
</tbody>
</table>
</article>"#
    );
    let syl_body_md = format!(
        "# CS 101 — Intro to Systems\n\n\
**Term:** {term_name} · **Instructor:** Prof. Elena Vance · **TA:** Marcus Chen\n\n\
## Course Overview\n\n\
This course explores how modern software runs on real hardware: virtual memory, dynamic memory allocators, CPU cache hierarchies, concurrency, and systems-level performance engineering in C.\n\n\
## Grading Breakdown\n\n\
| Component | Weight | Notes |\n\
| :--- | :--- | :--- |\n\
| Programming Assignments (HW 01 – HW 04) | 55% | Submitted via Canvas & Gradescope with automated benchmark harness |\n\
| Weekly Reading Reflections | 15% | Based on Canvas pages and curated systems papers |\n\
| Midterm & Final Exam | 30% | Closed-book conceptual + trace problems |\n"
    );

    write_md_with_frontmatter(
        vault_root,
        &syl_rel,
        Frontmatter {
            locker_type: "syllabus".into(),
            canvas_id: Some(course_id.to_string()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/assignments/syllabus"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some("CS 101 Syllabus".into()),
            ..Default::default()
        },
        &syl_body_md,
    )?;
    atomic_write_str(
        &vault_root.join(&syl_snap_rel),
        &wrap_html_doc("CS 101 Syllabus", &syl_html),
    )?;

    db.upsert_course(&UpsertCourse {
        id: course_id,
        institution_id: institution_id.to_string(),
        course_code: course.course_code.into(),
        name: course.course_name.into(),
        term_id: Some(ctx.active_term_id),
        term_name: course.term_name.into(),
        enrollment_state: EnrollmentState::Active,
        workflow_state: "available".into(),
        start_at: Some(ctx.active_start_at.clone()),
        end_at: Some(ctx.active_end_at.clone()),
        instructor_names: vec!["Prof. Elena Vance".into(), "Marcus Chen".into()],
        syllabus_html: Some(syl_html),
        syllabus_md_path: Some(syl_rel),
        accent_hue: Some(225),
        selected_for_sync: true,
        sync_status: CourseSyncStatus::Synced,
        last_synced_at: Some(ctx.synced_at.clone()),
        raw_json: None,
    })?;

    // Canvas PDF 5001: Lecture 01 Slides.pdf (Module 1)
    let slides_rel = file_path(
        preset,
        tpl,
        course,
        Some(mod1),
        Some("Lectures"),
        "Lecture 01 Slides.pdf",
    );
    let slides_subtitle = format!("Prof. Elena Vance · {term_name} · Pacific Tech University");
    let slides_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: "CS 101 · INTRO TO SYSTEMS · LECTURE 01",
        title: "Virtual Address Spaces & Multi-Level Page Tables",
        subtitle: &slides_subtitle,
        sections: &[
            PdfSection {
                heading: "1. Why Virtual Memory?",
                paragraphs: &[
                    "Every user process executes inside its own isolated virtual address space. The Memory Management Unit (MMU) translates each virtual address into a physical DRAM frame at instruction execution time.",
                    "Virtual memory simplifies linking, enables copy-on-write fork(), enforces hardware memory protection rings, and lets the kernel overcommit physical memory safely.",
                ],
                bullets: &[
                    "Process isolation prevents bugs in one program from corrupting another process or kernel memory.",
                    "Stack frames grow downward from high virtual addresses while the dynamic heap expands upward via sbrk() and mmap().",
                    "Read, write, and execute permission bits live directly inside each page table entry (PTE).",
                ],
                code_block: None,
            },
            PdfSection {
                heading: "2. Four-Level x86-64 Page Table Walk",
                paragraphs: &[
                    "Flat page tables for a 48-bit virtual address space would require 512 GiB per process. Instead, x86-64 organizes translations as a sparse four-level radix tree rooted at register CR3.",
                ],
                bullets: &[
                    "Bits 47..39 index PML4; bits 38..30 index PDPT; bits 29..21 index PD; bits 20..12 index PT.",
                    "Bits 11..0 form the 4 KiB page offset passed directly to the physical frame address.",
                ],
                code_block: Some(
                    "/* 48-bit canonical virtual address breakdown (4 KiB pages) */\n\
                     PML4 [47:39] -> PDPT [38:30] -> PD [29:21] -> PT [20:12] -> Offset [11:0]\n\
                     uint64_t pte = walk_page_table(cr3_root, virtual_addr);",
                ),
            },
            PdfSection {
                heading: "3. TLB Caching & Performance Implications",
                paragraphs: &[
                    "Walking four levels of DRAM on every load or store would slow software by 4x or more. Modern CPUs rely on Translation Lookaside Buffer (TLB) caching to keep hot virtual-to-physical mappings within 1 cycle.",
                ],
                bullets: &[
                    "L1 dTLB typically holds 64 entries for 4 KiB pages (256 KiB reach) and 32 entries for 2 MiB huge pages.",
                    "Address Space Identifiers (PCID) avoid full TLB flushes across context switches.",
                    "Hardware memory protection rings (Ring 0 kernel vs Ring 3 user) are verified on every TLB lookup.",
                ],
                code_block: None,
            },
        ],
    });
    let slides_sha = atomic_write_bytes(&vault_root.join(&slides_rel), &slides_bytes)?;
    db.upsert_file(&UpsertFile {
        id: 5001,
        course_id,
        folder_path: Some("Lectures".into()),
        display_name: "Lecture 01 Slides.pdf".into(),
        filename: "Lecture 01 Slides.pdf".into(),
        content_type: "application/pdf".into(),
        size_bytes: slides_bytes.len() as i64,
        source_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/files/5001/download"
        )),
        canvas_updated_at: Some(ctx.earlier_updated_at.clone()),
        discovered_via: "files_api".into(),
        local_path: Some(slides_rel.clone()),
        sha256: Some(slides_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;

    // Canvas PDF 5002: what-every-programmer-should-know-about-memory.pdf (Module 2)
    let mem_pdf_rel = file_path(
        preset,
        tpl,
        course,
        Some(mod2),
        Some("Readings"),
        "what-every-programmer-should-know-about-memory.pdf",
    );
    let mem_pdf_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: "CS 101 · CURATED READING · MODULE 02",
        title: "What Every Programmer Should Know About Memory",
        subtitle: "Study Excerpt after Ulrich Drepper · CPU Caches, DRAM Row Buffers & NUMA",
        sections: &[
            PdfSection {
                heading: "1. CPU Cache Lines & Spatial Locality",
                paragraphs: &[
                    "Processors never transfer individual bytes from main memory. Every cache miss fetches an entire 64-byte cache line across the L1, L2, and L3 CPU cache hierarchy.",
                    "Sequential array traversals exploit spatial locality and trigger hardware stride prefetchers, whereas pointer-chasing linked lists stall the out-of-order pipeline waiting on DRAM row buffers.",
                ],
                bullets: &[
                    "L1 data cache: ~4 cycles (~1 ns), 32 to 64 KiB private per core.",
                    "L2 unified cache: ~12 cycles (~4 ns), 256 KiB to 1 MiB private per core.",
                    "L3 shared cache: ~40 cycles (~12 ns), shared across cores on the same socket.",
                    "Main DRAM: 200+ cycles (~60 to 80 ns), amplified further across NUMA memory latency hops.",
                ],
                code_block: None,
            },
            PdfSection {
                heading: "2. Avoiding False Sharing on Multi-Core CPUs",
                paragraphs: &[
                    "When two threads running on separate cores modify independent variables stored within the same 64-byte cache line, MESI coherence traffic ping-pongs the line back and forth between private L1 caches.",
                ],
                bullets: &[
                    "Align per-thread counters and ring-buffer head/tail indices to 64-byte cache-line boundaries.",
                    "Profile L1d and LLC miss ratios with perf stat before rewriting hot loops.",
                ],
                code_block: Some(
                    "typedef struct __attribute__((aligned(64))) {\n\
                         volatile uint64_t count;\n\
                         uint8_t _pad[56];\n\
                     } padded_counter_t;",
                ),
            },
        ],
    });
    let mem_pdf_sha = atomic_write_bytes(&vault_root.join(&mem_pdf_rel), &mem_pdf_bytes)?;
    db.upsert_file(&UpsertFile {
        id: 5002,
        course_id,
        folder_path: Some("Readings".into()),
        display_name: "what-every-programmer-should-know-about-memory.pdf".into(),
        filename: "what-every-programmer-should-know-about-memory.pdf".into(),
        content_type: "application/pdf".into(),
        size_bytes: mem_pdf_bytes.len() as i64,
        source_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/files/5002/download"
        )),
        canvas_updated_at: Some(ctx.recent_updated_at.clone()),
        discovered_via: "files_api".into(),
        local_path: Some(mem_pdf_rel.clone()),
        sha256: Some(mem_pdf_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;

    // Canvas CSV 5003: dataset_benchmarks.csv (Module 2 / Library CSV table viewer showcase)
    let csv_rel = file_path(
        preset,
        tpl,
        course,
        Some(mod2),
        Some("Files"),
        "dataset_benchmarks.csv",
    );
    let csv_sha = atomic_write_str(&vault_root.join(&csv_rel), DEMO_BENCHMARKS_CSV)?;
    db.upsert_file(&UpsertFile {
        id: 5003,
        course_id,
        folder_path: Some("Files".into()),
        display_name: "dataset_benchmarks.csv".into(),
        filename: "dataset_benchmarks.csv".into(),
        content_type: "text/csv".into(),
        size_bytes: DEMO_BENCHMARKS_CSV.len() as i64,
        source_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/files/5003/download"
        )),
        canvas_updated_at: Some(ctx.recent_updated_at.clone()),
        discovered_via: "files_api".into(),
        local_path: Some(csv_rel),
        sha256: Some(csv_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;

    // Deep-Harvested Linked Resources for "Week 4 Readings" (Tiers 2, 3, 4)
    // Tier 2: External Downloaded PDF (arxiv.org) containing "scaled dot-product attention"
    let attention_url = "https://arxiv.org/pdf/1706.03762.pdf";
    let attention_id = deterministic_linked_resource_id(course_id, attention_url);
    let attention_rel = external_reading_path(
        preset,
        tpl,
        course,
        Some(mod2),
        "attention-is-all-you-need.pdf",
    );
    let attention_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: "ARXIV:1706.03762 · EXTERNAL RESEARCH PAPER",
        title: "Attention Is All You Need",
        subtitle: "Systems Reading Digest · Self-Attention Kernels & Hardware Memory Bandwidth",
        sections: &[
            PdfSection {
                heading: "1. Abstract & Architectural Motivation",
                paragraphs: &[
                    "The Transformer model relies solely on self-attention mechanisms, dispensing with recurrence and convolutions entirely. Eliminating sequential hidden-state dependencies allows training across token positions to execute in parallel on modern accelerators.",
                ],
                bullets: &[
                    "Constant O(1) sequential path length between any two positions in the sequence.",
                    "Dense matrix multiplications map cleanly to SIMD and Tensor Core pipelines.",
                ],
                code_block: None,
            },
            PdfSection {
                heading: "2. Core Mechanism & Memory Bandwidth",
                paragraphs: &[
                    "We compute scaled dot-product attention over query, key, and value matrices with multi-head parallel projections for hardware memory bandwidth efficiency.",
                    "Because materializing the N x N attention weight matrix in off-chip HBM dominates wall-clock latency at long sequence lengths, tiled on-chip SRAM kernels drastically improve arithmetic intensity.",
                ],
                bullets: &[
                    "Scaling dot products by 1 / sqrt(d_k) keeps softmax gradients well-conditioned.",
                    "Multi-head projections let separate subspaces attend to distinct structural dependencies concurrently.",
                ],
                code_block: Some(
                    "Attention(Q, K, V) = softmax((Q * K^T) / sqrt(d_k)) * V\n\
                     MultiHead(Q, K, V) = Concat(head_1, ..., head_h) * W_O",
                ),
            },
        ],
    });
    atomic_write_bytes(&vault_root.join(&attention_rel), &attention_bytes)?;
    db.upsert_linked_resource(&UpsertLinkedResource {
        id: attention_id.clone(),
        course_id,
        original_url: attention_url.into(),
        final_url: Some(attention_url.into()),
        title: Some("Attention Is All You Need".into()),
        anchor_text: Some("Attention Is All You Need (arXiv PDF)".into()),
        tier: LinkedResourceTier::ExternalFile,
        status: LinkedResourceStatus::Downloaded,
        content_type: Some("application/pdf".into()),
        size_bytes: Some(attention_bytes.len() as i64),
        local_path: Some(attention_rel.clone()),
        snapshot_path: None,
        reading_time_min: None,
        http_status: Some(200),
        error_message: None,
        fetched_at: Some(ctx.synced_at.clone()),
    })?;

    // Tier 3: Archived Public Web Article (.md + .locker/snapshots/articles/<id>.html)
    let article_url = "https://systems.guide/articles/memory-hierarchy-deep-dive";
    let article_id = deterministic_linked_resource_id(course_id, article_url);
    let article_md_rel =
        external_reading_path(preset, tpl, course, None, "memory-hierarchy-deep-dive.md");
    let article_snap_rel = article_snapshot_path(&article_id);
    let article_body_md = "# Memory Hierarchy Deep Dive: Why Cache Locality Beats Big-O\n\n\
Modern CPUs execute dozens of arithmetic operations in the time it takes to fetch a single 64-byte cache line from main DRAM. Understanding cache associativity, prefetchers, and TLB reach is essential when building high-throughput systems.\n\n\
## 1. The Latency Cliff\n\n\
- **L1 Data Cache:** ~4 cycles (~1 ns), 32–64 KiB per core\n\
- **L2 Cache:** ~12 cycles (~4 ns), 256 KiB – 1 MiB per core\n\
- **L3 Shared Cache:** ~40 cycles (~12 ns), shared across cores\n\
- **Main DRAM:** ~200+ cycles (~60–80 ns)\n\n\
## 2. Struct-of-Arrays vs Array-of-Structs\n\n\
When scanning hot numeric fields, contiguous layouts keep hardware stream prefetchers saturated and eliminate wasted cache-line bandwidth.\n\n\
```c\n\
// Contiguous access maximizes L1 cache line reuse\n\
for (size_t i = 0; i < count; i++) {\n\
    total += weights[i] * scores[i];\n\
}\n\
```\n\n\
## 3. Practical Takeaway\n\n\
Always measure L1/LLC miss counters (`perf stat`) before micro-optimizing pointer-heavy data structures.\n";
    let article_html = r#"<article>
<h1>Memory Hierarchy Deep Dive: Why Cache Locality Beats Big-O</h1>
<p class="byline">Archived from <code>systems.guide</code> &middot; 7 min read</p>
<p>Modern CPUs execute dozens of arithmetic operations in the time it takes to fetch a single 64-byte cache line from main DRAM. Understanding cache associativity, prefetchers, and TLB reach is essential when building high-throughput systems.</p>
<h2>1. The Latency Cliff</h2>
<ul>
<li><strong>L1 Data Cache:</strong> ~4 cycles (~1 ns), 32–64 KiB per core</li>
<li><strong>L2 Cache:</strong> ~12 cycles (~4 ns), 256 KiB – 1 MiB per core</li>
<li><strong>L3 Shared Cache:</strong> ~40 cycles (~12 ns), shared across cores</li>
<li><strong>Main DRAM:</strong> ~200+ cycles (~60–80 ns)</li>
</ul>
<h2>2. Struct-of-Arrays vs Array-of-Structs</h2>
<p>When scanning hot numeric fields, contiguous layouts keep hardware stream prefetchers saturated and eliminate wasted cache-line bandwidth.</p>
<pre><code>for (size_t i = 0; i &lt; count; i++) {
    total += weights[i] * scores[i];
}</code></pre>
<h2>3. Practical Takeaway</h2>
<p>Always measure L1/LLC miss counters (<code>perf stat</code>) before micro-optimizing pointer-heavy data structures.</p>
</article>"#;
    let article_md_full = write_md_with_frontmatter(
        vault_root,
        &article_md_rel,
        Frontmatter {
            locker_type: "harvested_article".into(),
            canvas_id: None,
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(article_url.into()),
            synced_at: ctx.synced_at.clone(),
            title: Some("Memory Hierarchy Deep Dive".into()),
            author: Some("Systems Guide Editorial".into()),
            reading_time_min: Some(7),
        },
        article_body_md,
    )?;
    atomic_write_str(
        &vault_root.join(&article_snap_rel),
        &wrap_html_doc("Memory Hierarchy Deep Dive", article_html),
    )?;
    db.upsert_linked_resource(&UpsertLinkedResource {
        id: article_id.clone(),
        course_id,
        original_url: article_url.into(),
        final_url: Some(article_url.into()),
        title: Some("Memory Hierarchy Deep Dive".into()),
        anchor_text: Some("Memory Hierarchy Deep Dive (Web Article)".into()),
        tier: LinkedResourceTier::WebArticle,
        status: LinkedResourceStatus::Archived,
        content_type: Some("text/markdown".into()),
        size_bytes: Some(article_md_full.len() as i64),
        local_path: Some(article_md_rel.clone()),
        snapshot_path: Some(article_snap_rel),
        reading_time_min: Some(7),
        http_status: Some(200),
        error_message: None,
        fetched_at: Some(ctx.synced_at.clone()),
    })?;

    // Tier 4a: Paywalled / Auth-Gated Academic Journal (ACM DL)
    let journal_url = "https://dl.acm.org/doi/10.1145/memory-hierarchy-journal";
    let journal_id = deterministic_linked_resource_id(course_id, journal_url);
    db.upsert_linked_resource(&UpsertLinkedResource {
        id: journal_id.clone(),
        course_id,
        original_url: journal_url.into(),
        final_url: Some("https://dl.acm.org/action/ssostart".into()),
        title: Some("Cache-Conscious Algorithms for Modern NUMA Systems (ACM DL)".into()),
        anchor_text: Some("ACM Digital Library Paper (Library Login Required)".into()),
        tier: LinkedResourceTier::Bookmark,
        status: LinkedResourceStatus::AuthRequired,
        content_type: None,
        size_bytes: None,
        local_path: None,
        snapshot_path: None,
        reading_time_min: None,
        http_status: Some(403),
        error_message: Some(
            "Institutional authentication required (HTTP 403). Open in browser or attach your downloaded PDF."
                .into(),
        ),
        fetched_at: Some(ctx.synced_at.clone()),
    })?;

    // Tier 4b: Panopto Lecture Recording (Streaming Embed)
    let panopto_url =
        "https://pacifictech.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=cs101-wk4";
    let panopto_id = deterministic_linked_resource_id(course_id, panopto_url);
    db.upsert_linked_resource(&UpsertLinkedResource {
        id: panopto_id.clone(),
        course_id,
        original_url: panopto_url.into(),
        final_url: None,
        title: Some("Week 4 Recorded Lecture — CPU Caches & Memory Bandwidth (Panopto)".into()),
        anchor_text: Some("Week 4 Lecture Recording (Panopto)".into()),
        tier: LinkedResourceTier::Bookmark,
        status: LinkedResourceStatus::StreamingEmbed,
        content_type: None,
        size_bytes: None,
        local_path: None,
        snapshot_path: None,
        reading_time_min: None,
        http_status: None,
        error_message: None,
        fetched_at: Some(ctx.synced_at.clone()),
    })?;

    // Canvas Page 1: "Week 1 Overview" (Module 1)
    let wk1_page_id = "101:week-1-overview";
    let wk1_md_rel = page_path(preset, tpl, course, Some(mod1), "Week 1 Overview");
    let wk1_snap_rel = page_snapshot_path(course_id, "week-1-overview");
    let rel_to_slides = relative_md_link(&wk1_md_rel, &slides_rel);
    let wk1_body_md = format!(
        "Welcome to Week 1! Review the slide deck before lab and bring questions about virtual address translation.\n\n\
- Lecture deck: [Lecture 01 Slides.pdf]({rel_to_slides})\n\
- Lab setup: verify `gcc -Wall -Wextra -O2` and `valgrind` are working locally.\n"
    );
    let wk1_snap_html = format!(
        r#"<article>
<h1>Week 1 Overview</h1>
<p>Welcome to Week 1! Review the slide deck before lab and bring questions about virtual address translation.</p>
<ul>
<li>Lecture deck: <a href="{}" data-locker-kind="file" data-locker-id="5001">Lecture 01 Slides.pdf</a></li>
<li>Lab setup: verify <code>gcc -Wall -Wextra -O2</code> and <code>valgrind</code> are working locally.</li>
</ul>
</article>"#,
        asset_url_for_relative_path(&slides_rel)
    );
    write_md_with_frontmatter(
        vault_root,
        &wk1_md_rel,
        Frontmatter {
            locker_type: "canvas_page".into(),
            canvas_id: Some("10101".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/pages/week-1-overview"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some("Week 1 Overview".into()),
            ..Default::default()
        },
        &format!("# Week 1 Overview\n\n{wk1_body_md}"),
    )?;
    atomic_write_str(
        &vault_root.join(&wk1_snap_rel),
        &wrap_html_doc("Week 1 Overview", &wk1_snap_html),
    )?;
    db.upsert_page(&UpsertPage {
        id: wk1_page_id.into(),
        course_id,
        canvas_page_id: Some(10101),
        slug: "week-1-overview".into(),
        title: "Week 1 Overview".into(),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/pages/week-1-overview"
        )),
        updated_at: Some(ctx.earlier_updated_at.clone()),
        local_md_path: Some(wk1_md_rel),
        snapshot_path: Some(wk1_snap_rel),
        body_markdown: Some(wk1_body_md),
        is_front_page: true,
    })?;
    db.upsert_content_reference(&UpsertContentReference {
        course_id,
        source_kind: "page".into(),
        source_id: wk1_page_id.into(),
        target_kind: "canvas_file".into(),
        target_id: "5001".into(),
        link_label: Some("Lecture 01 Slides.pdf".into()),
    })?;

    // Canvas Page 2: "Week 4 Readings" (Module 2) — showcases all 5 reading tiers!
    let wk4_page_id = "101:week-4-readings";
    let wk4_md_rel = page_path(preset, tpl, course, Some(mod2), "Week 4 Readings");
    let wk4_snap_rel = page_snapshot_path(course_id, "week-4-readings");
    let rel_mem_pdf = relative_md_link(&wk4_md_rel, &mem_pdf_rel);
    let rel_att_pdf = relative_md_link(&wk4_md_rel, &attention_rel);
    let rel_art_md = relative_md_link(&wk4_md_rel, &article_md_rel);

    let wk4_body_md = format!(
        "Before Thursday's seminar, work through these five curated readings spanning CPU cache hardware, memory-bandwidth-bound attention kernels, and NUMA trade-offs.\n\n\
1. **Canvas Course PDF:** [What Every Programmer Should Know About Memory]({rel_mem_pdf}) — Focus on Sections 3.2–3.4 (CPU cache associativity and prefetching).\n\
2. **External Research Paper (arXiv PDF):** [Attention Is All You Need]({rel_att_pdf}) *(archived from arxiv.org)* — Note how memory bandwidth shapes Transformer self-attention throughput.\n\
3. **Web Engineering Essay:** [Memory Hierarchy Deep Dive]({rel_art_md}) *(archived article · 7 min read)* — Concise walkthrough of cache latency cliffs and SoA vs AoS layouts.\n\
4. **University Library Journal:** [Cache-Conscious Algorithms for Modern NUMA Systems]({journal_url}) *(External link — sign-in required)* — Use your campus library login or attach your downloaded PDF directly.\n\
5. **Recorded Lecture:** [Week 4 Lecture Recording (Panopto)]({panopto_url}) *(External video / stream)* — Walkthrough of `perf stat` cache miss profiling.\n"
    );
    let wk4_snap_html = format!(
        r#"<article>
<h1>Week 4 Readings</h1>
<p>Before Thursday's seminar, work through these five curated readings spanning CPU cache hardware, memory-bandwidth-bound attention kernels, and NUMA trade-offs.</p>
<ol>
<li><strong>Canvas Course PDF:</strong> <a href="{mem_asset}" data-locker-kind="file" data-locker-id="5002">What Every Programmer Should Know About Memory</a> &mdash; Focus on Sections 3.2&ndash;3.4 (CPU cache associativity and prefetching).</li>
<li><strong>External Research Paper (arXiv PDF):</strong> <a href="{att_asset}" data-locker-kind="article" data-locker-id="{attention_id}">Attention Is All You Need</a> <em>(archived from arxiv.org)</em> &mdash; Note how memory bandwidth shapes Transformer self-attention throughput.</li>
<li><strong>Web Engineering Essay:</strong> <a href="{art_asset}" data-locker-kind="article" data-locker-id="{article_id}">Memory Hierarchy Deep Dive</a> <em>(archived article &middot; 7 min read)</em> &mdash; Concise walkthrough of cache latency cliffs and SoA vs AoS layouts.</li>
<li><strong>University Library Journal:</strong> <a href="{journal_url}" data-locker-kind="bookmark" data-locker-id="{journal_id}">Cache-Conscious Algorithms for Modern NUMA Systems</a> <em>(Institutional login required)</em></li>
<li><strong>Recorded Lecture:</strong> <a href="{panopto_url}" data-locker-kind="bookmark" data-locker-id="{panopto_id}">Week 4 Lecture Recording (Panopto)</a> <em>(Streaming video)</em></li>
</ol>
</article>"#,
        mem_asset = asset_url_for_relative_path(&mem_pdf_rel),
        att_asset = asset_url_for_relative_path(&attention_rel),
        art_asset = asset_url_for_relative_path(&article_md_rel),
    );
    write_md_with_frontmatter(
        vault_root,
        &wk4_md_rel,
        Frontmatter {
            locker_type: "canvas_page".into(),
            canvas_id: Some("10104".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/pages/week-4-readings"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some("Week 4 Readings".into()),
            ..Default::default()
        },
        &format!("# Week 4 Readings\n\n{wk4_body_md}"),
    )?;
    atomic_write_str(
        &vault_root.join(&wk4_snap_rel),
        &wrap_html_doc("Week 4 Readings", &wk4_snap_html),
    )?;
    db.upsert_page(&UpsertPage {
        id: wk4_page_id.into(),
        course_id,
        canvas_page_id: Some(10104),
        slug: "week-4-readings".into(),
        title: "Week 4 Readings".into(),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/pages/week-4-readings"
        )),
        updated_at: Some(ctx.recent_updated_at.clone()),
        local_md_path: Some(wk4_md_rel),
        snapshot_path: Some(wk4_snap_rel),
        body_markdown: Some(wk4_body_md),
        is_front_page: false,
    })?;

    // Register all 5 reading references on "Week 4 Readings"
    db.upsert_content_reference(&UpsertContentReference {
        course_id,
        source_kind: "page".into(),
        source_id: wk4_page_id.into(),
        target_kind: "canvas_file".into(),
        target_id: "5002".into(),
        link_label: Some("What Every Programmer Should Know About Memory".into()),
    })?;
    for (rid, label) in [
        (&attention_id, "Attention Is All You Need"),
        (&article_id, "Memory Hierarchy Deep Dive"),
        (
            &journal_id,
            "Cache-Conscious Algorithms for Modern NUMA Systems",
        ),
        (&panopto_id, "Week 4 Lecture Recording (Panopto)"),
    ] {
        db.upsert_content_reference(&UpsertContentReference {
            course_id,
            source_kind: "page".into(),
            source_id: wk4_page_id.into(),
            target_kind: "linked_resource".into(),
            target_id: rid.clone(),
            link_label: Some(label.into()),
        })?;
    }

    // Modules for CS 101
    db.replace_course_modules(
        course_id,
        &[
            UpsertModule {
                id: 1011,
                course_id,
                name: mod1.name.into(),
                position: mod1.position,
                published: true,
            },
            UpsertModule {
                id: 1012,
                course_id,
                name: mod2.name.into(),
                position: mod2.position,
                published: true,
            },
        ],
        &[
            UpsertModuleItem {
                id: 10111,
                module_id: 1011,
                course_id,
                title: "Week 1 Overview".into(),
                item_type: "Page".into(),
                position: 1,
                indent: 0,
                content_id: Some(10101),
                page_url: Some("week-1-overview".into()),
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 10112,
                module_id: 1011,
                course_id,
                title: "Lecture 01 Slides.pdf".into(),
                item_type: "File".into(),
                position: 2,
                indent: 1,
                content_id: Some(5001),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 10113,
                module_id: 1011,
                course_id,
                title: "HW 01 - Custom Allocator".into(),
                item_type: "Assignment".into(),
                position: 3,
                indent: 0,
                content_id: Some(1001),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 10121,
                module_id: 1012,
                course_id,
                title: "Week 4 Readings".into(),
                item_type: "Page".into(),
                position: 1,
                indent: 0,
                content_id: Some(10104),
                page_url: Some("week-4-readings".into()),
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 10122,
                module_id: 1012,
                course_id,
                title: "what-every-programmer-should-know-about-memory.pdf".into(),
                item_type: "File".into(),
                position: 2,
                indent: 1,
                content_id: Some(5002),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 10123,
                module_id: 1012,
                course_id,
                title: "Attention Is All You Need (arXiv)".into(),
                item_type: "ExternalUrl".into(),
                position: 3,
                indent: 1,
                content_id: None,
                page_url: None,
                external_url: Some(attention_url.into()),
                linked_resource_id: Some(attention_id),
            },
            UpsertModuleItem {
                id: 10124,
                module_id: 1012,
                course_id,
                title: "HW 02 - Virtual Memory Lab".into(),
                item_type: "Assignment".into(),
                position: 4,
                indent: 0,
                content_id: Some(1002),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 10125,
                module_id: 1012,
                course_id,
                title: "dataset_benchmarks.csv".into(),
                item_type: "File".into(),
                position: 5,
                indent: 1,
                content_id: Some(5003),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
        ],
    )?;

    // Assignment 1001: HW 01 - Custom Allocator (graded 95/100, rubric, allocator.c + report.pdf + Feedback.md + 2 comments)
    let hw1_name = "HW 01 - Custom Allocator";
    let hw1_prompt_rel = assignment_prompt_path(preset, tpl, course, Some(mod1), hw1_name);
    let hw1_snap_rel = assignment_snapshot_path(course_id, 1001);
    let hw1_desc_md = "Implement a 64-bit dynamic memory allocator (`mm_malloc`, `mm_free`, `mm_realloc`) in C using segregated free lists and immediate boundary-tag coalescing.\n\n\
### Deliverables\n\
1. `allocator.c` passing all correctness and stress traces with zero Valgrind errors.\n\
2. `report.pdf` documenting heap utilization, throughput measurements, and slab/page-table alignment trade-offs.\n";
    let hw1_rubric = vec![
        RubricCriterion {
            id: "crit_correctness".into(),
            description: "Memory Safety & Trace Correctness".into(),
            long_description: Some(
                "Zero leaks, overlaps, or alignment faults across all 12 benchmark traces.".into(),
            ),
            points: 50.0,
            ratings: vec![
                RubricRating {
                    id: "r_corr_full".into(),
                    description: "Full Marks".into(),
                    long_description: Some("Passes every trace cleanly".into()),
                    points: 50.0,
                },
                RubricRating {
                    id: "r_corr_partial".into(),
                    description: "Minor Edge Failures".into(),
                    long_description: None,
                    points: 35.0,
                },
            ],
            earned_points: None,
            earned_rating_id: None,
            comments: None,
        },
        RubricCriterion {
            id: "crit_util".into(),
            description: "Space Utilization & Throughput".into(),
            long_description: Some("Achieves >= 88% heap utilization and >= 15 Mops/sec.".into()),
            points: 30.0,
            ratings: vec![
                RubricRating {
                    id: "r_util_full".into(),
                    description: "Exceeds Target".into(),
                    long_description: None,
                    points: 30.0,
                },
                RubricRating {
                    id: "r_util_good".into(),
                    description: "Strong Performance".into(),
                    long_description: Some("Minor fragmentation on tiny blocks".into()),
                    points: 25.0,
                },
            ],
            earned_points: None,
            earned_rating_id: None,
            comments: None,
        },
        RubricCriterion {
            id: "crit_report".into(),
            description: "Design Report & Analysis".into(),
            long_description: Some(
                "Clear explanation of coalescing invariants and benchmark methodology.".into(),
            ),
            points: 20.0,
            ratings: vec![RubricRating {
                id: "r_rep_full".into(),
                description: "Thorough & Clear".into(),
                long_description: None,
                points: 20.0,
            }],
            earned_points: None,
            earned_rating_id: None,
            comments: None,
        },
    ];
    let hw1_rubric_json = serde_json::to_string(&hw1_rubric)?;
    let hw1_assessment_json = json!({
        "crit_correctness": { "rating_id": "r_corr_full", "points": 50.0, "comments": "All 12 traces passed on first run with zero Valgrind warnings." },
        "crit_util": { "rating_id": "r_util_good", "points": 25.0, "comments": "94% utilization overall; slight throughput dip on 16-byte realloc bursts." },
        "crit_report": { "rating_id": "r_rep_full", "points": 20.0, "comments": "Excellent benchmark tables and slab comparison." }
    })
    .to_string();

    write_md_with_frontmatter(
        vault_root,
        &hw1_prompt_rel,
        Frontmatter {
            locker_type: "assignment".into(),
            canvas_id: Some("1001".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/assignments/1001"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some(hw1_name.into()),
            ..Default::default()
        },
        &format!("# {hw1_name}\n\n{hw1_desc_md}"),
    )?;
    atomic_write_str(
        &vault_root.join(&hw1_snap_rel),
        &wrap_html_doc(hw1_name, "<article><h1>HW 01 - Custom Allocator</h1><p>Implement a 64-bit dynamic memory allocator in C using segregated free lists and immediate boundary-tag coalescing.</p></article>"),
    )?;
    db.upsert_assignment(&UpsertAssignment {
        id: 1001,
        course_id,
        name: hw1_name.into(),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/assignments/1001"
        )),
        due_at: Some(ctx.hw1_due_at.clone()),
        points_possible: Some(100.0),
        submission_types: vec!["online_upload".into()],
        rubric_json: Some(hw1_rubric_json),
        updated_at: Some(ctx.earlier_updated_at.clone()),
        local_md_path: Some(hw1_prompt_rel),
        snapshot_path: Some(hw1_snap_rel),
        description_md: Some(hw1_desc_md.into()),
    })?;

    // Student submission files for HW 01
    let alloc_c_rel =
        submission_attachment_path(preset, tpl, course, Some(mod1), hw1_name, "allocator.c");
    let alloc_c_src = r#"/* CS 101 — HW 01 Custom Segregated Free-List Allocator */
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#define ALIGNMENT 16
#define ALIGN(size) (((size) + (ALIGNMENT - 1)) & ~(ALIGNMENT - 1))
#define HEADER_SIZE sizeof(size_t)

typedef struct block_header {
    size_t size_and_flags;
    struct block_header *prev_free;
    struct block_header *next_free;
} block_header_t;

static inline size_t block_size(const block_header_t *blk) {
    return blk->size_and_flags & ~((size_t)0xF);
}

static inline int block_allocated(const block_header_t *blk) {
    return (int)(blk->size_and_flags & 0x1);
}

/* Immediate boundary-tag coalescing keeps external fragmentation minimal. */
block_header_t *coalesce_adjacent(block_header_t *blk, block_header_t *next) {
    if (next && !block_allocated(next)) {
        blk->size_and_flags = block_size(blk) + block_size(next);
    }
    return blk;
}
"#;
    let alloc_c_sha = atomic_write_str(&vault_root.join(&alloc_c_rel), alloc_c_src)?;

    let report_pdf_rel =
        submission_attachment_path(preset, tpl, course, Some(mod1), hw1_name, "report.pdf");
    let report_subtitle =
        format!("Maya Lin · CS 101 ({term_name}) · 16-Byte Aligned Segregated Allocator");
    let report_pdf_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: "CS 101 · HW 01 BENCHMARK REPORT",
        title: "HW 01 Allocator Benchmark Report",
        subtitle: &report_subtitle,
        sections: &[
            PdfSection {
                heading: "1. Design Overview & Coalescing Invariants",
                paragraphs: &[
                    "Our segregated free list and slab allocator virtual memory page table alignment strategy achieved 94 percent peak utilization with immediate boundary-tag coalescing across all twelve stress traces.",
                    "Free blocks are partitioned into 14 power-of-two size classes. Small allocations up to 128 bytes use dedicated fixed-size slab bins while larger payloads fall back to LIFO doubly linked free lists.",
                ],
                bullets: &[
                    "Header and footer boundary tags store block size in the upper 60 bits and allocation status in bit 0.",
                    "Immediate coalescing merges adjacent free blocks on every mm_free() call in O(1) time.",
                    "16-byte payload alignment guarantees safe SSE/AVX loads without unaligned traps.",
                ],
                code_block: None,
            },
            PdfSection {
                heading: "2. Benchmark Summary (12 Stress Traces)",
                paragraphs: &[
                    "Throughput and space utilization were measured on the course grading harness with -O2 optimization and verified leak-free under Valgrind.",
                ],
                bullets: &[
                    "Peak heap utilization: 94.1% (target >= 88.0%).",
                    "Sustained throughput: 18.4 Mops/sec across mixed malloc/free/realloc workloads.",
                    "Zero Valgrind invalid reads, leaks, or overlapping block assertions.",
                ],
                code_block: Some(
                    "Trace Class         Utilization   Throughput     Valgrind\n\
                     ---------------------------------------------------------\n\
                     amptjp-bal.rep            95.2%   19.1 Mops/s    0 errors\n\
                     binary2-bal.rep           92.8%   17.9 Mops/s    0 errors\n\
                     realloc-bal.rep           94.3%   18.2 Mops/s    0 errors",
                ),
            },
        ],
    });
    let report_pdf_sha = atomic_write_bytes(&vault_root.join(&report_pdf_rel), &report_pdf_bytes)?;

    let hw1_fb_rel = submission_feedback_path(preset, tpl, course, Some(mod1), hw1_name);
    let hw1_fb_md = format!(
        "# Feedback — HW 01 - Custom Allocator\n\n\
- **Score:** 95 / 100 (A)\n\
- **Submitted:** {}\n\n\
## Instructor & TA Comments\n\n\
- **Marcus Chen:** Clean segregated bin indexing and zero Valgrind warnings. Realloc in-place expansion could save an extra memcpy on 16-byte growth.\n\
- **Prof. Elena Vance:** Strong systems write-up — your slab allocator vs page-table comparison in `report.pdf` was especially clear.\n",
        ctx.hw1_submitted_at
    );
    write_md_with_frontmatter(
        vault_root,
        &hw1_fb_rel,
        Frontmatter {
            locker_type: "feedback".into(),
            canvas_id: Some("1001".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/assignments/1001/submissions/self"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some("HW 01 Feedback".into()),
            ..Default::default()
        },
        &hw1_fb_md,
    )?;

    db.upsert_submission(&UpsertSubmission {
        id: 8001,
        assignment_id: 1001,
        course_id,
        attempt: Some(1),
        workflow_state: Some("graded".into()),
        submission_type: Some("online_upload".into()),
        submitted_at: Some(ctx.hw1_submitted_at.clone()),
        graded_at: Some(ctx.hw1_graded_at.clone()),
        score: Some(95.0),
        grade: Some("A".into()),
        late: false,
        missing: false,
        body_html: None,
        body_md: None,
        submitted_url: None,
        rubric_assessment_json: Some(hw1_assessment_json),
        feedback_md_path: Some(hw1_fb_rel),
    })?;
    db.upsert_submission_attachment(&UpsertSubmissionAttachment {
        id: 8101,
        submission_id: 8001,
        assignment_id: 1001,
        course_id,
        display_name: "allocator.c".into(),
        filename: "allocator.c".into(),
        content_type: "text/x-c".into(),
        size_bytes: alloc_c_src.len() as i64,
        source_url: Some(format!("{DEMO_BASE_URL}/files/8101/download")),
        local_path: Some(alloc_c_rel),
        sha256: Some(alloc_c_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;
    db.upsert_submission_attachment(&UpsertSubmissionAttachment {
        id: 8102,
        submission_id: 8001,
        assignment_id: 1001,
        course_id,
        display_name: "report.pdf".into(),
        filename: "report.pdf".into(),
        content_type: "application/pdf".into(),
        size_bytes: report_pdf_bytes.len() as i64,
        source_url: Some(format!("{DEMO_BASE_URL}/files/8102/download")),
        local_path: Some(report_pdf_rel),
        sha256: Some(report_pdf_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;
    db.replace_submission_comments(
        8001,
        &[
            UpsertSubmissionComment {
                id: 8201,
                submission_id: 8001,
                author_name: "Marcus Chen".into(),
                author_id: Some(302),
                created_at: Some(ctx.hw1_graded_at.clone()),
                comment_text: "Clean segregated bin indexing and zero Valgrind warnings. Realloc in-place expansion could save an extra memcpy on 16-byte growth.".into(),
            },
            UpsertSubmissionComment {
                id: 8202,
                submission_id: 8001,
                author_name: "Prof. Elena Vance".into(),
                author_id: Some(301),
                created_at: Some(ctx.hw1_graded_at.clone()),
                comment_text: "Strong systems write-up — your slab allocator vs page-table comparison in report.pdf was especially clear.".into(),
            },
        ],
    )?;

    // Assignment 1002: HW 02 - Virtual Memory Lab (unsubmitted / upcoming)
    let hw2_name = "HW 02 - Virtual Memory Lab";
    let hw2_prompt_rel = assignment_prompt_path(preset, tpl, course, Some(mod2), hw2_name);
    let hw2_desc_md = "Implement a 4-level x86-64 page table walker and copy-on-write fork handler in our teaching kernel simulator.\n\n\
Submit `vm_walker.c` and a short benchmark comparison of TLB hit rates under 4 KiB vs 2 MiB huge pages.\n";
    write_md_with_frontmatter(
        vault_root,
        &hw2_prompt_rel,
        Frontmatter {
            locker_type: "assignment".into(),
            canvas_id: Some("1002".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/assignments/1002"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some(hw2_name.into()),
            ..Default::default()
        },
        &format!("# {hw2_name}\n\n{hw2_desc_md}"),
    )?;
    db.upsert_assignment(&UpsertAssignment {
        id: 1002,
        course_id,
        name: hw2_name.into(),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/assignments/1002"
        )),
        due_at: Some(ctx.hw2_due_at.clone()),
        points_possible: Some(100.0),
        submission_types: vec!["online_upload".into()],
        rubric_json: None,
        updated_at: Some(ctx.recent_updated_at.clone()),
        local_md_path: Some(hw2_prompt_rel),
        snapshot_path: None,
        description_md: Some(hw2_desc_md.into()),
    })?;
    db.upsert_submission(&UpsertSubmission {
        id: 8002,
        assignment_id: 1002,
        course_id,
        attempt: None,
        workflow_state: Some("unsubmitted".into()),
        submission_type: None,
        submitted_at: None,
        graded_at: None,
        score: None,
        grade: None,
        late: false,
        missing: false,
        body_html: None,
        body_md: None,
        submitted_url: None,
        rubric_assessment_json: None,
        feedback_md_path: None,
    })?;

    // Posts: Announcement 7001 & Discussion 7002 with nested replies
    let ann1_rel = announcement_path(
        preset,
        tpl,
        course,
        Some(&ctx.earlier_updated_at),
        "Welcome to CS 101 — Office Hours & Lab Setup",
    );
    let ann1_md = "Welcome to CS 101! Lab machines are provisioned in Gates 210, and office hours run Tue/Thu 3:00–5:00 PM.\n\nPlease review the Week 1 Overview page before Friday's recitation.";
    write_md_with_frontmatter(
        vault_root,
        &ann1_rel,
        Frontmatter {
            locker_type: "announcement".into(),
            canvas_id: Some("7001".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/discussion_topics/7001"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some("Welcome to CS 101 — Office Hours & Lab Setup".into()),
            author: Some("Prof. Elena Vance".into()),
            ..Default::default()
        },
        &format!("# Welcome to CS 101 — Office Hours & Lab Setup\n\n{ann1_md}\n"),
    )?;
    db.upsert_post(&UpsertPost {
        id: 7001,
        course_id,
        post_type: PostType::Announcement,
        title: "Welcome to CS 101 — Office Hours & Lab Setup".into(),
        author_name: Some("Prof. Elena Vance".into()),
        posted_at: Some(ctx.earlier_updated_at.clone()),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/discussion_topics/7001"
        )),
        body_markdown: Some(ann1_md.into()),
        local_md_path: Some(ann1_rel),
        snapshot_path: None,
        reply_count: 0,
    })?;

    let disc1_rel = discussion_path(preset, tpl, course, None, "Final Systems Project Ideas");
    let disc1_snap_rel = post_snapshot_path(course_id, 7002);
    let disc1_md = "Post your 1-paragraph proposal for the final systems project below and comment on at least one classmate's design.";
    write_md_with_frontmatter(
        vault_root,
        &disc1_rel,
        Frontmatter {
            locker_type: "discussion".into(),
            canvas_id: Some("7002".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/discussion_topics/7002"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some("Final Systems Project Ideas".into()),
            author: Some("Prof. Elena Vance".into()),
            ..Default::default()
        },
        &format!("# Final Systems Project Ideas\n\n{disc1_md}\n"),
    )?;
    atomic_write_str(
        &vault_root.join(&disc1_snap_rel),
        &wrap_html_doc("Final Systems Project Ideas", "<article><h1>Final Systems Project Ideas</h1><p>Post your 1-paragraph proposal for the final systems project below and comment on at least one classmate's design.</p></article>"),
    )?;
    db.upsert_post(&UpsertPost {
        id: 7002,
        course_id,
        post_type: PostType::Discussion,
        title: "Final Systems Project Ideas".into(),
        author_name: Some("Prof. Elena Vance".into()),
        posted_at: Some(ctx.recent_updated_at.clone()),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/discussion_topics/7002"
        )),
        body_markdown: Some(disc1_md.into()),
        local_md_path: Some(disc1_rel),
        snapshot_path: Some(disc1_snap_rel),
        reply_count: 3,
    })?;
    db.replace_post_replies(
        7002,
        &[
            UpsertPostReply {
                id: 7101,
                post_id: 7002,
                parent_reply_id: None,
                author_name: Some("Maya Lin".into()),
                created_at: Some(ctx.recent_updated_at.clone()),
                message_md: "I'd like to build an io_uring-inspired lock-free ring buffer with zero-copy page pinning and benchmark it against epoll.".into(),
            },
            UpsertPostReply {
                id: 7102,
                post_id: 7002,
                parent_reply_id: Some(7101),
                author_name: Some("Prof. Elena Vance".into()),
                created_at: Some(ctx.recent_updated_at.clone()),
                message_md: "Great scope, Maya! Make sure to measure p99 tail latency under contention, not just single-producer throughput.".into(),
            },
            UpsertPostReply {
                id: 7103,
                post_id: 7002,
                parent_reply_id: Some(7101),
                author_name: Some("Sam Patel".into()),
                created_at: Some(ctx.recent_updated_at.clone()),
                message_md: "Happy to share my cache-line padding microbenchmark harness if you want to test false sharing on the head/tail indices.".into(),
            },
        ],
    )?;

    // ------------------------------------------------------------------------
    // External Platforms Companion Strip (Course Overview)
    // ------------------------------------------------------------------------
    db.upsert_course_external_tool(&UpsertCourseExternalTool {
        id: "demo-tool-101-gradescope".into(),
        course_id,
        tool_id: Some("gs-45101".into()),
        label: "Gradescope".into(),
        platform_kind: ExternalPlatformKind::Gradescope,
        launch_url: Some("https://www.gradescope.com/courses/45101".into()),
        domain: Some("www.gradescope.com".into()),
        source: "canvas_tab".into(),
        raw_json: None,
    })?;
    db.upsert_course_external_tool(&UpsertCourseExternalTool {
        id: "demo-tool-101-panopto".into(),
        course_id,
        tool_id: Some("panopto-101".into()),
        label: "Panopto Lecture Capture".into(),
        platform_kind: ExternalPlatformKind::VideoStream,
        launch_url: Some(
            "https://pacifictech.hosted.panopto.com/Panopto/Pages/Sessions/List.aspx".into(),
        ),
        domain: Some("pacifictech.hosted.panopto.com".into()),
        source: "visible_nav_tool".into(),
        raw_json: None,
    })?;

    // ------------------------------------------------------------------------
    // Gradescope External Account, Course Link & Graded Submission on HW 01
    // ------------------------------------------------------------------------
    db.upsert_external_account(&UpsertExternalAccount {
        id: DEMO_GRADESCOPE_ACCOUNT_ID.into(),
        platform: "gradescope".into(),
        base_url: "https://www.gradescope.com".into(),
        display_name: "Gradescope (Demo)".into(),
        auth_method: "demo".into(),
        external_user_id: Some("4201".into()),
        user_name: Some("Maya Lin".into()),
        user_email: Some("maya.lin@pacifictech.edu".into()),
        metadata_json: None,
        last_verified_at: Some(ctx.synced_at.clone()),
    })?;
    db.upsert_external_course_link(&UpsertExternalCourseLink {
        id: DEMO_GRADESCOPE_COURSE_LINK_ID.into(),
        course_id: Some(course_id),
        external_account_id: DEMO_GRADESCOPE_ACCOUNT_ID.into(),
        platform: "gradescope".into(),
        external_course_id: "45101".into(),
        external_code: Some("CS 101".into()),
        external_name: "Intro to Systems".into(),
        external_term: Some(term_name.to_string()),
        match_confidence: "exact".into(),
        sync_enabled: true,
    })?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE external_course_links SET last_synced_at = ?1 WHERE id = ?2",
            rusqlite::params![ctx.synced_at, DEMO_GRADESCOPE_COURSE_LINK_ID],
        )?;
        Ok(())
    })?;

    let gs_graded_rel = external_submission_file_path(
        preset,
        tpl,
        course,
        Some(mod1),
        Some(hw1_name),
        Some(hw1_name),
        "gradescope",
        "Graded Copy.pdf",
    );
    let gs_orig_rel = external_submission_file_path(
        preset,
        tpl,
        course,
        Some(mod1),
        Some(hw1_name),
        Some(hw1_name),
        "gradescope",
        "Original.pdf",
    );
    let gs_fb_rel = external_submission_feedback_path(
        preset,
        tpl,
        course,
        Some(mod1),
        Some(hw1_name),
        Some(hw1_name),
        "gradescope",
    );

    let gs_subtitle =
        format!("Maya Lin · Gradescope Submission #992104 · Score: 95 / 100 · {term_name}");
    let gs_graded_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: "GRADESCOPE ANNOTATED COPY · CS 101",
        title: "HW 01 - Custom Allocator (Graded Copy)",
        subtitle: &gs_subtitle,
        sections: &[
            PdfSection {
                heading: "1. Rubric Summary (95 / 100)",
                paragraphs: &[
                    "All twelve memory-safety traces passed cleanly under Valgrind with zero leaks or boundary violations. Segregated bin lookup and immediate coalescing achieved 94.1% peak utilization.",
                ],
                bullets: &[
                    "[+50 / 50] Memory Safety & Trace Correctness — All 12 traces passed on first run.",
                    "[+25 / 30] Space Utilization & Throughput — 94.1% utilization; minor extra memcpy on 16-byte realloc bursts (-5 pts).",
                    "[+20 / 20] Design Report & Analysis — Clear coalescing invariants and benchmark methodology.",
                ],
                code_block: None,
            },
            PdfSection {
                heading: "2. Autograder & Regrade Notes",
                paragraphs: &[
                    "TA Marcus Chen confirmed the boundary-tag invariant proof on page 2 during regrade review and restored full marks on the design rubric.",
                ],
                bullets: &[
                    "test_segregated_bins: PASS (25 / 25)",
                    "test_boundary_coalescing: PASS (25 / 25)",
                    "test_realloc_in_place_growth: PARTIAL (25 / 30) — extra copy on 16B expansion",
                    "test_valgrind_zero_leaks: PASS (20 / 20)",
                ],
                code_block: None,
            },
        ],
    });
    let gs_graded_sha = atomic_write_bytes(&vault_root.join(&gs_graded_rel), &gs_graded_bytes)?;

    let gs_orig_subtitle = format!("Maya Lin · Original Upload · CS 101 ({term_name})");
    let gs_orig_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: "GRADESCOPE ORIGINAL SUBMISSION · CS 101",
        title: "HW 01 - Custom Allocator (Original Upload)",
        subtitle: &gs_orig_subtitle,
        sections: &[PdfSection {
            heading: "Submitted Design Write-Up",
            paragraphs: &[
                "Original student PDF uploaded to Gradescope alongside allocator.c, documenting 16-byte alignment, power-of-two segregated free lists, and O(1) immediate boundary-tag coalescing.",
            ],
            bullets: &[
                "14 segregated free-list classes with LIFO insertion on mm_free().",
                "Epilogue and prologue sentinel headers eliminate edge-case null checks.",
            ],
            code_block: None,
        }],
    });
    let gs_orig_sha = atomic_write_bytes(&vault_root.join(&gs_orig_rel), &gs_orig_bytes)?;

    let gs_fb_md = format!(
        "# Gradescope Feedback — {hw1_name}\n\n\
- **Score:** 95 / 100\n\
- **Submitted:** {}\n\
- **Platform:** Gradescope (Course #45101)\n\n\
## Rubric Breakdown\n\n\
- **Memory Safety & Trace Correctness:** +50 pts (all 12 traces clean under Valgrind)\n\
- **Space Utilization & Throughput:** +25 / 30 pts (94.1% utilization; minor memcpy overhead on 16-byte realloc growth)\n\
- **Design Report & Analysis:** +20 pts (clear coalescing invariant proofs)\n\n\
## Autograder Summary\n\n\
Passed 4/4 correctness suites; 95/100 total automated + manual score.\n",
        ctx.hw1_submitted_at
    );
    write_md_with_frontmatter(
        vault_root,
        &gs_fb_rel,
        Frontmatter {
            locker_type: "external_feedback".into(),
            canvas_id: Some("1001".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(
                "https://www.gradescope.com/courses/45101/assignments/8801/submissions/992104"
                    .into(),
            ),
            synced_at: ctx.synced_at.clone(),
            title: Some("HW 01 Gradescope Feedback".into()),
            ..Default::default()
        },
        &gs_fb_md,
    )?;

    let gs_rubric_json = json!({
        "items": [
            {
                "id": "gs-r1",
                "questionTitle": "Q1: Segregated Free-List Correctness",
                "description": "All 12 traces pass with zero Valgrind leaks or overlaps",
                "weight": 50.0,
                "applied": true
            },
            {
                "id": "gs-r2",
                "questionTitle": "Q2: Realloc In-Place Optimization",
                "description": "Extra memcpy when expanding 16-byte blocks in place",
                "weight": -5.0,
                "applied": true,
                "comment": "Check next free block size before allocating a new chunk."
            },
            {
                "id": "gs-r3",
                "questionTitle": "Q3: Benchmark & Design Report",
                "description": "Clear coalescing invariants and utilization analysis",
                "weight": 20.0,
                "applied": true
            }
        ],
        "comments": [
            "Clean segregated bin indexing and zero Valgrind warnings. Great benchmark methodology!"
        ]
    })
    .to_string();
    let gs_autograder_json = json!({
        "score": 95.0,
        "max_score": 100.0,
        "output": "Compiled allocator.c with -Wall -Wextra -O2 (0 warnings). Ran 12 stress traces.",
        "tests": [
            {
                "name": "test_segregated_bins",
                "score": 25.0,
                "max_score": 25.0,
                "status": "passed",
                "output": "All 14 power-of-two size classes balanced under random trace."
            },
            {
                "name": "test_boundary_coalescing",
                "score": 25.0,
                "max_score": 25.0,
                "status": "passed",
                "output": "Immediate coalescing verified across 4-way merge cases."
            },
            {
                "name": "test_realloc_in_place_growth",
                "score": 25.0,
                "max_score": 30.0,
                "status": "failed",
                "output": "Throughput 18.4 Mops/s (16B realloc triggered extra copy)."
            },
            {
                "name": "test_valgrind_zero_leaks",
                "score": 20.0,
                "max_score": 20.0,
                "status": "passed",
                "output": "0 bytes lost, 0 invalid reads/writes."
            }
        ]
    })
    .to_string();
    let gs_regrades_json = json!([
        {
            "id": "gs-regrade-1",
            "questionTitle": "Q3: Benchmark & Design Report",
            "status": "resolved",
            "studentComment": "Coalescing proof for adjacent free blocks is included in Section 1 of the report PDF.",
            "staffResponse": "Confirmed — full 20/20 awarded for the design report.",
            "createdAt": ctx.hw1_graded_at
        }
    ])
    .to_string();

    db.upsert_external_submission(&UpsertExternalSubmission {
        id: DEMO_GRADESCOPE_SUBMISSION_ID.into(),
        course_id: Some(course_id),
        assignment_id: Some(1001),
        external_course_link_id: Some(DEMO_GRADESCOPE_COURSE_LINK_ID.into()),
        platform: "gradescope".into(),
        external_assignment_id: Some("8801".into()),
        external_submission_id: Some("992104".into()),
        title: hw1_name.into(),
        source_url: Some(
            "https://www.gradescope.com/courses/45101/assignments/8801/submissions/992104".into(),
        ),
        status: Some("graded".into()),
        score: Some(95.0),
        max_score: Some(100.0),
        submitted_at: Some(ctx.hw1_submitted_at.clone()),
        rubric_json: Some(gs_rubric_json),
        autograder_json: Some(gs_autograder_json),
        regrades_json: Some(gs_regrades_json),
        feedback_md_path: Some(gs_fb_rel),
        synced_at: ctx.synced_at.clone(),
    })?;
    db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
        id: "demo-gs-file-cs101-hw1-graded".into(),
        external_submission_id: DEMO_GRADESCOPE_SUBMISSION_ID.into(),
        course_id: Some(course_id),
        file_role: "graded_pdf".into(),
        display_name: "Graded Copy.pdf".into(),
        filename: "Graded Copy.pdf".into(),
        content_type: "application/pdf".into(),
        size_bytes: gs_graded_bytes.len() as i64,
        source_url: Some(
            "https://www.gradescope.com/courses/45101/assignments/8801/submissions/992104.pdf"
                .into(),
        ),
        local_path: Some(gs_graded_rel),
        sha256: Some(gs_graded_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;
    db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
        id: "demo-gs-file-cs101-hw1-orig".into(),
        external_submission_id: DEMO_GRADESCOPE_SUBMISSION_ID.into(),
        course_id: Some(course_id),
        file_role: "original_pdf".into(),
        display_name: "Original.pdf".into(),
        filename: "Original.pdf".into(),
        content_type: "application/pdf".into(),
        size_bytes: gs_orig_bytes.len() as i64,
        source_url: Some(
            "https://www.gradescope.com/courses/45101/assignments/8801/submissions/992104/original.pdf"
                .into(),
        ),
        local_path: Some(gs_orig_rel),
        sha256: Some(gs_orig_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;

    // ------------------------------------------------------------------------
    // Seeded Study Notebook (Local Notebook Pack) on CS 101 via Smart Bundler
    // ------------------------------------------------------------------------
    let demo_pack_dir = vault_root
        .join(".locker")
        .join("notebook-packs")
        .join("cs-101-intro-to-systems-demo");
    if demo_pack_dir.exists() {
        let _ = fs::remove_dir_all(&demo_pack_dir);
    }
    fs::create_dir_all(&demo_pack_dir)?;
    let _ = db.delete_gemini_notebook(DEMO_NOTEBOOK_CS101_ID);

    let bundler = SmartNotebookBundler::new(db.clone(), vault_root);
    let bundle = bundler.materialize_export(&NotebookExportStartRequest {
        course_id,
        title: "CS 101 · Intro to Systems Study Pack".into(),
        delivery_mode: NotebookDeliveryMode::LocalPack,
        scope: NotebookScopeSelection::default(),
        recipe: NotebookContentRecipe::default(),
        plan_tier: Some(GeminiPlanTier::Free),
        overflow_strategy: None,
        local_target_dir: None,
    })?;
    if let Some(batch) = bundle.batches.first() {
        let stored_recipe = StoredNotebookRecipe {
            scope: batch.scope.clone(),
            recipe: batch.recipe.clone(),
            overflow_strategy: batch.overflow_strategy,
        };
        let scope_json = serde_json::to_string(&stored_recipe)?;
        db.insert_gemini_notebook(&GeminiNotebookRecord {
            id: DEMO_NOTEBOOK_CS101_ID.into(),
            course_id,
            gemini_account_id: None,
            delivery_mode: NotebookDeliveryMode::LocalPack,
            remote_notebook_name: None,
            remote_notebook_id: None,
            web_url: None,
            local_pack_path: None,
            title: batch.title.clone(),
            scope_kind: batch.scope.kind,
            scope_json,
            plan_tier: batch.plan_tier,
            source_count: 0,
            total_word_estimate: 0,
            status: "exporting".into(),
            last_exported_at: None,
            created_at: ctx.synced_at.clone(),
        })?;
        write_local_notebook_pack(
            db,
            vault_root,
            course_id,
            batch,
            Some(&demo_pack_dir),
            Some(DEMO_NOTEBOOK_CS101_ID),
        )?;
    }
    bundle.cleanup_staging();

    Ok(())
}

// ============================================================================
// Course 204: Active Term — PHIL 204: Epistemology & Logic (Active, Partial)
// ============================================================================

fn seed_phil204(
    vault_root: &Path,
    db: &Database,
    institution_id: &str,
    preset: crate::models::LayoutPreset,
    tpl: Option<&str>,
    ctx: &DemoTimeContext,
) -> LockerResult<()> {
    let course_id = 204;
    let term_name = ctx.active_term_name.as_str();
    let course = CoursePathInfo {
        term_name,
        course_code: "PHIL 204",
        course_name: "Epistemology & Logic",
        institution_name: Some(DEMO_DISPLAY_NAME),
        disambiguator: None,
    };
    let course_label = "PHIL 204 - Epistemology & Logic";
    let mod1 = ModulePathInfo {
        position: 1,
        name: "Skepticism & Knowledge",
    };

    let syl_rel = syllabus_path(preset, tpl, course);
    let syl_snap_rel = syllabus_snapshot_path(course_id);
    let syl_html = format!(
        r#"<article>
<h1>PHIL 204 — Epistemology &amp; Logic</h1>
<p><strong>Term:</strong> {term_name} &middot; <strong>Instructor:</strong> Dr. Julian Thorne</p>
<p>An inquiry into the nature, scope, and limits of human knowledge: Cartesian skepticism, Gettier counterexamples, foundationalism vs. coherentism, and formal modal logic.</p>
<p><em>Archive Note:</em> The Canvas Files tab is hidden in this course; Locker automatically recovered all readings from Modules and Canvas Pages.</p>
</article>"#
    );
    let syl_md = format!(
        "# PHIL 204 — Epistemology & Logic\n\n\
**Term:** {term_name} · **Instructor:** Dr. Julian Thorne\n\n\
An inquiry into the nature, scope, and limits of human knowledge: Cartesian skepticism, Gettier counterexamples, foundationalism vs. coherentism, and formal modal logic.\n\n\
> **Archive Note:** The Canvas Files tab is restricted in this course (HTTP 403); Locker automatically recovered the reading PDFs directly from Modules and Pages.\n"
    );
    write_md_with_frontmatter(
        vault_root,
        &syl_rel,
        Frontmatter {
            locker_type: "syllabus".into(),
            canvas_id: Some(course_id.to_string()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/assignments/syllabus"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some("PHIL 204 Syllabus".into()),
            ..Default::default()
        },
        &syl_md,
    )?;
    atomic_write_str(
        &vault_root.join(&syl_snap_rel),
        &wrap_html_doc("PHIL 204 Syllabus", &syl_html),
    )?;

    db.upsert_course(&UpsertCourse {
        id: course_id,
        institution_id: institution_id.to_string(),
        course_code: course.course_code.into(),
        name: course.course_name.into(),
        term_id: Some(ctx.active_term_id),
        term_name: course.term_name.into(),
        enrollment_state: EnrollmentState::Active,
        workflow_state: "available".into(),
        start_at: Some(ctx.active_start_at.clone()),
        end_at: Some(ctx.active_end_at.clone()),
        instructor_names: vec!["Dr. Julian Thorne".into()],
        syllabus_html: Some(syl_html),
        syllabus_md_path: Some(syl_rel),
        accent_hue: Some(285),
        selected_for_sync: true,
        sync_status: CourseSyncStatus::Partial,
        last_synced_at: Some(ctx.synced_at.clone()),
        raw_json: None,
    })?;

    // Hidden Files-tab recovery PDFs (discovered via html_link & module)
    let descartes_rel = file_path(
        preset,
        tpl,
        course,
        Some(mod1),
        None,
        "Descartes Meditations Excerpt.pdf",
    );
    let descartes_subtitle = format!("PHIL 204 Seminar Excerpt · Dr. Julian Thorne · {term_name}");
    let descartes_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: "PHIL 204 · PRIMARY TEXT EXCERPT · MODULE 01",
        title: "Meditations on First Philosophy (Meditations I & II)",
        subtitle: &descartes_subtitle,
        sections: &[
            PdfSection {
                heading: "1. Meditation I — The Method of Radical Doubt",
                paragraphs: &[
                    "Rene Descartes proposes to demolish every belief that admits even the slightest doubt in order to discover whether anything indubitable remains as a foundation for science.",
                    "Rather than testing opinions one by one, Descartes targets the foundational principles on which ordinary beliefs depend: sensory perception, waking experience, and even elementary arithmetic.",
                ],
                bullets: &[
                    "Sensory deception: senses occasionally mislead us about distant or tiny objects, so prudence forbids trusting them unconditionally.",
                    "The dreaming argument: vivid dreams lack an internal mark separating them from waking life, placing all sensory beliefs in doubt.",
                    "The evil demon hypothesis: suppose a malicious deceiver systematically distorts even mathematical reasoning.",
                ],
                code_block: None,
            },
            PdfSection {
                heading: "2. Meditation II — The Archimedian Point (Cogito ergo sum)",
                paragraphs: &[
                    "Even if an evil demon deceives me in every judgment about the external world, I must still exist in order to be deceived. Therefore the proposition 'I am, I exist' is necessarily true whenever it is conceived by the mind.",
                ],
                bullets: &[
                    "Cogito ergo sum establishes the mind's existence as an indubitable foundational belief.",
                    "Seminar question: how does Descartes move from immediate self-knowledge back to trust in clear and distinct perception?",
                ],
                code_block: None,
            },
        ],
    });
    let descartes_sha = atomic_write_bytes(&vault_root.join(&descartes_rel), &descartes_bytes)?;
    db.upsert_file(&UpsertFile {
        id: 9001,
        course_id,
        folder_path: None,
        display_name: "Descartes Meditations Excerpt.pdf".into(),
        filename: "Descartes Meditations Excerpt.pdf".into(),
        content_type: "application/pdf".into(),
        size_bytes: descartes_bytes.len() as i64,
        source_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/files/9001/download"
        )),
        canvas_updated_at: Some(ctx.earlier_updated_at.clone()),
        discovered_via: "html_link".into(),
        local_path: Some(descartes_rel.clone()),
        sha256: Some(descartes_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;

    let gettier_rel = file_path(
        preset,
        tpl,
        course,
        Some(mod1),
        None,
        "Gettier Problem (1963).pdf",
    );
    let gettier_subtitle = format!("Edmund Gettier (1963) · Seminar Reading · {term_name}");
    let gettier_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: "PHIL 204 · SEMINAR PAPER · ANALYSIS 23(6)",
        title: "Is Justified True Belief Knowledge?",
        subtitle: &gettier_subtitle,
        sections: &[
            PdfSection {
                heading: "1. The Classical Tripartite Analysis",
                paragraphs: &[
                    "Edmund Gettier's famous 1963 paper challenges the classical tripartite analysis of knowledge, according to which a subject S knows proposition P if and only if P is true, S believes P, and S is justified in believing P.",
                ],
                bullets: &[
                    "Premise A: A person can be justified in believing a proposition that is in fact false.",
                    "Premise B: Justification is closed under competent logical deduction (if S is justified in P and deduces Q from P, S is justified in Q).",
                ],
                code_block: None,
            },
            PdfSection {
                heading: "2. Counterexamples & Epistemic Luck",
                paragraphs: &[
                    "Gettier constructs two concise counterexamples demonstrating that epistemic luck defeats the classical tripartite analysis of knowledge even when all three conditions hold.",
                ],
                bullets: &[
                    "Case I (Ten Coins): Smith justifiably believes Jones will get the job and has ten coins, deducing the winner has ten coins — which turns out true only because Smith himself gets the job and happens to have ten coins.",
                    "Case II (Brown in Barcelona): Smith forms a justified disjunction from a false belief about Jones's car that happens to be true because Brown is unexpectedly in Barcelona.",
                ],
                code_block: None,
            },
        ],
    });
    let gettier_sha = atomic_write_bytes(&vault_root.join(&gettier_rel), &gettier_bytes)?;
    db.upsert_file(&UpsertFile {
        id: 9002,
        course_id,
        folder_path: None,
        display_name: "Gettier Problem (1963).pdf".into(),
        filename: "Gettier Problem (1963).pdf".into(),
        content_type: "application/pdf".into(),
        size_bytes: gettier_bytes.len() as i64,
        source_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/files/9002/download"
        )),
        canvas_updated_at: Some(ctx.recent_updated_at.clone()),
        discovered_via: "module".into(),
        local_path: Some(gettier_rel),
        sha256: Some(gettier_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;

    // Canvas Page referencing Descartes PDF
    let guide_page_id = "204:skepticism-reading-guide";
    let guide_md_rel = page_path(
        preset,
        tpl,
        course,
        Some(mod1),
        "Week 2 Reading Guide — Radical Doubt",
    );
    let guide_snap_rel = page_snapshot_path(course_id, "skepticism-reading-guide");
    let rel_desc = relative_md_link(&guide_md_rel, &descartes_rel);
    let guide_body_md = format!(
        "Read [Descartes Meditations Excerpt.pdf]({rel_desc}) carefully before Tuesday's seminar.\n\n\
Focus questions:\n\
1. Does the dreaming argument threaten mathematical truths, or only sensory beliefs?\n\
2. How does Descartes move from radical skepticism to the certainty of the *Cogito*?\n"
    );
    let guide_snap_html = format!(
        r#"<article>
<h1>Week 2 Reading Guide &mdash; Radical Doubt</h1>
<p>Read <a href="{}" data-locker-kind="file" data-locker-id="9001">Descartes Meditations Excerpt.pdf</a> carefully before Tuesday's seminar.</p>
<ol>
<li>Does the dreaming argument threaten mathematical truths, or only sensory beliefs?</li>
<li>How does Descartes move from radical skepticism to the certainty of the <em>Cogito</em>?</li>
</ol>
</article>"#,
        asset_url_for_relative_path(&descartes_rel)
    );
    write_md_with_frontmatter(
        vault_root,
        &guide_md_rel,
        Frontmatter {
            locker_type: "canvas_page".into(),
            canvas_id: Some("20402".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/pages/skepticism-reading-guide"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some("Week 2 Reading Guide — Radical Doubt".into()),
            ..Default::default()
        },
        &format!("# Week 2 Reading Guide — Radical Doubt\n\n{guide_body_md}"),
    )?;
    atomic_write_str(
        &vault_root.join(&guide_snap_rel),
        &wrap_html_doc("Week 2 Reading Guide — Radical Doubt", &guide_snap_html),
    )?;
    db.upsert_page(&UpsertPage {
        id: guide_page_id.into(),
        course_id,
        canvas_page_id: Some(20402),
        slug: "skepticism-reading-guide".into(),
        title: "Week 2 Reading Guide — Radical Doubt".into(),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/pages/skepticism-reading-guide"
        )),
        updated_at: Some(ctx.earlier_updated_at.clone()),
        local_md_path: Some(guide_md_rel),
        snapshot_path: Some(guide_snap_rel),
        body_markdown: Some(guide_body_md),
        is_front_page: true,
    })?;
    db.upsert_content_reference(&UpsertContentReference {
        course_id,
        source_kind: "page".into(),
        source_id: guide_page_id.into(),
        target_kind: "canvas_file".into(),
        target_id: "9001".into(),
        link_label: Some("Descartes Meditations Excerpt.pdf".into()),
    })?;

    // Modules for PHIL 204
    db.replace_course_modules(
        course_id,
        &[UpsertModule {
            id: 2041,
            course_id,
            name: mod1.name.into(),
            position: mod1.position,
            published: true,
        }],
        &[
            UpsertModuleItem {
                id: 20411,
                module_id: 2041,
                course_id,
                title: "Week 2 Reading Guide — Radical Doubt".into(),
                item_type: "Page".into(),
                position: 1,
                indent: 0,
                content_id: Some(20402),
                page_url: Some("skepticism-reading-guide".into()),
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 20412,
                module_id: 2041,
                course_id,
                title: "Descartes Meditations Excerpt.pdf".into(),
                item_type: "File".into(),
                position: 2,
                indent: 1,
                content_id: Some(9001),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 20413,
                module_id: 2041,
                course_id,
                title: "Gettier Problem (1963).pdf".into(),
                item_type: "File".into(),
                position: 3,
                indent: 1,
                content_id: Some(9002),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 20414,
                module_id: 2041,
                course_id,
                title: "Essay 1 - Skepticism & Knowledge".into(),
                item_type: "Assignment".into(),
                position: 4,
                indent: 0,
                content_id: Some(2001),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
        ],
    )?;

    // Assignment 2001: Essay 1 - Skepticism & Knowledge (online_text_entry, graded 92/100)
    let essay_name = "Essay 1 - Skepticism & Knowledge";
    let essay_prompt_rel = assignment_prompt_path(preset, tpl, course, Some(mod1), essay_name);
    let essay_desc_md = "Write an 800-word analytical essay evaluating whether reliabilism successfully resolves Gettier-style counterexamples to the Justified True Belief account of knowledge.";
    let essay_rubric = vec![
        RubricCriterion {
            id: "crit_thesis".into(),
            description: "Thesis Clarity & Argument Structure".into(),
            long_description: None,
            points: 50.0,
            ratings: vec![RubricRating {
                id: "r_thesis_strong".into(),
                description: "Compelling & Rigorous".into(),
                long_description: None,
                points: 46.0,
            }],
            earned_points: None,
            earned_rating_id: None,
            comments: None,
        },
        RubricCriterion {
            id: "crit_text".into(),
            description: "Engagement with Primary Texts".into(),
            long_description: None,
            points: 50.0,
            ratings: vec![RubricRating {
                id: "r_text_strong".into(),
                description: "Insightful Synthesis".into(),
                long_description: None,
                points: 46.0,
            }],
            earned_points: None,
            earned_rating_id: None,
            comments: None,
        },
    ];
    let essay_assessment_json = json!({
        "crit_thesis": { "rating_id": "r_thesis_strong", "points": 46.0, "comments": "Crisp distinction between epistemic luck and process reliability." },
        "crit_text": { "rating_id": "r_text_strong", "points": 46.0, "comments": "Well-chosen Fake Barn Country counterexample." }
    })
    .to_string();

    write_md_with_frontmatter(
        vault_root,
        &essay_prompt_rel,
        Frontmatter {
            locker_type: "assignment".into(),
            canvas_id: Some("2001".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/assignments/2001"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some(essay_name.into()),
            ..Default::default()
        },
        &format!("# {essay_name}\n\n{essay_desc_md}\n"),
    )?;
    db.upsert_assignment(&UpsertAssignment {
        id: 2001,
        course_id,
        name: essay_name.into(),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/assignments/2001"
        )),
        due_at: Some(ctx.essay_due_at.clone()),
        points_possible: Some(100.0),
        submission_types: vec!["online_text_entry".into()],
        rubric_json: Some(serde_json::to_string(&essay_rubric)?),
        updated_at: Some(ctx.earlier_updated_at.clone()),
        local_md_path: Some(essay_prompt_rel),
        snapshot_path: None,
        description_md: Some(essay_desc_md.into()),
    })?;

    let essay_body_html = "<p>While process reliabilism improves upon classical internalist justification by grounding knowledge in truth-conducive cognitive mechanisms, environmental luck cases such as Goldman's Fake Barn Country demonstrate that reliability alone is insufficient without a modal safety condition.</p><p>In particular, a belief formed via normal visual perception in a region saturated with barn facades remains accidentally true despite originating from a generally reliable perceptual process.</p>";
    let essay_body_md = "While process reliabilism improves upon classical internalist justification by grounding knowledge in truth-conducive cognitive mechanisms, environmental luck cases such as Goldman's Fake Barn Country demonstrate that reliability alone is insufficient without a modal safety condition.\n\nIn particular, a belief formed via normal visual perception in a region saturated with barn facades remains accidentally true despite originating from a generally reliable perceptual process.";
    let essay_fb_rel = submission_feedback_path(preset, tpl, course, Some(mod1), essay_name);
    write_md_with_frontmatter(
        vault_root,
        &essay_fb_rel,
        Frontmatter {
            locker_type: "feedback".into(),
            canvas_id: Some("2001".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: None,
            synced_at: ctx.synced_at.clone(),
            title: Some("Essay 1 Feedback".into()),
            ..Default::default()
        },
        &format!(
            "# Feedback — {essay_name}\n\n- **Score:** 92 / 100 (A-)\n\n## Submitted Essay\n\n{essay_body_md}\n\n## Instructor Comment\n\n- **Dr. Julian Thorne:** Lucid analysis of environmental luck and modal safety. Consider addressing virtue epistemology in your next paper.\n"
        ),
    )?;
    db.upsert_submission(&UpsertSubmission {
        id: 8003,
        assignment_id: 2001,
        course_id,
        attempt: Some(1),
        workflow_state: Some("graded".into()),
        submission_type: Some("online_text_entry".into()),
        submitted_at: Some(ctx.essay_submitted_at.clone()),
        graded_at: Some(ctx.essay_graded_at.clone()),
        score: Some(92.0),
        grade: Some("A-".into()),
        late: false,
        missing: false,
        body_html: Some(essay_body_html.into()),
        body_md: Some(essay_body_md.into()),
        submitted_url: None,
        rubric_assessment_json: Some(essay_assessment_json),
        feedback_md_path: Some(essay_fb_rel),
    })?;
    db.replace_submission_comments(
        8003,
        &[UpsertSubmissionComment {
            id: 8203,
            submission_id: 8003,
            author_name: "Dr. Julian Thorne".into(),
            author_id: Some(303),
            created_at: Some(ctx.essay_graded_at.clone()),
            comment_text: "Lucid analysis of environmental luck and modal safety. Consider addressing virtue epistemology in your next paper.".into(),
        }],
    )?;

    // Announcement & Discussion for PHIL 204
    let ann_rel = announcement_path(
        preset,
        tpl,
        course,
        Some(&ctx.earlier_updated_at),
        "Seminar Note: Reading Copies & Files Tab",
    );
    let ann_md = "All primary source excerpts are linked directly inside each weekly Reading Guide page so you can read them in context.";
    write_md_with_frontmatter(
        vault_root,
        &ann_rel,
        Frontmatter {
            locker_type: "announcement".into(),
            canvas_id: Some("7003".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: None,
            synced_at: ctx.synced_at.clone(),
            title: Some("Seminar Note: Reading Copies & Files Tab".into()),
            author: Some("Dr. Julian Thorne".into()),
            ..Default::default()
        },
        &format!("# Seminar Note: Reading Copies & Files Tab\n\n{ann_md}\n"),
    )?;
    db.upsert_post(&UpsertPost {
        id: 7003,
        course_id,
        post_type: PostType::Announcement,
        title: "Seminar Note: Reading Copies & Files Tab".into(),
        author_name: Some("Dr. Julian Thorne".into()),
        posted_at: Some(ctx.earlier_updated_at.clone()),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/discussion_topics/7003"
        )),
        body_markdown: Some(ann_md.into()),
        local_md_path: Some(ann_rel),
        snapshot_path: None,
        reply_count: 0,
    })?;

    let disc_rel = discussion_path(
        preset,
        tpl,
        course,
        None,
        "Is the Evil Demon Hypothesis Refutable?",
    );
    let disc_md = "Can external-world skepticism be answered without begging the question in favor of sensory reliability?";
    write_md_with_frontmatter(
        vault_root,
        &disc_rel,
        Frontmatter {
            locker_type: "discussion".into(),
            canvas_id: Some("7004".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: None,
            synced_at: ctx.synced_at.clone(),
            title: Some("Is the Evil Demon Hypothesis Refutable?".into()),
            author: Some("Dr. Julian Thorne".into()),
            ..Default::default()
        },
        &format!("# Is the Evil Demon Hypothesis Refutable?\n\n{disc_md}\n"),
    )?;
    db.upsert_post(&UpsertPost {
        id: 7004,
        course_id,
        post_type: PostType::Discussion,
        title: "Is the Evil Demon Hypothesis Refutable?".into(),
        author_name: Some("Dr. Julian Thorne".into()),
        posted_at: Some(ctx.recent_updated_at.clone()),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/discussion_topics/7004"
        )),
        body_markdown: Some(disc_md.into()),
        local_md_path: Some(disc_rel),
        snapshot_path: None,
        reply_count: 2,
    })?;
    db.replace_post_replies(
        7004,
        &[
            UpsertPostReply {
                id: 7104,
                post_id: 7004,
                parent_reply_id: None,
                author_name: Some("Maya Lin".into()),
                created_at: Some(ctx.recent_updated_at.clone()),
                message_md: "Moore's 'Here is one hand' shifts the burden of proof by arguing we are more certain of ordinary empirical claims than of skeptical premises.".into(),
            },
            UpsertPostReply {
                id: 7105,
                post_id: 7004,
                parent_reply_id: Some(7104),
                author_name: Some("Dr. Julian Thorne".into()),
                created_at: Some(ctx.recent_updated_at.clone()),
                message_md: "Precisely — and notice how Pryor's dogmatism develops Moore's insight into a theory of immediate perceptual justification.".into(),
            },
        ],
    )?;

    Ok(())
}

// ============================================================================
// Course 240: Concluded Past Term — MATH 240: Linear Algebra (Concluded, Synced)
// ============================================================================

fn seed_math240(
    vault_root: &Path,
    db: &Database,
    institution_id: &str,
    preset: crate::models::LayoutPreset,
    tpl: Option<&str>,
    ctx: &DemoTimeContext,
) -> LockerResult<()> {
    let course_id = 240;
    let term_name = ctx.past_term_name.as_str();
    let course = CoursePathInfo {
        term_name,
        course_code: "MATH 240",
        course_name: "Linear Algebra",
        institution_name: Some(DEMO_DISPLAY_NAME),
        disambiguator: None,
    };
    let course_label = "MATH 240 - Linear Algebra";
    let mod1 = ModulePathInfo {
        position: 1,
        name: "Eigenvalues & Spectral Decomposition",
    };

    let syl_rel = syllabus_path(preset, tpl, course);
    let syl_snap_rel = syllabus_snapshot_path(course_id);
    let syl_html = format!(
        r#"<article>
<h1>MATH 240 — Linear Algebra</h1>
<p><strong>Term:</strong> {term_name} (Concluded) &middot; <strong>Instructor:</strong> Prof. Priya Nair</p>
<p>Vector spaces, linear transformations, orthogonality, eigenvalues and eigenvectors, the Spectral Theorem, and Singular Value Decomposition (SVD).</p>
</article>"#
    );
    let syl_md = format!(
        "# MATH 240 — Linear Algebra\n\n\
**Term:** {term_name} (Concluded) · **Instructor:** Prof. Priya Nair\n\n\
Vector spaces, linear transformations, orthogonality, eigenvalues and eigenvectors, the Spectral Theorem, and Singular Value Decomposition (SVD).\n"
    );
    write_md_with_frontmatter(
        vault_root,
        &syl_rel,
        Frontmatter {
            locker_type: "syllabus".into(),
            canvas_id: Some(course_id.to_string()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/assignments/syllabus"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some("MATH 240 Syllabus".into()),
            ..Default::default()
        },
        &syl_md,
    )?;
    atomic_write_str(
        &vault_root.join(&syl_snap_rel),
        &wrap_html_doc("MATH 240 Syllabus", &syl_html),
    )?;

    db.upsert_course(&UpsertCourse {
        id: course_id,
        institution_id: institution_id.to_string(),
        course_code: course.course_code.into(),
        name: course.course_name.into(),
        term_id: Some(ctx.past_term_id),
        term_name: course.term_name.into(),
        enrollment_state: EnrollmentState::Completed,
        workflow_state: "completed".into(),
        start_at: Some(ctx.past_start_at.clone()),
        end_at: Some(ctx.past_end_at.clone()),
        instructor_names: vec!["Prof. Priya Nair".into()],
        syllabus_html: Some(syl_html),
        syllabus_md_path: Some(syl_rel),
        accent_hue: Some(165),
        selected_for_sync: true,
        sync_status: CourseSyncStatus::Synced,
        last_synced_at: Some(ctx.past_synced_at.clone()),
        raw_json: None,
    })?;

    // Canvas PDF: Eigenvalues Reference Sheet.pdf
    let eigen_rel = file_path(
        preset,
        tpl,
        course,
        Some(mod1),
        Some("Reference"),
        "Eigenvalues Reference Sheet.pdf",
    );
    let eigen_subtitle = format!("Prof. Priya Nair · MATH 240 ({term_name}) · Exam Formula Guide");
    let eigen_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: "MATH 240 · LINEAR ALGEBRA · REFERENCE SHEET",
        title: "Eigenvalues, Spectral Theorem & Singular Value Decomposition",
        subtitle: &eigen_subtitle,
        sections: &[
            PdfSection {
                heading: "1. Characteristic Polynomial & Eigenvalues",
                paragraphs: &[
                    "A nonzero vector v is an eigenvector of square matrix A with eigenvalue lambda when A v = lambda v. All eigenvalues are roots of the characteristic polynomial det(A - lambda I) = 0.",
                ],
                bullets: &[
                    "The trace tr(A) equals the sum of eigenvalues (counted with algebraic multiplicity).",
                    "The determinant det(A) equals the product of all eigenvalues.",
                ],
                code_block: Some(
                    "Characteristic Equation: det(A - lambda * I) = 0\n\
                     Spectral Decomposition (A = A^T): A = Q * Lambda * Q^T, where Q^T * Q = I",
                ),
            },
            PdfSection {
                heading: "2. Spectral Theorem & Singular Value Decomposition",
                paragraphs: &[
                    "The spectral theorem for symmetric matrices guarantees real eigenvalues and an orthonormal eigenbasis Q. For any rectangular m x n matrix, singular value decomposition factors A into orthogonal rotations and non-negative singular values.",
                ],
                bullets: &[
                    "Orthogonal projections satisfy P^2 = P and P^T = P, projecting onto Col(A) via Q Q^T.",
                    "Truncating A = U * Sigma * V^T to its top k singular values gives the optimal rank-k Frobenius approximation (Eckart-Young Theorem).",
                ],
                code_block: None,
            },
        ],
    });
    let eigen_sha = atomic_write_bytes(&vault_root.join(&eigen_rel), &eigen_bytes)?;
    db.upsert_file(&UpsertFile {
        id: 5240,
        course_id,
        folder_path: Some("Reference".into()),
        display_name: "Eigenvalues Reference Sheet.pdf".into(),
        filename: "Eigenvalues Reference Sheet.pdf".into(),
        content_type: "application/pdf".into(),
        size_bytes: eigen_bytes.len() as i64,
        source_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/files/5240/download"
        )),
        canvas_updated_at: Some(ctx.past_due_at.clone()),
        discovered_via: "files_api".into(),
        local_path: Some(eigen_rel.clone()),
        sha256: Some(eigen_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;

    // Page: Spectral Theorem Summary
    let spec_page_id = "240:spectral-theorem-notes";
    let spec_md_rel = page_path(preset, tpl, course, Some(mod1), "Spectral Theorem Summary");
    let spec_snap_rel = page_snapshot_path(course_id, "spectral-theorem-notes");
    let rel_eigen = relative_md_link(&spec_md_rel, &eigen_rel);
    let spec_body_md = format!(
        "Every real symmetric matrix `A = Aᵀ` is orthogonally diagonalizable: `A = Q Λ Qᵀ`.\n\n\
Download the condensed formula guide: [Eigenvalues Reference Sheet.pdf]({rel_eigen}).\n"
    );
    let spec_snap_html = format!(
        r#"<article>
<h1>Spectral Theorem Summary</h1>
<p>Every real symmetric matrix <code>A = Aᵀ</code> is orthogonally diagonalizable: <code>A = Q &Lambda; Qᵀ</code>.</p>
<p>Download the condensed formula guide: <a href="{}" data-locker-kind="file" data-locker-id="5240">Eigenvalues Reference Sheet.pdf</a>.</p>
</article>"#,
        asset_url_for_relative_path(&eigen_rel)
    );
    write_md_with_frontmatter(
        vault_root,
        &spec_md_rel,
        Frontmatter {
            locker_type: "canvas_page".into(),
            canvas_id: Some("24001".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/pages/spectral-theorem-notes"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some("Spectral Theorem Summary".into()),
            ..Default::default()
        },
        &format!("# Spectral Theorem Summary\n\n{spec_body_md}"),
    )?;
    atomic_write_str(
        &vault_root.join(&spec_snap_rel),
        &wrap_html_doc("Spectral Theorem Summary", &spec_snap_html),
    )?;
    db.upsert_page(&UpsertPage {
        id: spec_page_id.into(),
        course_id,
        canvas_page_id: Some(24001),
        slug: "spectral-theorem-notes".into(),
        title: "Spectral Theorem Summary".into(),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/pages/spectral-theorem-notes"
        )),
        updated_at: Some(ctx.past_due_at.clone()),
        local_md_path: Some(spec_md_rel),
        snapshot_path: Some(spec_snap_rel),
        body_markdown: Some(spec_body_md),
        is_front_page: true,
    })?;
    db.upsert_content_reference(&UpsertContentReference {
        course_id,
        source_kind: "page".into(),
        source_id: spec_page_id.into(),
        target_kind: "canvas_file".into(),
        target_id: "5240".into(),
        link_label: Some("Eigenvalues Reference Sheet.pdf".into()),
    })?;

    // Modules for MATH 240
    db.replace_course_modules(
        course_id,
        &[UpsertModule {
            id: 2401,
            course_id,
            name: mod1.name.into(),
            position: mod1.position,
            published: true,
        }],
        &[
            UpsertModuleItem {
                id: 24011,
                module_id: 2401,
                course_id,
                title: "Spectral Theorem Summary".into(),
                item_type: "Page".into(),
                position: 1,
                indent: 0,
                content_id: Some(24001),
                page_url: Some("spectral-theorem-notes".into()),
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 24012,
                module_id: 2401,
                course_id,
                title: "Eigenvalues Reference Sheet.pdf".into(),
                item_type: "File".into(),
                position: 2,
                indent: 1,
                content_id: Some(5240),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 24013,
                module_id: 2401,
                course_id,
                title: "Problem Set 5".into(),
                item_type: "Assignment".into(),
                position: 3,
                indent: 0,
                content_id: Some(2401),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
        ],
    )?;

    // Assignment 2401: Problem Set 5 (graded 98/100, pset5.pdf on disk)
    let pset_name = "Problem Set 5";
    let pset_prompt_rel = assignment_prompt_path(preset, tpl, course, Some(mod1), pset_name);
    let pset_desc_md = "Prove the Spectral Theorem for real symmetric 3x3 matrices and compute the reduced Singular Value Decomposition (SVD) of the given data matrix.";
    write_md_with_frontmatter(
        vault_root,
        &pset_prompt_rel,
        Frontmatter {
            locker_type: "assignment".into(),
            canvas_id: Some("2401".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{course_id}/assignments/2401"
            )),
            synced_at: ctx.synced_at.clone(),
            title: Some(pset_name.into()),
            ..Default::default()
        },
        &format!("# {pset_name}\n\n{pset_desc_md}\n"),
    )?;
    db.upsert_assignment(&UpsertAssignment {
        id: 2401,
        course_id,
        name: pset_name.into(),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/assignments/2401"
        )),
        due_at: Some(ctx.past_due_at.clone()),
        points_possible: Some(100.0),
        submission_types: vec!["online_upload".into()],
        rubric_json: None,
        updated_at: Some(ctx.past_due_at.clone()),
        local_md_path: Some(pset_prompt_rel),
        snapshot_path: None,
        description_md: Some(pset_desc_md.into()),
    })?;

    let pset5_pdf_rel =
        submission_attachment_path(preset, tpl, course, Some(mod1), pset_name, "pset5.pdf");
    let pset5_subtitle = format!("Maya Lin · MATH 240 ({term_name}) · Score: 98 / 100");
    let pset5_pdf_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: "MATH 240 · PROBLEM SET 5 SOLUTIONS",
        title: "Spectral Diagonalization & Reduced SVD Proofs",
        subtitle: &pset5_subtitle,
        sections: &[
            PdfSection {
                heading: "Problem 1 — Orthogonal Diagonalization of Symmetric Matrices",
                paragraphs: &[
                    "MATH 240 Problem Set 5 Solutions by Maya Lin. For any real symmetric 3x3 matrix A = A^T, eigenvectors corresponding to distinct eigenvalues are mutually orthogonal, and Gram-Schmidt orthonormal basis construction handles repeated eigenspaces.",
                ],
                bullets: &[
                    "Verified real eigenvalues lambda_1 = 6, lambda_2 = 3, lambda_3 = 1.",
                    "Constructed orthogonal matrix Q satisfying Q^T Q = I and A = Q Lambda Q^T.",
                ],
                code_block: None,
            },
            PdfSection {
                heading: "Problem 2 — Reduced SVD & Rank-2 Approximation Error Bounds",
                paragraphs: &[
                    "Computing the reduced SVD A = U_r Sigma_r V_r^T yields singular values sigma_1 = 9.4, sigma_2 = 4.1, sigma_3 = 0.7. By the Eckart-Young theorem, the reduced SVD rank-2 approximation error bounds are ||A - A_2||_2 = 0.7 and ||A - A_2||_F = 0.7.",
                ],
                bullets: &[
                    "Retained 98.9% of total matrix energy in the rank-2 approximation.",
                ],
                code_block: None,
            },
        ],
    });
    let pset5_sha = atomic_write_bytes(&vault_root.join(&pset5_pdf_rel), &pset5_pdf_bytes)?;
    let pset5_fb_rel = submission_feedback_path(preset, tpl, course, Some(mod1), pset_name);
    write_md_with_frontmatter(
        vault_root,
        &pset5_fb_rel,
        Frontmatter {
            locker_type: "feedback".into(),
            canvas_id: Some("2401".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: None,
            synced_at: ctx.synced_at.clone(),
            title: Some("Problem Set 5 Feedback".into()),
            ..Default::default()
        },
        "# Feedback — Problem Set 5\n\n- **Score:** 98 / 100 (A+)\n\n- **Prof. Priya Nair:** Crisp, publication-ready Gram-Schmidt and Eckart-Young SVD proofs!\n",
    )?;
    db.upsert_submission(&UpsertSubmission {
        id: 8004,
        assignment_id: 2401,
        course_id,
        attempt: Some(1),
        workflow_state: Some("graded".into()),
        submission_type: Some("online_upload".into()),
        submitted_at: Some(ctx.past_submitted_at.clone()),
        graded_at: Some(ctx.past_graded_at.clone()),
        score: Some(98.0),
        grade: Some("A+".into()),
        late: false,
        missing: false,
        body_html: None,
        body_md: None,
        submitted_url: None,
        rubric_assessment_json: None,
        feedback_md_path: Some(pset5_fb_rel),
    })?;
    db.upsert_submission_attachment(&UpsertSubmissionAttachment {
        id: 8240,
        submission_id: 8004,
        assignment_id: 2401,
        course_id,
        display_name: "pset5.pdf".into(),
        filename: "pset5.pdf".into(),
        content_type: "application/pdf".into(),
        size_bytes: pset5_pdf_bytes.len() as i64,
        source_url: Some(format!("{DEMO_BASE_URL}/files/8240/download")),
        local_path: Some(pset5_pdf_rel),
        sha256: Some(pset5_sha),
        download_status: "downloaded".into(),
        error_message: None,
    })?;
    db.replace_submission_comments(
        8004,
        &[UpsertSubmissionComment {
            id: 8241,
            submission_id: 8004,
            author_name: "Prof. Priya Nair".into(),
            author_id: Some(304),
            created_at: Some(ctx.past_graded_at.clone()),
            comment_text: "Crisp, publication-ready Gram-Schmidt and Eckart-Young SVD proofs!"
                .into(),
        }],
    )?;

    // Announcement for MATH 240
    let ann_rel = announcement_path(
        preset,
        tpl,
        course,
        Some(&ctx.past_post_at),
        "Final Grades Posted & Archive Notice",
    );
    let ann_md = "Final grades have been posted. This Canvas shell is now concluded — keep your local archive of reference sheets and problem sets for future ML and systems courses!";
    write_md_with_frontmatter(
        vault_root,
        &ann_rel,
        Frontmatter {
            locker_type: "announcement".into(),
            canvas_id: Some("7005".into()),
            course: course_label.into(),
            term: course.term_name.into(),
            source_url: None,
            synced_at: ctx.synced_at.clone(),
            title: Some("Final Grades Posted & Archive Notice".into()),
            author: Some("Prof. Priya Nair".into()),
            ..Default::default()
        },
        &format!("# Final Grades Posted & Archive Notice\n\n{ann_md}\n"),
    )?;
    db.upsert_post(&UpsertPost {
        id: 7005,
        course_id,
        post_type: PostType::Announcement,
        title: "Final Grades Posted & Archive Notice".into(),
        author_name: Some("Prof. Priya Nair".into()),
        posted_at: Some(ctx.past_post_at.clone()),
        html_url: Some(format!(
            "{DEMO_BASE_URL}/courses/{course_id}/discussion_topics/7005"
        )),
        body_markdown: Some(ann_md.into()),
        local_md_path: Some(ann_rel),
        snapshot_path: None,
        reply_count: 0,
    })?;

    Ok(())
}

// ============================================================================
// Incremental Demo Remote Course Catalog (Post-Initial-Sync "Add Courses")
// ============================================================================

struct DemoCatalogSpec {
    canvas_course_id: i64,
    course_code: &'static str,
    name: &'static str,
    is_active_term: bool,
    enrollment_state: EnrollmentState,
    workflow_state: &'static str,
    instructor: &'static str,
}

const DEMO_REMOTE_CATALOG: &[DemoCatalogSpec] = &[
    DemoCatalogSpec {
        canvas_course_id: 101,
        course_code: "CS 101",
        name: "Intro to Systems",
        is_active_term: true,
        enrollment_state: EnrollmentState::Active,
        workflow_state: "available",
        instructor: "Prof. Elena Vance",
    },
    DemoCatalogSpec {
        canvas_course_id: 204,
        course_code: "PHIL 204",
        name: "Epistemology & Logic",
        is_active_term: true,
        enrollment_state: EnrollmentState::Active,
        workflow_state: "available",
        instructor: "Dr. Julian Thorne",
    },
    DemoCatalogSpec {
        canvas_course_id: 240,
        course_code: "MATH 240",
        name: "Linear Algebra",
        is_active_term: false,
        enrollment_state: EnrollmentState::Completed,
        workflow_state: "completed",
        instructor: "Prof. Priya Nair",
    },
    DemoCatalogSpec {
        canvas_course_id: 220,
        course_code: "CS 220",
        name: "Distributed Systems",
        is_active_term: true,
        enrollment_state: EnrollmentState::Active,
        workflow_state: "available",
        instructor: "Prof. Devon Brooks",
    },
    DemoCatalogSpec {
        canvas_course_id: 105,
        course_code: "ECON 105",
        name: "Macroeconomics",
        is_active_term: false,
        enrollment_state: EnrollmentState::Completed,
        workflow_state: "completed",
        instructor: "Dr. Hannah Sato",
    },
];

/// Lists the deterministic Demo Vault remote course catalog (including already-synced courses
/// plus unsynced courses available to add via "Add Courses").
pub fn list_demo_remote_courses(
    db: &Database,
    account_id: &str,
) -> LockerResult<Vec<RemoteCourseSummary>> {
    let ctx = DemoTimeContext::now();
    let local_by_canvas_id: HashMap<i64, CourseSummary> = db
        .list_courses_for_institution(account_id)?
        .into_iter()
        .map(|c| (c.canvas_course_id, c))
        .collect();

    Ok(DEMO_REMOTE_CATALOG
        .iter()
        .map(|spec| {
            let local = local_by_canvas_id.get(&spec.canvas_course_id);
            let already_added = local.is_some();
            let already_synced = local
                .map(|l| {
                    matches!(
                        l.sync_status,
                        CourseSyncStatus::Synced | CourseSyncStatus::Partial
                    )
                })
                .unwrap_or(false);
            let is_active_demo = spec.enrollment_state == EnrollmentState::Active
                && !spec.workflow_state.eq_ignore_ascii_case("completed");
            let (term_id, term_name, start_at, end_at) = if spec.is_active_term {
                (
                    ctx.active_term_id,
                    ctx.active_term_name.clone(),
                    ctx.active_start_at.clone(),
                    ctx.active_end_at.clone(),
                )
            } else {
                (
                    ctx.past_term_id,
                    ctx.past_term_name.clone(),
                    ctx.past_start_at.clone(),
                    ctx.past_end_at.clone(),
                )
            };
            RemoteCourseSummary {
                id: spec.canvas_course_id,
                account_id: account_id.to_string(),
                local_course_id: local.map(|l| l.id),
                course_code: spec.course_code.to_string(),
                name: spec.name.to_string(),
                term_id: Some(term_id),
                term_name,
                term_start_at: Some(start_at.clone()),
                term_end_at: Some(end_at.clone()),
                enrollment_state: spec.enrollment_state,
                workflow_state: spec.workflow_state.to_string(),
                start_at: Some(start_at),
                end_at: Some(end_at),
                instructor_names: vec![spec.instructor.to_string()],
                access_restricted: false,
                already_added,
                already_synced,
                sync_status: local.map(|l| l.sync_status),
                last_synced_at: local.and_then(|l| l.last_synced_at.clone()),
                activity_status: if is_active_demo {
                    crate::models::CourseActivityStatus::ActiveToday
                } else {
                    crate::models::CourseActivityStatus::Archived
                },
                activity_reason: Some(if is_active_demo {
                    "Active demo course".to_string()
                } else {
                    "Concluded on Canvas".to_string()
                }),
            }
        })
        .collect())
}

/// Seeds a single course from the offline Demo Vault catalog and reindexes it in FTS5,
/// returning `(local_course_id, files_count)`.
pub fn seed_demo_course_with_stats(
    vault_root: &Path,
    db: &Database,
    account_id: &str,
    remote_course_id: i64,
) -> LockerResult<(i64, u64)> {
    let settings = db.get_vault_settings()?;
    let preset = settings.layout_preset;
    let tpl = Some(settings.layout_template.as_str());
    let now = Utc::now().to_rfc3339();
    let (local_id, _, files) = seed_single_demo_course_inner(
        vault_root,
        db,
        account_id,
        preset,
        tpl,
        remote_course_id,
        &now,
    )?;
    Ok((local_id, files))
}

/// Seeds a single course from the offline Demo Vault catalog and reindexes it in FTS5,
/// returning its local `courses.id`.
pub fn seed_demo_course(
    vault_root: &Path,
    db: &Database,
    account_id: &str,
    remote_course_id: i64,
) -> LockerResult<i64> {
    Ok(seed_demo_course_with_stats(vault_root, db, account_id, remote_course_id)?.0)
}

fn seed_single_demo_course_inner(
    vault_root: &Path,
    db: &Database,
    account_id: &str,
    preset: crate::models::LayoutPreset,
    tpl: Option<&str>,
    cid: i64,
    now: &str,
) -> LockerResult<(i64, String, u64)> {
    let ctx = DemoTimeContext::now();
    let (local_id, course_name, added_files) = match cid {
        101 => {
            seed_cs101(vault_root, db, account_id, preset, tpl, &ctx)?;
            (101, "Intro to Systems".to_string(), 3u64)
        }
        204 => {
            seed_phil204(vault_root, db, account_id, preset, tpl, &ctx)?;
            (204, "Epistemology & Logic".to_string(), 2u64)
        }
        240 => {
            seed_math240(vault_root, db, account_id, preset, tpl, &ctx)?;
            (240, "Linear Algebra".to_string(), 1u64)
        }
        220 => {
            let lid = seed_extra_demo_course(
                vault_root,
                db,
                account_id,
                preset,
                tpl,
                220,
                "CS 220",
                "Distributed Systems",
                ctx.active_term_id,
                &ctx.active_term_name,
                EnrollmentState::Active,
                "available",
                &ctx.active_start_at,
                &ctx.active_end_at,
                "Prof. Devon Brooks",
                "Raft Consensus & Replication Notes.pdf",
                "Raft Consensus, Replication & Linearizability",
                "CS 220 Distributed Systems notes covering Raft leader election, replicated state machines, Lamport clocks, and linearizability.",
                &[
                    "Leader election uses randomized timeouts and term numbers to prevent split votes.",
                    "Log Matching Property guarantees committed entries are identical across a quorum of replicas.",
                    "Linearizability provides real-time total ordering of reads and writes across distributed clients.",
                ],
                now,
            )?;
            (lid, "Distributed Systems".to_string(), 1u64)
        }
        105 => {
            let lid = seed_extra_demo_course(
                vault_root,
                db,
                account_id,
                preset,
                tpl,
                105,
                "ECON 105",
                "Macroeconomics",
                ctx.past_term_id,
                &ctx.past_term_name,
                EnrollmentState::Completed,
                "completed",
                &ctx.past_start_at,
                &ctx.past_end_at,
                "Dr. Hannah Sato",
                "Monetary Policy & GDP Review.pdf",
                "Monetary Policy, Inflation & Fiscal Multipliers",
                "ECON 105 Macroeconomics summary covering aggregate demand, central bank open-market operations, inflation dynamics, and fiscal multipliers.",
                &[
                    "Open-market bond purchases expand bank reserves and lower short-term nominal interest rates.",
                    "Expectations-augmented Phillips curves relate unemployment gaps to inflation persistence.",
                    "Fiscal multipliers depend on marginal propensity to consume and zero-lower-bound constraints.",
                ],
                now,
            )?;
            (lid, "Macroeconomics".to_string(), 1u64)
        }
        other => {
            return Err(LockerError::invalid_input(format!(
                "Demo course `{other}` is not in the offline Demo catalog"
            )));
        }
    };

    reindex_course(db, vault_root, local_id)?;
    Ok((local_id, course_name, added_files))
}

#[allow(clippy::too_many_arguments)]
fn seed_extra_demo_course(
    vault_root: &Path,
    db: &Database,
    institution_id: &str,
    preset: crate::models::LayoutPreset,
    tpl: Option<&str>,
    canvas_course_id: i64,
    course_code: &str,
    course_name: &str,
    term_id: i64,
    term_name: &str,
    enrollment_state: EnrollmentState,
    workflow_state: &str,
    start_at: &str,
    end_at: &str,
    instructor: &str,
    pdf_filename: &str,
    pdf_title: &str,
    pdf_text: &str,
    pdf_bullets: &[&str],
    synced_at: &str,
) -> LockerResult<i64> {
    let local_course_id = db.resolve_or_allocate_course_id(institution_id, canvas_course_id)?;
    let course = CoursePathInfo {
        term_name,
        course_code,
        course_name,
        institution_name: Some(DEMO_DISPLAY_NAME),
        disambiguator: None,
    };
    let course_label = format!("{course_code} - {course_name}");
    let mod1 = ModulePathInfo {
        position: 1,
        name: "Core Foundations",
    };

    let syl_rel = syllabus_path(preset, tpl, course);
    let syl_snap_rel = syllabus_snapshot_path(local_course_id);
    let syl_html = format!(
        "<article><h1>{course_code} &mdash; {course_name}</h1><p><strong>Term:</strong> {term_name} &middot; <strong>Instructor:</strong> {instructor}</p><p>{pdf_text}</p></article>"
    );
    let syl_md = format!(
        "# {course_code} — {course_name}\n\n**Term:** {term_name} · **Instructor:** {instructor}\n\n{pdf_text}\n"
    );
    write_md_with_frontmatter(
        vault_root,
        &syl_rel,
        Frontmatter {
            locker_type: "syllabus".into(),
            canvas_id: Some(canvas_course_id.to_string()),
            course: course_label.clone(),
            term: term_name.into(),
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{canvas_course_id}/assignments/syllabus"
            )),
            synced_at: synced_at.into(),
            title: Some(format!("{course_code} Syllabus")),
            ..Default::default()
        },
        &syl_md,
    )?;
    atomic_write_str(
        &vault_root.join(&syl_snap_rel),
        &wrap_html_doc(&format!("{course_code} Syllabus"), &syl_html),
    )?;

    db.upsert_course_with_canvas_id(
        &UpsertCourse {
            id: local_course_id,
            institution_id: institution_id.to_string(),
            course_code: course_code.into(),
            name: course_name.into(),
            term_id: Some(term_id),
            term_name: term_name.into(),
            enrollment_state,
            workflow_state: workflow_state.into(),
            start_at: Some(start_at.into()),
            end_at: Some(end_at.into()),
            instructor_names: vec![instructor.into()],
            syllabus_html: Some(syl_html),
            syllabus_md_path: Some(syl_rel),
            accent_hue: None,
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: Some(synced_at.into()),
            raw_json: None,
        },
        canvas_course_id,
    )?;

    let raw_file_id = canvas_course_id * 100 + 1;
    let local_file_id = db.resolve_or_allocate_child_id("file", local_course_id, raw_file_id)?;
    let pdf_rel = file_path(
        preset,
        tpl,
        course,
        Some(mod1),
        Some("Readings"),
        pdf_filename,
    );
    let kicker = format!("{course_code} · COURSE STUDY NOTES");
    let subtitle = format!("{instructor} · {term_name} · Pacific Tech University");
    let pdf_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
        kicker: &kicker,
        title: pdf_title,
        subtitle: &subtitle,
        sections: &[PdfSection {
            heading: "1. Core Concepts & Takeaways",
            paragraphs: &[pdf_text],
            bullets: pdf_bullets,
            code_block: None,
        }],
    });
    let pdf_sha = atomic_write_bytes(&vault_root.join(&pdf_rel), &pdf_bytes)?;
    db.upsert_file_with_canvas_id(
        &UpsertFile {
            id: local_file_id,
            course_id: local_course_id,
            folder_path: Some("Readings".into()),
            display_name: pdf_filename.into(),
            filename: pdf_filename.into(),
            content_type: "application/pdf".into(),
            size_bytes: pdf_bytes.len() as i64,
            source_url: Some(format!(
                "{DEMO_BASE_URL}/courses/{canvas_course_id}/files/{raw_file_id}/download"
            )),
            canvas_updated_at: Some(synced_at.into()),
            discovered_via: "files_api".into(),
            local_path: Some(pdf_rel),
            sha256: Some(pdf_sha),
            download_status: "downloaded".into(),
            error_message: None,
        },
        raw_file_id,
    )?;

    let raw_mod_id = canvas_course_id * 10 + 1;
    let local_mod_id = db.resolve_or_allocate_child_id("module", local_course_id, raw_mod_id)?;
    let raw_item_id = canvas_course_id * 100 + 11;
    let local_item_id =
        db.resolve_or_allocate_child_id("module_item", local_course_id, raw_item_id)?;
    db.replace_course_modules(
        local_course_id,
        &[UpsertModule {
            id: local_mod_id,
            course_id: local_course_id,
            name: mod1.name.into(),
            position: mod1.position,
            published: true,
        }],
        &[UpsertModuleItem {
            id: local_item_id,
            module_id: local_mod_id,
            course_id: local_course_id,
            title: pdf_filename.into(),
            item_type: "File".into(),
            position: 1,
            indent: 0,
            content_id: Some(local_file_id),
            page_url: None,
            external_url: None,
            linked_resource_id: None,
        }],
    )?;

    Ok(local_course_id)
}

fn write_md_with_frontmatter(
    vault_root: &Path,
    rel_path: &str,
    meta: Frontmatter,
    body: &str,
) -> LockerResult<String> {
    let full = format!("{}\n{}", build_frontmatter(&meta), body);
    let _ = sha256_bytes(full.as_bytes());
    atomic_write_str(&vault_root.join(rel_path), &full)?;
    Ok(full)
}

fn relative_md_link(from_md_rel: &str, to_file_rel: &str) -> String {
    let from_dir = from_md_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    encode_md_link(&compute_relative_posix(from_dir, to_file_rel))
}

fn encode_md_link(rel: &str) -> String {
    rel.replace(' ', "%20")
}

fn wrap_html_doc(title: &str, body_html: &str) -> String {
    let escaped_title = title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>{escaped_title}</title>
<style>
  body {{ font-family: -apple-system, BlinkMacSystemFont, "Inter", sans-serif; color: #131A29; background: #FFFFFF; line-height: 1.65; max-width: 72ch; margin: 0 auto; padding: 24px 28px; }}
  h1, h2 {{ color: #131A29; letter-spacing: -0.015em; }}
  a {{ color: #3B5BDB; text-decoration: underline; text-underline-offset: 2px; }}
  table {{ border-collapse: collapse; width: 100%; margin: 16px 0; font-size: 14px; }}
  th, td {{ border: 1px solid #DCE3F0; padding: 8px 10px; text-align: left; }}
  th {{ background: #F2F5FA; }}
  code, pre {{ font-family: ui-monospace, SFMono-Regular, Menlo, monospace; background: #F2F5FA; border-radius: 6px; }}
  code {{ padding: 2px 5px; font-size: 0.9em; }}
  pre {{ padding: 12px 14px; overflow-x: auto; }}
</style>
</head>
<body>
{body_html}
</body>
</html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::fts::search_query;
    use tempfile::TempDir;

    #[test]
    fn demo_incremental_course_add_preserves_existing_courses_and_indexes_new_course() {
        let vault = TempDir::new().expect("tempdir");
        let db = Database::open(vault.path()).expect("open db");

        let seeded = seed_demo_vault(vault.path(), &db).expect("seed demo vault");
        assert_eq!(seeded.courses_count, 3);

        let demo_account = db
            .get_active_institution_record()
            .unwrap()
            .expect("demo institution");
        let remote = list_demo_remote_courses(&db, &demo_account.id).expect("demo catalog");
        assert_eq!(remote.len(), 5);
        assert_eq!(remote.iter().filter(|c| c.already_synced).count(), 3);
        assert_eq!(remote.iter().filter(|c| c.already_added).count(), 3);
        let cs220 = remote
            .iter()
            .find(|c| c.id == 220)
            .expect("CS 220 in catalog");
        assert!(!cs220.already_added);
        assert!(!cs220.already_synced);
        assert_eq!(cs220.local_course_id, None);
        assert_eq!(cs220.account_id, demo_account.id);

        let cs101_before = db.get_course_record(101).unwrap().unwrap();
        let cs101_syl_before = fs::read_to_string(
            vault
                .path()
                .join(cs101_before.syllabus_md_path.as_deref().unwrap()),
        )
        .unwrap();

        let (local_220, files_220) =
            seed_demo_course_with_stats(vault.path(), &db, &demo_account.id, 220)
                .expect("incrementally seed CS 220");
        assert_eq!(local_220, 220);
        assert_eq!(files_220, 1);

        let all_courses = db.list_courses().unwrap();
        assert_eq!(all_courses.len(), 4);
        assert!(all_courses
            .iter()
            .any(|c| c.id == 220 && c.course_code == "CS 220"));

        // Existing CS 101 syllabus & timestamp untouched
        let cs101_after = db.get_course_record(101).unwrap().unwrap();
        assert_eq!(cs101_before.last_synced_at, cs101_after.last_synced_at);
        let cs101_syl_after = fs::read_to_string(
            vault
                .path()
                .join(cs101_after.syllabus_md_path.as_deref().unwrap()),
        )
        .unwrap();
        assert_eq!(cs101_syl_before, cs101_syl_after);

        // New CS 220 is searchable via FTS5 and marked already_synced in remote catalog
        let hits = search_query(&db, "linearizability", None).unwrap();
        assert!(
            hits.hits.iter().any(|h| h.course_id == 220),
            "expected CS 220 content indexed in FTS5, got: {:?}",
            hits.hits
        );
        let remote_after = list_demo_remote_courses(&db, &demo_account.id).unwrap();
        let cs220_after = remote_after.iter().find(|c| c.id == 220).unwrap();
        assert!(cs220_after.already_added);
        assert!(cs220_after.already_synced);
        assert_eq!(cs220_after.local_course_id, Some(220));
    }

    fn collect_markdown_files_outside_locker(root: &Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).expect("read dir").flatten() {
                let path = entry.path();
                if path.file_name().and_then(|n| n.to_str()) == Some(".locker") {
                    continue;
                }
                if path.is_dir() {
                    stack.push(path);
                } else if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("md"))
                {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }

    fn assert_all_relative_md_links_exist(vault_root: &Path) -> usize {
        let link_re = regex::Regex::new(r"!?\[[^\]]*\]\(([^)\r\n]+)\)").expect("valid link regex");
        let md_files = collect_markdown_files_outside_locker(vault_root);
        assert!(
            !md_files.is_empty(),
            "expected seeded markdown files in vault"
        );

        let mut checked_links = 0usize;
        for md_path in md_files {
            let content = fs::read_to_string(&md_path).expect("read markdown file");
            let parent = md_path.parent().expect("markdown file parent dir");
            let mut in_fence = false;
            for line in content.lines() {
                let trimmed = line.trim_start();
                if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                    in_fence = !in_fence;
                    continue;
                }
                if in_fence {
                    continue;
                }
                for caps in link_re.captures_iter(line) {
                    let raw = caps[1].trim();
                    let lower = raw.to_ascii_lowercase();
                    if raw.is_empty()
                        || lower.starts_with("http://")
                        || lower.starts_with("https://")
                        || lower.starts_with("mailto:")
                        || lower.starts_with("locker://")
                        || lower.starts_with("locker-asset://")
                        || lower.starts_with('#')
                        || lower.starts_with('/')
                    {
                        continue;
                    }
                    let path_part = raw.split(['?', '#']).next().unwrap_or("");
                    let decoded = percent_encoding::percent_decode_str(path_part)
                        .decode_utf8_lossy()
                        .into_owned();
                    let resolved = parent.join(&decoded);
                    assert!(
                        resolved.is_file(),
                        "broken relative Markdown link `{raw}` inside `{}` (resolved to `{}`)",
                        md_path.display(),
                        resolved.display()
                    );
                    checked_links += 1;
                }
            }
        }
        checked_links
    }

    #[test]
    fn demo_vault_all_markdown_relative_links_resolve_before_and_after_reorganize() {
        let vault = TempDir::new().expect("temp vault");
        let db = Database::open(vault.path()).expect("open db");
        seed_demo_vault(vault.path(), &db).expect("seed demo vault");

        // 1. Before reorganize: all 6+ portable relative Markdown links resolve to real files on disk.
        let before_count = assert_all_relative_md_links_exist(vault.path());
        assert!(
            before_count >= 6,
            "expected at least 6 relative Markdown links in Demo Vault, checked {before_count}"
        );

        // 2. After reorganize to CourseModule: all portable relative Markdown links still resolve!
        crate::vault::organizer::execute_reorganize(
            &db,
            vault.path(),
            crate::models::LayoutPreset::CourseModule,
            None,
        )
        .expect("reorganize to CourseModule");
        let after_course_module = assert_all_relative_md_links_exist(vault.path());
        assert_eq!(after_course_module, before_count);

        // 3. After reorganize to Custom template: all portable relative Markdown links still resolve!
        crate::vault::organizer::execute_reorganize(
            &db,
            vault.path(),
            crate::models::LayoutPreset::Custom,
            Some("{term_year}/{course_code}/{category}"),
        )
        .expect("reorganize to Custom");
        let after_custom = assert_all_relative_md_links_exist(vault.path());
        assert_eq!(after_custom, before_count);
    }

    #[tokio::test]
    async fn demo_vault_seeded_cs101_notebook_pack_is_truthful_with_zero_pending_delta() {
        let vault = TempDir::new().expect("temp vault");
        let cred_store = std::sync::Arc::new(crate::auth::MemoryCredentialStore::default());
        let state = crate::new_test_app_state(vault.path().to_path_buf(), cred_store, true)
            .expect("init test AppState");
        let db = state.database();

        seed_demo_vault(vault.path(), &db).expect("seed demo vault");

        let mgr = state.notebook_export_manager();
        let notebooks =
            crate::commands::notebook_cmds::notebook_list_course_notebooks_inner(mgr.clone(), 101)
                .await
                .expect("list CS 101 notebooks");
        let seeded = notebooks
            .iter()
            .find(|n| n.id == DEMO_NOTEBOOK_CS101_ID)
            .expect("seeded demo-nb-cs101 should exist");

        assert_eq!(seeded.status, crate::models::CourseNotebookStatus::Synced);
        assert!(
            seeded.source_count > 0,
            "seeded notebook must report real bundled source count"
        );
        assert_eq!(
            seeded.pending_new_count, 0,
            "freshly seeded demo-nb-cs101 must have 0 pending new sources"
        );
        assert_eq!(
            seeded.pending_modified_count, 0,
            "freshly seeded demo-nb-cs101 must have 0 pending modified sources"
        );

        let pack_path = seeded
            .local_pack_path
            .as_deref()
            .expect("demo-nb-cs101 must have local_pack_path");
        let pack_dir =
            crate::commands::notebook_cmds::resolve_registered_notebook_pack_dir(&db, pack_path)
                .expect("demo-nb-cs101 pack path must pass registered Reveal Folder check");

        // Every file advertised under INCLUDED FILES in README-UPLOAD.txt must physically exist on disk!
        let readme = fs::read_to_string(pack_dir.join("README-UPLOAD.txt"))
            .expect("README-UPLOAD.txt must exist");
        let mut in_included = false;
        let mut listed_files = Vec::new();
        for line in readme.lines() {
            if line.trim() == "INCLUDED FILES" {
                in_included = true;
                continue;
            }
            if in_included {
                if let Some(name) = line.strip_prefix("- ") {
                    let trimmed = name.trim();
                    if !trimmed.is_empty() {
                        listed_files.push(trimmed.to_string());
                    }
                }
            }
        }
        assert!(
            !listed_files.is_empty(),
            "README-UPLOAD.txt must list included files, got:\n{readme}"
        );
        assert_eq!(listed_files.len(), seeded.source_count as usize);
        for fname in &listed_files {
            let fpath = pack_dir.join(fname);
            assert!(
                fpath.is_file(),
                "file `{fname}` advertised in README-UPLOAD.txt is missing at `{}`",
                fpath.display()
            );
            assert!(
                fs::metadata(&fpath).unwrap().len() > 0,
                "bundled file `{fname}` should be non-empty"
            );
        }

        // Tracked gemini_notebook_items must be populated.
        let tracked_items = db
            .list_gemini_notebook_items(DEMO_NOTEBOOK_CS101_ID)
            .expect("list tracked notebook items");
        assert!(
            !tracked_items.is_empty(),
            "demo-nb-cs101 must populate gemini_notebook_items"
        );

        // Re-seeding Demo Vault is idempotent and preserves pending_new_count == 0.
        seed_demo_vault(vault.path(), &db).expect("idempotent re-seed");
        let notebooks_again =
            crate::commands::notebook_cmds::notebook_list_course_notebooks_inner(mgr, 101)
                .await
                .expect("list CS 101 notebooks after re-seed");
        assert_eq!(notebooks_again.len(), 1);
        assert_eq!(notebooks_again[0].id, DEMO_NOTEBOOK_CS101_ID);
        assert_eq!(notebooks_again[0].pending_new_count, 0);
        assert_eq!(notebooks_again[0].pending_modified_count, 0);
    }
}
