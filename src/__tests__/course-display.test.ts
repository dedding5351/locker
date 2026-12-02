import { beforeEach, describe, expect, it } from "vitest";
import {
  compactInstitutionDomain,
  formatCourseDisplay,
  isCourseCurrent,
  partitionCoursesForHome,
} from "../lib/course-display";
import type {
  CourseSummary,
  LibraryItem,
  SubmissionAttachmentDto,
} from "../lib/types";
import {
  readStoredArchiveViewMode,
  readStoredRecentOpened,
  useUiStore,
} from "../stores/ui-store";

function makeCourse(overrides: Partial<CourseSummary> = {}): CourseSummary {
  return {
    id: 1,
    institutionId: "inst-northstate",
    institutionName: "canvas.northstate.edu",
    institutionBaseUrl: "https://canvas.northstate.edu",
    courseCode: "BUSN 30100 01,02,03 Organizational Strategy",
    name: "BUSN 30100 01,02,03 (Autumn 2026) Organizational Strategy",
    termId: 202604,
    termName: "2026.04",
    termStartAt: null,
    termEndAt: null,
    enrollmentState: "active",
    workflowState: "available",
    startAt: null,
    endAt: null,
    instructorNames: ["Prof. Claire Donovan"],
    accentHue: 220,
    selectedForSync: true,
    syncStatus: "synced",
    lastSyncedAt: "2026-11-29T18:00:00Z",
    modulesCount: 2,
    filesCount: 30,
    linkedResourcesCount: 12,
    assignmentsCount: 8,
    submissionsCount: 8,
    postsCount: 2,
    ...overrides,
  };
}

