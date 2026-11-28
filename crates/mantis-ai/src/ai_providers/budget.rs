//! Per-review token budget shared by every role client of one review.

use mantis_core::{MantisError, Result};
use std::sync::atomic::{AtomicU64, Ordering};

const BUDGET_PREFIX: &str = "token budget exceeded";

#[derive(Debug)]
pub struct Budget {
    limit: u64,
    input: AtomicU64,
    output: AtomicU64,
    requests: AtomicU64,
}

impl Budget {
    /// `limit` = max total (input + output) tokens; 0 = unlimited.
    pub fn new(limit: u64) -> Self {
        Self { limit, input: AtomicU64::new(0), output: AtomicU64::new(0), requests: AtomicU64::new(0) }
    }
    pub fn unlimited() -> Self {
        Self::new(0)
    }
    pub fn limit(&self) -> u64 {
        self.limit
    }
    pub fn used(&self) -> u64 {
        self.input.load(Ordering::Relaxed) + self.output.load(Ordering::Relaxed)
    }
    pub fn input_tokens(&self) -> u64 {
        self.input.load(Ordering::Relaxed)
    }
    pub fn output_tokens(&self) -> u64 {
        self.output.load(Ordering::Relaxed)
    }
    pub fn requests(&self) -> u64 {
        self.requests.load(Ordering::Relaxed)
    }
    pub fn remaining(&self) -> Option<u64> {
        (self.limit > 0).then(|| self.limit.saturating_sub(self.used()))
    }
    /// Fails if spending `estimate` more tokens would exceed the limit.
    pub fn check(&self, estimate: u64) -> Result<()> {
        if self.limit == 0 {
            return Ok(());
        }
        let used = self.used();
        if used + estimate > self.limit {
            return Err(MantisError::Invalid(format!(
                "{BUDGET_PREFIX}: used {used} + estimated {estimate} > limit {}",
                self.limit
            )));
        }
        Ok(())
    }
    pub fn record(&self, input: u64, output: u64) {
        self.input.fetch_add(input, Ordering::Relaxed);
        self.output.fetch_add(output, Ordering::Relaxed);
        self.requests.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn is_budget_exceeded(e: &MantisError) -> bool {
    matches!(e, MantisError::Invalid(m) if m.starts_with(BUDGET_PREFIX))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budget_limits() {
        let b = Budget::new(100);
        assert!(b.check(50).is_ok());
        b.record(40, 30);
        assert_eq!(b.used(), 70);
        let e = b.check(31).unwrap_err();
        assert!(is_budget_exceeded(&e));
        assert!(Budget::unlimited().check(u64::MAX / 2).is_ok());
    }
}
