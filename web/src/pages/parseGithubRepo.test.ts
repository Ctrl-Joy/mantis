import { describe, expect, it } from "vitest";
import { parseGithubRepo } from "./ReposPage";

describe("parseGithubRepo", () => {
  it("accepts owner/name and GitHub links", () => {
    expect(parseGithubRepo("Ctrl-Joy/mantis")).toEqual({ owner: "Ctrl-Joy", name: "mantis" });
    expect(parseGithubRepo(" https://github.com/Ctrl-Joy/mantis-bench-arena ")).toEqual({ owner: "Ctrl-Joy", name: "mantis-bench-arena" });
    expect(parseGithubRepo("github.com/owner/repo.git")).toEqual({ owner: "owner", name: "repo" });
    expect(parseGithubRepo("https://github.com/owner/repo/pull/12")).toEqual({ owner: "owner", name: "repo" });
  });
  it("rejects anything else", () => {
    expect(parseGithubRepo("")).toBeNull();
    expect(parseGithubRepo("just-a-name")).toBeNull();
    expect(parseGithubRepo("https://gitlab.com/owner/repo")).toBeNull();
  });
});
