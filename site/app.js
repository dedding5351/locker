// Locker Production Landing Page Controller (vanilla ES module, zero dependencies).
import { initGatheringAnimatic } from "./shared/gathering-animatic.js";
import { initParticleField } from "./shared/particles.js";

const REPO_SLUG = "dedding5351/locker";
const RELEASES_API_URL = `https://api.github.com/repos/${REPO_SLUG}/releases?per_page=5`;
const RELEASE_CACHE_KEY = "locker-site:release-v1";
const RELEASE_CACHE_TTL_MS = 10 * 60 * 1000;
const THEME_STORAGE_KEY = "locker-site:theme";
const ACCENT_STORAGE_KEY = "locker-site:accent";
const DEFAULT_PAGES_ROOT_URL = "https://locker-study.vercel.app/";
const LOOP_DURATION_MS = 9200;

export const BRAND_PALETTES = {
  cobalt: {
    name: "Cobalt Ink",
    stop0: "#1E3A8A",
    stop1: "#3B5BDB",
    stop2: "#6366F1",
    aurora1: "#38BDF8",
    aurora2: "#C084FC",
    detail: "#3B5BDB",
    well: "#EEF2FF",
  },
  indigo: {
    name: "Iris Violet",
    stop0: "#2E2585",
    stop1: "#4F46E5",
    stop2: "#7C3AED",
    aurora1: "#60A5FA",
    aurora2: "#D8B4FE",
    detail: "#4F46E5",
    well: "#ECEBFF",
  },
  forest: {
    name: "Botanical Pine",
    stop0: "#0D3B2E",
    stop1: "#16654E",
    stop2: "#10B981",
    aurora1: "#34D399",
    aurora2: "#38BDF8",
    detail: "#16654E",
    well: "#E5F4EF",
  },
  slate: {
    name: "Graphite Ink",
    stop0: "#111623",
    stop1: "#252E42",
    stop2: "#475569",
    aurora1: "#94A3B8",
    aurora2: "#7B9CFF",
    detail: "#202636",
    well: "#E8ECF3",
  },
};

export const FALLBACK_RELEASE = {
  tag: "v0.1.4",
  version: "0.1.4",
  htmlUrl: `https://github.com/${REPO_SLUG}/releases/tag/v0.1.4`,
  assets: {
    macArm: {
      url: `https://github.com/${REPO_SLUG}/releases/download/v0.1.4/Locker_0.1.4_aarch64.dmg`,
    },
    macIntel: {
      url: `https://github.com/${REPO_SLUG}/releases/download/v0.1.4/Locker_0.1.4_x64.dmg`,
    },
    winExe: {
      url: `https://github.com/${REPO_SLUG}/releases/download/v0.1.4/Locker_0.1.4_x64-setup.exe`,
    },
    winMsi: {
      url: `https://github.com/${REPO_SLUG}/releases/download/v0.1.4/Locker_0.1.4_x64_en-US.msi`,
    },
    linuxAppImage: {
      url: `https://github.com/${REPO_SLUG}/releases/download/v0.1.4/Locker_0.1.4_amd64.AppImage`,
    },
    linuxDeb: {
      url: `https://github.com/${REPO_SLUG}/releases/download/v0.1.4/Locker_0.1.4_amd64.deb`,
    },
    linuxRpm: {
      url: `https://github.com/${REPO_SLUG}/releases/download/v0.1.4/Locker-0.1.4-1.x86_64.rpm`,
    },
  },
};

const SEARCH_CORPUS = [
  {
    id: "cs101-lecture01",
    courseCode: "CS 101",
    term: "Fall 2026",
    colorVar: "var(--course-cobalt)",
    kind: "Lecture PDF",
    path: "Documents / Locker / Fall 2026 / CS 101 / Lecture 01 - Memory & Pointers.pdf",
    title: "Virtual Address Spaces & Multi-Level Page Tables",
    snippet:
      "Every process runs inside its own virtual address space. Multi-level page table walks rely on fast cache lookups to keep hot memory translations quick.",
    passage:
      "Virtual memory simplifies linking, enables copy-on-write process creation, and protects program memory safely. Modern CPUs rely on fast cache lookups to keep frequent page table mappings ready within a single cycle.",
    noteAuthor: "Prof. Elena Vance · Lecture 01 takeaway",
    noteText:
      "Review how page table levels map to the final offset before Thursday's lab quiz.",
  },
  {
    id: "cs101-hw01",
    courseCode: "CS 101",
    term: "Fall 2026",
    colorVar: "var(--course-cobalt)",
    kind: "Graded · 96/100",
    path: "Documents / Locker / Fall 2026 / CS 101 / HW 01 - Custom Memory Allocator.pdf",
    title: "HW 01: Custom Memory Allocator (Graded Copy)",
    snippet:
      "Segregated free lists and immediate coalescing passed all 12 memory safety benchmark traces with 94.1% space utilization.",
    passage:
      "Correctness & Alignment (50/50 pts): All twelve memory-safety traces passed cleanly with zero leaks. Utilization & Coalescing (26/30 pts): Immediate coalescing achieved 94.1% peak utilization.",
    noteAuthor: "TA Marcus Chen · Graded rubric & TA feedback",
    noteText:
      "Confirmed the proof on page 2 during regrade review and restored full marks on the rubric.",
  },
  {
    id: "phil204-gettier",
    courseCode: "PHIL 204",
    term: "Fall 2026",
    colorVar: "var(--course-orchid)",
    kind: "Seminar reading",
    path: "Documents / Locker / Fall 2026 / PHIL 204 / Gettier Cases & Justification.pdf",
    title: "Justified True Belief and Epistemic Luck",
    snippet:
      "Why Edmund Gettier's three-page counterexamples reshaped philosophy around reliability, memory justification, and intellectual virtue.",
    passage:
      "Gettier showed that a belief can be both true and justified purely by accident. Modern philosophers respond by requiring true beliefs and memory reports to track truth reliably.",
    noteAuthor: "Dr. Julian Thorne · Seminar rubric prompt",
    noteText:
      "Strong midterm papers contrast reliabilism against virtue epistemology using one original counterexample.",
  },
  {
    id: "math240-spectral",
    courseCode: "MATH 240",
    term: "Spring 2026",
    colorVar: "var(--course-alpine)",
    kind: "Proof notes PDF",
    path: "Documents / Locker / Spring 2026 / MATH 240 / Spectral Theorem Proofs.pdf",
    title: "Real Symmetric Matrices and Orthogonal Eigenbases",
    snippet:
      "Every real symmetric matrix has real eigenvalues and perpendicular eigenvectors, decomposing quadratic forms along principal axes.",
    passage:
      "Theorem (Real Spectral Theorem): If A is a real symmetric matrix, every eigenvalue of A is real and eigenvectors for distinct eigenvalues are perpendicular to one another.",
    noteAuthor: "Prof. Priya Nair · Past semester archive",
    noteText:
      "Saved from Spring 2026 before Canvas closed after finals. Essential reference for later classes.",
  },
];

function clamp(v, lo, hi) {
  return v < lo ? lo : v > hi ? hi : v;
}

function lerp(a, b, t) {
  return a + (b - a) * t;
}

function seg(v, a, b) {
  return clamp((v - a) / (b - a), 0, 1);
}

function easeOutCubic(t) {
  const m = 1 - t;
  return 1 - m * m * m;
}

function easeOutQuart(t) {
  const m = 1 - t;
  return 1 - m * m * m * m;
}

function easeInOutCubic(t) {
  return t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2;
}

function easeOutBack(t, s = 0.65) {
  const c1 = s;
  const c3 = c1 + 1;
  return 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2);
}

function quadBezier(p0, p1, p2, t) {
  const u = 1 - t;
  return u * u * p0 + 2 * u * t * p1 + t * t * p2;
}

