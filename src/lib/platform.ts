/**
 * Cross-platform OS detection and UI label helpers so Locker presents
 * native file manager names, keyboard shortcut glyphs, credential store
 * labels, and window chrome spacing across macOS, Windows, and Linux.
 */

export type HostPlatform = "macos" | "windows" | "linux";

export function detectHostPlatform(overridePlatform?: string): HostPlatform {
  if (overridePlatform !== undefined) {
    const lower = overridePlatform.toLowerCase();
    if (lower.includes("mac") || lower.includes("darwin")) return "macos";
    if (lower.includes("win")) return "windows";
    return "linux";
  }
  if (typeof navigator === "undefined") return "macos";
  const uaDataPlatform = (
    navigator as Navigator & { userAgentData?: { platform?: string } }
  ).userAgentData?.platform;
  const raw = (
    uaDataPlatform ||
    navigator.platform ||
    navigator.userAgent ||
    ""
  ).toLowerCase();

  if (raw.includes("mac") || raw.includes("darwin")) return "macos";
  if (raw.includes("win")) return "windows";
  return "linux";
}

export function isMacOs(): boolean {
  return detectHostPlatform() === "macos";
}

export function fileManagerName(): string {
  const platform = detectHostPlatform();
  if (platform === "macos") return "Finder";
  if (platform === "windows") return "File Explorer";
  return "File Manager";
}

export function revealInFileManagerLabel(): string {
  return `Reveal in ${fileManagerName()}`;
}

export function modKeySymbol(): string {
  return isMacOs() ? "⌘" : "Ctrl+";
}

export function formatShortcut(key: string): string {
  return `${modKeySymbol()}${key}`;
}

export function credentialStoreName(): string {
  const platform = detectHostPlatform();
  if (platform === "macos") return "macOS Keychain";
  if (platform === "windows") return "Windows Credential Manager";
  return "system keyring";
}
