import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Toaster } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CourseHub } from "../components/course/CourseHub";
import { AppShell } from "../components/layout/AppShell";
import { GeminiNotebookModal } from "../components/notebook/GeminiNotebookModal";
import { SettingsView } from "../components/settings/SettingsView";
import { demoProvider } from "../lib/demo-provider";
import { emitLocalTauriEvent, ipc } from "../lib/ipc";
import { IPC_COMMANDS, TAURI_EVENTS } from "../lib/types";
import { credentialStoreName } from "../lib/platform";
import { useNotebookStore } from "../stores/notebook-store";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

describe("Gemini Notebook UI Integration Suite", () => {
  beforeEach(() => {
    window.localStorage.clear();
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
    useNotebookStore.getState().reset();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("locks all 15 snake_case IPC commands and 2 streaming events", () => {
    expect(IPC_COMMANDS.NOTEBOOK_GET_AUTH_STATUS).toBe(
      "notebook_get_auth_status",
    );
    expect(IPC_COMMANDS.NOTEBOOK_CONNECT_GOOGLE).toBe(
      "notebook_connect_google",
    );
    expect(IPC_COMMANDS.NOTEBOOK_DISCONNECT_GOOGLE).toBe(
      "notebook_disconnect_google",
    );
    expect(IPC_COMMANDS.NOTEBOOK_SAVE_CUSTOM_OAUTH_CONFIG).toBe(
      "notebook_save_custom_oauth_config",
    );
    expect(IPC_COMMANDS.NOTEBOOK_CLEAR_CUSTOM_OAUTH_CONFIG).toBe(
      "notebook_clear_custom_oauth_config",
    );
    expect(IPC_COMMANDS.NOTEBOOK_SET_PLAN_TIER).toBe("notebook_set_plan_tier");
    expect(IPC_COMMANDS.NOTEBOOK_LIST_COURSE_NOTEBOOKS).toBe(
      "notebook_list_course_notebooks",
    );
    expect(IPC_COMMANDS.NOTEBOOK_PLAN_EXPORT).toBe("notebook_plan_export");
    expect(IPC_COMMANDS.NOTEBOOK_START_EXPORT).toBe("notebook_start_export");
    expect(IPC_COMMANDS.NOTEBOOK_PLAN_APPEND).toBe("notebook_plan_append");
    expect(IPC_COMMANDS.NOTEBOOK_START_APPEND).toBe("notebook_start_append");
    expect(IPC_COMMANDS.NOTEBOOK_GET_EXPORT_STATUS).toBe(
      "notebook_get_export_status",
    );
    expect(IPC_COMMANDS.NOTEBOOK_CANCEL_EXPORT).toBe("notebook_cancel_export");
    expect(IPC_COMMANDS.NOTEBOOK_REMOVE_COURSE_NOTEBOOK).toBe(
      "notebook_remove_course_notebook",
    );
    expect(IPC_COMMANDS.NOTEBOOK_RENAME_COURSE_NOTEBOOK).toBe(
      "notebook_rename_course_notebook",
    );
    expect(IPC_COMMANDS.NOTEBOOK_REVEAL_PACK_DIR).toBe(
      "notebook_reveal_pack_dir",
    );

    expect(TAURI_EVENTS.NOTEBOOK_EXPORT_PROGRESS).toBe(
      "notebook_export:progress",
    );
    expect(TAURI_EVENTS.NOTEBOOK_EXPORT_FINISHED).toBe(
      "notebook_export:finished",
    );
  });

  it("renders Course Hub button for 0-notebook courses, hides Overview strip, and opens Create modal", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(
      <>
        <CourseHub courseId={204} />
        <GeminiNotebookModal />
      </>,
    );

    const btn = await screen.findByTestId("course-hub-notebook-btn");
    expect(btn).toHaveTextContent("Gemini Notebook");
    expect(
      screen.queryByTestId("overview-study-notebooks-strip"),
    ).not.toBeInTheDocument();

    await user.click(btn);
    expect(
      await screen.findByTestId("gemini-notebook-modal"),
    ).toBeInTheDocument();
    expect(screen.getByText("Create Study Notebook")).toBeInTheDocument();
  });

  it("renders Notebooks (1) +2 badge, Overview Study Notebooks strip, popover actions, real IPC rename, and unlink", async () => {
    const user = userEvent.setup();
    const renameSpy = vi.spyOn(ipc, "notebookRenameCourseNotebook");
    renderWithQueryClient(
      <>
        <CourseHub courseId={101} />
        <GeminiNotebookModal />
        <Toaster />
      </>,
    );

    const btn = await screen.findByTestId("course-hub-notebook-btn");
    await waitFor(() => {
      expect(btn).toHaveTextContent("Notebooks (1)");
    });
    expect(
      screen.getByTestId("course-hub-notebook-pending-badge"),
    ).toHaveTextContent("+2");

    // Overview strip appears conditionally when >=1 notebook exists
    const strip = await screen.findByTestId("overview-study-notebooks-strip");
    expect(
      within(strip).getByText("CS 101 · Intro to Systems"),
    ).toBeInTheDocument();
    expect(
      within(strip).getByRole("button", { name: /Sync 2 new sources/i }),
    ).toBeInTheDocument();
    expect(
      within(strip).getByRole("button", { name: /Add sources to CS 101/i }),
    ).toBeInTheDocument();

    // Open anchored popover
    await user.click(btn);
    const menu = await screen.findByTestId("course-notebooks-menu");
    expect(within(menu).getByText("Study Notebooks (1)")).toBeInTheDocument();
    expect(
      within(menu).getByRole("button", { name: /^Open$/i }),
    ).toBeInTheDocument();
    expect(
      within(menu).getByRole("button", { name: /Sync \+2 new/i }),
    ).toBeInTheDocument();
    expect(
      within(menu).getByRole("button", { name: /Add sources/i }),
    ).toBeInTheDocument();
    expect(
      within(menu).getByTestId("course-notebooks-new-btn"),
    ).toBeInTheDocument();

    // Real IPC rename updates both popover and Overview strip (remoteUpdated: true)
    await user.click(
      within(menu).getByRole("button", {
        name: /Rename CS 101 · Intro to Systems/i,
      }),
    );
    const renameInput = within(menu).getByLabelText("Rename notebook");
    await user.clear(renameInput);
    await user.type(renameInput, "CS 101 Midterm Prep");
    await user.click(
      within(menu).getByRole("button", { name: "Save notebook name" }),
    );

    await waitFor(() => {
      expect(renameSpy).toHaveBeenCalledWith(
        "demo-nb-cs101",
        "CS 101 Midterm Prep",
      );
    });
    expect(
      await screen.findByText("Renamed in Locker & Gemini Notebook"),
    ).toBeInTheDocument();
    expect(
      window.localStorage.getItem("locker:notebook-title-overrides"),
    ).toBeNull();
    expect(
      await within(menu).findByText("CS 101 Midterm Prep"),
    ).toBeInTheDocument();
    await waitFor(() => {
      expect(
        within(screen.getByTestId("overview-study-notebooks-strip")).getByText(
          "CS 101 Midterm Prep",
        ),
      ).toBeInTheDocument();
    });

    // Rename when backend reports remoteUpdated: false shows fallback toast and still updates both views
    const realRename =
      demoProvider.notebookRenameCourseNotebook.bind(demoProvider);
    renameSpy.mockImplementationOnce(async (id, nextTitle) => {
      const res = realRename(id, nextTitle);
      return { ...res, remoteUpdated: false };
    });

    await user.click(
      within(menu).getByRole("button", {
        name: /Rename CS 101 Midterm Prep/i,
      }),
    );
    const renameInput2 = within(menu).getByLabelText("Rename notebook");
    await user.clear(renameInput2);
    await user.type(renameInput2, "CS 101 Final Review");
    await user.click(
      within(menu).getByRole("button", { name: "Save notebook name" }),
    );

    expect(
      await screen.findByText(
        "Renamed in Locker (remote rename was not applied)",
      ),
    ).toBeInTheDocument();
    expect(
      await within(menu).findByText("CS 101 Final Review"),
    ).toBeInTheDocument();
    await waitFor(() => {
      expect(
        within(screen.getByTestId("overview-study-notebooks-strip")).getByText(
          "CS 101 Final Review",
        ),
      ).toBeInTheDocument();
    });

    // Remove link shows calm clarification and removes local row only
    await user.click(
      within(menu).getByRole("button", {
        name: /Remove link for CS 101 Final Review/i,
      }),
    );
    expect(
      within(menu).getByText(
        /Removes link from Locker; does not delete the notebook in Google/i,
      ),
    ).toBeInTheDocument();
    await user.click(within(menu).getByRole("button", { name: "Remove link" }));

    await waitFor(() => {
      expect(screen.getByTestId("course-hub-notebook-btn")).toHaveTextContent(
        "Gemini Notebook",
      );
    });
    expect(
      screen.queryByTestId("overview-study-notebooks-strip"),
    ).not.toBeInTheDocument();
  });

  it("handles Create modal scopes, study toggles, inline tier switch, Tier-2 overflow Merge/Split, and Planned Sources drawer", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<GeminiNotebookModal />);

    act(() => {
      useNotebookStore.getState().openCreateModal(101);
    });

    const modal = await screen.findByTestId("gemini-notebook-modal");
    const budgetBar = within(modal).getByTestId("notebook-budget-bar");

    await waitFor(() => {
      expect(budgetBar).toHaveTextContent(/\/ 50 sources/);
    });

    // 1. Switch scope: Full course -> By module -> uncheck one module -> title updates
    const scopePills = within(modal).getByTestId("notebook-scope-pills");
    await user.click(
      within(scopePills).getByRole("button", { name: "By module" }),
    );
    const modPicker = await within(modal).findByTestId(
      "notebook-module-picker",
    );
    expect(
      within(modPicker).getByText("01 - Memory & Pointers"),
    ).toBeInTheDocument();
    const modCheckboxes = within(modPicker).getAllByRole("checkbox");
    expect(modCheckboxes.length).toBeGreaterThanOrEqual(2);
    await user.click(modCheckboxes[1]);
    await waitFor(() => {
      const titleInput = within(modal).getByLabelText(
        "Notebook title",
      ) as HTMLInputElement;
      expect(titleInput.value).toContain("01 - Memory & Pointers");
    });

    // 2. Switch scope to Custom -> reveals searchable item picker
    await user.click(
      within(scopePills).getByRole("button", { name: "Custom" }),
    );
    const customPicker = await within(modal).findByTestId(
      "notebook-custom-picker",
    );
    expect(
      within(customPicker).getByPlaceholderText(
        /Filter files, pages, assignments/i,
      ),
    ).toBeInTheDocument();

    // Return to Full course for toggle & preview checks
    await user.click(
      within(scopePills).getByRole("button", { name: "Full course" }),
    );

    // 3. Toggle My work & graded feedback ON -> shows calm "Labeled as student work" note & updates budget
    const initialBudgetText = budgetBar.textContent ?? "";
    expect(
      within(modal).queryByTestId("notebook-my-work-note"),
    ).not.toBeInTheDocument();
    const myWorkSwitch = within(modal).getByRole("switch", {
      name: /My work & graded feedback/i,
    });
    expect(myWorkSwitch).toHaveAttribute("aria-checked", "false");
    await user.click(myWorkSwitch);
    expect(
      within(modal).getByTestId("notebook-my-work-note"),
    ).toHaveTextContent("Labeled as student work");
    await waitFor(() => {
      expect(budgetBar.textContent).not.toBe(initialBudgetText);
    });

    // Class Q&A inline High signal / All pills shown while enabled, hidden cleanly when turned off
    const qaPills = within(modal).getByTestId("notebook-qa-mode-pills");
    await user.click(within(qaPills).getByRole("button", { name: "All" }));
    const qaSwitch = within(modal).getByRole("switch", {
      name: /Class Q&A & announcements/i,
    });
    expect(qaSwitch).toHaveAttribute("aria-checked", "true");
    await user.click(qaSwitch);
    expect(qaSwitch).toHaveAttribute("aria-checked", "false");
    expect(
      within(modal).queryByTestId("notebook-qa-mode-pills"),
    ).not.toBeInTheDocument();
    expect(
      within(modal).getByText("Excluded from this notebook"),
    ).toBeInTheDocument();

    // 4. Expand inline "Inspect (N)" drawer -> shows planned items + honest skipped archive note
    await user.click(
      within(modal).getByTestId("notebook-preview-sources-toggle"),
    );
    expect(
      await within(modal).findByText("Course Overview & Syllabus.md"),
    ).toBeInTheDocument();
    expect(
      within(modal).getByText("My Work & Graded Feedback.md"),
    ).toBeInTheDocument();
    expect(
      within(modal).getByText("lab01-starter-kit.zip"),
    ).toBeInTheDocument();
    expect(within(modal).getByText("Archive")).toBeInTheDocument();

    // 5. Switch inline plan tier Free 50 -> Pro 300
    const tierSelect = within(modal).getByTestId("notebook-inline-tier-select");
    await user.selectOptions(tierSelect, "pro");
    await waitFor(() => {
      expect(budgetBar).toHaveTextContent(/\/ 300 sources/);
    });

    // 6. Trigger Tier-2 overflow on Free 50 cap -> Merge vs Split banner + CTA update
    demoProvider.setDemoNotebookForceOverflow(true);
    await user.selectOptions(tierSelect, "free");

    const overflowBanner = await within(modal).findByTestId(
      "notebook-overflow-banner",
    );
    expect(
      within(overflowBanner).getByText(/Merge PDFs by module \(Recommended\)/i),
    ).toBeInTheDocument();
    expect(
      within(overflowBanner).getByText(/Split into 2 notebooks/i),
    ).toBeInTheDocument();
    expect(
      within(modal).getByTestId("notebook-create-api-btn"),
    ).toHaveTextContent("Create in Gemini Notebook");

    await user.click(
      within(overflowBanner).getByTestId("overflow-choice-split"),
    );
    await waitFor(() => {
      expect(
        within(modal).getByTestId("notebook-create-api-btn"),
      ).toHaveTextContent("Create 2 Notebooks");
    });
  });

  it("shows inline Google Sign-In when disconnected and promotes Save Pack Locally without a disabled cloud CTA when OAuth is unconfigured", async () => {
    const user = userEvent.setup();
    demoProvider.notebookDisconnectGoogle();
    renderWithQueryClient(<GeminiNotebookModal />);

    act(() => {
      useNotebookStore.getState().openCreateModal(101);
    });

    const modal = await screen.findByTestId("gemini-notebook-modal");
    const signInBar = await within(modal).findByTestId(
      "notebook-inline-signin-bar",
    );
    expect(
      within(signInBar).getByText(/Connect your personal Gmail account/i),
    ).toBeInTheDocument();
    expect(within(modal).getByTestId("notebook-create-api-btn")).toBeDisabled();

    // Clicking inline Connect Google account connects without closing the modal
    await user.click(within(signInBar).getByTestId("modal-google-connect-btn"));
    await waitFor(() => {
      expect(
        within(modal).getByText(/student\.demo@gmail\.com/i),
      ).toBeInTheDocument();
      expect(
        within(modal).getByTestId("notebook-create-api-btn"),
      ).toBeEnabled();
    });

    // Now test unconfigured open-source source build (oauthConfigured = false)
    act(() => {
      useNotebookStore.getState().closeModal();
    });
    demoProvider.notebookDisconnectGoogle();
    demoProvider.setDemoNotebookOAuthConfigured(false);

    act(() => {
      useNotebookStore.getState().openCreateModal(101);
    });

    const unconfiguredModal = await screen.findByTestId(
      "gemini-notebook-modal",
    );
    const notice = await within(unconfiguredModal).findByTestId(
      "notebook-oauth-unconfigured-notice",
    );
    expect(notice).toHaveTextContent(
      /Want 1-click cloud upload\? Configure Google OAuth in Settings/i,
    );
    // No disabled cloud button competing with the primary local CTA
    expect(
      within(unconfiguredModal).queryByTestId("notebook-create-api-btn"),
    ).not.toBeInTheDocument();
    await waitFor(() => {
      expect(
        within(unconfiguredModal).getByTestId("notebook-export-local-btn"),
      ).toBeEnabled();
    });

    // Clicking the quiet Settings link closes modal and opens Settings -> Integrations tab
    await user.click(within(notice).getByRole("button", { name: "Settings" }));
    expect(useUiStore.getState().activeView).toBe("settings");
    expect(useUiStore.getState().activeSettingsTab).toBe("integrations");
    expect(useNotebookStore.getState().modalState.open).toBe(false);
  });

  it("shows clear planning error with Retry recovery, ignores title edits for planning, and lets Clear/None empty module selection", async () => {
    const user = userEvent.setup();
    const realPlanExport = ipc.notebookPlanExport.bind(ipc);
    let failOnce = true;
    const planSpy = vi
      .spyOn(ipc, "notebookPlanExport")
      .mockImplementation(async (req) => {
        if (failOnce) {
          failOnce = false;
          throw { code: "DB_POOL", message: "Database connection pool error" };
        }
        return realPlanExport(req);
      });

    renderWithQueryClient(<GeminiNotebookModal />);

    act(() => {
      useNotebookStore.getState().openCreateModal(101);
    });

    const modal = await screen.findByTestId("gemini-notebook-modal");
    const budgetBar = within(modal).getByTestId("notebook-budget-bar");

    // Shows clear error + Retry instead of spinning forever or showing 0 / 50 sources
    expect(
      await within(budgetBar).findByText("Database connection pool error"),
    ).toBeInTheDocument();
    expect(budgetBar).not.toHaveTextContent(/0 \/ 50 sources/);

    // Clicking Retry recovers cleanly
    await user.click(within(budgetBar).getByTestId("notebook-plan-retry-btn"));
    await waitFor(() => {
      expect(budgetBar).toHaveTextContent(/\/ 50 sources/);
    });

    // Editing the notebook title must NOT trigger extra notebookPlanExport calls
    const callsBeforeTyping = planSpy.mock.calls.length;
    const titleInput = within(modal).getByLabelText("Notebook title");
    await user.type(titleInput, " Midterm");
    await new Promise((r) => setTimeout(r, 160));
    expect(planSpy.mock.calls.length).toBe(callsBeforeTyping);

    // Switching to By module and clicking None genuinely clears all modules (does not snap back)
    const scopePills = within(modal).getByTestId("notebook-scope-pills");
    await user.click(
      within(scopePills).getByRole("button", { name: "By module" }),
    );
    const modPicker = await within(modal).findByTestId(
      "notebook-module-picker",
    );
    await user.click(
      within(modPicker).getByRole("button", { name: "Clear module selection" }),
    );
    await waitFor(() => {
      expect(modPicker).toHaveTextContent(/0 of \d+ modules/);
      expect(planSpy).toHaveBeenLastCalledWith(
        expect.objectContaining({
          scope: { kind: "modules", moduleIds: [], excludedItemKeys: [] },
        }),
      );
    });
  });

  it("handles Append modal flow with new sources and optional modified files checkbox", async () => {
    const user = userEvent.setup();
    const notebooks = demoProvider.notebookListCourseNotebooks(101);
    const nbId = notebooks[0].id;

    // Spy on planAppend to include 1 modified item alongside the 2 new demo sources
    const basePlan = demoProvider.notebookPlanAppend(nbId);
    vi.spyOn(ipc, "notebookPlanAppend").mockResolvedValue({
      ...basePlan,
      modifiedItems: [
        {
          itemKey: "syllabus:101",
          title: "Course Syllabus",
          previousExportedFilename: "Course Overview & Syllabus.md",
          suggestedAppendName: "Course Overview & Syllabus (Updated Dec 1).md",
        },
      ],
    });
    const appendSpy = vi.spyOn(ipc, "notebookStartAppend");

    renderWithQueryClient(<GeminiNotebookModal />);

    act(() => {
      useNotebookStore.getState().openAppendModal(101, nbId);
    });

    const modal = await screen.findByTestId("gemini-notebook-modal");
    expect(
      await within(modal).findByText("Week 5 - Virtual Memory & Paging.pdf"),
    ).toBeInTheDocument();
    expect(
      within(modal).getByText(
        "Class Q&A & Announcements Update (2026-12-01).md",
      ),
    ).toBeInTheDocument();
    expect(
      within(modal).getByText(
        /Course Overview & Syllabus\.md changed on Canvas/i,
      ),
    ).toBeInTheDocument();

    const submitBtn = within(modal).getByTestId("notebook-append-submit-btn");
    expect(submitBtn).toHaveTextContent("Add 2 Sources");

    // Opt in to appending modified syllabus copy
    const modCheckbox = within(modal).getByRole("checkbox");
    await user.click(modCheckbox);
    expect(submitBtn).toHaveTextContent("Add 3 Sources");

    await user.click(submitBtn);
    await waitFor(() => {
      expect(appendSpy).toHaveBeenCalledWith({
        notebookRecordId: nbId,
        includeModifiedItemKeys: ["syllabus:101"],
      });
    });
  });

  it("supports Add sources scope expansion on a synced notebook (pendingNewCount === 0) and sends scopeOverride & recipeOverride", async () => {
    const user = userEvent.setup();

    // Remove the pre-seeded notebook and create a synced Module-1-only notebook with pendingNewCount === 0
    demoProvider.notebookRemoveCourseNotebook("demo-nb-cs101");
    const created = demoProvider.notebookStartExport({
      courseId: 101,
      title: "CS 101 · Module 1 Only",
      deliveryMode: "gemini_api",
      scope: { kind: "modules", moduleIds: [301] },
      recipe: {
        includeCourseMaterials: true,
        includeAssignments: true,
        classQaMode: "high_signal",
        includeMyWork: false,
        includeCode: false,
      },
      planTier: "free",
    });
    const nbId = created.notebookRecordIds[0];

    const planAppendSpy = vi.spyOn(ipc, "notebookPlanAppend");
    const startAppendSpy = vi.spyOn(ipc, "notebookStartAppend");

    renderWithQueryClient(
      <>
        <CourseHub courseId={101} />
        <GeminiNotebookModal />
      </>,
    );

    // Overview strip shows Add sources even though pendingNewCount === 0 (no Sync +N new)
    const strip = await screen.findByTestId("overview-study-notebooks-strip");
    expect(
      within(strip).getByText("CS 101 · Module 1 Only"),
    ).toBeInTheDocument();
    expect(
      within(strip).queryByRole("button", { name: /Sync \+/i }),
    ).not.toBeInTheDocument();
    expect(
      within(strip).getByTestId(`overview-notebook-add-sources-btn-${nbId}`),
    ).toBeInTheDocument();

    // Open popover -> Add sources is visible on synced notebook without Sync +N new
    await user.click(await screen.findByTestId("course-hub-notebook-btn"));
    const menu = await screen.findByTestId("course-notebooks-menu");
    expect(
      within(menu).queryByTestId(`notebook-sync-delta-btn-${nbId}`),
    ).not.toBeInTheDocument();
    await user.click(
      within(menu).getByTestId(`notebook-add-sources-btn-${nbId}`),
    );

    // Append modal opens with scope expansion auto-expanded and pre-populated with Module 1
    const modal = await screen.findByTestId("gemini-notebook-modal");
    expect(
      within(modal).getByText("Add Sources to Notebook"),
    ).toBeInTheDocument();
    const modPicker = await within(modal).findByTestId(
      "notebook-append-module-picker",
    );
    expect(within(modPicker).getByText("In notebook")).toBeInTheDocument();
    expect(
      within(modal).getByText(
        /Append-only: adding modules or content appends new sources without duplicating existing ones\./i,
      ),
    ).toBeInTheDocument();

    // Initially 0 new sources -> submit button disabled
    const submitBtn = within(modal).getByTestId("notebook-append-submit-btn");
    expect(submitBtn).toBeDisabled();
    expect(submitBtn).toHaveTextContent("Add 0 Sources");

    // Expand scope to Module 2 AND enable "My work & graded feedback"
    const modCheckboxes = within(modPicker).getAllByRole("checkbox");
    expect(modCheckboxes[0]).toBeDisabled();
    expect(modCheckboxes[1]).not.toBeDisabled();
    await user.click(modCheckboxes[1]);

    const myWorkSwitch = within(modal).getByRole("switch", {
      name: /My work & graded feedback/i,
    });
    await user.click(myWorkSwitch);

    // Debounced planAppend returns new sources and updates status bar + submit CTA
    await waitFor(() => {
      expect(planAppendSpy).toHaveBeenLastCalledWith(
        nbId,
        { kind: "modules", moduleIds: [301, 302] },
        expect.objectContaining({ includeMyWork: true }),
      );
      expect(submitBtn).toBeEnabled();
      expect(submitBtn.textContent).toMatch(/Add [1-9]\d* Source/);
    });

    // Open Inspect (+N) drawer to verify new sources are listed
    await user.click(
      within(modal).getByTestId("notebook-append-inspect-toggle"),
    );
    expect(
      await within(modal).findByText("My Work & Graded Feedback.md"),
    ).toBeInTheDocument();

    // Submit -> sends effective scopeOverride & recipeOverride
    await user.click(submitBtn);
    await waitFor(() => {
      expect(startAppendSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          notebookRecordId: nbId,
          includeModifiedItemKeys: [],
          scopeOverride: expect.objectContaining({
            kind: "modules",
            moduleIds: [301, 302],
          }),
          recipeOverride: expect.objectContaining({
            includeMyWork: true,
          }),
        }),
      );
    });
  });

  it("shows local pack rename toast and handles append planning error Retry cleanly", async () => {
    const user = userEvent.setup();

    // Create a local_pack notebook on course 204
    const created = demoProvider.notebookStartExport({
      courseId: 204,
      title: "PHIL 204 · Local Pack",
      deliveryMode: "local_pack",
      scope: { kind: "full_course" },
      recipe: {
        includeCourseMaterials: true,
        includeAssignments: true,
        classQaMode: "high_signal",
        includeMyWork: false,
        includeCode: false,
      },
      planTier: "free",
    });
    const packId = created.notebookRecordIds[0];

    renderWithQueryClient(
      <>
        <CourseHub courseId={204} />
        <GeminiNotebookModal />
        <Toaster />
      </>,
    );

    await user.click(await screen.findByTestId("course-hub-notebook-btn"));
    const menu = await screen.findByTestId("course-notebooks-menu");
    await user.click(
      within(menu).getByRole("button", { name: /Rename PHIL 204/i }),
    );
    const input = within(menu).getByLabelText("Rename notebook");
    await user.clear(input);
    await user.type(input, "PHIL 204 Seminar Pack");
    await user.click(
      within(menu).getByRole("button", { name: "Save notebook name" }),
    );
    expect(
      await screen.findByText("Renamed notebook label"),
    ).toBeInTheDocument();

    // Fail once on notebookPlanAppend, verify Retry recovers cleanly
    const realPlanAppend = ipc.notebookPlanAppend.bind(ipc);
    let failOnce = true;
    vi.spyOn(ipc, "notebookPlanAppend").mockImplementation(
      async (id, scopeOv, recipeOv) => {
        if (failOnce) {
          failOnce = false;
          throw { code: "DB", message: "Append planner temporarily busy" };
        }
        return realPlanAppend(id, scopeOv, recipeOv);
      },
    );

    await user.click(
      within(menu).getByTestId(`notebook-add-sources-btn-${packId}`),
    );
    const modal = await screen.findByTestId("gemini-notebook-modal");
    expect(
      await within(modal).findByText("Append planner temporarily busy"),
    ).toBeInTheDocument();
    await user.click(within(modal).getByTestId("notebook-append-retry-btn"));
    expect(
      await within(modal).findByTestId("notebook-append-status-bar"),
    ).toBeInTheDocument();
  });

  it("renders floating NotebookExportProgressBar for uploading & rate_limited states and triggers completion toast in AppShell", async () => {
    const user = userEvent.setup();
    const cancelSpy = vi.spyOn(ipc, "notebookCancelExport");
    renderWithQueryClient(
      <>
        <AppShell />
        <Toaster />
      </>,
    );

    // Wait for AppShell to subscribe to Tauri/local notebook events
    await waitFor(() => {
      expect(screen.getByRole("main")).toBeInTheDocument();
    });

    // 1. Emit active uploading snapshot
    act(() => {
      emitLocalTauriEvent(TAURI_EVENTS.NOTEBOOK_EXPORT_PROGRESS, {
        runId: "run-ui-1",
        courseId: 101,
        deliveryMode: "gemini_api",
        notebookTitle: "CS 101 · Intro to Systems",
        status: "uploading",
        sourcesDone: 4,
        sourcesTotal: 10,
        activeSourceLabel: "Lecture 05 - Virtual Memory.pdf",
        retryWaitSeconds: null,
        webUrls: [],
        localPackPaths: [],
        failedSources: [],
        errorCode: null,
        errorMessage: null,
        startedAt: new Date().toISOString(),
        finishedAt: null,
      });
    });

    const bar = await screen.findByTestId("notebook-export-progress-bar");
    expect(bar).toHaveTextContent("CS 101 · Intro to Systems");
    expect(bar).toHaveTextContent("Lecture 05 - Virtual Memory.pdf");
    expect(bar).toHaveTextContent("4 of 10");

    // Cancel button triggers IPC cancel
    await user.click(within(bar).getByTestId("notebook-export-cancel-btn"));
    expect(cancelSpy).toHaveBeenCalledTimes(1);

    // 2. Emit rate_limited snapshot -> shows calm countdown + "Save Pack Locally Instead"
    act(() => {
      emitLocalTauriEvent(TAURI_EVENTS.NOTEBOOK_EXPORT_PROGRESS, {
        runId: "run-ui-1",
        courseId: 101,
        deliveryMode: "gemini_api",
        notebookTitle: "CS 101 · Intro to Systems",
        status: "rate_limited",
        sourcesDone: 4,
        sourcesTotal: 10,
        activeSourceLabel: "Lecture 05 - Virtual Memory.pdf",
        retryWaitSeconds: 22,
        webUrls: [],
        localPackPaths: [],
        failedSources: [],
        errorCode: "RATE_LIMITED",
        errorMessage: null,
        startedAt: new Date().toISOString(),
        finishedAt: null,
      });
    });

    expect(
      await within(bar).findByText(
        /Google's preview API is busy\. Retrying automatically in 22s/i,
      ),
    ).toBeInTheDocument();
    expect(
      within(bar).getByTestId("notebook-rate-limit-local-fallback-btn"),
    ).toHaveTextContent("Save Pack Locally Instead");

    // 3. Emit completed finished event -> hides progress bar and fires Sonner completion toast
    act(() => {
      emitLocalTauriEvent(TAURI_EVENTS.NOTEBOOK_EXPORT_FINISHED, {
        runId: "run-ui-1",
        courseId: 101,
        deliveryMode: "gemini_api",
        status: "completed",
        notebookRecordIds: ["nb-ui-1"],
        webUrls: ["https://notebook.google.com/notebook/nb-ui-1"],
        localPackPaths: [],
        sourcesUploaded: 10,
        sourcesFailed: 0,
        failedSources: [],
        errorCode: null,
        errorMessage: null,
      });
    });

    await waitFor(() => {
      expect(
        screen.queryByTestId("notebook-export-progress-bar"),
      ).not.toBeInTheDocument();
    });
    expect(
      await screen.findByText("Notebook ready in Gemini Notebook"),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Open in Gemini Notebook" }),
    ).toBeInTheDocument();
  });

  it("renders Settings GeminiNotebookSection connect/disconnect, plan tier selector, and collapsed BYO OAuth form without leaking client secret", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<SettingsView />);

    await user.click(await screen.findByRole("tab", { name: "Integrations" }));
    const section = await screen.findByTestId(
      "gemini-notebook-settings-section",
    );
    expect(
      within(section).getByText("student.demo@gmail.com"),
    ).toBeInTheDocument();
    expect(
      within(section).getByTestId("gemini-account-status"),
    ).toHaveTextContent("Connected");

    // Disconnect -> Not connected -> Sign in with Google
    await user.click(
      within(section).getByRole("button", { name: "Disconnect" }),
    );
    await waitFor(() => {
      expect(
        within(section).getByTestId("gemini-account-status"),
      ).toHaveTextContent("Not connected");
    });
    await user.click(
      within(section).getByTestId("gemini-notebook-connect-btn"),
    );
    await waitFor(() => {
      expect(
        within(section).getByTestId("gemini-account-status"),
      ).toHaveTextContent("Connected");
    });

    // Plan tier selector updates persisted plan tier
    await user.click(
      within(section).getByRole("button", { name: "AI Ultra (500)" }),
    );
    await waitFor(() => {
      expect(demoProvider.notebookGetAuthStatus().planTier).toBe("ultra");
      expect(demoProvider.notebookGetAuthStatus().sourceCap).toBe(500);
    });

    // Collapsed Advanced BYO OAuth form
    expect(
      within(section).queryByLabelText("Desktop OAuth Client ID"),
    ).not.toBeInTheDocument();

    await user.click(
      within(section).getByTestId("gemini-advanced-oauth-toggle"),
    );

    const clientIdInput = (await within(section).findByLabelText(
      "Desktop OAuth Client ID",
    )) as HTMLInputElement;
    const secretInput = within(section).getByLabelText(
      "Client Secret",
    ) as HTMLInputElement;
    const quotaInput = within(section).getByLabelText(
      "Quota Project ID (optional)",
    ) as HTMLInputElement;

    const fakeSecret = "super-sensitive-test-secret-xyz987";
    await user.type(
      clientIdInput,
      "99887766-customdesktop.apps.googleusercontent.com",
    );
    await user.type(secretInput, fakeSecret);
    await user.type(quotaInput, "my-custom-quota-123");

    await user.click(
      within(section).getByRole("button", { name: "Save Credentials" }),
    );

    await waitFor(() => {
      expect(within(section).getByText("Custom active")).toBeInTheDocument();
      expect(
        within(section).getByText(`Saved in ${credentialStoreName()}`),
      ).toBeInTheDocument();
      expect(
        within(section).getByText("my-custom-quota-123"),
      ).toBeInTheDocument();
    });

    // CRITICAL SECURITY ASSERTION: Client Secret must be cleared immediately and never rendered in DOM
    expect(secretInput.value).toBe("");
    expect(section.innerHTML).not.toContain(fakeSecret);

    // Reset to Default clears custom client badge
    await user.click(
      within(section).getByRole("button", { name: "Reset to Default" }),
    );
    await waitFor(() => {
      expect(
        within(section).queryByText("Custom active"),
      ).not.toBeInTheDocument();
    });
  });
});
