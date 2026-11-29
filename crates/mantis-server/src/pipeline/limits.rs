//! Usage limits for a shared (public) MANTIS server: which repository owners may
//! use its AI reviews and how many. Checked before any model call; a blocked
//! review is stored as `skipped:limit` and its summary comment says why.

use crate::{config::UsageLimits, state::AppState};
use chrono::{Datelike, Duration, TimeZone, Utc};
use mantis_core::Result;
use mantis_db::RepoRow;
use uuid::Uuid;

/// Whether `owner` is on the allowlist (an empty allowlist allows everyone).
pub fn account_allowed(l: &UsageLimits, owner: &str) -> bool {
    l.allowed_accounts.is_empty() || l.allowed_accounts.contains(&owner.to_ascii_lowercase())
}

/// Why a review may not run, as the text posted to the pull request. `owner` is
/// the repository owner; `org` is the MANTIS organization holding the repository
/// (they differ for public repositories added read-only), and either may be listed.
pub fn decide(l: &UsageLimits, owner: &str, org: &str, daily_used: i64, monthly_used: i64) -> Option<String> {
    let listed = |list: &Vec<String>| list.contains(&owner.to_ascii_lowercase()) || list.contains(&org.to_ascii_lowercase());
    if !l.allowed_accounts.is_empty() && !listed(&l.allowed_accounts) {
        return Some(format!(
            "Review skipped: this MANTIS server only reviews repositories of approved accounts, and `{owner}` is not one of them. \
             MANTIS is open source and free to self-host if you want reviews on your own repositories."
        ));
    }
    if l.monthly > 0 && monthly_used >= i64::from(l.monthly) {
        return Some(format!(
            "Review skipped: this MANTIS server has used its {} reviews for this month. Reviews resume on the 1st (UTC); \
             then comment `@mantis review` to review this pull request.",
            l.monthly
        ));
    }
    if l.daily_per_account > 0 && !listed(&l.unlimited_accounts) && daily_used >= i64::from(l.daily_per_account) {
        return Some(format!(
            "Review skipped: `{owner}` has used its {} reviews for the last 24 hours on this MANTIS server. \
             Comment `@mantis review` later to review this pull request.",
            l.daily_per_account
        ));
    }
    None
}

/// `Some(reason)` when `repo`'s owner may not start another review now.
/// Local repositories (on the server's own disk) are never limited.
pub async fn check(state: &AppState, repo: &RepoRow, review_id: Uuid) -> Result<Option<String>> {
    let l = &state.cfg.limits;
    if repo.provider == "local" {
        return Ok(None);
    }
    let now = Utc::now();
    let month_start = Utc.with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0).single().unwrap_or(now);
    let daily = if l.daily_per_account > 0 {
        state.db.count_model_reviews(now - Duration::hours(24), Some(&repo.owner), review_id).await?
    } else {
        0
    };
    let monthly = if l.monthly > 0 { state.db.count_model_reviews(month_start, None, review_id).await? } else { 0 };
    let org = state.db.get_org(repo.org_id).await?;
    Ok(decide(l, &repo.owner, &org.slug, daily, monthly))
}

/// The account check for "Ask MANTIS" (same allowlist as reviews).
pub fn question_blocked_account(l: &UsageLimits, owner: &str, org: &str) -> Option<String> {
    let listed = |list: &Vec<String>| list.contains(&owner.to_ascii_lowercase()) || list.contains(&org.to_ascii_lowercase());
    (!l.allowed_accounts.is_empty() && !listed(&l.allowed_accounts))
        .then(|| format!("This MANTIS server only answers questions for approved accounts, and `{owner}` is not one of them."))
}

/// Daily question limit for this account (0 = unlimited; unlimited accounts skip it).
pub fn daily_question_limit(l: &UsageLimits, owner: &str, org: &str) -> u32 {
    let exempt = l.unlimited_accounts.contains(&owner.to_ascii_lowercase()) || l.unlimited_accounts.contains(&org.to_ascii_lowercase());
    if exempt {
        0
    } else {
        l.daily_questions
    }
}

