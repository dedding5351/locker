# Exporting Courses to Gemini Notebook

Locker includes a pure-Rust **Gemini Notebook Smart Bundler** that packages any archived course — or specific modules — into cleanly structured, citation-friendly study sources ready for [Google Gemini Notebook / NotebookLM](https://notebook.google.com).

---

## 1. Dual Delivery Modes

Locker supports two delivery paths so the feature works reliably for every student, contributor, and fork:

| Mode | Auth Required | Account Compatibility | Incremental Delta Tracking | Best For |
| :--- | :--- | :--- | :--- | :--- |
| **Local Notebook Pack** | None (100% offline) | All accounts (`.edu`, Workspace, `@gmail.com`, or any AI tool) | Yes (tracks SHA-256 deltas in SQLite) | Source builds, forks, school `.edu` / Google Workspace accounts, drag-and-drop workflows |
| **Direct Google Upload** | Google Desktop OAuth 2.0 + PKCE | Personal `@gmail.com` accounts | Yes (uploads only new/changed items, supports scope expansion & remote rename) | 1-click upload straight into `notebook.google.com` |

### Local Notebook Pack (Works Immediately on Day 1)

Choosing **Export Local Pack** writes a flat, drag-and-drop folder (zero nested subdirectories) containing:

- Optimized study sources staying within your selected Gemini plan source cap (Markdown digests, converted Office/spreadsheet tables, and optionally merged module PDFs).
- `YouTube & Web Links.md` (when public video/web reading links are included).
- `README-UPLOAD.txt` summarizing what was bundled and how to drag-and-drop the files into `notebook.google.com`.

Click **Reveal Folder** after export to open the generated pack directly in your OS file manager.

### Direct Google Upload (Personal `@gmail.com` Accounts)

Direct upload connects via system-browser **Google Desktop OAuth 2.0 with PKCE (`S256`)** and a localhost loopback callback, requesting only `https://www.googleapis.com/auth/notebook`, `openid`, and `email`.

**Important Google API requirements:**

- **Personal `@gmail.com` accounts only:** Google's preview `notebook.googleapis.com/v1` API currently rejects Google Workspace and institutional `.edu` accounts (`WORKSPACE_ACCOUNT_NOT_SUPPORTED`). For school accounts, use **Local Notebook Pack**.
- **One-time initialization:** Sign in to [https://notebook.google.com](https://notebook.google.com) in your browser at least once before connecting, or Google may return `NOTEBOOK_ACCOUNT_UNINITIALIZED` (`404`).
- **Write pacing:** Locker spaces successive source uploads (`>= 3.1 s`, under 20 requests/min) with automatic `429 RESOURCE_EXHAUSTED` retry backoff honoring Google's `RetryInfo` / `Retry-After` headers.

---

## 2. The 5-Bucket Content Recipe & 3-Tier Smart Bundler

Open **Export to Gemini Notebook** from any course's **Overview** tab or **Notebooks** menu to customize:

### Scope

- **Full Course:** Entire archived course.
- **Selected Modules:** Pick specific weeks or units (for example, Midterm 1 modules only).
- **Custom Selection:** Fine-tune individual included/excluded items.

### 5-Bucket Content Recipe

| Bucket | Default | What It Includes |
| :--- | :---: | :--- |
| **Course materials** | On | Syllabus, Canvas pages, lecture slides/PDFs, readings, and harvested web articles |
| **Assignments & rubrics** | On | Assignment prompts, problem statements, and grading rubrics |
| **Class Q&A** | High-signal | Announcements and discussion threads (`High-signal` instructor/key posts, `All`, or `Off`) |
| **My work** | Off | Your own submissions, Gradescope graded/annotated PDFs, and feedback (prefixed with a clear student-work framing banner) |
| **Code & notebooks** | Off | Scripts, source files, and converted Jupyter `.ipynb` notebooks |

### Plan Tier Source Caps

Select your Gemini plan tier in **Settings → Gemini Notebook** (or directly in the export modal) so Locker optimizes bundling to fit cleanly under your limit:

| Gemini Plan Tier | Source Cap per Notebook |
| :--- | :---: |
| **Free** | `50` sources |
| **Plus** | `100` sources |
| **Pro** | `300` sources |
| **Ultra** | `500` sources |

### Deterministic 3-Tier Bundling Escalation

Before uploading or exporting a single byte, Locker computes an exact preview plan:

1. **Tier 0 — Optimal Citation Mode:** Keeps PDFs, PPTX, and DOCX files standalone alongside module-scoped Markdown digests so citations point cleanly to individual lectures.
2. **Tier 1 — Compacted Text Mode:** If Tier 0 exceeds your plan's source cap, Locker consolidates syllabus + module pages and merges small `.csv`/`.xlsx` tables (`< 200 KiB`) into `Course Data & Tables.md`.
3. **Tier 2 — Heavy PDF Overflow:** If a PDF-heavy course still exceeds your source cap, Locker previews both overflow strategies and lets you choose:
   - **Merge PDFs by module:** Pure-Rust `lopdf` merging into bounded module bundles.
   - **Split into 2 notebooks:** Automatically balances modules across two cohesive notebooks (for example, Part 1 & Part 2).

---

## 3. Incremental Append, Scope Expansion & Remote Rename

Every exported source constituent is recorded with its deterministic SHA-256 content hash in SQLite (`gemini_notebook_items`):

- **Incremental Append:** After syncing new Canvas lectures or readings mid-semester, click **Sync New Items** on an existing course notebook. Locker computes the exact delta and uploads only brand-new items (plus optional re-upload for modified files).
- **Scope Expansion:** Need to widen a Midterm 1 notebook to cover the whole semester or toggle on **Class Q&A** / **My work**? Use **Expand Scope** on the existing notebook — Locker preserves already-exported items and appends only the newly added scope.
- **Remote Rename:** Renaming a notebook in Locker updates the local record and sends `PATCH /v1/{parent}?updateMask=displayName` when connected to Google (gracefully keeping the local rename if offline or using Local Pack).

---

## 4. Bring-Your-Own (BYO) Google Cloud Desktop OAuth Setup

Because open-source source builds do not embed private Google OAuth client credentials in git, you can supply your own Google Cloud Desktop OAuth client directly in Settings (encrypted in your OS credential store).

### Step-by-Step Setup

1. Open [Google Cloud Console](https://console.cloud.google.com/) using your personal `@gmail.com` account and create (or select) a project.
2. Enable the **Notebook API** (`notebook.googleapis.com`) for the project if available under **APIs & Services → Library**.
3. Configure **Google Auth Platform / OAuth consent screen**:
   - Choose **External** user type.
   - Add your personal `@gmail.com` address under **Test users** (keeps the app in personal Testing mode without needing public verification).
   - Under **Data Access / Scopes**, add:
     - `https://www.googleapis.com/auth/notebook`
     - `openid`
     - `email`
4. Go to **APIs & Services → Credentials → + Create Credentials → OAuth client ID**:
   - Select **Application type: Desktop app**.
   - Name it (for example, `Locker Local Desktop`) and click **Create**.
5. Copy the generated **Client ID** and **Client Secret**.
6. In Locker, open **Settings → Gemini Notebook → Advanced: Custom OAuth Client**, paste your **Client ID** and **Client Secret**, and save.
7. **Leave "Quota Project ID" blank:** By default, Locker intentionally omits the `x-goog-user-project` HTTP header on `notebook.googleapis.com/v1` requests. Setting a Quota Project ID unnecessarily can cause Google's preview Notebook API to reject requests with permission/billing errors. Only enter a Quota Project ID if you explicitly know your Google Cloud project requires `x-goog-user-project`.
8. Click **Connect Google Account** and approve access in your browser.

---

## 5. Maintainer Notes: Official Releases & Google Scope Verification

Locker follows the open-source `rclone` credential resolution pattern (`src-tauri/src/notebook/oauth.rs`):

1. **BYO Custom OAuth Client** stored in the user's encrypted credential store always takes precedence.
2. **Compile-time build secrets** (`LOCKER_GOOGLE_OAUTH_CLIENT_ID` and `LOCKER_GOOGLE_OAUTH_CLIENT_SECRET`, passed optionally by `.github/workflows/release.yml`) enable 1-click Google OAuth out of the box on official releases once configured.
3. **Unconfigured fallback:** When neither is set (including `v0.1.0` releases before Google verification completes, and all local source builds), **Local Notebook Pack** and **BYO OAuth** remain 100% functional.

### Enabling 1-Click OAuth on Official Releases

- `https://www.googleapis.com/auth/notebook` is classified by Google as a **Sensitive scope** (not Restricted, so no third-party CASA audit is required, but Google OAuth App Verification is required to lift the 100-test-user cap and remove the unverified-app browser warning).
- Once Google Sensitive Scope Verification is approved for the official Desktop OAuth client, add `LOCKER_GOOGLE_OAUTH_CLIENT_ID` and `LOCKER_GOOGLE_OAUTH_CLIENT_SECRET` as GitHub Actions repository secrets — subsequent tagged releases will automatically enable 1-click Google OAuth with zero code changes.
- **Never commit OAuth client secrets to the repository.**
