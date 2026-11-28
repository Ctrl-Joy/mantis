import { describe, expect, it } from "vitest";
import { compareFindings, countBySeverity, severityRank, sortFindings } from "./severity";
import type { Severity } from "@/api/types";

const f = (title: string, severity: Severity, confidence: number, path = "a.rs", start = 1) => ({ title, severity, confidence, location: { path, lines: { start, end: start } } });

describe("severity sorting", () => {
  it("ranks severities", () => {
    expect(["info", "critical", "low", "high", "medium"].map(severityRank)).toEqual([0, 4, 1, 3, 2]);
    expect(severityRank("bogus")).toBe(-1);
  });

  it("sorts by severity desc, then confidence desc, then location", () => {
    const list = [f("lowA", "low", 0.9), f("crit", "critical", 0.5), f("highLo", "high", 0.6), f("highHi", "high", 0.95), f("high2", "high", 0.6, "a.rs", 0)];
    expect(sortFindings(list).map((x) => x.title)).toEqual(["crit", "highHi", "high2", "highLo", "lowA"]);
  });

  it("supports confidence and path keys and ascending direction", () => {
    const list = [f("a", "low", 0.9, "z.rs"), f("b", "critical", 0.5, "a.rs")];
    expect(sortFindings(list, "confidence").map((x) => x.title)).toEqual(["a", "b"]);
    expect(sortFindings(list, "path").map((x) => x.title)).toEqual(["b", "a"]);
    expect(sortFindings(list, "severity", "asc").map((x) => x.title)).toEqual(["a", "b"]);
  });

  it("does not mutate its input and is total", () => {
    const list = [f("x", "info", 0.1), f("y", "critical", 0.9)];
    const copy = [...list];
    sortFindings(list);
    expect(list).toEqual(copy);
    expect(compareFindings(list[0]!, list[0]!)).toBe(0);
  });

  it("counts by severity", () => {
    expect(countBySeverity([{ severity: "high" }, { severity: "high" }, { severity: "info" }])).toEqual({ critical: 0, high: 2, medium: 0, low: 0, info: 1 });
  });
});
