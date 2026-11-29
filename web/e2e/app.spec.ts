import { readFile } from "node:fs/promises";
import { expect, fx, test } from "./support";

const pr = fx.ids.pr42;
const repoApi = fx.ids.repoApi;

test.describe("overview", () => {
  test("shows headline stats, recent reviews and live jobs", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { level: 1, name: "Overview" })).toBeVisible();
    // signed-in shell
    await expect(page.getByRole("button", { name: "User menu" })).toContainText("fixture-dev");
    await expect(page.getByText("Fixture Org (fake data)")).toBeVisible();

    const main = page.locator("main");
    await expect(main.getByText("Reviews", { exact: true })).toBeVisible();
    await expect(main.getByText("214", { exact: true })).toBeVisible();
    await expect(main.getByText("389", { exact: true })).toBeVisible();
    await expect(main.getByText("62%", { exact: true })).toBeVisible();

    const recent = main.locator("section", { hasText: "Recent reviews" });
    await expect(recent.getByRole("link", { name: "Simplify user lookup and admin endpoints" })).toBeVisible();
    await expect(recent.getByRole("link", { name: "Add invoice rounding helper" })).toBeVisible();

    // Active jobs fold in the (canned) SSE progress stream.
    const jobs = main.locator("section", { hasText: "Active jobs" });
    await expect(jobs.getByText("Index local/fixture-web")).toBeVisible();
    await expect(jobs.getByText(/parsing files 121\/188/)).toBeVisible();
  });

  test("command palette opens with / and finds a pull request", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { level: 1, name: "Overview" })).toBeVisible();
    await page.keyboard.press("/");
    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeVisible();
    const input = dialog.getByRole("combobox", { name: "Search" });
    await expect(input).toBeFocused();
    await input.fill("invoice");
    const option = dialog.getByRole("option", { name: /Add invoice rounding helper/ });
    await expect(option).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
  });

  test("sidebar navigates between sections", async ({ page }) => {
    await page.goto("/");
    await page.getByRole("navigation").getByRole("link", { name: "Pull Requests" }).click();
    await expect(page).toHaveURL(/\/pulls$/);
    await expect(page.getByRole("heading", { level: 1, name: "Pull Requests" })).toBeVisible();
    await expect(page.getByRole("link", { name: "Bump tokio" })).toBeVisible();
  });
});

