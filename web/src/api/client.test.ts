import { describe, expect, it } from "vitest";
import { API_BASE, buildUrl, normalizeOrigin, resolveApiUrl } from "./client";

describe("api base URL", () => {
  it("defaults to same-origin /api", () => {
    expect(API_BASE).toBe("/api");
    expect(buildUrl("/repos", { q: "x", empty: "", none: null })).toBe("/api/repos?q=x");
    expect(resolveApiUrl("/api/events")).toBe("/api/events");
  });

  it("normalizes VITE_API_BASE_URL values", () => {
    expect(normalizeOrigin(undefined)).toBe("");
    expect(normalizeOrigin("  https://mantis-api.example.com/ ")).toBe("https://mantis-api.example.com");
  });

  it("prefixes root-relative URLs with the configured origin", () => {
    const o = "https://mantis-api.example.com";
    expect(resolveApiUrl("/api/reviews/1/stream", o)).toBe("https://mantis-api.example.com/api/reviews/1/stream");
    expect(resolveApiUrl("https://other.example/x", o)).toBe("https://other.example/x");
    expect(resolveApiUrl("//cdn.example/x", o)).toBe("//cdn.example/x");
  });
});
