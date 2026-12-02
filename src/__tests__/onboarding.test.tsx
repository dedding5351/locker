import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { OnboardingWizard } from "../components/onboarding/OnboardingWizard";
import { demoProvider, getDemoTimeContext } from "../lib/demo-provider";
import { renderWithQueryClient } from "./test-utils";

describe("OnboardingWizard step flow & live layout preview", () => {
  beforeEach(() => {
    demoProvider.reset();
  });

  it("updates live sample folder tree preview across presets and completes 3-step SSO archiving flow", async () => {
    const user = userEvent.setup();
    const onComplete = vi.fn();

    renderWithQueryClient(<OnboardingWizard onComplete={onComplete} />);

    const { activeTermName, year } = getDemoTimeContext();

    // Step 1: Default preset Term -> Course -> Category shows active term folder at root (e.g. "2026 Fall/")
    const tree = await screen.findByTestId("vault-layout-tree");
    expect(
      await within(tree).findByText(`${activeTermName}/`),
    ).toBeInTheDocument();
    expect(within(tree).getByText("Readings/")).toBeInTheDocument();

    // Switch to Course -> Module preset: tree updates live so "CS 101 - Intro to Systems/" is top-level
    await user.click(screen.getByRole("button", { name: /Course → Module/i }));
    expect(
      await within(tree).findByText("CS 101 - Intro to Systems/"),
    ).toBeInTheDocument();
    expect(
      within(tree).queryByText(`${activeTermName}/`),
    ).not.toBeInTheDocument();

    // Switch to Custom Template and compose via clickable token chips
    await user.click(screen.getByRole("button", { name: /Custom Template/i }));
    const customInput = screen.getByLabelText("Custom Path Template");
    await user.clear(customInput);
    await user.click(screen.getByRole("button", { name: "{term_year}" }));
    await user.click(screen.getByRole("button", { name: "{course_code}" }));
    await user.click(screen.getByRole("button", { name: "{category}" }));
    expect(await within(tree).findByText(`${year}/`)).toBeInTheDocument();
    expect(within(tree).getByText("CS 101/")).toBeInTheDocument();

    // Advance to Step 2 (Connect Canvas)
    await user.click(
      screen.getByRole("button", { name: /Continue to Canvas Login/i }),
    );
    expect(
      screen.getByText(/Connect your Canvas account/i),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/Read-only access · Credentials stay encrypted/i),
    ).toBeInTheDocument();

    // Verify URL starts empty (uses placeholder instead of pre-filling a fake URL)
    const urlInput = screen.getByLabelText(
      "School Canvas URL",
    ) as HTMLInputElement;
    expect(urlInput.value).toBe("");
    expect(urlInput.placeholder).toBe("canvas.university.edu");
    expect(
      screen.getByRole("button", { name: /Open School Login/i }),
    ).toBeDisabled();

    // Verify Secondary PAT tab works with token guidance & return to Primary SSO tab
    await user.click(
      screen.getByRole("tab", { name: /Access Token \(PAT\)/i }),
    );
    expect(screen.getByLabelText("Personal Access Token")).toBeInTheDocument();
    expect(
      screen.getByText(/Approved Integrations → \+ New Access Token/i),
    ).toBeInTheDocument();

    await user.click(
      screen.getByRole("tab", { name: /Sign in with School \(SSO\)/i }),
    );
    await user.type(urlInput, "canvas.pacifictech.edu");
    await user.click(
      screen.getByRole("button", { name: /Open School Login/i }),
    );

    // Step 3: Select Courses
    expect(
      await screen.findByText(/Select courses to archive/i),
    ).toBeInTheDocument();
    expect(await screen.findByText("CS 101")).toBeInTheDocument();
    expect(screen.getByText("MATH 240")).toBeInTheDocument();

    // Click Select All so concluded courses are included
    await user.click(screen.getByRole("button", { name: "Select All" }));
    await user.click(
      screen.getByRole("button", { name: /Start Archiving \(3\)/i }),
    );

    expect(onComplete).toHaveBeenCalledTimes(1);
  });
});
