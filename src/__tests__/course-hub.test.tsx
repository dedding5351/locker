import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { CourseHub } from "../components/course/CourseHub";
import { demoProvider } from "../lib/demo-provider";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

describe("CourseHub tabs (Modules, Readings & Files, My Work split view, Posts)", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
  });

  it("renders Modules tree, filters Readings & Files by chip, and renders My Work side-by-side split view", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<CourseHub courseId={101} />);

    // Header loads
    expect(await screen.findByText("Intro to Systems")).toBeInTheDocument();

    // 1. Modules tab
    await user.click(screen.getByRole("tab", { name: /Modules/i }));
    const modulesTree = await screen.findByTestId("modules-tree");
    expect(
      within(modulesTree).getByText("01 - Memory & Pointers"),
    ).toBeInTheDocument();
    expect(
      within(modulesTree).getByText("02 - Virtual Memory & Readings"),
    ).toBeInTheDocument();
    expect(
      within(modulesTree).getByText("Week 4 Readings"),
    ).toBeInTheDocument();

    // 2. Readings & Files tab + filter chips
    await user.click(screen.getByRole("tab", { name: /Readings & Files/i }));
    expect(
      await screen.findByText("Attention Is All You Need"),
    ).toBeInTheDocument();
    expect(
      screen.getByText("Understanding the Modern Memory Hierarchy"),
    ).toBeInTheDocument();
    expect(
      screen.getByText("ACM Queue: Cache-Conscious Algorithms"),
    ).toBeInTheDocument();

    // Filter to Archived Articles only
    const filters = screen.getByRole("group", {
      name: "Library category filters",
    });
    await user.click(
      within(filters).getByRole("button", { name: "Archived Articles" }),
    );
    expect(
      await screen.findByText("Understanding the Modern Memory Hierarchy"),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("Attention Is All You Need"),
    ).not.toBeInTheDocument();

    // Filter to Bookmarks only
    await user.click(
      within(filters).getByRole("button", { name: "Bookmarks" }),
    );
    expect(
      await screen.findByText("ACM Queue: Cache-Conscious Algorithms"),
    ).toBeInTheDocument();
    expect(
      screen.getByText("Week 4 Recorded Lecture — Page Tables"),
    ).toBeInTheDocument();

    // 3. My Work tab -> Split View (prompt + rubric earned ratings + attachments + comments)
    await user.click(screen.getByRole("tab", { name: /My Work/i }));
    expect(
      await screen.findByText("HW 01 — Custom Memory Allocator"),
    ).toBeInTheDocument();
    await user.click(screen.getByText("HW 01 — Custom Memory Allocator"));

    const split = await screen.findByTestId("assignment-submission-split");
    // Prompt
    expect(
      within(split).getByText(/segregated free lists/i),
    ).toBeInTheDocument();
    // Rubric criteria & earned rating highlight
    expect(
      within(split).getByText("Correctness & Alignment"),
    ).toBeInTheDocument();
    const earnedNodes = split.querySelectorAll('[data-earned="true"]');
    expect(earnedNodes.length).toBeGreaterThanOrEqual(3);
    // Student submitted files
    expect(within(split).getByText("Submitted Files (2)")).toBeInTheDocument();
    expect(
      within(split).getAllByText("allocator.c").length,
    ).toBeGreaterThanOrEqual(2);
    expect(
      within(split).getAllByText("report.pdf").length,
    ).toBeGreaterThanOrEqual(2);
    // Instructor & TA comments
    expect(within(split).getByText("TA Marcus Chen")).toBeInTheDocument();
    expect(within(split).getByText("Prof. Elena Vance")).toBeInTheDocument();
    expect(
      within(split).getByText(/Top 10% throughput in the section/i),
    ).toBeInTheDocument();

    // 4. Posts tab -> nested discussion replies & instructor badge
    await user.click(screen.getByRole("tab", { name: /Posts/i }));
    await user.click(
      await screen.findByText("Final Project Ideas — Systems & Memory"),
    );
    expect(await screen.findByText("Maya Lin")).toBeInTheDocument();
    expect(screen.getByText("Instructor")).toBeInTheDocument();
    expect(screen.getByText("Jordan Brooks")).toBeInTheDocument();
  });
});
