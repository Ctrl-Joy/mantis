/**
 * Regenerates the README screenshots in docs/screenshots/ from the fake fixture data, at
 * 2x scale. Opt-in: `pnpm screenshots:docs` (sets MANTIS_DOC_SCREENSHOTS=1), then
 * `python3 ../scripts/compress-screenshots.py ../docs/screenshots` to keep each PNG small.
 */
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { Page } from "@playwright/test";
import { fx, test } from "./support";

const outDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../docs/screenshots");
const repo = fx.ids.repoApi;

type Shot = { name: string; url: string; prep?: (page: Page) => Promise<unknown> };
const SHOTS: Shot[] = [
  { name: "overview", url: "/" },
  { name: "repositories", url: "/repos" },
  {
    name: "review-fix-menu",
    url: `/reviews/${fx.ids.review}?finding=${fx.ids.f1}`,
    prep: (p) => p.getByRole("menu", { name: "Fix" }).getByRole("menuitem", { name: "Copy prompt" }).waitFor(),
  },
  {
    name: "pr-size-split",
    url: `/pulls/${fx.ids.pr44}`,
    prep: (p) => p.getByRole("region", { name: "Large pull request" }).getByRole("button", { name: /files$/ }).first().click(),
  },
  { name: "repo-learning", url: `/repos/${repo}/learning` },
];

test.skip(!process.env.MANTIS_DOC_SCREENSHOTS, "set MANTIS_DOC_SCREENSHOTS=1 (pnpm screenshots:docs) to regenerate the README screenshots");

test.use({ colorScheme: "light", viewport: { width: 1280, height: 800 }, deviceScaleFactor: 2 });

test("README screenshots", async ({ page }) => {
  test.setTimeout(120_000);
  for (const s of SHOTS) {
    await page.goto(s.url, { waitUntil: "networkidle" });
    await s.prep?.(page);
    await page.waitForTimeout(500);
    await page.screenshot({ path: path.join(outDir, `${s.name}.png`) });
  }
});