function hexToRgb(hex) {
  const h = hex.replace("#", "");
  const n = parseInt(h, 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function mixColor(hexA, hexB, t) {
  if (t <= 0) return hexA;
  if (t >= 1) return hexB;
  const [r1, g1, b1] = hexToRgb(hexA);
  const [r2, g2, b2] = hexToRgb(hexB);
  return `rgb(${Math.round(lerp(r1, r2, t))}, ${Math.round(lerp(g1, g2, t))}, ${Math.round(lerp(b1, b2, t))})`;
}

function safeStorageGet(storageType, key) {
  try {
    const store = typeof window !== "undefined" ? window[storageType] : null;
    return store ? store.getItem(key) : null;
  } catch {
    return null;
  }
}

function safeStorageSet(storageType, key, value) {
  try {
    const store = typeof window !== "undefined" ? window[storageType] : null;
    if (store) store.setItem(key, value);
  } catch {
    // Ignore storage privacy restrictions.
  }
}

function escapeHtml(value) {
  return String(value)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function highlightText(text, tokens) {
  const safe = escapeHtml(text);
  if (!tokens.length) return safe;
  const escaped = tokens
    .map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
    .filter(Boolean);
  if (!escaped.length) return safe;
  const regex = new RegExp(`(${escaped.join("|")})`, "gi");
  return safe.replace(regex, "<mark>$1</mark>");
}

export function resolveSiteRootUrl(
  loc = typeof window !== "undefined" ? window.location : null,
) {
  if (!loc || loc.protocol === "file:" || !loc.origin || loc.origin === "null") {
    return DEFAULT_PAGES_ROOT_URL;
  }
  let p = (loc.pathname || "/").replace(/\/[^/]*\.[a-z0-9]+$/i, "/");
  if (!p.endsWith("/")) p += "/";
  return new URL("./", `${loc.origin}${p}`).href;
}

function detectMacArchFromWebGL() {
  if (
    typeof document === "undefined" ||
    typeof WebGLRenderingContext === "undefined"
  ) {
    return "arm64";
  }
  try {
    const canvas = document.createElement("canvas");
    const gl =
      canvas.getContext("webgl", { powerPreference: "low-power" }) ||
      canvas.getContext("experimental-webgl");
    if (!gl) return "arm64";
    const debugExt = gl.getExtension("WEBGL_debug_renderer_info");
    const renderer = debugExt
      ? String(gl.getParameter(debugExt.UNMASKED_RENDERER_WEBGL) || "")
      : String(gl.getParameter(gl.RENDERER) || "");
    const loseExt = gl.getExtension("WEBGL_lose_context");
    if (loseExt) loseExt.loseContext();
    if (/Intel|AMD|Radeon/i.test(renderer) && !/Apple\s*M/i.test(renderer)) {
      return "x64";
    }
    return "arm64";
  } catch {
    return "arm64";
  }
}

export function detectClientPlatform(
  nav = typeof navigator !== "undefined" ? navigator : null,
  win = typeof window !== "undefined" ? window : null,
) {
  let overrideOs = "";
  let overrideArch = "";
  let overrideMobile = null;
  if (win && win.location && win.location.search) {
    try {
      const params = new URLSearchParams(win.location.search);
      const qOs = String(params.get("os") || "").toLowerCase();
      if (qOs === "mac" || qOs === "windows" || qOs === "linux") {
        overrideOs = qOs;
      }
      const qArch = String(params.get("arch") || "").toLowerCase();
      if (qArch === "arm64" || qArch === "x64") {
        overrideArch = qArch;
      }
      const qMobile = params.get("mobile");
      if (qMobile === "1" || qMobile === "true") overrideMobile = true;
      else if (qMobile === "0" || qMobile === "false") overrideMobile = false;
    } catch {
      // Ignore malformed search params.
    }
  }

  if (!nav) {
    return {
      os: overrideOs || "mac",
      arch: overrideArch || "arm64",
      isMobile: overrideMobile === null ? false : overrideMobile,
      linuxDistro: "generic",
      hasExplicitOverride: Boolean(overrideOs || overrideArch || overrideMobile !== null),
    };
  }
  const ua = String(nav.userAgent || "");
  const platformStr = String(
    (nav.userAgentData && nav.userAgentData.platform) || nav.platform || "",
  );
  const maxTouch = Number(nav.maxTouchPoints || 0);
  const coarseSmallScreen = Boolean(
    win &&
      win.matchMedia &&
      win.matchMedia("(pointer: coarse) and (max-width: 900px)").matches,
  );
  const isIpadDesktopMode =
    (/Macintosh|MacIntel/i.test(platformStr) || /Macintosh/i.test(ua)) &&
    maxTouch > 1;
  const isMobileUa =
    Boolean(nav.userAgentData && nav.userAgentData.mobile) ||
    /Android|iPhone|iPad|iPod|Windows Phone|IEMobile|Mobile/i.test(ua);
  const isDesktopTouch =
    /Win|Linux|X11/i.test(platformStr || ua) && !/Android/i.test(ua);
  const detectedMobile =
    isIpadDesktopMode || isMobileUa || (!isDesktopTouch && coarseSmallScreen);
  const isMobile = overrideMobile === null ? detectedMobile : overrideMobile;
  const hasExplicitOverride = Boolean(
    overrideOs || overrideArch || overrideMobile !== null,
  );

  if (overrideOs === "windows" || (!overrideOs && (/Win/i.test(platformStr) || /Windows/i.test(ua)))) {
    return {
      os: "windows",
      arch: overrideArch || "x64",
      isMobile,
      linuxDistro: "generic",
      hasExplicitOverride,
    };
  }
  if (
    overrideOs === "linux" ||
    (!overrideOs &&
      (/Linux|X11/i.test(platformStr) || /Linux|X11/i.test(ua)) &&
      !/Android/i.test(ua))
  ) {
    let linuxDistro = "generic";
    if (/Ubuntu|Debian|Pop!_OS|Linux Mint/i.test(ua)) linuxDistro = "debian";
    else if (/Fedora|Red Hat|RHEL|Rocky|AlmaLinux|openSUSE/i.test(ua)) {
      linuxDistro = "rpm";
    }
    return {
      os: "linux",
      arch: overrideArch || "x64",
      isMobile,
      linuxDistro,
      hasExplicitOverride,
    };
  }
  const arch = overrideArch || (isMobile ? "arm64" : detectMacArchFromWebGL());
  return {
    os: "mac",
    arch,
    isMobile,
    linuxDistro: "generic",
    hasExplicitOverride,
  };
}

async function refinePlatformWithHighEntropy(base) {
  if (
    base.hasExplicitOverride ||
    base.isMobile ||
    typeof navigator === "undefined" ||
    !navigator.userAgentData ||
    typeof navigator.userAgentData.getHighEntropyValues !== "function"
  ) {
    return base;
  }
  try {
    const hints = await navigator.userAgentData.getHighEntropyValues([
      "architecture",
      "platform",
    ]);
    const hintPlatform = String(hints.platform || "");
    const hintArch = String(hints.architecture || "").toLowerCase();
    const next = { ...base };
    if (/win/i.test(hintPlatform)) next.os = "windows";
    else if (/linux/i.test(hintPlatform)) next.os = "linux";
    else if (/mac/i.test(hintPlatform)) next.os = "mac";
    if (next.os === "mac") {
      if (hintArch.includes("arm")) next.arch = "arm64";
      else if (hintArch.includes("86")) next.arch = "x64";
    }
    return next;
  } catch {
    return base;
  }
}

function buildReleaseForTag(rawTag) {
  const cleaned = String(rawTag || "").trim().replace(/^v/i, "");
  if (!/^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$/.test(cleaned)) {
    return null;
  }
  const tag = `v${cleaned}`;
  if (tag === FALLBACK_RELEASE.tag) return FALLBACK_RELEASE;
  const dl = `https://github.com/${REPO_SLUG}/releases/download/${tag}`;
  return {
    tag,
    version: cleaned,
    htmlUrl: `https://github.com/${REPO_SLUG}/releases/tag/${tag}`,
    assets: {
      macArm: { url: `${dl}/Locker_${cleaned}_aarch64.dmg` },
      macIntel: { url: `${dl}/Locker_${cleaned}_x64.dmg` },
      winExe: { url: `${dl}/Locker_${cleaned}_x64-setup.exe` },
      winMsi: { url: `${dl}/Locker_${cleaned}_x64_en-US.msi` },
      linuxAppImage: { url: `${dl}/Locker_${cleaned}_amd64.AppImage` },
      linuxDeb: { url: `${dl}/Locker_${cleaned}_amd64.deb` },
      linuxRpm: { url: `${dl}/Locker-${cleaned}-1.x86_64.rpm` },
    },
  };
}

const ASSET_PATTERNS = {
  macArm: /_aarch64\.dmg$/i,
  macIntel: /_x64\.dmg$/i,
  winExe: /_x64-setup\.exe$/i,
  winMsi: /_x64_en-US\.msi$/i,
  linuxAppImage: /_amd64\.AppImage$/i,
  linuxDeb: /_amd64\.deb$/i,
  linuxRpm: /\.x86_64\.rpm$/i,
};

function selectReleaseFromList(releases) {
  if (!Array.isArray(releases)) return null;
  const nonDraft = releases.filter(
    (rel) => rel && !rel.draft && typeof rel.tag_name === "string",
  );
  if (nonDraft.length === 0) return null;
  const picked =
    nonDraft.find((rel) => rel.prerelease === false) || nonDraft[0];
  const base = buildReleaseForTag(picked.tag_name);
  if (!base) return null;

  const nextAssets = { ...base.assets };
  const apiAssets = Array.isArray(picked.assets) ? picked.assets : [];
  for (const [key, pattern] of Object.entries(ASSET_PATTERNS)) {
    const match = apiAssets.find(
      (a) => a && typeof a.name === "string" && pattern.test(a.name),
    );
    if (
      match &&
      typeof match.browser_download_url === "string" &&
      match.browser_download_url.startsWith("https://")
    ) {
      nextAssets[key] = { url: match.browser_download_url };
    }
  }

  return {
    tag: base.tag,
    version: base.version,
    htmlUrl:
      typeof picked.html_url === "string" &&
      picked.html_url.startsWith("https://")
        ? picked.html_url
        : base.htmlUrl,
    assets: nextAssets,
  };
}

async function resolveLiveRelease() {
  if (typeof window !== "undefined" && window.location.search) {
    const params = new URLSearchParams(window.location.search);
    const explicit = params.get("version");
    if (explicit) {
      const built = buildReleaseForTag(explicit);
      if (built) return built;
    }
  }

  const cachedRaw = safeStorageGet("sessionStorage", RELEASE_CACHE_KEY);
  if (cachedRaw) {
    try {
      const parsed = JSON.parse(cachedRaw);
      if (
        parsed &&
        typeof parsed.ts === "number" &&
        Date.now() - parsed.ts < RELEASE_CACHE_TTL_MS &&
        parsed.release &&
        parsed.release.assets
      ) {
        return parsed.release;
      }
    } catch {
      // Ignore stale cache.
    }
  }

  if (typeof fetch !== "function") return FALLBACK_RELEASE;
  const ctrl =
    typeof AbortController !== "undefined" ? new AbortController() : null;
  const timer = ctrl ? window.setTimeout(() => ctrl.abort(), 4500) : 0;
  try {
    const res = await fetch(RELEASES_API_URL, {
      headers: { Accept: "application/vnd.github+json" },
      signal: ctrl ? ctrl.signal : undefined,
    });
    if (!res.ok) return FALLBACK_RELEASE;
    const data = await res.json();
    const resolved = selectReleaseFromList(data);
    if (!resolved) return FALLBACK_RELEASE;
    safeStorageSet(
      "sessionStorage",
      RELEASE_CACHE_KEY,
      JSON.stringify({ ts: Date.now(), release: resolved }),
    );
    return resolved;
  } catch {
    return FALLBACK_RELEASE;
  } finally {
    if (timer) window.clearTimeout(timer);
  }
}

async function copyTextToClipboard(text) {
  if (
    typeof navigator !== "undefined" &&
    navigator.clipboard &&
    typeof navigator.clipboard.writeText === "function"
  ) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall back below.
    }
  }
  try {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.top = "-9999px";
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(area);
    return ok;
  } catch {
    return false;
  }
}

function applyAccentGraphics(accentKey) {
  const pal = BRAND_PALETTES[accentKey] || BRAND_PALETTES.cobalt;
  document.querySelectorAll(".mark-stop-0").forEach((el) => {
    el.setAttribute("stop-color", pal.stop0);
  });
  document.querySelectorAll(".mark-stop-1").forEach((el) => {
    el.setAttribute("stop-color", pal.stop1);
  });
  document.querySelectorAll(".mark-stop-2").forEach((el) => {
    el.setAttribute("stop-color", pal.stop2);
  });
  document.querySelectorAll(".mark-aurora-1").forEach((el) => {
    el.setAttribute("stop-color", pal.aurora1);
  });
  document.querySelectorAll(".mark-aurora-2").forEach((el) => {
    el.setAttribute("stop-color", pal.aurora2);
  });
  document.querySelectorAll(".mark-detail").forEach((el) => {
    el.setAttribute("fill", pal.detail);
  });
  document.querySelectorAll(".mark-well").forEach((el) => {
    el.setAttribute("fill", pal.well);
  });

  const label = document.querySelector("[data-accent-label]");
  if (label) label.textContent = pal.name;
}

function initThemeAndAccents(onVisualChange) {
  const root = document.documentElement;
  const toggleBtn = document.querySelector("[data-theme-toggle]");
  const dashboardImg = document.getElementById("dashboard-preview-img");

  const applyTheme = (rawTheme, persist) => {
    const theme = rawTheme === "dark" ? "dark" : "light";
    const isDark = theme === "dark";
    root.setAttribute("data-theme", theme);
    root.classList.toggle("dark", isDark);
    if (toggleBtn) {
      toggleBtn.setAttribute("aria-pressed", String(isDark));
      toggleBtn.setAttribute(
        "aria-label",
        isDark ? "Switch to Paper theme" : "Switch to Midnight theme",
      );
    }
    if (dashboardImg) {
      dashboardImg.setAttribute(
        "src",
        isDark
          ? "./assets/hero-dashboard-dark.png"
          : "./assets/hero-dashboard-light.png",
      );
    }
    if (persist) safeStorageSet("localStorage", THEME_STORAGE_KEY, theme);
    if (onVisualChange) onVisualChange();
  };

  const applyAccent = (rawAccent, persist) => {
    const accent = BRAND_PALETTES[rawAccent] ? rawAccent : "cobalt";
    root.setAttribute("data-accent", accent);
    document.querySelectorAll("input[name='site-accent']").forEach((input) => {
      input.checked = input.value === accent;
    });
    applyAccentGraphics(accent);
    if (persist) safeStorageSet("localStorage", ACCENT_STORAGE_KEY, accent);
    if (onVisualChange) onVisualChange();
  };

  const initialTheme =
    root.getAttribute("data-theme") === "dark" ? "dark" : "light";
  const initialAccent = BRAND_PALETTES[root.getAttribute("data-accent")]
    ? root.getAttribute("data-accent")
    : "cobalt";

  applyTheme(initialTheme, false);
  applyAccent(initialAccent, false);

  if (toggleBtn) {
    toggleBtn.addEventListener("click", () => {
      const next =
        root.getAttribute("data-theme") === "dark" ? "light" : "dark";
      applyTheme(next, true);
    });
  }

  document.querySelectorAll("input[name='site-accent']").forEach((input) => {
    input.addEventListener("change", () => {
      if (input.checked) applyAccent(input.value, true);
    });
  });
}

function initLiveSearchPalette(scheduleRefresh) {
  const input = document.querySelector("[data-search-input]");
  const countEl = document.querySelector("[data-search-count]");
  const listEl = document.querySelector("[data-search-results]");
  const previewEl = document.querySelector("[data-search-preview]");
  const presetBtns = document.querySelectorAll("[data-search-preset]");

  if (!input || !listEl || !previewEl) return;

  let currentMatches = [];
  let selectedId = SEARCH_CORPUS[0].id;

  const getTokens = (raw) =>
    String(raw || "")
      .trim()
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean);

  const renderPreview = (item, tokens) => {
    if (!item) {
      previewEl.innerHTML = `
        <p class="preview-crumb">Documents / Locker</p>
        <h3 class="preview-title">No matching saved passage</h3>
        <p class="preview-passage">Try searching for memory, rubric, or eigenvalue.</p>
      `;
      return;
    }

    previewEl.innerHTML = `
      <p class="preview-crumb">${escapeHtml(item.path)}</p>
      <h3 class="preview-title">${highlightText(item.title, tokens)}</h3>
      <p class="preview-passage">${highlightText(item.passage, tokens)}</p>
      <aside class="preview-note" style="border-left-color: ${item.colorVar}">
        <strong>${escapeHtml(item.noteAuthor)}</strong>
        ${highlightText(item.noteText, tokens)}
      </aside>
    `;
  };

  const updateSelectionUi = (tokens) => {
    listEl.querySelectorAll("[data-hit-id]").forEach((btn) => {
      const isSelected = btn.getAttribute("data-hit-id") === selectedId;
      btn.classList.toggle("is-selected", isSelected);
      btn.setAttribute("aria-selected", isSelected ? "true" : "false");
    });
    const activeItem =
      currentMatches.find((m) => m.id === selectedId) || currentMatches[0];
    renderPreview(activeItem, tokens);
  };

  const renderResults = (query) => {
    const tokens = getTokens(query);
    currentMatches = SEARCH_CORPUS.filter((item) => {
      if (!tokens.length) return true;
      const hay = [
        item.courseCode,
        item.term,
        item.kind,
        item.title,
        item.snippet,
        item.passage,
        item.noteText,
      ]
        .join(" ")
        .toLowerCase();
      return tokens.every((tok) => hay.includes(tok));
    });

    if (
      currentMatches.length > 0 &&
      !currentMatches.some((item) => item.id === selectedId)
    ) {
      selectedId = currentMatches[0].id;
    }

    if (countEl) {
      const n = currentMatches.length;
      countEl.textContent = `${n} ${n === 1 ? "match" : "matches"}`;
    }

    const normalized = String(query || "").trim().toLowerCase();
    presetBtns.forEach((btn) => {
      const preset = String(btn.getAttribute("data-search-preset") || "").toLowerCase();
      btn.classList.toggle("is-active", preset === normalized);
    });

    if (currentMatches.length === 0) {
      listEl.innerHTML = `
        <div class="search-empty">
          No saved items matched "${escapeHtml(query.trim())}".
          <div><button type="button" data-reset-search>Show all saved coursework</button></div>
        </div>
      `;
      const resetBtn = listEl.querySelector("[data-reset-search]");
      if (resetBtn) {
        resetBtn.addEventListener("click", () => {
          input.value = "";
          renderResults("");
          input.focus();
        });
      }
      renderPreview(null, tokens);
      if (scheduleRefresh) scheduleRefresh();
      return;
    }

    listEl.innerHTML = currentMatches
      .map((item) => {
        const isSelected = item.id === selectedId;
        return `
          <button
            type="button"
            class="search-hit${isSelected ? " is-selected" : ""}"
            role="option"
            aria-selected="${isSelected ? "true" : "false"}"
            data-hit-id="${escapeHtml(item.id)}"
          >
            <span class="hit-meta-row">
              <span class="hit-course">
                <span class="course-dot" style="background-color: ${item.colorVar}"></span>
                ${escapeHtml(item.courseCode)} &middot; ${escapeHtml(item.term)}
              </span>
              <span>${escapeHtml(item.kind)}</span>
            </span>
            <span class="hit-title">${highlightText(item.title, tokens)}</span>
            <span class="hit-snippet">${highlightText(item.snippet, tokens)}</span>
          </button>
        `;
      })
      .join("");

    listEl.querySelectorAll("[data-hit-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        selectedId = btn.getAttribute("data-hit-id");
        updateSelectionUi(tokens);
      });
    });

    const activeItem =
      currentMatches.find((m) => m.id === selectedId) || currentMatches[0];
    renderPreview(activeItem, tokens);
    if (scheduleRefresh) scheduleRefresh();
  };

  const stepSelection = (delta) => {
    if (!currentMatches.length) return;
    const idx = currentMatches.findIndex((m) => m.id === selectedId);
    const nextIdx =
      idx < 0
        ? 0
        : (idx + delta + currentMatches.length) % currentMatches.length;
    selectedId = currentMatches[nextIdx].id;
    updateSelectionUi(getTokens(input.value));
    const activeEl = listEl.querySelector(`[data-hit-id="${selectedId}"]`);
    if (activeEl && typeof activeEl.scrollIntoView === "function") {
      activeEl.scrollIntoView({ block: "nearest" });
    }
  };

  input.addEventListener("input", () => renderResults(input.value));
  input.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      stepSelection(1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      stepSelection(-1);
    }
  });
  listEl.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      stepSelection(1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      stepSelection(-1);
    }
  });

  presetBtns.forEach((btn) => {
    btn.addEventListener("click", () => {
      const val = btn.getAttribute("data-search-preset") || "";
      input.value = val;
      renderResults(val);
    });
  });

  renderResults(input.value);
}

