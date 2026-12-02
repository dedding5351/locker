import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppShell } from "../components/layout/AppShell";
import { CourseHub } from "../components/course/CourseHub";
import { demoProvider } from "../lib/demo-provider";
import { ipc } from "../lib/ipc";
import type {
  CanvasAccount,
  CourseOverview,
  CourseSummary,
  DashboardSummary,
} from "../lib/types";
import { useSyncStore } from "../stores/sync-store";
import { readStoredArchiveViewMode, useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

function makeCourse(overrides: Partial<CourseSummary>): CourseSummary {
  return {
    id: 1,
    canvasCourseId: 1,
    institutionId: "northstate",
    institutionName: "canvas.northstate.edu",
    institutionBaseUrl: "https://canvas.northstate.edu",
    courseCode: "BUSN 30100",
    name: "Organizational Strategy",
    termId: 1,
    termName: "2026.04",
    enrollmentState: "active",
    workflowState: "available",
    startAt: null,
    endAt: null,
    instructorNames: [],
    accentHue: 220,
    selectedForSync: true,
    syncStatus: "synced",
    lastSyncedAt: "2026-11-29T18:00:00Z",
    modulesCount: 0,
    filesCount: 0,
    linkedResourcesCount: 0,
    assignmentsCount: 0,
    submissionsCount: 0,
    postsCount: 0,
    ...overrides,
  };
}

function buildMultiInstitutionFixture(): {
  accounts: CanvasAccount[];
  courses: CourseSummary[];
  dashboard: DashboardSummary;
} {
  const accounts: CanvasAccount[] = [
    {
      id: "northstate",
      baseUrl: "https://canvas.northstate.edu",
      displayName: "canvas.northstate.edu",
      authMethod: "sso_cookie",
      sessionState: "connected",
      canvasUserId: 10,
      userName: "Jordan Lee",
      userEmail: "jlee@northstate.edu",
      userAvatarUrl: null,
      lastVerifiedAt: "2026-11-29T18:30:00Z",
      lastSyncedAt: "2026-11-29T18:30:00Z",
      createdAt: "2026-09-01T00:00:00Z",
      syncedCoursesCount: 2,
    },
    {
      id: "westbridge",
      baseUrl: "https://westbridge.instructure.com",
      displayName: "westbridge.instructure.com",
      authMethod: "pat",
      sessionState: "connected",
      canvasUserId: 20,
      userName: "Jordan Lee",
      userEmail: "jlee@westbridge.edu",
      userAvatarUrl: null,
      lastVerifiedAt: "2026-11-29T17:00:00Z",
      lastSyncedAt: "2026-11-29T17:00:00Z",
      createdAt: "2021-01-10T00:00:00Z",
      syncedCoursesCount: 4,
    },
  ];

  const courses: CourseSummary[] = [
    makeCourse({
      id: 8001,
      canvasCourseId: 8001,
      institutionId: "northstate",
      institutionName: "canvas.northstate.edu",
      institutionBaseUrl: "https://canvas.northstate.edu",
      courseCode: "BUSN 30100 01,02,03 Organizational Strategy",
      name: "BUSN 30100 01,02,03 (Autumn 2026) Organizational Strategy",
      termId: 202604,
      termName: "2026.04",
      enrollmentState: "active",
      workflowState: "available",
      instructorNames: ["Prof. Claire Donovan", "Prof. Owen Mercer"],
      accentHue: 225,
      syncStatus: "synced",
      lastSyncedAt: "2026-11-29T18:25:00Z",
      modulesCount: 10,
      filesCount: 30,
      linkedResourcesCount: 12,
      assignmentsCount: 9,
      submissionsCount: 8,
      postsCount: 5,
    }),
    makeCourse({
      id: 8002,
      canvasCourseId: 8002,
      institutionId: "northstate",
      institutionName: "canvas.northstate.edu",
      institutionBaseUrl: "https://canvas.northstate.edu",
      courseCode: "BUSN 40200 01,02,03 Applied AI Foundations",
      name: "BUSN 40200 01,02,03 (Autumn 2026) Applied AI Foundations",
      termId: 202604,
      termName: "2026.04",
      enrollmentState: "active",
      workflowState: "available",
      instructorNames: ["Dr. Hannah Brooks"],
      accentHue: 260,
      syncStatus: "pending",
      lastSyncedAt: null,
      modulesCount: 16,
      filesCount: 20,
      linkedResourcesCount: 6,
      assignmentsCount: 8,
      submissionsCount: 8,
      postsCount: 2,
    }),
    // Sticky enrollmentState = "active" on historical 2019-2021 Westbridge Tech courses
    makeCourse({
      id: 9001,
      canvasCourseId: 9001,
      institutionId: "westbridge",
      institutionName: "westbridge.instructure.com",
      institutionBaseUrl: "https://westbridge.instructure.com",
      courseCode: "CS-5210-O01, OCY",
      name: "CS-5210-O01, OCY Distributed Networking",
      termId: 202101,
      termName: "Spring 2021",
      enrollmentState: "active",
      workflowState: "available",
      instructorNames: ["Prof. Victor Alvarez"],
      accentHue: 175,
      syncStatus: "synced",
      lastSyncedAt: "2026-11-28T12:00:00Z",
      modulesCount: 12,
      filesCount: 30,
      linkedResourcesCount: 8,
      assignmentsCount: 8,
      submissionsCount: 25,
      postsCount: 4,
    }),
    makeCourse({
      id: 9002,
      canvasCourseId: 9002,
      institutionId: "westbridge",
      institutionName: "westbridge.instructure.com",
      institutionBaseUrl: "https://westbridge.instructure.com",
      courseCode: "CS-5320-O01",
      name: "CS-5320-O01 CS5320: Software Architecture & Design",
      termId: 202001,
      termName: "Spring 2020",
      enrollmentState: "active",
      workflowState: "available",
      instructorNames: ["Prof. Arthur Bennett"],
      accentHue: 295,
      syncStatus: "synced",
      lastSyncedAt: "2026-11-28T11:00:00Z",
      modulesCount: 8,
      filesCount: 50,
      linkedResourcesCount: 14,
      assignmentsCount: 6,
      submissionsCount: 20,
      postsCount: 3,
    }),
    makeCourse({
      id: 9003,
      canvasCourseId: 9003,
      institutionId: "westbridge",
      institutionName: "westbridge.instructure.com",
      institutionBaseUrl: "https://westbridge.instructure.com",
      courseCode: "CS-4120-A",
      name: "Automata and Complexity",
      termId: 201903,
      termName: "Fall 2019",
      enrollmentState: "active",
      workflowState: "available",
      instructorNames: ["Dr. Kevin Wu"],
      accentHue: 35,
      syncStatus: "synced",
      lastSyncedAt: "2026-11-28T10:00:00Z",
      modulesCount: 6,
      filesCount: 120,
      linkedResourcesCount: 20,
      assignmentsCount: 10,
      submissionsCount: 22,
      postsCount: 1,
    }),
    makeCourse({
      id: 9004,
      canvasCourseId: 9004,
      institutionId: "westbridge",
      institutionName: "westbridge.instructure.com",
      institutionBaseUrl: "https://westbridge.instructure.com",
      courseCode: "MATH-3110-K",
      name: "Applied Combinatorics",
      termId: 201901,
      termName: "Spring 2019",
      enrollmentState: "completed",
      workflowState: "completed",
      instructorNames: ["Dr. Samuel Foster"],
      accentHue: 140,
      syncStatus: "synced",
      lastSyncedAt: "2026-11-28T09:00:00Z",
      modulesCount: 5,
      filesCount: 154,
      linkedResourcesCount: 20,
      assignmentsCount: 12,
      submissionsCount: 18,
      postsCount: 2,
    }),
  ];

  // Northstate readings: (30+12) + (20+6) = 68; submissions: 8 + 8 = 16
  // Westbridge Tech readings: (30+8) + (50+14) + (120+20) + (154+20) = 416; submissions: 25+20+22+18 = 85
  // Combined: 484 readings, 101 submissions, 5 archived + 1 pending sync
  const dashboard: DashboardSummary = {
    coursesArchived: 5,
    totalFiles: 404,
    totalArchivedArticles: 80,
    totalBookmarks: 12,
    totalSubmissions: 101,
    lastSyncedAt: "2026-11-29T18:25:00Z",
    recentItems: [
      {
        entityKind: "file",
        entityId: "synthetic-crawler-item",
        courseId: 9002,
        courseCode: "CS-5320-O01",
        courseName: "CS-5320-O01 CS5320: Software Architecture & Design",
        title: "Synthetic SQL Dump Item",
        subtitle:
          "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        updatedAt: "2026-11-29T18:20:00Z",
        localPath: null,
        assetUrl: null,
      },
    ],
    courses,
  };

  return { accounts, courses, dashboard };
}

describe("Home Screen Redesign integration suite", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("boots cleanly without synthetic Continue reading, renders scoped masthead counts, and opens Sync Drawer from status link", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<AppShell />);

    const main = screen.getByRole("main");
    expect(
      await within(main).findByRole("heading", {
        name: "Your Vault",
        level: 1,
      }),
    ).toBeInTheDocument();

    // Seeded demo dashboard has recentItems, yet Home must NOT render synthetic Continue reading or empty Recently opened
    expect(
      demoProvider.libraryGetDashboard().recentItems.length,
    ).toBeGreaterThan(0);
    expect(screen.queryByText(/Continue reading/i)).not.toBeInTheDocument();
    expect(
      screen.queryByTestId("recently-opened-section"),
    ).not.toBeInTheDocument();

    // Two-tier hierarchy present with zero decorative Concluded badges on Home
    expect(
      within(main).getByRole("heading", { name: "Active courses" }),
    ).toBeInTheDocument();
    expect(
      within(main).getByRole("heading", { name: "Past courses" }),
    ).toBeInTheDocument();
    expect(within(main).queryByText("Concluded")).not.toBeInTheDocument();

    // Scoped masthead summary matches Demo Vault counts (3 archived, 12 readings = 7 + 3 + 2, 4 submissions)
    const summary = within(main).getByLabelText("Archive summary");
    expect(summary).toHaveTextContent(/3 courses archived/i);
    expect(summary).toHaveTextContent(/12 readings/i);
    expect(summary).toHaveTextContent(/4 submissions/i);

    // Header has single primary Add Courses button and interactive Synced trigger opening Sync Drawer
    const header = main.querySelector("header");
    expect(header).not.toBeNull();
    expect(
      within(header as HTMLElement).getByRole("button", {
        name: /^Add Courses$/i,
      }),
    ).toBeInTheDocument();

    const syncTrigger = within(summary).getByRole("button", {
      name: /Open Sync Center/i,
    });
    await user.click(syncTrigger);
    expect(useUiStore.getState().syncDrawerOpen).toBe(true);
  });

  it("launches CommandPalette from Vault Search trigger and quick-scope presets with accurate pre-selected filter pills", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<AppShell />);

    const main = screen.getByRole("main");
    expect(await within(main).findByText("Your Vault")).toBeInTheDocument();

    // 1. Primary search bar trigger opens CommandPalette on "All"
    await user.click(within(main).getByTestId("home-search-trigger"));
    let palette = await screen.findByTestId("command-palette");
    let kindGroup = within(palette).getByRole("group", {
      name: "Search kind filter",
    });
    expect(
      within(kindGroup).getByRole("button", { name: "All" }),
    ).toHaveAttribute("aria-pressed", "true");

    await user.keyboard("{Escape}");
    await waitFor(() => {
      expect(screen.queryByTestId("command-palette")).not.toBeInTheDocument();
    });

    // 2. "My submissions" preset launches pre-filtered to "My Work"
    await user.click(
      within(main).getByRole("button", { name: "My submissions" }),
    );
    palette = await screen.findByTestId("command-palette");
    kindGroup = within(palette).getByRole("group", {
      name: "Search kind filter",
    });
    expect(
      within(kindGroup).getByRole("button", { name: "My Work" }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(
      within(kindGroup).getByRole("button", { name: "All" }),
    ).toHaveAttribute("aria-pressed", "false");

    await user.keyboard("{Escape}");
    await waitFor(() => {
      expect(screen.queryByTestId("command-palette")).not.toBeInTheDocument();
    });
    expect(useUiStore.getState().commandPalettePreset).toBe("all");

    // 3. "Readings & files" preset launches pre-filtered to "PDFs & Files"
    await user.click(
      within(main).getByRole("button", { name: "Readings & files" }),
    );
    palette = await screen.findByTestId("command-palette");
    kindGroup = within(palette).getByRole("group", {
      name: "Search kind filter",
    });
    expect(
      within(kindGroup).getByRole("button", { name: "PDFs & Files" }),
    ).toHaveAttribute("aria-pressed", "true");

    await user.keyboard("{Escape}");
    await waitFor(() => {
      expect(screen.queryByTestId("command-palette")).not.toBeInTheDocument();
    });

    // 4. "Pages & syllabi" preset launches pre-filtered to "Pages"
    await user.click(
      within(main).getByRole("button", { name: "Pages & syllabi" }),
    );
    palette = await screen.findByTestId("command-palette");
    kindGroup = within(palette).getByRole("group", {
      name: "Search kind filter",
    });
    expect(
      within(kindGroup).getByRole("button", { name: "Pages" }),
    ).toHaveAttribute("aria-pressed", "true");

    // Selecting a search hit records rich metadata into recentOpened
    await user.click(within(kindGroup).getByRole("button", { name: "All" }));
    const searchInput = within(palette).getByLabelText("Search vault query");
    await user.type(searchInput, "scaled dot-product attention");
    const listbox = within(palette).getByRole("listbox", {
      name: "Search results",
    });
    const resultOption = await within(listbox).findByText(
      "Attention Is All You Need",
    );
    await user.click(resultOption);

    await waitFor(() => {
      expect(useUiStore.getState().recentOpened[0]?.title).toBe(
        "Attention Is All You Need",
      );
    });
    expect(useUiStore.getState().recentOpened[0]?.courseCode).toBe("CS 101");
    expect(useUiStore.getState().recentOpened[0]?.institutionId).toBe(
      "demo-univ",
    );
  });

  it("wires 1-click Modules, Readings, and Submissions tab deep links on Active Folios and Past Ledger, and persists Ledger/Cards layout toggle", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<AppShell />);

    const main = screen.getByRole("main");
    const rail = screen.getByRole("complementary", {
      name: "Primary navigation",
    });
    expect(await within(main).findByText("Your Vault")).toBeInTheDocument();

    // Active Folio (CS 101): Readings deep link -> CourseHub "Readings & Files" tab
    const cs101Card = within(main).getByRole("button", {
      name: /Open CS 101 Intro to Systems/i,
    });
    await user.click(
      within(cs101Card).getByRole("button", { name: "7 readings" }),
    );
    expect(
      await within(main).findByRole("heading", { name: "Intro to Systems" }),
    ).toBeInTheDocument();
    expect(
      within(main).getByRole("tab", { name: /Readings & Files/i }),
    ).toHaveAttribute("aria-selected", "true");

    // Return Home -> CS 101 Modules deep link
    await user.click(within(rail).getByRole("button", { name: "Home" }));
    const cs101CardModules = await within(main).findByRole("button", {
      name: /Open CS 101 Intro to Systems/i,
    });
    await user.click(
      within(cs101CardModules).getByRole("button", { name: "2 modules" }),
    );
    expect(
      await within(main).findByRole("tab", { name: /Modules/i }),
    ).toHaveAttribute("aria-selected", "true");

    // Return Home -> CS 101 Submissions deep link
    await user.click(within(rail).getByRole("button", { name: "Home" }));
    const cs101CardSubs = await within(main).findByRole("button", {
      name: /Open CS 101 Intro to Systems/i,
    });
    await user.click(
      within(cs101CardSubs).getByRole("button", { name: "2 submissions" }),
    );
    expect(
      await within(main).findByRole("tab", { name: /My Work/i }),
    ).toHaveAttribute("aria-selected", "true");

    // Return Home -> Past courses Ledger default & MATH 240 Submissions deep link
    await user.click(within(rail).getByRole("button", { name: "Home" }));
    const layoutGroup = await within(main).findByRole("group", {
      name: "Past courses layout",
    });
    expect(
      within(layoutGroup).getByRole("button", { name: "Ledger" }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(
      within(layoutGroup).getByRole("button", { name: "Cards" }),
    ).toHaveAttribute("aria-pressed", "false");

    const math240Row = within(main).getByRole("button", {
      name: /Open MATH 240 Linear Algebra & Proofs/i,
    });
    await user.click(
      within(math240Row).getByRole("button", { name: "1 submission" }),
    );
    expect(
      await within(main).findByRole("heading", {
        name: "Linear Algebra & Proofs",
      }),
    ).toBeInTheDocument();
    expect(within(main).getByRole("tab", { name: /My Work/i })).toHaveAttribute(
      "aria-selected",
      "true",
    );

    // Return Home -> MATH 240 Modules & Readings deep links
    await user.click(within(rail).getByRole("button", { name: "Home" }));
    const math240RowMod = await within(main).findByRole("button", {
      name: /Open MATH 240 Linear Algebra & Proofs/i,
    });
    await user.click(
      within(math240RowMod).getByRole("button", { name: "1 module" }),
    );
    expect(
      await within(main).findByRole("tab", { name: /Modules/i }),
    ).toHaveAttribute("aria-selected", "true");

    await user.click(within(rail).getByRole("button", { name: "Home" }));
    const math240RowRead = await within(main).findByRole("button", {
      name: /Open MATH 240 Linear Algebra & Proofs/i,
    });
    await user.click(
      within(math240RowRead).getByRole("button", { name: "2 readings" }),
    );
    expect(
      await within(main).findByRole("tab", { name: /Readings & Files/i }),
    ).toHaveAttribute("aria-selected", "true");

    // Return Home -> Toggle Past courses from Ledger to Cards and check persistence
    await user.click(within(rail).getByRole("button", { name: "Home" }));
    const pastSection = (
      await within(main).findByRole("heading", { name: "Past courses" })
    ).closest("section") as HTMLElement;
    const toggle = within(pastSection).getByRole("group", {
      name: "Past courses layout",
    });

    await user.click(within(toggle).getByRole("button", { name: "Cards" }));
    expect(
      within(toggle).getByRole("button", { name: "Cards" }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(
      within(toggle).getByRole("button", { name: "Ledger" }),
    ).toHaveAttribute("aria-pressed", "false");
    expect(window.localStorage.getItem("locker:archive-view-mode")).toBe(
      "cards",
    );
    expect(readStoredArchiveViewMode()).toBe("cards");

    // In Cards mode, MATH 240 renders inside a CourseCard with an <h3> heading
    expect(
      within(pastSection).getByRole("heading", {
        name: "Linear Algebra & Proofs",
        level: 3,
      }),
    ).toBeInTheDocument();

    // Switch back to Ledger
    await user.click(within(toggle).getByRole("button", { name: "Ledger" }));
    expect(window.localStorage.getItem("locker:archive-view-mode")).toBe(
      "ledger",
    );
    expect(
      within(pastSection).queryByRole("heading", {
        name: "Linear Algebra & Proofs",
        level: 3,
      }),
    ).not.toBeInTheDocument();
  });

  it("earns Recently opened only after opening a document in SplitInspector, re-opens in place on Home, and clears cleanly", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<AppShell />);

    const main = screen.getByRole("main");
    expect(await within(main).findByText("Your Vault")).toBeInTheDocument();
    expect(
      screen.queryByTestId("recently-opened-section"),
    ).not.toBeInTheDocument();

    // Open CS 101 Modules -> open "Week 4 Readings" in SplitInspector
    const cs101Card = within(main).getByRole("button", {
      name: /Open CS 101 Intro to Systems/i,
    });
    await user.click(
      within(cs101Card).getByRole("button", { name: "2 modules" }),
    );
    await user.click(await within(main).findByText("Week 4 Readings"));

    const inspector = await screen.findByTestId("split-inspector");
    expect(
      within(inspector).getAllByText("Week 4 Readings").length,
    ).toBeGreaterThanOrEqual(1);

    // Close inspector and return to Home (re-query rail after compact split-view collapse/restore)
    await user.click(
      within(inspector).getByRole("button", { name: "Close inspector" }),
    );
    await waitFor(() => {
      expect(screen.queryByTestId("split-inspector")).not.toBeInTheDocument();
    });
    const restoredRail = await screen.findByRole("complementary", {
      name: "Primary navigation",
    });
    await user.click(
      within(restoredRail).getByRole("button", { name: "Home" }),
    );

    // Earned "Recently opened" now renders on Home
    const recents = await within(main).findByTestId("recently-opened-section");
    expect(
      within(recents).getByRole("heading", { name: "Recently opened" }),
    ).toBeInTheDocument();
    expect(within(recents).getByText("CS 101")).toBeInTheDocument();
    expect(within(recents).getByText("Week 4 Readings")).toBeInTheDocument();
    expect(window.localStorage.getItem("locker:recent-opened")).toContain(
      "Week 4 Readings",
    );

    // Clicking the recent item opens SplitInspector in place WITHOUT navigating <main> away from Home
    await user.click(within(recents).getByText("Week 4 Readings"));
    const reopenedInspector = await screen.findByTestId("split-inspector");
    expect(
      within(reopenedInspector).getAllByText("Week 4 Readings").length,
    ).toBeGreaterThanOrEqual(1);
    expect(useUiStore.getState().activeView).toBe("home");
    expect(
      within(main).getByRole("heading", { name: "Your Vault", level: 1 }),
    ).toBeInTheDocument();

    // Close inspector and click Clear -> section disappears and localStorage clears
    await user.click(
      within(reopenedInspector).getByRole("button", {
        name: "Close inspector",
      }),
    );
    await user.click(within(recents).getByRole("button", { name: "Clear" }));
    await waitFor(() => {
      expect(
        screen.queryByTestId("recently-opened-section"),
      ).not.toBeInTheDocument();
    });
    expect(window.localStorage.getItem("locker:recent-opened")).toBeNull();
  });

  it("scopes masthead counts, recents, and course tiers across multi-account filters, normalizes registrar strings with lossless tooltips, and promotes Past courses in all-concluded alumni view", async () => {
    const user = userEvent.setup();
    const { accounts, courses, dashboard } = buildMultiInstitutionFixture();

    vi.spyOn(ipc, "authListAccounts").mockResolvedValue(accounts);
    vi.spyOn(ipc, "libraryListCourses").mockResolvedValue(courses);
    vi.spyOn(ipc, "libraryGetDashboard").mockResolvedValue(dashboard);

    // Record one recent item from each school to verify institution-scoped recents filtering
    useUiStore.getState().recordRecentOpened(
      {
        kind: "page",
        pageId: "9002:arch-notes",
        courseId: 9002,
        title: "Architecture Design Patterns",
      },
      {
        courseId: 9002,
        institutionId: "westbridge",
        courseCode: "CS-5320-O01",
        kindLabel: "Page",
      },
    );
    useUiStore.getState().recordRecentOpened(
      {
        kind: "page",
        pageId: "8001:week-8",
        courseId: 8001,
        title: "Week 8: Decision Heuristics",
      },
      {
        courseId: 8001,
        institutionId: "northstate",
        courseCode: "BUSN 30100 01,02,03 Organizational Strategy",
        kindLabel: "Page",
      },
    );

    renderWithQueryClient(<AppShell />);

    const main = screen.getByRole("main");
    const rail = screen.getByRole("complementary", {
      name: "Primary navigation",
    });

    // 1. All Accounts (6): scoped masthead shows 5 archived + 1 pending sync + 484 readings + 101 submissions
    const summary = await within(main).findByLabelText("Archive summary");
    expect(summary).toHaveTextContent(/5 courses archived/i);
    expect(summary).toHaveTextContent(/1 pending sync/i);
    expect(summary).toHaveTextContent(/484 readings/i);
    expect(summary).toHaveTextContent(/101 submissions/i);

    // Synthetic recentItems entry must NOT appear
    expect(
      screen.queryByText("Synthetic SQL Dump Item"),
    ).not.toBeInTheDocument();
    expect(within(main).queryByText("Concluded")).not.toBeInTheDocument();

    // Registrar de-duplication + quarter-code disambiguation (2026.04 + (Autumn 2026) -> Fall 2026)
    const activeSection = within(main)
      .getByRole("heading", { name: "Active courses" })
      .closest("section") as HTMLElement;
    const fallTermSpan = within(activeSection).getByText(/Fall 2026/);
    expect(fallTermSpan).toHaveAttribute("title", "Canvas term: 2026.04");

    const busnCard = within(activeSection).getByRole("button", {
      name: /Open BUSN 30100 01,02,03 Organizational Strategy/i,
    });
    expect(busnCard).toHaveAttribute(
      "title",
      "BUSN 30100 01,02,03 Organizational Strategy · BUSN 30100 01,02,03 (Autumn 2026) Organizational Strategy",
    );
    expect(within(busnCard).getByText("BUSN 30100")).toBeInTheDocument();
    expect(
      within(busnCard).getByRole("heading", {
        name: "Organizational Strategy",
        level: 3,
      }),
    ).toBeInTheDocument();
    expect(
      within(busnCard).getByTestId("course-institution-badge"),
    ).toHaveTextContent("northstate.edu");

    // Sticky-active historical Westbridge Tech courses belong in Past courses, de-duplicated with lossless tooltips
    const pastSection = within(main)
      .getByRole("heading", { name: "Past courses" })
      .closest("section") as HTMLElement;
    expect(within(pastSection).getByText(/4 courses/i)).toBeInTheDocument();

    const cs5320Row = within(pastSection).getByRole("button", {
      name: /Open CS-5320-O01 CS-5320-O01 CS5320: Software Architecture & Design/i,
    });
    expect(cs5320Row).toHaveAttribute(
      "title",
      "CS-5320-O01 CS5320: Software Architecture & Design",
    );
    expect(within(cs5320Row).getByText("CS-5320")).toBeInTheDocument();
    expect(
      within(cs5320Row).getByText("Software Architecture & Design"),
    ).toBeInTheDocument();
    expect(
      within(cs5320Row).getByTestId("course-institution-badge"),
    ).toHaveTextContent("westbridge.instructure.com");

    const cs5210Row = within(pastSection).getByRole("button", {
      name: /Open CS-5210-O01, OCY CS-5210-O01, OCY Distributed Networking/i,
    });
    expect(cs5210Row).toHaveAttribute(
      "title",
      "CS-5210-O01, OCY Distributed Networking",
    );
    expect(within(cs5210Row).getByText("CS-5210")).toBeInTheDocument();
    expect(
      within(cs5210Row).getByText("Distributed Networking"),
    ).toBeInTheDocument();

    // LeftRail also renders normalized shortCode + cleanTitle with lossless tooltip
    expect(within(rail).getByText("BUSN 30100")).toBeInTheDocument();
    expect(
      within(rail).getByText("Organizational Strategy"),
    ).toBeInTheDocument();
    expect(within(rail).getByText("CS-5320")).toBeInTheDocument();
    expect(
      within(rail).getByText("Software Architecture & Design"),
    ).toBeInTheDocument();
    const railBusnBtn = within(rail)
      .getByText("Organizational Strategy")
      .closest("button");
    expect(railBusnBtn?.getAttribute("title")).toContain(
      "BUSN 30100 01,02,03 (Autumn 2026) Organizational Strategy",
    );

    // Recently opened shows normalized codes for both schools under All Accounts
    const recentsAll = within(main).getByTestId("recently-opened-section");
    expect(
      within(recentsAll).getByText("Week 8: Decision Heuristics"),
    ).toBeInTheDocument();
    expect(
      within(recentsAll).getByText("Architecture Design Patterns"),
    ).toBeInTheDocument();

    // 2. Filter to Northstate (2 active, 0 past): counts, courses, and recents all scope in lockstep
    const accountFilterGroup = within(main).getByRole("group", {
      name: "Filter courses by Canvas account",
    });
    await user.click(
      within(accountFilterGroup).getByRole("button", {
        name: /canvas\.northstate\.edu \(2\)/i,
      }),
    );

    expect(summary).toHaveTextContent(/1 course archived/i);
    expect(summary).toHaveTextContent(/1 pending sync/i);
    expect(summary).toHaveTextContent(/68 readings/i);
    expect(summary).toHaveTextContent(/16 submissions/i);
    expect(
      within(main).getByRole("heading", { name: "Active courses" }),
    ).toBeInTheDocument();
    expect(
      within(main).queryByRole("heading", { name: "Past courses" }),
    ).not.toBeInTheDocument();
    expect(
      within(main).getByText("Week 8: Decision Heuristics"),
    ).toBeInTheDocument();
    expect(
      within(main).queryByText("Architecture Design Patterns"),
    ).not.toBeInTheDocument();

    // 3. Filter to Westbridge Tech (0 active, 4 past -> All-Concluded / Alumni Promotion)
    await user.click(
      within(accountFilterGroup).getByRole("button", {
        name: /westbridge\.instructure\.com \(4\)/i,
      }),
    );

    expect(summary).toHaveTextContent(/4 courses archived/i);
    expect(summary).not.toHaveTextContent(/pending sync/i);
    expect(summary).toHaveTextContent(/416 readings/i);
    expect(summary).toHaveTextContent(/85 submissions/i);

    // Active courses omitted cleanly; Past courses promoted directly with Ledger/Cards toggle
    expect(
      within(main).queryByRole("heading", { name: "Active courses" }),
    ).not.toBeInTheDocument();
    const promotedPast = within(main)
      .getByRole("heading", { name: "Past courses" })
      .closest("section") as HTMLElement;
    expect(within(promotedPast).getByText(/4 courses/i)).toBeInTheDocument();
    expect(
      within(promotedPast).getByRole("group", { name: "Past courses layout" }),
    ).toBeInTheDocument();
    expect(
      within(promotedPast).getByText("Distributed Networking"),
    ).toBeInTheDocument();
    expect(
      within(promotedPast).getByText("Software Architecture & Design"),
    ).toBeInTheDocument();
    expect(
      within(promotedPast).getByText("Automata and Complexity"),
    ).toBeInTheDocument();
    expect(
      within(promotedPast).getByText("Applied Combinatorics"),
    ).toBeInTheDocument();

    // Recently opened scopes to Westbridge Tech only
    expect(
      within(main).getByText("Architecture Design Patterns"),
    ).toBeInTheDocument();
    expect(
      within(main).queryByText("Week 8: Decision Heuristics"),
    ).not.toBeInTheDocument();
  });

  it("applies isCourseCurrent chronology and registrar normalization in CourseHub masthead", async () => {
    const { accounts, courses } = buildMultiInstitutionFixture();
    const historicalStickyActive = courses.find((c) => c.id === 9002)!;
    const currentQuarterCourse = courses.find((c) => c.id === 8001)!;

    vi.spyOn(ipc, "authListAccounts").mockResolvedValue(accounts);
    vi.spyOn(ipc, "libraryListCourses").mockResolvedValue(courses);
    vi.spyOn(ipc, "libraryGetCourseOverview").mockImplementation(
      async (courseId): Promise<CourseOverview> => {
        const course =
          courseId === 9002 ? historicalStickyActive : currentQuarterCourse;
        return {
          course,
          syllabusMarkdown: "# Syllabus",
          syllabusMdPath: null,
          syllabusSnapshotAssetUrl: null,
          syllabusReferencedResources: [],
          latestAnnouncements: [],
          recentFiles: [],
          vaultCourseRelativePath: null,
        };
      },
    );

    // 1. Historical Westbridge Tech course with sticky enrollmentState === "active" must badge as Concluded
    const { unmount } = renderWithQueryClient(<CourseHub courseId={9002} />);

    const wbHeading = await screen.findByRole("heading", {
      name: "Software Architecture & Design",
      level: 1,
    });
    expect(wbHeading).toHaveAttribute(
      "title",
      "CS-5320-O01 CS5320: Software Architecture & Design",
    );
    expect(screen.getByText("CS-5320")).toHaveAttribute("title", "CS-5320-O01");
    expect(screen.getByText("Concluded")).toBeInTheDocument();
    expect(screen.queryByText("Active")).not.toBeInTheDocument();
    unmount();

    // 2. Current Northstate Autumn 2026 course (termName "2026.04") badges as Active and resolves Fall 2026
    renderWithQueryClient(<CourseHub courseId={8001} />);

    const northstateHeading = await screen.findByRole("heading", {
      name: "Organizational Strategy",
      level: 1,
    });
    expect(northstateHeading).toHaveAttribute(
      "title",
      "BUSN 30100 01,02,03 Organizational Strategy · BUSN 30100 01,02,03 (Autumn 2026) Organizational Strategy",
    );
    expect(screen.getByText("BUSN 30100")).toHaveAttribute(
      "title",
      "BUSN 30100 01,02,03 Organizational Strategy",
    );
    expect(screen.getByText("Fall 2026")).toHaveAttribute(
      "title",
      "Canvas term: 2026.04",
    );
    expect(screen.getByText("Active")).toBeInTheDocument();
    expect(screen.queryByText("Concluded")).not.toBeInTheDocument();
  });
});
