import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AppShell } from "../components/layout/AppShell";
import { CourseHub } from "../components/course/CourseHub";
import { SessionExpiredModal } from "../components/sync/SessionExpiredModal";
import { demoProvider, getDemoTimeContext } from "../lib/demo-provider";
import { emitLocalTauriEvent, ipc } from "../lib/ipc";
import { TAURI_EVENTS, type RemoteCourseSummary } from "../lib/types";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

describe("Add Courses & Multi-Account Canvas workflows", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
  });

  it("opens Add Courses from Home Dashboard, filters by search/term/availability, uses Select All New / Clear, and incrementally adds new courses", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<AppShell />);

    expect(await screen.findByText("Your Vault")).toBeInTheDocument();

    // Single-account mode must NOT show multi-account institution badges or filter strip
    expect(
      screen.queryByTestId("course-institution-badge"),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId("rail-institution-badge"),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /All Accounts/i }),
    ).not.toBeInTheDocument();

    // Open Add Courses dialog from Home Dashboard header
    const main = screen.getByRole("main");
    await user.click(
      within(main).getByRole("button", { name: /^Add Courses$/i }),
    );

    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByText("Add Courses from Canvas"),
    ).toBeInTheDocument();

    // Distinguishes already-synced ("In Vault") courses from available unsynced courses
    expect(
      await within(dialog).findByText("Distributed Systems & Consensus"),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText("Game Theory & Markets"),
    ).toBeInTheDocument();
    expect(
      within(dialog).getAllByText(/In Vault/i).length,
    ).toBeGreaterThanOrEqual(3);

    // Availability chip "Available (2)" hides already-synced courses
    await user.click(
      within(dialog).getByRole("button", { name: /Available \(2\)/i }),
    );
    expect(
      within(dialog).getByText("Distributed Systems & Consensus"),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText("Game Theory & Markets"),
    ).toBeInTheDocument();
    expect(
      within(dialog).queryByText("Intro to Systems"),
    ).not.toBeInTheDocument();

    // Reset availability chip to All and filter by past Term Select (e.g. "Spring 2026")
    const { pastTermSeasonYear } = getDemoTimeContext();
    await user.click(within(dialog).getByRole("button", { name: /^All$/i }));
    await user.click(
      within(dialog).getByRole("combobox", { name: "Filter by term" }),
    );
    await user.click(
      await screen.findByRole("option", { name: pastTermSeasonYear }),
    );
    expect(
      within(dialog).getByText("Game Theory & Markets"),
    ).toBeInTheDocument();
    expect(
      within(dialog).queryByText("Distributed Systems & Consensus"),
    ).not.toBeInTheDocument();

    // Reset term back to All Terms
    await user.click(
      within(dialog).getByRole("combobox", { name: "Filter by term" }),
    );
    await user.click(await screen.findByRole("option", { name: "All Terms" }));

    // Search filters remote course list cleanly
    const searchInput = within(dialog).getByLabelText("Filter remote courses");
    await user.type(searchInput, "Distributed");
    expect(
      within(dialog).getByText("Distributed Systems & Consensus"),
    ).toBeInTheDocument();
    expect(
      within(dialog).queryByText("Game Theory & Markets"),
    ).not.toBeInTheDocument();

    // Clear search and test "Select All New" -> "Clear" helpers
    await user.clear(searchInput);
    await user.click(
      within(dialog).getByRole("button", { name: "Select All New" }),
    );
    expect(
      within(dialog).getByRole("button", { name: /Add & Sync \(2\)/i }),
    ).toBeEnabled();
    await user.click(within(dialog).getByRole("button", { name: "Clear" }));
    expect(
      within(dialog).getByRole("button", { name: /Add & Sync \(0\)/i }),
    ).toBeDisabled();

    // Select only CS 220 and start incremental sync
    const cs220Checkbox = within(dialog).getByLabelText(
      /Select CS 220 Distributed Systems & Consensus/i,
    );
    await user.click(cs220Checkbox);

    await user.click(
      within(dialog).getByRole("button", { name: /Add & Sync \(1\)/i }),
    );

    // Dialog closes, Sync Drawer opens, and CS 220 is added without losing existing courses
    await waitFor(() => {
      expect(
        screen.queryByText("Add Courses from Canvas"),
      ).not.toBeInTheDocument();
    });
    expect(useUiStore.getState().syncDrawerOpen).toBe(true);
    expect(
      (await screen.findAllByText("Distributed Systems & Consensus")).length,
    ).toBeGreaterThanOrEqual(1);
    expect(
      screen.getAllByText("Intro to Systems").length,
    ).toBeGreaterThanOrEqual(1);
    expect(demoProvider.libraryListCourses()).toHaveLength(4);
  });

  it("connects a 2nd Canvas account inline via PAT, hands off to Add Courses, lets user switch accounts, and renders multi-account badges & filters", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<AppShell />);

    expect(await screen.findByText("Your Vault")).toBeInTheDocument();

    // Open Add Courses from Left Rail '+' icon button
    const rail = screen.getByRole("complementary", {
      name: "Primary navigation",
    });
    await user.click(within(rail).getByRole("button", { name: "Add Courses" }));

    const addCoursesDialog = await screen.findByRole("dialog");
    expect(
      within(addCoursesDialog).getByText("Add Courses from Canvas"),
    ).toBeInTheDocument();

    // Click inline "+ Add Canvas Account" inside Add Courses dialog
    await user.click(
      within(addCoursesDialog).getByRole("button", {
        name: /Add Canvas Account/i,
      }),
    );

    const addAcctDialog = await screen.findByRole("dialog");
    expect(
      within(addAcctDialog).getByText("Add Canvas Account"),
    ).toBeInTheDocument();

    // Switch to PAT tab and connect a second Canvas institution
    await user.click(
      within(addAcctDialog).getByRole("tab", { name: /Access Token \(PAT\)/i }),
    );
    await user.type(
      within(addAcctDialog).getByLabelText("School Canvas URL"),
      "canvas.extension.edu",
    );
    await user.type(
      within(addAcctDialog).getByLabelText("Personal Access Token"),
      "pat_extension_secret_123",
    );
    await user.click(
      within(addAcctDialog).getByRole("button", {
        name: /Connect with Access Token/i,
      }),
    );

    // Seamless handoff back to Add Courses pre-selected to canvas.extension.edu
    const handoffDialog = await screen.findByRole("dialog");
    expect(
      await within(handoffDialog).findByText("Add Courses from Canvas"),
    ).toBeInTheDocument();
    expect(
      await within(handoffDialog).findByText("Systems Design Seminar"),
    ).toBeInTheDocument();
    expect(
      within(handoffDialog).getByText("Applied Data Visualization"),
    ).toBeInTheDocument();

    // Verify user can manually switch accounts in the selector without snapping back
    await user.click(
      within(handoffDialog).getByRole("combobox", { name: "Canvas account" }),
    );
    await user.click(
      await screen.findByRole("option", { name: /Pacific Tech \(Demo\)/i }),
    );
    expect(
      await within(handoffDialog).findByText("Distributed Systems & Consensus"),
    ).toBeInTheDocument();

    // Switch back to canvas.extension.edu and select overlapping CS 101 + DATA 301
    await user.click(
      within(handoffDialog).getByRole("combobox", { name: "Canvas account" }),
    );
    await user.click(
      await screen.findByRole("option", { name: /canvas\.extension\.edu/i }),
    );
    expect(
      await within(handoffDialog).findByText("Systems Design Seminar"),
    ).toBeInTheDocument();

    await user.click(
      within(handoffDialog).getByLabelText(
        /Select CS 101 Systems Design Seminar/i,
      ),
    );
    await user.click(
      within(handoffDialog).getByLabelText(
        /Select DATA 301 Applied Data Visualization/i,
      ),
    );
    await user.click(
      within(handoffDialog).getByRole("button", { name: /Add & Sync \(2\)/i }),
    );

    // Sync Drawer opens and shows multi-account institution badges on synced rows
    await waitFor(() => {
      expect(useUiStore.getState().syncDrawerOpen).toBe(true);
    });
    const syncDrawer = screen.getByRole("dialog", {
      name: "Sync Center Drawer",
    });
    expect(
      within(syncDrawer).getAllByTestId("sync-institution-badge").length,
    ).toBeGreaterThanOrEqual(2);

    // Close Sync Drawer so we can inspect Home Dashboard & Left Rail
    await user.click(
      within(syncDrawer).getByRole("button", { name: "Close Sync Drawer" }),
    );

    // Both CS 101 courses exist with collision-free local IDs (5 total)
    const allCourses = demoProvider.libraryListCourses();
    expect(allCourses).toHaveLength(5);
    expect(new Set(allCourses.map((c) => c.id)).size).toBe(5);

    // Multi-account institution badges appear on HomeDashboard & LeftRail
    const cardBadges = await screen.findAllByTestId("course-institution-badge");
    expect(cardBadges.length).toBeGreaterThanOrEqual(5);
    const railBadges = within(rail).getAllByTestId("rail-institution-badge");
    expect(railBadges.length).toBeGreaterThanOrEqual(5);

    // Multi-account filter strip filters Home Dashboard to canvas.extension.edu only
    await user.click(
      screen.getByRole("button", { name: /canvas\.extension\.edu \(2\)/i }),
    );
    expect(
      screen.getAllByText("Systems Design Seminar").length,
    ).toBeGreaterThanOrEqual(1);
    expect(
      screen.getAllByText("Applied Data Visualization").length,
    ).toBeGreaterThanOrEqual(1);
    const main = screen.getByRole("main");
    expect(
      within(main).queryByText("Epistemology & Ethics"),
    ).not.toBeInTheDocument();

    // Opening one of the 2nd account's courses shows CourseHub institution breadcrumb
    await user.click(within(main).getByText("Systems Design Seminar"));
    expect(
      await within(main).findByTestId("course-hub-institution-badge"),
    ).toHaveTextContent("canvas.extension.edu");
  });

  it("connects a new account via SSO from Settings with seamless handoff to Add Courses, and supports Sync Drawer Add Courses entry point", async () => {
    const user = userEvent.setup();
    useUiStore.getState().setActiveView("settings");
    renderWithQueryClient(<AppShell />);

    expect(await screen.findByText("Canvas Accounts")).toBeInTheDocument();

    // Open Add Canvas Account from Settings header
    await user.click(
      screen.getByRole("button", { name: /Add Canvas Account/i }),
    );
    const addAcctDialog = await screen.findByRole("dialog");
    expect(
      within(addAcctDialog).getByText("Add Canvas Account"),
    ).toBeInTheDocument();

    // Default tab is SSO — enter institution URL and connect via SSO
    await user.type(
      within(addAcctDialog).getByLabelText("School Canvas URL"),
      "canvas.gradschool.edu",
    );
    await user.click(
      within(addAcctDialog).getByRole("button", { name: /Open School Login/i }),
    );

    // Seamless handoff to Add Courses dialog pre-selected to canvas.gradschool.edu
    const addCoursesDialog = await screen.findByRole("dialog");
    expect(
      await within(addCoursesDialog).findByText("Add Courses from Canvas"),
    ).toBeInTheDocument();
    expect(
      await within(addCoursesDialog).findByText(
        "Bayesian Statistical Inference",
      ),
    ).toBeInTheDocument();

    // Close dialog, open Sync Drawer via Home -> Sync Center button, and verify Sync Drawer's Add Courses entry point
    await user.click(
      within(addCoursesDialog).getByRole("button", { name: "Cancel" }),
    );
    await waitFor(() => {
      expect(
        screen.queryByText("Add Courses from Canvas"),
      ).not.toBeInTheDocument();
    });

    const rail = screen.getByRole("complementary", {
      name: "Primary navigation",
    });
    await user.click(within(rail).getByRole("button", { name: "Home" }));
    const main = screen.getByRole("main");
    await user.click(
      await within(main).findByRole("button", { name: /Sync Center/i }),
    );

    const drawer = await screen.findByRole("dialog", {
      name: "Sync Center Drawer",
    });
    await user.click(
      within(drawer).getByRole("button", { name: /^Add Courses$/i }),
    );

    expect(useUiStore.getState().syncDrawerOpen).toBe(false);
    expect(
      await screen.findByText("Add Courses from Canvas"),
    ).toBeInTheDocument();
  });

  it("shows empty-state Add Courses and Add Canvas Account CTAs on Home Dashboard when no courses exist", async () => {
    const user = userEvent.setup();
    demoProvider.authRemoveAccount("demo-univ", true);
    renderWithQueryClient(<AppShell />);

    const main = screen.getByRole("main");
    expect(
      await within(main).findByText("No courses archived yet"),
    ).toBeInTheDocument();
    await user.click(
      within(main).getByRole("button", { name: /Add Canvas Account/i }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("Add Canvas Account")).toBeInTheDocument();
  });

  it("hides CourseHub institution breadcrumb in single-account mode", async () => {
    renderWithQueryClient(<CourseHub courseId={101} />);
    expect(await screen.findByText("Intro to Systems")).toBeInTheDocument();
    expect(
      screen.queryByTestId("course-hub-institution-badge"),
    ).not.toBeInTheDocument();
  });

  it("manages accounts in Settings: disconnects, reconnects, safely removes preserving offline courses by default, and optionally removes local index when checked", async () => {
    const user = userEvent.setup();
    const secondAuth = demoProvider.authConnectPat(
      "canvas.extension.edu",
      "tok_abc",
    );
    const secondId = secondAuth.institution!.id;
    demoProvider.syncAddCourses(secondId, [301]);

    const thirdAuth = demoProvider.authStartSsoLogin("canvas.summer.edu");
    const thirdId = thirdAuth.institution!.id;
    demoProvider.syncAddCourses(thirdId, [215]);

    useUiStore.getState().setActiveView("settings");
    renderWithQueryClient(<AppShell />);

    expect(await screen.findByText("Canvas Accounts")).toBeInTheDocument();
    expect(await screen.findByText("Pacific Tech (Demo)")).toBeInTheDocument();
    expect(screen.getByText("canvas.extension.edu")).toBeInTheDocument();
    expect(screen.getByText("canvas.summer.edu")).toBeInTheDocument();

    // 1. Disconnect a connected account — keeps row listed, disables Add Courses, preserves courses
    const extRow = screen.getByTestId(`canvas-account-row-${secondId}`);
    await user.click(
      within(extRow).getByRole("button", {
        name: /Disconnect canvas\.extension\.edu/i,
      }),
    );

    await waitFor(() => {
      expect(within(extRow).getByText("disconnected")).toBeInTheDocument();
    });
    expect(
      within(extRow).getByRole("button", { name: /Add Courses/i }),
    ).toBeDisabled();
    expect(
      demoProvider
        .libraryListCourses()
        .some((c) => c.courseCode === "DATA 301"),
    ).toBe(true);

    // 2. Reconnect disconnected PAT account via Settings row (locked URL, PAT auto-selected)
    await user.click(
      within(extRow).getByRole("button", { name: /Reconnect/i }),
    );
    const reconnectDialog = await screen.findByRole("dialog");
    expect(
      within(reconnectDialog).getByText("Reconnect Canvas Account"),
    ).toBeInTheDocument();
    expect(
      within(reconnectDialog).getByLabelText("School Canvas URL"),
    ).toBeDisabled();

    await user.type(
      within(reconnectDialog).getByLabelText("Personal Access Token"),
      "tok_refreshed_999",
    );
    await user.click(
      within(reconnectDialog).getByRole("button", {
        name: /Update Access Token/i,
      }),
    );

    await waitFor(() => {
      expect(within(extRow).getByText("connected")).toBeInTheDocument();
    });
    expect(
      within(extRow).getByRole("button", { name: /Add Courses/i }),
    ).toBeEnabled();

    // 3. Remove account with safe default (deleteLocalCourses = false keeps offline courses)
    await user.click(
      within(extRow).getByRole("button", {
        name: /Remove canvas\.extension\.edu/i,
      }),
    );
    const confirmDialog = await screen.findByRole("dialog");
    expect(
      within(confirmDialog).getByText(/Remove canvas\.extension\.edu\?/i),
    ).toBeInTheDocument();
    expect(
      within(confirmDialog).getByText(/never deleted/i),
    ).toBeInTheDocument();
    const deleteCoursesCheckbox = within(confirmDialog).getByRole("checkbox");
    expect(deleteCoursesCheckbox).not.toBeChecked();

    await user.click(
      within(confirmDialog).getByRole("button", { name: /^Remove Account$/i }),
    );

    await waitFor(() => {
      expect(
        screen.queryByTestId(`canvas-account-row-${secondId}`),
      ).not.toBeInTheDocument();
    });
    // Course from removed account stays browsable offline in local vault
    expect(
      demoProvider
        .libraryListCourses()
        .some((c) => c.courseCode === "DATA 301"),
    ).toBe(true);

    // 4. Remove 3rd account WITH deleteLocalCourses checked — clears its indexed course only
    const summerRow = screen.getByTestId(`canvas-account-row-${thirdId}`);
    await user.click(
      within(summerRow).getByRole("button", {
        name: /Remove canvas\.summer\.edu/i,
      }),
    );
    const confirmHardDialog = await screen.findByRole("dialog");
    await user.click(within(confirmHardDialog).getByRole("checkbox"));
    await user.click(
      within(confirmHardDialog).getByRole("button", {
        name: /^Remove Account$/i,
      }),
    );

    await waitFor(() => {
      expect(
        screen.queryByTestId(`canvas-account-row-${thirdId}`),
      ).not.toBeInTheDocument();
    });
    expect(
      demoProvider
        .libraryListCourses()
        .some((c) => c.courseCode === "STAT 215"),
    ).toBe(false);
    // Pacific Tech & preserved DATA 301 courses remain untouched
    expect(
      demoProvider
        .libraryListCourses()
        .some((c) => c.courseCode === "DATA 301"),
    ).toBe(true);
    expect(
      demoProvider.libraryListCourses().some((c) => c.courseCode === "CS 101"),
    ).toBe(true);
  });

  it("exposes Quick Actions in Command Palette (Cmd+K) without polluting FTS content search results", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<AppShell />);

    expect(await screen.findByText("Your Vault")).toBeInTheDocument();

    // Open Command Palette via Left Rail trigger
    await user.click(screen.getByRole("button", { name: /Search vault/i }));
    const palette = await screen.findByTestId("command-palette");
    expect(
      within(palette).getByText("Add Courses from Canvas…"),
    ).toBeInTheDocument();
    expect(
      within(palette).getByText("Add Canvas Account…"),
    ).toBeInTheDocument();
    expect(
      within(palette).getByText("Manage Canvas Accounts"),
    ).toBeInTheDocument();

    // FTS content query must not show unrelated Quick Actions
    const searchInput = within(palette).getByLabelText("Search vault query");
    await user.type(searchInput, "scaled dot-product attention");
    expect(
      await within(palette).findByText("Attention Is All You Need"),
    ).toBeInTheDocument();
    expect(
      within(palette).queryByText("Add Courses from Canvas…"),
    ).not.toBeInTheDocument();

    // Clearing search restores Quick Actions and triggers Add Canvas Account directly
    await user.clear(searchInput);
    await user.click(within(palette).getByText("Add Canvas Account…"));
    expect(await screen.findByText("Add Canvas Account")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    // Re-open palette and trigger Add Courses from Quick Actions
    await user.click(screen.getByRole("button", { name: /Search vault/i }));
    const paletteAgain = await screen.findByTestId("command-palette");
    await user.click(
      within(paletteAgain).getByText("Add Courses from Canvas…"),
    );
    expect(
      await screen.findByText("Add Courses from Canvas"),
    ).toBeInTheDocument();
  });

  it("renders account-aware SessionExpiredModal for PAT accounts and resumes sync after token update", async () => {
    const user = userEvent.setup();
    const secondAuth = demoProvider.authConnectPat(
      "canvas.gradschool.edu",
      "tok_old",
    );
    const unlisten = await useSyncStore.getState().initListeners();

    emitLocalTauriEvent(TAURI_EVENTS.SYNC_AUTH_REQUIRED, {
      runId: "run-99",
      accountId: secondAuth.institution!.id,
      institutionName: "canvas.gradschool.edu",
      institutionUrl: "https://canvas.gradschool.edu",
      authMethod: "pat",
      reason: "Access token rejected (401) while syncing DATA 301",
    });

    renderWithQueryClient(<SessionExpiredModal />);

    expect(
      await screen.findByText("Your school session expired"),
    ).toBeInTheDocument();
    expect(screen.getByText("canvas.gradschool.edu")).toBeInTheDocument();
    expect(
      screen.getByText(/Access token rejected \(401\)/i),
    ).toBeInTheDocument();

    // Automatically defaults to PAT input because authMethod === "pat"
    const patInput = screen.getByLabelText("New Personal Access Token");
    await user.type(patInput, "tok_new_valid_777");
    await user.click(
      screen.getByRole("button", { name: /Save Token & Resume/i }),
    );

    await waitFor(() => {
      expect(useSyncStore.getState().sessionExpired).toBeNull();
    });

    unlisten();
  });

  it("renders account-aware SessionExpiredModal for SSO accounts and resumes sync after SSO re-authentication", async () => {
    const user = userEvent.setup();
    const ssoAuth = demoProvider.authStartSsoLogin("canvas.northstate.edu");
    const unlisten = await useSyncStore.getState().initListeners();

    emitLocalTauriEvent(TAURI_EVENTS.SYNC_AUTH_REQUIRED, {
      runId: "run-100",
      accountId: ssoAuth.institution!.id,
      institutionName: "canvas.northstate.edu",
      institutionUrl: "https://canvas.northstate.edu",
      authMethod: "sso_cookie",
      reason: "SSO session cookie expired at item 14/40",
    });

    renderWithQueryClient(<SessionExpiredModal />);

    expect(
      await screen.findByText("Your school session expired"),
    ).toBeInTheDocument();
    expect(screen.getByText("canvas.northstate.edu")).toBeInTheDocument();
    expect(
      screen.getByText(/SSO session cookie expired at item 14\/40/i),
    ).toBeInTheDocument();

    // Defaults to School SSO tab and resumes via SSO re-login
    await user.click(
      screen.getByRole("button", { name: /Sign in Again to Resume/i }),
    );

    await waitFor(() => {
      expect(useSyncStore.getState().sessionExpired).toBeNull();
    });

    unlisten();
  });

  it("cleans trailing university registrar codes, suppresses false Active labels on past sticky-active semesters, and supports Select term", async () => {
    const user = userEvent.setup();
    const wbAccount = demoProvider.authConnectPat(
      "westbridge.instructure.com",
      "pat_wb_123",
    ).institution!;

    const wbRemoteCourses: RemoteCourseSummary[] = [
      {
        id: 9101,
        accountId: wbAccount.id,
        localCourseId: null,
        courseCode: "MGT-5410-OAN-001",
        name: "Product Analytics - MGT-5410-OAN-001",
        termId: 202208,
        termName: "Fall 2022",
        enrollmentState: "active",
        workflowState: "available",
        startAt: null,
        endAt: null,
        instructorNames: ["Prof. Daniel Hayes"],
        accessRestricted: false,
        alreadySynced: false,
        alreadyAdded: false,
        syncStatus: null,
        lastSyncedAt: null,
        activityStatus: "archived",
      },
      {
        id: 9102,
        accountId: wbAccount.id,
        localCourseId: null,
        courseCode: "CS-5510-O01",
        name: "Graduate Algorithms - CS-5510-O01",
        termId: 202208,
        termName: "Fall 2022",
        enrollmentState: "active",
        workflowState: "available",
        startAt: null,
        endAt: null,
        instructorNames: ["Dr. Mateo Silva", "Dr. Lin Chen"],
        accessRestricted: false,
        alreadySynced: false,
        alreadyAdded: false,
        syncStatus: null,
        lastSyncedAt: null,
        activityStatus: "archived",
      },
      {
        id: 9103,
        accountId: wbAccount.id,
        localCourseId: null,
        courseCode: "CS-5300-O01, OCY",
        name: "Software Engineering Process - CS-5300-O01, OCY",
        termId: 202205,
        termName: "Summer 2022",
        enrollmentState: "active",
        workflowState: "available",
        startAt: null,
        endAt: null,
        instructorNames: ["Prof. Marco Bellini"],
        accessRestricted: false,
        alreadySynced: false,
        alreadyAdded: false,
        syncStatus: null,
        lastSyncedAt: null,
        activityStatus: "archived",
      },
    ];

    vi.spyOn(ipc, "syncFetchRemoteCourses").mockResolvedValue(wbRemoteCourses);
    useUiStore.getState().openAddCoursesModal(wbAccount.id);

    renderWithQueryClient(<AppShell />);

    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText("MGT-5410")).toBeInTheDocument();
    expect(within(dialog).getByText("Product Analytics")).toBeInTheDocument();
    expect(within(dialog).getByText("CS-5510")).toBeInTheDocument();
    expect(within(dialog).getByText("Graduate Algorithms")).toBeInTheDocument();
    expect(within(dialog).getByText("CS-5300")).toBeInTheDocument();
    expect(
      within(dialog).getByText("Software Engineering Process"),
    ).toBeInTheDocument();

    // Historical Fall/Summer 2022 courses must NOT show false "Active" badges or filter pills
    expect(within(dialog).queryByText("Active")).not.toBeInTheDocument();
    expect(
      within(dialog).queryByRole("button", { name: /Active New/i }),
    ).not.toBeInTheDocument();

    // Clicking "Select term" on Fall 2022 selects both Fall 2022 courses cleanly
    await user.click(
      within(dialog).getByRole("button", { name: "Select term" }),
    );
    expect(
      within(dialog).getByRole("button", { name: /Add & Sync \(2\)/i }),
    ).toBeEnabled();
    expect(
      within(dialog).getByRole("button", { name: "Deselect term" }),
    ).toBeInTheDocument();

    vi.restoreAllMocks();
  });
});
