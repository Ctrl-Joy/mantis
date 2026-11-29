import { describe, expect, it } from "vitest";
import { linkCitations } from "./ChatPanel";

describe("linkCitations", () => {
  it("links [path:a-b] citations to the Files tab", () => {
    expect(linkCitations("See [src/db/users.rs:4-9].", "r1")).toBe("See [src/db/users.rs:4-9](/repos/r1/files?path=src%2Fdb%2Fusers.rs&line=4).");
    expect(linkCitations("[`web/app.ts`:7]", "r1")).toBe("[web/app.ts:7](/repos/r1/files?path=web%2Fapp.ts&line=7)");
  });
  it("leaves existing links and non-citations alone", () => {
    expect(linkCitations("[a.rs:1](http://x) and [not a cite]", "r1")).toBe("[a.rs:1](http://x) and [not a cite]");
  });
});
