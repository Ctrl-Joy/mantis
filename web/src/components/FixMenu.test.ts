import { describe, expect, it } from "vitest";
import { cursorHref } from "./FixMenu";
import { reviewTarget } from "@/pages/ReviewRedirect";

describe("fix hand-off links", () => {
  it("prefers the Cursor app deeplink and falls back to the web form", () => {
    expect(cursorHref({ cursor_url: "cursor://anysphere.cursor-deeplink/prompt?text=x", cursor_web_url: "https://cursor.com/link/prompt?text=x" })).toBe("cursor://anysphere.cursor-deeplink/prompt?text=x");
    expect(cursorHref({ cursor_url: "", cursor_web_url: "https://cursor.com/link/prompt?text=x" })).toBe("https://cursor.com/link/prompt?text=x");
  });

  it("maps /reviews/:id?finding= to the PR workspace with the Fix menu requested", () => {
    expect(reviewTarget({ id: "r1", pr_id: "p1" }, null)).toBe("/pulls/p1?review=r1");
    expect(reviewTarget({ id: "r1", pr_id: "p1" }, "f9")).toBe("/pulls/p1?review=r1&tab=files&finding=f9&fix=1");
  });
});
