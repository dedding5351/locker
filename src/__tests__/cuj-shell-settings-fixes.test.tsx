import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Toaster } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { CanvasAccountAuthForm } from "../components/accounts/CanvasAccountAuthForm";
import { CanvasAccountsSection } from "../components/accounts/CanvasAccountsSection";
import { HomeDashboard } from "../components/dashboard/HomeDashboard";
import { AppShell } from "../components/layout/AppShell";
import { CourseNotebooksMenu } from "../components/notebook/CourseNotebooksMenu";
import { NotebookExportProgressBar } from "../components/notebook/NotebookExportProgressBar";
import { OnboardingWizard } from "../components/onboarding/OnboardingWizard";
import { SettingsView } from "../components/settings/SettingsView";
import { DiscoveredCoursesStrip } from "../components/sync/DiscoveredCoursesStrip";
import { demoProvider } from "../lib/demo-provider";
import { emitLocalTauriEvent, ipc } from "../lib/ipc";
import {
  TAURI_EVENTS,
  type CourseNotebookSummary,
  type DiscoveredCourse,
} from "../lib/types";
import {
  ALLOWED_VAULT_TEMPLATE_TOKENS,
  validateCanvasHostInput,
  validateCustomVaultTemplate,
  validateGoogleOAuthCredentials,
  validateVaultRoot,
} from "../lib/validation";
import { useNotebookStore } from "../stores/notebook-store";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