const PACK_IMPACTS = [
  { u: 0.25, squash: 0.026, tilt: -0.9, bx: 413, by: 556 },
  { u: 0.33, squash: 0.022, tilt: -0.6, bx: 414, by: 518 },
  { u: 0.41, squash: 0.02, tilt: -0.5, bx: 414, by: 486 },
  { u: 0.47, squash: 0.018, tilt: -0.4, bx: 380, by: 266 },
  { u: 0.58, squash: 0.022, tilt: 0.7, bx: 572, by: 456 },
  { u: 0.71, squash: 0.024, tilt: 0.85, bx: 608, by: 280 },
  { u: 0.82, squash: 0.028, tilt: 0.65, bx: 590, by: 630 },
];

function createLivingLockerController() {
  const el = (id) => document.getElementById(id);
  const svg = el("living-locker-svg");
  const ambientGlow = el("locker-ambient-glow");
  const floorGroup = el("floor-line-group");
  const cameraRig = el("camera-rig");
  const squircleGroup = el("squircle-group");
  const trailsLayer = el("flight-trails-layer");
  const lockerRecoil = el("locker-recoil");
  const lockerFeet = el("locker-feet");
  const lockerShell = el("locker-shell");
  const lockerInterior = el("locker-interior");
  const propsLayer = el("props-layer");
  const propArth = el("prop-arth");
  const propPsyc = el("prop-psyc");
  const propEngl = el("prop-engl");
  const propThermos = el("prop-thermos");
  const propNb1 = el("prop-nb1");
  const propNb2 = el("prop-nb2");
  const propBio = el("prop-bio");
  const propPageA = el("prop-page-a");
  const propPageB = el("prop-page-b");
  const propLaptop = el("prop-laptop");
  const impactBursts = el("impact-bursts");
  const insideDoorHinge = el("inside-door-hinge");
  const propHeadphones = el("prop-headphones");
  const hpPivot = el("headphones-swing-pivot");
  const propSticky = el("prop-sticky-note");
  const frontDoorHinge = el("front-door-hinge");
  const doorEdgeStrip = el("door-edge-strip");
  const doorBody = el("door-body");
  const vent1 = el("vent-1");
  const vent2 = el("vent-2");
  const vent3 = el("vent-3");
  const archiveBox = el("archive-box");
  const archiveLine1 = el("archive-line-1");
  const archiveLine2 = el("archive-line-2");
  const archiveLine3 = el("archive-line-3");
  const dialLockPulse = el("dial-lock-pulse");
  const dialTickSparks = el("dial-tick-sparks");
  const morphLatchBody = el("morph-latch-body");
  const dialWheelGroup = el("dial-wheel-group");
  const dialRotor = el("dial-rotor");
  const morphLatchPin = el("morph-latch-pin");
  const wordmarkRoot = el("svg-wordmark-root");
  const sigL = el("sig-stroke-l");
  const sigO = el("sig-stroke-o");
  const sigCker = el("sig-stroke-cker");
  const sigFlourish = el("sig-flourish");

  const stepButtons = {
    open: document.querySelector("[data-loop-step='open']"),
    pack: document.querySelector("[data-loop-step='pack']"),
    lock: document.querySelector("[data-loop-step='lock']"),
  };
  const stepFills = {
    open: document.querySelector("[data-step-fill='open']"),
    pack: document.querySelector("[data-step-fill='pack']"),
    lock: document.querySelector("[data-step-fill='lock']"),
  };

  const measurePath = (node, fallback) => {
    try {
      const len =
        node && typeof node.getTotalLength === "function"
          ? node.getTotalLength()
          : fallback;
      if (node) node.setAttribute("stroke-dasharray", len.toFixed(2));
      return len || fallback;
    } catch {
      return fallback;
    }
  };

  const sigLengths = {
    l: measurePath(sigL, 62),
    o: measurePath(sigO, 68),
    cker: measurePath(sigCker, 245),
    flourish: measurePath(sigFlourish, 142),
  };
  sigLengths.total = sigLengths.l + sigLengths.o + sigLengths.cker;

  const packingTrails = [
    { node: el("trail-arth"), u0: 0.0, u1: 0.28 },
    { node: el("trail-psyc"), u0: 0.08, u1: 0.36 },
    { node: el("trail-engl"), u0: 0.16, u1: 0.44 },
    { node: el("trail-nb"), u0: 0.28, u1: 0.6 },
    { node: el("trail-bio"), u0: 0.38, u1: 0.72 },
  ].map((item) => ({ ...item, len: measurePath(item.node, 680) }));

  const flyProp = (node, u, u0, u1, sx, sy, cx, cy, rot0, px, py) => {
    if (!node) return 0;
    if (u < u0) {
      node.setAttribute("opacity", "0");
      return 0;
    }
    const t = clamp((u - u0) / (u1 - u0), 0, 1);
    const e = easeOutQuart(t);
    const x = quadBezier(sx, cx, 0, e);
    const y = quadBezier(sy, cy, 0, e);
    const rot = lerp(rot0, 0, easeOutCubic(t));
    const op = clamp(t / 0.14, 0, 1);
    const settle =
      t > 0.86 ? Math.sin(((t - 0.86) / 0.14) * Math.PI) * 0.04 : 0;
    node.setAttribute("opacity", op.toFixed(3));
    node.setAttribute(
      "transform",
      `translate(${x.toFixed(1)},${y.toFixed(1)}) translate(${px},${py}) rotate(${rot.toFixed(2)}) scale(${(1 + settle).toFixed(3)},${(1 - settle).toFixed(3)}) translate(${-px},${-py})`,
    );
    return t;
  };

  let activeBeatKey = "";

  const renderProgress = (p) => {
    if (!svg || !cameraRig) return;
    const accent =
      document.documentElement.getAttribute("data-accent") || "cobalt";
    const pal = BRAND_PALETTES[accent] || BRAND_PALETTES.cobalt;

    const nextBeat = p < 0.25 ? "open" : p < 0.6 ? "pack" : "lock";
    if (nextBeat !== activeBeatKey) {
      activeBeatKey = nextBeat;
      Object.entries(stepButtons).forEach(([key, btn]) => {
        if (!btn) return;
        const active = key === nextBeat;
        btn.classList.toggle("is-active", active);
        if (active) btn.setAttribute("aria-current", "step");
        else btn.removeAttribute("aria-current");
      });
    }

    if (stepFills.open) {
      stepFills.open.style.height = `${(seg(p, 0.0, 0.25) * 100).toFixed(1)}%`;
    }
    if (stepFills.pack) {
      stepFills.pack.style.height = `${(seg(p, 0.25, 0.6) * 100).toFixed(1)}%`;
    }
    if (stepFills.lock) {
      stepFills.lock.style.height = `${(seg(p, 0.6, 0.92) * 100).toFixed(1)}%`;
    }

    const openSwing = easeInOutCubic(seg(p, 0.0, 0.2));
    const closeSwing = easeInOutCubic(seg(p, 0.6, 0.67));
    const doorOpen = p < 0.6 ? lerp(0.24, 1.0, openSwing) : 1.0 - closeSwing;

    const zoomOpen = easeInOutCubic(seg(p, 0.0, 0.22));
    const zoomLock = easeInOutCubic(seg(p, 0.6, 0.69));
    const bloomSettle = easeInOutCubic(seg(p, 0.74, 0.79));

    let camScale = 0.41;
    let camX = 486;
    let camY = 290;
    if (p < 0.6) {
      camScale = lerp(0.41, 0.44, zoomOpen);
      camX = lerp(486, 534, zoomOpen);
      camY = lerp(290, 286, zoomOpen);
    } else if (p < 0.74) {
      camScale = lerp(0.44, 0.35, zoomLock);
      camX = lerp(534, 480, zoomLock);
      camY = lerp(286, 276, zoomLock);
    } else {
      camScale = lerp(0.35, 0.235, bloomSettle);
      camX = 480;
      camY = lerp(276, 210, bloomSettle);
    }
    cameraRig.setAttribute(
      "transform",
      `translate(${camX.toFixed(1)},${camY.toFixed(1)}) scale(${camScale.toFixed(4)}) translate(-512,-512)`,
    );

    if (ambientGlow) {
      const glowOp =
        p < 0.6
          ? lerp(0.85, 0.95, openSwing)
          : lerp(0.95, 0.22, seg(p, 0.6, 0.75));
      ambientGlow.setAttribute("opacity", glowOp.toFixed(3));
    }

    lockerInterior.setAttribute(
      "opacity",
      doorOpen > 0.01 && p < 0.74 ? "1" : "0",
    );
    if (doorOpen <= 0.42) {
      const fr = doorOpen / 0.42;
      const sx = Math.max(0.001, Math.cos(fr * Math.PI * 0.5));
      frontDoorHinge.setAttribute("opacity", "1");
      frontDoorHinge.setAttribute(
        "transform",
        `translate(272,0) scale(${sx.toFixed(4)},1) translate(-272,0)`,
      );
      doorEdgeStrip.setAttribute(
        "opacity",
        (Math.sin(fr * Math.PI) * 0.92).toFixed(3),
      );
      insideDoorHinge.setAttribute("opacity", "0");
    } else {
      const ir = (doorOpen - 0.42) / 0.58;
      const sx = Math.max(0.001, Math.sin(ir * Math.PI * 0.5));
      frontDoorHinge.setAttribute("opacity", "0");
      doorEdgeStrip.setAttribute("opacity", "0");
      insideDoorHinge.setAttribute("opacity", "1");
      insideDoorHinge.setAttribute(
        "transform",
        `translate(272,0) scale(${sx.toFixed(4)},1) translate(-272,0)`,
      );
    }

    if (doorOpen > 0.42 && p >= 0.07) {
      const hpt = seg(p, 0.07, 0.19);
      const hpe = easeOutQuart(hpt);
      const hpx = quadBezier(-260, -120, 0, hpe);
      const hpy = quadBezier(-220, -160, 0, hpe);
      propHeadphones.setAttribute(
        "opacity",
        clamp(hpt / 0.18, 0, 1).toFixed(3),
      );
      propHeadphones.setAttribute(
        "transform",
        `translate(${hpx.toFixed(1)},${hpy.toFixed(1)})`,
      );
      const post = Math.max(0, (p - 0.19) * 18);
      const swing =
        hpt < 1
          ? lerp(-22, 15, hpe)
          : 15 * Math.exp(-post * 1.4) * Math.cos(post * 5.2);
      hpPivot.setAttribute("transform", `rotate(${swing.toFixed(2)} 74 408)`);
    } else {
      propHeadphones.setAttribute("opacity", "0");
    }

    if (doorOpen > 0.42 && p >= 0.12) {
      const nt = seg(p, 0.12, 0.23);
      const ne = easeOutCubic(nt);
      const wave = Math.sin(nt * Math.PI * 2) * 28 * (1 - nt);
      const rot = Math.cos(nt * Math.PI * 2) * 16 * (1 - nt) - 3.5 * ne;
      propSticky.setAttribute("opacity", clamp(nt / 0.18, 0, 1).toFixed(3));
      propSticky.setAttribute(
        "transform",
        `translate(${(lerp(-180, 0, ne) + wave).toFixed(1)},${lerp(-240, 0, ne).toFixed(1)}) translate(74,622) rotate(${rot.toFixed(2)}) translate(-74,-622)`,
      );
    } else {
      propSticky.setAttribute("opacity", "0");
    }

    const uPack = seg(p, 0.24, 0.54);
    const showProps = p >= 0.23 && doorOpen > 0.04;
    propsLayer.setAttribute("opacity", showProps ? "1" : "0");

    if (trailsLayer) {
      const trailFade = 1 - easeInOutCubic(seg(p, 0.55, 0.6));
      trailsLayer.setAttribute(
        "opacity",
        p >= 0.24 && p < 0.6 ? trailFade.toFixed(3) : "0",
      );
      for (const tr of packingTrails) {
        if (!tr.node) continue;
        const tu = seg(uPack, tr.u0, tr.u1);
        const head = easeOutCubic(tu);
        tr.node.setAttribute(
          "stroke-dashoffset",
          (tr.len * (1 - head)).toFixed(1),
        );
        const wake =
          tu <= 0.01 ? 0 : lerp(0.95, 0.72, easeInOutCubic(seg(tu, 0.72, 1.0)));
        tr.node.setAttribute("opacity", wake.toFixed(3));
      }
    }

    if (showProps) {
      flyProp(propArth, uPack, 0.0, 0.26, -500, -40, -210, -140, -22, 413, 602);
      flyProp(propPsyc, uPack, 0.08, 0.34, -480, -110, -190, -180, -18, 414, 558);
      flyProp(propEngl, uPack, 0.16, 0.42, -450, -160, -170, -220, -24, 414, 520);
      flyProp(propThermos, uPack, 0.21, 0.48, -36, -400, -18, -200, 14, 380, 410);
      flyProp(propNb1, uPack, 0.3, 0.58, 470, -60, 200, -150, 22, 572, 602);
      flyProp(propNb2, uPack, 0.38, 0.65, 450, -120, 180, -190, 28, 648, 602);
      const ft = flyProp(
        propBio,
        uPack,
        0.42,
        0.72,
        410,
        -320,
        230,
        -220,
        20,
        608,
        410,
      );
      const fl = Math.sin(ft * Math.PI) * (1 - ft * 0.65);
      propPageA.setAttribute(
        "transform",
        `rotate(${(-15 * fl).toFixed(2)} 600 380) translate(0,${(-16 * fl).toFixed(1)})`,
      );
      propPageB.setAttribute(
        "transform",
        `rotate(${(12 * fl).toFixed(2)} 615 380) translate(0,${(-11 * fl).toFixed(1)})`,
      );
      flyProp(propLaptop, uPack, 0.52, 0.83, 450, 140, 210, -60, -14, 512, 774);
    }

    let recoilSq = 0;
    let recoilTilt = 0;
    let burst = null;
    if (p >= 0.24 && p < 0.74) {
      for (const imp of PACK_IMPACTS) {
        const dt = (uPack - imp.u) * 14;
        if (dt >= 0 && dt < 5) {
          recoilSq += imp.squash * Math.exp(-dt * 1.15) * Math.sin(dt * 3.8);
          recoilTilt += imp.tilt * Math.exp(-dt * 1.25) * Math.sin(dt * 3.1);
        }
        if (dt >= 0 && dt < 0.75) {
          burst = { x: imp.bx, y: imp.by, t: dt / 0.75 };
        }
      }
    }
    const closeDt = (p - 0.67) * 38;
    if (closeDt >= 0 && closeDt < 4.2) {
      const env = Math.exp(-closeDt * 1.5) * Math.sin(closeDt * 4);
      recoilSq += 0.03 * env;
      recoilTilt += -1.0 * env;
    }
    lockerRecoil.setAttribute(
      "transform",
      `translate(512,820) translate(0,${(recoilSq * 88).toFixed(2)}) rotate(${recoilTilt.toFixed(2)}) scale(${(1 + recoilSq).toFixed(4)},${(1 - recoilSq * 1.12).toFixed(4)}) translate(-512,-820)`,
    );
    if (burst && showProps) {
      impactBursts.setAttribute(
        "opacity",
        Math.sin(burst.t * Math.PI).toFixed(3),
      );
      impactBursts.setAttribute(
        "transform",
        `translate(${burst.x},${burst.y}) scale(${lerp(0.6, 1.35, easeOutCubic(burst.t)).toFixed(3)})`,
      );
    } else {
      impactBursts.setAttribute("opacity", "0");
    }

    const dialAppear = easeInOutCubic(seg(p, 0.67, 0.69));
    const dialMorph = easeInOutCubic(seg(p, 0.74, 0.79));
    let dialAngle = 0;
    let sparkOp = 0;
    if (p > 0.69 && p < 0.75) {
      if (p < 0.708) {
        dialAngle = lerp(0, 135, easeInOutCubic(seg(p, 0.69, 0.707)));
      } else if (p < 0.725) {
        dialAngle = lerp(135, -85, easeInOutCubic(seg(p, 0.708, 0.724)));
      } else {
        dialAngle = lerp(-85, 0, easeInOutCubic(seg(p, 0.725, 0.74)));
      }
      for (const pk of [0.707, 0.724, 0.74]) {
        const d = Math.abs(p - pk);
        if (d < 0.009) sparkOp = Math.max(sparkOp, 1 - d / 0.009);
      }
    }
    dialTickSparks.setAttribute("opacity", (sparkOp * (1 - dialMorph)).toFixed(3));

    const pulseT = seg(p, 0.735, 0.765);
    if (pulseT > 0.01 && pulseT < 0.99) {
      dialLockPulse.setAttribute(
        "r",
        lerp(66, 112, easeOutCubic(pulseT)).toFixed(1),
      );
      dialLockPulse.setAttribute(
        "opacity",
        ((1 - easeOutCubic(pulseT)) * 0.75).toFixed(3),
      );
    } else {
      dialLockPulse.setAttribute("opacity", "0");
    }

    const lx = p < 0.67 ? 616 : p < 0.74 ? lerp(616, 578, dialAppear) : lerp(578, 616, dialMorph);
    const ly = p < 0.67 ? 536 : p < 0.74 ? lerp(536, 510, dialAppear) : lerp(510, 536, dialMorph);
    const lw = p < 0.67 ? 56 : p < 0.74 ? lerp(56, 132, dialAppear) : lerp(132, 56, dialMorph);
    const lh = p < 0.67 ? 156 : p < 0.74 ? lerp(156, 132, dialAppear) : lerp(132, 156, dialMorph);
    const lrx = p < 0.67 ? 28 : p < 0.74 ? lerp(28, 66, dialAppear) : lerp(66, 28, dialMorph);
    const lsw = p < 0.67 ? 0 : p < 0.74 ? lerp(0, 6, dialAppear) : lerp(6, 0, clamp(dialMorph * 2.2, 0, 1));
    const pinR = p < 0.67 ? 12 : p < 0.74 ? lerp(12, 22, dialAppear) : lerp(22, 12, dialMorph);

    const wheelOp =
      p >= 0.67 ? dialAppear * (1 - easeInOutCubic(seg(dialMorph, 0, 0.45))) : 0;
    dialWheelGroup.setAttribute("opacity", wheelOp.toFixed(3));
    dialWheelGroup.setAttribute(
      "transform",
      `translate(644,576) scale(${lerp(1, 0.35, clamp(dialMorph * 1.5, 0, 1)).toFixed(3)}) translate(-644,-576)`,
    );
    dialRotor.setAttribute("transform", `rotate(${dialAngle.toFixed(2)} 644 576)`);

    const feetRetract = easeInOutCubic(seg(p, 0.74, 0.78));
    lockerFeet.setAttribute("opacity", (1 - feetRetract).toFixed(3));
    lockerFeet.setAttribute("transform", `translate(0,${(-48 * feetRetract).toFixed(1)})`);
    floorGroup.setAttribute(
      "opacity",
      (1 - easeInOutCubic(seg(p, 0.73, 0.77))).toFixed(3),
    );

    const invertT = easeInOutCubic(seg(p, 0.74, 0.79));
    const bloomRaw = seg(p, 0.74, 0.79);
    const bloomScale =
      bloomRaw > 0 ? lerp(0.36, 1.0, easeOutBack(bloomRaw, 0.65)) : 0.36;
    squircleGroup.setAttribute(
      "opacity",
      easeInOutCubic(seg(p, 0.74, 0.77)).toFixed(3),
    );
    squircleGroup.setAttribute(
      "transform",
      `translate(512,512) scale(${bloomScale.toFixed(4)}) translate(-512,-512)`,
    );

    const bodyFill = mixColor("#182032", "#FFFFFF", invertT);
    lockerShell.setAttribute("fill", bodyFill);
    lockerShell.setAttribute("stroke-opacity", (1 - invertT).toFixed(3));
    doorBody.setAttribute("fill", bodyFill);
    doorBody.setAttribute("stroke-opacity", (1 - invertT).toFixed(3));
    doorBody.setAttribute("fill-opacity", lerp(1, 0.96, invertT).toFixed(3));
    vent1.setAttribute("fill", mixColor("#303d59", pal.detail, invertT));
    vent1.setAttribute("fill-opacity", lerp(1, 0.88, invertT).toFixed(3));
    vent2.setAttribute("fill", mixColor("#27324a", pal.detail, invertT));
    vent2.setAttribute("fill-opacity", lerp(1, 0.62, invertT).toFixed(3));
    vent3.setAttribute("fill", mixColor("#212a3f", pal.detail, invertT));
    vent3.setAttribute("fill-opacity", lerp(1, 0.38, invertT).toFixed(3));
    archiveBox.setAttribute("fill", mixColor("#1e273b", pal.well, invertT));
    archiveLine1.setAttribute("fill", mixColor("#313e5b", pal.detail, invertT));
    archiveLine1.setAttribute("fill-opacity", lerp(1, 0.45, invertT).toFixed(3));
    archiveLine2.setAttribute("fill", mixColor("#29344e", pal.detail, invertT));
    archiveLine2.setAttribute("fill-opacity", lerp(1, 0.3, invertT).toFixed(3));
    archiveLine3.setAttribute("fill", mixColor("#232d44", pal.detail, invertT));
    archiveLine3.setAttribute("fill-opacity", lerp(1, 0.22, invertT).toFixed(3));

    morphLatchBody.setAttribute("x", lx.toFixed(1));
    morphLatchBody.setAttribute("y", ly.toFixed(1));
    morphLatchBody.setAttribute("width", lw.toFixed(1));
    morphLatchBody.setAttribute("height", lh.toFixed(1));
    morphLatchBody.setAttribute("rx", lrx.toFixed(1));
    morphLatchBody.setAttribute("stroke-width", lsw.toFixed(2));
    morphLatchBody.setAttribute("fill", mixColor("#334263", pal.detail, invertT));
    morphLatchPin.setAttribute("r", pinR.toFixed(1));

    const sigDraw = easeOutCubic(seg(p, 0.78, 0.85));
    const flDraw = easeOutCubic(seg(p, 0.82, 0.86));
    wordmarkRoot.setAttribute("opacity", sigDraw > 0.002 ? "1" : "0");
    const drawn = sigDraw * sigLengths.total;
    const pL = clamp(drawn / sigLengths.l, 0, 1);
    const pO = clamp((drawn - sigLengths.l) / sigLengths.o, 0, 1);
    const pCk = clamp(
      (drawn - sigLengths.l - sigLengths.o) / sigLengths.cker,
      0,
      1,
    );
    if (sigL) {
      sigL.setAttribute("stroke-dashoffset", (sigLengths.l * (1 - pL)).toFixed(2));
    }
    if (sigO) {
      sigO.setAttribute("stroke-dashoffset", (sigLengths.o * (1 - pO)).toFixed(2));
    }
    if (sigCker) {
      sigCker.setAttribute(
        "stroke-dashoffset",
        (sigLengths.cker * (1 - pCk)).toFixed(2),
      );
    }
    if (sigFlourish) {
      sigFlourish.setAttribute(
        "stroke-dashoffset",
        (sigLengths.flourish * (1 - flDraw)).toFixed(2),
      );
      sigFlourish.setAttribute("opacity", (0.42 * flDraw).toFixed(3));
    }
  };

  return { svg, renderProgress };
}

