import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  CommandPalette,
  SafeHighlightSnippet,
} from "../components/search/CommandPalette";
import { demoProvider } from "../lib/demo-provider";
import { ipc } from "../lib/ipc";
import type { SearchHit } from "../lib/types";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

describe("CommandPalette (Cmd+K) search, grouping, sanitization & keyboard navigation", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    useUiStore.getState().setCommandPaletteOpen(true);
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("finds text exclusively inside downloaded PDFs and opens on Enter", async () => {
    const user = userEvent.setup();
    const searchSpy = vi.spyOn(ipc, "searchQuery");
    renderWithQueryClient(<CommandPalette />);

    const input = screen.getByLabelText("Search vault query");

    // 1. Search a phrase that exists ONLY inside the harvested arXiv PDF
    await user.type(input, "scaled dot-product attention");

    const listbox = screen.getByRole("listbox", { name: "Search results" });
    const pdfOptions = await waitFor(() => {
      expect(searchSpy).toHaveBeenCalledWith(
        "scaled dot-product attention",
        expect.any(Object),
      );
      expect(
        screen.getByTestId("command-palette-result-count"),
      ).toBeInTheDocument();
      const opts = within(listbox).getAllByRole("option");
      expect(opts).toHaveLength(1);
      expect(
        within(listbox).getByText("Attention Is All You Need"),
      ).toBeInTheDocument();
      return opts;
    });
    expect(within(listbox).getByText("PDFs & Files")).toBeInTheDocument();
    expect(pdfOptions[0]).toHaveAttribute("aria-selected", "true");

    // 2. Broaden to a cross-kind query to verify grouping and ArrowDown + Enter navigation
    await user.clear(input);
    await user.type(input, "virtual memory");

    const multiOptions = await waitFor(() => {
      expect(searchSpy).toHaveBeenCalledWith(
        "virtual memory",
        expect.any(Object),
      );
      expect(
        screen.getByTestId("command-palette-result-count"),
      ).toBeInTheDocument();
      const opts = within(listbox).getAllByRole("option");
      expect(opts.length).toBeGreaterThanOrEqual(2);
      return opts;
    });
    expect(within(listbox).getByText("PDFs & Files")).toBeInTheDocument();
    expect(within(listbox).getByText("Canvas Pages")).toBeInTheDocument();

    expect(multiOptions[0]).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{ArrowDown}");
    expect(multiOptions[1]).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{Enter}");
    await waitFor(() => {
      expect(useUiStore.getState().commandPaletteOpen).toBe(false);
      expect(useUiStore.getState().inspectorStack.length).toBe(1);
    });
  });

  it("renders <mark> highlights safely while escaping arbitrary HTML tags", () => {
    renderWithQueryClient(
      <SafeHighlightSnippet snippet="<img src=x onerror=alert(1)> found <mark>allocator</mark> here" />,
    );
    const mark = screen.getByText("allocator");
    expect(mark.tagName).toBe("MARK");
    // Raw <img> tag must appear as escaped plain text, never an actual DOM <img>
    expect(document.querySelector("img")).toBeNull();
    expect(screen.getByText(/<img src=x/i)).toBeInTheDocument();
  });

  it("navigates external_submission_file (linked & standalone), external_submission_feedback, comment_attachment, and ed_standalone hits with zero NaN and zero openCourse(0)", async () => {
    const user = userEvent.setup();
    const cases: Array<{
      label: string;
      hit: SearchHit;
      assert: () => void;
    }> = [
      {
        label: "linked external_submission_file",
        hit: {
          entityKind: "submission",
          entityId: "external_submission_file:gs-f1",
          courseId: 101,
          courseLabel: "2025 Fall · CS 101",
          title: "Final Project Proposal — Graded Copy.pdf",
          snippet: "Rubric <mark>feedback</mark> on proposal",
          rank: 1,
          localPath:
            "2025 Fall/CS 101 - Intro to Systems/Assignments/Final Project Proposal/My Submission/Graded Copy.pdf",
          assetUrl: "locker-asset://localhost/graded.pdf",
          targetAssignmentId: 1003,
          externalSubmissionId: "gs-sub-1003",
        },
        assert: () => {
          const ui = useUiStore.getState();
          expect(ui.activeView).toBe("course");
          expect(ui.activeCourseId).toBe(101);
          expect(ui.activeCourseTab).toBe("my_work");
          const top = ui.inspectorStack.at(-1);
          expect(top?.kind).toBe("assignment");
          if (top?.kind === "assignment") {
            expect(top.assignmentId).toBe(1003);
            expect(Number.isNaN(top.assignmentId)).toBe(false);
          }
        },
      },
      {
        label: "standalone external_submission_file",
        hit: {
          entityKind: "submission",
          entityId: "external_submission_file:gs-standalone-f1",
          courseId: 0,
          courseLabel: "Fall 2025 · CS 4510",
          title: "HW 1 — Graded Copy.pdf",
          snippet: "DFA <mark>feedback</mark> standalone",
          rank: 1,
          localPath:
            "External/Gradescope/Fall 2025/CS 4510/HW 1/Graded Copy.pdf",
          assetUrl: "locker-asset://localhost/standalone.pdf",
          targetAssignmentId: null,
          externalSubmissionId: "gs-standalone-1",
        },
        assert: () => {
          const ui = useUiStore.getState();
          expect(ui.activeView).toBe("my_work");
          expect(ui.activeCourseId).not.toBe(0);
          const top = ui.inspectorStack.at(-1);
          expect(top?.kind).toBe("library_item");
          if (top?.kind === "library_item") {
            expect(top.item.filename).toBe("Graded Copy.pdf");
            expect(top.item.category).toBe("pdfs");
          }
        },
      },
      {
        label: "linked external_submission_feedback",
        hit: {
          entityKind: "submission",
          entityId: "external_submission_feedback:gs-sub-1003",
          courseId: 101,
          courseLabel: "2025 Fall · CS 101",
          title: "Final Project Proposal — Gradescope Feedback",
          snippet: "Bandwidth <mark>feedback</mark>",
          rank: 1,
          localPath:
            "2025 Fall/CS 101 - Intro to Systems/Assignments/Final Project Proposal/My Submission/Gradescope Feedback.md",
          assetUrl: null,
          targetAssignmentId: 1003,
          externalSubmissionId: "gs-sub-1003",
        },
        assert: () => {
          const ui = useUiStore.getState();
          expect(ui.activeCourseId).toBe(101);
          expect(ui.activeCourseTab).toBe("my_work");
          const top = ui.inspectorStack.at(-1);
          expect(top?.kind).toBe("assignment");
          if (top?.kind === "assignment") {
            expect(top.assignmentId).toBe(1003);
          }
        },
      },
      {
        label: "comment_attachment",
        hit: {
          entityKind: "submission",
          entityId: "comment_attachment:5501",
          courseId: 101,
          courseLabel: "2025 Fall · CS 101",
          title: "ta_annotated_notes.pdf",
          snippet: "TA <mark>feedback</mark> notes",
          rank: 1,
          localPath:
            "2025 Fall/CS 101 - Intro to Systems/Assignments/HW 01/ta_annotated_notes.pdf",
          assetUrl: "locker-asset://localhost/ta_notes.pdf",
          targetAssignmentId: 1001,
          externalSubmissionId: null,
        },
        assert: () => {
          const ui = useUiStore.getState();
          expect(ui.activeCourseId).toBe(101);
          expect(ui.activeCourseTab).toBe("my_work");
          const top = ui.inspectorStack.at(-1);
          expect(top?.kind).toBe("assignment");
          if (top?.kind === "assignment") {
            expect(top.assignmentId).toBe(1001);
          }
        },
      },
      {
        label: "standalone external post markdown",
        hit: {
          entityKind: "post",
          entityId: "external_post:link-1:901",
          courseId: 0,
          courseLabel: "Standalone · External Post",
          title: "Pointer Alignment Q&A",
          snippet: "Discussion <mark>feedback</mark>",
          rank: 1,
          localPath: "External/Posts/CS 101/Pointer Alignment Q&A.md",
          assetUrl: "locker-asset://localhost/external-post.md",
          targetAssignmentId: null,
          externalSubmissionId: null,
        },
        assert: () => {
          const ui = useUiStore.getState();
          expect(ui.activeCourseId).not.toBe(0);
          const top = ui.inspectorStack.at(-1);
          expect(top?.kind).toBe("library_item");
          if (top?.kind === "library_item") {
            expect(top.item.contentType).toBe("text/markdown");
            expect(top.item.localPath).toBe(
              "External/Posts/CS 101/Pointer Alignment Q&A.md",
            );
          }
        },
      },
    ];

    for (const c of cases) {
      useUiStore.getState().reset();
      useUiStore.getState().setCommandPaletteOpen(true);
      const openCourseSpy = vi.spyOn(useUiStore.getState(), "openCourse");

      const searchSpy = vi.spyOn(ipc, "searchQuery").mockResolvedValue({
        query: "feedback",
        totalHits: 1,
        elapsedMs: 2,
        hits: [c.hit],
      });

      const { unmount } = renderWithQueryClient(<CommandPalette />);
      const input = screen.getByLabelText("Search vault query");
      await user.type(input, "feedback");

      const listbox = screen.getByRole("listbox", { name: "Search results" });
      // Wait for the debounced full query to resolve and render its final option
      // so clicking cannot race with an intermediate prefix-query refetch/unmount.
      const option = await waitFor(() => {
        expect(searchSpy).toHaveBeenCalledWith("feedback", expect.any(Object));
        expect(
          screen.getByTestId("command-palette-result-count"),
        ).toBeInTheDocument();
        const opt = within(listbox).getByRole("option");
        expect(opt).toHaveTextContent(c.hit.title);
        return opt;
      });
      await user.click(option);

      await waitFor(() => {
        expect(useUiStore.getState().commandPaletteOpen).toBe(false);
      });

      // Never invoke openCourse(0, ...)
      for (const call of openCourseSpy.mock.calls) {
        expect(call[0]).toBeGreaterThan(0);
      }

      c.assert();
      unmount();
      vi.restoreAllMocks();
    }
  });
});
