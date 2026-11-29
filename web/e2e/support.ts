/**
 * Shared Playwright fixtures. Every test automatically gets:
 *  - all `/api/*` requests answered from the FAKE data in src/dev/fixtures.ts
 *    (SSE endpoints get a short canned event stream), and a log of those requests;
 *  - a check that the page raised no uncaught errors or console errors.
 */
import { test as base, expect, type Page } from "@playwright/test";
import * as fx from "../src/dev/fixtures";

export { expect, fx };

export interface ApiRequest {
  method: string;
  url: URL;
  /** Parsed JSON body, if any. */
  body: unknown;
}

export interface ApiLog {
  requests: ApiRequest[];
  /** Requests whose path matches, e.g. `api.find("/api/findings")`. */
  find(pathname: string): ApiRequest[];
}

const IGNORED_CONSOLE = /EventSource|net::ERR|Failed to load resource|React Router Future Flag/;

function sseBody(): string {
  const ev = [
    { event: "stage", stage: "index", message: "parsing files", repo_id: fx.ids.repoWeb, job_id: fx.jobs[0]!.id },
    { event: "progress", done: 121, total: 188, repo_id: fx.ids.repoWeb, job_id: fx.jobs[0]!.id },
    { event: "stage", stage: "execute", message: "running agents", job_id: fx.jobs[1]!.id },
    { event: "progress", done: 5, total: 12, job_id: fx.jobs[1]!.id },
  ];
  return ev.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("");
}

export async function mockApi(page: Page): Promise<ApiLog> {
  const requests: ApiLog["requests"] = [];
  // Match on the pathname: a `**/api/**` glob would also catch Vite's own
  // module requests such as /src/api/client.ts.
  await page.route(
    (u) => u.pathname.startsWith("/api/"),
    async (route) => {
      const req = route.request();
      const url = new URL(req.url());
      let body: unknown = undefined;
      try {
        body = req.postDataJSON();
      } catch {
        body = req.postData();
      }
      requests.push({ method: req.method(), url, body });
      if (url.pathname === "/api/events" || /\/stream$/.test(url.pathname)) {
        return route.fulfill({ status: 200, headers: { "content-type": "text/event-stream", "cache-control": "no-cache" }, body: sseBody() });
      }
      const r = fx.resolveFixture(req.method(), url.pathname, url.searchParams);
      if (!r) {
        return route.fulfill({ status: 404, contentType: "application/json", body: JSON.stringify({ error: { code: "not_found", message: `fixture missing for ${url.pathname}` } }) });
      }
      return route.fulfill({ status: r.status, contentType: "application/json", body: JSON.stringify(r.body) });
    },
  );
  return { requests, find: (p) => requests.filter((r) => r.url.pathname === p) };
}

export const test = base.extend<{ api: ApiLog; pageErrors: string[] }>({
  pageErrors: [
    async ({ page }, use) => {
      const errors: string[] = [];
      page.on("pageerror", (e) => errors.push(`pageerror: ${e.message}`));
      page.on("console", (m) => {
        if (m.type() === "error" && !IGNORED_CONSOLE.test(m.text())) errors.push(`console: ${m.text()}`);
      });
      await use(errors);
      expect(errors, "uncaught errors in the page").toEqual([]);
    },
    { auto: true },
  ],
  api: [async ({ page }, use) => use(await mockApi(page)), { auto: true }],
});