function initSelfPlayingLockerLoop(reducedMotionMq) {
  const stageEl = document.getElementById("locker-stage");
  const locker = createLivingLockerController();
  if (!stageEl || !locker.svg) {
    return { repaint: () => {} };
  }

  let reducedMotion = reducedMotionMq.matches;
  let isVisible = true;
  let currentP = reducedMotion ? 0.52 : 0.06;
  let rafId = 0;
  let lastTs = 0;

  const stopLoop = () => {
    if (rafId) {
      window.cancelAnimationFrame(rafId);
      rafId = 0;
    }
    lastTs = 0;
  };

  const tick = (ts) => {
    if (!isVisible || reducedMotion) {
      stopLoop();
      return;
    }
    if (lastTs > 0) {
      const dt = Math.min(64, Math.max(0, ts - lastTs));
      currentP = (currentP + dt / LOOP_DURATION_MS) % 1;
    }
    lastTs = ts;
    locker.renderProgress(currentP);
    rafId = window.requestAnimationFrame(tick);
  };

  const ensureLoopRunning = () => {
    if (isVisible && !reducedMotion && !rafId) {
      lastTs = 0;
      rafId = window.requestAnimationFrame(tick);
    }
  };

  const stepTargets = { open: 0.04, pack: 0.28, lock: 0.64 };
  document.querySelectorAll("[data-loop-step]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const key = btn.getAttribute("data-loop-step");
      currentP = reducedMotion
        ? key === "open"
          ? 0.16
          : key === "pack"
            ? 0.52
            : 0.88
        : (stepTargets[key] ?? 0.28);
      lastTs = 0;
      locker.renderProgress(currentP);
      ensureLoopRunning();
    });
  });

  if (typeof IntersectionObserver !== "undefined") {
    const io = new IntersectionObserver(
      (entries) => {
        const entry = entries[0];
        isVisible = Boolean(entry && entry.isIntersecting);
        if (isVisible) ensureLoopRunning();
        else stopLoop();
      },
      { threshold: 0.08 },
    );
    io.observe(stageEl);
  }

  reducedMotionMq.addEventListener("change", (event) => {
    reducedMotion = event.matches;
    if (reducedMotion) {
      currentP = 0.52;
      stopLoop();
      locker.renderProgress(currentP);
    } else {
      ensureLoopRunning();
    }
  });

  locker.renderProgress(currentP);
  ensureLoopRunning();

  return {
    repaint: () => locker.renderProgress(currentP),
  };
}