describe("CUJ Shell, Onboarding, Dashboard, Accounts, Sync Strip, Notebooks & Settings fixes", () => {
  beforeEach(() => {
    window.localStorage.clear();
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
    useNotebookStore.getState().reset();
    document.documentElement.classList.remove("dark");
    delete document.documentElement.dataset.theme;
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  // ==========================================================================
  // Shared Validation Helpers (BUG-5, BUG-6, BUG-S3, BUG-S6, BUG-S9)
  // ==========================================================================
  describe("validation helpers (src/lib/validation.ts)", () => {
    it("validates custom vault templates against empty, traversal, root prefixes, bad braces/tokens, and illegal chars", () => {
      // Valid templates
      expect(
        validateCustomVaultTemplate(
          "{term}/{course_code} - {course_name}/{category}",
        ),
      ).toBeNull();
      expect(
        validateCustomVaultTemplate(
          "{institution}/{term_year}/{course_code}/{module}",
        ),
      ).toBeNull();
      expect(validateCustomVaultTemplate("{term}//{course_code}/")).toBeNull();

      // Empty / whitespace / slash-only
      expect(validateCustomVaultTemplate("")).toMatch(/cannot be empty/i);
      expect(validateCustomVaultTemplate("   ")).toMatch(/cannot be empty/i);
      expect(validateCustomVaultTemplate("///")).toMatch(/relative path/i);

      // Path traversal
      expect(validateCustomVaultTemplate("../../etc/{course_code}")).toMatch(
        /\.\./,
      );
      expect(validateCustomVaultTemplate("{term}/../secret")).toMatch(/\.\./);
      expect(validateCustomVaultTemplate("..\\{course_code}")).toMatch(/\.\./);

      // Absolute paths & Windows drive roots
      expect(validateCustomVaultTemplate("/etc/{course_code}")).toMatch(
        /relative path/i,
      );
      expect(
        validateCustomVaultTemplate("C:\\Users\\Locker\\{course_code}"),
      ).toMatch(/relative path/i);
      expect(validateCustomVaultTemplate("D:/vault/{course_code}")).toMatch(
        /relative path/i,
      );

      // Unclosed / stray / empty / unknown tokens
      expect(validateCustomVaultTemplate("{course_code")).toMatch(
        /unclosed '\{'/i,
      );
      expect(validateCustomVaultTemplate("course_code}")).toMatch(
        /stray '\}'/i,
      );
      expect(validateCustomVaultTemplate("{course_code}}")).toMatch(
        /stray '\}'/i,
      );
      expect(validateCustomVaultTemplate("{}/{course_code}")).toMatch(
        /empty '\{\}'/i,
      );
      const unknownErr = validateCustomVaultTemplate(
        "{unknown_token}/{course_code}",
      );
      expect(unknownErr).toMatch(/\{unknown_token\}/);
      for (const tok of ALLOWED_VAULT_TEMPLATE_TOKENS) {
        expect(unknownErr).toContain(tok);
      }

      // Illegal filesystem chars
      expect(validateCustomVaultTemplate("bad:<>|?*/{course_code}")).toMatch(
        /illegal filesystem characters/i,
      );
      expect(validateCustomVaultTemplate("folder\\{course_code}")).toMatch(
        /illegal filesystem characters/i,
      );
    });

    it("validates vaultRoot non-empty paths", () => {
      expect(validateVaultRoot("~/Documents/Locker")).toBeNull();
      expect(validateVaultRoot("/Users/alex/Locker")).toBeNull();
      expect(validateVaultRoot("")).toMatch(/folder path/i);
      expect(validateVaultRoot("   \t  ")).toMatch(/folder path/i);
    });

    it("validates Canvas institution URLs in parity with Rust normalize_institution_url", () => {
      // Valid HTTPS hosts & paths
      expect(validateCanvasHostInput("canvas.university.edu")).toBeNull();
      expect(
        validateCanvasHostInput("https://school.instructure.com/"),
      ).toBeNull();
      expect(
        validateCanvasHostInput("school.instructure.com/courses/123"),
      ).toBeNull();
      expect(
        validateCanvasHostInput("https://canvas.northstate.edu:8443"),
      ).toBeNull();

      // Localhost HTTP allowed only when explicitly enabled (dev)
      expect(
        validateCanvasHostInput("http://localhost:8080", {
          allowLocalhostHttp: true,
        }),
      ).toBeNull();
      expect(
        validateCanvasHostInput("http://127.0.0.1:45678", {
          allowLocalhostHttp: true,
        }),
      ).toBeNull();
      expect(
        validateCanvasHostInput("http://localhost:8080", {
          allowLocalhostHttp: false,
        }),
      ).toMatch(/HTTPS/i);

      // Malformed, dotless, and unsafe schemes always rejected
      expect(validateCanvasHostInput("")).not.toBeNull();
      expect(validateCanvasHostInput("   ")).not.toBeNull();
      expect(validateCanvasHostInput("not a valid url")).toMatch(/whitespace/i);
      expect(validateCanvasHostInput("https://")).not.toBeNull();
      expect(validateCanvasHostInput("javascript:alert(1)")).toMatch(/https/i);
      expect(
        validateCanvasHostInput("data:text/html,<script>alert(1)</script>"),
      ).toMatch(/https/i);
      expect(
        validateCanvasHostInput("http://canvas.insecure.edu", {
          allowLocalhostHttp: true,
        }),
      ).toMatch(/HTTPS/i);
      expect(
        validateCanvasHostInput("https://user:pass@canvas.school.edu"),
      ).toMatch(/credentials/i);
      expect(
        validateCanvasHostInput("user:pass@canvas.school.edu"),
      ).not.toBeNull();
      expect(validateCanvasHostInput("foobar")).toMatch(/hostname/i);
      expect(validateCanvasHostInput("notadomain")).toMatch(/hostname/i);
      expect(validateCanvasHostInput("canvas..edu")).toMatch(/hostname/i);
      expect(validateCanvasHostInput(".canvas.edu")).toMatch(/hostname/i);
      expect(validateCanvasHostInput("canvas.edu.")).toMatch(/hostname/i);
      expect(validateCanvasHostInput("12345")).toMatch(/hostname/i);
      expect(validateCanvasHostInput("-bad.edu")).toMatch(/hostname/i);
    });

    it("validates Google Desktop OAuth BYO credentials", () => {
      expect(
        validateGoogleOAuthCredentials(
          "1234567890-abcdef123456.apps.googleusercontent.com",
          "GOCSPX-validSecretValue99",
        ),
      ).toBeNull();

      expect(validateGoogleOAuthCredentials("", "GOCSPX-validSecret")).toMatch(
        /Enter both/i,
      );
      expect(
        validateGoogleOAuthCredentials(
          "1234-abc.apps.googleusercontent.com",
          "",
        ),
      ).toMatch(/Enter both/i);
      expect(
        validateGoogleOAuthCredentials(
          "not-a-google-client-id",
          "GOCSPX-validSecret",
        ),
      ).toMatch(/\.apps\.googleusercontent\.com/i);
      expect(
        validateGoogleOAuthCredentials(
          ".apps.googleusercontent.com",
          "GOCSPX-validSecret",
        ),
      ).toMatch(/\.apps\.googleusercontent\.com/i);
      expect(
        validateGoogleOAuthCredentials(
          "1234 abc.apps.googleusercontent.com",
          "GOCSPX-validSecret",
        ),
      ).toMatch(/whitespace/i);
      expect(
        validateGoogleOAuthCredentials(
          "1234-abc.apps.googleusercontent.com",
          "123",
        ),
      ).toMatch(/at least 8 characters/i);
      expect(
        validateGoogleOAuthCredentials(
          "1234-abc.apps.googleusercontent.com",
          "secret with spaces",
        ),
      ).toMatch(/whitespace/i);
    });
  });

  // ==========================================================================
  // BUG-S1: Local Notebook Pack Completion Toast (compact stacked layout)
  // ==========================================================================
  it("BUG-S1: renders compact stacked Local Pack completion toast with working Open & Reveal Folder actions and error handling", async () => {
    const user = userEvent.setup();
    const revealSpy = vi
      .spyOn(ipc, "notebookRevealPackDir")
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce({
        code: "NOT_FOUND",
        message: "Export folder was moved or deleted.",
      });
    const windowOpenSpy = vi
      .spyOn(window, "open")
      .mockImplementation(() => null);

    renderWithQueryClient(
      <>
        <AppShell />
        <Toaster />
      </>,
    );

    await waitFor(() => {
      expect(screen.getByRole("main")).toBeInTheDocument();
    });

    act(() => {
      emitLocalTauriEvent(TAURI_EVENTS.NOTEBOOK_EXPORT_FINISHED, {
        runId: "local-pack-run-1",
        courseId: 101,
        deliveryMode: "local_pack",
        status: "completed",
        notebookRecordIds: ["local-nb-1"],
        webUrls: [],
        localPackPaths: ["/Users/student/Locker/CS 101 Notebook Pack"],
        sourcesUploaded: 9,
        sourcesFailed: 0,
        failedSources: [],
        errorCode: null,
        errorMessage: null,
      });
    });

    const customToast = await screen.findByTestId(
      "local-pack-completion-toast",
    );
    expect(customToast).toHaveTextContent(
      "Saved 9 study files to CS 101 Notebook Pack",
    );
    expect(customToast).toHaveTextContent(
      "Select all and drag them into Gemini Notebook to import.",
    );

    // Open notebook.google.com button works
    await user.click(
      within(customToast).getByRole("button", {
        name: /Open notebook\.google\.com/i,
      }),
    );
    expect(windowOpenSpy).toHaveBeenCalledWith(
      "https://notebook.google.com",
      "_blank",
      "noopener,noreferrer",
    );

    // Reveal Folder button invokes IPC with primaryPackPath
    const revealBtn = within(customToast).getByRole("button", {
      name: /Reveal Folder/i,
    });
    await user.click(revealBtn);
    expect(revealSpy).toHaveBeenCalledWith(
      "/Users/student/Locker/CS 101 Notebook Pack",
    );

    // Clicking Reveal Folder again when IPC fails surfaces an error toast cleanly
    await user.click(revealBtn);
    expect(
      await screen.findByText("Export folder was moved or deleted."),
    ).toBeInTheDocument();

    // Explicit close button dismisses cleanly
    await user.click(
      within(customToast).getByRole("button", { name: "Close notification" }),
    );
    await waitFor(() => {
      expect(
        screen.queryByTestId("local-pack-completion-toast"),
      ).not.toBeInTheDocument();
    });
  });

  // ==========================================================================
  // BUG-1: HomeDashboard readingsCount reconciles across All Accounts & filters
  // ==========================================================================
  it("BUG-1: reconciles HomeDashboard readingsCount across All Accounts and single-institution filters without jumping", async () => {
    const user = userEvent.setup();
    // Connect a 2nd account with 0 courses so multi-account filter pills render
    demoProvider.authStartSsoLogin("canvas.second.edu");

    renderWithQueryClient(<HomeDashboard />);

    const summary = await screen.findByLabelText("Archive summary");
    // 7 (CS 101) + 3 (PHIL 204) + 2 (MATH 240) = 12 readings
    expect(summary).toHaveTextContent(/12 readings/i);
    expect(screen.getByTestId("home-search-trigger")).toHaveTextContent(
      /Search across 12 readings/i,
    );

    // Filter to Pacific Tech (Demo) (3) -> must STAY 12 readings, never jump from 10 -> 12
    await user.click(
      screen.getByRole("button", { name: /Pacific Tech \(Demo\) \(3\)/i }),
    );
    expect(screen.getByLabelText("Archive summary")).toHaveTextContent(
      /12 readings/i,
    );
    expect(screen.getByTestId("home-search-trigger")).toHaveTextContent(
      /Search across 12 readings/i,
    );
  });

  // ==========================================================================
  // BUG-S2 & BUG-S10.2: DiscoveredCoursesStrip multi-account Add & Sync + term format
  // ==========================================================================
  it("BUG-S2 & BUG-S10.2: adds discovered courses across ALL accounts, pluralizes accurately, and formats terms via termDisplayStyle", async () => {
    const user = userEvent.setup();
    const discovered: DiscoveredCourse[] = [
      {
        accountId: "acct-pacific",
        institutionName: "Pacific Tech (Demo)",
        canvasCourseId: 220,
        courseCode: "CS 220",
        name: "Distributed Systems",
        termName: "2026 Fall",
        instructorNames: [],
        activityReason: "Active term",
        discoveredAt: "2026-09-05T12:00:00Z",
      },
      {
        accountId: "acct-extension",
        institutionName: "canvas.extension.edu",
        canvasCourseId: 101,
        courseCode: "DATA 301",
        name: "Applied Data Visualization",
        termName: "2026 Fall",
        instructorNames: [],
        activityReason: "Active term",
        discoveredAt: "2026-09-05T12:00:00Z",
      },
    ];

    const addSpy = vi
      .spyOn(ipc, "syncAddCourses")
      .mockResolvedValue({ runId: "run-multi" });
    vi.spyOn(ipc, "syncGetStatus").mockResolvedValue(
      demoProvider.syncGetStatus(),
    );
    vi.spyOn(ipc, "syncGetAutoStatus").mockResolvedValue(
      demoProvider.syncGetAutoStatus(),
    );

    useUiStore.getState().setTermDisplayStyle("season_year");
    renderWithQueryClient(
      <DiscoveredCoursesStrip discoveredCourses={discovered} />,
    );

    // BUG-S10.2: raw "2026 Fall" formatted via termDisplayStyle ("Fall 2026")
    const strip = screen.getByTestId("discovered-courses-strip");
    expect(within(strip).getAllByText(/Fall 2026/).length).toBe(2);
    expect(within(strip).queryByText(/2026 Fall/)).not.toBeInTheDocument();

    // Switching termDisplayStyle to short_code updates strip dynamically
    act(() => {
      useUiStore.getState().setTermDisplayStyle("short_code");
    });
    expect(within(strip).getAllByText(/FA26/).length).toBe(2);

    // BUG-S2: clicking Add & Sync invokes syncAddCourses for BOTH accounts
    await user.click(
      within(strip).getByRole("button", { name: /Add & Sync/i }),
    );
    await waitFor(() => {
      expect(addSpy).toHaveBeenCalledTimes(2);
    });
    expect(addSpy).toHaveBeenNthCalledWith(1, "acct-pacific", [220]);
    expect(addSpy).toHaveBeenNthCalledWith(2, "acct-extension", [101]);
    expect(useUiStore.getState().toast?.text).toBe(
      "Added 2 new courses and started syncing.",
    );

    // Partial failure across 2 accounts uses grammatically singular "1 new course"
    addSpy.mockReset();
    addSpy.mockResolvedValueOnce({ runId: "run-first" }).mockRejectedValueOnce({
      code: "SYNC_BUSY",
      message: "Sync already running",
    });

    await user.click(
      within(strip).getByRole("button", { name: /Add & Sync/i }),
    );
    await waitFor(() => {
      expect(useUiStore.getState().toast?.text).toMatch(/Added 1 new course,/);
    });
    expect(useUiStore.getState().toast?.text).not.toMatch(/1 new courses/);
    expect(useUiStore.getState().toast?.tone).toBe("warning");
  });

  // ==========================================================================
  // BUG-S3 & BUG-5: Custom Template & Vault Root inline validation
  // ==========================================================================
  it("BUG-S3: validates Custom Path Template inline in SettingsView and disables Preview Reorganization when invalid", async () => {
    const user = userEvent.setup();
    const planSpy = vi.spyOn(ipc, "vaultPlanReorganize");
    useUiStore.getState().openSettings("vault");
    renderWithQueryClient(<SettingsView />);

    await user.click(
      await screen.findByRole("button", { name: /Custom Template/i }),
    );
    const templateInput = screen.getByLabelText("Custom Path Template");
    const previewBtn = screen.getByRole("button", {
      name: /Preview Reorganization/i,
    });

    const invalidCases = [
      { value: "", pattern: /cannot be empty/i },
      { value: "../../etc/{course_code}", pattern: /\.\./ },
      { value: "{term}/{course_code", pattern: /unclosed '\{'/i },
      { value: "{unknown_token}/{course_code}", pattern: /\{unknown_token\}/ },
      { value: "bad:<>|?*/{course_code}", pattern: /illegal filesystem/i },
    ];

    for (const tc of invalidCases) {
      await user.clear(templateInput);
      if (tc.value) {
        // userEvent interprets `{` as special key unless doubled; paste via fireEvent-like clipboard or escape
        await user.click(templateInput);
        await user.paste(tc.value);
      }
      const errEl = await screen.findByTestId("settings-custom-template-error");
      expect(errEl).toHaveAttribute("role", "alert");
      expect(errEl).toHaveTextContent(tc.pattern);
      expect(previewBtn).toBeDisabled();
    }

    expect(planSpy).not.toHaveBeenCalled();

    // Entering a valid custom template clears error and re-enables Preview Reorganization
    await user.clear(templateInput);
    await user.click(templateInput);
    await user.paste("{institution}/{term}/{course_code}");
    await waitFor(() => {
      expect(
        screen.queryByTestId("settings-custom-template-error"),
      ).not.toBeInTheDocument();
      expect(previewBtn).toBeEnabled();
    });
  });

  it("BUG-5 & BUG-7: Onboarding Step 1 blocks empty vaultRoot and invalid custom template; Step 2 updates subtitle for PAT tab", async () => {
    const user = userEvent.setup();
    demoProvider.reset({ seeded: false });
    const updateSpy = vi.spyOn(ipc, "vaultUpdateSettings");

    renderWithQueryClient(<OnboardingWizard onComplete={vi.fn()} />);

    const vaultInput = await screen.findByLabelText("Vault folder path");
    const continueBtn = screen.getByRole("button", {
      name: /Continue to Canvas Login/i,
    });
    const demoBtn = screen.getByRole("button", { name: /Explore Demo Vault/i });

    // Empty vaultRoot blocks advancing and shows inline error
    await user.clear(vaultInput);
    expect(screen.getByTestId("onboarding-vault-root-error")).toHaveTextContent(
      /folder path/i,
    );
    expect(continueBtn).toBeDisabled();
    expect(demoBtn).toBeDisabled();

    // Restore valid vaultRoot
    await user.type(vaultInput, "~/Documents/MyLocker");
    expect(
      screen.queryByTestId("onboarding-vault-root-error"),
    ).not.toBeInTheDocument();
    expect(continueBtn).toBeEnabled();

    // Custom Template traversal blocks proceeding and never renders raw "../" in VaultLayoutTree
    await user.click(screen.getByRole("button", { name: /Custom Template/i }));
    const customInput = screen.getByLabelText("Custom Path Template");
    await user.clear(customInput);
    await user.click(customInput);
    await user.paste("../../etc/{course_code}");

    expect(
      screen.getByTestId("onboarding-custom-template-error"),
    ).toHaveTextContent(/\.\./);
    expect(continueBtn).toBeDisabled();
    expect(
      within(screen.getByTestId("vault-layout-tree")).queryByText("../"),
    ).not.toBeInTheDocument();

    // Fix custom template -> advance to Step 2
    await user.clear(customInput);
    await user.click(customInput);
    await user.paste("{term}/{course_code}");
    expect(continueBtn).toBeEnabled();
    await user.click(continueBtn);

    expect(updateSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        vaultRoot: "~/Documents/MyLocker",
        layoutPreset: "custom",
        layoutTemplate: "{term}/{course_code}",
      }),
    );

    // BUG-7: Step 2 subtitle updates when switching to Access Token (PAT) tab
    const subtitle = await screen.findByTestId("onboarding-step2-subtitle");
    expect(subtitle).toHaveTextContent(/No API token needed/i);

    await user.click(
      screen.getByRole("tab", { name: /Access Token \(PAT\)/i }),
    );
    expect(subtitle).not.toHaveTextContent(/No API token needed/i);
    expect(subtitle).toHaveTextContent(/Personal Access Token/i);

    await user.click(
      screen.getByRole("tab", { name: /Sign in with School \(SSO\)/i }),
    );
    expect(subtitle).toHaveTextContent(/No API token needed/i);
  });

  // ==========================================================================
  // BUG-6 & BUG-S9: CanvasAccountAuthForm rejects malformed & unsafe URLs
  // ==========================================================================
  it("BUG-6 & BUG-S9: CanvasAccountAuthForm blocks unsafe schemes, insecure http, and dotless/malformed hostnames inline", async () => {
    const user = userEvent.setup();
    const onConnected = vi.fn();
    const ssoSpy = vi.spyOn(ipc, "authStartSsoLogin");
    const patSpy = vi.spyOn(ipc, "authConnectPat");

    renderWithQueryClient(<CanvasAccountAuthForm onConnected={onConnected} />);

    const urlInput = screen.getByLabelText("School Canvas URL");
    const ssoBtn = screen.getByRole("button", { name: /Open School Login/i });

    for (const badHost of [
      "javascript:alert(1)",
      "notadomain",
      "foobar",
      "http://canvas.insecure.edu",
      "canvas..edu",
    ]) {
      await user.clear(urlInput);
      await user.type(urlInput, badHost);
      await user.click(ssoBtn);
      expect(await screen.findByRole("alert")).toBeInTheDocument();
    }

    expect(ssoSpy).not.toHaveBeenCalled();
    expect(onConnected).not.toHaveBeenCalled();

    // PAT tab enforces the exact same client-side host validation
    await user.click(
      screen.getByRole("tab", { name: /Access Token \(PAT\)/i }),
    );
    await user.clear(urlInput);
    await user.type(urlInput, "foobar");
    await user.type(
      screen.getByLabelText("Personal Access Token"),
      "pat_secret_token_999",
    );
    await user.click(
      screen.getByRole("button", { name: /Connect with Access Token/i }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(/hostname/i);
    expect(patSpy).not.toHaveBeenCalled();

    // Valid URL succeeds cleanly
    await user.clear(urlInput);
    await user.type(urlInput, "canvas.northstate.edu");
    await user.click(
      screen.getByRole("button", { name: /Connect with Access Token/i }),
    );
    await waitFor(() => {
      expect(patSpy).toHaveBeenCalledWith(
        "canvas.northstate.edu",
        "pat_secret_token_999",
        undefined,
      );
      expect(onConnected).toHaveBeenCalledTimes(1);
    });
  });

  // ==========================================================================
  // BUG-S6: GeminiNotebookSection BYO OAuth validation
  // ==========================================================================
  it("BUG-S6: GeminiNotebookSection blocks malformed BYO Google OAuth credentials inline before calling IPC", async () => {
    const user = userEvent.setup();
    const saveSpy = vi.spyOn(ipc, "notebookSaveCustomOAuthConfig");
    useUiStore.getState().openSettings("integrations");
    renderWithQueryClient(<SettingsView />);

    await user.click(await screen.findByTestId("gemini-advanced-oauth-toggle"));

    const clientIdInput = screen.getByLabelText("Desktop OAuth Client ID");
    const secretInput = screen.getByLabelText("Client Secret");
    const saveBtn = screen.getByRole("button", { name: "Save Credentials" });

    // Malformed Client ID + short secret
    await user.type(clientIdInput, "not-a-google-client-id");
    await user.type(secretInput, "123");
    await user.click(saveBtn);

    expect(
      await screen.findByTestId("gemini-oauth-validation-error"),
    ).toHaveTextContent(/\.apps\.googleusercontent\.com/i);
    expect(saveSpy).not.toHaveBeenCalled();

    // Valid Client ID + too-short secret
    await user.clear(clientIdInput);
    await user.type(
      clientIdInput,
      "1234567890-validclient.apps.googleusercontent.com",
    );
    await user.click(saveBtn);
    expect(
      screen.getByTestId("gemini-oauth-validation-error"),
    ).toHaveTextContent(/at least 8 characters/i);
    expect(saveSpy).not.toHaveBeenCalled();

    // Valid Client ID + valid secret persists cleanly and clears error
    await user.clear(secretInput);
    await user.type(secretInput, "GOCSPX-valid-secret-9988");
    await user.click(saveBtn);

    await waitFor(() => {
      expect(saveSpy).toHaveBeenCalledWith({
        clientId: "1234567890-validclient.apps.googleusercontent.com",
        clientSecret: "GOCSPX-valid-secret-9988",
        quotaProjectId: null,
      });
    });
    expect(
      screen.queryByTestId("gemini-oauth-validation-error"),
    ).not.toBeInTheDocument();
  });

  // ==========================================================================
  // BUG-4: Theme reload persistence in browser mode & SettingsView invalidation/revert
  // ==========================================================================
  it("BUG-4: persists selected Dark theme across browser reload and reverts SettingsView theme on IPC failure", async () => {
    const user = userEvent.setup();
    useUiStore.getState().openSettings("appearance");
    const { queryClient, unmount } = renderWithQueryClient(<SettingsView />);

    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    await user.click(await screen.findByRole("button", { name: "Dark" }));

    await waitFor(() => {
      expect(window.localStorage.getItem("locker:theme")).toBe("dark");
      expect(invalidateSpy).toHaveBeenCalledWith({
        queryKey: ["vault-settings"],
      });
    });

    // Simulate failed theme update -> reverts UI theme & localStorage cleanly
    vi.spyOn(ipc, "vaultUpdateSettings").mockRejectedValueOnce({
      code: "DB_ERROR",
      message: "Failed to save theme preference",
    });
    await user.click(screen.getByRole("button", { name: "Light" }));
    await waitFor(() => {
      expect(useUiStore.getState().theme).toBe("dark");
      expect(window.localStorage.getItem("locker:theme")).toBe("dark");
    });
    unmount();

    // Simulate full browser page reload: demoProvider re-hydrates "dark" from
    // localStorage["locker:theme"], and App also preserves "dark" even if
    // vaultGetSettings returns a fresh default "system".
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    expect(demoProvider.vaultGetSettings().theme).toBe("dark");
    vi.spyOn(ipc, "vaultGetSettings").mockResolvedValue({
      ...demoProvider.vaultGetSettings(),
      theme: "system",
    });

    renderWithQueryClient(<App />);
    expect(await screen.findByText("Your Vault")).toBeInTheDocument();

    await waitFor(() => {
      expect(useUiStore.getState().theme).toBe("dark");
      expect(document.documentElement.dataset.theme).toBe("dark");
      expect(document.documentElement.classList.contains("dark")).toBe(true);
    });
  });

  // ==========================================================================
  // BUG-S5: NotebookExportProgressBar copy branches on deliveryMode
  // ==========================================================================
  it("BUG-S5: NotebookExportProgressBar displays 'Saving' for local_pack and 'Uploading' for gemini_api", () => {
    const baseSnapshot = {
      ...useNotebookStore.getState().exportSnapshot,
      runId: "run-copy-1",
      courseId: 101,
      notebookTitle: "CS 101 · Local Study Pack",
      status: "uploading" as const,
      sourcesDone: 3,
      sourcesTotal: 9,
      activeSourceLabel: "Course Overview & Syllabus.md",
      startedAt: new Date().toISOString(),
    };

    useNotebookStore.setState({
      exportSnapshot: { ...baseSnapshot, deliveryMode: "local_pack" },
    });

    const { rerender } = renderWithQueryClient(<NotebookExportProgressBar />);
    const bar = screen.getByTestId("notebook-export-progress-bar");
    expect(bar).toHaveTextContent(
      "Saving 3 of 9 · Course Overview & Syllabus.md",
    );
    expect(bar).not.toHaveTextContent(/Uploading/i);

    act(() => {
      useNotebookStore.setState({
        exportSnapshot: { ...baseSnapshot, deliveryMode: "gemini_api" },
      });
    });
    rerender(<NotebookExportProgressBar />);
    expect(bar).toHaveTextContent(
      "Uploading 3 of 9 · Course Overview & Syllabus.md",
    );
  });

  // ==========================================================================
  // BUG-S8: CourseNotebooksMenu Remove Link copy for local_pack vs gemini_api
  // ==========================================================================
  it("BUG-S8: CourseNotebooksMenu branches Remove Link confirmation copy on local_pack vs gemini_api", async () => {
    const user = userEvent.setup();
    const notebooks: CourseNotebookSummary[] = [
      {
        id: "nb-local",
        courseId: 101,
        title: "CS 101 Local Folder Pack",
        deliveryMode: "local_pack",
        webUrl: null,
        localPackPath: "/Users/student/Locker/CS 101 Pack",
        scopeKind: "full_course",
        scopeLabel: "Full course",
        planTier: "free",
        sourceCount: 9,
        sourceCap: 50,
        totalWordEstimate: 12000,
        status: "synced",
        lastExportedAt: "2026-10-01T12:00:00Z",
        createdAt: "2026-10-01T12:00:00Z",
        pendingNewCount: 0,
        pendingModifiedCount: 0,
      },
      {
        id: "nb-cloud",
        courseId: 101,
        title: "CS 101 Cloud Notebook",
        deliveryMode: "gemini_api",
        webUrl: "https://notebook.google.com/notebook/google-nb-1",
        localPackPath: null,
        scopeKind: "full_course",
        scopeLabel: "Full course",
        planTier: "free",
        sourceCount: 9,
        sourceCap: 50,
        totalWordEstimate: 12000,
        status: "synced",
        lastExportedAt: "2026-10-01T12:00:00Z",
        createdAt: "2026-10-01T12:00:00Z",
        pendingNewCount: 0,
        pendingModifiedCount: 0,
      },
    ];

    renderWithQueryClient(
      <CourseNotebooksMenu
        courseId={101}
        notebooks={notebooks}
        onClose={vi.fn()}
      />,
    );

    const menu = screen.getByTestId("course-notebooks-menu");
    await user.click(
      within(menu).getByRole("button", {
        name: /Remove link for CS 101 Local Folder Pack/i,
      }),
    );
    expect(
      within(menu).getByText(
        "Removes link from Locker; does not delete the exported folder on disk.",
      ),
    ).toBeInTheDocument();

    await user.click(
      within(menu).getByRole("button", {
        name: /Remove link for CS 101 Cloud Notebook/i,
      }),
    );
    expect(
      within(menu).getByText(
        "Removes link from Locker; does not delete the notebook in Google.",
      ),
    ).toBeInTheDocument();
  });

  // ==========================================================================
  // BUG-S10.1: Settings card header containers keep buttons right-aligned
  // ==========================================================================
  it("BUG-S10.1: adds flex-1 min-w-0 to CanvasAccountsSection and SettingsView Vault header containers", async () => {
    const { unmount } = renderWithQueryClient(<CanvasAccountsSection />);
    const accountsHeading = await screen.findByRole("heading", {
      name: "Canvas Accounts",
    });
    const accountsHeaderTextDiv = accountsHeading.parentElement?.parentElement;
    expect(accountsHeaderTextDiv).toHaveClass("flex-1", "min-w-0");
    unmount();

    useUiStore.getState().openSettings("vault");
    renderWithQueryClient(<SettingsView />);
    const vaultHeading = await screen.findByRole("heading", {
      name: /Vault Location & Folder Layout/i,
    });
    expect(vaultHeading.parentElement).toHaveClass("flex-1", "min-w-0");
  });
});
