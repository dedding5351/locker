import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { App } from "../App";
import { demoProvider } from "../lib/demo-provider";
import { useUiStore } from "../stores/ui-store";
import { useSyncStore } from "../stores/sync-store";
import { renderWithQueryClient } from "./test-utils";

describe("App workspace & theme parity", () => {
  beforeEach(() => {
    demoProvider.reset();
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
    document.documentElement.classList.remove("dark");
    delete document.documentElement.dataset.theme;
  });

  it("renders onboarding with Locker tagline and transitions into Demo Vault workspace", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<App />);

    expect(
      await screen.findByText("Your academic archive, finally yours."),
    ).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: /Explore Demo Vault/i }),
    );

    expect(await screen.findByText("Your Vault")).toBeInTheDocument();
    expect(
      (await screen.findAllByText("Intro to Systems")).length,
    ).toBeGreaterThanOrEqual(1);
    expect(
      screen.getAllByText("Epistemology & Ethics").length,
    ).toBeGreaterThanOrEqual(1);
    expect(
      screen.getAllByText("Linear Algebra & Proofs").length,
    ).toBeGreaterThanOrEqual(1);

    // Instant manual Dark / Light theme toggle updates <html> classes & data-theme
    const toggleBtn = screen.getByRole("button", {
      name: /Switch to Dark mode/i,
    });
    await user.click(toggleBtn);
    await waitFor(() => {
      expect(document.documentElement.classList.contains("dark")).toBe(true);
      expect(document.documentElement.dataset.theme).toBe("dark");
    });

    await user.click(
      screen.getByRole("button", { name: /Switch to Light mode/i }),
    );
    await waitFor(() => {
      expect(document.documentElement.classList.contains("dark")).toBe(false);
      expect(document.documentElement.dataset.theme).toBe("light");
    });
  });
});