function initHeaderAndGathering(reducedMotionMq) {
  const headerEl = document.querySelector("[data-site-header]");
  const stageEl = document.querySelector("[data-gathering-stage]");

  const syncHeaderScroll = () => {
    if (!headerEl) return;
    headerEl.classList.toggle("is-scrolled", (window.scrollY || 0) > 8);
  };

  const animatic = stageEl
    ? initGatheringAnimatic({
        stageEl,
        cards: stageEl.querySelectorAll("[data-folio-index]"),
        captionChaosEl: stageEl.querySelector("[data-caption-chaos]"),
        captionCalmEl: stageEl.querySelector("[data-caption-calm]"),
        sheenEl: stageEl.querySelector("[data-shelf-sheen]"),
        settleEls: document.querySelectorAll("[data-scroll-settle]"),
        getReducedMotion: () => reducedMotionMq.matches,
      })
    : { refresh: () => {}, onScroll: () => {}, destroy: () => {} };

  window.addEventListener(
    "scroll",
    () => {
      syncHeaderScroll();
      animatic.onScroll();
    },
    { passive: true },
  );
  window.addEventListener("resize", () => animatic.refresh(), { passive: true });

  if (document.fonts && document.fonts.ready) {
    document.fonts.ready.then(() => animatic.refresh()).catch(() => {});
  }
  window.addEventListener("load", () => animatic.refresh(), { once: true });
  reducedMotionMq.addEventListener("change", () => animatic.refresh());

  syncHeaderScroll();
  animatic.refresh();

  return { scheduleRefresh: () => animatic.refresh() };
}