test.describe("repository", () => {
  test("repository list shows indexed repos", async ({ page }) => {
    await page.goto("/repos");
    const table = page.locator("main table");
    await expect(table.getByRole("link", { name: /example\/fixture-api/ })).toBeVisible();
    await expect(table.getByRole("link", { name: /local\/fixture-web/ })).toBeVisible();
    await expect(table.getByText("Indexing")).toBeVisible();
  });

  test("row actions menu and remove confirmation", async ({ page }) => {
    await page.goto("/repos");
    await page.getByRole("button", { name: "Actions for example/fixture-api" }).click();
    const menu = page.getByRole("menu");
    await expect(menu.getByRole("menuitem", { name: "Full re-index" })).toBeVisible();
    await menu.getByRole("menuitem", { name: "Remove" }).click();
    const confirm = page.getByRole("dialog", { name: "Remove repository" });
    await expect(confirm).toBeVisible();
    await confirm.getByRole("button", { name: "Cancel" }).click();
    await expect(confirm).toHaveCount(0);
  });

  test("connect dialog posts a local repository", async ({ page, api }) => {
    await page.goto("/repos");
    await page.getByRole("button", { name: "Connect repository" }).first().click();
    const dialog = page.getByRole("dialog", { name: "Connect repository" });
    await dialog.getByRole("tab", { name: /Local path/ }).click();
    const submit = dialog.getByRole("button", { name: "Connect & index" });
    await expect(submit).toBeDisabled();
    await dialog.getByLabel("Repository path on the server").fill("/srv/code/new-project");
    await submit.click();
    await expect.poll(() => api.find("/api/repos").find((r) => r.method === "POST")?.body).toEqual({ provider: "local", path: "/srv/code/new-project" });
    await expect(dialog).toHaveCount(0);
  });

  test("connect dialog lists your GitHub repositories and adds one read-only", async ({ page, api }) => {
    await page.goto("/repos");
    await page.getByRole("button", { name: "Connect repository" }).first().click();
    const dialog = page.getByRole("dialog", { name: "Connect repository" });
    await expect(dialog.getByRole("tab", { name: /Your repositories/, selected: true })).toBeVisible();
    const list = dialog.getByRole("list", { name: "Your repositories" });
    const row = list.getByRole("listitem").filter({ hasText: "fixture-dev/side-project" });
    await expect(row.getByRole("link", { name: "Install app" })).toHaveAttribute("href", /installations\/new\/permissions\?suggested_target_id=1/);
    await expect(list.getByRole("listitem").filter({ hasText: "fixture-dev/dotfiles" }).getByText("Connected · read-only")).toBeVisible();
    await row.getByRole("button", { name: "Add read-only" }).click();
    await expect.poll(() => api.find("/api/repos").find((r) => r.method === "POST")?.body).toEqual({ provider: "github", owner: "fixture-dev", name: "side-project" });
  });

  test("connect dialog adds any public repository from a link", async ({ page, api }) => {
    await page.goto("/repos");
    await page.getByRole("button", { name: "Connect repository" }).first().click();
    const dialog = page.getByRole("dialog", { name: "Connect repository" });
    await dialog.getByRole("tab", { name: /Any public repository/ }).click();
    const submit = dialog.getByRole("button", { name: "Add & index" });
    await expect(submit).toBeDisabled();
    await dialog.getByLabel("GitHub repository").fill("https://github.com/some-org/some-repo/pull/7");
    await submit.click();
    await expect.poll(() => api.find("/api/repos").find((r) => r.method === "POST")?.body).toEqual({ provider: "github", owner: "some-org", name: "some-repo" });
  });

  test("ask tab answers with cited code and sends follow-ups", async ({ page, api }) => {
    await page.goto(`/repos/${repoApi}/ask`);
    const chat = page.getByRole("region", { name: "Ask MANTIS" });
    await expect(chat.getByText("Ask about example/fixture-api")).toBeVisible();
    await chat.getByRole("button", { name: "Where is authentication handled?" }).click();
    await expect.poll(() => api.find(`/api/repos/${repoApi}/chat`).find((r) => r.method === "POST")?.body).toEqual({ question: "Where is authentication handled?", thread_id: null, pr_id: null });
    await expect(chat.getByRole("link", { name: "src/db/users.rs:4-9" })).toHaveAttribute("href", /\/files\?path=src%2Fdb%2Fusers\.rs&line=4/);
    await expect(chat.getByLabel("Sources").getByRole("link")).toHaveCount(3);
    await expect(chat.getByText("No AI model is configured")).toBeVisible();
    await chat.getByLabel("Your question").fill("And where are sessions stored?");
    await chat.getByLabel("Your question").press("Enter");
    await expect.poll(() => api.find(`/api/repos/${repoApi}/chat`).filter((r) => r.method === "POST").at(-1)?.body).toEqual({ question: "And where are sessions stored?", thread_id: "00000000-0000-4000-8000-000000000070", pr_id: null });
  });

  test("overview tab shows stats, languages and index runs", async ({ page }) => {
    await page.goto(`/repos/${repoApi}/overview`);
    await expect(page.getByText("example/fixture-api").first()).toBeVisible();
    const sections = page.getByRole("navigation", { name: "Repository sections" });
    await expect(sections.getByRole("link", { name: "Overview" })).toHaveAttribute("aria-current", "page");
    const main = page.locator("main");
    await expect(main.getByText("3,870").first()).toBeVisible();
    await expect(main.getByText("11,240").first()).toBeVisible();
    await expect(main.locator("section", { hasText: "Languages" }).getByText("Rust")).toBeVisible();
    const runs = main.locator("section", { hasText: "Index runs" });
    await expect(runs.getByText("git fetch failed")).toBeVisible();
    await expect(runs.getByRole("row")).toHaveCount(4); // header + 3 runs

    await sections.getByRole("link", { name: "Files" }).click();
    await expect(page).toHaveURL(new RegExp(`/repos/${repoApi}/files`));
    await expect(sections.getByRole("link", { name: "Files" })).toHaveAttribute("aria-current", "page");
  });

  test("files tab renders the source in Monaco at the requested line", async ({ page }) => {
    await page.goto(`/repos/${repoApi}/files?path=src/db/users.rs&line=6`);
    const editor = page.locator(".monaco-editor").first();
    await expect(editor).toBeVisible();
    await expect(editor).toHaveClass(/\bvs\b/);
    await expect(editor.locator(".view-lines")).toContainText("find_by_login");
    await expect(editor.locator(".mantis-line-hl")).toHaveCount(1);
  });
});