describe("formatCourseDisplay", () => {
  it("normalizes all required registrar and Demo Vault course inputs accurately", () => {
    const cases: Array<{
      courseCode: string;
      name: string;
      expectedShortCode: string;
      expectedCleanTitle: string;
      expectedSection: string | null;
    }> = [
      {
        courseCode: "BUSN 30100 01,02,03 Organizational Strategy",
        name: "BUSN 30100 01,02,03 (Autumn 2026) Organizational Strategy",
        expectedShortCode: "BUSN 30100",
        expectedCleanTitle: "Organizational Strategy",
        expectedSection: "01,02,03",
      },
      {
        courseCode: "BUSN 40200 01,02,03 Applied AI Foundations",
        name: "BUSN 40200 01,02,03 (Autumn 2026) Applied AI Foundations",
        expectedShortCode: "BUSN 40200",
        expectedCleanTitle: "Applied AI Foundations",
        expectedSection: "01,02,03",
      },
      {
        courseCode: "CS-5210-O01, OCY",
        name: "CS-5210-O01, OCY Distributed Networking",
        expectedShortCode: "CS-5210",
        expectedCleanTitle: "Distributed Networking",
        expectedSection: "O01, OCY",
      },
      {
        courseCode: "CS-5320-O01",
        name: "CS-5320-O01 CS5320: Software Architecture & Design",
        expectedShortCode: "CS-5320",
        expectedCleanTitle: "Software Architecture & Design",
        expectedSection: "O01",
      },
      {
        courseCode: "MGT-5410-OAN-001",
        name: "Product Analytics - MGT-5410-OAN-001",
        expectedShortCode: "MGT-5410",
        expectedCleanTitle: "Product Analytics",
        expectedSection: "OAN-001",
      },
      {
        courseCode: "CS-5510-O01",
        name: "Graduate Algorithms - CS-5510-O01",
        expectedShortCode: "CS-5510",
        expectedCleanTitle: "Graduate Algorithms",
        expectedSection: "O01",
      },
      {
        courseCode: "CS-5300-O01, OCY",
        name: "Software Engineering Process - CS-5300-O01, OCY",
        expectedShortCode: "CS-5300",
        expectedCleanTitle: "Software Engineering Process",
        expectedSection: "O01, OCY",
      },
      {
        courseCode: "CS-6280-O01",
        name: "Graph & Network Systems - CS-6280-O01",
        expectedShortCode: "CS-6280",
        expectedCleanTitle: "Graph & Network Systems",
        expectedSection: "O01",
      },
      {
        courseCode: "CS-4120-A",
        name: "Automata and Complexity",
        expectedShortCode: "CS-4120",
        expectedCleanTitle: "Automata and Complexity",
        expectedSection: "A",
      },
      {
        courseCode: "MATH-3110-K",
        name: "Applied Combinatorics",
        expectedShortCode: "MATH-3110",
        expectedCleanTitle: "Applied Combinatorics",
        expectedSection: "K",
      },
      {
        courseCode: "CS 101",
        name: "Intro to Systems",
        expectedShortCode: "CS 101",
        expectedCleanTitle: "Intro to Systems",
        expectedSection: null,
      },
      {
        courseCode: "PHIL 204",
        name: "Epistemology & Ethics",
        expectedShortCode: "PHIL 204",
        expectedCleanTitle: "Epistemology & Ethics",
        expectedSection: null,
      },
      {
        courseCode: "MATH 240",
        name: "Linear Algebra & Proofs",
        expectedShortCode: "MATH 240",
        expectedCleanTitle: "Linear Algebra & Proofs",
        expectedSection: null,
      },
    ];

    for (const c of cases) {
      const formatted = formatCourseDisplay({
        courseCode: c.courseCode,
        name: c.name,
      });
      expect(formatted.shortCode).toBe(c.expectedShortCode);
      expect(formatted.cleanTitle).toBe(c.expectedCleanTitle);
      expect(formatted.sectionDetail).toBe(c.expectedSection);
    }
  });

  it("preserves lossless fullTooltip strings and handles edge variants cleanly", () => {
    // Clean Demo Vault strings format as "shortCode · cleanTitle"
    const demo = formatCourseDisplay({
      courseCode: "CS 101",
      name: "Intro to Systems",
    });
    expect(demo.fullTooltip).toBe("CS 101 · Intro to Systems");

    // When raw name already contains raw courseCode, fullTooltip keeps raw name without repeating it
    const wb = formatCourseDisplay({
      courseCode: "CS-5320-O01",
      name: "CS-5320-O01 CS5320: Software Architecture & Design",
    });
    expect(wb.fullTooltip).toBe(
      "CS-5320-O01 CS5320: Software Architecture & Design",
    );

    // When raw name does not contain raw courseCode, fullTooltip includes both
    const automata = formatCourseDisplay({
      courseCode: "CS-4120-A",
      name: "Automata and Complexity",
    });
    expect(automata.fullTooltip).toBe("CS-4120-A · Automata and Complexity");

    // Catalog suffix letter without hyphen stays part of shortCode
    const cs101a = formatCourseDisplay({
      courseCode: "CS 101A",
      name: "Intro to Programming (Fall 2025)",
    });
    expect(cs101a.shortCode).toBe("CS 101A");
    expect(cs101a.sectionDetail).toBeNull();
    expect(cs101a.cleanTitle).toBe("Intro to Programming");

    // Does not strip non-term parentheticals or uppercase title acronyms like "AI"
    const aiNoParen = formatCourseDisplay({
      courseCode: "BUSN 40200 01,02,03 Applied AI Foundations",
      name: "BUSN 40200 01,02,03 Applied AI Foundations",
    });
    expect(aiNoParen.shortCode).toBe("BUSN 40200");
    expect(aiNoParen.sectionDetail).toBe("01,02,03");
    expect(aiNoParen.cleanTitle).toBe("Applied AI Foundations");

    const honors = formatCourseDisplay({
      courseCode: "CS 101",
      name: "Intro to Systems (Honors)",
    });
    expect(honors.cleanTitle).toBe("Intro to Systems (Honors)");

    // Trailing term code formats like (FA25) and (2026.04) are stripped cleanly
    expect(
      formatCourseDisplay({
        courseCode: "CS 200",
        name: "CS 200: Compilers (FA25)",
      }).cleanTitle,
    ).toBe("Compilers");
    expect(
      formatCourseDisplay({
        courseCode: "ECON 300",
        name: "Macroeconomics (2026.04)",
      }).cleanTitle,
    ).toBe("Macroeconomics");

    // Sections present in `name` even when omitted or truncated in `courseCode`
    expect(
      formatCourseDisplay({
        courseCode: "BUSN 30100",
        name: "BUSN 30100 01,02,03 (Autumn 2026) Organizational Strategy",
      }),
    ).toMatchObject({
      shortCode: "BUSN 30100",
      cleanTitle: "Organizational Strategy",
    });
    expect(
      formatCourseDisplay({
        courseCode: "CS-5210-O01",
        name: "CS-5210-O01, OCY Distributed Networking",
      }),
    ).toMatchObject({
      shortCode: "CS-5210",
      cleanTitle: "Distributed Networking",
    });
  });

  it("never produces empty shortCode or cleanTitle on degenerate inputs", () => {
    const empty = formatCourseDisplay({ courseCode: "", name: "" });
    expect(empty.shortCode).toBe("Course");
    expect(empty.cleanTitle).toBe("Course");
    expect(empty.sectionDetail).toBeNull();

    const sameAsCode = formatCourseDisplay({
      courseCode: "CS 101",
      name: "CS 101",
    });
    expect(sameAsCode.shortCode).toBe("CS 101");
    expect(sameAsCode.cleanTitle).toBe("CS 101");

    const onlyTermParen = formatCourseDisplay({
      courseCode: "CS 101",
      name: "(Autumn 2026)",
    });
    expect(onlyTermParen.shortCode).toBe("CS 101");
    expect(onlyTermParen.cleanTitle).toBe("(Autumn 2026)");

    const nonStandard = formatCourseDisplay({
      courseCode: "ORIENTATION",
      name: "New Student Orientation",
    });
    expect(nonStandard.shortCode).toBe("ORIENTATION");
    expect(nonStandard.sectionDetail).toBeNull();
    expect(nonStandard.cleanTitle).toBe("New Student Orientation");
  });
});

