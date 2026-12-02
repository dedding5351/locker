import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { HomeDashboard } from "../components/dashboard/HomeDashboard";
import { MarkdownLink, ReferencedReadingsTray } from "../components/readers";
import { getFileExtension } from "../lib/aurora";
import { demoProvider } from "../lib/demo-provider";
import { ipc, isSafeExternalUrl, openExternalUrl } from "../lib/ipc";
import {
  credentialStoreName,
  detectHostPlatform,
  fileManagerName,
  formatShortcut,
  isMacOs,
  modKeySymbol,
  revealInFileManagerLabel,
} from "../lib/platform";
import { IPC_COMMANDS, type LibraryItem } from "../lib/types";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

describe("OSS Security, Cross-Platform Helpers & Demo UX", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
  });

  afterEach(() => {
    vi.restoreAllMocks();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  it("enforces http(s) scheme validation in isSafeExternalUrl and openExternalUrl", async () => {
    expect(isSafeExternalUrl("https://notebook.google.com")).toBe(true);
    expect(isSafeExternalUrl("http://example.edu/paper.pdf")).toBe(true);
    expect(isSafeExternalUrl("javascript:alert(1)")).toBe(false);
    expect(isSafeExternalUrl("data:text/html,<script>alert(1)</script>")).toBe(
      false,
    );
    expect(isSafeExternalUrl("mailto:student@example.edu")).toBe(false);
    expect(isSafeExternalUrl("file:///etc/passwd")).toBe(false);
    expect(isSafeExternalUrl("locker-asset://localhost/file.pdf")).toBe(false);
    expect(isSafeExternalUrl("http://locker-asset.localhost/file.pdf")).toBe(
      false,
    );

    const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);
    await openExternalUrl("javascript:alert(1)");
    await openExternalUrl("mailto:test@example.edu");
    await openExternalUrl("file:///etc/passwd");
    expect(openSpy).not.toHaveBeenCalled();

    await openExternalUrl("https://example.edu/syllabus");
    expect(openSpy).toHaveBeenCalledWith(
      "https://example.edu/syllabus",
      "_blank",
      "noopener,noreferrer",
    );
  });

  it("renders MarkdownLink safely, routing https links through openExternalUrl and neutralizing unsafe schemes", async () => {
    const user = userEvent.setup();
    const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);

    renderWithQueryClient(
      <div>
        <MarkdownLink href="https://example.edu/reading">
          External Reading
        </MarkdownLink>
        <MarkdownLink href="javascript:alert(1)">Unsafe Link</MarkdownLink>
      </div>,
    );

    const extLink = screen.getByRole("link", { name: "External Reading" });
    expect(extLink).toHaveAttribute("rel", "noopener noreferrer");
    await user.click(extLink);
    expect(openSpy).toHaveBeenCalledWith(
      "https://example.edu/reading",
      "_blank",
      "noopener,noreferrer",
    );

    const unsafeEl = screen.getByText("Unsafe Link");
    expect(unsafeEl).not.toHaveAttribute("href");
    await user.click(unsafeEl);
    expect(openSpy).toHaveBeenCalledTimes(1);
  });

  it("provides OS-aware labels across macOS, Windows, and Linux and splits Windows backslashes", () => {
    expect(detectHostPlatform("MacIntel")).toBe("macos");
    expect(detectHostPlatform("Win32")).toBe("windows");
    expect(detectHostPlatform("Linux x86_64")).toBe("linux");

    const platformSpy = vi.spyOn(window.navigator, "platform", "get");

    platformSpy.mockReturnValue("MacIntel");
    expect(isMacOs()).toBe(true);
    expect(fileManagerName()).toBe("Finder");
    expect(revealInFileManagerLabel()).toBe("Reveal in Finder");
    expect(modKeySymbol()).toBe("⌘");
    expect(formatShortcut("K")).toBe("⌘K");
    expect(credentialStoreName()).toBe("macOS Keychain");

    platformSpy.mockReturnValue("Win32");
    expect(isMacOs()).toBe(false);
    expect(fileManagerName()).toBe("File Explorer");
    expect(revealInFileManagerLabel()).toBe("Reveal in File Explorer");
    expect(modKeySymbol()).toBe("Ctrl+");
    expect(formatShortcut("K")).toBe("Ctrl+K");
    expect(credentialStoreName()).toBe("Windows Credential Manager");

    platformSpy.mockReturnValue("Linux x86_64");
    expect(isMacOs()).toBe(false);
    expect(fileManagerName()).toBe("File Manager");
    expect(revealInFileManagerLabel()).toBe("Reveal in File Manager");
    expect(modKeySymbol()).toBe("Ctrl+");
    expect(credentialStoreName()).toBe("system keyring");

    expect(getFileExtension("C:\\Users\\student\\Vault\\benchmarks.CSV")).toBe(
      "csv",
    );
    expect(getFileExtension("2025 Fall/CS 101/Files/slides.pdf")).toBe("pdf");
  });

  it("badges non-PDF Canvas files with extension-accurate labels in ReferencedReadingsTray", () => {
    const files: LibraryItem[] = [
      {
        id: "f-csv",
        courseId: 101,
        source: "canvas_file",
        title: "dataset_benchmarks.csv",
        filename: "dataset_benchmarks.csv",
        contentType: "text/csv",
        category: "code_data",
        sizeBytes: 4200,
        status: "downloaded",
        domain: null,
        originalUrl: null,
        localPath: "2025 Fall/CS 101/Files/dataset_benchmarks.csv",
        assetUrl: null,
        snapshotAssetUrl: null,
        readingTimeMin: null,
        discoveredVia: null,
        updatedAt: null,
      },
      {
        id: "f-bin",
        courseId: 101,
        source: "canvas_file",
        title: "trace.dat",
        filename: "trace.dat",
        contentType: "application/octet-stream",
        category: "documents",
        sizeBytes: 1200,
        status: "downloaded",
        domain: null,
        originalUrl: null,
        localPath: "2025 Fall/CS 101/Files/trace.dat",
        assetUrl: null,
        snapshotAssetUrl: null,
        readingTimeMin: null,
        discoveredVia: null,
        updatedAt: null,
      },
    ];

    renderWithQueryClient(<ReferencedReadingsTray referencedFiles={files} />);
    const tray = screen.getByTestId("referenced-readings-tray");
    expect(within(tray).getByText("CSV Saved")).toBeInTheDocument();
    expect(within(tray).getByText("File Saved")).toBeInTheDocument();
    expect(within(tray).queryByText("PDF Saved")).not.toBeInTheDocument();
  });

  it("shows compact Demo Vault badge on HomeDashboard with quick Connect Canvas link to Settings", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<HomeDashboard />);

    const badge = await screen.findByTestId("demo-vault-indicator");
    expect(within(badge).getByText("Demo Vault")).toBeInTheDocument();
    await user.click(
      within(badge).getByRole("button", { name: "Connect Canvas" }),
    );
    expect(useUiStore.getState().activeView).toBe("settings");
    expect(useUiStore.getState().activeSettingsTab).toBe("accounts");
  });

  it("invokes notebook_reveal_pack_dir with camelCase packPath in Tauri runtime", async () => {
    const mockedInvoke = vi.mocked(invoke);
    mockedInvoke.mockReset();
    mockedInvoke.mockResolvedValue(undefined);
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};

    await ipc.notebookRevealPackDir("/Users/student/Vault/NotebookPack");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.NOTEBOOK_REVEAL_PACK_DIR,
      { packPath: "/Users/student/Vault/NotebookPack" },
    );
  });
});