test.describe("pull request review workspace", () => {
  test("summary tab shows the review, merge score and change-flow diagram", async ({ page }) => {
    await page.goto(`/pulls/${pr}`);
    await expect(page.getByRole("heading", { level: 1 })).toContainText("Simplify user lookup and admin endpoints");
    await expect(page.getByRole("heading", { level: 1 })).toContainText("#42");
    await expect(page.getByRole("tab", { name: "Summary", selected: true })).toBeVisible();
    await expect(page.getByRole("tab", { name: /Files\s*3/ })).toBeVisible();
    await expect(page.getByRole("tab", { name: /Rejected\s*1/ })).toBeVisible();
    await expect(page.getByLabel("Review history")).toContainText("Latest · succeeded · c0ffee1");
    await expect(page.getByRole("button", { name: "Re-run review" })).toBeEnabled();
    await expect(page.getByText("Mock AI — not real model analysis.")).toBeVisible();

    const summary = page.getByRole("tabpanel");
    await expect(summary.getByText("(SQL injection, reproduced in sandbox)")).toBeVisible();
    const details = summary.locator("section", { hasText: "Review details" });
    await expect(details.getByText("8 (1 failed)")).toBeVisible();
    // Mermaid renders the sequence diagram to SVG.
    await expect(summary.locator("section", { hasText: "Change flow" }).locator("svg").first()).toContainText("db::users::find_by_login");
  });

  test("files tab shows the diff with inline findings, and keyboard navigation", async ({ page }) => {
    await page.goto(`/pulls/${pr}?tab=files&finding=${fx.ids.f1}`);
    const panel = page.getByRole("tabpanel");
    await expect(page.getByRole("tab", { name: /Files/, selected: true })).toBeVisible();
    await expect(panel.getByText("users.rs", { exact: true })).toBeVisible();
    await expect(panel.getByText("handlers.rs", { exact: true })).toBeVisible();
    await expect(panel.getByText("Cargo.toml", { exact: true })).toBeVisible();
    await expect(panel.getByText(`let sql = format!("SELECT id, login, email FROM users WHERE login = '{}'", login);`).first()).toBeVisible();
    await expect(panel.getByText("SQL injection: login interpolated into query string")).toBeVisible();
    await expect(panel.getByText("1 / 4 findings")).toBeVisible();

    // j moves focus to the next finding (URL state).
    await page.keyboard.press("j");
    await expect(page).not.toHaveURL(new RegExp(`finding=${fx.ids.f1}`));
    await expect(panel.getByText("2 / 4 findings")).toBeVisible();
  });

  test("diff layout toggles to split and is remembered", async ({ page }) => {
    await page.goto(`/pulls/${pr}?tab=files&finding=${fx.ids.f1}`);
    const layout = page.getByRole("radiogroup", { name: "Diff layout" });
    await expect(layout.getByRole("radio", { name: "Unified" })).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("s");
    await expect(layout.getByRole("radio", { name: "Split" })).toHaveAttribute("aria-checked", "true");
    expect(await page.evaluate(() => localStorage.getItem("mantis.diff.mode"))).toBe("split");
    await page.reload();
    await expect(page.getByRole("radiogroup", { name: "Diff layout" }).getByRole("radio", { name: "Split" })).toHaveAttribute("aria-checked", "true");
    await layout.getByRole("radio", { name: "Unified" }).click();
    await expect(layout.getByRole("radio", { name: "Unified" })).toHaveAttribute("aria-checked", "true");
  });

  test("agents, tests and rejected tabs", async ({ page }) => {
    await page.goto(`/pulls/${pr}`);
    await page.getByRole("tab", { name: /Agents/ }).click();
    await expect(page).toHaveURL(/tab=agents/);
    await expect(page.locator('[aria-label^="security task"]').first()).toBeVisible();

    await page.getByRole("tab", { name: "Tests" }).click();
    await expect(page.getByRole("tabpanel")).toContainText("cargo test");

    await page.getByRole("tab", { name: /Rejected/ }).click();
    await expect(page.getByRole("tabpanel")).toContainText("Possible missing index on users.login");
  });
});

