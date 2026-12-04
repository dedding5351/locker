import { beforeEach, describe, expect, it, vi } from "vitest";
import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { demoProvider } from "../lib/demo-provider";
import { ipc } from "../lib/ipc";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";
import {
  SyncDrawer,
  SyncView,
  isInformationalSyncNote,
  partitionSyncWarnings,
} from "../components/sync/SyncDrawer";
import { AppShell } from "../components/layout/AppShell";
import { TooltipProvider } from "../components/ui/tooltip";
import { createTestQueryClient, renderWithQueryClient } from "./test-utils";

describe("Sync Center UI & metadata resolution", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useSyncStore.getState().reset();
    useUiStore.getState().reset();
  });

  it("resolves placeholder COURSE-<id> labels from cached remote courses and displays active sync progress cleanly", async () => {
    const queryClient = createTestQueryClient();
    queryClient.setQueryData(
      ["remote-courses", "westbridge"],
      [
        {
          id: 34403,
          accountId: "westbridge",
          localCourseId: 34403,
          courseCode: "CS-5510",
          name: "Graduate Algorithms",
          termId: 1,
          termName: "Fall 2025",
          enrollmentState: "completed",
          workflowState: "available",
          startAt: null,
          endAt: null,
          instructorNames: [],
          accessRestricted: false,
          alreadyAdded: false,
          alreadySynced: false,
          syncStatus: null,
          lastSyncedAt: null,
        },
        {
          id: 95614,
          accountId: "westbridge",
          localCourseId: 95614,
          courseCode: "CS-5200",
          name: "Graduate Intro to Operating Systems",
          termId: 2,
          termName: "Spring 2026",
          enrollmentState: "active",
          workflowState: "available",
          startAt: null,
          endAt: null,
          instructorNames: [],
          accessRestricted: false,
          alreadyAdded: false,
          alreadySynced: false,
          syncStatus: null,
          lastSyncedAt: null,
        },
      ],
    );

    useSyncStore.setState({
      snapshot: {
        ...useSyncStore.getState().snapshot,
        runId: "run-99",
        status: "running",
        activeAccountId: "westbridge",
        activeCourseId: 216318,
        activeCourseName: "Distributed Networking - CS-5210-O01, OCY",
        stage: "modules",
        message: "Syncing course modules and sequence...",
        coursesTotal: 4,
        coursesDone: 1,
        filesDownloaded: 8,
        articlesArchived: 2,
        bookmarksSaved: 5,
        courses: [
          {
            courseId: 34403,
            institutionId: "westbridge",
            institutionName: "westbridge.instructure.com",
            courseCode: "COURSE-34403",
            courseName: "Course 34403",
            syncStatus: "synced",
            stage: "done",
            message: "Course synced",
            filesDownloaded: 5,
            articlesArchived: 1,
            bookmarksSaved: 2,
            warnings: [],
          },
          {
            courseId: 216318,
            institutionId: "westbridge",
            institutionName: "westbridge.instructure.com",
            courseCode: "COURSE-216318",
            courseName: "Distributed Networking - CS-5210-O01, OCY",
            syncStatus: "syncing",
            stage: "modules",
            message: "Syncing course modules and sequence...",
            filesDownloaded: 3,
            articlesArchived: 1,
            bookmarksSaved: 3,
            warnings: [],
          },
          {
            courseId: 95614,
            institutionId: "westbridge",
            institutionName: "westbridge.instructure.com",
            courseCode: "COURSE-95614",
            courseName: "Course 95614",
            syncStatus: "pending",
            stage: null,
            message: null,
            filesDownloaded: 0,
            articlesArchived: 0,
            bookmarksSaved: 0,
            warnings: [],
          },
          {
            courseId: 88801,
            institutionId: "westbridge",
            institutionName: "westbridge.instructure.com",
            courseCode: "COURSE-88801",
            courseName: "Course 88801",
            syncStatus: "pending",
            stage: null,
            message: null,
            filesDownloaded: 0,
            articlesArchived: 0,
            bookmarksSaved: 0,
            warnings: [],
          },
        ],
        warnings: [],
      },
    });
    useUiStore.getState().setSyncDrawerOpen(true);

    render(
      <QueryClientProvider client={queryClient}>
        <TooltipProvider delayDuration={0}>
          <SyncDrawer />
        </TooltipProvider>
      </QueryClientProvider>,
    );

    const drawer = screen.getByRole("dialog", { name: "Sync Center Drawer" });
    expect(within(drawer).getByText("Syncing archive")).toBeInTheDocument();
    expect(within(drawer).getByText("1 of 4 courses")).toBeInTheDocument();
    expect(within(drawer).getByText("25%")).toBeInTheDocument();

    // Resolved real names from cached remote-courses replace COURSE-34403 and COURSE-95614
    expect(within(drawer).getByText("Graduate Algorithms")).toBeInTheDocument();
    expect(within(drawer).getByText("CS-5510")).toBeInTheDocument();
    expect(
      within(drawer).getByText("Graduate Intro to Operating Systems"),
    ).toBeInTheDocument();
    expect(within(drawer).queryByText("COURSE-34403")).not.toBeInTheDocument();
    expect(within(drawer).queryByText("COURSE-216318")).not.toBeInTheDocument();

    // Truly unknown pending course uses readable fallback instead of raw COURSE-88801
    expect(within(drawer).getByText("Course #88801")).toBeInTheDocument();
    expect(within(drawer).queryByText("COURSE-88801")).not.toBeInTheDocument();

    // Unified container-adaptive metric strip renders cleanly
    const metricsGrid = within(drawer).getByTestId("sync-metrics-grid");
    expect(within(metricsGrid).getByText("Files & PDFs")).toBeInTheDocument();
    expect(within(metricsGrid).getByText("8")).toBeInTheDocument();
    expect(within(metricsGrid).getByText("2")).toBeInTheDocument();
    expect(within(metricsGrid).getByText("5")).toBeInTheDocument();

    // Multi-account badge renders cleanly once auth-accounts query settles (demo-univ + westbridge)
    expect(
      (await within(drawer).findAllByTestId("sync-institution-badge")).length,
    ).toBe(4);
  });

  it("opens full Sync Center page from the Sync Drawer expand action", async () => {
    const user = userEvent.setup();
    useUiStore.getState().setSyncDrawerOpen(true);
    renderWithQueryClient(<AppShell />);

    const drawer = await screen.findByRole("dialog", {
      name: "Sync Center Drawer",
    });
    await user.click(
      within(drawer).getByRole("button", { name: "Open full Sync Center" }),
    );

    expect(useUiStore.getState().syncDrawerOpen).toBe(false);
    expect(useUiStore.getState().activeView).toBe("sync");
    const main = screen.getByRole("main");
    expect(
      within(main).getByRole("heading", { name: "Sync Center" }),
    ).toBeInTheDocument();
  });

  it("hides empty 0/0 telemetry strip when idle and shows ready course count", async () => {
    renderWithQueryClient(<SyncView />);
    expect(await screen.findByText("Ready to sync")).toBeInTheDocument();
    expect(
      await screen.findByText(
        /3 courses ready for incremental read-only sync/i,
      ),
    ).toBeInTheDocument();
    expect(screen.queryByTestId("sync-metrics-grid")).not.toBeInTheDocument();
  });

  it("hides sync notes banner and sidebar badge after a clean completed sync with non-fatal notes", async () => {
    useSyncStore.setState({
      snapshot: {
        ...useSyncStore.getState().snapshot,
        runId: "run-clean-1",
        status: "completed",
        coursesTotal: 1,
        coursesDone: 1,
        warnings: [
          {
            runId: "run-clean-1",
            accountId: "westbridge",
            courseId: 216318,
            stage: "pages",
            message:
              "Pages disabled or not enabled for this course — fetching any pages linked from Modules instead",
          },
        ],
      },
    });
    useUiStore.getState().setActiveView("sync");
    renderWithQueryClient(<AppShell />);

    const nav = screen.getByRole("complementary", {
      name: "Primary navigation",
    });
    const syncNavButton = within(nav).getByRole("button", {
      name: /Sync Center/i,
    });
    expect(within(syncNavButton).queryByText("1")).not.toBeInTheDocument();
    expect(
      screen.queryByText(/Sync notes and warnings/i),
    ).not.toBeInTheDocument();
  });

  it("clears sidebar warning badge upon viewing Sync Center and allows dismissing partial-run warnings", async () => {
    const user = userEvent.setup();
    useSyncStore.setState({
      snapshot: {
        ...useSyncStore.getState().snapshot,
        runId: "run-partial-1",
        status: "partial",
        coursesTotal: 1,
        coursesDone: 1,
        warnings: [
          {
            runId: "run-partial-1",
            accountId: "westbridge",
            courseId: 216318,
            stage: "files",
            message: "Failed to download syllabus.pdf (500)",
          },
        ],
      },
    });
    useUiStore.getState().setActiveView("home");
    renderWithQueryClient(<AppShell />);

    const nav = screen.getByRole("complementary", {
      name: "Primary navigation",
    });
    const syncNavButton = within(nav).getByRole("button", {
      name: /Sync Center/i,
    });
    // Unseen partial warning shows badge in the left-hand sidebar while on Home
    expect(within(syncNavButton).getByText("1")).toBeInTheDocument();

    // Navigating to Sync Center acknowledges the warning and clears the sidebar badge
    await user.click(syncNavButton);
    expect(within(syncNavButton).queryByText("1")).not.toBeInTheDocument();
    expect(screen.getByText("Sync notes and warnings (1)")).toBeInTheDocument();

    // Clicking Dismiss clears the warning card from Sync Center
    await user.click(
      screen.getByRole("button", { name: "Dismiss sync warnings" }),
    );
    expect(
      screen.queryByText(/Sync notes and warnings/i),
    ).not.toBeInTheDocument();
  });

  it("renders connected External Platforms deck, live external sync progress banner with Cancel button, and Left Rail activity pill", async () => {
    const user = userEvent.setup();
    const gsAccount = demoProvider.connectorConnectGradescopeWebview();
    const gsSecondary = demoProvider.connectorConnectGradescopeWebview(
      "https://gradescope.ca",
    );

    useSyncStore.setState({
      externalSnapshot: {
        ...useSyncStore.getState().externalSnapshot,
        runId: "ext-run-99",
        status: "running",
        startedAt: new Date().toISOString(),
        platform: "gradescope",
        accountId: gsAccount.id,
        accountName: "Gradescope",
        activeCourseName: "CS 101 · Intro to Systems",
        activeItemLabel: "HW 3 — Graded Copy.pdf",
        coursesDone: 1,
        coursesTotal: 3,
        itemsDone: 2,
        itemsTotal: 6,
        filesDownloaded: 4,
        submissionsSynced: 2,
        message: "Fetching HW 3 graded PDF…",
        warnings: [],
        summary: null,
        errorMessage: null,
      },
    });
    useUiStore.getState().setActiveView("home");
    renderWithQueryClient(<AppShell />);

    // Left Rail shows pulsing Sync Center badge AND Background Sync Activity Pill
    const nav = screen.getByRole("complementary", {
      name: "Primary navigation",
    });
    const syncNavButton = within(nav).getByRole("button", {
      name: /Sync Center/i,
    });
    expect(within(syncNavButton).getByText("2")).toBeInTheDocument();

    const activityPill = within(nav).getByTestId("rail-sync-activity-pill");
    expect(within(activityPill).getByText("Gradescope")).toBeInTheDocument();
    expect(
      within(activityPill).getByText("HW 3 — Graded Copy.pdf"),
    ).toBeInTheDocument();

    // Clicking the activity pill navigates straight into Sync Center
    await user.click(activityPill);
    expect(useUiStore.getState().activeView).toBe("sync");

    // Live External Sync Status Banner renders message, progress, counters, and Cancel
    const banner = await screen.findByTestId("external-sync-status-banner");
    expect(within(banner).getByText("Syncing Gradescope")).toBeInTheDocument();
    expect(
      within(banner).getByText("Fetching HW 3 graded PDF…"),
    ).toBeInTheDocument();
    expect(within(banner).getByText("2 of 6 items")).toBeInTheDocument();
    expect(within(banner).getByText("33%")).toBeInTheDocument();

    // External Platforms Sync Deck renders connected accounts + Sync All External + Map Courses
    const extCard = await screen.findByTestId("sync-external-platforms-card");
    expect(
      within(extCard).getByRole("button", { name: /Sync All External/i }),
    ).toBeInTheDocument();
    expect(
      within(extCard).getByTestId(`sync-external-account-${gsAccount.id}`),
    ).toBeInTheDocument();
    expect(
      within(extCard).getByTestId(`sync-external-account-${gsSecondary.id}`),
    ).toBeInTheDocument();

    // Clicking Cancel invokes ipc.connectorSyncCancel and transitions banner to cancelled
    const cancelSpy = vi.spyOn(ipc, "connectorSyncCancel").mockResolvedValue({
      ...useSyncStore.getState().externalSnapshot,
      status: "cancelled",
      finishedAt: new Date().toISOString(),
      activeItemLabel: null,
      message: "External sync cancelled.",
    });

    await user.click(within(banner).getByRole("button", { name: /^Cancel$/i }));
    await waitFor(() => {
      expect(cancelSpy).toHaveBeenCalledTimes(1);
    });
    expect(
      await within(banner).findByText("External sync cancelled"),
    ).toBeInTheDocument();

    // Clicking Map Courses opens the global ExternalCourseMappingDialog
    const gsRow = within(extCard).getByTestId(
      `sync-external-account-${gsAccount.id}`,
    );
    await user.click(
      within(gsRow).getByRole("button", { name: /Map Courses/i }),
    );
    expect(
      await screen.findByTestId("external-course-mapping-dialog"),
    ).toBeInTheDocument();

    cancelSpy.mockRestore();
  });

  it("classifies informational fallback notes separately from actionable sync warnings", () => {
    const informationalMessages = [
      "Pages disabled or not enabled for this course — fetching front page and any pages linked from Modules instead",
      "Pages index restricted — fetching front page and pages linked from Modules instead",
      "Files tab restricted — harvesting files from Modules, Pages, and Assignments instead",
      "Files tab unavailable — harvesting files from Modules, Pages, and Assignments instead",
      "PHIL 204: Files tab restricted by instructor (HTTP 403) — recovered 2 files directly from Modules and Pages.",
      "Files tab disabled by professor (403) — recovered 2 files from Modules & Pages instead.",
      "Modules not enabled for this course — continuing with remaining course surfaces",
      "Assignments tab restricted — skipping assignments",
      "Announcements unavailable for this course",
      "Discussions tab restricted for this course",
      "Skipped CS 101 — Demo Vault course is offline",
    ];
    for (const message of informationalMessages) {
      expect(isInformationalSyncNote(message)).toBe(true);
    }

    const actionableMessages = [
      "Failed to download syllabus.pdf (500)",
      "Download failed for lecture-04.pdf: External download DNS resolution failed",
      "Embedded file 9921 (Week 2 Slides) could not be resolved (HTTP 403)",
      "Embedded file 9922 (Lab Handout) not found (HTTP 404)",
      "Skipped CS 201 — account `Westbridge` is disconnected",
      "Course sync failed: Canvas session expired",
      "Vault filesystem operation failed: Too many open files",
      "",
    ];
    for (const message of actionableMessages) {
      expect(isInformationalSyncNote(message)).toBe(false);
    }

    const partitioned = partitionSyncWarnings([
      {
        runId: "run-mix",
        courseId: 101,
        stage: "pages",
        message: informationalMessages[0],
      },
      {
        runId: "run-mix",
        courseId: 101,
        stage: "downloads",
        message: actionableMessages[0],
      },
      {
        runId: "run-mix",
        courseId: 102,
        stage: "files",
        message: informationalMessages[2],
      },
    ]);
    expect(partitioned.issues.map((w) => w.message)).toEqual([
      actionableMessages[0],
    ]);
    expect(partitioned.notes.map((w) => w.message)).toEqual([
      informationalMessages[0],
      informationalMessages[2],
    ]);
  });

  it("prioritizes actionable warnings above collapsed informational fallback notes when both are present", async () => {
    const user = userEvent.setup();
    useSyncStore.setState({
      snapshot: {
        ...useSyncStore.getState().snapshot,
        runId: "run-mixed-1",
        status: "partial",
        coursesTotal: 3,
        coursesDone: 3,
        warnings: [
          {
            runId: "run-mixed-1",
            accountId: "westbridge",
            courseId: 101,
            stage: "pages",
            message:
              "Pages disabled or not enabled for this course — fetching front page and any pages linked from Modules instead",
          },
          {
            runId: "run-mixed-1",
            accountId: "westbridge",
            courseId: 101,
            stage: "downloads",
            message: "Failed to download lecture-07.pdf (503)",
          },
          {
            runId: "run-mixed-1",
            accountId: "westbridge",
            courseId: 102,
            stage: "files",
            message:
              "Files tab restricted — harvesting files from Modules, Pages, and Assignments instead",
          },
          {
            runId: "run-mixed-1",
            accountId: "westbridge",
            courseId: 103,
            stage: "embedded_files",
            message:
              "Embedded file 4412 (Midterm Review) inaccessible (HTTP 403)",
          },
          {
            runId: "run-mixed-1",
            accountId: "westbridge",
            courseId: 103,
            stage: "files",
            message:
              "Files tab unavailable — harvesting files from Modules, Pages, and Assignments instead",
          },
        ],
      },
    });

    renderWithQueryClient(<SyncView />);

    const card = await screen.findByTestId("sync-warnings-card");
    expect(
      within(card).getByText("Sync warnings (2) · 3 notes"),
    ).toBeInTheDocument();

    // Actionable issues are immediately visible at the top
    const issuesList = within(card).getByTestId("sync-actionable-warnings");
    expect(
      within(issuesList).getByText("Failed to download lecture-07.pdf (503)"),
    ).toBeInTheDocument();
    expect(
      within(issuesList).getByText(
        "Embedded file 4412 (Midterm Review) inaccessible (HTTP 403)",
      ),
    ).toBeInTheDocument();

    // Informational fallback notes are separated into a collapsed subsection by default
    const notesSection = within(card).getByTestId("sync-informational-notes");
    const notesToggle = within(notesSection).getByRole("button", {
      name: /Course tab fallbacks & notes \(3\)/i,
    });
    expect(notesToggle).toBeInTheDocument();
    expect(
      within(notesSection).queryByText(/Files tab restricted/i),
    ).not.toBeInTheDocument();

    // Expanding the subsection reveals the fallback notes
    await user.click(notesToggle);
    expect(
      within(notesSection).getByText(/Pages disabled or not enabled/i),
    ).toBeInTheDocument();
    expect(
      within(notesSection).getByText(/Files tab restricted/i),
    ).toBeInTheDocument();
    expect(
      within(notesSection).getByText(/Files tab unavailable/i),
    ).toBeInTheDocument();

    // Dismiss button clears the entire card
    await user.click(
      within(card).getByRole("button", { name: "Dismiss sync warnings" }),
    );
    expect(screen.queryByTestId("sync-warnings-card")).not.toBeInTheDocument();
  });

  it("renders informational fallback notes cleanly without warning framing when zero actionable issues exist, and supports dismissing", async () => {
    const user = userEvent.setup();
    useSyncStore.setState({
      snapshot: {
        ...useSyncStore.getState().snapshot,
        runId: "run-notes-only-1",
        status: "partial",
        coursesTotal: 2,
        coursesDone: 2,
        warnings: [
          {
            runId: "run-notes-only-1",
            accountId: "demo-univ",
            courseId: 204,
            stage: "files",
            message:
              "PHIL 204: Files tab restricted by instructor (HTTP 403) — recovered 2 files directly from Modules and Pages.",
          },
          {
            runId: "run-notes-only-1",
            accountId: "westbridge",
            courseId: 205,
            stage: "pages",
            message:
              "Pages index restricted — fetching front page and pages linked from Modules instead",
          },
        ],
      },
    });

    renderWithQueryClient(<SyncView />);

    const card = await screen.findByTestId("sync-warnings-card");
    expect(
      within(card).getByText("Course tab fallbacks & notes (2)"),
    ).toBeInTheDocument();
    expect(
      within(card).queryByTestId("sync-actionable-warnings"),
    ).not.toBeInTheDocument();

    const notesList = within(card).getByTestId("sync-informational-notes");
    expect(
      within(notesList).getByText(/PHIL 204: Files tab restricted/i),
    ).toBeInTheDocument();
    expect(
      within(notesList).getByText(/Pages index restricted/i),
    ).toBeInTheDocument();

    await user.click(
      within(card).getByRole("button", { name: "Dismiss sync warnings" }),
    );
    expect(screen.queryByTestId("sync-warnings-card")).not.toBeInTheDocument();
  });
});
