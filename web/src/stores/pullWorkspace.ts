import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import type { ProgressEvent } from "@/api/types";
import type { DiffMode } from "@/components/diff/DiffViewer";
import { initialLive, reduceLive, type ReviewLive } from "@/lib/reviewProgress";
import { readStorage, writeStorage } from "./storage";

/** Raw "unified" | "split" value (kept compatible with earlier releases). */
export const DIFF_MODE_KEY = "mantis.diff.mode";

/**
 * Client-side UI state of the pull-request workspace. Server data (PR, diff, reviews)
 * stays in TanStack Query; this only holds what the browser derives or the user picks.
 */
export interface PullWorkspaceState {
  /** Review whose SSE progress `live` describes. */
  liveReviewId: string | null;
  live: ReviewLive;
  /** Clears live progress and starts tracking `reviewId`. */
  resetLive: (reviewId: string | null) => void;
  /** Folds one SSE event in; events for a review other than `liveReviewId` are dropped. */
  applyProgress: (reviewId: string, ev: ProgressEvent) => void;
  diffMode: DiffMode;
  setDiffMode: (m: DiffMode) => void;
  /** Finding whose Fix menu opens once its thread renders (GitHub deep link `?finding=`). */
  fixMenuFor: string | null;
  setFixMenuFor: (findingId: string | null) => void;
}

export const readDiffMode = (): DiffMode => (readStorage(DIFF_MODE_KEY) === "split" ? "split" : "unified");

export function createPullWorkspaceStore(init: Partial<Pick<PullWorkspaceState, "diffMode">> = {}) {
  return createStore<PullWorkspaceState>()((set, get) => ({
    liveReviewId: null,
    live: initialLive,
    resetLive: (liveReviewId) => set({ liveReviewId, live: initialLive }),
    applyProgress: (reviewId, ev) => {
      if (get().liveReviewId !== reviewId) return;
      set((s) => ({ live: reduceLive(s.live, ev) }));
    },
    diffMode: init.diffMode ?? readDiffMode(),
    setDiffMode: (diffMode) => {
      set({ diffMode });
      writeStorage(DIFF_MODE_KEY, diffMode);
    },
    fixMenuFor: null,
    setFixMenuFor: (fixMenuFor) => set({ fixMenuFor }),
  }));
}

export const pullWorkspaceStore = createPullWorkspaceStore();

export function usePullWorkspaceStore<T>(selector: (s: PullWorkspaceState) => T): T {
  return useStore(pullWorkspaceStore, selector);
}
