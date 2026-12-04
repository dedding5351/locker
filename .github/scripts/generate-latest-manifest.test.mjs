import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

import {
  buildManifest,
  classifyAsset,
  extractChangelogNotes,
  generateManifestFile,
  parseSha256Sums,
} from "./generate-latest-manifest.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const SCRIPT_PATH = path.join(__dirname, "generate-latest-manifest.mjs");
const REPO_ROOT = path.resolve(__dirname, "..", "..");

function sha256Of(text) {
  return createHash("sha256").update(text).digest("hex");
}

function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "locker-manifest-test-"));
  try {
    return fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

describe("classifyAsset", () => {
  it("classifies standard Tauri v2 installers across macOS, Windows, and Linux", () => {
    assert.deepEqual(classifyAsset("Locker_0.2.0_aarch64.dmg"), {
      platform: "darwin-aarch64",
      priority: 0,
      format: "dmg",
      label: "macOS Installer (.dmg)",
    });
    assert.deepEqual(classifyAsset("Locker_0.2.0_x64.dmg"), {
      platform: "darwin-x86_64",
      priority: 0,
      format: "dmg",
      label: "macOS Installer (.dmg)",
    });
    assert.deepEqual(classifyAsset("Locker_0.2.0_x64-setup.exe"), {
      platform: "windows-x86_64",
      priority: 0,
      format: "nsis",
      label: "Windows Installer (.exe)",
    });
    assert.deepEqual(classifyAsset("Locker_0.2.0_x64_en-US.msi"), {
      platform: "windows-x86_64",
      priority: 1,
      format: "msi",
      label: "Windows MSI Installer (.msi)",
    });
    assert.deepEqual(classifyAsset("Locker_0.2.0_amd64.AppImage"), {
      platform: "linux-x86_64",
      priority: 0,
      format: "appimage",
      label: "Linux AppImage",
    });
    assert.deepEqual(classifyAsset("Locker_0.2.0_amd64.deb"), {
      platform: "linux-x86_64",
      priority: 1,
      format: "deb",
      label: "Debian / Ubuntu (.deb)",
    });
    assert.deepEqual(classifyAsset("Locker-0.2.0-1.x86_64.rpm"), {
      platform: "linux-x86_64",
      priority: 2,
      format: "rpm",
      label: "Fedora / RPM (.rpm)",
    });
  });

  it("ignores non-installer assets and signatures", () => {
    for (const file of [
      "LICENSE",
      "THIRD_PARTY_NOTICES.md",
      "SHA256SUMS.txt",
      "latest.json",
      "Locker_0.2.0_aarch64.app.tar.gz",
      "Locker_0.2.0_aarch64.app.tar.gz.sig",
      "Locker_0.2.0_amd64.AppImage.tar.gz",
    ]) {
      assert.equal(classifyAsset(file), null, `expected ${file} to be ignored`);
    }
  });
});

describe("extractChangelogNotes", () => {
  const sampleChangelog = [
    "# Changelog",
    "",
    "## [0.2.0-beta.1] - 2026-12-01",
    "",
    "- Beta preview only",
    "",
    "## [0.2.0] - 2026-12-03",
    "",
    "### Added",
    "- Optional zero-telemetry update notifications.",
    "- Static `latest.json` release manifest.",
    "",
    "## v0.1.5 - 2026-12-02",
    "",
    "- Hotfix for heading formats without brackets.",
    "",
    "## 0.1.0",
    "",
    "- Initial release.",
    "",
    "[0.2.0]: https://github.com/dedding5351/locker/releases/tag/v0.2.0",
    "[0.1.0]: https://github.com/dedding5351/locker/releases/tag/v0.1.0",
    "",
  ].join("\n");

  it("extracts exact bracketed Keep-a-Changelog version without matching prerelease", () => {
    const notes = extractChangelogNotes(sampleChangelog, "0.2.0");
    assert.equal(
      notes,
      [
        "### Added",
        "- Optional zero-telemetry update notifications.",
        "- Static `latest.json` release manifest.",
      ].join("\n"),
    );
  });

  it("supports unbracketed `## vX.Y.Z` and `## X.Y.Z` headings and strips trailing ref links", () => {
    assert.equal(
      extractChangelogNotes(sampleChangelog, "0.1.5"),
      "- Hotfix for heading formats without brackets.",
    );
    assert.equal(
      extractChangelogNotes(sampleChangelog, "0.1.0"),
      "- Initial release.",
    );
  });

  it("extracts cleanly from the repository's real CHANGELOG.md", () => {
    const realChangelog = fs.readFileSync(
      path.join(REPO_ROOT, "CHANGELOG.md"),
      "utf8",
    );
    const notes = extractChangelogNotes(realChangelog, "0.1.0");
    assert.match(notes, /Initial open-source release of \*\*Locker\*\*/);
    assert.doesNotMatch(notes, /^\[0\.1\.0\]:/m);
  });

  it("returns a concise fallback when the version heading is absent", () => {
    const notes = extractChangelogNotes(sampleChangelog, "9.9.9");
    assert.match(notes, /Locker v9\.9\.9/);
  });
});

describe("parseSha256Sums", () => {
  it("parses standard and binary-mode sha256sum entries", () => {
    const h1 = "a".repeat(64);
    const h2 = "B".repeat(64);
    const parsed = parseSha256Sums(
      `${h1}  Locker_0.2.0_aarch64.dmg\n${h2} *./Locker_0.2.0_x64-setup.exe\n`,
    );
    assert.equal(parsed.get("Locker_0.2.0_aarch64.dmg"), h1);
    assert.equal(parsed.get("Locker_0.2.0_x64-setup.exe"), "b".repeat(64));
  });
});

describe("buildManifest & CLI integration", () => {
  it("generates the exact latest.json schema for all four platforms", () => {
    withTempDir((tmpDir) => {
      const assetsDir = path.join(tmpDir, "release-assets");
      fs.mkdirSync(assetsDir);

      const fixtures = {
        "Locker_0.2.0_aarch64.dmg": "synthetic-macos-arm64-dmg",
        "Locker_0.2.0_x64.dmg": "synthetic-macos-x64-dmg",
        "Locker_0.2.0_x64-setup.exe": "synthetic-windows-nsis-installer",
        "Locker_0.2.0_x64_en-US.msi": "synthetic-windows-msi-installer",
        "Locker_0.2.0_amd64.AppImage": "synthetic-linux-appimage",
        "Locker_0.2.0_amd64.deb": "synthetic-linux-deb-package",
        "Locker-0.2.0-1.x86_64.rpm": "synthetic-linux-rpm-package",
        LICENSE: "MIT License",
        "THIRD_PARTY_NOTICES.md": "Third-party notices",
      };

      const checksumLines = [];
      for (const [filename, content] of Object.entries(fixtures)) {
        fs.writeFileSync(path.join(assetsDir, filename), content, "utf8");
        checksumLines.push(`${sha256Of(content)}  ${filename}`);
      }

      const checksumsPath = path.join(tmpDir, "SHA256SUMS.txt");
      fs.writeFileSync(checksumsPath, `${checksumLines.join("\n")}\n`, "utf8");

      const changelogPath = path.join(tmpDir, "CHANGELOG.md");
      fs.writeFileSync(
        changelogPath,
        "# Changelog\n\n## [0.2.0] - 2026-12-03\n\n- Added static update manifest.\n",
        "utf8",
      );

      const outputPath = path.join(tmpDir, "latest.json");

      // Execute via CLI to verify argument parsing and exit code end-to-end.
      execFileSync(
        process.execPath,
        [
          SCRIPT_PATH,
          "--tag",
          "v0.2.0",
          "--repo",
          "dedding5351/locker",
          "--assets-dir",
          assetsDir,
          "--checksums",
          checksumsPath,
          "--changelog",
          changelogPath,
          "--output",
          outputPath,
          "--pub-date",
          "2026-12-03T00:00:00Z",
        ],
        { stdio: "pipe" },
      );

      const manifest = JSON.parse(fs.readFileSync(outputPath, "utf8"));

      assert.equal(manifest.schemaVersion, 1);
      assert.equal(manifest.version, "0.2.0");
      assert.equal(manifest.tagName, "v0.2.0");
      assert.equal(manifest.name, "Locker v0.2.0");
      assert.equal(manifest.pubDate, "2026-12-03T00:00:00Z");
      assert.equal(manifest.notes, "- Added static update manifest.");
      assert.equal(
        manifest.releaseUrl,
        "https://github.com/dedding5351/locker/releases/tag/v0.2.0",
      );
      assert.equal(
        manifest.checksumsUrl,
        "https://github.com/dedding5351/locker/releases/download/v0.2.0/SHA256SUMS.txt",
      );
      assert.equal(manifest.isSigned, false);
      assert.equal(manifest.isPrerelease, false);

      assert.deepEqual(Object.keys(manifest.platforms), [
        "darwin-aarch64",
        "darwin-x86_64",
        "windows-x86_64",
        "linux-x86_64",
      ]);

      assert.deepEqual(manifest.platforms["darwin-aarch64"], {
        url: "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_aarch64.dmg",
        filename: "Locker_0.2.0_aarch64.dmg",
        label: "macOS Installer (.dmg)",
        format: "dmg",
        sha256: sha256Of(fixtures["Locker_0.2.0_aarch64.dmg"]),
        sizeBytes: Buffer.byteLength(fixtures["Locker_0.2.0_aarch64.dmg"]),
        alternates: [],
      });

      assert.equal(manifest.platforms["windows-x86_64"].format, "nsis");
      assert.equal(manifest.platforms["windows-x86_64"].alternates.length, 1);
      assert.equal(manifest.platforms["windows-x86_64"].alternates[0].format, "msi");
      assert.equal(
        manifest.platforms["windows-x86_64"].alternates[0].label,
        "Windows MSI Installer (.msi)",
      );

      assert.equal(manifest.platforms["linux-x86_64"].format, "appimage");
      assert.deepEqual(
        manifest.platforms["linux-x86_64"].alternates.map((a) => a.format),
        ["deb", "rpm"],
      );
    });
  });

  it("promotes alternate assets when primary is missing and omits empty platforms", () => {
    withTempDir((tmpDir) => {
      const assetsDir = path.join(tmpDir, "release-assets");
      fs.mkdirSync(assetsDir);

      fs.writeFileSync(
        path.join(assetsDir, "Locker_0.2.0_x64_en-US.msi"),
        "only-msi-windows",
      );
      fs.writeFileSync(
        path.join(assetsDir, "Locker_0.2.0_amd64.deb"),
        "deb-linux",
      );
      fs.writeFileSync(
        path.join(assetsDir, "Locker-0.2.0-1.x86_64.rpm"),
        "rpm-linux",
      );

      const manifest = buildManifest({
        tag: "v0.2.0",
        assetsDir,
        pubDate: "2026-12-03T12:00:00Z",
        hasChecksumsFile: false,
      });

      assert.equal(manifest.checksumsUrl, null);
      assert.deepEqual(Object.keys(manifest.platforms), [
        "windows-x86_64",
        "linux-x86_64",
      ]);

      // Windows MSI promoted to primary when NSIS .exe is absent.
      assert.equal(manifest.platforms["windows-x86_64"].format, "msi");
      assert.equal(
        manifest.platforms["windows-x86_64"].sha256,
        sha256Of("only-msi-windows"),
      );
      assert.deepEqual(manifest.platforms["windows-x86_64"].alternates, []);

      // Linux .deb promoted to primary when AppImage is absent, with .rpm as alternate.
      assert.equal(manifest.platforms["linux-x86_64"].format, "deb");
      assert.equal(manifest.platforms["linux-x86_64"].alternates.length, 1);
      assert.equal(manifest.platforms["linux-x86_64"].alternates[0].format, "rpm");
    });
  });

  it("supports generateManifestFile with isSigned and isPrerelease overrides and tag inference", () => {
    withTempDir((tmpDir) => {
      const assetsDir = path.join(tmpDir, "assets");
      fs.mkdirSync(assetsDir);
      fs.writeFileSync(path.join(assetsDir, "Locker_0.3.0_aarch64.dmg"), "dmg");
      const outputPath = path.join(tmpDir, "out", "latest.json");

      const manifest = generateManifestFile({
        tag: "v0.3.0",
        assetsDir,
        checksumsPath: path.join(tmpDir, "missing.txt"),
        changelogPath: path.join(tmpDir, "missing.md"),
        outputPath,
        isSigned: true,
        isPrerelease: true,
        pubDate: "2026-12-10T00:00:00Z",
      });

      assert.equal(manifest.isSigned, true);
      assert.equal(manifest.isPrerelease, true);
      assert.ok(fs.existsSync(outputPath));

      const inferredBeta = buildManifest({
        tag: "v0.3.0-beta.1",
        assetsDir,
        pubDate: "2026-12-10T00:00:00Z",
      });
      assert.equal(inferredBeta.isPrerelease, true);
    });
  });
});
