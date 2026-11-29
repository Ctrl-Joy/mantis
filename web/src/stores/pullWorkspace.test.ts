import { beforeEach, describe, expect, it } from "vitest";
import type { ProgressEvent } from "@/api/types";
import { initialLive } from "@/lib/reviewProgress";
import { createPullWorkspaceStore, DIFF_MODE_KEY } from "./pullWorkspace";

const stage = { event: "stage", stage: "execute", message: "running agents" } as ProgressEvent;
const progress = { event: "progress", done: 3, total: 8 } as ProgressEvent;

describe("pull workspace store", () => {
  beforeEach(() => localStorage.clear());

  it("folds SSE progress for the tracked review", () => {
    const s = createPullWorkspaceStore();
    s.getState().resetLive("r1");
    s.getState().applyProgress("r1", stage);
    s.getState().applyProgress("r1", progress);
    const { live } = s.getState();
    expect(live.stage?.stage).toBe("execute");
    expect(live.progress).toMatchObject({ done: 3, total: 8 });
    expect(live.events).toBe(2);
  });

  it("drops events for a review it is not tracking", () => {
    const s = createPullWorkspaceStore();
    s.getState().resetLive("r1");
    s.getState().applyProgress("r2", stage);
    expect(s.getState().live).toBe(initialLive);
  });

  it("resetLive clears progress when the selected review changes", () => {
    const s = createPullWorkspaceStore();
    s.getState().resetLive("r1");
    s.getState().applyProgress("r1", progress);
    s.getState().resetLive("r2");
    expect(s.getState()).toMatchObject({ liveReviewId: "r2", live: initialLive });
  });

  it("diff mode defaults to unified and persists the raw value", () => {
    expect(createPullWorkspaceStore().getState().diffMode).toBe("unified");
    const s = createPullWorkspaceStore();
    s.getState().setDiffMode("split");
    expect(s.getState().diffMode).toBe("split");
    expect(localStorage.getItem(DIFF_MODE_KEY)).toBe("split");
    expect(createPullWorkspaceStore().getState().diffMode).toBe("split");
    localStorage.setItem(DIFF_MODE_KEY, "weird");
    expect(createPullWorkspaceStore().getState().diffMode).toBe("unified");
  });

  it("tracks which finding's Fix menu a deep link should open", () => {
    const s = createPullWorkspaceStore();
    expect(s.getState().fixMenuFor).toBeNull();
    s.getState().setFixMenuFor("f1");
    expect(s.getState().fixMenuFor).toBe("f1");
    s.getState().setFixMenuFor(null);
    expect(s.getState().fixMenuFor).toBeNull();
  });
});
