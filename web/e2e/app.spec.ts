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
    await expect(dialog.getByRole("tab", { name: /Local path/, selected: true })).toBeVisible();
    const submit = dialog.getByRole("button", { name: "Connect & index" });
    await expect(submit).toBeDisabled();
    await dialog.getByLabel("Repository path on the server").fill("/srv/code/new-project");
    await submit.click();
    await expect.poll(() => api.find("/api/repos").find((r) => r.method === "POST")?.body).toEqual({ provider: "local", path: "/srv/code/new-project" });
    await expect(dialog).toHaveCount(0);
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
  test("review defaults form tracks unsaved changes", async ({ page }) => {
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
