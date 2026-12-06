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
  formatWarningStageLabel,
  isInformationalSyncNote,
  partitionSyncWarnings,
} from "../components/sync/SyncDrawer";
import { DiscoveredCoursesStrip } from "../components/sync/DiscoveredCoursesStrip";
import { SessionExpiredModal } from "../components/sync/SessionExpiredModal";
import { AppShell } from "../components/layout/AppShell";
import { TooltipProvider } from "../components/ui/tooltip";
import { createTestQueryClient, renderWithQueryClient } from "./test-utils";

describe("Sync Center UI, drawer differentiation, triage & retry flows", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useSyncStore.getState().reset();
    useUiStore.getState().reset();
  });

  it("resolves placeholder COURSE-<id> labels, renders hairline summary metrics, and reserves badges for active/failed states", async () => {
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

    // Narrow 460px drawer omits the full-page per-course scope matrix card
    expect(
      within(drawer).queryByTestId("sync-course-scope-card"),
    ).not.toBeInTheDocument();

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

    // Compact hairline summary strip (Synced, Updated, Failed, Next run)
    const metricsGrid = within(drawer).getByTestId("sync-metrics-grid");
    expect(within(metricsGrid).getByText("Synced")).toBeInTheDocument();
    expect(within(metricsGrid).getByText("1 / 4")).toBeInTheDocument();
    expect(within(metricsGrid).getByText("Updated")).toBeInTheDocument();
    expect(within(metricsGrid).getByText("15")).toBeInTheDocument();
    expect(within(metricsGrid).getByText("Failed")).toBeInTheDocument();
    expect(within(metricsGrid).getByText("Next run")).toBeInTheDocument();

    // Only the actively syncing row renders a semantic <Badge>; routine synced/pending rows use quiet text
    const badgesInDrawer = drawer.querySelectorAll('[data-slot="badge"]');
    expect(badgesInDrawer).toHaveLength(1);
    expect(badgesInDrawer[0]).toHaveTextContent("Syncing");

    // Multi-account institution metadata renders once auth-accounts query settles (demo-univ + westbridge)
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
    expect(
      await within(main).findByTestId("sync-course-scope-card"),
    ).toBeInTheDocument();
  });

  it("hides empty 0/0 telemetry strip when idle, shows ready course count, and triggers sync via sync-now-button", async () => {
    const user = userEvent.setup();
    const smartSpy = vi.spyOn(ipc, "syncStartSmart");

    renderWithQueryClient(<SyncView />);
    expect(await screen.findByText("Ready to sync")).toBeInTheDocument();
    expect(
      await screen.findByText(
        /3 courses ready for incremental read-only sync/i,
      ),
    ).toBeInTheDocument();
    expect(screen.queryByTestId("sync-metrics-grid")).not.toBeInTheDocument();
    expect(screen.getByTestId("sync-auto-schedule-row")).toBeInTheDocument();

    // Routine resting course rows render with relative timestamps/counts and zero status <Badge> pills
    expect(await screen.findByText("Intro to Systems")).toBeInTheDocument();
    expect(document.querySelectorAll('[data-slot="badge"]')).toHaveLength(0);

    // Inline Sync now action triggers smart sync
    await user.click(screen.getByTestId("sync-now-button"));
    await waitFor(() => {
      expect(smartSpy).toHaveBeenCalledWith("active", false);
    });
    smartSpy.mockRestore();
  });

  it("hides sync notes banner and sidebar badge after a clean completed sync with non-fatal notes", async () => {
    useSyncStore.setState({
      snapshot: {
        ...useSyncStore.getState().snapshot,
        runId: "run-clean-1",
        status: "completed",
        coursesTotal: 2,
        coursesDone: 2,
        filesDownloaded: 6,
        articlesArchived: 1,
        bookmarksSaved: 1,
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
    expect(screen.queryByTestId("sync-warnings-card")).not.toBeInTheDocument();
    expect(await screen.findByText("Archive up to date")).toBeInTheDocument();
    expect(screen.getByText("100%")).toBeInTheDocument();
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

    const warningsCard = await screen.findByTestId("sync-warnings-card");
    expect(
      within(warningsCard).getByText(/Needs attention \(1\)/i),
    ).toBeInTheDocument();
    expect(within(warningsCard).getByText("files · 500")).toBeInTheDocument();

    // Clicking Dismiss clears the warning card from Sync Center
    await user.click(
      within(warningsCard).getByRole("button", {
        name: "Dismiss sync warnings",
      }),
    );
    expect(screen.queryByTestId("sync-warnings-card")).not.toBeInTheDocument();
  });

  it("retries failed courses selectively via sync-retry-failed-button and handles run-level failures", async () => {
    const user = userEvent.setup();
    const startSpy = vi
      .spyOn(ipc, "syncStart")
      .mockResolvedValue({ runId: "run-retry-1" });

    useSyncStore.setState({
      snapshot: {
        ...useSyncStore.getState().snapshot,
        runId: "run-fail-1",
        status: "failed",
        coursesTotal: 2,
        coursesDone: 1,
        filesDownloaded: 3,
        courses: [
          {
            courseId: 101,
            institutionId: "demo-univ",
            institutionName: "Pacific Tech (Demo)",
            courseCode: "CS 101",
            courseName: "Intro to Systems",
            syncStatus: "synced",
            stage: "done",
            message: "Synced cleanly",
            filesDownloaded: 3,
            articlesArchived: 0,
            bookmarksSaved: 0,
            warnings: [],
          },
          {
            courseId: 204,
            institutionId: "demo-univ",
            institutionName: "Pacific Tech (Demo)",
            courseCode: "PHIL 204",
            courseName: "Epistemology & Ethics",
            syncStatus: "error",
            stage: "downloads",
            message: "Network timeout while downloading packet.pdf",
            filesDownloaded: 0,
            articlesArchived: 0,
            bookmarksSaved: 0,
            warnings: ["Failed to download packet.pdf (504)"],
          },
        ],
        warnings: [
          {
            runId: "run-fail-1",
            accountId: "demo-univ",
            courseId: 204,
            stage: "downloads",
            message: "Failed to download packet.pdf (504)",
          },
        ],
      },
    });

    renderWithQueryClient(<SyncView />);

    expect(await screen.findByText("Sync interrupted")).toBeInTheDocument();
    const metricsGrid = screen.getByTestId("sync-metrics-grid");
    expect(within(metricsGrid).getByText("Failed")).toBeInTheDocument();
    expect(within(metricsGrid).getByText("1")).toBeInTheDocument();

    // Only the failed course row shows a semantic Failed badge
    const badges = document.querySelectorAll('[data-slot="badge"]');
    expect(badges).toHaveLength(1);
    expect(badges[0]).toHaveTextContent("Failed");

    const retryBtn = screen.getByTestId("sync-retry-failed-button");
    await user.click(retryBtn);

    await waitFor(() => {
      expect(startSpy).toHaveBeenCalledWith([204]);
    });

    startSpy.mockRestore();
  });

  it("filters courses by institution in multi-account setups and renders sync-institution-empty when an institution has zero synced courses", async () => {
    const user = userEvent.setup();
    demoProvider.authConnectPat("canvas.extension.edu", "pat_ext_999");

    renderWithQueryClient(<SyncView />);

    // Wait for both accounts to populate the institution filter group
    const filterGroup = await screen.findByRole("group", {
      name: "Filter by institution",
    });
    expect(within(filterGroup).getByText("All")).toBeInTheDocument();

    // Pacific Tech has 3 courses; newly connected canvas.extension.edu has 0 synced courses
    const extFilterBtn = within(filterGroup).getByRole("button", {
      name: /canvas\.extension\.edu/i,
    });
    await user.click(extFilterBtn);

    const emptyState = await screen.findByTestId("sync-institution-empty");
    expect(
      within(emptyState).getByText(
        /No courses synced for canvas\.extension\.edu yet/i,
      ),
    ).toBeInTheDocument();

    // Clicking Show all restores the full course ledger
    await user.click(
      within(emptyState).getByRole("button", { name: /Show all/i }),
    );
    expect(
      screen.queryByTestId("sync-institution-empty"),
    ).not.toBeInTheDocument();
    expect(screen.getByText("Intro to Systems")).toBeInTheDocument();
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

  it("classifies informational fallback notes separately from actionable sync warnings and formats plain-text stage labels", () => {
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

    expect(
      formatWarningStageLabel(
        "embedded_files",
        "Embedded file 9921 could not be resolved (HTTP 403)",
      ),
    ).toBe("files · 403");
    expect(
      formatWarningStageLabel(
        "downloads",
        "Failed to download lecture-07.pdf (503)",
      ),
    ).toBe("downloads · 503");
    expect(formatWarningStageLabel("pages", "Pages index restricted")).toBe(
      "pages",
    );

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

  it("prioritizes Needs attention issues above collapsed Skipped & notes with plain-text stage labels and zero badges", async () => {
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
      within(card).getByText(/Needs attention \(2\)/i),
    ).toBeInTheDocument();
    expect(within(card).getByText(/3 notes/i)).toBeInTheDocument();

    // Zero <Badge> pills inside the warnings ledger
    expect(card.querySelectorAll('[data-slot="badge"]')).toHaveLength(0);

    // Actionable issues are immediately visible with plain-text stage · status labels
    const issuesList = within(card).getByTestId("sync-actionable-warnings");
    expect(
      within(issuesList).getByText("Failed to download lecture-07.pdf (503)"),
    ).toBeInTheDocument();
    expect(within(issuesList).getByText("downloads · 503")).toBeInTheDocument();
    expect(
      within(issuesList).getByText(
        "Embedded file 4412 (Midterm Review) inaccessible (HTTP 403)",
      ),
    ).toBeInTheDocument();
    expect(within(issuesList).getByText("files · 403")).toBeInTheDocument();

    // Informational fallback notes are collapsed by default under "Skipped & notes"
    const notesSection = within(card).getByTestId("sync-informational-notes");
    const notesToggle = within(notesSection).getByRole("button", {
      name: /Skipped & notes \(3\)/i,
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

  it("collapses informational fallback notes by default when zero actionable issues exist, toggles cleanly, and supports dismissing", async () => {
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
      within(card).queryByTestId("sync-actionable-warnings"),
    ).not.toBeInTheDocument();

    const notesSection = within(card).getByTestId("sync-informational-notes");
    const notesToggle = within(notesSection).getByRole("button", {
      name: /Skipped & notes \(2\)/i,
    });
    // Collapsed by default so routine 403/locked tab notices never look like a wall of errors
    expect(
      within(notesSection).queryByText(/PHIL 204: Files tab restricted/i),
    ).not.toBeInTheDocument();

    await user.click(notesToggle);
    expect(
      within(notesSection).getByText(/PHIL 204: Files tab restricted/i),
    ).toBeInTheDocument();
    expect(within(notesSection).getByText("files · 403")).toBeInTheDocument();
    expect(
      within(notesSection).getByText(/Pages index restricted/i),
    ).toBeInTheDocument();

    await user.click(
      within(card).getByRole("button", { name: "Dismiss sync warnings" }),
    );
    expect(screen.queryByTestId("sync-warnings-card")).not.toBeInTheDocument();
  });

  it("supports inline quick-select in DiscoveredCoursesStrip and clean Cancel / Re-authenticate actions in SessionExpiredModal", async () => {
    const user = userEvent.setup();
    const addSpy = vi
      .spyOn(ipc, "syncAddCourses")
      .mockResolvedValue({ runId: "run-sel-1" });

    renderWithQueryClient(
      <DiscoveredCoursesStrip
        discoveredCourses={[
          {
            accountId: "demo-univ",
            institutionName: "Pacific Tech (Demo)",
            canvasCourseId: 220,
            courseCode: "CS 220",
            name: "Distributed Systems",
            termName: "Fall 2026",
            instructorNames: [],
            activityReason: "Active term",
            discoveredAt: "2026-09-05T12:00:00Z",
          },
          {
            accountId: "demo-univ",
            institutionName: "Pacific Tech (Demo)",
            canvasCourseId: 250,
            courseCode: "STAT 250",
            name: "Probability Theory",
            termName: "Fall 2026",
            instructorNames: [],
            activityReason: "Active term",
            discoveredAt: "2026-09-05T12:00:00Z",
          },
        ]}
      />,
    );

    const strip = screen.getByTestId("discovered-courses-strip");
    // Deselect STAT 250 inline -> button updates to Add & Sync (1) and only adds CS 220
    await user.click(within(strip).getByLabelText("Select STAT 250"));
    const addBtn = within(strip).getByRole("button", {
      name: /Add & Sync \(1\)/i,
    });
    await user.click(addBtn);

    await waitFor(() => {
      expect(addSpy).toHaveBeenCalledWith("demo-univ", [220]);
    });
    addSpy.mockRestore();

    // SessionExpiredModal single-section dialog supports direct Cancel dismissal
    useSyncStore.getState().handleAuthRequired({
      runId: "run-exp-1",
      institutionName: "Pacific Tech (Demo)",
      institutionUrl: "https://canvas.pacifictech.edu",
      reason: "Session expired during module sync",
    });

    renderWithQueryClient(<SessionExpiredModal />);
    expect(screen.getByText("Your school session expired")).toBeInTheDocument();
    expect(screen.getByText("Pacific Tech (Demo)")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(useSyncStore.getState().sessionExpired).toBeNull();
  });
});