function initParticleCanvases() {
  const getAccent = () =>
    document.documentElement.getAttribute("data-accent") || "cobalt";
  const getTheme = () =>
    document.documentElement.getAttribute("data-theme") === "dark"
      ? "dark"
      : "light";

  const handles = [];
  const heroCanvas = document.querySelector("[data-particles='hero']");
  if (heroCanvas) {
    handles.push(
      initParticleField(heroCanvas, {
        variant: "hero",
        getAccent,
        getTheme,
      }),
    );
  }
  const closingCanvas = document.querySelector("[data-particles='closing']");
  if (closingCanvas) {
    handles.push(
      initParticleField(closingCanvas, {
        variant: "closing",
        getAccent,
        getTheme,
      }),
    );
  }

  return {
    refreshPalette: () => {
      handles.forEach((h) => {
        if (h && typeof h.refreshPalette === "function") h.refreshPalette();
      });
    },
  };
}

function setMacInstallCardView(card, view, { focusPanel = false } = {}) {
  if (!card) return;
  const nextView = view === "dmg" ? "dmg" : "terminal";
  card.dataset.macView = nextView;
  const terminalPanel = card.querySelector("[data-mac-panel='terminal']");
  const dmgPanel = card.querySelector("[data-mac-panel='dmg']");
  if (terminalPanel) terminalPanel.hidden = nextView !== "terminal";
  if (dmgPanel) dmgPanel.hidden = nextView !== "dmg";

  if (focusPanel) {
    const activePanel = nextView === "dmg" ? dmgPanel : terminalPanel;
    if (activePanel && typeof activePanel.focus === "function") {
      activePanel.focus({ preventScroll: true });
    }
  }
}

