import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CourseHub } from "../components/course/CourseHub";
import { ModulesTab } from "../components/course/ModulesTab";
import { MyWorkTab } from "../components/course/MyWorkTab";
import { PostThreadViewer } from "../components/course/PostThreadViewer";
import { ExternalCourseMappingDialog } from "../components/accounts/ExternalCourseMappingDialog";
import { AssignmentSubmissionSplit } from "../components/my-work/AssignmentSubmissionSplit";
import { ExternalSubmissionCard } from "../components/my-work/ExternalSubmissionCard";
import { GlobalMyWorkView } from "../components/my-work/GlobalMyWorkView";
import { ExternalBookmarkCard } from "../components/readers/ExternalBookmarkCard";
import { ReferencedReadingsTray } from "../components/readers/ReferencedReadingsTray";
import { SettingsView } from "../components/settings/SettingsView";
import { demoProvider } from "../lib/demo-provider";
import { getAssignmentSourceBadges } from "../lib/external-platforms";
import { ipc } from "../lib/ipc";
import {
  IPC_COMMANDS,
  type AssignmentDetail,
  type AssignmentWithSubmissionSummary,
  type ExternalSubmissionDto,
  type GlobalSubmissionEntry,
  type LinkedResourceSummary,
  type ModuleWithItems,
  type PostDetail,
} from "../lib/types";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

