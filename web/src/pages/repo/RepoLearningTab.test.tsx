import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui";
import { ResetLearningPanel } from "./RepoLearningTab";

const repo = { id: "r1", owner: "example", name: "fixture-api" };

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

/** Fake API: `/auth/me` answers with `role`; the reset endpoint echoes the scope. */
function mockApi(role: string) {
  const calls: Array<{ method: string; url: string }> = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      calls.push({ method, url });
      if (url === "/api/auth/me") return json({ user: { id: "u1", login: "dev" }, org: null, role });
      if (method === "DELETE" && url.startsWith("/api/repos/r1/learning")) {
        const scope = new URL(url, "http://x").searchParams.get("scope");
        return json({ scope, removed: { feedback: 4, stats: 2, rules: scope === "all" ? 1 : 0 } });
      }
      return json({});
    }),
  );
  return calls;
}

function renderPanel() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={qc}><TooltipProvider>{children}</TooltipProvider></QueryClientProvider>;
  return render(<ResetLearningPanel repo={repo} />, { wrapper });
}

describe("ResetLearningPanel", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("admins confirm in a dialog; the checkbox widens the scope to remembered rules", async () => {
    const calls = mockApi("admin");
    renderPanel();
    // the button is re-rendered once the role arrives, so query it again afterwards
    const enabledButton = () => screen.getByRole("button", { name: "Reset what MANTIS learned" }) as HTMLButtonElement;
    await waitFor(() => expect(enabledButton().disabled).toBe(false));
    const button = enabledButton();

    fireEvent.click(button);
    const dialog = await screen.findByRole("dialog", { name: "Reset what MANTIS learned" });
    expect(dialog.textContent).toContain("example/fixture-api");
    expect(calls.some((c) => c.method === "DELETE")).toBe(false);

    fireEvent.click(within(dialog).getByRole("checkbox", { name: /Also delete rules added with @mantis remember/ }));
    await act(async () => fireEvent.click(within(dialog).getByRole("button", { name: "Reset" })));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(calls.filter((c) => c.method === "DELETE")).toEqual([{ method: "DELETE", url: "/api/repos/r1/learning?scope=all" }]);
    expect(screen.getByRole("status").textContent).toBe("Removed 4 feedback entries, 2 category counters, 1 remembered rule.");
  });

  it("defaults to forgetting feedback only, and Cancel sends nothing", async () => {
    const calls = mockApi("owner");
    renderPanel();
    // the button is re-rendered once the role arrives, so query it again afterwards
    const enabledButton = () => screen.getByRole("button", { name: "Reset what MANTIS learned" }) as HTMLButtonElement;
    await waitFor(() => expect(enabledButton().disabled).toBe(false));
    const button = enabledButton();

    fireEvent.click(button);
    let dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(calls.some((c) => c.method === "DELETE")).toBe(false);

    fireEvent.click(button);
    dialog = await screen.findByRole("dialog");
    await act(async () => fireEvent.click(within(dialog).getByRole("button", { name: "Reset" })));
    await waitFor(() => expect(calls.filter((c) => c.method === "DELETE").map((c) => c.url)).toEqual(["/api/repos/r1/learning?scope=feedback"]));
    expect((await screen.findByRole("status")).textContent).toBe("Removed 4 feedback entries, 2 category counters.");
  });

  it("is disabled for members and viewers", async () => {
    const calls = mockApi("member");
    renderPanel();
    await waitFor(() => expect(calls.some((c) => c.url === "/api/auth/me")).toBe(true));
    // wait for the role to arrive, then the button stays disabled
    await new Promise((r) => setTimeout(r, 20));
    expect((screen.getByRole("button", { name: "Reset what MANTIS learned" }) as HTMLButtonElement).disabled).toBe(true);
  });
});
