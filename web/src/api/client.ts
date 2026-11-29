import type { ApiErrorBody } from "./types";

/**
 * Backend origin for split deployments, from the build-time `VITE_API_BASE_URL`
 * (e.g. "https://mantis-api.example.com"). Empty (the default) means same origin:
 * the Vite dev proxy, the Rust server serving dist/, or a Vercel rewrite of /api/*.
 * Cross-origin mode needs CORS with credentials and a cookie the browser will send
 * cross-origin; see web/README.md. The rewrite is the recommended setup.
 */
export const API_ORIGIN = normalizeOrigin(import.meta.env.VITE_API_BASE_URL);
export const API_BASE = `${API_ORIGIN}/api`;

export function normalizeOrigin(v: string | undefined | null): string {
  return (v ?? "").trim().replace(/\/+$/, "");
}

/** Prefixes a root-relative URL (e.g. "/api/events") with API_ORIGIN; anything else is returned as is. */
export function resolveApiUrl(url: string, origin: string = API_ORIGIN): string {
  return origin && url.startsWith("/") && !url.startsWith("//") ? `${origin}${url}` : url;
}

/** Typed API error. `status` is the HTTP status (0 for network failure). */
export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
  }
  get isNotImplemented(): boolean {
    return this.status === 404 || this.status === 501;
  }
  get isUnauthorized(): boolean {
    return this.status === 401;
  }
  get isForbidden(): boolean {
    return this.status === 403;
  }
}

function isErrorBody(x: unknown): x is ApiErrorBody {
  return (
    typeof x === "object" &&
    x !== null &&
    "error" in x &&
    typeof (x as { error: unknown }).error === "object" &&
    (x as { error: object | null }).error !== null
  );
}

type Query = Record<string, string | number | boolean | null | undefined>;

export function buildUrl(path: string, query?: Query): string {
  const qs = new URLSearchParams();
  if (query) {
    for (const [k, v] of Object.entries(query)) {
      if (v === undefined || v === null || v === "") continue;
      qs.set(k, String(v));
    }
  }
  const s = qs.toString();
  return `${API_BASE}${path}${s ? `?${s}` : ""}`;
}

export interface RequestOptions {
  query?: Query;
  body?: unknown;
  signal?: AbortSignal;
}

let onUnauthorized: (() => void) | null = null;
/** Registered by the app shell so any 401 sends the user to /login. */
export function setUnauthorizedHandler(fn: (() => void) | null) {
  onUnauthorized = fn;
}

export async function request<T>(method: string, path: string, opts: RequestOptions = {}): Promise<T> {
  const headers: Record<string, string> = { Accept: "application/json" };
  let body: BodyInit | undefined;
  if (opts.body !== undefined) {
    headers["Content-Type"] = "application/json";
    body = JSON.stringify(opts.body);
  }
  let res: Response;
  try {
    res = await fetch(buildUrl(path, opts.query), {
      method,
      headers,
      body,
      credentials: "include",
      signal: opts.signal,
    });
  } catch (e) {
    if (e instanceof DOMException && e.name === "AbortError") throw e;
    throw new ApiError(0, "network_error", "Could not reach the MANTIS API. Is the server running?");
  }

  const text = await res.text();
  let data: unknown = undefined;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      data = text;
    }
  }

  if (!res.ok) {
    if (res.status === 401 && onUnauthorized && !path.startsWith("/auth/")) onUnauthorized();
    if (isErrorBody(data)) {
      throw new ApiError(res.status, data.error.code || String(res.status), data.error.message || res.statusText);
    }
    const fallback =
      res.status === 404
        ? "This endpoint is not available on the server (404)."
        : res.status === 501
          ? "Not implemented on the server yet (501)."
          : typeof data === "string" && data.length < 300 && data
            ? data
            : res.statusText || `HTTP ${res.status}`;
    throw new ApiError(res.status, `http_${res.status}`, fallback);
  }
  return data as T;
}

/** Unwraps list responses. Accepts a bare array or `{ items: [...] }`. */
export function unwrapList<T>(data: unknown): T[] {
  if (Array.isArray(data)) return data as T[];
  if (data && typeof data === "object") {
    const o = data as Record<string, unknown>;
    for (const k of ["items", "data", "results"]) {
      if (Array.isArray(o[k])) return o[k] as T[];
    }
  }
  return [];
}

export const api = {
  get: <T>(path: string, query?: Query, signal?: AbortSignal) => request<T>("GET", path, { query, signal }),
  list: async <T>(path: string, query?: Query, signal?: AbortSignal) =>
    unwrapList<T>(await request<unknown>("GET", path, { query, signal })),
  post: <T>(path: string, body?: unknown) => request<T>("POST", path, { body: body ?? {} }),
  put: <T>(path: string, body?: unknown) => request<T>("PUT", path, { body }),
  patch: <T>(path: string, body?: unknown) => request<T>("PATCH", path, { body }),
  del: <T>(path: string) => request<T>("DELETE", path),
};

export function errorMessage(e: unknown): string {
  if (e instanceof ApiError) return e.message;
  if (e instanceof Error) return e.message;
  return String(e);
}