test.describe("fix hand-off", () => {
  test("Fix menu fetches lazily, links to Cursor, copies the prompt and downloads the patch", async ({ page, context, api }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    const fix = fx.findingFix(fx.ids.f1)!;
    await page.goto(`/pulls/${pr}?tab=files&finding=${fx.ids.f1}`);
    const thread = page.locator(`[data-finding="${fx.ids.f1}"]`);
    await expect(thread.getByText("SQL injection: login interpolated into query string")).toBeVisible();
    expect(api.find(`/api/findings/${fx.ids.f1}/fix`)).toHaveLength(0); // nothing fetched until the menu opens

    await thread.getByRole("button", { name: "Fix", exact: true }).click();
    const menu = page.getByRole("menu", { name: "Fix" });
    const cursor = menu.getByRole("menuitem", { name: "Open in Cursor", exact: true });
    await expect(cursor).toHaveAttribute("href", fix.cursor_url);
    expect(fix.cursor_url).toMatch(/^cursor:\/\/anysphere\.cursor-deeplink\/prompt\?text=Fix%20this%20issue/);
    await expect(menu.getByRole("menuitem", { name: "Open in Cursor on the web" })).toHaveAttribute("href", fix.cursor_web_url);
    await expect(menu).toContainText("feat/user-lookup");
    expect(api.find(`/api/findings/${fx.ids.f1}/fix`)).toHaveLength(1);

    await menu.getByRole("menuitem", { name: "Copy prompt" }).click();
    await expect(menu).toHaveCount(0);
    await expect(thread.getByRole("status")).toHaveText("Prompt copied");
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(fix.prompt);
    await expect(page.getByRole("menu")).toHaveCount(0);

    await thread.getByRole("button", { name: "Fix", exact: true }).click();
    await page.getByRole("menuitem", { name: "Copy Claude Code command" }).click();
    await expect(thread.getByRole("status")).toHaveText("Command copied");
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(fix.claude_code_command);
    await expect(page.getByRole("menu")).toHaveCount(0); // let the close animation finish before reopening

    await thread.getByRole("button", { name: "Fix", exact: true }).click();
    const [download] = await Promise.all([page.waitForEvent("download"), page.getByRole("menuitem", { name: /Download patch/ }).click()]);
    expect(download.suggestedFilename()).toBe(fix.patch_filename);
    expect(await readFile((await download.path())!, "utf8")).toBe(fix.patch);
    await expect(thread.getByRole("status")).toHaveText(`Saved ${fix.patch_filename}`);
  });

  test("findings without a concrete replacement offer no patch, and the summary table has a Fix menu", async ({ page }) => {
    await page.goto(`/pulls/${pr}`);
    const row = page.getByRole("row", { name: /Repeated identical query in a loop/ });
    await row.getByRole("button", { name: "Fix" }).click();
    const menu = page.getByRole("menu", { name: "Fix" });
    await expect(menu.getByRole("menuitem", { name: "Copy prompt" })).toBeVisible();
    await expect(menu.getByRole("menuitem", { name: /Download patch/ })).toHaveCount(0);
    await expect(menu).toContainText("No patch: this finding has no concrete replacement.");
    await page.keyboard.press("Escape");
    // Using the menu does not trigger the row's navigation to the Files tab.
    await expect(page).not.toHaveURL(/tab=files/);
  });

  test("GitHub deep link /reviews/:id?finding= focuses the finding and opens its Fix menu", async ({ page }) => {
    await page.goto(`/reviews/${fx.ids.review}?finding=${fx.ids.f2}`);
    await expect(page).toHaveURL(new RegExp(`/pulls/${pr}\\?review=${fx.ids.review}&tab=files&finding=${fx.ids.f2}$`));
    await expect(page.getByRole("tab", { name: /Files/, selected: true })).toBeVisible();
    const thread = page.locator(`[data-finding="${fx.ids.f2}"]`);
    await expect(thread).toHaveClass(/ring-2/);
    await expect(thread).toBeInViewport();
    const menu = page.getByRole("menu", { name: "Fix" });
    await expect(menu.getByRole("menuitem", { name: "Open in Cursor", exact: true })).toHaveAttribute("href", fx.findingFix(fx.ids.f2)!.cursor_url);
    await expect(menu.getByRole("menuitem", { name: /Download patch/ })).toBeVisible();

    // j/k navigation afterwards does not reopen the menu
    await page.keyboard.press("Escape");
    await expect(menu).toHaveCount(0);
    await page.keyboard.press("j");
    await expect(page).not.toHaveURL(new RegExp(`finding=${fx.ids.f2}`));
    await expect(page.getByRole("menu")).toHaveCount(0);
  });

  test("/reviews/:id without a finding opens the review summary", async ({ page }) => {
    await page.goto(`/reviews/${fx.ids.reviewLarge}`);
    await expect(page).toHaveURL(new RegExp(`/pulls/${fx.ids.pr44}\\?review=${fx.ids.reviewLarge}$`));
    await expect(page.getByRole("tab", { name: "Summary", selected: true })).toBeVisible();
  });
});

