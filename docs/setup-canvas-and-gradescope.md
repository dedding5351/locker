# Connecting Canvas & Gradescope

Locker connects to **Canvas by Instructure** and **Gradescope** strictly in **read-only mode** (`GET` and `HEAD` requests only). No IT administrator approval or institutional LTI developer key is required.

---

## 1. Connecting Canvas with University SSO (Recommended)

University SSO works with standard campus identity providers — including **Duo**, **Okta**, **Shibboleth / SAML**, **Microsoft Entra ID**, and **Google Workspace SSO** — as well as vanity portal domains (for example, `canvas.northstate.edu` redirecting to `northstate.instructure.com`).

1. Open Locker and advance to **Connect Canvas** (or go to **Settings → Accounts → Add Canvas Account**).
2. Stay on the **Sign in with School (SSO)** tab.
3. Enter your school's Canvas domain (for example, `canvas.your-university.edu` or `school.instructure.com`).
4. Click **Open School Login**.
5. Complete your university's normal login and MFA prompt inside Locker's isolated incognito login window.
6. Once you land back on your Canvas dashboard, Locker automatically captures the Canvas session cookies (`canvas_session`, `_legacy_normandy_session`, or `log_session_id`), verifies your identity via `GET /api/v1/users/self`, stores the encrypted cookies locally, and closes the login window.

> **Privacy note:** Locker never sees or stores your university password or MFA code. The login window runs in an isolated incognito context and is immediately closed after session cookies are verified.

---

## 2. Connecting Canvas with a Personal Access Token (PAT)

If your institution enables self-service Canvas API tokens and you prefer a longer-lived credential without periodic SSO re-authentication, you can connect using a Personal Access Token:

1. Sign in to Canvas in your regular web browser.
2. In the left navigation bar, click **Account** → **Settings**.
3. Scroll down to **Approved Integrations** and click **+ New Access Token**.
4. Enter a **Purpose** (for example, `Locker Desktop Archive`) and set an optional **Expires** date, then click **Generate Token**.
5. Copy the generated token immediately (Canvas displays it only once).
6. In Locker, switch to the **Access Token (PAT)** tab, enter your school's Canvas domain, paste the token, and click **Verify & Connect**.

> **Note:** Some universities disable the **+ New Access Token** button for student accounts. If you do not see it under **Approved Integrations**, use **Sign in with School (SSO)** above — it works identically with full course archival.

---

## 3. Multi-Account Canvas Setup

If you have Canvas accounts at more than one institution (for example, undergraduate and graduate schools, or a visiting term), Locker supports archiving multiple schools in the same vault:

1. Open **Settings → Accounts**.
2. Click **Add Canvas Account** and connect your second school via SSO or PAT.
3. Optional: In **Settings → Vault & Layout**, include the `{institution}` token in a custom folder layout (for example, `{institution}/{term}/{course_code} - {course_name}/{category}`) so courses from different universities stay grouped cleanly by school.
4. Click **Reorganize Vault** to apply the updated folder structure atomically without re-downloading existing files.

Each institution's credentials are stored and validated independently, and removing an account deletes its credentials cleanly without affecting your other institutions.

---

## 4. Connecting Gradescope (Read-Only)

Locker includes an optional read-only **Gradescope** connector that archives your submitted PDFs, graded annotated PDFs, rubric breakdowns, regrade history, and programming autograder outputs alongside your Canvas courses in **My Work** and full-text search.

### Sign In

1. Open **Settings → Integrations → Gradescope** (or click the Gradescope companion strip on a Course Overview page).
2. Click **Sign in to Gradescope**.
3. Sign in inside Locker's isolated login window using either your **Gradescope email/password** or **School Credentials** (institutional SSO).
4. Locker captures the `_gradescope_session` and `signed_token` cookies, verifies `GET /account`, encrypts them locally, and closes the login window.

### Course & Assignment Matching

- Locker automatically suggests matches between your Gradescope courses and archived Canvas courses using course code, title, and term similarity.
- Review and confirm (or adjust) course links in **Settings → Integrations → Gradescope**.
- During sync, Gradescope assignments are matched to Canvas assignments (and unmatched Gradescope assignments are still preserved cleanly inside your course archive and **My Work** view).
- To be a respectful client, Locker paces Gradescope requests sequentially at **450–700 ms** with jitter and strips Gradescope cookies before downloading files from S3 pre-signed URLs.

---

## 5. Troubleshooting

### "Files tab returned HTTP 403 Forbidden" on a course

Many instructors hide the Canvas **Files** navigation tab from students, which causes Canvas's `/api/v1/courses/:id/files` endpoint to return `403 Forbidden`.

- **What Locker does automatically:** Locker detects the `403` and switches to HTML-embedded file recovery — scanning your course's Syllabus, Modules, Pages, Assignments, Announcements, and Discussions for Canvas file links (including temporary `verifier` tokens) and downloading every accessible attachment automatically.
- **What you see:** The Sync Drawer records a brief informational note explaining that Files-tab enumeration was restricted and embedded files were recovered instead.

### "Session expired" badge on a Canvas or Gradescope account

University SSO sessions typically expire after several hours to a few weeks depending on campus IT policy.

- Click **Reconnect** on the account card in **Settings → Accounts** (or **Integrations** for Gradescope) to re-run the quick SSO login flow.
- Your existing local vault, index, and unchanged files remain intact — the next sync resumes incrementally using ETags and cached timestamps.

### Gradescope pauses with a Cloudflare / anti-bot warning

Gradescope occasionally presents a Cloudflare challenge to desktop clients. Locker **never** attempts to bypass CAPTCHAs or anti-bot challenges; it pauses cleanly and notifies you. Re-open the Gradescope login window to refresh your session and retry later.

### Linux: Credential store unavailable on first sign-in

Release builds on Linux store the encryption master key in your desktop's **FreeDesktop Secret Service** (`gnome-keyring` or `kwallet`). If you run a minimal window manager (such as Sway, i3, or Hyprland), make sure `gnome-keyring-daemon` (or `kwalletd`) is installed, started with your session, and unlocked. See the Linux setup notes in the [README](../README.md#linux-ubuntu-debian-fedora-arch).
