import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { AppShell } from "../components/layout/AppShell";
import { SettingsView } from "../components/settings/SettingsView";
import { demoProvider } from "../lib/demo-provider";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

const DEFAULT_INNER_WIDTH = window.innerWidth;

function setViewportWidth(width: number) {
  act(() => {
    Object.defineProperty(window, "innerWidth", {
      writable: true,
      configurable: true,
      value: width,
    });
    window.dispatchEvent(new Event("resize"));
  });
}

describe("UX overhaul workflows & responsive shell verification", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
    delete document.documentElement.dataset.accent;
    try {
      window.localStorage?.removeItem("locker:accent-preset");
    } catch {
      // Ignore restricted storage environments
    }
    setViewportWidth(1280);
  });

  afterEach(() => {
    setViewportWidth(DEFAULT_INNER_WIDTH);
  });

  it("returns cleanly from AddAccountDialog to AddCoursesDialog on Back to Courses and Cancel while preserving the selected account", async () => {
    const user = userEvent.setup();
    demoProvider.authConnectPat("canvas.extension.edu", "pat_ext_123");

    renderWithQueryClient(<AppShell />);
    expect(await screen.findByText("Your Vault")).toBeInTheDocument();

    // Open Add Courses from HomeDashboard
    const main = screen.getByRole("main");
    await user.click(
      within(main).getByRole("button", { name: /^Add Courses$/i }),
    );

    const addCoursesDialog = await screen.findByRole("dialog");
    expect(
      within(addCoursesDialog).getByText("Add Courses from Canvas"),
    ).toBeInTheDocument();

    // Switch account selector to the second account (canvas.extension.edu)
    await user.click(
      within(addCoursesDialog).getByRole("combobox", {
        name: "Canvas account",
      }),
    );
    await user.click(
      await screen.findByRole("option", { name: /canvas\.extension\.edu/i }),
    );
    expect(
      await within(addCoursesDialog).findByText("Systems Design Seminar"),
    ).toBeInTheDocument();

    // Navigate to Add Canvas Account -> Back to Courses restores Add Courses with canvas.extension.edu selected
    await user.click(
      within(addCoursesDialog).getByRole("button", {
        name: /Add Canvas Account/i,
      }),
    );

    const addAccountDialog = await screen.findByRole("dialog");
    expect(
      within(addAccountDialog).getByText("Add Canvas Account"),
    ).toBeInTheDocument();
    const backBtn = within(addAccountDialog).getByRole("button", {
      name: /Back to Courses/i,
    });
    expect(backBtn).toBeInTheDocument();

    await user.click(backBtn);

    const returnedDialog = await screen.findByRole("dialog");
    expect(
      within(returnedDialog).getByText("Add Courses from Canvas"),
    ).toBeInTheDocument();
    expect(
      await within(returnedDialog).findByText("Systems Design Seminar"),
    ).toBeInTheDocument();

    // Open Add Canvas Account again -> Cancel also returns to Add Courses with canvas.extension.edu preserved
    await user.click(
      within(returnedDialog).getByRole("button", {
        name: /Add Canvas Account/i,
      }),
    );
    const addAccountAgain = await screen.findByRole("dialog");
    expect(
      within(addAccountAgain).getByText("Add Canvas Account"),
    ).toBeInTheDocument();
    await user.click(
      within(addAccountAgain).getByRole("button", { name: "Cancel" }),
    );

    const returnedAfterCancel = await screen.findByRole("dialog");
    expect(
      within(returnedAfterCancel).getByText("Add Courses from Canvas"),
    ).toBeInTheDocument();
    expect(
      await within(returnedAfterCancel).findByText("Systems Design Seminar"),
    ).toBeInTheDocument();

    // Close Add Courses, open Add Account from Settings directly -> no Back to Courses button, Cancel closes all modals
    await user.click(
      within(returnedAfterCancel).getByRole("button", { name: "Cancel" }),
    );
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });

    const rail = screen.getByRole("complementary", {
      name: "Primary navigation",
    });
    await user.click(
      within(rail).getByRole("button", { name: /Vault & Auth/i }),
    );
    await user.click(
      await screen.findByRole("button", { name: /Add Canvas Account/i }),
    );

    const standaloneAccountDialog = await screen.findByRole("dialog");
    expect(
      within(standaloneAccountDialog).queryByRole("button", {
        name: /Back to Courses/i,
      }),
    ).not.toBeInTheDocument();

    await user.click(
      within(standaloneAccountDialog).getByRole("button", { name: "Cancel" }),
    );
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });
  });

  it("switches AccentPreset in SettingsView, updates documentElement.dataset.accent, and persists to localStorage", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<SettingsView />);

    expect(
      await screen.findByText("Vault & Auth Settings"),
    ).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: "Appearance" }));
    const accentGroup = screen.getByRole("group", { name: "Accent color" });
    const cobaltBtn = within(accentGroup).getByRole("button", {
      name: "Cobalt Ink",
    });
    const forestBtn = within(accentGroup).getByRole("button", {
      name: "Botanical Pine",
    });
    const indigoBtn = within(accentGroup).getByRole("button", {
      name: "Iris Violet",
    });
    const slateBtn = within(accentGroup).getByRole("button", {
      name: "Graphite Ink",
    });

    expect(cobaltBtn).toHaveAttribute("aria-pressed", "true");

    await user.click(forestBtn);
    expect(forestBtn).toHaveAttribute("aria-pressed", "true");
    expect(cobaltBtn).toHaveAttribute("aria-pressed", "false");
    expect(document.documentElement.dataset.accent).toBe("forest");
    expect(window.localStorage.getItem("locker:accent-preset")).toBe("forest");
    expect(useUiStore.getState().accentPreset).toBe("forest");

    await user.click(indigoBtn);
    expect(indigoBtn).toHaveAttribute("aria-pressed", "true");
    expect(document.documentElement.dataset.accent).toBe("indigo");
    expect(window.localStorage.getItem("locker:accent-preset")).toBe("indigo");

    await user.click(slateBtn);
    expect(slateBtn).toHaveAttribute("aria-pressed", "true");
    expect(document.documentElement.dataset.accent).toBe("slate");
    expect(window.localStorage.getItem("locker:accent-preset")).toBe("slate");
  });

  it("shows a proactive expired-account Reconnect warning banner on HomeDashboard and clears it after reconnecting", async () => {
    const user = userEvent.setup();
    const ext = demoProvider.authConnectPat(
      "canvas.extension.edu",
      "pat_expired_001",
    );
    const extId = ext.institution!.id;
    demoProvider.markAccountExpired(extId);

    renderWithQueryClient(<AppShell />);

    const banner = await screen.findByTestId("expired-account-banner");
    expect(
      within(banner).getByText(/Your canvas\.extension\.edu session expired/i),
    ).toBeInTheDocument();

    await user.click(
      within(banner).getByRole("button", { name: /Reconnect/i }),
    );

    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByText("Reconnect Canvas Account"),
    ).toBeInTheDocument();
    expect(within(dialog).getByLabelText("School Canvas URL")).toBeDisabled();

    await user.type(
      within(dialog).getByLabelText("Personal Access Token"),
      "pat_fresh_999",
    );
    await user.click(
      within(dialog).getByRole("button", { name: /Update Access Token/i }),
    );

    await waitFor(() => {
      expect(
        screen.queryByTestId("expired-account-banner"),
      ).not.toBeInTheDocument();
    });
  });

  it("handles responsive AppShell breakpoints (wide, compact, narrow), macOS 76px safe inset when inspector expands with rail collapsed, and routes MyWorkTab / PostsTab to SplitInspector", async () => {
    const platformSpy = vi
      .spyOn(window.navigator, "platform", "get")
      .mockReturnValue("MacIntel");
    try {
      const user = userEvent.setup();
      setViewportWidth(1280);
      renderWithQueryClient(<AppShell />);

      expect(await screen.findByText("Your Vault")).toBeInTheDocument();
      expect(useUiStore.getState().appShellMounted).toBe(true);

      // 1. Wide (1280px): inline rail visible, MyWorkTab & PostsTab route into SplitInspector
      const wideRail = screen.getByRole("complementary", {
        name: "Primary navigation",
      });
      expect(wideRail).toHaveAttribute("data-variant", "inline");

      await user.click(within(wideRail).getByText("Intro to Systems"));
      expect(await screen.findByText("Course Syllabus")).toBeInTheDocument();

      // MyWorkTab inside AppShell routes assignment into expanded SplitInspector
      await user.click(screen.getByRole("tab", { name: /My Work/i }));
      await user.click(
        await screen.findByText("HW 01 — Custom Memory Allocator"),
      );

      const assignmentInspector = await screen.findByTestId("split-inspector");
      expect(assignmentInspector).toHaveAttribute("data-layout", "expanded");
      expect(
        await within(assignmentInspector).findByTestId(
          "assignment-submission-split",
        ),
      ).toBeInTheDocument();
      expect(screen.queryByRole("main")).not.toBeInTheDocument();

      // Collapsing rail while inspectorExpanded hides <main> must keep Show navigation rail + pl-[76px] safe inset
      await user.click(
        within(wideRail).getByRole("button", { name: "Hide navigation rail" }),
      );
      expect(
        screen.queryByRole("complementary", { name: "Primary navigation" }),
      ).not.toBeInTheDocument();
      expect(screen.queryByRole("main")).not.toBeInTheDocument();

      const expandedShowRailBtn = within(assignmentInspector).getByRole(
        "button",
        {
          name: "Show navigation rail",
        },
      );
      expect(expandedShowRailBtn).toBeInTheDocument();
      const inspectorHeaderBar = expandedShowRailBtn.closest(
        "[data-tauri-drag-region]",
      );
      expect(inspectorHeaderBar).not.toBeNull();
      expect(inspectorHeaderBar!.className).toContain("pl-[76px]");

      // Clicking Show navigation rail restores inline rail in wide mode
      await user.click(expandedShowRailBtn);
      expect(
        screen.getByRole("complementary", { name: "Primary navigation" }),
      ).toHaveAttribute("data-variant", "inline");

      // Close assignment inspector and verify PostsTab routes to SplitInspector (non-expanded split)
      await user.click(
        within(assignmentInspector).getByRole("button", {
          name: "Close inspector",
        }),
      );
      await user.click(screen.getByRole("tab", { name: /Posts/i }));
      const postRowTitle = await screen.findByText(
        "Final Project Ideas — Systems & Memory",
      );
      await user.click(postRowTitle);

      const postInspector = await screen.findByTestId("split-inspector");
      expect(postInspector).toHaveAttribute("data-layout", "split");
      expect(
        await within(postInspector).findByText("Maya Lin"),
      ).toBeInTheDocument();
      expect(postRowTitle.closest('[role="button"]')).toHaveAttribute(
        "aria-current",
        "true",
      );

      // Close post inspector before testing compact & narrow breakpoints
      await user.click(
        within(postInspector).getByRole("button", { name: "Close inspector" }),
      );

      // 2. Compact (960px Tauri min): inline rail visible while browsing, auto-collapses when inspector opens
      setViewportWidth(960);
      expect(
        screen.getByRole("complementary", { name: "Primary navigation" }),
      ).toHaveAttribute("data-variant", "inline");

      await user.click(screen.getByRole("tab", { name: /Modules/i }));
      await user.click(await screen.findByText("Week 4 Readings"));

      const compactInspector = await screen.findByTestId("split-inspector");
      expect(compactInspector).toHaveAttribute("data-layout", "split");
      // Inline rail auto-collapsed so <main> stays >= 350px
      expect(
        screen.queryByRole("complementary", { name: "Primary navigation" }),
      ).not.toBeInTheDocument();
      const compactTitleBar = screen.getByTestId("window-title-bar");
      expect(compactTitleBar.className).toContain("pl-[76px]");
      expect(
        within(compactTitleBar).getByRole("button", {
          name: "Show navigation rail",
        }),
      ).toBeInTheDocument();

      // Expanding full width at 960px hides <main> and keeps Show navigation rail inside pl-[76px] chrome bar
      await user.click(
        within(compactInspector).getByRole("button", {
          name: "Expand full width",
        }),
      );
      expect(screen.queryByRole("main")).not.toBeInTheDocument();
      const compactExpandedBtn = within(compactInspector).getByRole("button", {
        name: "Show navigation rail",
      });
      expect(
        compactExpandedBtn.closest("[data-tauri-drag-region]")!.className,
      ).toContain("pl-[76px]");

      // Clicking Show navigation rail while auto-collapsed opens the slide-over drawer
      await user.click(compactExpandedBtn);
      const drawerRail = await screen.findByRole("complementary", {
        name: "Primary navigation",
      });
      expect(drawerRail).toHaveAttribute("data-variant", "drawer");
      await user.click(
        within(drawerRail).getByRole("button", {
          name: "Hide navigation rail",
        }),
      );

      // Closing inspector at 960px restores inline rail automatically
      await user.click(
        within(compactInspector).getByRole("button", {
          name: "Close inspector",
        }),
      );
      expect(
        await screen.findByRole("complementary", {
          name: "Primary navigation",
        }),
      ).toHaveAttribute("data-variant", "inline");

      // 3. Narrow (390px mobile sheet mode): rail collapses to drawer, SplitInspector renders full-viewport sheet with Back button
      setViewportWidth(390);
      expect(
        screen.queryByRole("complementary", { name: "Primary navigation" }),
      ).not.toBeInTheDocument();

      const narrowTitleBar = screen.getByTestId("window-title-bar");
      expect(narrowTitleBar.className).toContain("pl-[76px]");
      await user.click(
        within(narrowTitleBar).getByRole("button", {
          name: "Show navigation rail",
        }),
      );
      const narrowDrawer = await screen.findByRole("complementary", {
        name: "Primary navigation",
      });
      expect(narrowDrawer).toHaveAttribute("data-variant", "drawer");
      await user.click(
        within(narrowDrawer).getByRole("button", {
          name: "Hide navigation rail",
        }),
      );

      await user.click(await screen.findByText("Week 4 Readings"));
      const narrowSheet = await screen.findByTestId("split-inspector");
      expect(narrowSheet).toHaveAttribute("data-layout", "sheet");
      const sheetBackBtn = within(narrowSheet).getByRole("button", {
        name: "Back",
      });
      expect(sheetBackBtn).toBeInTheDocument();
      expect(
        within(narrowSheet)
          .getByRole("button", { name: "Show navigation rail" })
          .closest("[data-tauri-drag-region]")!.className,
      ).toContain("pl-[76px]");

      await user.click(sheetBackBtn);
      expect(screen.queryByTestId("split-inspector")).not.toBeInTheDocument();
    } finally {
      platformSpy.mockRestore();
    }
  });
});
