import { describe, expect, it } from "vitest";
import type { ChatSource } from "@/api/types";
import { linkCitations } from "./ChatPanel";

const src = (path: string, start_line: number, end_line: number): ChatSource => ({ path, start_line, end_line, cited: true });

describe("linkCitations", () => {
  it("leaves code untouched", () => {
    const src = [{ path: "start", start_line: 1, end_line: 20, cited: false }];
    const text = "Use `items[start:10]`:\n```py\nbuf[i:4]\nitems[start:10]\n```\nthen [start:3].";
    expect(linkCitations(text, "r1", src)).toBe(
      "Use `items[start:10]`:\n```py\nbuf[i:4]\nitems[start:10]\n```\nthen [start:3](/repos/r1/files?path=start&line=3).",
    );
  });

  it("links citations that point at retrieved code", () => {
    const sources = [src("src/db/users.rs", 1, 20), src("web/app.ts", 5, 9)];
    expect(linkCitations("See [src/db/users.rs:4-9].", "r1", sources)).toBe("See [src/db/users.rs:4-9](/repos/r1/files?path=src%2Fdb%2Fusers.rs&line=4).");
    expect(linkCitations("[`web/app.ts`:7]", "r1", sources)).toBe("[web/app.ts:7](/repos/r1/files?path=web%2Fapp.ts&line=7)");
  });
  it("shows citations of unretrieved code as unverified text, not links", () => {
    const sources = [src("src/db/users.rs", 1, 20)];
    expect(linkCitations("[src/made_up.rs:1-2] and [src/db/users.rs:50]", "r1", sources)).toBe("`src/made_up.rs:1-2` (unverified) and `src/db/users.rs:50` (unverified)");
  });
  it("links only ranges fully inside a source", () => {
    const sources = [src("src/db/users.rs", 10, 20)];
    expect(linkCitations("[src/db/users.rs:12-18]", "r1", sources)).toBe("[src/db/users.rs:12-18](/repos/r1/files?path=src%2Fdb%2Fusers.rs&line=12)");
    expect(linkCitations("[src/db/users.rs:15-40]", "r1", sources)).toBe("`src/db/users.rs:15-40` (unverified)");
  });
  it("leaves existing links and non-citations alone", () => {
    expect(linkCitations("[a.rs:1](http://x) and [not a cite]", "r1", [])).toBe("[a.rs:1](http://x) and [not a cite]");
  });
});
