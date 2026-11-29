import { describe, expect, it } from "vitest";
import type { SplitPart } from "@/api/types";
import { dependsLabel, estimateFromCounts, gtSplitCommand, inlineCodeSegments, shellSingleQuote, sizeBucket, sizeSummary, splitCommands } from "./prSize";

const part = (pathspecs: string[], depends_on: number[] = []): SplitPart => ({ title: "t", files: [], lines: 10, depends_on, pathspecs });

describe("PR size helpers", () => {
  it("buckets changed lines like SizeBucket::for_lines", () => {
    expect([0, 50, 51, 200, 201, 500, 501, 1000, 1001].map(sizeBucket)).toEqual(["XS", "XS", "S", "S", "M", "M", "L", "L", "XL"]);
  });

  it("summarises lines and files with plurals and separators", () => {
    expect(sizeSummary({ lines: 688, files: 13 })).toBe("688 lines · 13 files");
    expect(sizeSummary({ lines: 1, files: 1 })).toBe("1 line · 1 file");
    expect(sizeSummary({ lines: 12500, files: 2 })).toBe("12,500 lines · 2 files");
  });

  it("builds a gt split command with one --by-file per pathspec", () => {
    expect(gtSplitCommand(part(["src/billing/**", "tests/billing_test.rs"]))).toBe("gt split --by-file 'src/billing/**' --by-file 'tests/billing_test.rs'");
  });

  it("single-quotes pathspecs so the shell expands nothing", () => {
    expect(shellSingleQuote("it's")).toBe("'it'\\''s'");
    expect(shellSingleQuote('a"b$c`d\\e')).toBe("'a\"b$c`d\\e'");
    expect(gtSplitCommand(part(["$(touch x).rs"]))).toBe("gt split --by-file '$(touch x).rs'");
  });

  it("gives a command for every part except the last", () => {
    const split = [part(["a/**"]), part(["b/**"], [0]), part(["c/**"], [0, 1])];
    expect(splitCommands(split)).toEqual(["gt split --by-file 'a/**'", "gt split --by-file 'b/**'"]);
    expect(splitCommands([part(["only/**"])])).toEqual([]);
    expect(splitCommands([])).toEqual([]);
  });

  it("labels dependencies with 1-based part numbers", () => {
    expect(dependsLabel(part([], []))).toBe("");
    expect(dependsLabel(part([], [0]))).toBe("builds on #1");
    expect(dependsLabel(part([], [2, 0]))).toBe("builds on #1, #3");
  });

  it("splits inline code spans out of titles", () => {
    expect(inlineCodeSegments("`src/api`")).toEqual([{ code: true, text: "src/api" }]);
    expect(inlineCodeSegments("Tests for `db` and `api` modules")).toEqual([
      { code: false, text: "Tests for " },
      { code: true, text: "db" },
      { code: false, text: " and " },
      { code: true, text: "api" },
      { code: false, text: " modules" },
    ]);
    expect(inlineCodeSegments("plain")).toEqual([{ code: false, text: "plain" }]);
  });

  it("estimates a size from raw PR counts", () => {
    expect(estimateFromCounts(552, 149, 14)).toEqual({ lines: 701, additions: 552, deletions: 149, files: 14, bucket: "L" });
  });
});
