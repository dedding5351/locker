import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
  buildSampleLayoutPreview,
  demoProvider,
  getDemoTimeContext,
  normalizeDemoHost,
  validateCustomLayoutTemplate,
} from "../lib/demo-provider";
import type { LayoutPreviewNode } from "../lib/types";

function collectAllPreviewPaths(nodes: LayoutPreviewNode[]): string[] {
  const paths: string[] = [];
  for (const node of nodes) {
    paths.push(node.relativePath);
    paths.push(...collectAllPreviewPaths(node.children));
  }
  return paths;
}

describe("CUJ Demo Provider Fixes (BUG-2..6, BUG-S3..S9, BUG-M2/M3/M5/M8.5, BUG-R10.1)", () => {
  beforeEach(() => {
    window.localStorage.clear();
    demoProvider.reset({ seeded: true });
  });

  afterEach(() => {
    window.localStorage.clear();
  });

  describe("BUG-2 & BUG-S4: dynamic current-year academic dates (zero stale 2025)", () => {
    it("computes academic terms matching Rust DemoTimeContext across all calendar windows", () => {
      const spring = getDemoTimeContext(new Date("2026-02-15T12:00:00Z"));
      expect(spring.activeTermName).toBe("2026 Spring");
      expect(spring.activeTermSeasonYear).toBe("Spring 2026");
      expect(spring.pastTermName).toBe("2025 Fall");
      expect(spring.pastTermSeasonYear).toBe("Fall 2025");

      const summer = getDemoTimeContext(new Date("2026-06-15T12:00:00Z"));
      expect(summer.activeTermName).toBe("2026 Summer");
      expect(summer.pastTermName).toBe("2026 Spring");

      const fall = getDemoTimeContext(new Date("2026-12-02T12:00:00Z"));
      expect(fall.activeTermName).toBe("2026 Fall");
      expect(fall.activeTermSeasonYear).toBe("Fall 2026");
      expect(fall.pastTermName).toBe("2026 Spring");
      expect(fall.pastTermSeasonYear).toBe("Spring 2026");
    });

    it("uses current dynamic terms with zero 2025 strings across layout preview, courses, catalog, secondary accounts, and Gradescope", () => {
      const expected = getDemoTimeContext();

      // 1. Sample layout preview
      const preview = buildSampleLayoutPreview("term_course_category");
      const previewRoots = preview.map((n) => n.name);
      expect(previewRoots).toContain(expected.activeTermName);
      expect(previewRoots).toContain(expected.pastTermName);
      expect(JSON.stringify(preview)).not.toContain("2025");

      // 2. Demo courses, files, pages, assignments, posts, and textFiles
      const dashboard = demoProvider.libraryGetDashboard();
      const cs101 = dashboard.courses.find((c) => c.id === 101)!;
      const phil204 = dashboard.courses.find((c) => c.id === 204)!;
      const math240 = dashboard.courses.find((c) => c.id === 240)!;
      expect(cs101.termName).toBe(expected.activeTermName);
      expect(phil204.termName).toBe(expected.activeTermName);
      expect(math240.termName).toBe(expected.pastTermName);
      expect(JSON.stringify(dashboard)).not.toContain("2025");

      for (const courseId of [101, 204, 240]) {
        const library = demoProvider.libraryGetCourseLibrary(courseId);
        const modules = demoProvider.libraryGetCourseModules(courseId);
        const assignments = demoProvider.libraryGetCourseAssignments(courseId);
        const posts = demoProvider.libraryGetCoursePosts(courseId);
        expect(JSON.stringify(library)).not.toContain("2025");
        expect(JSON.stringify(modules)).not.toContain("2025");
        expect(JSON.stringify(assignments)).not.toContain("2025");
        expect(JSON.stringify(posts)).not.toContain("2025");
      }

      // 3. Remote catalog & secondary account catalog
      const primaryCatalog = demoProvider.syncFetchRemoteCourses("demo-univ");
      expect(JSON.stringify(primaryCatalog)).not.toContain("2025");

      const secondary = demoProvider.authConnectPat(
        "https://canvas.northstate.edu",
        "pat_demo_123",
      );
      const secondaryCatalog = demoProvider.syncFetchRemoteCourses(
        secondary.institution!.id,
      );
      expect(secondaryCatalog.length).toBeGreaterThan(0);
      expect(JSON.stringify(secondaryCatalog)).not.toContain("2025");

      // 4. Gradescope demo course links
      const gsAccount = demoProvider.connectorConnectGradescopeWebview();
      const gsLinks = demoProvider.connectorFetchRemoteCourses(gsAccount.id);
      expect(gsLinks.map((l) => l.externalTerm)).toEqual([
        expected.activeTermSeasonYear,
        expected.pastTermSeasonYear,
        expected.activeTermSeasonYear,
      ]);
      expect(JSON.stringify(gsLinks)).not.toContain("2025");
    });
  });

  describe("BUG-3: libraryGetDashboard() filters unselected courses cleanly", () => {
    it("excludes unselected MATH 240 files, submissions, and My Work entries after SSO onboarding", () => {
      demoProvider.reset({ seeded: false });
      const auth = demoProvider.authStartSsoLogin("canvas.northstate.edu");
      demoProvider.syncStart([101, 204], undefined, auth.institution!.id);

      const dashboard = demoProvider.libraryGetDashboard();
      expect(dashboard.coursesArchived).toBe(2);
      expect(dashboard.courses.map((c) => c.id)).toEqual([101, 204]);

      // CS 101 (3 native + 1 downloaded external = 4) + PHIL 204 (2 native) = 6 files (MATH 240's 2 files excluded)
      expect(dashboard.totalFiles).toBe(6);
      // CS 101 (1) + PHIL 204 (1) = 2 archived articles
      expect(dashboard.totalArchivedArticles).toBe(2);
      // CS 101 (2) bookmarks
      expect(dashboard.totalBookmarks).toBe(2);
      // CS 101 (2) + PHIL 204 (1) = 3 submissions (MATH 240's 1 submission excluded)
      expect(dashboard.totalSubmissions).toBe(3);

      // Global My Work & Search also exclude unselected MATH 240
      const myWork = demoProvider.libraryGetGlobalMyWork();
      expect(myWork.some((e) => e.courseId === 240)).toBe(false);
      expect(myWork).toHaveLength(3);

      const searchMath = demoProvider.searchQuery("Spectral");
      expect(searchMath.hits.some((h) => h.courseId === 240)).toBe(false);
    });
  });

  describe("BUG-4: theme preference persistence in browser mode", () => {
    it("persists chosen theme to localStorage and re-hydrates across reset/reload", () => {
      expect(demoProvider.vaultGetSettings().theme).toBe("system");

      demoProvider.vaultUpdateSettings({ theme: "dark" });
      expect(window.localStorage.getItem("locker:theme")).toBe("dark");
      expect(demoProvider.vaultGetSettings().theme).toBe("dark");

      // Simulate browser page reload
      demoProvider.reset({ seeded: true });
      expect(demoProvider.vaultGetSettings().theme).toBe("dark");

      demoProvider.vaultUpdateSettings({ theme: "light" });
      expect(window.localStorage.getItem("locker:theme")).toBe("light");
      demoProvider.reset({ seeded: true });
      expect(demoProvider.vaultGetSettings().theme).toBe("light");
    });

    it("falls back safely to system when localStorage contains an invalid theme value", () => {
      window.localStorage.setItem("locker:theme", "neon-pink");
      demoProvider.reset({ seeded: true });
      expect(demoProvider.vaultGetSettings().theme).toBe("system");
    });
  });

  describe("BUG-5 & BUG-S3: custom vault template validation and segment sanitization", () => {
    const invalidTemplates = [
      { label: "empty string", value: "" },
      { label: "whitespace only", value: "   " },
      { label: "parent traversal", value: "../../etc/{course_code}" },
      { label: "mid-path traversal", value: "{term}/../{course_code}" },
      { label: "dot segment", value: "./{course_code}" },
      { label: "leading slash", value: "/etc/{course_code}" },
      { label: "Windows drive prefix", value: "C:/Users/{course_code}" },
      { label: "Windows backslash drive", value: "C:\\Users\\{course_code}" },
      { label: "backslash illegal char", value: "{term}\\{course_code}" },
      { label: "illegal chars <>:|?*", value: "bad:<>|?*/{course_code}" },
      { label: "unclosed open brace", value: "{term}/{course_code" },
      { label: "unmatched close brace", value: "{term}/course_code}" },
      { label: "nested brace", value: "{term/{course_code}}" },
      { label: "empty braces", value: "{}/{course_code}" },
      { label: "unknown token", value: "{unknown_token}/{course_code}" },
    ];

    it.each(invalidTemplates)(
      "rejects $label in vaultPreviewLayout, vaultPlanReorganize, and vaultExecuteReorganize",
      ({ value }) => {
        expect(() => validateCustomLayoutTemplate(value)).toThrow();
        expect(() => demoProvider.vaultPreviewLayout("custom", value)).toThrow(
          expect.objectContaining({ code: "INVALID_INPUT" }),
        );
        expect(() => demoProvider.vaultPlanReorganize("custom", value)).toThrow(
          expect.objectContaining({ code: "INVALID_INPUT" }),
        );
        expect(() =>
          demoProvider.vaultExecuteReorganize("custom", value),
        ).toThrow(expect.objectContaining({ code: "INVALID_INPUT" }));
      },
    );

    it("accepts valid custom templates including all supported tokens and messy interior slashes", () => {
      const valid =
        "{institution}/{term_year}/{term}/{course_code} - {course_name}/{module}/{category}";
      expect(validateCustomLayoutTemplate(valid)).toBe(valid);

      const preview = demoProvider.vaultPreviewLayout("custom", valid);
      expect(preview.length).toBeGreaterThan(0);

      const messy = "{term}//{course_code}/";
      expect(() =>
        demoProvider.vaultPreviewLayout("custom", messy),
      ).not.toThrow();

      const plan = demoProvider.vaultPlanReorganize(
        "custom",
        "{term_year}/{course_code}/{category}",
      );
      expect(plan.toTemplate).toBe("{term_year}/{course_code}/{category}");
      expect(plan.moves.length).toBeGreaterThan(0);
    });

    it("sanitizes segments in buildSampleLayoutPreview so raw ../ never appears", () => {
      const nodes = buildSampleLayoutPreview(
        "custom",
        "../../etc/{course_code}",
      );
      const allPaths = collectAllPreviewPaths(nodes);
      expect(allPaths.length).toBeGreaterThan(0);
      for (const path of allPaths) {
        expect(path).not.toContain("..");
        expect(path.startsWith("/")).toBe(false);
      }
    });

    it("preserves vaultRoot when vaultUpdateSettings receives empty/whitespace vaultRoot", () => {
      const originalRoot = demoProvider.vaultGetSettings().vaultRoot;
      const updated = demoProvider.vaultUpdateSettings({ vaultRoot: "   " });
      expect(updated.vaultRoot).toBe(originalRoot);
    });
  });

  describe("BUG-6 & BUG-S9: tighten normalizeDemoHost() to match Rust normalize_institution_url", () => {
    const rejectedInputs = [
      "",
      "   ",
      "not a valid url",
      "javascript:alert(1)",
      "data:text/html,<h1>x</h1>",
      "mailto:student@university.edu",
      "ftp://canvas.university.edu",
      "http://canvas.insecure.edu",
      "https://",
      "http://",
      "foobar",
      "notadomain",
      "12345",
      "canvas..edu",
      ".canvas.edu",
      "canvas.edu.",
      "user:pass@canvas.university.edu",
      "https://user:pass@canvas.university.edu",
    ];

    it.each(rejectedInputs)("rejects malformed/unsafe URL: %j", (raw) => {
      expect(() => normalizeDemoHost(raw)).toThrow(
        expect.objectContaining({ code: "INVALID_INPUT" }),
      );
      expect(() => demoProvider.authStartSsoLogin(raw)).toThrow(
        expect.objectContaining({ code: "INVALID_INPUT" }),
      );
    });

    it("accepts valid HTTPS hostnames and localhost HTTP endpoints", () => {
      expect(normalizeDemoHost("canvas.university.edu")).toEqual({
        host: "canvas.university.edu",
        origin: "https://canvas.university.edu",
      });
      expect(
        normalizeDemoHost("https://school.instructure.com/courses/123"),
      ).toEqual({
        host: "school.instructure.com",
        origin: "https://school.instructure.com",
      });
      expect(normalizeDemoHost("canvas.edu:8443/courses")).toEqual({
        host: "canvas.edu:8443",
        origin: "https://canvas.edu:8443",
      });
      expect(normalizeDemoHost("http://localhost:8080")).toEqual({
        host: "localhost:8080",
        origin: "http://localhost:8080",
      });
      expect(normalizeDemoHost("http://127.0.0.1:45678")).toEqual({
        host: "127.0.0.1:45678",
        origin: "http://127.0.0.1:45678",
      });
    });
  });

  describe("BUG-S6: validate BYO Google OAuth credentials", () => {
    it("rejects malformed Client IDs and weak/whitespace Client Secrets", () => {
      expect(() =>
        demoProvider.notebookSaveCustomOAuthConfig({
          clientId: "not-a-google-client-id",
          clientSecret: "GOCSPX-valid-secret-1234",
        }),
      ).toThrow(expect.objectContaining({ code: "INVALID_INPUT" }));

      expect(() =>
        demoProvider.notebookSaveCustomOAuthConfig({
          clientId: ".apps.googleusercontent.com",
          clientSecret: "GOCSPX-valid-secret-1234",
        }),
      ).toThrow(expect.objectContaining({ code: "INVALID_INPUT" }));

      expect(() =>
        demoProvider.notebookSaveCustomOAuthConfig({
          clientId: "12345 bad.apps.googleusercontent.com",
          clientSecret: "GOCSPX-valid-secret-1234",
        }),
      ).toThrow(expect.objectContaining({ code: "INVALID_INPUT" }));

      expect(() =>
        demoProvider.notebookSaveCustomOAuthConfig({
          clientId: "123456789-abc.apps.googleusercontent.com",
          clientSecret: "123",
        }),
      ).toThrow(expect.objectContaining({ code: "INVALID_INPUT" }));

      expect(() =>
        demoProvider.notebookSaveCustomOAuthConfig({
          clientId: "123456789-abc.apps.googleusercontent.com",
          clientSecret: "bad secret value",
        }),
      ).toThrow(expect.objectContaining({ code: "INVALID_INPUT" }));
    });

    it("accepts valid Desktop Google OAuth Client ID and Client Secret", () => {
      const status = demoProvider.notebookSaveCustomOAuthConfig({
        clientId: "1234567890-desktopclient.apps.googleusercontent.com",
        clientSecret: "GOCSPX-validsecret1234",
        quotaProjectId: "locker-demo-proj",
      });
      expect(status.usingCustomOAuthClient).toBe(true);
      expect(status.customQuotaProjectId).toBe("locker-demo-proj");
      expect(status.customClientIdPreview).toBeTruthy();
    });
  });

  describe("BUG-S7: syncStart() preserves PHIL 204 403 warning and recomputes aggregates", () => {
    it("keeps PHIL 204 403 recovery note on active sync and recomputes per-run totals", () => {
      // Sync Active (CS 101 + PHIL 204)
      demoProvider.syncStartSmart("active");
      const activeSnap = demoProvider.syncGetStatus();
      expect(activeSnap.coursesTotal).toBe(2);
      expect(activeSnap.coursesDone).toBe(2);
      expect(activeSnap.filesDownloaded).toBe(5); // CS 101 (3) + PHIL 204 (2)
      expect(activeSnap.articlesArchived).toBe(2); // CS 101 (1) + PHIL 204 (1)
      expect(activeSnap.bookmarksSaved).toBe(2); // CS 101 (2) + PHIL 204 (0)
      expect(activeSnap.status).toBe("partial");

      const philRow = activeSnap.courses.find((c) => c.courseId === 204)!;
      expect(philRow.syncStatus).toBe("partial");
      expect(philRow.message).toContain("Recovered hidden files");
      expect(philRow.warnings).toHaveLength(1);
      expect(philRow.warnings[0]).toContain("403");
      expect(
        activeSnap.warnings.some(
          (w) => w.courseId === 204 && /PHIL 204/.test(w.message),
        ),
      ).toBe(true);

      // Sync single course CS 101 -> aggregates reflect ONLY CS 101
      demoProvider.syncStart([101]);
      const singleSnap = demoProvider.syncGetStatus();
      expect(singleSnap.status).toBe("completed");
      expect(singleSnap.coursesTotal).toBe(1);
      expect(singleSnap.filesDownloaded).toBe(3);
      expect(singleSnap.articlesArchived).toBe(1);
      expect(singleSnap.bookmarksSaved).toBe(2);
      expect(singleSnap.warnings).toHaveLength(0);
    });
  });

  describe("BUG-M2 & BUG-M3: Global My Work canonical term filter & external-only attachments", () => {
    it("retains standalone Gradescope rows when filtering by canonical term label and hydrates course-linked external-only attachments", async () => {
      const timeCtx = getDemoTimeContext();
      demoProvider.connectorConnectGradescopeWebview();
      await new Promise<void>((resolve) => {
        demoProvider.connectorSyncStart(undefined, {
          onFinished: () => resolve(),
        });
      });

      // BUG-M2: Filtering by Canvas raw format ("2026 Fall") matches standalone Gradescope "Fall 2026"
      const fallEntries = demoProvider.libraryGetGlobalMyWork({
        termNames: [timeCtx.activeTermName],
      });
      expect(
        fallEntries.some(
          (e) =>
            e.isStandaloneExternal &&
            e.courseCode === "CS 4510" &&
            e.termName === timeCtx.activeTermSeasonYear,
        ),
      ).toBe(true);

      // Filtering by Season Year ("Fall 2026") also matches Canvas "2026 Fall" rows
      const seasonFirstEntries = demoProvider.libraryGetGlobalMyWork({
        termName: timeCtx.activeTermSeasonYear,
      });
      expect(seasonFirstEntries.some((e) => e.courseId === 101)).toBe(true);
      expect(seasonFirstEntries.some((e) => e.courseCode === "CS 4510")).toBe(
        true,
      );

      // BUG-M3: Course-linked external-only assignment 1003 ("Final Project Proposal") has hydrated attachments, score & graded status
      const proposal = fallEntries.find((e) => e.assignmentId === 1003)!;
      expect(proposal).toBeDefined();
      expect(proposal.score).toBe(24);
      expect(proposal.pointsPossible).toBe(25);
      expect(proposal.workflowState).toBe("graded");
      expect(proposal.attachments.map((a) => a.filename)).toEqual([
        "Graded Copy.pdf",
        "Original.pdf",
      ]);

      // Filtering by .pdf extension and filename query finds course-linked external-only submission
      const pdfFiltered = demoProvider.libraryGetGlobalMyWork({
        fileExtension: ".pdf",
        query: "Graded Copy",
      });
      expect(pdfFiltered.some((e) => e.assignmentId === 1003)).toBe(true);
    });

    it("hydrates attachments for course-linked manual local attachments on unsubmitted assignments", () => {
      demoProvider.libraryAttachLocalSubmission(1003, [
        "/Users/student/proposal-draft.pdf",
      ]);

      const pdfEntries = demoProvider.libraryGetGlobalMyWork({
        fileExtension: "pdf",
        query: "proposal-draft",
      });
      const proposal = pdfEntries.find((e) => e.assignmentId === 1003)!;
      expect(proposal).toBeDefined();
      expect(proposal.hasManualLocalSubmission).toBe(true);
      expect(proposal.attachments.map((a) => a.filename)).toEqual([
        "proposal-draft.pdf",
      ]);
    });
  });

  describe("BUG-M5: pre-seeded Gradescope showcase on CS 101 HW 01 (Rust Demo Vault parity)", () => {
    it("pre-seeds HW 01 with 95/100 Gradescope submission, rubric, autograder tests, resolved regrade, and PDFs", () => {
      const hw1 = demoProvider.libraryGetAssignmentDetail(1001);
      expect(hw1.externalPlatform).toBe("gradescope");
      expect(hw1.externalSubmissions).toHaveLength(1);

      const gs = hw1.externalSubmissions![0];
      expect(gs.platform).toBe("gradescope");
      expect(gs.score).toBe(95);
      expect(gs.maxScore).toBe(100);
      expect(gs.status).toBe("graded");
      expect(gs.files.map((f) => f.filename)).toEqual([
        "Graded Copy.pdf",
        "Original.pdf",
      ]);

      const rubric = JSON.parse(gs.rubricJson!) as {
        items: Array<{ questionTitle: string; weight: number }>;
        comments: string[];
      };
      expect(rubric.items).toHaveLength(3);
      expect(rubric.comments.length).toBeGreaterThan(0);

      const autograder = JSON.parse(gs.autograderJson!) as {
        score: number;
        max_score: number;
        output: string;
        tests: Array<{ name: string; status: string; output: string }>;
      };
      expect(autograder.score).toBe(95);
      expect(autograder.tests).toHaveLength(4);
      expect(autograder.tests.every((t) => t.output.length > 0)).toBe(true);

      const regrades = JSON.parse(gs.regradesJson!) as Array<{
        status: string;
        staffResponse: string;
      }>;
      expect(regrades).toHaveLength(1);
      expect(regrades[0].status).toBe("resolved");
      expect(regrades[0].staffResponse).toContain("20/20");

      expect(gs.feedbackMdPath).toBeTruthy();
      const fbContent = demoProvider.libraryReadTextFile(gs.feedbackMdPath!);
      expect(fbContent.content).toContain("95 / 100");
    });
  });

  describe("BUG-R10.1 & BUG-M8.5: content polish (W⊥ symbol and clean search snippets)", () => {
    it("renders W⊥ instead of raw W^perp in MATH 240 PSet 07 comment", () => {
      const pset07 = demoProvider.libraryGetAssignmentDetail(3001);
      const comment = pset07.submission?.comments[0]?.commentText ?? "";
      expect(comment).toContain("W⊥");
      expect(comment).not.toContain("W^perp");
    });

    it("strips Markdown headings and locker:// internal link syntax from search snippets", () => {
      const epistemologyRes = demoProvider.searchQuery("epistemology");
      const pageHit = epistemologyRes.hits.find(
        (h) => h.entityKind === "page" && h.entityId === "204:week-2-readings",
      );
      expect(pageHit).toBeDefined();
      expect(pageHit!.snippet).not.toContain("locker://");
      expect(pageHit!.snippet).not.toMatch(/\]\(/);
      expect(pageHit!.snippet).not.toMatch(/(?:^|\s)#\s/);

      const articleHit = epistemologyRes.hits.find(
        (h) =>
          h.entityKind === "article" && h.entityId === "res:sep-epistemology",
      );
      expect(articleHit).toBeDefined();
      expect(articleHit!.snippet).not.toMatch(/^#+\s/);
      expect(articleHit!.snippet).not.toContain("# ");

      const virtualMemRes = demoProvider.searchQuery("virtual memory");
      const week4Hit = virtualMemRes.hits.find(
        (h) => h.entityKind === "page" && h.entityId === "101:week-4-readings",
      );
      expect(week4Hit).toBeDefined();
      expect(week4Hit!.snippet).not.toContain("locker://");
      expect(week4Hit!.snippet).not.toContain("# ");
      expect(week4Hit!.snippet).not.toContain("**");
    });
  });
});
