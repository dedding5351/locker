import { beforeEach, describe, expect, it, vi } from "vitest";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { SyncView } from "../components/sync/SyncDrawer";
import { CourseHub } from "../components/course/CourseHub";
import { HomeDashboard } from "../components/dashboard/HomeDashboard";
import { SettingsView } from "../components/settings/SettingsView";
import { demoProvider } from "../lib/demo-provider";
import { ipc } from "../lib/ipc";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

describe("Auto-Sync, Smart Sync Scope, Fresh Sync & Course Discovery UX", () => {
  beforeEach(() => {
    demoProvider.reset();
    demoProvider.vaultSeedDemo();
    useSyncStore.getState().reset();
    useUiStore.setState({
      activeView: "sync",
      activeCourseId: 101,
      activeCourseTab: "overview",
      syncDrawerOpen: false,
    });
  });

  it("defaults primary sync action to active courses, opens split menu for Fresh Sync, and discovers new active courses", async () => {
    const user = userEvent.setup();
    const smartSpy = vi.spyOn(ipc, "syncStartSmart");
    renderWithQueryClient(<SyncView />);

    // Demo Vault has 2 active (CS 101, PHIL 204) and 1 archived (MATH 240)
    const primaryBtn = await screen.findByTestId("sync-primary-btn");
    await waitFor(() => {
      expect(primaryBtn).toHaveTextContent("Sync Active (2)");
    });

    // Clicking primary button syncs only the 2 active courses
    await user.click(primaryBtn);
    await waitFor(() => {
      expect(smartSpy).toHaveBeenCalledWith("active", false);
    });
    expect(useSyncStore.getState().snapshot.coursesTotal).toBe(2);

    // Open split dropdown menu -> click "Fresh sync all"
    await user.click(screen.getByTestId("sync-options-trigger"));
    const menu = await screen.findByRole("menu", { name: "Sync options" });
    expect(
      within(menu).getByRole("menuitem", { name: /Sync active courses/i }),
    ).toBeInTheDocument();
    expect(
      within(menu).getByRole("menuitem", { name: /Sync all courses/i }),
    ).toBeInTheDocument();

    await user.click(
      within(menu).getByRole("menuitem", { name: /Fresh sync all/i }),
    );
    await waitFor(() => {
      expect(smartSpy).toHaveBeenCalledWith("all", true);
    });
    expect(useSyncStore.getState().snapshot.coursesTotal).toBe(3);

    // Trigger course discovery -> finds active CS 220, ignores concluded ECON 105
    await user.click(screen.getByTestId("sync-options-trigger"));
    const menu2 = await screen.findByRole("menu", { name: "Sync options" });
    await user.click(
      within(menu2).getByRole("menuitem", { name: /Check for new courses/i }),
    );

    const strip = await screen.findByTestId("discovered-courses-strip");
    expect(within(strip).getByText("CS 220")).toBeInTheDocument();
    expect(within(strip).queryByText("ECON 105")).not.toBeInTheDocument();

    // Dismissing CS 220 removes banner and stays dismissed on rescan
    await user.click(
      within(strip).getByRole("button", { name: "Dismiss CS 220" }),
    );
    await waitFor(() => {
      expect(
        screen.queryByTestId("discovered-courses-strip"),
      ).not.toBeInTheDocument();
    });

    await ipc.syncCheckNewCourses();
    expect(demoProvider.syncGetAutoStatus().discoveredCourses).toHaveLength(0);

    smartSpy.mockRestore();
  });

  it("renders newly discovered active courses on HomeDashboard and lets user Add & Sync in one click", async () => {
    const user = userEvent.setup();
    const status = await ipc.syncCheckNewCourses();
    useSyncStore.getState().setAutoStatus(status);

    renderWithQueryClient(<HomeDashboard />);

    const strip = await screen.findByTestId("discovered-courses-strip");
    expect(
      within(strip).getByText(/1 new active course found on Canvas/i),
    ).toBeInTheDocument();
    expect(within(strip).getByText("CS 220")).toBeInTheDocument();

    await user.click(
      within(strip).getByRole("button", { name: /Add & Sync/i }),
    );

    await waitFor(() => {
      expect(
        screen.queryByTestId("discovered-courses-strip"),
      ).not.toBeInTheDocument();
    });
    expect(
      demoProvider.libraryListCourses().some((c) => c.courseCode === "CS 220"),
    ).toBe(true);
  });

  it("supports per-course Fresh Sync and Auto-Sync policy overrides in CourseHub", async () => {
    const user = userEvent.setup();
    const startSpy = vi.spyOn(ipc, "syncStart");
    renderWithQueryClient(<CourseHub courseId={101} />);

    const optionsTrigger = await screen.findByTestId(
      "course-hub-sync-options-trigger",
    );
    await user.click(optionsTrigger);

    const menu = await screen.findByRole("menu", {
      name: "Course sync options",
    });
    await user.click(
      within(menu).getByRole("menuitem", {
        name: /Fresh sync \(hard reload\)/i,
      }),
    );
    await waitFor(() => {
      expect(startSpy).toHaveBeenCalledWith([101], { forceFullResync: true });
    });

    // Switch course 101 to Manual only -> inline header subtitle reflects override
    await user.click(optionsTrigger);
    const menu2 = await screen.findByRole("menu", {
      name: "Course sync options",
    });
    await user.click(
      within(menu2).getByRole("menuitemradio", { name: /Manual only/i }),
    );

    expect(await screen.findByText(/Manual sync only/i)).toBeInTheDocument();
    expect(
      demoProvider.libraryListCourses().find((c) => c.id === 101)
        ?.autoSyncEligible,
    ).toBe(false);

    startSpy.mockRestore();
  });

  it("auto-saves Automatic Sync & Discovery settings in SettingsView", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<SettingsView />);

    await user.click(
      await screen.findByRole("tab", { name: "Sync & Readings" }),
    );
    const card = await screen.findByTestId("settings-auto-sync-card");
    expect(
      within(card).getByText("Automatic Sync & Discovery"),
    ).toBeInTheDocument();

    // Change cadence to Every 6 hours
    await user.click(
      within(card).getByRole("button", { name: "Every 6 hours" }),
    );
    await waitFor(() => {
      expect(demoProvider.vaultGetSettings().autoSyncCadence).toBe(
        "every_6_hours",
      );
    });

    // Change course discovery to Auto-add active
    await user.click(
      within(card).getByRole("button", { name: /Auto-add active/i }),
    );
    await waitFor(() => {
      expect(demoProvider.vaultGetSettings().autoDiscoverCourses).toBe(
        "auto_add_active",
      );
    });

    // Toggle background auto-sync off
    const toggle = within(card).getByRole("switch", {
      name: /Background auto-sync/i,
    });
    await user.click(toggle);
    await waitFor(() => {
      expect(demoProvider.vaultGetSettings().autoSyncEnabled).toBe(false);
    });
  });

  it("expands Course sync scope in SyncView and lets user inspect active vs archived courses", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<SyncView />);

    const scopeCard = await screen.findByTestId("sync-course-scope-card");
    expect(
      within(scopeCard).getByText(/2 included · 1 archived/i),
    ).toBeInTheDocument();

    await user.click(
      within(scopeCard).getByRole("button", { name: /Course sync scope/i }),
    );
    expect(
      await within(scopeCard).findByTestId("sync-scope-row-101"),
    ).toBeInTheDocument();
    expect(
      within(scopeCard).getByTestId("sync-scope-row-240"),
    ).toHaveTextContent(/Manual only · Concluded course/i);
  });
});