describe("compactInstitutionDomain", () => {
  it("compacts Canvas subdomain and demo suffixes while keeping instructure hosts intact", () => {
    expect(compactInstitutionDomain("canvas.northstate.edu")).toBe(
      "northstate.edu",
    );
    expect(compactInstitutionDomain("https://canvas.northstate.edu/")).toBe(
      "northstate.edu",
    );
    expect(compactInstitutionDomain("Pacific Tech (Demo)")).toBe(
      "Pacific Tech",
    );
    expect(compactInstitutionDomain("westbridge.instructure.com")).toBe(
      "westbridge.instructure.com",
    );
    expect(compactInstitutionDomain("canvas.instructure.com")).toBe(
      "canvas.instructure.com",
    );
    expect(compactInstitutionDomain("   ")).toBe("");
  });
});

describe("isCourseCurrent & partitionCoursesForHome", () => {
  const NOV_2026 = new Date("2026-11-29T12:00:00Z");

  it("partitions active current-term Northstate courses vs historical Westbridge courses with sticky active enrollment", () => {
    const northstate1 = makeCourse({
      id: 1,
      institutionId: "inst-northstate",
      courseCode: "BUSN 30100 01,02,03 Organizational Strategy",
      name: "BUSN 30100 01,02,03 (Autumn 2026) Organizational Strategy",
      termName: "2026.04",
      enrollmentState: "active",
      workflowState: "available",
    });
    const northstate2 = makeCourse({
      id: 2,
      institutionId: "inst-northstate",
      courseCode: "BUSN 40200 01,02,03 Applied AI Foundations",
      name: "BUSN 40200 01,02,03 (Autumn 2026) Applied AI Foundations",
      termName: "2026.04",
      enrollmentState: "active",
      workflowState: "available",
    });
    const wb2021 = makeCourse({
      id: 3,
      institutionId: "inst-westbridge",
      institutionName: "westbridge.instructure.com",
      courseCode: "CS-5210-O01, OCY",
      name: "CS-5210-O01, OCY Distributed Networking",
      termName: "Spring 2021",
      enrollmentState: "active",
      workflowState: "available",
    });
    const wb2020 = makeCourse({
      id: 4,
      institutionId: "inst-westbridge",
      institutionName: "westbridge.instructure.com",
      courseCode: "CS-5320-O01",
      name: "CS-5320-O01 CS5320: Software Architecture & Design",
      termName: "Spring 2020",
      enrollmentState: "active",
      workflowState: "available",
    });
    const wb2019 = makeCourse({
      id: 5,
      institutionId: "inst-westbridge",
      institutionName: "westbridge.instructure.com",
      courseCode: "CS-4120-A",
      name: "Automata and Complexity",
      termName: "Fall 2019",
      enrollmentState: "active",
      workflowState: "available",
    });

    const all = [northstate1, northstate2, wb2021, wb2020, wb2019];
    const { activeCourses, pastCourses } = partitionCoursesForHome(
      all,
      all,
      NOV_2026,
    );

    expect(activeCourses.map((c) => c.id)).toEqual([1, 2]);
    expect(pastCourses.map((c) => c.id)).toEqual([3, 4, 5]);
  });

  it("keeps Demo Vault active courses active across all calendar years while moving completed courses to past", () => {
    const cs101 = makeCourse({
      id: 101,
      institutionId: "demo-univ",
      institutionName: "Pacific Tech (Demo)",
      courseCode: "CS 101",
      name: "Intro to Systems",
      termName: "2025 Fall",
      enrollmentState: "active",
      workflowState: "available",
      startAt: "2025-09-02T00:00:00Z",
      endAt: "2025-12-18T00:00:00Z",
    });
    const phil204 = makeCourse({
      id: 204,
      institutionId: "demo-univ",
      institutionName: "Pacific Tech (Demo)",
      courseCode: "PHIL 204",
      name: "Epistemology & Ethics",
      termName: "2025 Fall",
      enrollmentState: "active",
      workflowState: "available",
      startAt: "2025-09-02T00:00:00Z",
      endAt: "2025-12-18T00:00:00Z",
    });
    const math240 = makeCourse({
      id: 240,
      institutionId: "demo-univ",
      institutionName: "Pacific Tech (Demo)",
      courseCode: "MATH 240",
      name: "Linear Algebra & Proofs",
      termName: "2025 Spring",
      enrollmentState: "completed",
      workflowState: "completed",
      startAt: "2025-01-15T00:00:00Z",
      endAt: "2025-05-12T00:00:00Z",
    });

    for (const date of [NOV_2026, new Date("2031-06-15T00:00:00Z")]) {
      const { activeCourses, pastCourses } = partitionCoursesForHome(
        [cs101, phil204, math240],
        undefined,
        date,
      );
      expect(activeCourses.map((c) => c.courseCode)).toEqual([
        "CS 101",
        "PHIL 204",
      ]);
      expect(pastCourses.map((c) => c.courseCode)).toEqual(["MATH 240"]);
    }
  });

  it("respects completed workflowState, 45-day endAt grace window, Default Term, and January wrap-around", () => {
    const completedWorkflow = makeCourse({
      id: 10,
      enrollmentState: "active",
      workflowState: "completed",
    });
    expect(isCourseCurrent(completedWorkflow, undefined, NOV_2026)).toBe(false);

    const endedLongAgo = makeCourse({
      id: 11,
      termName: "Summer 2026",
      name: "Summer Intensive",
      endAt: "2026-08-15T00:00:00Z",
    });
    expect(isCourseCurrent(endedLongAgo, undefined, NOV_2026)).toBe(false);

    const endedRecently = makeCourse({
      id: 12,
      termName: "Fall 2026",
      name: "Short Course",
      endAt: "2026-11-10T00:00:00Z",
    });
    expect(isCourseCurrent(endedRecently, undefined, NOV_2026)).toBe(true);

    const defaultTermOngoing = makeCourse({
      id: 13,
      courseCode: "ORIENTATION",
      name: "Student Orientation",
      termName: "Default Term",
      enrollmentState: "active",
      endAt: null,
    });
    expect(isCourseCurrent(defaultTermOngoing, undefined, NOV_2026)).toBe(true);

    // January wrap-around: Jan 2026 keeps Fall 2025 within 1-term grace, moves Summer 2025 to past
    const jan2026 = new Date("2026-01-15T00:00:00Z");
    const fall2025 = makeCourse({
      id: 14,
      termName: "Fall 2025",
      name: "Algorithms",
      endAt: "2025-12-20T00:00:00Z",
    });
    const summer2025 = makeCourse({
      id: 15,
      termName: "Summer 2025",
      name: "Databases",
      endAt: null,
    });
    expect(isCourseCurrent(fall2025, undefined, jan2026)).toBe(true);
    expect(isCourseCurrent(summer2025, undefined, jan2026)).toBe(false);
  });

  it("honors backend activityStatus active_today and upcoming even with hashed Tauri Demo institution IDs", () => {
    const tauriDemoCs101 = makeCourse({
      id: 101,
      institutionId: "a1b2c3d4e5f60718293a4b5c6d7e8f90",
      institutionName: "Pacific Tech University (Demo)",
      courseCode: "CS 101",
      name: "Intro to Systems",
      termName: "2025 Fall",
      enrollmentState: "active",
      workflowState: "available",
      endAt: "2025-12-18T23:59:00Z",
      activityStatus: "active_today",
    });
    const upcomingCourse = makeCourse({
      id: 102,
      institutionId: "a1b2c3d4e5f60718293a4b5c6d7e8f90",
      courseCode: "CS 202",
      name: "Compilers",
      termName: "2025 Fall",
      enrollmentState: "active",
      workflowState: "available",
      endAt: "2025-12-18T23:59:00Z",
      activityStatus: "upcoming",
    });
    const archivedDemoMath = makeCourse({
      id: 240,
      institutionId: "a1b2c3d4e5f60718293a4b5c6d7e8f90",
      courseCode: "MATH 240",
      name: "Linear Algebra & Proofs",
      termName: "2025 Spring",
      enrollmentState: "completed",
      workflowState: "completed",
      activityStatus: "archived",
    });

    expect(isCourseCurrent(tauriDemoCs101, undefined, NOV_2026)).toBe(true);
    expect(isCourseCurrent(upcomingCourse, undefined, NOV_2026)).toBe(true);
    expect(isCourseCurrent(archivedDemoMath, undefined, NOV_2026)).toBe(false);
  });
});