function resetMacInstallCardCopyState(card) {
  if (!card) return;
  const copyBtn = card.querySelector("[data-copy-install-cmd]");
  const copyLabel = card.querySelector("[data-copy-label]");
  const copyHint = card.querySelector("[data-copy-hint]");
  if (copyBtn) {
    if (copyBtn._copyTimer) {
      window.clearTimeout(copyBtn._copyTimer);
      copyBtn._copyTimer = 0;
    }
    if (copyBtn._hintTimer) {
      window.clearTimeout(copyBtn._hintTimer);
      copyBtn._hintTimer = 0;
    }
    copyBtn.classList.remove("is-copied");
  }
  if (copyLabel) copyLabel.textContent = "Copy command";
  if (copyHint) copyHint.hidden = true;
}

function selectElementText(el) {
  if (!el || typeof window === "undefined" || typeof document === "undefined") {
    return;
  }
  try {
    const range = document.createRange();
    range.selectNodeContents(el);
    const sel = window.getSelection();
    if (sel) {
      sel.removeAllRanges();
      sel.addRange(range);
    }
  } catch {
    // Ignore selection errors.
  }
}

function mountMacInstallCards(scheduleRefresh) {
  const template = document.getElementById("mac-install-template");
  if (!template || !("content" in template)) return [];

  const cards = [];
  document.querySelectorAll("[data-mac-install-mount]").forEach((mount) => {
    mount.textContent = "";
    const fragment = template.content.cloneNode(true);
    mount.appendChild(fragment);
    const card = mount.querySelector("[data-mac-install-card]");
    if (!card) return;
    cards.push(card);

    card.querySelectorAll("[data-mac-switch]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const targetView = btn.getAttribute("data-mac-switch");
        setMacInstallCardView(card, targetView, { focusPanel: true });
        if (scheduleRefresh) scheduleRefresh();
      });
    });

    const copyBtn = card.querySelector("[data-copy-install-cmd]");
    const copyLabel = card.querySelector("[data-copy-label]");
    const copyHint = card.querySelector("[data-copy-hint]");
    const cmdCode = card.querySelector("[data-install-command]");

    if (copyBtn && cmdCode) {
      copyBtn.addEventListener("click", async () => {
        const command = String(cmdCode.textContent || "").trim();
        const ok = await copyTextToClipboard(command);
        if (copyBtn._copyTimer) window.clearTimeout(copyBtn._copyTimer);
        if (copyBtn._hintTimer) window.clearTimeout(copyBtn._hintTimer);

        if (ok) {
          copyBtn.classList.add("is-copied");
          if (copyLabel) copyLabel.textContent = "Copied";
          if (copyHint) {
            copyHint.innerHTML =
              'Now press <kbd class="keycap">&#8984;V</kbd> in Terminal, then press <kbd class="keycap">Return</kbd>';
            copyHint.hidden = false;
          }
          copyBtn._copyTimer = window.setTimeout(() => {
            copyBtn.classList.remove("is-copied");
            if (copyLabel) copyLabel.textContent = "Copy command";
            copyBtn._copyTimer = 0;
          }, 5500);
          copyBtn._hintTimer = window.setTimeout(() => {
            if (copyHint) copyHint.hidden = true;
            copyBtn._hintTimer = 0;
          }, 12000);
        } else {
          selectElementText(cmdCode);
          if (copyHint) {
            copyHint.innerHTML =
              'Command selected &mdash; press <kbd class="keycap">&#8984;C</kbd>, then <kbd class="keycap">&#8984;V</kbd> in Terminal';
            copyHint.hidden = false;
          }
        }
        if (scheduleRefresh) scheduleRefresh();
      });
    }
  });

  return cards;
}

function syncMacInstallCards(release, platform, siteRoot) {
  const installScriptUrl = `${siteRoot}install.sh`;
  const installCommand = `curl -fsSL ${installScriptUrl} | sh`;
  const isIntel = platform.arch === "x64";
  const primaryDmgUrl = isIntel
    ? release.assets.macIntel.url
    : release.assets.macArm.url;
  const altDmgUrl = isIntel
    ? release.assets.macArm.url
    : release.assets.macIntel.url;
  const altPrefix = isIntel ? "Using Apple Silicon?" : "Using an Intel Mac?";
  const altLabel = isIntel
    ? "Download Apple Silicon .dmg"
    : "Download Intel .dmg";

  document.querySelectorAll("[data-install-command]").forEach((el) => {
    el.textContent = installCommand;
  });
  document.querySelectorAll("[data-install-script-link]").forEach((el) => {
    el.setAttribute("href", installScriptUrl);
  });
  document.querySelectorAll("[data-mac-dmg-primary]").forEach((el) => {
    el.setAttribute("href", primaryDmgUrl);
  });
  document.querySelectorAll("[data-mac-dmg-alt-prefix]").forEach((el) => {
    el.textContent = altPrefix;
  });
  document.querySelectorAll("[data-mac-dmg-alt]").forEach((el) => {
    el.setAttribute("href", altDmgUrl);
    el.textContent = altLabel;
  });
}

function createMacInstallModal() {
  const backdrop = document.querySelector("[data-mac-modal]");
  const dialog = document.querySelector("[data-mac-modal-dialog]");
  const closeBtn = document.querySelector("[data-mac-modal-close]");
  if (!backdrop || !dialog) {
    return { open: () => {}, close: () => {} };
  }

  let isOpen = false;
  let returnFocusEl = null;
  let savedBodyPaddingRight = "";

  const FOCUSABLE_SELECTOR =
    'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

  const getFocusable = () =>
    Array.from(dialog.querySelectorAll(FOCUSABLE_SELECTOR)).filter(
      (el) => !el.closest("[hidden]") && el.offsetParent !== null,
    );

  const onKeyDown = (event) => {
    if (!isOpen) return;
    if (event.key === "Escape") {
      event.preventDefault();
      close();
      return;
    }
    if (event.key === "Tab") {
      const focusables = getFocusable();
      if (focusables.length === 0) {
        event.preventDefault();
        dialog.focus({ preventScroll: true });
        return;
      }
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement;
      if (event.shiftKey) {
        if (active === first || !dialog.contains(active) || active === dialog) {
          event.preventDefault();
          last.focus();
        }
      } else if (active === last || !dialog.contains(active)) {
        event.preventDefault();
        first.focus();
      }
    }
  };

  const open = (triggerEl) => {
    if (isOpen) return;
    returnFocusEl =
      triggerEl && typeof triggerEl.focus === "function"
        ? triggerEl
        : document.activeElement;

    const modalCard = dialog.querySelector("[data-mac-install-card]");
    if (modalCard) {
      setMacInstallCardView(modalCard, "terminal", { focusPanel: false });
      resetMacInstallCardCopyState(modalCard);
    }

    const scrollbarW =
      window.innerWidth - document.documentElement.clientWidth;
    savedBodyPaddingRight = document.body.style.paddingRight;
    if (scrollbarW > 0) {
      document.body.style.paddingRight = `${scrollbarW}px`;
    }
    document.documentElement.classList.add("modal-open");
    document.body.classList.add("modal-open");
    backdrop.hidden = false;
    isOpen = true;

    document.addEventListener("keydown", onKeyDown);
    window.requestAnimationFrame(() => {
      if (isOpen) dialog.focus({ preventScroll: true });
    });
  };

  const close = () => {
    if (!isOpen) return;
    isOpen = false;
    backdrop.hidden = true;
    document.documentElement.classList.remove("modal-open");
    document.body.classList.remove("modal-open");
    document.body.style.paddingRight = savedBodyPaddingRight;
    document.removeEventListener("keydown", onKeyDown);

    const modalCard = dialog.querySelector("[data-mac-install-card]");
    if (modalCard) resetMacInstallCardCopyState(modalCard);

    if (returnFocusEl && typeof returnFocusEl.focus === "function") {
      returnFocusEl.focus({ preventScroll: true });
    }
    returnFocusEl = null;
  };

  backdrop.addEventListener("click", (event) => {
    if (event.target === backdrop) close();
  });

  if (closeBtn) {
    closeBtn.addEventListener("click", () => close());
  }

  return { open, close };
}

