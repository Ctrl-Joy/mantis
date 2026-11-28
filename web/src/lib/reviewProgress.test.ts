import { describe, expect, it } from "vitest";
import { initialLive, reduceLive } from "./reviewProgress";

describe("reduceLive", () => {
  it("tracks stages, per-agent progress and terminal state", () => {
    let s = initialLive;
    s = reduceLive(s, { event: "stage", stage: "execute", message: "8 tasks" });
    s = reduceLive(s, { event: "task_started", task_id: "1", agent: "logic", objective: "x" });
    s = reduceLive(s, { event: "task_started", task_id: "2", agent: "logic", objective: "y" });
    s = reduceLive(s, { event: "task_finished", task_id: "1", agent: "logic", status: "succeeded", findings: 2 });
    s = reduceLive(s, { event: "task_finished", task_id: "2", agent: "logic", status: "timed_out", findings: 0 });
    s = reduceLive(s, { event: "completed", summary: "done" });
    expect(s.stage?.stage).toBe("execute");
    expect(s.agents.logic).toEqual({ running: 0, done: 1, failed: 1, findings: 2 });
    expect(s.terminal).toBe("completed");
    expect(s.events).toBe(6);
  });
});