pub fn question_limit_message(l: &UsageLimits, a: mantis_db::chat::Admission) -> Option<String> {
    use mantis_db::chat::Admission;
    match a {
        Admission::Admitted => None,
        Admission::MonthlyLimit => Some(format!(
            "This MANTIS server has answered its {} questions for this month. Questions resume on the 1st (UTC).",
            l.monthly_questions
        )),
        Admission::DailyLimit => Some(format!(
            "This account has asked {} questions in the last 24 hours, the limit on this MANTIS server. Try again later.",
            l.daily_questions
        )),
    }
}

/// Admit one question for `repo`'s organization and store it, with its pending
/// answer, in `thread_id` (see [`mantis_db::Db::admit_and_ask`]): the limits
/// check and every write happen in one transaction. `Err(reason)` when blocked.
pub async fn admit_and_ask(
    state: &AppState,
    repo: &RepoRow,
    thread_id: uuid::Uuid,
    question: &str,
    key: Option<&str>,
) -> Result<std::result::Result<(mantis_db::chat::ChatMessageRow, mantis_db::chat::ChatMessageRow), String>> {
    let l = &state.cfg.limits;
    let org = state.db.get_org(repo.org_id).await?;
    if let Some(reason) = question_blocked_account(l, &repo.owner, &org.slug) {
        return Ok(Err(reason));
    }
    let now = Utc::now();
    let month_start = Utc.with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0).single().unwrap_or(now);
    let daily = daily_question_limit(l, &repo.owner, &org.slug);
    let res = state
        .db
        .admit_and_ask(
            repo.org_id,
            thread_id,
            question,
            key,
            now - Duration::hours(24),
            i64::from(daily),
            month_start,
            i64::from(l.monthly_questions),
        )
        .await?;
    Ok(res.map_err(|a| question_limit_message(l, a).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(allowed: &[&str], unlimited: &[&str], daily: u32, monthly: u32) -> UsageLimits {
        UsageLimits {
            allowed_accounts: allowed.iter().map(|s| s.to_string()).collect(),
            unlimited_accounts: unlimited.iter().map(|s| s.to_string()).collect(),
            daily_per_account: daily,
            monthly,
            daily_questions: daily,
            monthly_questions: monthly,
        }
    }

    #[test]
    fn defaults_allow_everyone_within_quota() {
        assert_eq!(decide(&UsageLimits::default(), "anyone", "anyone", 1_000, 1_000_000), None);
        assert_eq!(decide(&limits(&[], &[], 10, 300), "alice", "alice", 9, 299), None);
    }

    #[test]
    fn allowlist_is_case_insensitive() {
        let l = limits(&["ctrl-joy"], &[], 0, 0);
        assert_eq!(decide(&l, "Ctrl-Joy", "x", 0, 0), None);
        assert_eq!(decide(&l, "facebook", "ctrl-joy", 0, 0), None, "a public repo added by an allowed org");
        assert!(decide(&l, "mallory", "mallory", 0, 0).unwrap().contains("approved accounts"));
    }

    #[test]
    fn daily_and_monthly_limits() {
        let l = limits(&[], &["ctrl-joy"], 10, 300);
        assert!(decide(&l, "alice", "alice", 10, 5).unwrap().contains("last 24 hours"));
        assert_eq!(decide(&l, "Ctrl-Joy", "ctrl-joy", 50, 5), None, "unlimited accounts skip the daily limit");
        assert!(decide(&l, "Ctrl-Joy", "ctrl-joy", 0, 300).unwrap().contains("this month"), "the monthly cap applies to everyone");
    }

    #[test]
    fn question_limits() {
        use mantis_db::chat::Admission;
        let l = limits(&["ctrl-joy", "alice"], &["ctrl-joy"], 2, 5);
        assert_eq!(question_blocked_account(&l, "alice", "alice"), None);
        assert_eq!(question_blocked_account(&l, "facebook", "ctrl-joy"), None, "public repo added by an allowed org");
        assert!(question_blocked_account(&l, "mallory", "mallory").unwrap().contains("approved accounts"));
        assert_eq!(daily_question_limit(&l, "alice", "alice"), 2);
        assert_eq!(daily_question_limit(&l, "facebook", "ctrl-joy"), 0, "unlimited org");
        assert!(question_limit_message(&l, Admission::DailyLimit).unwrap().contains("last 24 hours"));
        assert!(question_limit_message(&l, Admission::MonthlyLimit).unwrap().contains("this month"));
        assert_eq!(question_limit_message(&l, Admission::Admitted), None);
    }
}
