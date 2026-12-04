import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { SettingsView } from "../components/settings/SettingsView";
import { demoProvider, getDemoTimeContext } from "../lib/demo-provider";
import { formatTermName } from "../lib/term";
import { useUiStore } from "../stores/ui-store";
import { useUpdateStore } from "../stores/update-store";
import { renderWithQueryClient } from "./test-utils";

describe("SettingsView categorized tabs & live Vault Reorganization dry-run modal", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    useUpdateStore.getState().reset();
  });

  it("organizes settings into 6 focused tabs so only the active category is rendered", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<SettingsView />);

    expect(
      await screen.findByText("Vault & Auth Settings"),
    ).toBeInTheDocument();

    // Default tab is Accounts (Canvas Accounts visible; other categories not rendered)
    expect(screen.getByRole("tab", { name: "Accounts" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(await screen.findByText("Canvas Accounts")).toBeInTheDocument();
    expect(
      screen.queryByTestId("external-platforms-section"),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByText("Vault Location & Folder Layout"),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId("settings-auto-sync-card"),
    ).not.toBeInTheDocument();
    expect(screen.queryByText("Term display style")).not.toBeInTheDocument();

    // Switch to Integrations
    await user.click(screen.getByRole("tab", { name: "Integrations" }));
    expect(
      await screen.findByTestId("external-platforms-section"),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId("gemini-notebook-settings-section"),
    ).toBeInTheDocument();
    expect(screen.queryByText("Canvas Accounts")).not.toBeInTheDocument();

    // Switch to Vault & Layout
    await user.click(screen.getByRole("tab", { name: /Vault & Layout/i }));
    expect(
      screen.getByText("Vault Location & Folder Layout"),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId("external-platforms-section"),
    ).not.toBeInTheDocument();

    // Switch to Sync & Readings
    await user.click(screen.getByRole("tab", { name: "Sync & Readings" }));
    expect(screen.getByTestId("settings-auto-sync-card")).toBeInTheDocument();
    expect(screen.getByText("Linked Readings")).toBeInTheDocument();

    // Switch to Appearance
    await user.click(screen.getByRole("tab", { name: "Appearance" }));
    expect(screen.getByText("Term display style")).toBeInTheDocument();
    expect(
      screen.queryByTestId("settings-auto-sync-card"),
    ).not.toBeInTheDocument();

    // Switch to About & Updates
    await user.click(screen.getByRole("tab", { name: /About & Updates/i }));
    expect(screen.getByTestId("settings-updates-card")).toBeInTheDocument();
    expect(screen.getByTestId("settings-about-card")).toBeInTheDocument();
    expect(screen.queryByText("Term display style")).not.toBeInTheDocument();
  });

  it("deep-links directly to a requested settings category via openSettings", async () => {
    useUiStore.getState().openSettings("sync");
    renderWithQueryClient(<SettingsView />);

    expect(
      await screen.findByTestId("settings-auto-sync-card"),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("tab", { name: "Sync & Readings" }),
    ).toHaveAttribute("aria-selected", "true");
    expect(useUiStore.getState().activeView).toBe("settings");
  });

  it("computes a dry-run reorganize plan and preserves unsaved layout changes across tab switches", async () => {
    const user = userEvent.setup();
    const { queryClient } = renderWithQueryClient(<SettingsView />);

    expect(
      await screen.findByText("Vault & Auth Settings"),
    ).toBeInTheDocument();

    // Navigate to Vault & Layout tab and switch preset from default to Course -> Module
    await user.click(screen.getByRole("tab", { name: /Vault & Layout/i }));
    await user.click(screen.getByRole("button", { name: /Course → Module/i }));
    expect(screen.getByText("Unsaved layout change")).toBeInTheDocument();

    // Tab label announces unsaved changes even after navigating to Appearance
    await user.click(screen.getByRole("tab", { name: "Appearance" }));
    expect(
      screen.getByRole("tab", { name: /Vault & Layout.*unsaved changes/i }),
    ).toBeInTheDocument();

    // Toggling Light/Dark theme + vault-settings refetch must NOT wipe unsaved layout preset changes
    await user.click(screen.getByRole("button", { name: "Dark" }));
    await queryClient.refetchQueries({ queryKey: ["vault-settings"] });

    // Return to Vault & Layout and confirm unsaved state survived
    await user.click(screen.getByRole("tab", { name: /Vault & Layout/i }));
    expect(screen.getByText("Unsaved layout change")).toBeInTheDocument();

    // Preview dry-run reorganization modal
    await user.click(
      screen.getByRole("button", { name: /Preview Reorganization/i }),
    );
    expect(
      await screen.findByText("Confirm Vault Reorganization"),
    ).toBeInTheDocument();

    // Confirm move
    await user.click(screen.getByRole("button", { name: /Confirm & Move/i }));

    expect(
      screen.queryByText("Confirm Vault Reorganization"),
    ).not.toBeInTheDocument();
    expect(demoProvider.vaultGetSettings().layoutPreset).toBe("course_module");
  });

  it("updates term display style preference and refreshes live preview", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<SettingsView />);

    await user.click(await screen.findByRole("tab", { name: "Appearance" }));
    expect(await screen.findByText("Term display style")).toBeInTheDocument();

    const { activeTermName, activeTermSeasonYear } = getDemoTimeContext();
    const activeTermShortCode = formatTermName(activeTermName, "short_code");

    // Default style formats demo active term (e.g. "2026 Fall" -> "Fall 2026")
    const preview = await screen.findByTestId("term-style-preview");
    expect(preview).toHaveTextContent(activeTermSeasonYear);

    // Switch to Short Code
    await user.click(screen.getByRole("button", { name: /Short Code/i }));
    expect(demoProvider.vaultGetSettings().termDisplayStyle).toBe("short_code");
    expect(useUiStore.getState().termDisplayStyle).toBe("short_code");
    expect(screen.getByTestId("term-style-preview")).toHaveTextContent(
      activeTermShortCode,
    );

    // Switch to Original (Canvas)
    await user.click(
      screen.getByRole("button", { name: /Original \(Canvas\)/i }),
    );
    expect(demoProvider.vaultGetSettings().termDisplayStyle).toBe("original");
    expect(screen.getByTestId("term-style-preview")).toHaveTextContent(
      activeTermName,
    );
  });
});
