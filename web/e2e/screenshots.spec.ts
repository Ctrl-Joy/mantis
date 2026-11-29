/**
 * Regenerates the reference screenshots in e2e/screenshots/ (light and dark) from
 * the fake fixture data. Opt-in: `pnpm screenshots` (sets MANTIS_SCREENSHOTS=1).
 * SCREENSHOT_DIR overrides the output folder, e.g. to compare before/after a change.
 */
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { Page } from "@playwright/test";
import { expect, fx, test } from "./support";

const outDir = process.env.SCREENSHOT_DIR ?? path.join(path.dirname(fileURLToPath(import.meta.url)), "screenshots");
const pr = fx.ids.pr42;
const repo = fx.ids.repoApi;

type Shot = { name: string; url: string; prep?: (page: Page) => Promise<unknown> };
const SHOTS: Shot[] = [
  { name: "00-login", url: "/login" },
  { name: "01-overview", url: "/" },
  { name: "02-repositories", url: "/repos" },
  { name: "03-repo-overview", url: `/repos/${repo}/overview` },
  { name: "04-repo-files", url: `/repos/${repo}/files?path=src/db/users.rs&line=6`, prep: (p) => p.locator(".monaco-editor .view-lines").first().waitFor() },
  { name: "05-repo-graph", url: `/repos/${repo}/graph?symbol=${encodeURIComponent(fx.graph.root)}` },
  { name: "06-pr-summary", url: `/pulls/${pr}`, prep: (p) => p.locator("svg[id^=mmd], .markdown").first().waitFor() },
  { name: "07-pr-files-unified", url: `/pulls/${pr}?tab=files&finding=${fx.ids.f1}` },
  { name: "08-pr-files-split", url: `/pulls/${pr}?tab=files&finding=${fx.ids.f2}`, prep: (p) => p.keyboard.press("s") },
  { name: "09-pr-agents", url: `/pulls/${pr}?tab=agents`, prep: (p) => p.locator('[aria-label^="security task"]').first().click() },
  { name: "10-pr-tests", url: `/pulls/${pr}?tab=tests` },
  { name: "11-pr-rejected", url: `/pulls/${pr}?tab=rejected`, prep: (p) => p.locator("main ul button").first().click() },
  { name: "12-analytics", url: "/analytics", prep: (p) => p.locator(".recharts-surface").first().waitFor() },
  { name: "13-issues", url: "/issues" },
  { name: "14-settings", url: "/settings" },
  { name: "15-pulls", url: "/pulls" },
  { name: "16-rules", url: "/rules" },
  { name: "17-team", url: "/team" },
  { name: "18-integrations", url: "/integrations" },
  { name: "19-knowledge", url: `/knowledge?repo=${repo}` },
  { name: "21-pr-large-split", url: `/pulls/${fx.ids.pr44}`, prep: (p) => p.getByRole("region", { name: "Large pull request" }).getByRole("button", { name: /files$/ }).first().click() },
  { name: "22-pr-fix-menu", url: `/reviews/${fx.ids.review}?finding=${fx.ids.f1}`, prep: (p) => p.getByRole("menu", { name: "Fix" }).getByRole("menuitem", { name: "Copy prompt" }).waitFor() },
  { name: "23-repo-learning", url: `/repos/${repo}/learning` },
];

test.skip(!process.env.MANTIS_SCREENSHOTS, "set MANTIS_SCREENSHOTS=1 (pnpm screenshots) to regenerate screenshots");

for (const scheme of ["light", "dark"] as const) {
  test.describe(`${scheme} screenshots`, () => {
    test.use({ colorScheme: scheme, viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
    const suffix = scheme === "dark" ? "-dark" : "";

    test("key screens", async ({ page }) => {
      test.setTimeout(180_000);
      for (const s of SHOTS) {
        await page.goto(s.url, { waitUntil: "networkidle" });
        await s.prep?.(page);
        await page.waitForTimeout(500);
        await page.screenshot({ path: path.join(outDir, `${s.name}${suffix}.png`) });
        // keep the default for the next shot after the split-layout capture
        if (s.name === "08-pr-files-split") await page.evaluate(() => localStorage.setItem("mantis.diff.mode", "unified"));
      }
      // narrow viewport: the sidebar collapses
      await page.setViewportSize({ width: 1024, height: 768 });
      await page.goto(`/pulls/${pr}?tab=files&finding=${fx.ids.f1}`, { waitUntil: "networkidle" });
      await expect(page.getByRole("button", { name: "Expand sidebar" })).toBeVisible();
      await page.waitForTimeout(500);
      await page.screenshot({ path: path.join(outDir, `20-narrow-pr-files${suffix}.png`) });
    });
  });
}