function syncDownloadDom(release, platform, siteRoot) {
  const isMacDesktop = !platform.isMobile && platform.os === "mac";
  let primaryLabel = "Install for Mac";
  let primaryUrl = "#download";
  let actionMode = "mac-modal";

  if (platform.isMobile) {
    primaryLabel = "Send link to your laptop";
    primaryUrl = siteRoot;
    actionMode = "mobile-share";
  } else if (platform.os === "windows") {
    primaryLabel = "Download for Windows";
    primaryUrl = release.assets.winExe.url;
    actionMode = "direct";
  } else if (platform.os === "linux") {
    primaryLabel = "Download for Linux";
    primaryUrl =
      platform.linuxDistro === "debian"
        ? release.assets.linuxDeb.url
        : platform.linuxDistro === "rpm" && release.assets.linuxRpm
          ? release.assets.linuxRpm.url
          : release.assets.linuxAppImage.url;
    actionMode = "direct";
  }

  document.querySelectorAll("[data-primary-download]").forEach((anchor) => {
    anchor.setAttribute("href", primaryUrl);
    anchor.dataset.actionMode = actionMode;
    anchor.dataset.isMobileShare = platform.isMobile ? "1" : "0";
    if (actionMode === "mac-modal") {
      anchor.setAttribute("aria-haspopup", "dialog");
      anchor.setAttribute("aria-controls", "mac-install-modal");
    } else {
      anchor.removeAttribute("aria-haspopup");
      anchor.removeAttribute("aria-controls");
    }
  });
  document.querySelectorAll("[data-primary-download-label]").forEach((span) => {
    span.textContent = primaryLabel;
  });

  document.querySelectorAll("[data-dl-link]").forEach((anchor) => {
    const key = anchor.getAttribute("data-dl-link");
    if (key && release.assets[key] && release.assets[key].url) {
      anchor.setAttribute("href", release.assets[key].url);
    }
  });

  document.querySelectorAll("[data-release-page-link]").forEach((anchor) => {
    anchor.setAttribute("href", release.htmlUrl);
  });

  const closingMacInstall = document.querySelector("[data-closing-mac-install]");
  const closingDirectCta = document.querySelector("[data-closing-direct-cta]");
  const firstOpenGuide = document.querySelector("[data-first-open-guide]");
  if (closingMacInstall) closingMacInstall.hidden = !isMacDesktop;
  if (closingDirectCta) closingDirectCta.hidden = isMacDesktop;
  if (firstOpenGuide) firstOpenGuide.hidden = isMacDesktop;

  const desktopLinks = document.querySelector("[data-desktop-links]");
  const mobileNote = document.querySelector("[data-mobile-download-note]");
  if (desktopLinks) desktopLinks.hidden = platform.isMobile;
  if (mobileNote) mobileNote.hidden = !platform.isMobile;

  syncMacInstallCards(release, platform, siteRoot);
}

function initDownloadsAndGuide(siteRoot, scheduleRefresh) {
  let platform = detectClientPlatform();
  let currentRelease = FALLBACK_RELEASE;
  let guideOs = platform.os === "windows" ? "windows" : "mac";

  mountMacInstallCards(scheduleRefresh);
  const macModal = createMacInstallModal();

  const updateGuideUi = (osKey) => {
    guideOs = osKey === "windows" ? "windows" : "mac";
    document.querySelectorAll("input[name='first-open-os']").forEach((input) => {
      input.checked = input.value === guideOs;
    });
    document.querySelectorAll("[data-guide-panel]").forEach((panel) => {
      const active = panel.getAttribute("data-guide-panel") === guideOs;
      panel.hidden = !active;
      panel.classList.toggle("is-active", active);
    });
    if (scheduleRefresh) scheduleRefresh();
  };

  document.querySelectorAll("input[name='first-open-os']").forEach((input) => {
    input.addEventListener("change", () => {
      if (input.checked) updateGuideUi(input.value);
    });
  });

  const shareFeedbackEls = document.querySelectorAll("[data-share-feedback]");
  document.querySelectorAll("[data-primary-download]").forEach((anchor) => {
    anchor.addEventListener("click", async (event) => {
      const mode = anchor.dataset.actionMode;
      if (mode === "mac-modal") {
        event.preventDefault();
        macModal.open(anchor);
        return;
      }
      if (mode !== "mobile-share") return;
      event.preventDefault();
      if (navigator.share) {
        try {
          await navigator.share({
            title: "Locker",
            text: "Keep every Canvas class offline, for life.",
            url: siteRoot,
          });
          return;
        } catch {
          // Fall back to clipboard copy.
        }
      }
      const ok = await copyTextToClipboard(siteRoot);
      const feedbackMsg = ok
        ? "Link copied. Open it on your Mac, Windows, or Linux laptop."
        : siteRoot;
      const localFeedback =
        anchor.parentElement &&
        anchor.parentElement.querySelector("[data-share-feedback]");
      if (localFeedback) {
        localFeedback.hidden = false;
        localFeedback.textContent = feedbackMsg;
      } else {
        shareFeedbackEls.forEach((el) => {
          el.hidden = false;
          el.textContent = feedbackMsg;
        });
      }
    });
  });

  syncDownloadDom(currentRelease, platform, siteRoot);
  updateGuideUi(guideOs);

  refinePlatformWithHighEntropy(platform).then((refined) => {
    platform = refined;
    syncDownloadDom(currentRelease, platform, siteRoot);
    if (refined.os === "windows") updateGuideUi("windows");
    if (scheduleRefresh) scheduleRefresh();
  });

  resolveLiveRelease().then((liveRelease) => {
    currentRelease = liveRelease;
    syncDownloadDom(currentRelease, platform, siteRoot);
  });
}

function initFeaturesCarousel(reducedMotionMq) {
  const track = document.querySelector("[data-story-track]");
  const prevBtn = document.querySelector("[data-story-prev]");
  const nextBtn = document.querySelector("[data-story-next]");
  if (!track) return;

  const getStepPx = () => {
    const firstCard = track.querySelector(".story-card");
    if (!firstCard) return 376;
    const style = window.getComputedStyle(track);
    const gap = parseFloat(style.columnGap || style.gap || "20") || 20;
    return Math.round(firstCard.getBoundingClientRect().width + gap);
  };

  const syncButtons = () => {
    const maxScroll = Math.max(0, track.scrollWidth - track.clientWidth);
    if (prevBtn) prevBtn.disabled = track.scrollLeft <= 2;
    if (nextBtn) nextBtn.disabled = track.scrollLeft >= maxScroll - 2;
  };

  const glideBy = (direction) => {
    const behavior = reducedMotionMq && reducedMotionMq.matches ? "auto" : "smooth";
    track.scrollBy({ left: direction * getStepPx(), behavior });
  };

  if (prevBtn) prevBtn.addEventListener("click", () => glideBy(-1));
  if (nextBtn) nextBtn.addEventListener("click", () => glideBy(1));

  track.addEventListener("keydown", (event) => {
    if (event.key === "ArrowRight") {
      event.preventDefault();
      glideBy(1);
    } else if (event.key === "ArrowLeft") {
      event.preventDefault();
      glideBy(-1);
    }
  });

  let syncRaf = 0;
  const scheduleSync = () => {
    if (syncRaf) return;
    syncRaf = window.requestAnimationFrame(() => {
      syncRaf = 0;
      syncButtons();
    });
  };

  track.addEventListener("scroll", scheduleSync, { passive: true });
  window.addEventListener("resize", scheduleSync, { passive: true });
  if (typeof ResizeObserver !== "undefined") {
    const ro = new ResizeObserver(scheduleSync);
    ro.observe(track);
  }
  syncButtons();
}

function init() {
  const siteRoot = resolveSiteRootUrl();
  const reducedMotionMq = window.matchMedia("(prefers-reduced-motion: reduce)");
  const lockerLoop = initSelfPlayingLockerLoop(reducedMotionMq);
  const particles = initParticleCanvases();
  const gathering = initHeaderAndGathering(reducedMotionMq);

  initThemeAndAccents(() => {
    lockerLoop.repaint();
    particles.refreshPalette();
  });
  initLiveSearchPalette(gathering.scheduleRefresh);
  initFeaturesCarousel(reducedMotionMq);
  initDownloadsAndGuide(siteRoot, gathering.scheduleRefresh);
  gathering.scheduleRefresh();
}

if (typeof document !== "undefined") {
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init, { once: true });
  } else {
    init();
  }
}
