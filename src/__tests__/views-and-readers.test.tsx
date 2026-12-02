import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { GlobalMyWorkView } from "../components/my-work/GlobalMyWorkView";
import { CodeMarkdownReader } from "../components/readers/CodeMarkdownReader";
import { SessionExpiredModal } from "../components/sync/SessionExpiredModal";
import { demoProvider, getDemoTimeContext } from "../lib/demo-provider";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

describe("GlobalMyWorkView, CodeMarkdownReader, and SessionExpiredModal", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
  });

  it("filters Global My Work portfolio by term, extension, and submission type", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<GlobalMyWorkView />);

    expect(
      await screen.findByText("HW 01 — Custom Memory Allocator"),
    ).toBeInTheDocument();
    expect(
      screen.getByText("PSet 07 — Spectral Decomposition"),
    ).toBeInTheDocument();

    // Filter to past term only (standardized e.g. from raw "2026 Spring" -> "Spring 2026")
    const { pastTermSeasonYear } = getDemoTimeContext();
    await user.selectOptions(
      screen.getByLabelText("Filter by term"),
      pastTermSeasonYear,
    );
    expect(
      await screen.findByText("PSet 07 — Spectral Decomposition"),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("HW 01 — Custom Memory Allocator"),
    ).not.toBeInTheDocument();

    // Reset term and filter by .c extension
    await user.selectOptions(screen.getByLabelText("Filter by term"), "");
    await user.click(screen.getByRole("button", { name: ".c" }));
    expect(
      await screen.findByText("HW 01 — Custom Memory Allocator"),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("Essay 01 — Gettier & Epistemic Luck"),
    ).not.toBeInTheDocument();
  });

  it("renders CSV data as a formatted table and C code with syntax highlighting", async () => {
    const { activeTermName } = getDemoTimeContext();
    const { unmount } = renderWithQueryClient(
      <CodeMarkdownReader
        title="dataset_benchmarks.csv"
        localPath={`${activeTermName}/CS 101 - Intro to Systems/Files/dataset_benchmarks.csv`}
      />,
    );

    const table = await screen.findByRole("table");
    expect(within(table).getAllByText("blocked_matmul")).toHaveLength(2);
    expect(within(table).getByText("strassen_hybrid")).toBeInTheDocument();
    expect(within(table).getByText("14.8%")).toBeInTheDocument();
    unmount();

    renderWithQueryClient(
      <CodeMarkdownReader
        title="allocator.c"
        localPath={`${activeTermName}/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Memory Allocator/My Submission/allocator.c`}
      />,
    );
    expect(await screen.findByText(/align_up/i)).toBeInTheDocument();
  });

  it("renders SessionExpiredModal on sync:auth_required and allows re-auth resume", async () => {
    const user = userEvent.setup();
    useSyncStore.getState().handleAuthRequired({
      runId: "run-99",
      institutionUrl: "https://canvas.university.edu",
      reason: "Session expired at item 42/118",
    });

    renderWithQueryClient(<SessionExpiredModal />);
    expect(screen.getByText("Your school session expired")).toBeInTheDocument();
    expect(
      screen.getByText("Session expired at item 42/118"),
    ).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: /Sign in Again to Resume/i }),
    );
    expect(useSyncStore.getState().sessionExpired).toBeNull();
  });
});
