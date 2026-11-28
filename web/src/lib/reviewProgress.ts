import type { AgentKind, ProgressEvent } from "@/api/types";

export interface AgentProgress {
  running: number;
  done: number;
  failed: number;
  findings: number;
}

export interface ReviewLive {
  stage: { stage: string; message: string } | null;
  progress: { done: number; total: number } | null;
  agents: Partial<Record<AgentKind, AgentProgress>>;
  logs: Array<{ level: string; message: string }>;
  terminal: "completed" | "failed" | null;
  error: string | null;
  summary: string | null;
  events: number;
}

export const initialLive: ReviewLive = { stage: null, progress: null, agents: {}, logs: [], terminal: null, error: null, summary: null, events: 0 };

const FAILED = new Set(["failed", "timed_out", "cancelled"]);

/** Folds one SSE ProgressEvent into the live review state. Pure. */
export function reduceLive(s: ReviewLive, ev: ProgressEvent): ReviewLive {
  const next: ReviewLive = { ...s, events: s.events + 1 };
  const agent = (a: AgentKind): AgentProgress => ({ running: 0, done: 0, failed: 0, findings: 0, ...s.agents[a] });
  switch (ev.event) {
    case "stage":
      next.stage = { stage: ev.stage, message: ev.message };
      break;
    case "progress":
      next.progress = { done: ev.done, total: ev.total };
      break;
    case "task_started": {
      const a = agent(ev.agent);
      next.agents = { ...s.agents, [ev.agent]: { ...a, running: a.running + 1 } };
      break;
    }
    case "task_finished": {
      const a = agent(ev.agent);
      next.agents = {
        ...s.agents,
        [ev.agent]: {
          ...a,
          running: Math.max(0, a.running - 1),
          done: a.done + (FAILED.has(ev.status) ? 0 : 1),
          failed: a.failed + (FAILED.has(ev.status) ? 1 : 0),
          findings: a.findings + (ev.findings ?? 0),
        },
      };
      break;
    }
    case "log":
      next.logs = [...s.logs.slice(-199), { level: ev.level, message: ev.message }];
      break;
    case "completed":
      next.terminal = "completed";
      next.summary = ev.summary;
      break;
    case "failed":
      next.terminal = "failed";
      next.error = ev.error;
      break;
  }
  return next;
}
