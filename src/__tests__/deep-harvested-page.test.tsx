import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { SplitInspector } from "../components/layout/SplitInspector";
import { demoProvider } from "../lib/demo-provider";
import { useUiStore } from "../stores/ui-store";
import { renderWithQueryClient } from "./test-utils";

describe("Deep-Harvested Page & Referenced Readings Tray", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useUiStore.getState().reset();
  });

  it("renders Week 4 Readings with Clean Reader/Original HTML toggle, status badges, and Attach Local File upgrade", async () => {
    const user = userEvent.setup();
    useUiStore.getState().openInspector({
      kind: "page",
      pageId: "101:week-4-readings",
      courseId: 101,
      title: "Week 4 Readings",
    });

    renderWithQueryClient(<SplitInspector />);

    // Referenced Readings Tray lists all 5 deep-linked items with honest badges
    const tray = await screen.findByTestId("referenced-readings-tray");
    expect(within(tray).getByText("5 Referenced Readings")).toBeInTheDocument();

    // Badges: PDF Saved, Article Archived, Auth Required, Video / Stream
    expect(within(tray).getAllByText("PDF Saved").length).toBe(2);
    expect(within(tray).getByText("Article Archived")).toBeInTheDocument();
    expect(within(tray).getByText("Auth Required")).toBeInTheDocument();
    expect(within(tray).getByText("Video / Stream")).toBeInTheDocument();

    // Clean Reader <-> Original HTML toggle renders sandboxed snapshot iframe
    await user.click(screen.getByRole("tab", { name: /Original HTML/i }));
    const iframe = screen.getByTitle(
      /Week 4 Readings: Original HTML Snapshot/i,
    );
    expect(iframe).toBeInTheDocument();
    expect(iframe.getAttribute("sandbox")).toBe("allow-same-origin");

    await user.click(screen.getByRole("tab", { name: /Clean Reader/i }));
    expect(screen.getByText(/Study Questions/i)).toBeInTheDocument();

    // Attach Local File on the Auth Required ACM Queue reading upgrades it cleanly!
    const acmCard = within(tray).getByTestId("reading-card-res:acm-locked");
    await user.click(
      within(acmCard).getByRole("button", { name: /Attach Local File/i }),
    );

    expect(
      await within(acmCard).findByText("Attached Locally"),
    ).toBeInTheDocument();
    expect(
      within(acmCard).queryByText("Auth Required"),
    ).not.toBeInTheDocument();

    // Clicking an archived article pushes onto inspector stack with Back breadcrumb
    const articleCard = within(tray).getByTestId(
      "reading-card-res:memory-hierarchy",
    );
    await user.click(within(articleCard).getByRole("button", { name: "Open" }));
    expect(
      await screen.findByRole("button", { name: /Back to Week 4 Readings/i }),
    ).toBeInTheDocument();
    expect(
      await screen.findByText(/Spatial vs\. Temporal Locality/i),
    ).toBeInTheDocument();
  });
});
