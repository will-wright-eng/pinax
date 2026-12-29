use crate::domain::Access;
use crate::github::Gap;
use crate::store::RateLimit;

pub fn is_due(next_due_at: i64, now: i64) -> bool {
    // Slightly early, or timer drift would make a 120-second tier skip every other run.
    now + 10 >= next_due_at
}

#[derive(Debug, PartialEq)]
pub enum Budget {
    Normal,
    QueueOnly,
    Nothing { until: i64 },
}

pub fn budget(limit: &RateLimit, now: i64) -> Budget {
    if let Some(until) = limit.blocked_until.filter(|until| *until > now) {
        return Budget::Nothing { until };
    }
    match (limit.remaining, limit.reset_at) {
        (Some(..250), Some(until)) if until > now => Budget::Nothing { until },
        (Some(..1000), Some(until)) if until > now => Budget::QueueOnly,
        _ => Budget::Normal,
    }
}

pub fn backoff(earlier: i64) -> i64 {
    (60 << earlier.min(6)).min(60 * 60)
}

/// Owners whose missing rows must stay, or `None` if some gap can't be tied to an owner.
/// SSO errors on search results never name the org, so they count for every SSO-blocked one.
pub fn protected(gaps: &[Gap], sso_orgs: &[String]) -> Option<Vec<String>> {
    let mut owners = Vec::new();
    for gap in gaps {
        match &gap.owner {
            Some(owner) => owners.push(owner.clone()),
            None if gap.access == Access::Sso && !sso_orgs.is_empty() => {
                owners.extend_from_slice(sso_orgs);
            }
            None => return None,
        }
    }
    Some(owners)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_due_up_to_ten_seconds_early() {
        assert!(!is_due(1_000, 989));
        assert!(is_due(1_000, 990));
    }

    #[test]
    fn budget_follows_the_points_left() {
        let at = |remaining| {
            let limit = RateLimit {
                remaining: Some(remaining),
                reset_at: Some(500),
                ..Default::default()
            };
            budget(&limit, 100)
        };
        assert_eq!(at(1_000), Budget::Normal);
        assert_eq!(at(999), Budget::QueueOnly);
        assert_eq!(at(250), Budget::QueueOnly);
        assert_eq!(at(249), Budget::Nothing { until: 500 });
        assert_eq!(budget(&RateLimit::default(), 100), Budget::Normal);
    }

    #[test]
    fn budget_forgets_what_has_expired() {
        let limit = RateLimit {
            remaining: Some(0),
            reset_at: Some(500),
            blocked_until: Some(600),
            ..Default::default()
        };
        assert_eq!(budget(&limit, 499), Budget::Nothing { until: 600 });
        assert_eq!(budget(&limit, 599), Budget::Nothing { until: 600 });
        assert_eq!(budget(&limit, 600), Budget::Normal);
    }

    #[test]
    fn backoff_doubles_up_to_an_hour() {
        let waits: Vec<_> = [0, 1, 2, 5, 6, 1_000].map(backoff).into();
        assert_eq!(waits, [60, 120, 240, 1_920, 3_600, 3_600]);
    }

    #[test]
    fn protects_the_owners_of_hidden_rows() {
        let gap = |owner: Option<&str>, access| Gap {
            owner: owner.map(str::to_owned),
            access,
            message: String::new(),
        };
        let beta = ["beta".to_owned()];

        assert_eq!(protected(&[], &beta), Some(vec![]));
        assert_eq!(
            protected(&[gap(Some("acme"), Access::Denied)], &beta),
            Some(vec!["acme".to_owned()])
        );
        assert_eq!(
            protected(&[gap(None, Access::Sso)], &beta),
            Some(beta.to_vec())
        );
        assert_eq!(protected(&[gap(None, Access::Sso)], &[]), None);
        assert_eq!(protected(&[gap(None, Access::Unknown)], &beta), None);
    }
}
