import type { FindingCategory, LearningStat } from "@/api/types";

/**
 * Categories feedback learning may suppress. Mirrors `SUPPRESSIBLE_CATEGORIES` in
 * mantis-db (findings.rs): logic and security categories are never suppressed, and
 * Critical findings bypass suppression in the validator.
 */
export const SUPPRESSIBLE_CATEGORIES: readonly FindingCategory[] = ["performance", "architecture", "missing_tests", "code_quality", "style"];

export const SUPPRESSION_RULE =
  "A category is suppressed once it is ignored 3+ times (under 20% addressed) or net downvoted (2+ 👎 outnumbering 👍); critical and logic/security findings always surface.";

export function isSuppressible(category: string): boolean {
  return (SUPPRESSIBLE_CATEGORIES as readonly string[]).includes(category);
}

/** Share of comments addressed, 0..1, or null when none were made. */
export function addressedRate(s: Pick<LearningStat, "made" | "addressed">): number | null {
  return s.made > 0 ? Math.min(1, s.addressed / s.made) : null;
}

/** Why the server suppresses this category (same conditions as `Db::suppressed_categories`), or null. */
export function suppressionReason(s: LearningStat): string | null {
  const reasons: string[] = [];
  if (s.downvotes >= 2 && s.downvotes > s.upvotes) reasons.push(`net downvoted (${s.downvotes} 👎 vs ${s.upvotes} 👍)`);
  if (s.made >= 3 && s.addressed / s.made < 0.2 && s.downvotes >= s.upvotes) {
    const ignored = s.made - s.addressed;
    reasons.push(`ignored ${ignored} of ${s.made} times`);
  }
  return reasons.length ? reasons.join(" · ") : null;
}

export type CategoryState = "suppressed" | "always" | "active";

/** How the next review treats this category. `suppressed` comes from the server's list. */
export function categoryState(category: string, suppressed: ReadonlySet<string>): CategoryState {
  if (suppressed.has(category)) return "suppressed";
  if (!isSuppressible(category)) return "always";
  return "active";
}
