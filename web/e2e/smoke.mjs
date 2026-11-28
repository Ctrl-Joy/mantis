// Smoke test + screenshots with FAKE fixture data. Starts a Vite dev server,
// intercepts every /api/* request in the browser with src/dev/fixtures.ts, and
// captures key screens into e2e/screenshots/. No backend needed.
// Usage: node e2e/smoke.mjs [--dark]
import { createServer } from "vite";
import { createRequire } from "node:module";
import { mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const require = createRequire(import.meta.url);
let playwright;
try {
  playwright = require("playwright");
} catch {
  playwright = createRequire("/opt/node22/lib/node_modules/")("playwright");
}

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const outDir = path.join(root, "e2e", "screenshots");
mkdirSync(outDir, { recursive: true });
const dark = process.argv.includes("--dark");

const server = await createServer({ root, configFile: path.join(root, "vite.config.ts"), server: { port: 5199, strictPort: false }, logLevel: "error" });
await server.listen();
const base = server.resolvedUrls.local[0].replace(/\/$/, "");
const fx = await server.ssrLoadModule("/src/dev/fixtures.ts");

const browser = await playwright.chromium.launch();
const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1, colorScheme: dark ? "dark" : "light" });
const page = await ctx.newPage();
const errors = [];
page.on("pageerror", (e) => errors.push(`pageerror: ${e.message}`));
page.on("console", (m) => m.type() === "error" && !/EventSource|net::ERR|Failed to load resource/.test(m.text()) && errors.push(`console: ${m.text()}`));

await page.route((u) => u.pathname.startsWith("/api/"), async (route) => {
  const url = new URL(route.request().url());
  if (url.pathname === "/api/events" || /\/stream$/.test(url.pathname)) {
    const ev = [
      { event: "stage", stage: "index", message: "parsing files", repo_id: fx.ids.repoWeb, job_id: fx.jobs[0].id },
      { event: "progress", done: 121, total: 188, repo_id: fx.ids.repoWeb, job_id: fx.jobs[0].id },
      { event: "stage", stage: "execute", message: "running agents", job_id: fx.jobs[1].id },
      { event: "progress", done: 5, total: 12, job_id: fx.jobs[1].id },
    ];
    return route.fulfill({ status: 200, headers: { "content-type": "text/event-stream", "cache-control": "no-cache" }, body: ev.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("") });
  }
  const r = fx.resolveFixture(route.request().method(), url.pathname, url.searchParams);
  if (!r) return route.fulfill({ status: 404, contentType: "application/json", body: JSON.stringify({ error: { code: "not_found", message: `fixture missing for ${url.pathname}` } }) });
  return route.fulfill({ status: r.status, contentType: "application/json", body: JSON.stringify(r.body) });
});

const suffix = dark ? "-dark" : "";
async function shot(name, urlPath, prep) {
  await page.goto(base + urlPath, { waitUntil: "networkidle" });
  if (prep) await prep().catch((e) => errors.push(`${name}: ${e.message.split("\n")[0]}`));
  await page.waitForTimeout(500);
  await page.screenshot({ path: path.join(outDir, `${name}${suffix}.png`) });
  console.log("captured", name + suffix);
}

const pr = fx.ids.pr42;
await shot("01-overview", "/");
await shot("02-repositories", "/repos");
await shot("03-repo-overview", `/repos/${fx.ids.repoApi}/overview`);
await shot("04-repo-files", `/repos/${fx.ids.repoApi}/files?path=src/db/users.rs&line=6`, () => page.waitForSelector(".monaco-editor", { timeout: 15000 }).catch(() => errors.push("monaco did not render")));
await shot("05-repo-graph", `/repos/${fx.ids.repoApi}/graph?symbol=${encodeURIComponent(fx.graph.root)}`);
await shot("06-pr-summary", `/pulls/${pr}`, () => page.waitForSelector("svg[id^=mmd], .markdown", { timeout: 15000 }).catch(() => {}));
await shot("07-pr-files-unified", `/pulls/${pr}?tab=files&finding=${fx.ids.f1}`);
await shot("08-pr-files-split", `/pulls/${pr}?tab=files&finding=${fx.ids.f2}`, async () => { await page.keyboard.press("s"); await page.waitForTimeout(300); });
await page.evaluate(() => localStorage.setItem("mantis.diff.mode", "unified"));
await shot("09-pr-agents", `/pulls/${pr}?tab=agents`, async () => { await page.locator('[aria-label^="security task"]').first().click({ timeout: 5000 }); });
await shot("10-pr-tests", `/pulls/${pr}?tab=tests`);
await shot("11-pr-rejected", `/pulls/${pr}?tab=rejected`, async () => { await page.locator("main ul button").first().click({ timeout: 5000 }); });
await shot("12-analytics", "/analytics", () => page.waitForSelector(".recharts-surface", { timeout: 15000 }));
await shot("13-issues", "/issues");
await shot("14-settings", "/settings");
await shot("15-pulls", "/pulls");
await shot("16-rules", "/rules");
await shot("17-team", "/team");
await shot("18-integrations", "/integrations");
await shot("19-knowledge", `/knowledge?repo=${fx.ids.repoApi}`);
// keyboard nav check: j moves focus to the next finding
await page.goto(`${base}/pulls/${pr}?tab=files&finding=${fx.ids.f1}`, { waitUntil: "networkidle" });
await page.keyboard.press("j");
await page.waitForTimeout(200);
const focused = new URL(page.url()).searchParams.get("finding");
if (focused === fx.ids.f1) errors.push("keyboard: j did not advance the focused finding");
await page.goto(`${base}/login`, { waitUntil: "networkidle" });
await page.screenshot({ path: path.join(outDir, `00-login${suffix}.png`) });
// narrow viewport (sidebar collapses)
await page.setViewportSize({ width: 1024, height: 768 });
await shot("20-narrow-pr-files", `/pulls/${pr}?tab=files&finding=${fx.ids.f1}`);

await browser.close();
await server.close();
if (errors.length) {
  console.error("Smoke errors:\n" + errors.join("\n"));
  process.exit(1);
}
console.log("smoke OK");
