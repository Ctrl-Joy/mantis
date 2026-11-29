//! Normalization and duplicate merging.

use mantis_core::{Confidence, Finding, FindingCategory as C, FindingStatus, LineRange};

/// Category families: findings in the same family at overlapping lines are duplicates.
pub fn family(c: C) -> u8 {
    match c {
        C::LogicError | C::NullReference | C::EdgeCase | C::StateManagement => 0,
        C::Concurrency | C::ResourceLeak => 1,
        C::ErrorHandling => 2,
        C::ApiContract | C::Regression | C::Architecture => 3,
        C::Injection | C::Database => 4,
        C::AuthN | C::AuthZ => 5,
        C::SecretExposure => 6,
        C::InsecureConfig => 7,
        C::VulnerableDependency => 8,
        C::Performance => 9,
        C::MissingTests => 10,
        C::CodeQuality | C::Style | C::CustomRule => 11,
    }
}

pub fn normalize(mut f: Finding) -> Finding {
    f.location.path = f.location.path.replace('\\', "/").trim_start_matches("./").to_string();
    f.location.lines = LineRange::new(f.location.lines.start.max(1), f.location.lines.end.max(1));
    for r in f.related.iter_mut() {
        r.path = r.path.replace('\\', "/").trim_start_matches("./").to_string();
    }
    f.title = f.title.trim().to_string();
    if f.fingerprint.is_empty() {
        f.fingerprint = Finding::compute_fingerprint(f.category, &f.location.path, &f.title);
    }
    f.agents.sort();
    f.agents.dedup();
    let mut ev = Vec::with_capacity(f.evidence.len());
    for e in f.evidence.drain(..) {
        if !ev.contains(&e) {
            ev.push(e);
        }
    }
    f.evidence = ev;
    f
}

fn is_dup(a: &Finding, b: &Finding) -> bool {
    a.fingerprint == b.fingerprint
        || (a.location.path == b.location.path && a.location.lines.overlaps(&b.location.lines) && family(a.category) == family(b.category))
}

/// Merge duplicate groups. Returns merged findings and the number of merges.
pub fn dedupe(findings: Vec<Finding>) -> (Vec<Finding>, u32) {
    let n = findings.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], i: usize) -> usize {
        let mut r = i;
        while p[r] != r {
            r = p[r];
        }
        let mut i = i;
        while p[i] != r {
            let next = p[i];
            p[i] = r;
            i = next;
        }
        r
    }
    for i in 0..n {
        for j in i + 1..n {
            if is_dup(&findings[i], &findings[j]) {
                let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                if a != b {
                    parent[b] = a;
                }
            }
        }
    }
    let mut groups: Vec<Vec<Finding>> = vec![];
    let mut root_idx: std::collections::HashMap<usize, usize> = Default::default();
    for (i, f) in findings.into_iter().enumerate() {
        let r = find(&mut parent, i);
        let gi = *root_idx.entry(r).or_insert_with(|| {
            groups.push(vec![]);
            groups.len() - 1
        });
        groups[gi].push(f);
    }
    let mut merged_count = 0;
    let out = groups
        .into_iter()
        .map(|g| {
            merged_count += g.len() as u32 - 1;
            merge(g)
        })
        .collect();
    (out, merged_count)
}

/// Merge one duplicate group. The member with the strongest evidence
/// (runtime > static > llm, then severity, then confidence) is primary;
/// severity is the max among members of that evidence tier (weaker evidence
/// cannot escalate it); confidence combines as 1-(1-a)(1-b), capped at 0.99.
pub fn merge(mut g: Vec<Finding>) -> Finding {
    if g.len() == 1 {
        return g.pop().unwrap_or_else(|| unreachable!());
    }
    g.sort_by(|a, b| {
        let a_open = a.status != FindingStatus::Rejected;
        let b_open = b.status != FindingStatus::Rejected;
        b_open
            .cmp(&a_open)
            .then(b.source.cmp(&a.source))
            .then(b.severity.rank().cmp(&a.severity.rank()))
            .then(b.confidence.value().total_cmp(&a.confidence.value()))
    });
    let mut primary = g[0].clone();
    let open: Vec<&Finding> = g.iter().filter(|f| f.status != FindingStatus::Rejected).collect();
    let pool: Vec<&Finding> = if open.is_empty() { g.iter().collect() } else { open };
    primary.severity =
        pool.iter().filter(|f| f.source == primary.source).map(|f| f.severity).max_by_key(|s| s.rank()).unwrap_or(primary.severity);
    let miss: f32 = pool.iter().map(|f| 1.0 - f.confidence.value()).product();
    primary.confidence = Confidence::new((1.0 - miss).min(0.99));
    let mut providers: Vec<String> = vec![];
    for f in &g {
        for a in &f.agents {
            if !primary.agents.contains(a) {
                primary.agents.push(*a);
            }
        }
        for e in &f.evidence {
            if !primary.evidence.contains(e) {
                primary.evidence.push(e.clone());
            }
        }
        for r in &f.related {
            if !primary.related.contains(r) && r != &primary.location {
                primary.related.push(r.clone());
            }
        }
        if primary.suggested_fix.is_none() && f.status != FindingStatus::Rejected {
            primary.suggested_fix = f.suggested_fix.clone();
        }
        if let Some(p) = &f.provider {
            for part in p.split(',') {
                if !providers.iter().any(|x| x == part) {
                    providers.push(part.to_string());
                }
            }
        }
    }
    primary.agents.sort();
    primary.provider = (!providers.is_empty()).then(|| providers.join(","));
    if pool.iter().any(|f| f.status != FindingStatus::Rejected) {
        primary.status = FindingStatus::Open;
        primary.validation = None;
    }
    primary
}
