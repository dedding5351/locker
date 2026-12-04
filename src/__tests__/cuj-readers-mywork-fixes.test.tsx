import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppShell } from "../components/layout/AppShell";
import { SplitInspector } from "../components/layout/SplitInspector";
import { CommandPalette } from "../components/search/CommandPalette";
import { AllReadingsView } from "../components/course/AllReadingsView";
import { CourseHub } from "../components/course/CourseHub";
import { LibraryTab } from "../components/course/LibraryTab";
import { ModulesTab } from "../components/course/ModulesTab";
import { MyWorkTab } from "../components/course/MyWorkTab";
import { OverviewTab } from "../components/course/OverviewTab";
import { GlobalMyWorkView } from "../components/my-work/GlobalMyWorkView";
import { AssignmentSubmissionSplit } from "../components/my-work/AssignmentSubmissionSplit";
import { ExternalSubmissionCard } from "../components/my-work/ExternalSubmissionCard";
import {
  CodeMarkdownReader,
  parseRfc4180Delimited,
} from "../components/readers/CodeMarkdownReader";
import { MarkdownLink } from "../components/readers/MarkdownLink";
import {
  PageArticleReader,
  decodeDataHtmlUrl,
  safePageMarkdownUrlTransform,
} from "../components/readers/PageArticleReader";
import { PdfReader } from "../components/readers/PdfReader";
import {
  ReferencedReadingsTray,
  getResourceStatusBadge,
} from "../components/readers/ReferencedReadingsTray";
import { demoProvider } from "../lib/demo-provider";
import { formatLibraryCategory, inferLibraryItemCategory } from "../lib/format";
import { ipc } from "../lib/ipc";
import type {
  AssignmentDetail,
  AssignmentWithSubmissionSummary,
  CourseOverview,
  ExternalSubmissionDto,
  GlobalSubmissionEntry,
  LibraryItem,
  LinkedResourceSummary,
  ModuleWithItems,
  PageDetail,
} from "../lib/types";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

const pdfjsMockState = vi.hoisted(() => ({
  getDocument: vi.fn(),
  textLayerRender: vi.fn(),
  textLayerInstances: [] as Array<{
    container: HTMLElement;
    viewport: { scale: number; width: number; height: number };
  }>,
}));

vi.mock("pdfjs-dist/legacy/build/pdf.mjs", () => {
  class MockTextLayer {
    container: HTMLElement;
    viewport: { scale: number; width: number; height: number };
    textContentSource: { items?: Array<{ str: string }> };

    constructor(params: {
      textContentSource: { items?: Array<{ str: string }> };
      container: HTMLElement;
      viewport: { scale: number; width: number; height: number };
    }) {
      this.container = params.container;
      this.viewport = params.viewport;
      this.textContentSource = params.textContentSource;
      pdfjsMockState.textLayerInstances.push({
        container: params.container,
        viewport: params.viewport,
      });
    }

    async render() {
      pdfjsMockState.textLayerRender(this.viewport.scale);
      const items = this.textContentSource?.items ?? [];
      for (const item of items) {
        const span = document.createElement("span");
        span.textContent = item.str;
        this.container.appendChild(span);
      }
    }

    cancel() {
      // no-op
    }
  }

  return {
    GlobalWorkerOptions: { workerSrc: "" },
    getDocument: pdfjsMockState.getDocument,
    TextLayer: MockTextLayer,
  };
});

function createMockPdfDoc(numPages = 3) {
  const getPage = vi.fn(async (pageNum: number) => ({
    getViewport: ({ scale }: { scale: number }) => ({
      scale,
      width: 612 * scale,
      height: 792 * scale,
      rotation: 0,
      rawDims: { pageWidth: 612, pageHeight: 792, pageX: 0, pageY: 0 },
    }),
    render: vi.fn(() => ({
      promise: Promise.resolve(),
      cancel: vi.fn(),
    })),
    getTextContent: vi.fn(async () => ({
      items: [{ str: `Selectable PDF text on page ${pageNum}` }],
      styles: {},
    })),
  }));

  return {
    numPages,
    getPage,
    cleanup: vi.fn(async () => undefined),
  };
}