describe("External Platforms & Connectors Frontend (Phases 1–5)", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("exposes exact canonical snake_case IPC command names for Phase 1–5", () => {
    expect(IPC_COMMANDS.LIBRARY_ATTACH_LOCAL_SUBMISSION).toBe(
      "library_attach_local_submission",
    );
    expect(IPC_COMMANDS.CONNECTOR_LIST_ACCOUNTS).toBe(
      "connector_list_accounts",
    );
    expect(IPC_COMMANDS.CONNECTOR_CONNECT_GRADESCOPE_WEBVIEW).toBe(
      "connector_connect_gradescope_webview",
    );
    expect(IPC_COMMANDS.CONNECTOR_DISCONNECT).toBe("connector_disconnect");
    expect(IPC_COMMANDS.CONNECTOR_REMOVE_ACCOUNT).toBe(
      "connector_remove_account",
    );
    expect(IPC_COMMANDS.CONNECTOR_FETCH_REMOTE_COURSES).toBe(
      "connector_fetch_remote_courses",
    );
    expect(IPC_COMMANDS.CONNECTOR_LINK_COURSE).toBe("connector_link_course");
    expect(IPC_COMMANDS.CONNECTOR_LINK_SUBMISSION).toBe(
      "connector_link_submission",
    );
    expect(IPC_COMMANDS.CONNECTOR_LIST_EXTERNAL_SUBMISSIONS).toBe(
      "connector_list_external_submissions",
    );
    expect(IPC_COMMANDS.CONNECTOR_SYNC_START).toBe("connector_sync_start");
    expect(IPC_COMMANDS.CONNECTOR_SYNC_GET_STATUS).toBe(
      "connector_sync_get_status",
    );
    expect(IPC_COMMANDS.CONNECTOR_SYNC_CANCEL).toBe("connector_sync_cancel");
    expect(IPC_COMMANDS.CONNECTOR_DIAGNOSE_GRADESCOPE_SUBMISSION).toBe(
      "connector_diagnose_gradescope_submission",
    );
  });

  it("connects Gradescope in Settings, maps & syncs courses, disconnects/removes, omits unverified platform connectors, and toggles 2-hop course-site PDF harvesting", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<SettingsView />);

    // 1. Toggle 2-hop course website PDF harvesting in Sync & Readings tab
    await user.click(
      await screen.findByRole("tab", { name: "Sync & Readings" }),
    );
    const twoHopSwitch = screen.getByRole("switch", {
      name: /Harvest linked course website PDFs \(2-hop\)/i,
    });
    expect(twoHopSwitch).toHaveAttribute("aria-checked", "true");
    await user.click(twoHopSwitch);
    await waitFor(() => {
      expect(demoProvider.vaultGetSettings().harvestCourseSitePdfs).toBe(false);
    });

    // Switch to Integrations tab for External Platforms
    await user.click(screen.getByRole("tab", { name: "Integrations" }));
    const extSection = await screen.findByTestId("external-platforms-section");
    expect(
      within(extSection).getByText("Connected External Platforms"),
    ).toBeInTheDocument();

    // 2. Connect Gradescope via WebView SSO -> opens Course Mapping dialog
    await user.click(
      within(extSection).getByRole("button", {
        name: /Sign in to Gradescope \(WebView SSO\)/i,
      }),
    );

    const mappingDialog = await screen.findByTestId(
      "external-course-mapping-dialog",
    );
    expect(
      within(mappingDialog).getByText(/Map & Sync Gradescope Courses/i),
    ).toBeInTheDocument();
    expect(
      await within(mappingDialog).findByText("Intro to Systems"),
    ).toBeInTheDocument();
    expect(within(mappingDialog).getByText("Exact match")).toBeInTheDocument();
    expect(
      within(mappingDialog).getByText(
        /You can sync standalone courses now — they'll auto-link into Canvas as soon as you add that course/i,
      ),
    ).toBeInTheDocument();

    // No horizontal overflow or implicit grid expansion inside the course mapping dialog/list
    expect(mappingDialog.className).toContain("grid-cols-1");
    expect(mappingDialog.className).toContain("overflow-hidden");
    const mappingList = within(mappingDialog).getByTestId(
      "external-course-mapping-list",
    );
    expect(mappingList.className).toContain("overflow-x-hidden");

    // Override a course link mapping manually via Radix Select
    const mathTrigger = within(mappingDialog).getByRole("combobox", {
      name: "Canvas course for Linear Algebra & Proofs",
    });
    await user.click(mathTrigger);
    await user.click(
      await screen.findByRole("option", {
        name: /PHIL 204 · Epistemology & Ethics/i,
      }),
    );
    await waitFor(() => {
      expect(mathTrigger).toHaveTextContent(/PHIL 204/i);
    });

    // Clicking Sync Now launches background sync and IMMEDIATELY closes the modal without blocking
    await user.click(
      within(mappingDialog).getByRole("button", { name: /Sync Now/i }),
    );
    await waitFor(() => {
      expect(
        screen.queryByTestId("external-course-mapping-dialog"),
      ).not.toBeInTheDocument();
    });
    expect(useUiStore.getState().toast?.text).toMatch(
      /Syncing Gradescope in the background — track progress in Sync Center/i,
    );
    await waitFor(() => {
      expect(
        demoProvider.libraryGetAssignmentDetail(1003).externalSubmissions
          ?.length,
      ).toBe(1);
    });

    // Only Gradescope connector is exposed (no GitHub or Ed Discussion connect tabs)
    expect(
      within(extSection).queryByRole("tab", { name: /GitHub/i }),
    ).not.toBeInTheDocument();
    expect(
      within(extSection).queryByRole("tab", { name: /Ed Discussion/i }),
    ).not.toBeInTheDocument();
    expect(
      within(extSection).queryByTestId("connect-panel-github"),
    ).not.toBeInTheDocument();
    expect(
      within(extSection).queryByTestId("connect-panel-ed"),
    ).not.toBeInTheDocument();

    // 3. Disconnect and Remove Gradescope cleanly
    await user.click(
      within(extSection).getByRole("button", { name: "Disconnect Gradescope" }),
    );
    expect(
      await within(extSection).findByText("Disconnected"),
    ).toBeInTheDocument();

    await user.click(
      within(extSection).getByRole("button", {
        name: "Remove Gradescope",
      }),
    );
    const removeDialog = await screen.findByRole("dialog");
    expect(
      within(removeDialog).getByText(/Remove Gradescope\?/i),
    ).toBeInTheDocument();
    await user.click(
      within(removeDialog).getByRole("button", { name: "Remove Account" }),
    );
    await waitFor(() => {
      expect(
        within(extSection).queryByText("Disconnected"),
      ).not.toBeInTheDocument();
    });
  });

  it("renders External Platforms Detected strip in Course Overview with Gradescope inline, non-connectable portals in menu, and jumps to Settings", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<CourseHub courseId={101} />);

    const strip = await screen.findByTestId(
      "external-platforms-detected-strip",
    );
    expect(within(strip).getByText("Gradescope")).toBeInTheDocument();
    expect(
      within(strip).queryByTestId("detected-tool-chip-ed_discussion"),
    ).not.toBeInTheDocument();
    expect(
      within(strip).queryByTestId("detected-tool-chip-github"),
    ).not.toBeInTheDocument();

    // Ed Discussion and GitHub Starter Repos are collapsed into the launch-only portals menu
    await user.click(within(strip).getByTestId("course-portals-menu-trigger"));
    const portalsMenu = await screen.findByTestId("course-portals-menu");
    expect(within(portalsMenu).getByText("Ed Discussion")).toBeInTheDocument();
    expect(
      within(portalsMenu).getByText("GitHub Starter Repos"),
    ).toBeInTheDocument();

    await user.click(
      within(strip).getByRole("button", { name: /Connect Platforms/i }),
    );
    expect(useUiStore.getState().activeView).toBe("settings");
    expect(useUiStore.getState().activeSettingsTab).toBe("integrations");
  });

  it("displays crisp source/platform pills and letter-grade badges (when score == null) in MyWorkTab", async () => {
    const assignments: AssignmentWithSubmissionSummary[] = [
      {
        id: 501,
        courseId: 101,
        name: "HW 1 — Proofs on Gradescope",
        htmlUrl: "https://canvas.demo.edu/courses/101/assignments/501",
        dueAt: "2025-10-05T23:59:00Z",
        pointsPossible: 100,
        submissionTypes: ["external_tool"],
        updatedAt: null,
        localMdPath: null,
        submissionId: 8001,
        workflowState: "graded",
        submissionType: "external_tool",
        submittedAt: "2025-10-05T20:00:00Z",
        score: null,
        grade: "A-",
        late: false,
        missing: false,
        attachmentNames: [],
        commentsCount: 0,
        externalPlatform: "gradescope",
        externalToolUrl: "https://www.gradescope.com/courses/45101",
        externalSubmissionCount: 1,
      },
      {
        id: 502,
        courseId: 101,
        name: "Midterm Check (New Quiz)",
        htmlUrl: null,
        dueAt: null,
        pointsPossible: 20,
        submissionTypes: ["external_tool"],
        updatedAt: null,
        localMdPath: null,
        submissionId: 8002,
        workflowState: "graded",
        submissionType: "external_tool",
        submittedAt: null,
        score: 18,
        grade: null,
        late: false,
        missing: false,
        attachmentNames: [],
        commentsCount: 0,
        externalPlatform: "new_quizzes",
        isQuizLti: true,
      },
      {
        id: 503,
        courseId: 101,
        name: "Syllabus Classic Quiz",
        htmlUrl: null,
        dueAt: null,
        pointsPossible: 10,
        submissionTypes: ["online_quiz"],
        updatedAt: null,
        localMdPath: null,
        submissionId: 8003,
        workflowState: "graded",
        submissionType: "online_quiz",
        submittedAt: null,
        score: null,
        grade: "Complete",
        late: false,
        missing: false,
        attachmentNames: [],
        commentsCount: 0,
      },
      {
        id: 504,
        courseId: 101,
        name: "In-Class Midterm Exam",
        htmlUrl: null,
        dueAt: null,
        pointsPossible: 100,
        submissionTypes: ["on_paper"],
        updatedAt: null,
        localMdPath: null,
        submissionId: 8004,
        workflowState: "graded",
        submissionType: "on_paper",
        submittedAt: null,
        score: 91,
        grade: "A",
        late: false,
        missing: false,
        attachmentNames: [],
        commentsCount: 0,
      },
      {
        id: 505,
        courseId: 101,
        name: "Case Study Folder (Drive)",
        htmlUrl: null,
        dueAt: null,
        pointsPossible: 50,
        submissionTypes: ["online_url"],
        updatedAt: null,
        localMdPath: null,
        submissionId: 8005,
        workflowState: "submitted",
        submissionType: "online_url",
        submittedAt: null,
        score: null,
        grade: null,
        late: false,
        missing: false,
        attachmentNames: [],
        commentsCount: 0,
        externalPlatform: "google_drive",
      },
    ];

    vi.spyOn(ipc, "libraryGetCourseAssignments").mockResolvedValue(assignments);
    renderWithQueryClient(<MyWorkTab courseId={101} />);

    const list = await screen.findByTestId("course-my-work-list");
    expect(within(list).getByText("Gradescope")).toBeInTheDocument();
    expect(within(list).getByText("New Quiz")).toBeInTheDocument();
    expect(within(list).getByText("Classic Quiz")).toBeInTheDocument();
    expect(within(list).getByText("On Paper")).toBeInTheDocument();
    expect(within(list).getByText("Google Drive")).toBeInTheDocument();
    // Letter / Complete grades render even when numeric score is null
    expect(within(list).getByText("A-")).toBeInTheDocument();
    expect(within(list).getByText("Complete")).toBeInTheDocument();
  });

  it("filters GlobalMyWorkView by External Tool, Quizzes, On Paper / Grade-Only, and Has Local Files and renders letter grades", async () => {
    const user = userEvent.setup();
    const entries: GlobalSubmissionEntry[] = [
      {
        submissionId: 1,
        assignmentId: 601,
        assignmentName: "Gradescope HW 2",
        courseId: 101,
        courseCode: "CS 101",
        courseName: "Intro to Systems",
        termName: "2025 Fall",
        dueAt: null,
        submittedAt: "2025-10-10T10:00:00Z",
        workflowState: "graded",
        submissionType: "external_tool",
        submissionTypes: ["external_tool"],
        submittedUrl: null,
        score: null,
        pointsPossible: 100,
        grade: "A+",
        late: false,
        missing: false,
        attachments: [],
        commentsCount: 0,
        externalPlatform: "gradescope",
        externalSubmissionCount: 1,
      },
      {
        submissionId: 2,
        assignmentId: 602,
        assignmentName: "Week 3 Reading Quiz",
        courseId: 101,
        courseCode: "CS 101",
        courseName: "Intro to Systems",
        termName: "2025 Fall",
        dueAt: null,
        submittedAt: "2025-10-11T10:00:00Z",
        workflowState: "graded",
        submissionType: "online_quiz",
        submissionTypes: ["online_quiz"],
        submittedUrl: null,
        score: 10,
        pointsPossible: 10,
        grade: null,
        late: false,
        missing: false,
        attachments: [],
        commentsCount: 0,
      },
      {
        submissionId: 3,
        assignmentId: 603,
        assignmentName: "Written Final Exam",
        courseId: 240,
        courseCode: "MATH 240",
        courseName: "Linear Algebra",
        termName: "2025 Spring",
        dueAt: null,
        submittedAt: null,
        workflowState: "graded",
        submissionType: "on_paper",
        submissionTypes: ["on_paper"],
        submittedUrl: null,
        score: null,
        pointsPossible: 100,
        grade: "Pass",
        late: false,
        missing: false,
        attachments: [],
        commentsCount: 0,
      },
    ];

    vi.spyOn(ipc, "libraryGetGlobalMyWork").mockResolvedValue(entries);
    renderWithQueryClient(<GlobalMyWorkView />);

    expect(await screen.findByText("Gradescope HW 2")).toBeInTheDocument();
    expect(screen.getByText("A+")).toBeInTheDocument();
    expect(screen.getByText("Pass")).toBeInTheDocument();
    expect(screen.getByText("Gradescope")).toBeInTheDocument();
    expect(screen.getByText("Classic Quiz")).toBeInTheDocument();
    expect(screen.getByText("On Paper")).toBeInTheDocument();

    const typeSelect = screen.getByLabelText("Filter by submission type");

    await user.selectOptions(typeSelect, "external_tool");
    expect(screen.getByText("Gradescope HW 2")).toBeInTheDocument();
    expect(screen.queryByText("Week 3 Reading Quiz")).not.toBeInTheDocument();

    await user.selectOptions(typeSelect, "quizzes");
    expect(screen.getByText("Week 3 Reading Quiz")).toBeInTheDocument();
    expect(screen.queryByText("Gradescope HW 2")).not.toBeInTheDocument();

    await user.selectOptions(typeSelect, "on_paper");
    expect(screen.getByText("Written Final Exam")).toBeInTheDocument();
    expect(screen.queryByText("Week 3 Reading Quiz")).not.toBeInTheDocument();

    await user.selectOptions(typeSelect, "has_local_files");
    expect(screen.getByText("Gradescope HW 2")).toBeInTheDocument();
    expect(screen.queryByText("Written Final Exam")).not.toBeInTheDocument();
  });

  it("renders helpful external/empty state card with Attach Local Submission… and attaches local work cleanly", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<AssignmentSubmissionSplit assignmentId={1003} />);

    const card = await screen.findByTestId("external-empty-submission-card");
    expect(
      within(card).getByRole("button", { name: /Attach Local Submission/i }),
    ).toBeInTheDocument();

    await user.click(
      within(card).getByRole("button", { name: /Attach Local Submission/i }),
    );

    const extList = await screen.findByTestId("external-submissions-list");
    expect(within(extList).getByText("Attached Locally")).toBeInTheDocument();
    // Manual local PDF auto-previews inline AND appears in Archived Files
    const inlinePreview = within(extList).getByTestId(
      "inline-pdf-preview-section",
    );
    expect(
      within(inlinePreview).getByRole("heading", {
        name: "cache-conscious-algorithms.pdf",
      }),
    ).toBeInTheDocument();
    expect(
      within(extList).getAllByText("cache-conscious-algorithms.pdf").length,
    ).toBeGreaterThanOrEqual(2);
  });

  it("renders Gradescope Graded/Original PDF toggle, Rubric Breakdown, Autograder Tests accordion, Regrade Requests, code files, and Submission Comment Attachments", async () => {
    const user = userEvent.setup();

    const richAssignment: AssignmentDetail = {
      id: 7001,
      courseId: 101,
      courseCode: "CS 4510",
      courseName: "Automata & Complexity",
      name: "HW 3 — Turing Machines & Reductions",
      htmlUrl: "https://canvas.demo.edu/courses/101/assignments/7001",
      dueAt: "2025-10-15T23:59:00Z",
      pointsPossible: 100,
      submissionTypes: ["external_tool"],
      updatedAt: null,
      localMdPath: null,
      snapshotPath: null,
      snapshotAssetUrl: null,
      descriptionMd: "Prove undecidability via mapping reductions.",
      rubric: [],
      externalPlatform: "gradescope",
      externalToolUrl: "https://www.gradescope.com/courses/4510/assignments/3",
      submission: {
        id: 97001,
        assignmentId: 7001,
        courseId: 101,
        attempt: 1,
        workflowState: "graded",
        submissionType: "external_tool",
        submittedAt: "2025-10-15T20:00:00Z",
        gradedAt: "2025-10-20T12:00:00Z",
        score: 92,
        grade: "A",
        late: false,
        missing: false,
        bodyHtml: null,
        bodyMd: null,
        submittedUrl: null,
        feedbackMdPath: null,
        attachments: [],
        comments: [
          {
            id: 4401,
            submissionId: 97001,
            authorName: "TA Jordan",
            authorId: 11,
            createdAt: "2025-10-20T12:00:00Z",
            commentText: "Attached annotated solution notes.",
            attachments: [
              {
                id: 5501,
                commentId: 4401,
                displayName: "ta_annotated_notes.pdf",
                filename: "ta_annotated_notes.pdf",
                contentType: "application/pdf",
                sizeBytes: 84_200,
                localPath: "2025 Fall/CS 4510/ta_annotated_notes.pdf",
                assetUrl: null,
                downloadStatus: "downloaded",
              },
            ],
          },
        ],
      },
      referencedResources: [],
      referencedFiles: [],
      externalSubmissions: [
        {
          id: "gs-sub-7001",
          courseId: 101,
          assignmentId: 7001,
          platform: "gradescope",
          externalAssignmentId: "3",
          externalSubmissionId: "88821",
          title: "HW 3 — Turing Machines",
          sourceUrl:
            "https://www.gradescope.com/courses/4510/assignments/3/submissions/88821",
          status: "graded",
          score: 92,
          maxScore: 100,
          submittedAt: "2025-10-15T20:00:00Z",
          rubricJson: JSON.stringify({
            items: [
              {
                question_title: "Problem 1",
                description: "Correct reduction from A_TM",
                weight: 50,
                applied: true,
              },
              {
                question_title: "Problem 2",
                description: "Missing edge case for empty tape",
                weight: -8,
                applied: true,
              },
            ],
            comments: ["Clean Rice's theorem argument."],
          }),
          autograderJson: JSON.stringify({
            score: 40,
            max_score: 50,
            tests: [
              {
                name: "test_tm_accepts_palindrome",
                score: 25,
                max_score: 25,
                status: "passed",
                output: "All 12 palindrome inputs accepted.",
              },
              {
                name: "test_tm_empty_string",
                score: 15,
                max_score: 25,
                status: "failed",
                output:
                  "AssertionError: expected ACCEPT on empty tape, got REJECT",
              },
            ],
          }),
          regradesJson: JSON.stringify([
            {
              question_title: "Problem 2",
              status: "resolved",
              student_comment: "Handled empty tape in Lemma 2.1 on page 3.",
              staff_response: "Verified — awarded +4 partial credit.",
            },
          ]),
          feedbackMdPath: "2025 Fall/CS 4510/Gradescope Feedback.md",
          files: [
            {
              id: "gs-f1",
              externalSubmissionId: "gs-sub-7001",
              fileRole: "graded_pdf",
              displayName: "Graded Copy.pdf",
              filename: "Graded Copy.pdf",
              contentType: "application/pdf",
              sizeBytes: 610_000,
              localPath: "2025 Fall/CS 4510/Graded Copy.pdf",
              assetUrl: null,
              downloadStatus: "downloaded",
            },
            {
              id: "gs-f2",
              externalSubmissionId: "gs-sub-7001",
              fileRole: "original_pdf",
              displayName: "Original.pdf",
              filename: "Original.pdf",
              contentType: "application/pdf",
              sizeBytes: 490_000,
              localPath: "2025 Fall/CS 4510/Original.pdf",
              assetUrl: null,
              downloadStatus: "downloaded",
            },
            {
              id: "gs-f3",
              externalSubmissionId: "gs-sub-7001",
              fileRole: "code_file",
              displayName: "simulator.py",
              filename: "simulator.py",
              contentType: "text/x-python",
              sizeBytes: 4200,
              localPath: "2025 Fall/CS 4510/simulator.py",
              assetUrl: null,
              downloadStatus: "downloaded",
            },
          ],
        },
      ],
    };

    vi.spyOn(ipc, "libraryGetAssignmentDetail").mockResolvedValue(
      richAssignment,
    );
    renderWithQueryClient(<AssignmentSubmissionSplit assignmentId={7001} />);

    // 1. Gradescope PDF copy toggle (Graded Copy PDF <-> Original PDF)
    const pdfSection = await screen.findByTestId(
      "gradescope-pdf-preview-section",
    );
    const gradedBtn = within(pdfSection).getByRole("button", {
      name: "Graded Copy PDF",
    });
    const originalBtn = within(pdfSection).getByRole("button", {
      name: "Original PDF",
    });
    expect(gradedBtn).toHaveAttribute("aria-pressed", "true");
    expect(
      within(pdfSection).getByRole("heading", { name: "Graded Copy.pdf" }),
    ).toBeInTheDocument();

    await user.click(originalBtn);
    expect(originalBtn).toHaveAttribute("aria-pressed", "true");
    expect(
      within(pdfSection).getByRole("heading", { name: "Original.pdf" }),
    ).toBeInTheDocument();

    // 2. Rubric Breakdown table
    const rubricSection = screen.getByTestId("gradescope-rubric-section");
    expect(
      within(rubricSection).getByText("Correct reduction from A_TM"),
    ).toBeInTheDocument();
    expect(within(rubricSection).getByText("+50")).toBeInTheDocument();
    expect(within(rubricSection).getByText("-8")).toBeInTheDocument();
    expect(
      within(rubricSection).getByText(/Clean Rice's theorem argument/i),
    ).toBeInTheDocument();

    // 3. Autograder Tests accordion
    const agSection = screen.getByTestId("gradescope-autograder-section");
    expect(within(agSection).getByText("1 / 2 passed")).toBeInTheDocument();
    await user.click(
      within(agSection).getByRole("button", { name: /test_tm_empty_string/i }),
    );
    expect(
      await within(agSection).findByText(
        /AssertionError: expected ACCEPT on empty tape, got REJECT/i,
      ),
    ).toBeInTheDocument();

    // 4. Regrade Requests
    const regradeSection = screen.getByTestId("gradescope-regrades-section");
    expect(
      within(regradeSection).getByText(
        /Handled empty tape in Lemma 2\.1 on page 3/i,
      ),
    ).toBeInTheDocument();
    expect(
      within(regradeSection).getByText(
        /Verified — awarded \+4 partial credit/i,
      ),
    ).toBeInTheDocument();

    // 5. Gradescope submitted code file
    expect(screen.getByText("simulator.py")).toBeInTheDocument();

    // 6. Submission comment attachment
    const commentAtts = screen.getByTestId("comment-attachments-4401");
    expect(
      within(commentAtts).getByText("ta_annotated_notes.pdf"),
    ).toBeInTheDocument();
  });

  it("reclassifies external_platform bookmarks cleanly across ReferencedReadingsTray, ExternalBookmarkCard, and ModulesTab (distinguished from Video / Stream)", async () => {
    const piazza: LinkedResourceSummary = {
      id: "res:piazza",
      courseId: 101,
      originalUrl: "https://piazza.com/class/k1234",
      finalUrl: null,
      title: "CS 4510 Piazza Q&A",
      anchorText: "Piazza",
      domain: "piazza.com",
      tier: "bookmark",
      status: "external_platform",
      contentType: null,
      sizeBytes: null,
      localPath: null,
      assetUrl: null,
      snapshotAssetUrl: null,
      readingTimeMin: null,
      httpStatus: null,
      errorMessage: null,
      fetchedAt: null,
    };
    const gradescope: LinkedResourceSummary = {
      ...piazza,
      id: "res:gradescope",
      originalUrl: "https://www.gradescope.com/courses/45101",
      title: "Gradescope Portal",
      domain: "www.gradescope.com",
    };
    const hbsp: LinkedResourceSummary = {
      ...piazza,
      id: "res:hbsp",
      originalUrl: "https://services.hbsp.harvard.edu/lti/launch/99",
      title: "Harvard Business Case: AI Strategy",
      domain: "services.hbsp.harvard.edu",
    };
    const ed: LinkedResourceSummary = {
      ...piazza,
      id: "res:ed",
      originalUrl: "https://us.edstem.org/courses/8120/discussion",
      title: "Ed Discussion Board",
      domain: "us.edstem.org",
    };
    const panopto: LinkedResourceSummary = {
      ...piazza,
      id: "res:panopto",
      originalUrl:
        "https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=7",
      title: "Lecture 1 Video",
      domain: "school.hosted.panopto.com",
      status: "streaming_embed",
    };

    const { unmount } = renderWithQueryClient(
      <ReferencedReadingsTray
        referencedResources={[piazza, gradescope, hbsp, ed, panopto]}
      />,
    );

    const tray = screen.getByTestId("referenced-readings-tray");
    expect(
      within(within(tray).getByTestId("reading-card-res:piazza")).getByText(
        "Course Q&A",
      ),
    ).toBeInTheDocument();
    expect(
      within(within(tray).getByTestId("reading-card-res:piazza")).queryByText(
        "Video / Stream",
      ),
    ).not.toBeInTheDocument();
    expect(
      within(within(tray).getByTestId("reading-card-res:gradescope")).getByText(
        "External Homework",
      ),
    ).toBeInTheDocument();
    expect(
      within(within(tray).getByTestId("reading-card-res:hbsp")).getByText(
        "Courseware",
      ),
    ).toBeInTheDocument();
    expect(
      within(within(tray).getByTestId("reading-card-res:ed")).getByText(
        "Course Q&A",
      ),
    ).toBeInTheDocument();
    expect(
      within(within(tray).getByTestId("reading-card-res:panopto")).getByText(
        "Video / Stream",
      ),
    ).toBeInTheDocument();
    unmount();

    // ExternalBookmarkCard for Gradescope shows "External Homework" + "Connect Gradescope"
    const { unmount: unmountCard } = renderWithQueryClient(
      <ExternalBookmarkCard resource={gradescope} />,
    );
    expect(screen.getByText("External Homework")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /Connect Gradescope/i }),
    ).toBeInTheDocument();
    unmountCard();

    // ExternalBookmarkCard for Ed Discussion shows "Course Q&A" without a Connect button
    const { unmount: unmountEdCard } = renderWithQueryClient(
      <ExternalBookmarkCard resource={ed} />,
    );
    expect(screen.getByText("Course Q&A")).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Connect Ed/i }),
    ).not.toBeInTheDocument();
    unmountEdCard();

    // ModulesTab shows reclassified labels for external_platform items
    const modules: ModuleWithItems[] = [
      {
        id: 901,
        courseId: 101,
        name: "Week 1 External Tools",
        position: 1,
        published: true,
        items: [
          {
            id: 9011,
            moduleId: 901,
            courseId: 101,
            title: "Piazza Forum",
            itemType: "ExternalTool",
            position: 1,
            indent: 0,
            contentId: null,
            pageUrl: null,
            pageId: null,
            externalUrl: "https://piazza.com/class/k1234",
            linkedResourceId: "res:piazza",
            localStatus: "external_platform",
            contentType: null,
            localPath: null,
            assetUrl: null,
          },
          {
            id: 9012,
            moduleId: 901,
            courseId: 101,
            title: "HBSP Case Pack",
            itemType: "ExternalTool",
            position: 2,
            indent: 0,
            contentId: null,
            pageUrl: null,
            pageId: null,
            externalUrl: "https://services.hbsp.harvard.edu/lti/launch/99",
            linkedResourceId: "res:hbsp",
            localStatus: "external_platform",
            contentType: null,
            localPath: null,
            assetUrl: null,
          },
          {
            id: 9013,
            moduleId: 901,
            courseId: 101,
            title: "Panopto Recording",
            itemType: "ExternalUrl",
            position: 3,
            indent: 0,
            contentId: null,
            pageUrl: null,
            pageId: null,
            externalUrl: "https://school.hosted.panopto.com/Panopto/Viewer",
            linkedResourceId: "res:panopto",
            localStatus: "streaming_embed",
            contentType: null,
            localPath: null,
            assetUrl: null,
          },
        ],
      },
    ];
    vi.spyOn(ipc, "libraryGetCourseModules").mockResolvedValue(modules);
    renderWithQueryClient(<ModulesTab courseId={101} />);

    const tree = await screen.findByTestId("modules-tree");
    expect(within(tree).getByText("Course Q&A")).toBeInTheDocument();
    expect(within(tree).getByText("Courseware")).toBeInTheDocument();
    expect(within(tree).getByText("Video / Stream")).toBeInTheDocument();
  });

  it("renders contextual Sync Gradescope button in Course Hub header, smart actions on OverviewTab chips, and dismissible Gradescope prompt in MyWorkTab", async () => {
    const user = userEvent.setup();
    const unlisten = await useSyncStore.getState().initListeners();
    try {
      const gsAccount = demoProvider.connectorConnectGradescopeWebview();
      const syncSpy = vi.spyOn(ipc, "connectorSyncStart");

      renderWithQueryClient(<CourseHub courseId={101} />);

      // Header renders secondary "Sync Gradescope" button for linked course 101
      const headerSyncBtn = await screen.findByTestId(
        "course-hub-external-sync-btn",
      );
      expect(headerSyncBtn).toHaveTextContent("Sync Gradescope");

      const gsChip = await screen.findByTestId("detected-tool-chip-gradescope");
      expect(
        within(gsChip).getByRole("button", { name: "Sync Gradescope" }),
      ).toBeInTheDocument();
      // Non-connectable platforms (Ed Discussion, GitHub) do NOT render inline integration chips
      expect(
        screen.queryByTestId("detected-tool-chip-ed_discussion"),
      ).not.toBeInTheDocument();
      expect(
        screen.queryByTestId("detected-tool-chip-github"),
      ).not.toBeInTheDocument();

      // Clicking Course Hub Sync Gradescope launches scoped background sync { courseId: 101 }
      await user.click(headerSyncBtn);
      await waitFor(() => {
        expect(syncSpy).toHaveBeenCalledWith({ courseId: 101 });
      });

      // Wait for external_sync:finished event to settle the sync store cleanly
      await waitFor(() => {
        expect(useSyncStore.getState().externalSnapshot.status).toBe(
          "completed",
        );
      });

      // MyWorkTab shows dismissible inline prompt bar when grade-only Gradescope assignments exist
      const gradeOnlyAssignments: AssignmentWithSubmissionSummary[] = [
        {
          id: 8801,
          courseId: 101,
          name: "HW 4 — Gradescope Proofs",
          htmlUrl: null,
          dueAt: "2025-11-01T23:59:00Z",
          pointsPossible: 100,
          submissionTypes: ["external_tool"],
          updatedAt: null,
          localMdPath: null,
          submissionId: 9901,
          workflowState: "graded",
          submissionType: "external_tool",
          submittedAt: "2025-11-01T20:00:00Z",
          score: 94,
          grade: "A",
          late: false,
          missing: false,
          attachmentNames: [],
          commentsCount: 0,
          externalPlatform: "gradescope",
          externalSubmissionCount: 0,
        },
      ];
      vi.spyOn(ipc, "libraryGetCourseAssignments").mockResolvedValue(
        gradeOnlyAssignments,
      );

      await user.click(screen.getByRole("tab", { name: /My Work/i }));
      const promptBar = await screen.findByTestId("gradescope-sync-prompt-bar");
      expect(
        within(promptBar).getByText(
          /Gradescope submissions detected — pull graded PDFs & rubrics into My Work/i,
        ),
      ).toBeInTheDocument();

      await user.click(
        within(promptBar).getByRole("button", { name: /Sync Gradescope/i }),
      );
      await waitFor(() => {
        expect(syncSpy).toHaveBeenCalledWith({
          accountId: gsAccount.id,
          courseId: 101,
        });
      });

      // Dismissing hides the prompt bar cleanly
      await user.click(
        within(promptBar).getByRole("button", {
          name: "Dismiss Gradescope sync prompt",
        }),
      );
      expect(
        screen.queryByTestId("gradescope-sync-prompt-bar"),
      ).not.toBeInTheDocument();
    } finally {
      unlisten();
    }
  });

  it("renders standalone (unlinked) external submissions cleanly in GlobalMyWorkView with Standalone pill, Link Course action, and crash-free row click", async () => {
    const user = userEvent.setup();
    const gsAccount = demoProvider.connectorConnectGradescopeWebview();
    const standaloneEntries: GlobalSubmissionEntry[] = [
      {
        submissionId: -1001,
        assignmentId: -1001,
        assignmentName: "HW 1 — DFA & Regular Languages",
        courseId: 0,
        courseCode: "CS 4510",
        courseName: "Automata & Complexity",
        termName: "Fall 2025",
        dueAt: null,
        submittedAt: "2025-10-08T18:00:00Z",
        workflowState: "graded",
        submissionType: "external_tool",
        submissionTypes: ["external_tool"],
        submittedUrl: "https://www.gradescope.com/courses/45109",
        score: 96,
        pointsPossible: 100,
        grade: null,
        late: false,
        missing: false,
        attachments: [
          {
            id: -9001,
            submissionId: -1001,
            assignmentId: -1001,
            courseId: 0,
            displayName: "Graded Copy.pdf",
            filename: "Graded Copy.pdf",
            contentType: "application/pdf",
            sizeBytes: 384_200,
            sourceUrl: null,
            localPath:
              "External/Gradescope/Fall 2025/CS 4510/HW 1/Graded Copy.pdf",
            assetUrl: null,
            downloadStatus: "downloaded",
            errorMessage: null,
          },
        ],
        commentsCount: 0,
        externalPlatform: "gradescope",
        externalSubmissionCount: 1,
        externalSubmissionId: "gs-standalone-45109-hw1",
        isStandaloneExternal: true,
        externalCourseLinkId: `${gsAccount.id}-link-45109`,
      },
    ];

    vi.spyOn(ipc, "libraryGetGlobalMyWork").mockResolvedValue(
      standaloneEntries,
    );
    const openInspectorSpy = vi.spyOn(useUiStore.getState(), "openInspector");

    renderWithQueryClient(<GlobalMyWorkView />);

    const row = await screen.findByTestId(
      "global-submission-row-ext-gs-standalone-45109-hw1",
    );
    expect(
      within(row).getByText("HW 1 — DFA & Regular Languages"),
    ).toBeInTheDocument();
    expect(
      within(row).getByTestId("standalone-external-badge"),
    ).toHaveTextContent("Standalone · Gradescope");
    expect(within(row).getByText("96/100")).toBeInTheDocument();

    // Clicking standalone row expands inline detail cleanly without opening a broken Canvas assignment inspector
    await user.click(within(row).getByText("HW 1 — DFA & Regular Languages"));
    expect(openInspectorSpy).not.toHaveBeenCalled();
    expect(
      await screen.findByTestId(
        "standalone-detail-panel-ext-gs-standalone-45109-hw1",
      ),
    ).toBeInTheDocument();

    // Clicking Link Course opens ExternalCourseMappingDialog for the Gradescope account
    const linkBtns = within(row).getAllByRole("button", {
      name: /Link Course/i,
    });
    await user.click(linkBtns[0]);
    expect(
      await screen.findByTestId("external-course-mapping-dialog"),
    ).toBeInTheDocument();
  });

  it("switches Remove Account modal copy to destructive warning when deleteLocalData is checked and shows inline Reconnect for disconnected Gradescope accounts", async () => {
    const user = userEvent.setup();
    const gsAccount = demoProvider.connectorConnectGradescopeWebview();
    demoProvider.connectorDisconnect(gsAccount.id);

    const gsReconnectSpy = vi.spyOn(ipc, "connectorConnectGradescopeWebview");

    renderWithQueryClient(<SettingsView />);
    await user.click(await screen.findByRole("tab", { name: "Integrations" }));
    const extSection = await screen.findByTestId("external-platforms-section");

    // 1. Disconnected row displays inline Reconnect button
    const gsRow = await within(extSection).findByTestId(
      `external-account-row-${gsAccount.id}`,
    );

    expect(
      within(gsRow).getByRole("button", { name: "Reconnect Gradescope" }),
    ).toBeInTheDocument();

    // 2. Clicking Reconnect on Gradescope triggers WebView reconnect directly
    await user.click(
      within(gsRow).getByRole("button", { name: "Reconnect Gradescope" }),
    );
    await waitFor(() => {
      expect(gsReconnectSpy).toHaveBeenCalledTimes(1);
    });
    const mappingDialog = await screen.findByTestId(
      "external-course-mapping-dialog",
    );
    await user.click(
      within(mappingDialog).getByRole("button", { name: "Close" }),
    );

    // 3. Remove Account modal switches honestly from green safety banner to red destructive warning when checked
    await user.click(
      within(gsRow).getByRole("button", { name: "Remove Gradescope" }),
    );
    const removeDialog = await screen.findByRole("dialog");
    expect(
      within(removeDialog).getByTestId("remove-external-safety-banner"),
    ).toHaveTextContent(
      /Your locally archived PDFs and Markdown files on disk will be kept safely in your vault/i,
    );
    expect(
      within(removeDialog).queryByTestId("remove-external-destructive-banner"),
    ).not.toBeInTheDocument();

    const deleteCheckbox = within(removeDialog).getByRole("checkbox", {
      name: /Also permanently delete locally archived files and synced records for this account from my vault/i,
    });
    await user.click(deleteCheckbox);

    expect(
      within(removeDialog).getByTestId("remove-external-destructive-banner"),
    ).toHaveTextContent(
      /Warning: Checking this box will permanently delete locally downloaded files for this account from your Locker vault on disk and clear their index entries/i,
    );
    expect(
      within(removeDialog).queryByTestId("remove-external-safety-banner"),
    ).not.toBeInTheDocument();
  });

  it("renders Attached Locally alongside Google Drive when hasManualLocalSubmission is true and never mislabels Gradescope submissions", async () => {
    // Direct helper checks
    const driveWithLocal = getAssignmentSourceBadges({
      externalPlatform: "google_drive",
      submissionType: "online_url",
      submissionTypes: ["online_url"],
      externalSubmissionCount: 1,
      hasManualLocalSubmission: true,
    });
    expect(driveWithLocal.map((b) => b.label)).toEqual([
      "Google Drive",
      "Attached Locally",
    ]);

    const gradescopeWithoutManual = getAssignmentSourceBadges({
      externalPlatform: "gradescope",
      submissionType: "external_tool",
      externalSubmissionCount: 1,
      hasManualLocalSubmission: false,
    });
    expect(gradescopeWithoutManual.map((b) => b.label)).toEqual(["Gradescope"]);

    const nullPlatformExternalWithoutManual = getAssignmentSourceBadges({
      externalPlatform: null,
      externalSubmissionCount: 1,
      hasManualLocalSubmission: false,
    });
    expect(nullPlatformExternalWithoutManual.map((b) => b.label)).not.toContain(
      "Attached Locally",
    );

    // End-to-end rendering in MyWorkTab
    const assignments: AssignmentWithSubmissionSummary[] = [
      {
        id: 810,
        courseId: 101,
        name: "BUSN 40200 — Case Study (Drive + Local PDF)",
        htmlUrl: null,
        dueAt: null,
        pointsPossible: 100,
        submissionTypes: ["online_url"],
        updatedAt: null,
        localMdPath: null,
        submissionId: 9810,
        workflowState: "submitted",
        submissionType: "online_url",
        submittedAt: null,
        score: null,
        grade: null,
        late: false,
        missing: false,
        attachmentNames: [],
        commentsCount: 0,
        externalPlatform: "google_drive",
        externalSubmissionCount: 1,
        hasManualLocalSubmission: true,
      },
      {
        id: 811,
        courseId: 101,
        name: "CS 4120 — Gradescope Only HW",
        htmlUrl: null,
        dueAt: null,
        pointsPossible: 100,
        submissionTypes: ["external_tool"],
        updatedAt: null,
        localMdPath: null,
        submissionId: 9811,
        workflowState: "graded",
        submissionType: "external_tool",
        submittedAt: null,
        score: 95,
        grade: "A",
        late: false,
        missing: false,
        attachmentNames: [],
        commentsCount: 0,
        externalPlatform: "gradescope",
        externalSubmissionCount: 1,
        hasManualLocalSubmission: false,
      },
    ];

    vi.spyOn(ipc, "libraryGetCourseAssignments").mockResolvedValue(assignments);
    vi.spyOn(ipc, "connectorListExternalSubmissions").mockResolvedValue([]);

    renderWithQueryClient(<MyWorkTab courseId={101} />);
    const list = await screen.findByTestId("course-my-work-list");
    expect(within(list).getByText("Google Drive")).toBeInTheDocument();
    expect(within(list).getAllByText("Attached Locally")).toHaveLength(1);
    expect(within(list).getByText("Gradescope")).toBeInTheDocument();
  });

  it("auto-previews manual_local PDF inline in ExternalSubmissionCard and lets the user toggle visibility", async () => {
    const user = userEvent.setup();
    const manualSub: ExternalSubmissionDto = {
      id: "manual-sub-999",
      courseId: 101,
      assignmentId: 1003,
      platform: "manual_local",
      title: "Case Memo — Local Submission",
      status: "manual",
      files: [
        {
          id: "manual-f1",
          externalSubmissionId: "manual-sub-999",
          fileRole: "manual_attachment",
          displayName: "busn-case-memo.pdf",
          filename: "busn-case-memo.pdf",
          contentType: "application/pdf",
          sizeBytes: 240_000,
          localPath: "2025 Fall/BUSN 40200/My Submission/busn-case-memo.pdf",
          assetUrl: null,
          downloadStatus: "downloaded",
        },
      ],
    };

    renderWithQueryClient(
      <ExternalSubmissionCard
        submission={manualSub}
        courseId={101}
        currentAssignmentId={1003}
        onPreviewFile={() => {}}
      />,
    );

    const preview = screen.getByTestId("inline-pdf-preview-section");
    expect(
      within(preview).getByRole("heading", { name: "busn-case-memo.pdf" }),
    ).toBeInTheDocument();

    await user.click(
      within(preview).getByRole("button", { name: "Hide Preview" }),
    );
    expect(
      within(preview).queryByRole("heading", { name: "busn-case-memo.pdf" }),
    ).not.toBeInTheDocument();
    await user.click(
      within(preview).getByRole("button", { name: "Show Inline Preview" }),
    );
    expect(
      within(preview).getByRole("heading", { name: "busn-case-memo.pdf" }),
    ).toBeInTheDocument();
  });

  it("renders unlinked course-associated Gradescope submissions in MyWorkTab and GlobalMyWorkView (not Standalone) with Link Assignment calling connectorLinkSubmission", async () => {
    const user = userEvent.setup();
    const linkSubSpy = vi
      .spyOn(ipc, "connectorLinkSubmission")
      .mockResolvedValue(undefined);

    const unassignedSubs: ExternalSubmissionDto[] = [
      {
        id: "gs-lab-cs101",
        courseId: 101,
        assignmentId: null,
        platform: "gradescope",
        title: "Lab 2 — Memory Allocator Code",
        sourceUrl: "https://www.gradescope.com/courses/45101/assignments/54",
        status: "graded",
        score: 94,
        maxScore: 100,
        files: [
          {
            id: "gs-readme-1",
            externalSubmissionId: "gs-lab-cs101",
            fileRole: "code_file",
            displayName: "README.md",
            filename: "README.md",
            contentType: "text/markdown",
            sizeBytes: 1200,
            localPath: "2025 Fall/CS 101/External/Gradescope/Lab 2/README.md",
            assetUrl: null,
            downloadStatus: "downloaded",
          },
        ],
      },
      {
        id: "gs-unlinked-cs101",
        courseId: 101,
        assignmentId: null,
        platform: "gradescope",
        title: "HW 5 — Unmatched Gradescope Exam",
        sourceUrl: "https://www.gradescope.com/courses/45101/assignments/55",
        status: "graded",
        score: 88,
        maxScore: 100,
        files: [],
      },
    ];

    vi.spyOn(ipc, "connectorListExternalSubmissions").mockResolvedValue(
      unassignedSubs,
    );

    // 1. Course MyWorkTab renders External Submissions + Link Assignment flow
    const { unmount } = renderWithQueryClient(<MyWorkTab courseId={101} />);
    const unassignedSection = await screen.findByTestId(
      "course-unassigned-external-submissions",
    );
    expect(
      within(unassignedSection).getByText("External Submissions"),
    ).toBeInTheDocument();
    expect(
      within(unassignedSection).getByText("Lab 2 — Memory Allocator Code"),
    ).toBeInTheDocument();
    expect(
      within(unassignedSection).getByText("HW 5 — Unmatched Gradescope Exam"),
    ).toBeInTheDocument();

    const labCard = within(unassignedSection).getByTestId(
      "external-submission-gs-lab-cs101",
    );
    await user.click(
      within(labCard).getByRole("button", { name: "Link Assignment" }),
    );
    const assignSelect = within(labCard).getByLabelText(
      "Linked Canvas assignment for Lab 2 — Memory Allocator Code",
    );
    await user.selectOptions(assignSelect, "1001");
    await waitFor(() => {
      expect(linkSubSpy).toHaveBeenCalledWith("gs-lab-cs101", 1001);
    });
    unmount();

    // 2. GlobalMyWorkView distinguishes course-linked unassigned rows from Standalone
    linkSubSpy.mockClear();
    const globalEntries: GlobalSubmissionEntry[] = [
      {
        submissionId: -2001,
        assignmentId: -2001,
        assignmentName: "Lab 2 — Memory Allocator Code",
        courseId: 101,
        courseCode: "CS 101",
        courseName: "Intro to Systems",
        termName: "2025 Fall",
        dueAt: null,
        submittedAt: "2025-10-18T12:00:00Z",
        workflowState: "graded",
        submissionType: "external_tool",
        submissionTypes: ["external_tool"],
        submittedUrl: "https://www.gradescope.com/courses/45101",
        score: 94,
        pointsPossible: 100,
        grade: null,
        late: false,
        missing: false,
        attachments: [
          {
            id: -20101,
            submissionId: -2001,
            assignmentId: -2001,
            courseId: 101,
            displayName: "README.md",
            filename: "README.md",
            contentType: "text/markdown",
            sizeBytes: 1200,
            sourceUrl: null,
            localPath: "2025 Fall/CS 101/External/Gradescope/Lab 2/README.md",
            assetUrl: null,
            downloadStatus: "downloaded",
            errorMessage: null,
          },
        ],
        commentsCount: 0,
        externalPlatform: "gradescope",
        externalSubmissionCount: 1,
        externalSubmissionId: "gs-lab-cs101",
        isStandaloneExternal: false,
        externalCourseLinkId: "link-gs-1",
      },
      {
        submissionId: -2002,
        assignmentId: -2002,
        assignmentName: "HW 5 — Unmatched Gradescope Exam",
        courseId: 101,
        courseCode: "CS 101",
        courseName: "Intro to Systems",
        termName: "2025 Fall",
        dueAt: null,
        submittedAt: "2025-10-19T12:00:00Z",
        workflowState: "graded",
        submissionType: "external_tool",
        submissionTypes: ["external_tool"],
        submittedUrl: "https://www.gradescope.com/courses/45101",
        score: 88,
        pointsPossible: 100,
        grade: null,
        late: false,
        missing: false,
        attachments: [],
        commentsCount: 0,
        externalPlatform: "gradescope",
        externalSubmissionCount: 1,
        externalSubmissionId: "gs-unlinked-cs101",
        isStandaloneExternal: false,
        externalCourseLinkId: "link-gs-1",
      },
    ];

    vi.spyOn(ipc, "libraryGetGlobalMyWork").mockResolvedValue(globalEntries);
    const openInspectorSpy = vi.spyOn(useUiStore.getState(), "openInspector");

    renderWithQueryClient(<GlobalMyWorkView />);
    const labRow = await screen.findByTestId(
      "global-submission-row-ext-gs-lab-cs101",
    );
    const gsRow = screen.getByTestId(
      "global-submission-row-ext-gs-unlinked-cs101",
    );

    // Must NOT show Standalone badge
    expect(
      within(labRow).queryByTestId("standalone-external-badge"),
    ).not.toBeInTheDocument();
    expect(
      within(gsRow).queryByTestId("standalone-external-badge"),
    ).not.toBeInTheDocument();

    // Must show platform badge + Unlinked Assignment
    expect(within(labRow).getByText("Gradescope")).toBeInTheDocument();
    expect(
      within(labRow).getByTestId("course-linked-unassigned-badge"),
    ).toHaveTextContent("Unlinked Assignment");
    expect(within(gsRow).getByText("Gradescope")).toBeInTheDocument();
    expect(
      within(gsRow).getByTestId("course-linked-unassigned-badge"),
    ).toHaveTextContent("Unlinked Assignment");

    // Clicking the row expands files cleanly instead of calling openInspector with negative assignmentId
    await user.click(within(labRow).getByText("Lab 2 — Memory Allocator Code"));
    expect(openInspectorSpy).not.toHaveBeenCalled();
    expect(
      await screen.findByTestId("standalone-detail-panel-ext-gs-lab-cs101"),
    ).toBeInTheDocument();

    // Clicking Link Assignment lets the user pick a Canvas assignment and invokes connectorLinkSubmission
    const linkBtn = within(labRow).getAllByRole("button", {
      name: "Link Assignment",
    })[0];
    await user.click(linkBtn);
    const globalSelect = await within(labRow).findByLabelText(
      "Link Lab 2 — Memory Allocator Code to Canvas assignment",
    );
    await waitFor(() => {
      expect(
        within(globalSelect).getByRole("option", {
          name: /HW 01 — Custom Memory Allocator/i,
        }),
      ).toBeInTheDocument();
    });
    await user.selectOptions(globalSelect, "1001");
    await waitFor(() => {
      expect(linkSubSpy).toHaveBeenCalledWith("gs-lab-cs101", 1001);
    });
  });

  it("renders Canvas link label and syntax-highlighted code blocks in PostThreadViewer", async () => {
    const discussionPost: PostDetail = {
      id: 9501,
      courseId: 101,
      postType: "discussion",
      title: "Memory Alignment Question",
      authorName: "Alex Rivera",
      postedAt: "2025-10-16T10:00:00Z",
      htmlUrl: "https://canvas.demo.edu/courses/101/discussion_topics/9501",
      bodyMarkdown:
        "How should we align blocks?\n\n```c\nsize_t align16(size_t n) {\n  return (n + 15) & ~15;\n}\n```",
      localMdPath: "2025 Fall/CS 101/Posts/Discussions/alignment.md",
      snapshotPath: null,
      snapshotAssetUrl: null,
      replies: [
        {
          id: 9502,
          postId: 9501,
          parentReplyId: null,
          authorName: "TA Marcus Chen",
          createdAt: "2025-10-16T11:00:00Z",
          messageMd:
            "Use unsigned masks:\n\n```python\ndef align16(n: int) -> int:\n    return (n + 15) & ~15\n```",
          isInstructor: true,
        },
      ],
      referencedResources: [],
      referencedFiles: [],
    };

    vi.spyOn(ipc, "libraryGetPostDetail").mockResolvedValue(discussionPost);

    const { container } = renderWithQueryClient(
      <PostThreadViewer postId={9501} />,
    );

    expect(
      await screen.findByRole("button", { name: "Canvas" }),
    ).toBeInTheDocument();

    // rehype-highlight adds hljs classes to both post body and reply code blocks
    const highlightedCodeBlocks = container.querySelectorAll("code.hljs");
    expect(highlightedCodeBlocks.length).toBe(2);
  });

  it("updates ExternalCourseMappingDialog cache in-place on checkbox toggle without refetching connectorFetchRemoteCourses", async () => {
    const user = userEvent.setup();
    const gsAccount = demoProvider.connectorConnectGradescopeWebview();
    const fetchSpy = vi.spyOn(ipc, "connectorFetchRemoteCourses");
    const linkSpy = vi.spyOn(ipc, "connectorLinkCourse");

    renderWithQueryClient(
      <ExternalCourseMappingDialog
        account={gsAccount}
        open={true}
        onOpenChange={() => {}}
      />,
    );

    const dialog = await screen.findByTestId("external-course-mapping-dialog");
    const checkbox = await within(dialog).findByRole("checkbox", {
      name: "Enable sync for Intro to Systems",
    });
    expect(checkbox).toBeChecked();
    expect(fetchSpy).toHaveBeenCalledTimes(1);

    // Toggling syncEnabled checkbox updates cache in-place with ZERO remote refetch
    await user.click(checkbox);
    await waitFor(() => {
      expect(linkSpy).toHaveBeenCalledWith(
        `${gsAccount.id}-link-45101`,
        101,
        false,
      );
      expect(checkbox).not.toBeChecked();
    });
    expect(fetchSpy).toHaveBeenCalledTimes(1);

    // Explicit Refresh List still refetches on demand
    await user.click(
      within(dialog).getByRole("button", { name: "Refresh List" }),
    );
    await waitFor(() => {
      expect(fetchSpy).toHaveBeenCalledTimes(2);
    });
  });

  it("maintains Rust parity in demoProvider for linking, manual local attachments, sync concurrency, and diagnostics", async () => {
    // 1. connectorLinkCourse preserves matchConfidence: "manual" on unlink (Some -> None)
    const gsAccount = demoProvider.connectorConnectGradescopeWebview();
    const links = demoProvider.connectorFetchRemoteCourses(gsAccount.id);
    const linked = links.find((l) => l.courseId === 101)!;
    const unlinked = demoProvider.connectorLinkCourse(linked.id, null, false);
    expect(unlinked.courseId).toBeNull();
    expect(unlinked.matchConfidence).toBe("manual");

    // 3. libraryAttachLocalSubmission uses .../My Submission/<file>, upserts single row, sets hasManualLocalSubmission, and indexes searchQuery
    const detail1 = demoProvider.libraryAttachLocalSubmission(1003, [
      "/tmp/draft-1.pdf",
    ]);
    const detail2 = demoProvider.libraryAttachLocalSubmission(1003, [
      "/tmp/draft-2.pdf",
    ]);
    const manualSubs = (detail2.externalSubmissions ?? []).filter(
      (s) => s.platform === "manual_local",
    );
    expect(manualSubs).toHaveLength(1);
    expect(manualSubs[0].files).toHaveLength(2);
    expect(detail1.externalSubmissions?.[0].files[0].localPath).toMatch(
      /\/My Submission\/draft-1\.pdf$/,
    );
    expect(detail1.externalSubmissions?.[0].files[0].localPath).not.toContain(
      "/My Submission/Manual/",
    );
    const summary1003 = demoProvider
      .libraryGetCourseAssignments(101)
      .find((a) => a.id === 1003);
    expect(summary1003?.hasManualLocalSubmission).toBe(true);
    const searchRes = demoProvider.searchQuery("draft-2.pdf");
    expect(searchRes.hits[0]?.targetAssignmentId).toBe(1003);
    expect(searchRes.hits[0]?.externalSubmissionId).toBe(manualSubs[0].id);

    // 4. connectorLinkSubmission(id, null) retains submission as course-linked unassigned (isStandaloneExternal: false)
    demoProvider.connectorLinkSubmission(manualSubs[0].id, null);
    const courseExtSubs = demoProvider.connectorListExternalSubmissions(101);
    expect(
      courseExtSubs.some(
        (s) => s.id === manualSubs[0].id && s.assignmentId == null,
      ),
    ).toBe(true);
    const globalUnassigned = demoProvider
      .libraryGetGlobalMyWork({ courseId: 101 })
      .find((e) => e.externalSubmissionId === manualSubs[0].id);
    expect(globalUnassigned?.isStandaloneExternal).toBe(false);
    expect(globalUnassigned?.courseId).toBe(101);

    // 5. connectorDiagnoseGradescopeSubmission includes detectedSelectors
    const diag = demoProvider.connectorDiagnoseGradescopeSubmission({
      accountId: gsAccount.id,
      courseId: "45101",
      assignmentId: "8803",
      submissionId: "992104",
    });
    expect(diag.detectedSelectors?.length).toBeGreaterThan(0);

    // 6. connectorSyncStart rejects if already running and clears activeCourseName on cancel
    demoProvider.connectorSyncStart();
    expect(() => demoProvider.connectorSyncStart()).toThrow();
    const cancelled = demoProvider.connectorSyncCancel();
    expect(cancelled.status).toBe("cancelled");
    expect(cancelled.activeCourseName).toBeNull();
  });

  it("preserves locker-asset:// offline images & attachment links in PostThreadViewer while blocking unsafe URLs", async () => {
    const user = userEvent.setup();
    const imgAssetUrl =
      "locker-asset://localhost/2025%20Fall/CS%20101/Posts/Discussions/Attachments/t42_topology.png";
    const pdfAssetUrl =
      "locker-asset://localhost/2025%20Fall/CS%20101/Posts/Discussions/Attachments/t42_hw3_rubric.pdf";
    const replyImgUrl =
      "locker-asset://localhost/2025%20Fall/CS%20101/Posts/Discussions/Attachments/t42_reply_trace.png";

    const discussionPost: PostDetail = {
      id: 9601,
      courseId: 101,
      postType: "discussion",
      title: "#42: BGP Distance-Vector Loop Prevention",
      authorName: "Alex Rivera",
      postedAt: "2025-10-18T10:00:00Z",
      htmlUrl: "https://canvas.demo.edu/courses/101/discussion_topics/42",
      bodyMarkdown: [
        "See offline diagram:",
        `![Network Topology](${imgAssetUrl})`,
        `Download [hw3_rubric.pdf](${pdfAssetUrl}) or [unsafe](javascript:alert(1)).`,
      ].join("\n\n"),
      localMdPath:
        "2025 Fall/CS 101/Posts/Discussions/#42 - BGP Distance-Vector.md",
      snapshotPath: null,
      snapshotAssetUrl: null,
      replies: [
        {
          id: 9602,
          postId: 9601,
          parentReplyId: null,
          authorName: "TA Jordan",
          createdAt: "2025-10-18T11:00:00Z",
          messageMd: `Updated trace:\n\n![Reply Trace](${replyImgUrl})`,
          isInstructor: true,
        },
      ],
      referencedResources: [],
      referencedFiles: [
        {
          id: "-551234",
          courseId: 101,
          source: "canvas_file",
          title: "hw3_rubric.pdf",
          filename: "t42_hw3_rubric.pdf",
          contentType: "application/pdf",
          category: "pdfs",
          sizeBytes: 4096,
          status: "downloaded",
          domain: null,
          originalUrl: "https://canvas.demo.edu/files/551234/download",
          localPath:
            "2025 Fall/CS 101/Posts/Discussions/Attachments/t42_hw3_rubric.pdf",
          assetUrl: pdfAssetUrl,
          snapshotAssetUrl: null,
          readingTimeMin: null,
          discoveredVia: "post_html",
          updatedAt: "2025-10-18T10:00:00Z",
        },
      ],
    };

    vi.spyOn(ipc, "libraryGetPostDetail").mockResolvedValue(discussionPost);

    renderWithQueryClient(<PostThreadViewer postId={9601} />);

    // Both post body and reply inline images keep their sandboxed locker-asset:// src
    const topologyImg = await screen.findByAltText("Network Topology");
    expect(topologyImg).toHaveAttribute("src", imgAssetUrl);
    const replyImg = screen.getByAltText("Reply Trace");
    expect(replyImg).toHaveAttribute("src", replyImgUrl);

    // Unsafe javascript: links remain stripped by defaultUrlTransform
    const unsafeAnchor = screen.getByText("unsafe").closest("a");
    expect(unsafeAnchor?.getAttribute("href") ?? "").toBe("");

    // Clicking an inline locker-asset:// link matching referencedFiles opens it in the inspector
    const rubricLink = screen.getByRole("link", { name: "hw3_rubric.pdf" });
    expect(rubricLink).toHaveAttribute("href", pdfAssetUrl);
    await user.click(rubricLink);

    const topTarget = useUiStore.getState().inspectorStack.at(-1);
    expect(topTarget).toMatchObject({
      kind: "library_item",
      title: "hw3_rubric.pdf",
    });
    if (topTarget?.kind === "library_item") {
      expect(topTarget.item.assetUrl).toBe(pdfAssetUrl);
    }
  });

  it("deduplicates noisy campus LTI links, upgrades misclassified Gradescope, and collapses launch-only portals into a filterable Course links menu", async () => {
    const user = userEvent.setup();
    const baseOverview = demoProvider.libraryGetCourseOverview(101);
    vi.spyOn(ipc, "libraryGetCourseOverview").mockResolvedValue({
      ...baseOverview,
      externalTools: [
        {
          id: "t-gs-misclassified",
          courseId: 101,
          label: "Gradescope",
          platformKind: "courseware",
          launchUrl:
            "https://canvas.northstate.edu/courses/50/external_tools/11",
          domain: "canvas.northstate.edu",
          source: "canvas_tab",
        },
        {
          id: "t-hbsp-1",
          courseId: 101,
          label: "Harvard Business Publishing",
          platformKind: "hbsp",
          launchUrl:
            "https://canvas.northstate.edu/courses/50/external_tools/21",
          domain: "canvas.northstate.edu",
          source: "canvas_tab",
        },
        {
          id: "t-hbsp-2",
          courseId: 101,
          label: "Harvard Business Publishing",
          platformKind: "hbsp",
          launchUrl: "https://hbsp.harvard.edu/import/999",
          domain: "hbsp.harvard.edu",
          source: "module_item",
        },
        {
          id: "t-hl-1",
          courseId: 101,
          label: "Honorlock 1.3",
          platformKind: "courseware",
          launchUrl:
            "https://canvas.northstate.edu/courses/50/external_tools/31",
          domain: "canvas.northstate.edu",
          source: "visible_nav_tool",
        },
        {
          id: "t-hl-2",
          courseId: 101,
          label: "app.honorlock.com",
          platformKind: "courseware",
          launchUrl: "https://app.honorlock.com/lti",
          domain: "app.honorlock.com",
          source: "iframe_embed",
        },
        {
          id: "t-zoom",
          courseId: 101,
          label: "Northstate Main Zoom LTI 1.3",
          platformKind: "video_stream",
          launchUrl: "https://northstate.zoom.us/j/123",
          domain: "northstate.zoom.us",
          source: "visible_nav_tool",
        },
        {
          id: "t-panopto",
          courseId: 101,
          label: "Panopto Video",
          platformKind: "video_stream",
          launchUrl: "https://northstate.hosted.panopto.com/",
          domain: "northstate.hosted.panopto.com",
          source: "visible_nav_tool",
        },
        {
          id: "t-follett",
          courseId: 101,
          label: "Follett Discover",
          platformKind: "other",
          launchUrl:
            "https://canvas.northstate.edu/courses/50/external_tools/41",
          domain: "canvas.northstate.edu",
          source: "canvas_tab",
        },
        {
          id: "t-faculty-evals",
          courseId: 101,
          label: "Faculty course evaluations",
          platformKind: "other",
          launchUrl:
            "https://canvas.northstate.edu/courses/50/external_tools/42",
          domain: "canvas.northstate.edu",
          source: "canvas_tab",
        },
        {
          id: "t-library",
          courseId: 101,
          label: "Library Resources",
          platformKind: "other",
          launchUrl:
            "https://canvas.northstate.edu/courses/50/external_tools/43",
          domain: "canvas.northstate.edu",
          source: "canvas_tab",
        },
      ],
    });

    renderWithQueryClient(<CourseHub courseId={101} />);

    const strip = await screen.findByTestId(
      "external-platforms-detected-strip",
    );
    // Gradescope was upgraded from courseware -> gradescope inline with Connect action
    const gsChip = within(strip).getByTestId("detected-tool-chip-gradescope");
    expect(within(gsChip).getByText("Gradescope")).toBeInTheDocument();
    expect(
      within(gsChip).getByRole("button", { name: "Connect Gradescope" }),
    ).toBeInTheDocument();

    // Launch-only portals do NOT clutter the inline strip; they collapse into +7 more tools
    expect(
      within(strip).queryByText("Faculty course evaluations"),
    ).not.toBeInTheDocument();
    const portalsTrigger = within(strip).getByTestId(
      "course-portals-menu-trigger",
    );
    expect(portalsTrigger).toHaveTextContent("+7 more tools");

    await user.click(portalsTrigger);
    const portalsMenu = await screen.findByTestId("course-portals-menu");

    // Duplicate HBSP collapsed to 1; Honorlock 1.3 + app.honorlock.com collapsed to "Honorlock"; Zoom LTI suffix stripped
    expect(
      within(portalsMenu).getAllByText("Harvard Business Publishing"),
    ).toHaveLength(1);
    expect(within(portalsMenu).getByText("Honorlock")).toBeInTheDocument();
    expect(
      within(portalsMenu).queryByText("app.honorlock.com"),
    ).not.toBeInTheDocument();
    expect(
      within(portalsMenu).getByText("Northstate Main Zoom"),
    ).toBeInTheDocument();

    // Filter input narrows the portals list cleanly
    const filterInput = within(portalsMenu).getByLabelText(
      "Filter course links",
    );
    await user.type(filterInput, "zoom");
    expect(
      within(portalsMenu).getByText("Northstate Main Zoom"),
    ).toBeInTheDocument();
    expect(
      within(portalsMenu).queryByText("Follett Discover"),
    ).not.toBeInTheDocument();
  });
});