test.describe("pull request size", () => {
  test("large PR shows the size badge, the small-PR callout and the suggested split", async ({ page, context }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    await page.goto(`/pulls/${fx.ids.pr44}`);
    await expect(page.getByRole("heading", { level: 1 })).toContainText("Move billing into its own module");
    await expect(page.getByLabel("Size L: 688 lines · 13 files").first()).toBeVisible();

    const callout = page.getByRole("region", { name: "Large pull request" });
    await expect(callout).toContainText("Smaller PRs get faster, better reviews: under ~200 changed lines merge much faster, and ~50 is the sweet spot.");
    await expect(callout).toContainText("Suggested split · 3 PRs, merge in this order");
    const parts = callout.getByRole("listitem", { name: /^Part \d$/ });
    await expect(parts).toHaveCount(3);
    await expect(parts.nth(0)).toContainText("src/billing");
    await expect(parts.nth(0)).toContainText("302 lines");
    await expect(parts.nth(1)).toContainText("builds on #1");
    await expect(parts.nth(2)).toContainText("builds on #1, #2");
    await expect(parts.nth(0)).toContainText("gt split --by-file 'src/billing/**' --by-file 'tests/billing_test.rs'");
    await expect(parts.nth(1)).toContainText("gt split --by-file 'src/db/**' --by-file 'migrations/0007_invoices.sql'");
    await expect(parts.nth(2)).not.toContainText("gt split");

    // files are collapsible
    await expect(parts.nth(1).getByText("src/db/invoices.rs")).toHaveCount(0);
    await parts.nth(1).getByRole("button", { name: "3 files" }).click();
    await expect(parts.nth(1).getByText("src/db/invoices.rs")).toBeVisible();

    await parts.nth(0).getByRole("button", { name: "Copy" }).click();
    await expect(parts.nth(0).getByRole("button", { name: "Copied" })).toBeVisible();

    // the Files tab lists the same 14 changed files the header counts (13 reviewed + Cargo.lock)
    await expect(page.getByRole("tab", { name: /Files\s*14/ })).toBeVisible();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("gt split --by-file 'src/billing/**' --by-file 'tests/billing_test.rs'");
  });

  test("small PR gets a badge but no callout; the PR list shows sizes", async ({ page }) => {
    await page.goto(`/pulls/${pr}`);
    await expect(page.getByLabel("Size XS: 15 lines · 3 files").first()).toBeVisible();
    await expect(page.getByRole("tabpanel").getByText("(SQL injection, reproduced in sandbox)")).toBeVisible();
    await expect(page.getByRole("region", { name: "Large pull request" })).toHaveCount(0);

    await page.goto("/pulls");
    await expect(page.getByRole("columnheader", { name: "Size" })).toBeVisible();
    await expect(page.getByRole("row", { name: /Move billing into its own module/ }).getByLabel("Size L: 701 lines · 14 files (estimated)")).toBeVisible();
    await expect(page.getByRole("row", { name: /Simplify user lookup/ }).getByLabel("Size XS: 15 lines · 3 files (estimated)")).toBeVisible();
  });
});