describe("CUJ Readers, Course Hub, Split Inspector, My Work & Command Palette Fixes", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
    pdfjsMockState.getDocument.mockReset();
    pdfjsMockState.textLayerRender.mockReset();
    pdfjsMockState.textLayerInstances.length = 0;
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  // =========================================================================
  // BUG-M1: Navigating to a Course via Left Rail or Cmd+K never stays trapped
  // =========================================================================
  describe("BUG-M1: Course navigation clears expanded AssignmentSubmissionSplit", () => {
    it("clears inspectorExpanded and inspectorStack when clicking a different Course in LeftRail", async () => {
      const user = userEvent.setup();
      Object.defineProperty(window, "innerWidth", {
        writable: true,
        configurable: true,
        value: 1280,
      });

      renderWithQueryClient(<AppShell />);
      expect(await screen.findByText("Your Vault")).toBeInTheDocument();

      // Open CS 101 HW 01 in expanded inspector
      act(() => {
        useUiStore.getState().setActiveView("my_work");
        useUiStore.getState().openInspector(
          {
            kind: "assignment",
            assignmentId: 1001,
            courseId: 101,
            title: "HW 01 — Custom Memory Allocator",
          },
          { expanded: true },
        );
      });

      expect(await screen.findByTestId("split-inspector")).toHaveAttribute(
        "data-layout",
        "expanded",
      );
      expect(screen.queryByRole("main")).not.toBeInTheDocument();

      // Click PHIL 204 in Left Rail
      const rail = screen.getByRole("complementary", {
        name: "Primary navigation",
      });
      await user.click(within(rail).getByText("Epistemology & Ethics"));

      await waitFor(() => {
        const ui = useUiStore.getState();
        expect(ui.activeView).toBe("course");
        expect(ui.activeCourseId).toBe(204);
        expect(ui.inspectorExpanded).toBe(false);
        expect(ui.inspectorStack).toHaveLength(0);
      });
      expect(await screen.findByRole("main")).toBeInTheDocument();
      expect(
        screen.getByRole("heading", {
          level: 1,
          name: "Epistemology & Ethics",
        }),
      ).toBeInTheDocument();
    });

    it("closes expanded inspector when selecting a Course via CommandPalette (Cmd+K)", async () => {
      const user = userEvent.setup();
      useUiStore.getState().openCourse(101, "my_work");
      useUiStore.getState().openInspector(
        {
          kind: "assignment",
          assignmentId: 1001,
          courseId: 101,
          title: "HW 01 — Custom Memory Allocator",
        },
        { expanded: true },
      );
      useUiStore.getState().setCommandPaletteOpen(true);

      vi.spyOn(ipc, "searchQuery").mockResolvedValue({
        query: "epistemology",
        totalHits: 1,
        elapsedMs: 1,
        hits: [
          {
            entityKind: "course",
            entityId: "204",
            courseId: 204,
            courseLabel: "Fall 2025 · PHIL 204",
            title: "PHIL 204 — Epistemology & Ethics",
            snippet: "Course <mark>Epistemology</mark>",
            rank: 1,
            localPath: null,
            assetUrl: null,
          },
        ],
      });

      renderWithQueryClient(<CommandPalette />);
      const input = screen.getByLabelText("Search vault query");
      await user.type(input, "epistemology");

      const listbox = screen.getByRole("listbox", { name: "Search results" });
      const option = await within(listbox).findByRole("option");
      await user.click(option);

      await waitFor(() => {
        const ui = useUiStore.getState();
        expect(ui.activeView).toBe("course");
        expect(ui.activeCourseId).toBe(204);
        expect(ui.inspectorExpanded).toBe(false);
        expect(ui.inspectorStack).toHaveLength(0);
      });
    });
  });

  // =========================================================================
  // BUG-R1: PageArticleReader preserves locker:// inline links & opens them
  // =========================================================================
  describe("BUG-R1: PageArticleReader locker:// link transform & badges", () => {
    it("preserves locker:// and locker-asset:// URLs while neutralizing javascript:", () => {
      expect(safePageMarkdownUrlTransform("locker://file/file:5002")).toBe(
        "locker://file/file:5002",
      );
      expect(
        safePageMarkdownUrlTransform("locker://resource/res:attention-pdf"),
      ).toBe("locker://resource/res:attention-pdf");
      expect(
        safePageMarkdownUrlTransform("locker-asset://localhost/a.pdf"),
      ).toBe("locker-asset://localhost/a.pdf");
      expect(safePageMarkdownUrlTransform("javascript:alert(1)")).toBe("");
    });

    it("renders clickable locker:// inline reading links with badges and invokes handlers", async () => {
      const user = userEvent.setup();
      const onOpenFile = vi.fn();
      const onOpenResource = vi.fn();
      const onOpenPage = vi.fn();

      const pdfFile: LibraryItem = {
        id: "file:5002",
        courseId: 101,
        source: "canvas_file",
        title: "Lecture 04 — Virtual Memory",
        filename: "Lecture_04.pdf",
        contentType: "application/pdf",
        category: "pdfs",
        sizeBytes: 1_200_000,
        status: "downloaded",
        domain: null,
        originalUrl: null,
        localPath: "2025 Fall/CS 101/Files/Lecture_04.pdf",
        assetUrl: null,
        snapshotAssetUrl: null,
        readingTimeMin: null,
        discoveredVia: null,
        updatedAt: null,
      };
      const articleRes: LinkedResourceSummary = {
        id: "res:memory-hierarchy",
        courseId: 101,
        originalUrl: "https://systems-notes.edu/memory",
        finalUrl: "https://systems-notes.edu/memory",
        title: "Understanding Memory Hierarchy",
        anchorText: "Understanding Memory Hierarchy",
        domain: "systems-notes.edu",
        tier: "web_article",
        status: "archived",
        contentType: "text/html",
        sizeBytes: 18_420,
        localPath: "2025 Fall/CS 101/Readings/memory.md",
        assetUrl: null,
        snapshotAssetUrl: null,
        readingTimeMin: 8,
        httpStatus: 200,
        errorMessage: null,
        fetchedAt: null,
      };

      renderWithQueryClient(
        <PageArticleReader
          title="Week 4 Readings"
          courseId={101}
          bodyMarkdown={[
            "1. [Lecture 04](locker://file/file:5002)",
            "2. [Memory Guide](locker://resource/res:memory-hierarchy)",
            "3. [Syllabus Page](locker://page/101:syllabus)",
          ].join("\n")}
          referencedFiles={[pdfFile]}
          referencedResources={[articleRes]}
          onOpenFile={onOpenFile}
          onOpenResource={onOpenResource}
          onOpenPage={onOpenPage}
        />,
      );

      const fileLink = screen.getByRole("link", { name: "Lecture 04" });
      expect(fileLink).toHaveAttribute("href", "locker://file/file:5002");
      await user.click(fileLink);
      expect(onOpenFile).toHaveBeenCalledWith(pdfFile);

      const resLink = screen.getByRole("link", { name: "Memory Guide" });
      expect(resLink).toHaveAttribute(
        "href",
        "locker://resource/res:memory-hierarchy",
      );
      await user.click(resLink);
      expect(onOpenResource).toHaveBeenCalledWith(articleRes);

      const pageLink = screen.getByRole("link", { name: "Syllabus Page" });
      expect(pageLink).toHaveAttribute("href", "locker://page/101:syllabus");
      await user.click(pageLink);
      expect(onOpenPage).toHaveBeenCalledWith("101:syllabus");

      // Badges rendered inline next to each link
      const article = screen.getByRole("article");
      expect(within(article).getByText("PDF")).toBeInTheDocument();
      expect(within(article).getByText("Article")).toBeInTheDocument();
      expect(within(article).getByText("Page")).toBeInTheDocument();
    });
  });

  // =========================================================================
  // BUG-R2 & BUG-R4: PdfReader zoom aspect ratio, doc caching, TextLayer, keys
  // =========================================================================
  describe("BUG-R2 & BUG-R4: PdfReader rendering, zoom, caching, text layer & keyboard nav", () => {
    it("removes max-w-full, caches PDFDocumentProxy across turns/zooms, shrinks on Zoom out from Fit, renders TextLayer, and handles arrow keys from toolbar buttons", async () => {
      const user = userEvent.setup();
      const mockDoc = createMockPdfDoc(3);
      pdfjsMockState.getDocument.mockReturnValue({
        promise: Promise.resolve(mockDoc),
        destroy: vi.fn(async () => undefined),
      });

      const getContextSpy = vi
        .spyOn(HTMLCanvasElement.prototype, "getContext")
        .mockReturnValue({
          setTransform: vi.fn(),
        } as unknown as CanvasRenderingContext2D);

      const clientWidthSpy = vi
        .spyOn(HTMLElement.prototype, "clientWidth", "get")
        .mockReturnValue(560);

      try {
        renderWithQueryClient(
          <PdfReader
            title="Lecture 04.pdf"
            assetUrl="https://example.local/lecture04.pdf"
          />,
        );

        // Wait for initial load & page 1 render
        await waitFor(() => {
          expect(screen.getByText("1 / 3")).toBeInTheDocument();
          expect(
            screen.getByText("Selectable PDF text on page 1"),
          ).toBeInTheDocument();
        });

        // BUG-R2: Canvas must NOT have max-w-full class
        const canvas = document.querySelector("canvas") as HTMLCanvasElement;
        expect(canvas).not.toBeNull();
        expect(canvas.className).not.toContain("max-w-full");

        // Initial Fit width at 560px container => containerWidth = 512px (fitScale ~= 0.8366)
        const fitCanvasWidth = parseInt(canvas.style.width, 10);
        expect(fitCanvasWidth).toBe(512);

        // BUG-R4: TextLayer rendered with scale CSS variable
        const textLayer = screen.getByTestId("pdf-text-layer");
        expect(textLayer.textContent).toContain(
          "Selectable PDF text on page 1",
        );
        expect(
          Number(textLayer.style.getPropertyValue("--total-scale-factor")),
        ).toBeCloseTo(512 / 612, 2);

        // BUG-R4: Clicking Zoom out from Fit MUST make the page smaller than fit width
        await user.click(screen.getByRole("button", { name: "Zoom out" }));
        await waitFor(() => {
          const zoomedOutWidth = parseInt(canvas.style.width, 10);
          expect(zoomedOutWidth).toBeLessThan(fitCanvasWidth);
        });

        // BUG-R4: Clicking Next page + pressing ArrowRight while toolbar button is focused
        const nextBtn = screen.getByRole("button", { name: "Next page" });
        await user.click(nextBtn);
        await waitFor(() => {
          expect(screen.getByText("2 / 3")).toBeInTheDocument();
          expect(
            screen.getByText("Selectable PDF text on page 2"),
          ).toBeInTheDocument();
        });

        // Toolbar button retains focus -> ArrowRight advances to page 3
        nextBtn.focus();
        fireEvent.keyDown(nextBtn, { key: "ArrowRight" });
        await waitFor(() => {
          expect(screen.getByText("3 / 3")).toBeInTheDocument();
        });

        // ArrowLeft goes back to page 2
        fireEvent.keyDown(nextBtn, { key: "ArrowLeft" });
        await waitFor(() => {
          expect(screen.getByText("2 / 3")).toBeInTheDocument();
        });

        // ArrowLeft/Right on an <input> inside the container is ignored
        const tempInput = document.createElement("input");
        screen.getByRole("region").appendChild(tempInput);
        fireEvent.keyDown(tempInput, { key: "ArrowLeft" });
        expect(screen.getByText("2 / 3")).toBeInTheDocument();

        // BUG-R4: getDocument MUST have been called ONLY ONCE despite zoom + multiple page turns!
        expect(pdfjsMockState.getDocument).toHaveBeenCalledTimes(1);
      } finally {
        getContextSpy.mockRestore();
        clientWidthSpy.mockRestore();
      }
    });

    it("shifts focus to the PDF viewport when reaching page 1 or last page so arrow keys keep working", async () => {
      const user = userEvent.setup();
      const mockDoc = createMockPdfDoc(3);
      pdfjsMockState.getDocument.mockReturnValue({
        promise: Promise.resolve(mockDoc),
        destroy: vi.fn(async () => undefined),
      });

      const getContextSpy = vi
        .spyOn(HTMLCanvasElement.prototype, "getContext")
        .mockReturnValue({
          setTransform: vi.fn(),
        } as unknown as CanvasRenderingContext2D);

      const clientWidthSpy = vi
        .spyOn(HTMLElement.prototype, "clientWidth", "get")
        .mockReturnValue(560);

      try {
        renderWithQueryClient(
          <PdfReader
            title="Boundary Nav.pdf"
            assetUrl="https://example.local/boundary.pdf"
          />,
        );

        await waitFor(() => {
          expect(screen.getByText("1 / 3")).toBeInTheDocument();
        });

        const prevBtn = screen.getByRole("button", { name: "Previous page" });
        const nextBtn = screen.getByRole("button", { name: "Next page" });
        const viewport = screen.getByRole("region");

        // Click Next page to 2/3, then click Next page again to hit last page (3/3)
        await user.click(nextBtn);
        await waitFor(() => {
          expect(screen.getByText("2 / 3")).toBeInTheDocument();
        });
        expect(document.activeElement).toBe(nextBtn);

        await user.click(nextBtn);
        await waitFor(() => {
          expect(screen.getByText("3 / 3")).toBeInTheDocument();
        });
        expect(nextBtn).toBeDisabled();
        expect(document.activeElement).toBe(viewport);

        // Immediate ArrowLeft works seamlessly without needing to refocus the reader
        await user.keyboard("{ArrowLeft}");
        await waitFor(() => {
          expect(screen.getByText("2 / 3")).toBeInTheDocument();
        });

        // Also test hitting the last page via ArrowRight while Next page button is focused
        nextBtn.focus();
        await user.keyboard("{ArrowRight}");
        await waitFor(() => {
          expect(screen.getByText("3 / 3")).toBeInTheDocument();
        });
        expect(nextBtn).toBeDisabled();
        expect(document.activeElement).toBe(viewport);

        // Navigate back via Previous page clicks to hit page 1 boundary
        await user.click(prevBtn);
        await waitFor(() => {
          expect(screen.getByText("2 / 3")).toBeInTheDocument();
        });
        expect(document.activeElement).toBe(prevBtn);

        await user.click(prevBtn);
        await waitFor(() => {
          expect(screen.getByText("1 / 3")).toBeInTheDocument();
        });
        expect(prevBtn).toBeDisabled();
        expect(document.activeElement).toBe(viewport);

        // Immediate ArrowRight works seamlessly from page 1 boundary
        await user.keyboard("{ArrowRight}");
        await waitFor(() => {
          expect(screen.getByText("2 / 3")).toBeInTheDocument();
        });

        // Also test hitting page 1 via ArrowLeft while Previous page button is focused
        prevBtn.focus();
        await user.keyboard("{ArrowLeft}");
        await waitFor(() => {
          expect(screen.getByText("1 / 3")).toBeInTheDocument();
        });
        expect(prevBtn).toBeDisabled();
        expect(document.activeElement).toBe(viewport);

        await user.keyboard("{ArrowRight}");
        await waitFor(() => {
          expect(screen.getByText("2 / 3")).toBeInTheDocument();
        });
      } finally {
        getContextSpy.mockRestore();
        clientWidthSpy.mockRestore();
      }
    });
  });

  // =========================================================================
  // BUG-R3: SplitInspector keys reset reader state on same-type item switches
  // =========================================================================
  describe("BUG-R3: SplitInspector resets reader state across same-type item switches", () => {
    it("resets PageArticleReader view mode from Original HTML back to Clean Reader on page switch", async () => {
      const user = userEvent.setup();
      const pageA: PageDetail = {
        id: "101:page-a",
        courseId: 101,
        canvasPageId: 1,
        slug: "page-a",
        title: "Page A",
        htmlUrl: null,
        updatedAt: null,
        localMdPath: null,
        snapshotPath: null,
        snapshotAssetUrl: `data:text/html;charset=utf-8,${encodeURIComponent("<p>HTML A</p>")}`,
        bodyMarkdown: "Clean reader content A",
        isFrontPage: false,
        referencedFiles: [],
        referencedResources: [],
      };
      const pageB: PageDetail = {
        ...pageA,
        id: "101:page-b",
        slug: "page-b",
        title: "Page B",
        snapshotAssetUrl: `data:text/html;charset=utf-8,${encodeURIComponent("<p>HTML B</p>")}`,
        bodyMarkdown: "Clean reader content B",
      };

      vi.spyOn(ipc, "libraryGetPageDetail").mockImplementation(async (id) =>
        id === "101:page-a" ? pageA : pageB,
      );

      useUiStore.getState().openInspector({
        kind: "page",
        pageId: "101:page-a",
        courseId: 101,
        title: "Page A",
      });

      renderWithQueryClient(<SplitInspector />);
      expect(
        await screen.findByText("Clean reader content A"),
      ).toBeInTheDocument();

      // Switch Page A to Original HTML
      await user.click(screen.getByRole("tab", { name: /Original HTML/i }));
      expect(
        screen.getByTitle("Page A: Original HTML Snapshot"),
      ).toBeInTheDocument();

      // Switch to Page B -> must cleanly reset to Clean Reader (not Original HTML!)
      act(() => {
        useUiStore.getState().openInspector({
          kind: "page",
          pageId: "101:page-b",
          courseId: 101,
          title: "Page B",
        });
      });

      expect(
        await screen.findByText("Clean reader content B"),
      ).toBeInTheDocument();
      expect(
        screen.queryByTitle("Page B: Original HTML Snapshot"),
      ).not.toBeInTheDocument();
    });

    it("resets CodeMarkdownReader view mode from Source back to Rendered on file switch", async () => {
      const user = userEvent.setup();
      vi.spyOn(ipc, "libraryReadTextFile").mockImplementation(async (path) => {
        if (path.endsWith(".csv")) {
          return {
            content: "col,val\nalpha,1",
            language: "csv",
            sizeBytes: 15,
          };
        }
        return {
          content: "## Study Notes\n\nRendered paragraph body",
          language: "markdown",
          sizeBytes: 40,
        };
      });

      const csvItem: LibraryItem = {
        id: "file:csv-1",
        courseId: 101,
        source: "canvas_file",
        title: "benchmarks.csv",
        filename: "benchmarks.csv",
        contentType: "text/csv",
        category: "code_data",
        sizeBytes: 15,
        status: "downloaded",
        domain: null,
        originalUrl: null,
        localPath: "2025 Fall/CS 101/benchmarks.csv",
        assetUrl: null,
        snapshotAssetUrl: null,
        readingTimeMin: null,
        discoveredVia: null,
        updatedAt: null,
      };
      const mdItem: LibraryItem = {
        ...csvItem,
        id: "file:md-2",
        title: "study_guide.md",
        filename: "study_guide.md",
        contentType: "text/markdown",
        localPath: "2025 Fall/CS 101/study_guide.md",
      };

      useUiStore.getState().openInspector({
        kind: "library_item",
        item: csvItem,
        title: csvItem.title,
      });

      renderWithQueryClient(<SplitInspector />);
      expect(await screen.findByRole("table")).toBeInTheDocument();

      // Switch CSV to Source mode
      await user.click(screen.getByRole("tab", { name: "Source" }));
      expect(screen.queryByRole("table")).not.toBeInTheDocument();

      // Switch to Markdown -> must mount fresh in Rendered mode
      act(() => {
        useUiStore.getState().openInspector({
          kind: "library_item",
          item: mdItem,
          title: mdItem.title,
        });
      });

      expect(
        await screen.findByRole("heading", { name: "Study Notes" }),
      ).toBeInTheDocument();
    });
  });

  // =========================================================================
  // BUG-R5: LibraryTab & AllReadingsView sortDesc & global cross-course sort
  // =========================================================================
  describe("BUG-R5: LibraryTab & AllReadingsView sort descending for Size & Updated/Recent", () => {
    it("passes sortDesc: true for Size and Updated in LibraryTab", async () => {
      const user = userEvent.setup();
      const libSpy = vi.spyOn(ipc, "libraryGetCourseLibrary");

      renderWithQueryClient(<LibraryTab courseId={101} />);
      await screen.findByText("Attention Is All You Need");

      // Default sort is Name (sortDesc: false)
      expect(libSpy).toHaveBeenCalledWith(
        101,
        expect.objectContaining({ sortBy: "name", sortDesc: false }),
      );

      // Switch to Sort: Size -> sortDesc: true (largest first)
      await user.click(
        screen.getByRole("combobox", { name: "Sort course readings" }),
      );
      await user.click(
        await screen.findByRole("option", { name: "Sort: Size" }),
      );
      await waitFor(() => {
        expect(libSpy).toHaveBeenCalledWith(
          101,
          expect.objectContaining({ sortBy: "size", sortDesc: true }),
        );
      });

      // Switch to Sort: Updated -> sortDesc: true (newest first)
      await user.click(
        screen.getByRole("combobox", { name: "Sort course readings" }),
      );
      await user.click(
        await screen.findByRole("option", { name: "Sort: Updated" }),
      );
      await waitFor(() => {
        expect(libSpy).toHaveBeenCalledWith(
          101,
          expect.objectContaining({ sortBy: "date", sortDesc: true }),
        );
      });
    });

    it("globally sorts flattened multi-course items in AllReadingsView", async () => {
      const user = userEvent.setup();
      const makeItem = (
        id: string,
        courseId: number,
        title: string,
        sizeBytes: number | null,
        updatedAt: string | null,
      ): LibraryItem => ({
        id,
        courseId,
        source: "canvas_file",
        title,
        filename: `${title}.pdf`,
        contentType: "application/pdf",
        category: "pdfs",
        sizeBytes,
        status: "downloaded",
        domain: null,
        originalUrl: null,
        localPath: null,
        assetUrl: null,
        snapshotAssetUrl: null,
        readingTimeMin: null,
        discoveredVia: null,
        updatedAt,
      });

      vi.spyOn(ipc, "libraryListCourses").mockResolvedValue([
        {
          id: 101,
          institutionId: "inst-1",
          courseCode: "CS 101",
          name: "Intro to Systems",
          termId: 1,
          termName: "2026 Fall",
          enrollmentState: "active",
          workflowState: "available",
          startAt: null,
          endAt: null,
          instructorNames: [],
          accentHue: 220,
          selectedForSync: true,
          syncStatus: "synced",
          lastSyncedAt: null,
          modulesCount: 1,
          filesCount: 1,
          linkedResourcesCount: 0,
          assignmentsCount: 0,
          submissionsCount: 0,
          postsCount: 0,
        },
        {
          id: 204,
          institutionId: "inst-1",
          courseCode: "PHIL 204",
          name: "Epistemology",
          termId: 1,
          termName: "2026 Fall",
          enrollmentState: "active",
          workflowState: "available",
          startAt: null,
          endAt: null,
          instructorNames: [],
          accentHue: 180,
          selectedForSync: true,
          syncStatus: "synced",
          lastSyncedAt: null,
          modulesCount: 1,
          filesCount: 1,
          linkedResourcesCount: 0,
          assignmentsCount: 0,
          submissionsCount: 0,
          postsCount: 0,
        },
      ]);

      vi.spyOn(ipc, "libraryGetCourseLibrary").mockImplementation(
        async (courseId) => {
          if (courseId === 101) {
            return [
              makeItem(
                "small-101",
                101,
                "Small Systems Note",
                12_000,
                "2026-09-01T10:00:00Z",
              ),
              makeItem("bookmark-101", 101, "Zero Byte Bookmark", null, null),
            ];
          }
          return [
            makeItem(
              "huge-204",
              204,
              "Huge Philosophy Reader",
              5_500_000,
              "2026-10-15T12:00:00Z",
            ),
          ];
        },
      );

      renderWithQueryClient(<AllReadingsView />);
      await screen.findByText("Huge Philosophy Reader");

      // Sort: Size -> Huge Philosophy Reader (from course 204) must appear FIRST globally
      await user.click(screen.getByRole("combobox", { name: "Sort readings" }));
      await user.click(
        await screen.findByRole("option", { name: "Sort: Size" }),
      );

      await waitFor(() => {
        const rows = screen
          .getAllByRole("button")
          .filter((el) =>
            [
              "Huge Philosophy Reader",
              "Small Systems Note",
              "Zero Byte Bookmark",
            ].some((t) => el.textContent?.includes(t)),
          );
        expect(rows[0].textContent).toContain("Huge Philosophy Reader");
        expect(rows[1].textContent).toContain("Small Systems Note");
        expect(rows[2].textContent).toContain("Zero Byte Bookmark");
      });
    });
  });

  // =========================================================================
  // BUG-R6: Extension/MIME-aware badges & counts for downloaded non-PDFs
  // =========================================================================
  describe("BUG-R6: Extension/MIME-aware resource badges & counts", () => {
    it("labels downloaded CSV, PY, DOCX external resources accurately and excludes them from pdfCount", () => {
      const csvRes: LinkedResourceSummary = {
        id: "res:csv-1",
        courseId: 101,
        originalUrl: "https://data.edu/trace_metrics.csv",
        finalUrl: "https://data.edu/trace_metrics.csv",
        title: "Trace Metrics Dataset",
        anchorText: "trace_metrics.csv",
        domain: "data.edu",
        tier: "external_file",
        status: "downloaded",
        contentType: "text/csv",
        sizeBytes: 8_400,
        localPath: "2026 Fall/CS 101/Readings/trace_metrics.csv",
        assetUrl: null,
        snapshotAssetUrl: null,
        readingTimeMin: null,
        httpStatus: 200,
        errorMessage: null,
        fetchedAt: null,
      };
      const pyRes: LinkedResourceSummary = {
        ...csvRes,
        id: "res:py-2",
        originalUrl: "https://code.edu/analyze.py",
        finalUrl: "https://code.edu/analyze.py",
        title: "Analyzer Script",
        contentType: "text/x-python",
        localPath: "2026 Fall/CS 101/Readings/analyze.py",
      };
      const docxRes: LinkedResourceSummary = {
        ...csvRes,
        id: "res:docx-3",
        originalUrl: "https://docs.edu/rubric.docx",
        finalUrl: "https://docs.edu/rubric.docx",
        title: "Rubric Template",
        contentType:
          "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        localPath: "2026 Fall/CS 101/Readings/rubric.docx",
      };

      expect(getResourceStatusBadge("downloaded", csvRes).label).toBe(
        "CSV Saved",
      );
      expect(getResourceStatusBadge("downloaded", pyRes).label).toBe(
        "File Saved",
      );
      expect(getResourceStatusBadge("downloaded", docxRes).label).toBe(
        "DOCX Saved",
      );

      renderWithQueryClient(
        <ReferencedReadingsTray
          referencedResources={[csvRes, pyRes, docxRes]}
        />,
      );

      const tray = screen.getByTestId("referenced-readings-tray");
      expect(within(tray).getByText("CSV Saved")).toBeInTheDocument();
      expect(within(tray).getByText("File Saved")).toBeInTheDocument();
      expect(within(tray).getByText("DOCX Saved")).toBeInTheDocument();
      expect(within(tray).queryByText("PDF Saved")).not.toBeInTheDocument();
      expect(within(tray).getByText("3 files saved")).toBeInTheDocument();
      expect(within(tray).queryByText(/PDFs? saved/i)).not.toBeInTheDocument();
    });

    it("renders extension-aware inline badges in PageArticleReader", () => {
      const csvRes: LinkedResourceSummary = {
        id: "res:csv-inline",
        courseId: 101,
        originalUrl: "https://data.edu/metrics.csv",
        finalUrl: null,
        title: "Metrics CSV",
        anchorText: null,
        domain: "data.edu",
        tier: "external_file",
        status: "downloaded",
        contentType: "text/csv",
        sizeBytes: 1024,
        localPath: "2026 Fall/CS 101/metrics.csv",
        assetUrl: null,
        snapshotAssetUrl: null,
        readingTimeMin: null,
        httpStatus: 200,
        errorMessage: null,
        fetchedAt: null,
      };
      const pyRes: LinkedResourceSummary = {
        ...csvRes,
        id: "res:py-inline",
        originalUrl: "https://code.edu/run.py",
        title: "Run Script",
        contentType: "text/x-python",
        localPath: "2026 Fall/CS 101/run.py",
      };

      renderWithQueryClient(
        <PageArticleReader
          title="Lab Data"
          courseId={101}
          bodyMarkdown="[Metrics](locker://resource/res:csv-inline) and [Script](locker://resource/res:py-inline)"
          referencedResources={[csvRes, pyRes]}
        />,
      );

      const article = screen.getByRole("article");
      expect(within(article).getByText("CSV")).toBeInTheDocument();
      expect(within(article).getByText("File")).toBeInTheDocument();
      expect(within(article).queryByText("PDF")).not.toBeInTheDocument();
    });
  });

  // =========================================================================
  // BUG-R7: Original HTML snapshot srcDoc decoding & no src/srcDoc race
  // =========================================================================
  describe("BUG-R7: Original HTML snapshot decoding and asset fetch ordering", () => {
    it("decodes percent-encoded and base64 data:text/html URLs into srcDoc without src attribute", async () => {
      const user = userEvent.setup();
      const rawHtml =
        '<p><a href="#" data-locker-kind="file" data-locker-id="file:5002">Lecture 04</a></p>';
      expect(
        decodeDataHtmlUrl(
          `data:text/html;charset=utf-8,${encodeURIComponent(rawHtml)}`,
        ),
      ).toBe(rawHtml);
      expect(decodeDataHtmlUrl(`data:text/html;base64,${btoa(rawHtml)}`)).toBe(
        rawHtml,
      );

      renderWithQueryClient(
        <PageArticleReader
          title="Week 4 Readings"
          courseId={101}
          bodyMarkdown="Body"
          snapshotAssetUrl={`data:text/html;charset=utf-8,${encodeURIComponent(rawHtml)}`}
        />,
      );

      await user.click(screen.getByRole("tab", { name: /Original HTML/i }));
      const iframe = screen.getByTitle(
        "Week 4 Readings: Original HTML Snapshot",
      ) as HTMLIFrameElement;
      expect(iframe.getAttribute("src")).toBeNull();
      expect(iframe.getAttribute("srcdoc")).toBe(rawHtml);
    });

    it("waits for locker-asset snapshot fetch instead of racing src against srcDoc", async () => {
      const user = userEvent.setup();
      let resolveFetch!: (html: string) => void;
      const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(
        () =>
          new Promise((resolve) => {
            resolveFetch = (html: string) =>
              resolve(new Response(html, { status: 200 }));
          }),
      );

      try {
        renderWithQueryClient(
          <PageArticleReader
            title="Asset Snapshot Page"
            courseId={101}
            bodyMarkdown="Body"
            snapshotAssetUrl="http://locker-asset.localhost/pages/snap.html"
          />,
        );

        await user.click(screen.getByRole("tab", { name: /Original HTML/i }));

        // While fetch is pending, iframe MUST NOT mount with src=snapshotAssetUrl
        expect(
          screen.getByTestId("snapshot-loading-state"),
        ).toBeInTheDocument();
        expect(
          screen.queryByTitle("Asset Snapshot Page: Original HTML Snapshot"),
        ).not.toBeInTheDocument();

        // Resolve fetch -> iframe mounts cleanly with srcDoc and no src attribute
        act(() => {
          resolveFetch("<article>Fetched Local Snapshot</article>");
        });

        const iframe = (await screen.findByTitle(
          "Asset Snapshot Page: Original HTML Snapshot",
        )) as HTMLIFrameElement;
        expect(iframe.getAttribute("src")).toBeNull();
        expect(iframe.getAttribute("srcdoc")).toBe(
          "<article>Fetched Local Snapshot</article>",
        );
      } finally {
        fetchSpy.mockRestore();
      }
    });
  });

  // =========================================================================
  // BUG-R8: ModulesTab derives category from file extension/MIME
  // =========================================================================
  describe("BUG-R8: ModulesTab derives Canvas file category accurately", () => {
    it("opens .docx, .csv, and .pptx module files with accurate categories instead of hardcoded pdfs", async () => {
      const user = userEvent.setup();
      const modules: ModuleWithItems[] = [
        {
          id: 1,
          courseId: 204,
          name: "Week 1",
          position: 1,
          published: true,
          items: [
            {
              id: 10,
              moduleId: 1,
              courseId: 204,
              title: "Seminar Discussion Prompts.docx",
              itemType: "File",
              position: 1,
              indent: 0,
              contentId: 9002,
              pageUrl: null,
              pageId: null,
              externalUrl: null,
              linkedResourceId: null,
              localStatus: "downloaded",
              contentType:
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
              localPath:
                "2026 Fall/PHIL 204/Files/Seminar_Discussion_Prompts.docx",
              assetUrl: null,
            },
            {
              id: 11,
              moduleId: 1,
              courseId: 204,
              title: "benchmarks.csv",
              itemType: "File",
              position: 2,
              indent: 0,
              contentId: 9003,
              pageUrl: null,
              pageId: null,
              externalUrl: null,
              linkedResourceId: null,
              localStatus: "downloaded",
              contentType: "text/csv",
              localPath: "2026 Fall/PHIL 204/Files/benchmarks.csv",
              assetUrl: null,
            },
          ],
        },
      ];

      vi.spyOn(ipc, "libraryGetCourseModules").mockResolvedValue(modules);
      expect(
        inferLibraryItemCategory("application/vnd.ms-powerpoint", "deck.pptx"),
      ).toBe("slides");
      expect(inferLibraryItemCategory("image/png", "diagram.png")).toBe(
        "images_media",
      );

      renderWithQueryClient(<ModulesTab courseId={204} />);
      await user.click(
        await screen.findByText("Seminar Discussion Prompts.docx"),
      );

      let top = useUiStore.getState().inspectorStack.at(-1);
      expect(top?.kind).toBe("library_item");
      if (top?.kind === "library_item") {
        expect(top.item.category).toBe("documents");
      }
      expect(useUiStore.getState().recentOpened[0]?.kindLabel).toBe("File");

      await user.click(screen.getByText("benchmarks.csv"));
      top = useUiStore.getState().inspectorStack.at(-1);
      if (top?.kind === "library_item") {
        expect(top.item.category).toBe("code_data");
      }
    });
  });

  // =========================================================================
  // BUG-R9: CodeMarkdownReader RFC-4180 CSV, click-to-sort, >200 row banner
  // =========================================================================
  describe("BUG-R9: CodeMarkdownReader CSV parser, sortable headers & truncation banner", () => {
    it("parses quoted commas and escaped quotes per RFC-4180, supports sorting, and shows truncation notice beyond 200 rows", async () => {
      const user = userEvent.setup();
      const parsed = parseRfc4180Delimited(
        'Name,Note,Score\n"Smith, Jane","Said ""hello, world""",95.5\n"Doe, John","Plain note",82.0\n',
        ",",
      );
      expect(parsed).toEqual([
        ["Name", "Note", "Score"],
        ["Smith, Jane", 'Said "hello, world"', "95.5"],
        ["Doe, John", "Plain note", "82.0"],
      ]);

      const lines = [
        "Name,Score,Note",
        '"Zeta, A",10.5%,"Quoted ""note"", with comma"',
        '"Alpha, B",99.2%,"Second row"',
      ];
      for (let i = 1; i <= 248; i += 1) {
        lines.push(`"Student ${i}",${(i % 90) + 1}.0%,"Row ${i}"`);
      }

      vi.spyOn(ipc, "libraryReadTextFile").mockResolvedValue({
        content: lines.join("\n"),
        language: "csv",
        sizeBytes: 12_000,
      });

      renderWithQueryClient(
        <CodeMarkdownReader
          title="grades.csv"
          localPath="2026 Fall/CS 101/grades.csv"
        />,
      );

      const notice = await screen.findByTestId("csv-truncation-notice");
      expect(notice).toHaveTextContent("Showing first 200 of 250 rows");

      const table = screen.getByRole("table");
      expect(table.querySelectorAll("tbody tr")).toHaveLength(200);
      expect(within(table).getByText("Zeta, A")).toBeInTheDocument();
      expect(
        within(table).getByText('Quoted "note", with comma'),
      ).toBeInTheDocument();

      // Click Score header -> ascending (1.0% first), click again -> descending (99.2% first)
      const scoreBtn = within(table).getByRole("button", { name: "Score" });
      await user.click(scoreBtn);
      expect(scoreBtn.closest("th")).toHaveAttribute("aria-sort", "ascending");
      expect(table.querySelector("tbody tr td:nth-child(2)")?.textContent).toBe(
        "1.0%",
      );

      await user.click(scoreBtn);
      expect(scoreBtn.closest("th")).toHaveAttribute("aria-sort", "descending");
      expect(table.querySelector("tbody tr td:nth-child(2)")?.textContent).toBe(
        "99.2%",
      );
    });
  });

  // =========================================================================
  // BUG-R10.2/10.3 & BUG-8: Media pill, Study Notebooks wrap, single-h1
  // =========================================================================
  describe("BUG-R10.2/10.3 & BUG-8: Media pill, Study Notebooks middot fix & single h1", () => {
    it("includes Media pill in AllReadingsView and consistent Title Case category labels", async () => {
      expect(formatLibraryCategory("code_data")).toBe("Code & Data");
      expect(formatLibraryCategory("images_media")).toBe("Media");

      renderWithQueryClient(<AllReadingsView />);
      const group = await screen.findByRole("group", {
        name: "Reading category filters",
      });
      expect(
        within(group).getByRole("button", { name: "Media" }),
      ).toBeInTheDocument();
      expect(
        within(group).getByRole("button", { name: "Code & Data" }),
      ).toBeInTheDocument();
    });

    it("renders Course Syllabus as h2 (single h1 on CourseHub) and omits orphan middot spans in Study Notebooks chip", async () => {
      const overview: CourseOverview = {
        course: {
          id: 101,
          institutionId: "inst-1",
          courseCode: "CS 101",
          name: "Intro to Systems",
          termId: 1,
          termName: "2026 Fall",
          enrollmentState: "active",
          workflowState: "available",
          startAt: null,
          endAt: null,
          instructorNames: ["Prof. Elena Vance"],
          accentHue: 220,
          selectedForSync: true,
          syncStatus: "synced",
          lastSyncedAt: null,
          modulesCount: 2,
          filesCount: 4,
          linkedResourcesCount: 3,
          assignmentsCount: 3,
          submissionsCount: 2,
          postsCount: 2,
        },
        syllabusMarkdown: "## Grading\n\n50% Labs, 50% Exams.",
        syllabusMdPath: null,
        syllabusSnapshotAssetUrl: null,
        syllabusReferencedResources: [],
        latestAnnouncements: [],
        recentFiles: [],
        vaultCourseRelativePath: null,
        externalTools: [],
      };

      vi.spyOn(ipc, "notebookListCourseNotebooks").mockResolvedValue([
        {
          id: "nb-1",
          courseId: 101,
          title: "CS 101 Exam Prep Notebook",
          deliveryMode: "gemini_api",
          webUrl: "https://notebook.google.com/nb-1",
          localPackPath: null,
          scopeKind: "full_course",
          scopeLabel: "Full course",
          planTier: "free",
          sourceCount: 5,
          sourceCap: 50,
          totalWordEstimate: 12_000,
          status: "synced",
          pendingNewCount: 2,
          pendingModifiedCount: 0,
          lastExportedAt: "2026-10-01T12:00:00Z",
          createdAt: "2026-09-15T12:00:00Z",
        },
      ]);

      const { unmount } = renderWithQueryClient(
        <OverviewTab overview={overview} />,
      );
      const chip = await screen.findByTestId("overview-notebook-chip-nb-1");
      expect(chip.textContent).not.toContain("·");
      expect(
        screen.getByRole("heading", { level: 2, name: "Course Syllabus" }),
      ).toBeInTheDocument();
      expect(
        screen.queryByRole("heading", { level: 1, name: "Course Syllabus" }),
      ).not.toBeInTheDocument();
      unmount();

      // Verify full CourseHub renders exactly ONE <h1>
      renderWithQueryClient(<CourseHub courseId={101} />);
      expect(
        await screen.findByRole("heading", {
          level: 2,
          name: "Course Syllabus",
        }),
      ).toBeInTheDocument();
      const h1s = screen.getAllByRole("heading", { level: 1 });
      expect(h1s).toHaveLength(1);
    });
  });

  // =========================================================================
  // BUG-M2, BUG-M4, BUG-M6, BUG-M7, BUG-M8
  // =========================================================================
  describe("BUG-M2, BUG-M4, BUG-M6, BUG-M7, BUG-M8: My Work, Submissions, MarkdownLink & CommandPalette", () => {
    it("BUG-M2, BUG-M4, BUG-M6, BUG-M8: canonical term filter, Missing/Late badges, Sort, Pending review, Clear filters, and single Link Course button", async () => {
      const user = userEvent.setup();
      const entries: GlobalSubmissionEntry[] = [
        {
          submissionId: 1,
          assignmentId: 1001,
          assignmentName: "Alpha Canvas Homework",
          courseId: 101,
          courseCode: "CS 101",
          courseName: "Intro to Systems",
          termName: "2026 Fall",
          dueAt: "2026-10-05T23:59:00Z",
          submittedAt: "2026-10-05T18:00:00Z",
          workflowState: "graded",
          submissionType: "online_upload",
          score: 88,
          pointsPossible: 100,
          grade: "88",
          late: false,
          missing: false,
          attachments: [],
          commentsCount: 0,
        },
        {
          submissionId: -1001,
          assignmentId: -1001,
          assignmentName: "Zeta Standalone Gradescope HW",
          courseId: 0,
          courseCode: "CS 4510",
          courseName: "Automata",
          termName: "Fall 2026",
          dueAt: null,
          submittedAt: "2026-10-12T18:00:00Z",
          workflowState: "graded",
          submissionType: "external_tool",
          submittedUrl: "https://www.gradescope.com/courses/45109",
          score: 96,
          pointsPossible: 100,
          grade: null,
          late: false,
          missing: false,
          attachments: [],
          commentsCount: 0,
          externalPlatform: "gradescope",
          externalSubmissionCount: 1,
          externalSubmissionId: "gs-standalone-1",
          isStandaloneExternal: true,
        },
        {
          submissionId: 2,
          assignmentId: 1002,
          assignmentName: "Missing Zero-Score Quiz",
          courseId: 101,
          courseCode: "CS 101",
          courseName: "Intro to Systems",
          termName: "2026 Fall",
          dueAt: "2026-10-01T23:59:00Z",
          submittedAt: null,
          workflowState: "graded",
          submissionType: "online_quiz",
          score: 0,
          pointsPossible: 100,
          grade: "0",
          late: false,
          missing: true,
          attachments: [],
          commentsCount: 0,
        },
        {
          submissionId: 3,
          assignmentId: 1003,
          assignmentName: "Late Submitted Essay",
          courseId: 204,
          courseCode: "PHIL 204",
          courseName: "Epistemology",
          termName: "Summer 2025",
          dueAt: "2025-07-10T23:59:00Z",
          submittedAt: "2025-07-11T08:00:00Z",
          workflowState: "submitted",
          submissionType: "online_upload",
          score: null,
          pointsPossible: 100,
          grade: null,
          late: true,
          missing: false,
          attachments: [],
          commentsCount: 0,
        },
        {
          submissionId: 4,
          assignmentId: 1004,
          assignmentName: "Pending Review Seminar Paper",
          courseId: 204,
          courseCode: "PHIL 204",
          courseName: "Epistemology",
          termName: "2026 Fall",
          dueAt: "2026-10-14T23:59:00Z",
          submittedAt: "2026-10-14T15:00:00Z",
          workflowState: "pending_review",
          submissionType: "online_upload",
          score: null,
          pointsPossible: 50,
          grade: null,
          late: false,
          missing: false,
          attachments: [],
          commentsCount: 0,
        },
      ];

      vi.spyOn(ipc, "libraryListCourses").mockResolvedValue([
        {
          id: 101,
          institutionId: "inst-1",
          courseCode: "CS 101",
          name: "Intro to Systems",
          termId: 1,
          termName: "2026 Fall",
          enrollmentState: "active",
          workflowState: "available",
          startAt: null,
          endAt: null,
          instructorNames: [],
          accentHue: 220,
          selectedForSync: true,
          syncStatus: "synced",
          lastSyncedAt: null,
          modulesCount: 1,
          filesCount: 1,
          linkedResourcesCount: 0,
          assignmentsCount: 2,
          submissionsCount: 2,
          postsCount: 0,
        },
      ]);

      vi.spyOn(ipc, "libraryGetGlobalMyWork").mockImplementation(
        async (filter) => {
          let list = [...entries];
          if (filter?.termNames && filter.termNames.length > 0) {
            const allowed = new Set(
              filter.termNames.map((t) => t.trim().toLowerCase()),
            );
            list = list.filter((e) =>
              allowed.has(e.termName.trim().toLowerCase()),
            );
          }
          if (filter?.query) {
            const q = filter.query.toLowerCase();
            list = list.filter((e) =>
              e.assignmentName.toLowerCase().includes(q),
            );
          }
          return list;
        },
      );

      renderWithQueryClient(<GlobalMyWorkView />);
      await screen.findByText("Zeta Standalone Gradescope HW");

      // BUG-M4: Missing zero-score row renders destructive Missing + destructive 0/100 (NOT green success)
      const missingRow = screen.getByTestId("global-submission-row-2");
      expect(within(missingRow).getByText("Missing")).toBeInTheDocument();
      const zeroScoreBadge = within(missingRow).getByText("0/100");
      expect(zeroScoreBadge.className).not.toContain("--status-success");
      expect(zeroScoreBadge.className).toContain("--status-error");

      // BUG-M4: Late submitted row renders BOTH Late and Submitted badges
      const lateRow = screen.getByTestId("global-submission-row-3");
      expect(within(lateRow).getByText("Late")).toBeInTheDocument();
      expect(within(lateRow).getByText("Submitted")).toBeInTheDocument();

      // BUG-M8: Expanding standalone row has ONLY ONE Link Course button (no duplicate)
      const standaloneRow = screen.getByTestId(
        "global-submission-row-ext-gs-standalone-1",
      );
      await user.click(
        within(standaloneRow).getByText("Zeta Standalone Gradescope HW"),
      );
      expect(
        await screen.findByTestId(
          "standalone-detail-panel-ext-gs-standalone-1",
        ),
      ).toBeInTheDocument();
      expect(
        within(standaloneRow).getAllByRole("button", { name: /Link Course/i }),
      ).toHaveLength(1);

      // BUG-M2: Term dropdown includes standalone-only "Summer 2025" AND filtering by "Fall 2026" retains BOTH "2026 Fall" AND "Fall 2026"!
      const termSelect = screen.getByLabelText("Filter by term");
      expect(
        within(termSelect).getByRole("option", { name: "Summer 2025" }),
      ).toBeInTheDocument();
      await user.selectOptions(termSelect, "Fall 2026");
      expect(
        await screen.findByText("Alpha Canvas Homework"),
      ).toBeInTheDocument();
      expect(
        screen.getByText("Zeta Standalone Gradescope HW"),
      ).toBeInTheDocument();
      expect(
        screen.queryByText("Late Submitted Essay"),
      ).not.toBeInTheDocument();

      // BUG-M6: Sort by Score puts 96/100 before 88/100
      await user.selectOptions(
        screen.getByLabelText("Sort submissions"),
        "score",
      );
      const sortedRows = screen.getAllByTestId(/^global-submission-row-/);
      expect(sortedRows[0].textContent).toContain(
        "Zeta Standalone Gradescope HW",
      );
      expect(sortedRows[1].textContent).toContain("Alpha Canvas Homework");

      // BUG-M6: Filter by Pending review status
      await user.selectOptions(
        screen.getByLabelText("Filter by grade status"),
        "pending_review",
      );
      expect(
        await screen.findByText("Pending Review Seminar Paper"),
      ).toBeInTheDocument();
      expect(
        screen.queryByText("Alpha Canvas Homework"),
      ).not.toBeInTheDocument();

      // BUG-M6: Empty state provides working Clear filters button
      await user.type(
        screen.getByLabelText("Filter submissions"),
        "nonexistent-xyz",
      );
      expect(
        await screen.findByText("No matching submissions"),
      ).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Clear filters" }));
      expect(
        await screen.findByText("Late Submitted Essay"),
      ).toBeInTheDocument();
    });

    it("BUG-M6: Course MyWorkTab renders compact search, status filter, and sort controls", async () => {
      const user = userEvent.setup();
      const courseAssignments: AssignmentWithSubmissionSummary[] = [
        {
          id: 1,
          courseId: 101,
          name: "HW 01 — Allocator",
          htmlUrl: null,
          dueAt: "2026-10-01T23:59:00Z",
          pointsPossible: 100,
          submissionTypes: ["online_upload"],
          updatedAt: null,
          localMdPath: null,
          submissionId: 10,
          workflowState: "graded",
          submissionType: "online_upload",
          submittedAt: "2026-10-01T12:00:00Z",
          score: 95,
          grade: "95",
          late: false,
          missing: false,
          attachmentNames: ["allocator.c"],
          commentsCount: 0,
        },
        {
          id: 2,
          courseId: 101,
          name: "Quiz 02 — Paging",
          htmlUrl: null,
          dueAt: "2026-10-10T23:59:00Z",
          pointsPossible: 20,
          submissionTypes: ["online_quiz"],
          updatedAt: null,
          localMdPath: null,
          submissionId: 11,
          workflowState: "pending_review",
          submissionType: "online_quiz",
          submittedAt: "2026-10-10T12:00:00Z",
          score: null,
          grade: null,
          late: false,
          missing: false,
          attachmentNames: [],
          commentsCount: 0,
        },
      ];
      vi.spyOn(ipc, "libraryGetCourseAssignments").mockResolvedValue(
        courseAssignments,
      );
      vi.spyOn(ipc, "connectorListExternalSubmissions").mockResolvedValue([]);

      renderWithQueryClient(<MyWorkTab courseId={101} />);
      expect(await screen.findByText("HW 01 — Allocator")).toBeInTheDocument();

      await user.selectOptions(
        screen.getByLabelText("Filter course assignments by status"),
        "pending_review",
      );
      expect(screen.getByText("Quiz 02 — Paging")).toBeInTheDocument();
      expect(screen.queryByText("HW 01 — Allocator")).not.toBeInTheDocument();

      await user.type(
        screen.getByLabelText("Filter course assignments"),
        "does-not-match",
      );
      await user.click(screen.getByRole("button", { name: "Clear filters" }));
      expect(screen.getByText("HW 01 — Allocator")).toBeInTheDocument();
    });

    it("BUG-M7: CommandPalette does not show '0 results' when Quick Actions match", async () => {
      const user = userEvent.setup();
      useUiStore.getState().setCommandPaletteOpen(true);
      vi.spyOn(ipc, "searchQuery").mockResolvedValue({
        query: "add account",
        totalHits: 0,
        elapsedMs: 1,
        hits: [],
      });

      renderWithQueryClient(<CommandPalette />);
      const input = screen.getByLabelText("Search vault query");
      await user.type(input, "add account");

      const count = await screen.findByTestId("command-palette-result-count");
      expect(count.textContent).not.toContain("0 results");
      expect(count.textContent).toContain("1 quick action");
    });

    it("BUG-M8: MarkdownLink renders blocked unsafe/relative links as muted <span>, AssignmentSubmissionSplit has independent wide-scroll panes, and ExternalSubmissionCard wraps questionTitle", async () => {
      renderWithQueryClient(
        <div>
          <MarkdownLink href="javascript:alert(1)">Bad JS</MarkdownLink>
          <MarkdownLink href="./relative/file">Relative Path</MarkdownLink>
          <MarkdownLink href="https://example.edu">Safe External</MarkdownLink>
        </div>,
      );

      const jsEl = screen.getByText("Bad JS");
      expect(jsEl.tagName).toBe("SPAN");
      expect(jsEl).toHaveAttribute("data-blocked-link", "true");
      expect(jsEl.className).toContain("text-muted-foreground");

      const relEl = screen.getByText("Relative Path");
      expect(relEl.tagName).toBe("SPAN");
      expect(relEl).toHaveAttribute("data-blocked-link", "true");

      const extEl = screen.getByRole("link", { name: "Safe External" });
      expect(extEl.tagName).toBe("A");

      // AssignmentSubmissionSplit independent scroll panes
      const { unmount } = renderWithQueryClient(
        <AssignmentSubmissionSplit assignmentId={1001} />,
      );
      const promptPane = await screen.findByTestId("assignment-prompt-pane");
      const subPane = screen.getByTestId("assignment-submission-pane");
      expect(promptPane.className).toContain("@3xl:overflow-y-auto");
      expect(subPane.className).toContain("@3xl:overflow-y-auto");
      unmount();

      // ExternalSubmissionCard questionTitle wraps cleanly (no whitespace-nowrap)
      const extSub: ExternalSubmissionDto = {
        id: "gs-1",
        courseId: 101,
        assignmentId: 1001,
        platform: "gradescope",
        externalAssignmentId: "ext-1",
        title: "HW 01",
        status: "graded",
        score: 95,
        maxScore: 100,
        submittedAt: "2026-10-01T12:00:00Z",
        rubricJson: JSON.stringify({
          items: [
            {
              id: "r1",
              question_title: "Q1: Very Long Question Title That Should Wrap",
              description: "Correct coalescing logic",
              weight: 10,
              applied: true,
            },
          ],
        }),
        autograderJson: null,
        regradesJson: null,
        sourceUrl: null,
        feedbackMdPath: null,
        files: [],
      };
      renderWithQueryClient(
        <ExternalSubmissionCard
          submission={extSub}
          courseId={101}
          onPreviewFile={vi.fn()}
        />,
      );
      const qCell = screen.getByText(
        "Q1: Very Long Question Title That Should Wrap",
      );
      expect(qCell.className).not.toContain("whitespace-nowrap");
    });
  });

  // =========================================================================
  // Undownloaded & failed PDF / submission attachment status & recovery UI
  // =========================================================================
  describe("Undownloaded and failed PDF preview & attachment UI", () => {
    it("shows download failure status, error details, and Retry Course Sync in PdfReader instead of demo-mode copy", async () => {
      const user = userEvent.setup();
      const syncStartSpy = vi.spyOn(ipc, "syncStart").mockResolvedValue({
        runId: "run-retry-1",
      });
      const refreshStatusSpy = vi
        .spyOn(useSyncStore.getState(), "refreshStatus")
        .mockResolvedValue(undefined);
      const refreshAutoSpy = vi
        .spyOn(useSyncStore.getState(), "refreshAutoStatus")
        .mockResolvedValue(undefined);

      try {
        renderWithQueryClient(
          <PdfReader
            title="IMG_0351-combined_1.pdf"
            assetUrl={null}
            localPath={null}
            sizeBytes={294912}
            downloadStatus="failed"
            errorMessage="Failed to download `IMG_0351-combined_1.pdf`: Canvas file download request failed (Too many open files)"
            courseId={41000}
          />,
        );

        expect(screen.getByText("Download failed")).toBeInTheDocument();
        expect(screen.getByTestId("pdf-error-message")).toHaveTextContent(
          "Too many open files",
        );
        expect(
          screen.queryByText(/Inline PDF\.js canvas rendering activates/i),
        ).not.toBeInTheDocument();

        await user.click(
          screen.getByRole("button", { name: /Retry Course Sync/i }),
        );
        await waitFor(() => {
          expect(syncStartSpy).toHaveBeenCalledWith([41000]);
        });
        expect(useUiStore.getState().syncDrawerOpen).toBe(true);
      } finally {
        syncStartSpy.mockRestore();
        refreshStatusSpy.mockRestore();
        refreshAutoSpy.mockRestore();
      }
    });

    it("shows pending download state without demo-mode copy and falls back to desktop copy in Tauri runtime", () => {
      const { unmount } = renderWithQueryClient(
        <PdfReader
          title="Syllabus.pdf"
          assetUrl={null}
          localPath={null}
          downloadStatus="pending"
          courseId={41000}
        />,
      );
      expect(screen.getByText("Not downloaded")).toBeInTheDocument();
      expect(
        screen.getByRole("button", { name: /^Sync Course$/i }),
      ).toBeInTheDocument();
      expect(
        screen.queryByText(/Inline PDF\.js canvas rendering activates/i),
      ).not.toBeInTheDocument();
      unmount();

      // Browser/demo fallback still shows demo copy when outside Tauri with no status
      const { unmount: unmountBrowser } = renderWithQueryClient(
        <PdfReader title="Demo.pdf" assetUrl={null} localPath={null} />,
      );
      expect(
        screen.getByText(/Inline PDF\.js canvas rendering activates/i),
      ).toBeInTheDocument();
      unmountBrowser();

      // Inside Tauri runtime, never show the misleading demo-mode copy even without downloadStatus
      (
        window as unknown as { __TAURI_INTERNALS__?: Record<string, unknown> }
      ).__TAURI_INTERNALS__ = {};
      try {
        renderWithQueryClient(
          <PdfReader
            title="DesktopMissing.pdf"
            assetUrl={null}
            localPath={null}
            courseId={41000}
          />,
        );
        expect(
          screen.queryByText(/Inline PDF\.js canvas rendering activates/i),
        ).not.toBeInTheDocument();
        expect(
          screen.getByText(/No local copy of this PDF is stored/i),
        ).toBeInTheDocument();
      } finally {
        delete (
          window as unknown as { __TAURI_INTERNALS__?: Record<string, unknown> }
        ).__TAURI_INTERNALS__;
      }
    });

    it("surfaces failed download badges in AssignmentSubmissionSplit and passes error details into SplitInspector PdfReader", async () => {
      const user = userEvent.setup();
      const detail: AssignmentDetail = {
        id: 3001,
        courseId: 41000,
        courseCode: "BUSN 41000",
        courseName: "Business Statistics",
        name: "HW3",
        htmlUrl: null,
        dueAt: null,
        pointsPossible: 100,
        submissionTypes: ["online_upload"],
        updatedAt: null,
        localMdPath: null,
        snapshotPath: null,
        snapshotAssetUrl: null,
        descriptionMd: "Complete HW3.",
        rubric: [],
        referencedResources: [],
        referencedFiles: [],
        externalPlatform: null,
        externalToolUrl: null,
        isQuizLti: false,
        externalSubmissions: [],
        commentAttachments: [],
        submission: {
          id: 9001,
          assignmentId: 3001,
          courseId: 41000,
          attempt: 1,
          workflowState: "graded",
          submissionType: "online_upload",
          submittedAt: "2025-02-01T12:00:00Z",
          gradedAt: "2025-02-05T12:00:00Z",
          score: 98,
          grade: "98",
          late: false,
          missing: false,
          bodyHtml: null,
          bodyMd: null,
          submittedUrl: null,
          feedbackMdPath: null,
          attachments: [
            {
              id: 5001,
              submissionId: 9001,
              assignmentId: 3001,
              courseId: 41000,
              displayName: "IMG_0351-combined_1.pdf",
              filename: "IMG_0351-combined_1.pdf",
              contentType: "application/pdf",
              sizeBytes: 294912,
              sourceUrl: "https://canvas.uchicago.edu/files/5001/download",
              localPath: null,
              assetUrl: null,
              downloadStatus: "failed",
              errorMessage:
                "Failed to download `IMG_0351-combined_1.pdf`: HTTP 503 Service Unavailable",
            },
          ],
          comments: [
            {
              id: 7001,
              submissionId: 9001,
              authorName: "TA",
              authorId: 12,
              createdAt: "2025-02-05T12:00:00Z",
              commentText: "Nice work, see annotated copy.",
              attachments: [
                {
                  id: 8001,
                  commentId: 7001,
                  displayName: "HW3_annotated.pdf",
                  filename: "HW3_annotated.pdf",
                  contentType: "application/pdf",
                  sizeBytes: 120000,
                  localPath: null,
                  assetUrl: null,
                  downloadStatus: "failed",
                  errorMessage: "HTTP 502 Bad Gateway",
                },
              ],
            },
          ],
        },
      };

      const getDetailSpy = vi
        .spyOn(ipc, "libraryGetAssignmentDetail")
        .mockResolvedValue(detail);

      try {
        useUiStore.getState().openInspector({
          kind: "assignment",
          assignmentId: 3001,
          courseId: 41000,
          title: "HW3",
        });

        renderWithQueryClient(<SplitInspector />);

        await waitFor(() => {
          expect(
            screen.getByText("IMG_0351-combined_1.pdf"),
          ).toBeInTheDocument();
        });

        // Both submitted file and comment attachment show Download failed badges & Details buttons
        expect(screen.getAllByText("Download failed").length).toBe(2);
        const detailsButtons = screen.getAllByRole("button", {
          name: "Details",
        });
        expect(detailsButtons.length).toBe(2);

        // Clicking Details on the submitted PDF opens PdfReader with the real error & Retry CTA
        await user.click(detailsButtons[0]);
        await waitFor(() => {
          expect(screen.getByTestId("pdf-error-message")).toHaveTextContent(
            "HTTP 503 Service Unavailable",
          );
        });
        expect(
          screen.getByRole("button", { name: /Retry Course Sync/i }),
        ).toBeInTheDocument();
        expect(
          screen.queryByText(/Inline PDF\.js canvas rendering activates/i),
        ).not.toBeInTheDocument();
      } finally {
        getDetailSpy.mockRestore();
      }
    });
  });
});
