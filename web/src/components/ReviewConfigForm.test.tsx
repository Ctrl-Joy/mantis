import { fireEvent, render, screen } from "@testing-library/react";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { DEFAULT_REVIEW_CONFIG } from "@/api/types";
import { mergeConfig, PROFILE_INFO, ReviewConfigForm } from "./ReviewConfigForm";

describe("ReviewConfigForm", () => {
  beforeAll(() => {
    // Radix Switch measures itself; jsdom has no ResizeObserver.
    globalThis.ResizeObserver ??= class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
  });

  it("defaults match the server's ReviewConfig::default()", () => {
    const c = mergeConfig({});
    expect(c).toMatchObject({ profile: "chill", maxComments: 20, fixLinks: true, largePrLines: 500, largePrFiles: 10, skipReviewAboveLines: 0, resolveFixedThreads: true });
    expect(c.ignorePatterns).toContain("**/pnpm-lock.yaml");
  });

  it("saves only the changed camelCase keys", () => {
    const onSave = vi.fn();
    render(<ReviewConfigForm value={mergeConfig({})} onSave={onSave} />);
    const group = screen.getByRole("radiogroup", { name: /Review profile/ });
    expect(group).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Chill" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText(PROFILE_INFO.quiet.hint)).toBeTruthy();
    expect(screen.getByText("Critical/High/Medium inline (default)")).toBeTruthy();

    fireEvent.click(screen.getByRole("radio", { name: "Quiet" }));
    expect(screen.getByRole("radio", { name: "Quiet" }).getAttribute("aria-checked")).toBe("true");
    fireEvent.change(screen.getByLabelText("Large PR above (lines)"), { target: { value: "400" } });
    fireEvent.change(screen.getByLabelText("Skip review above (lines)"), { target: { value: "3000" } });
    fireEvent.click(screen.getByRole("switch", { name: "Fix links" }));
    expect(screen.getByText("4 unsaved change(s)")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
    expect(onSave).toHaveBeenCalledWith({ profile: "quiet", largePrLines: 400, skipReviewAboveLines: 3000, fixLinks: false });
    for (const k of Object.keys(onSave.mock.calls[0]![0])) expect(k in DEFAULT_REVIEW_CONFIG).toBe(true);
  });
});
