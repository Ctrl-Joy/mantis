//! Request validation (`validator`): shared custom rules and the mapping of
//! validation errors to the API's `invalid` error shape.

use crate::error::ApiError;
use validator::{ValidationError, ValidationErrors, ValidationErrorsKind};

fn one_of(value: &str, allowed: &[&str], code: &'static str) -> Result<(), ValidationError> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        let mut e = ValidationError::new(code);
        e.message = Some(format!("must be one of: {}", allowed.join(", ")).into());
        Err(e)
    }
}

pub fn provider(v: &str) -> Result<(), ValidationError> {
    one_of(v, &["local", "github", "gitlab", "bitbucket"], "provider")
}

fn invalid(code: &'static str, message: &str) -> ValidationError {
    let mut e = ValidationError::new(code);
    e.message = Some(message.to_string().into());
    e
}

/// A repository owner / namespace: GitHub owner, Bitbucket workspace, or GitLab
/// group path (`/`-separated subgroups allowed). Letters, digits, `.`, `_`, `-`.
pub fn scm_owner(v: &str) -> Result<(), ValidationError> {
    let ok = !v.is_empty()
        && v.split('/').all(|seg| {
            !seg.is_empty()
                && !seg.starts_with(['.', '-'])
                && seg != ".."
                && seg.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        });
    if ok {
        Ok(())
    } else {
        Err(invalid("scm_owner", "must be a namespace path (letters, digits, '.', '_', '-', '/' between groups)"))
    }
}

/// A repository name / slug (no `/`).
pub fn scm_name(v: &str) -> Result<(), ValidationError> {
    if !v.contains('/') && scm_owner(v).is_ok() {
        Ok(())
    } else {
        Err(invalid("scm_name", "must be a repository name (letters, digits, '.', '_', '-')"))
    }
}

/// An access token: printable ASCII, no whitespace (it goes into HTTP headers).
pub fn access_token(v: &str) -> Result<(), ValidationError> {
    if !v.is_empty() && v.bytes().all(|b| b.is_ascii_graphic()) {
        Ok(())
    } else {
        Err(invalid("access_token", "must be a single token of printable characters"))
    }
}

pub fn index_mode(v: &str) -> Result<(), ValidationError> {
    one_of(v, &["full", "incremental"], "index_mode")
}

pub fn learning_reset_scope(v: &str) -> Result<(), ValidationError> {
    one_of(v, &["feedback", "rules", "all"], "learning_reset_scope")
}

pub fn role(v: &str) -> Result<(), ValidationError> {
    one_of(v, &["owner", "admin", "member", "viewer"], "role")
}

pub fn feedback_kind(v: &str) -> Result<(), ValidationError> {
    one_of(v, &["upvote", "downvote", "addressed", "dismissed", "reply"], "feedback_kind")
}

fn describe(e: &ValidationError) -> String {
    if let Some(m) = &e.message {
        return m.to_string();
    }
    let p = |k: &str| e.params.get(k).map(|v| v.to_string());
    match e.code.as_ref() {
        "length" => match (p("min"), p("max")) {
            (Some(a), Some(b)) => format!("length must be between {a} and {b}"),
            (Some(a), None) => format!("length must be at least {a}"),
            (None, Some(b)) => format!("length must be at most {b}"),
            _ => "invalid length".into(),
        },
        "range" => match (p("min"), p("max")) {
            (Some(a), Some(b)) => format!("must be between {a} and {b}"),
            (Some(a), None) => format!("must be at least {a}"),
            (None, Some(b)) => format!("must be at most {b}"),
            _ => "out of range".into(),
        },
        other => format!("is invalid ({other})"),
    }
}

/// `invalid: field `limit` must be between 1 and 200; field `q` ...`
pub fn to_api_error(errors: ValidationErrors) -> ApiError {
    let mut parts: Vec<String> = errors
        .errors()
        .iter()
        .flat_map(|(field, kind)| match kind {
            ValidationErrorsKind::Field(list) => list.iter().map(|e| format!("field `{field}` {}", describe(e))).collect::<Vec<_>>(),
            _ => vec![format!("field `{field}` is invalid")],
        })
        .collect();
    parts.sort();
    ApiError::invalid(parts.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use validator::Validate;

    #[derive(Validate)]
    struct Probe {
        #[validate(length(min = 1, max = 3))]
        q: String,
        #[validate(range(min = 1, max = 10))]
        limit: Option<i64>,
        #[validate(custom(function = "role"))]
        member_role: Option<String>,
    }

    #[test]
    fn messages_are_field_specific() {
        assert!(Probe { q: "ab".into(), limit: Some(5), member_role: Some("admin".into()) }.validate().is_ok());
        let e = Probe { q: "".into(), limit: Some(99), member_role: Some("god".into()) }.validate().unwrap_err();
        let msg = to_api_error(e).0.to_string();
        assert!(msg.contains("field `q` length must be between 1 and 3"), "{msg}");
        assert!(msg.contains("field `limit` must be between 1 and 10"), "{msg}");
        assert!(msg.contains("field `member_role` must be one of: owner, admin, member, viewer"), "{msg}");
    }
}