describe("ui-store Phase 0 contracts", () => {
  beforeEach(() => {
    useUiStore.getState().reset();
  });

  it("manages commandPalettePreset through openCommandPalette and setCommandPaletteOpen", () => {
    expect(useUiStore.getState().commandPaletteOpen).toBe(false);
    expect(useUiStore.getState().commandPalettePreset).toBe("all");

    useUiStore.getState().openCommandPalette("my_work");
    expect(useUiStore.getState().commandPaletteOpen).toBe(true);
    expect(useUiStore.getState().commandPalettePreset).toBe("my_work");

    useUiStore.getState().setCommandPaletteOpen(false);
    expect(useUiStore.getState().commandPaletteOpen).toBe(false);
    expect(useUiStore.getState().commandPalettePreset).toBe("all");

    useUiStore.getState().openCommandPalette("files");
    expect(useUiStore.getState().commandPalettePreset).toBe("files");

    useUiStore.getState().setCommandPaletteOpen(true);
    expect(useUiStore.getState().commandPaletteOpen).toBe(true);
    expect(useUiStore.getState().commandPalettePreset).toBe("all");
  });

  it("records, deduplicates, caps at 4, persists, prunes, and clears recentOpened across inspector targets", () => {
    const samplePdf: LibraryItem = {
      id: "file-1",
      courseId: 101,
      source: "canvas_file",
      title: "Week 1 Lecture.pdf",
      filename: "week1.pdf",
      contentType: "application/pdf",
      category: "pdfs",
      sizeBytes: 1024,
      status: "downloaded",
      domain: null,
      originalUrl: null,
      localPath: null,
      assetUrl: null,
      snapshotAssetUrl: null,
      readingTimeMin: null,
      discoveredVia: null,
      updatedAt: null,
    };
    const sampleAttachment: SubmissionAttachmentDto = {
      id: 501,
      submissionId: 90,
      assignmentId: 80,
      courseId: 204,
      displayName: "essay.pdf",
      filename: "essay.pdf",
      contentType: "application/pdf",
      sizeBytes: 2048,
      sourceUrl: null,
      localPath: null,
      assetUrl: null,
      downloadStatus: "downloaded",
      errorMessage: null,
    };

    useUiStore.getState().openInspector(
      {
        kind: "page",
        pageId: "101:week-4",
        courseId: 101,
        title: "Week 4 Readings",
      },
      { meta: { courseCode: "CS 101", institutionId: "demo-univ" } },
    );
    useUiStore.getState().pushInspector({
      kind: "linked_resource",
      resourceId: "lr-1",
      courseId: 101,
    });
    useUiStore.getState().openInspector({
      kind: "library_item",
      item: samplePdf,
    });
    useUiStore.getState().openInspector({
      kind: "assignment",
      assignmentId: 1001,
      courseId: 204,
      title: "HW 01 Allocator",
    });
    useUiStore.getState().recordRecentOpened({
      kind: "submission_attachment",
      attachment: sampleAttachment,
      courseId: 204,
    });

    // Capped at 4 items, newest first; oldest page evicted
    let recents = useUiStore.getState().recentOpened;
    expect(recents).toHaveLength(4);
    expect(recents.map((r) => r.kindLabel)).toEqual([
      "Submission",
      "My work",
      "PDF",
      "Reading",
    ]);
    expect(recents[0].title).toBe("essay.pdf");
    expect(recents[3].title).toBe("Archived reading");

    // Re-opening an existing item deduplicates and promotes to index 0
    useUiStore.getState().openInspector({
      kind: "library_item",
      item: samplePdf,
    });
    recents = useUiStore.getState().recentOpened;
    expect(recents).toHaveLength(4);
    expect(recents[0].title).toBe("Week 1 Lecture.pdf");

    // Persisted to localStorage and readable via readStoredRecentOpened()
    expect(window.localStorage.getItem("locker:recent-opened")).not.toBeNull();
    expect(readStoredRecentOpened()).toHaveLength(4);

    // Pruning keeps only entries matching validCourseIds
    useUiStore.getState().pruneRecentOpened(new Set([101]));
    expect(useUiStore.getState().recentOpened.map((r) => r.courseId)).toEqual([
      101, 101,
    ]);

    // Clearing empties state and removes localStorage key
    useUiStore.getState().clearRecentOpened();
    expect(useUiStore.getState().recentOpened).toEqual([]);
    expect(window.localStorage.getItem("locker:recent-opened")).toBeNull();
  });

  it("persists archiveViewMode and clears both home storage keys in reset()", () => {
    expect(useUiStore.getState().archiveViewMode).toBe("ledger");
    expect(readStoredArchiveViewMode()).toBe("ledger");

    useUiStore.getState().setArchiveViewMode("cards");
    expect(useUiStore.getState().archiveViewMode).toBe("cards");
    expect(window.localStorage.getItem("locker:archive-view-mode")).toBe(
      "cards",
    );
    expect(readStoredArchiveViewMode()).toBe("cards");

    useUiStore.getState().openInspector({
      kind: "post",
      postId: 77,
      courseId: 101,
      title: "Midterm Logistics",
    });
    expect(useUiStore.getState().recentOpened[0].kindLabel).toBe("Post");
    expect(window.localStorage.getItem("locker:recent-opened")).not.toBeNull();

    // Corrupt localStorage JSON never throws on hydration helper
    window.localStorage.setItem("locker:recent-opened", "{invalid json");
    expect(readStoredRecentOpened()).toEqual([]);

    useUiStore.getState().reset();
    expect(useUiStore.getState().archiveViewMode).toBe("ledger");
    expect(useUiStore.getState().recentOpened).toEqual([]);
    expect(useUiStore.getState().commandPalettePreset).toBe("all");
    expect(window.localStorage.getItem("locker:recent-opened")).toBeNull();
    expect(window.localStorage.getItem("locker:archive-view-mode")).toBeNull();
  });
});