test.describe("feedback learning", () => {
  test("repository Learning tab explains what MANTIS learned", async ({ page }) => {
    await page.goto(`/repos/${repoApi}/learning`);
    const sections = page.getByRole("navigation", { name: "Repository sections" });
    await expect(sections.getByRole("link", { name: "Learning" })).toHaveAttribute("aria-current", "page");
    await expect(page.getByRole("heading", { name: "What MANTIS learned" })).toBeVisible();
    const main = page.locator("main");

    const suppressed = main.locator("section", { hasText: "Suppressed categories" }).last();
    await expect(suppressed.getByText("Style", { exact: true })).toBeVisible();
    await expect(suppressed).toContainText("net downvoted (4 👎 vs 0 👍) · ignored 8 of 9 times");
    await expect(suppressed).toContainText("Missing tests");
    await expect(suppressed).toContainText("ignored 3+ times (under 20% addressed) or net downvoted (2+ 👎 outnumbering 👍); critical and logic/security findings always surface.");

    const rejected = main.locator("section", { hasText: "Comments your team rejected" });
    await expect(rejected).toContainText("Prefer if let over match with a single arm");
    await expect(rejected).toContainText("“We don't enforce this; rustfmt and clippy cover style.”");
    await expect(rejected).toContainText("no reason given");
    const endorsed = main.locator("section", { hasText: "Comments your team endorsed" });
    await expect(endorsed).toContainText("Database error silently discarded");

    const stats = main.locator("section", { hasText: "Per-category stats" });
    await expect(stats.getByRole("row", { name: /Logic error/ })).toContainText("always reviewed");
    await expect(stats.getByRole("row", { name: /^Style/ })).toContainText("suppressed");
    await expect(stats.getByRole("row", { name: /Error handling/ })).toContainText("6 (75%)");

    // owners can reset what MANTIS learned, after confirming
    const resetRequests: string[] = [];
    page.on("request", (r) => { if (r.method() === "DELETE") resetRequests.push(new URL(r.url()).pathname + new URL(r.url()).search); });
    await main.getByRole("button", { name: "Reset what MANTIS learned" }).click();
    const dialog = page.getByRole("dialog", { name: "Reset what MANTIS learned" });
    await expect(dialog).toContainText("example/fixture-api");
    await dialog.getByRole("checkbox", { name: /Also delete rules added with @mantis remember/ }).check();
    await dialog.getByRole("button", { name: "Reset" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(main.getByRole("status")).toHaveText("Removed 23 feedback entries, 6 category counters, 1 remembered rule.");
    expect(resetRequests).toEqual([`/api/repos/${repoApi}/learning?scope=all`]);
  });

  test("vote buttons explain what they teach, and learned rules are labelled", async ({ page }) => {
    await page.goto(`/pulls/${pr}?tab=files&finding=${fx.ids.f1}`);
    const thread = page.locator(`[data-finding="${fx.ids.f1}"]`);
    await thread.getByRole("button", { name: "Upvote: more like this" }).hover();
    await expect(page.getByRole("tooltip").filter({ hasText: "more like this" })).toContainText("Teaches MANTIS: 👍 more like this");
    await page.mouse.move(700, 120, { steps: 8 }); // Radix closes tooltips on pointer movement outside its grace area
    await expect(page.getByRole("tooltip")).toHaveCount(0);
    await thread.getByRole("button", { name: "Downvote: stop making these" }).hover();
    await expect(page.getByRole("tooltip").filter({ hasText: "stop making these" })).toContainText("Teaches MANTIS: 👎 stop making these");

    await page.goto("/rules");
    const row = page.getByRole("row", { name: /unwrap\(\) on configuration read at startup/ });
    await expect(row.getByText("learned", { exact: true })).toBeVisible();
    await row.getByText("learned", { exact: true }).hover();
    await expect(page.getByRole("tooltip")).toContainText("@mantis remember");
  });
});

test.describe("issues", () => {
  test("lists validated findings and filters through the API", async ({ page, api }) => {
    await page.goto("/issues");
    await expect(page.getByRole("heading", { level: 1, name: "Issues" })).toBeVisible();
    await expect(page.getByText("4 finding(s)")).toBeVisible();
    const rows = page.locator("main table tbody tr");
    await expect(rows).toHaveCount(4);
    const sqli = page.getByRole("link", { name: "SQL injection: login interpolated into query string" });
    await expect(sqli).toHaveAttribute("href", new RegExp(`/pulls/${pr}\\?tab=files&finding=${fx.ids.f1}`));
    await expect(rows.first()).toContainText("Critical");
    await expect(page.getByLabel("Status")).toHaveValue("open");

    await page.getByLabel("Severity").selectOption("critical");
    await expect(page).toHaveURL(/severity=critical/);
    await expect.poll(() => api.find("/api/findings").some((r) => r.url.searchParams.get("severity") === "critical")).toBe(true);

    await sqli.click();
    await expect(page).toHaveURL(new RegExp(`/pulls/${pr}\\?tab=files`));
    await expect(page.getByRole("tabpanel").getByText("1 / 4 findings")).toBeVisible();
  });
});

test.describe("settings", () => {
  test("review defaults form tracks unsaved changes and saves the review profile", async ({ page, api }) => {
    await page.goto("/settings");
    await expect(page.getByRole("heading", { level: 1, name: "Settings" })).toBeVisible();
    const defaults = page.locator("section", { hasText: "Review defaults" });
    await expect(defaults.getByText("Repositories inherit these unless they override them")).toBeVisible();
    const security = defaults.getByRole("switch", { name: "security agent" });
    await expect(security).toHaveAttribute("aria-checked", "true");
    await expect(defaults.getByRole("button", { name: "Save settings" })).toBeDisabled();

    await security.click();
    await expect(security).toHaveAttribute("aria-checked", "false");
    await expect(defaults.getByText("1 unsaved change(s)")).toBeVisible();
    await expect(defaults.getByRole("button", { name: "Save settings" })).toBeEnabled();

    await defaults.getByRole("button", { name: "Revert" }).click();
    await expect(security).toHaveAttribute("aria-checked", "true");
    await expect(defaults.getByText(/unsaved change/)).toHaveCount(0);

    // Review profile (CodeRabbit-style) saves through PATCH /settings with the camelCase key.
    const profile = defaults.getByRole("radiogroup", { name: /Review profile/ });
    await expect(profile.getByRole("radio", { name: "Chill" })).toHaveAttribute("aria-checked", "true");
    await expect(profile).toContainText("Inline only Critical/High; everything else in a collapsed section");
    await expect(profile).toContainText("Critical/High/Medium inline (default)");
    await expect(profile).toContainText("Every severity inline");
    await profile.getByRole("radio", { name: "Quiet" }).click();
    await expect(profile.getByRole("radio", { name: "Quiet" })).toHaveAttribute("aria-checked", "true");
    await expect(defaults.getByText("1 unsaved change(s)")).toBeVisible();
    await defaults.getByRole("button", { name: "Save settings" }).click();
    await expect.poll(() => api.find("/api/settings").find((r) => r.method === "PATCH")?.body).toEqual({ profile: "quiet" });
    await expect(defaults.getByLabel("Large PR above (lines)")).toHaveValue("500");
    await expect(defaults.getByLabel("Max inline comments")).toHaveValue("20");

    const providers = page.locator("section#ai");
    await expect(providers).toContainText("Mock only");
    await expect(providers).toContainText("ANTHROPIC_API_KEY");
  });
});

test.describe("dark mode", () => {
  test("theme toggle switches to dark, persists, and themes Monaco", async ({ page }) => {
    await page.emulateMedia({ colorScheme: "light" });
    await page.goto("/");
    const html = page.locator("html");
    await expect(html).not.toHaveClass(/\bdark\b/);
    await expect(page.locator("body")).toHaveCSS("background-color", "rgb(255, 255, 255)");

    await page.getByRole("button", { name: "Theme: system. Click to change." }).click();
    await expect(html).toHaveClass(/\bdark\b/);
    await expect(page.locator("body")).toHaveCSS("background-color", "rgb(13, 14, 16)");
    await expect(page.getByRole("button", { name: "Theme: dark. Click to change." })).toBeVisible();
    expect(await page.evaluate(() => localStorage.getItem("mantis.theme"))).toBe("dark");

    // persisted across a full reload, and client-side navigation keeps it
    await page.goto(`/repos/${repoApi}/files?path=src/db/users.rs&line=6`);
    await expect(html).toHaveClass(/\bdark\b/);
    await expect(page.locator(".monaco-editor").first()).toHaveClass(/vs-dark/);

    // dark → light → system
    await page.getByRole("button", { name: "Theme: dark. Click to change." }).click();
    await expect(html).not.toHaveClass(/\bdark\b/);
    await page.getByRole("button", { name: "Theme: light. Click to change." }).click();
    expect(await page.evaluate(() => localStorage.getItem("mantis.theme"))).toBe("system");
  });

  test("system preference is followed live", async ({ page }) => {
    await page.emulateMedia({ colorScheme: "dark" });
    await page.goto(`/pulls/${pr}`);
    const html = page.locator("html");
    await expect(html).toHaveClass(/\bdark\b/);
    await expect(page.getByRole("heading", { level: 1 })).toContainText("Simplify user lookup");
    await page.emulateMedia({ colorScheme: "light" });
    await expect(html).not.toHaveClass(/\bdark\b/);
  });
});
