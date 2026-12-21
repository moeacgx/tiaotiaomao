//! Per-visit state. A visit is planned once at the entry host: the whole chain of hops is
//! worked out there and kept here under a random token. Each later hop URL carries only the
//! token and its position, so neither the short link nor the hop URLs contain the chain.
//! Entries expire; a visit only lasts as long as the browser needs to walk the chain.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rand::distributions::Alphanumeric;
use rand::Rng;

use crate::page::PageAction;

/// How long a planned visit stays valid
pub const VISIT_TTL: Duration = Duration::from_secs(10 * 60);
/// Upper bound on visits kept at once. New visits are refused above it.
pub const MAX_VISITS: usize = 100_000;

/// One hop of a planned visit: the hostname the browser must be on, and what to do there
#[derive(Clone)]
pub(super) struct Hop {
    pub hostname: String,
    pub action: HopAction,
    pub progress: StayProgress,
}

/// 仅统计实际展示的停留页，序号从 1 开始。
#[derive(Clone, Copy, Default)]
pub(super) struct StayProgress {
    pub current: usize,
    pub total: usize,
}

impl Hop {
    pub fn new(hostname: String, action: HopAction) -> Self {
        Self {
            hostname,
            action,
            progress: StayProgress::default(),
        }
    }

    fn shows_stay(&self) -> bool {
        matches!(
            self.action,
            HopAction::Page(
                PageAction::ShowTransit { .. }
                    | PageAction::ShowExitThenJump { .. }
                    | PageAction::ShowExitThenNest { .. }
            )
        )
    }
}

#[derive(Clone)]
pub(super) enum HopAction {
    Page(PageAction),
    Board(Arc<super::selection::BoardPlan>),
}

struct Visit {
    hops: Vec<Hop>,
    created: Instant,
}

pub struct VisitStore {
    visits: Mutex<HashMap<String, Visit>>,
    ttl: Duration,
    max: usize,
}

impl VisitStore {
    pub fn new() -> Self {
        Self::with_limits(VISIT_TTL, MAX_VISITS)
    }

    pub fn with_limits(ttl: Duration, max: usize) -> Self {
        Self {
            visits: Mutex::new(HashMap::new()),
            ttl,
            max,
        }
    }

    /// A fresh random token. It is only valid once passed to `insert`.
    pub fn new_token<R: Rng>(rng: &mut R) -> String {
        rng.sample_iter(&Alphanumeric)
            .take(24)
            .map(char::from)
            .collect()
    }

    /// Keep a planned visit under `token`. Returns false when the store is full.
    pub(super) fn insert(&self, token: String, mut hops: Vec<Hop>) -> bool {
        // 选线和访问提醒可能替换末跳。等规划完成再编号，刷新或重试时复用同一进度。
        let total = hops.iter().filter(|hop| hop.shows_stay()).count();
        for (index, hop) in hops.iter_mut().filter(|hop| hop.shows_stay()).enumerate() {
            hop.progress = StayProgress {
                current: index + 1,
                total,
            };
        }
        let mut visits = self.lock();
        let now = Instant::now();
        if visits.len() >= self.max / 2 {
            visits.retain(|_, v| now.duration_since(v.created) < self.ttl);
        }
        if visits.len() >= self.max {
            return false;
        }
        visits.insert(token, Visit { hops, created: now });
        true
    }

    /// The hop at `index` of a live visit
    pub(super) fn hop(&self, token: &str, index: usize) -> Option<Hop> {
        let visits = self.lock();
        let visit = visits.get(token)?;
        if visit.created.elapsed() >= self.ttl {
            return None;
        }
        visit.hops.get(index).cloned()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Visit>> {
        self.visits.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Default for VisitStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hop(host: &str) -> Hop {
        Hop::new(
            host.to_string(),
            HopAction::Page(PageAction::Redirect {
                next_url: "https://target.example/".to_string(),
            }),
        )
    }

    #[test]
    fn stores_and_returns_hops_by_position() {
        let store = VisitStore::new();
        let token = VisitStore::new_token(&mut rand::thread_rng());
        assert_eq!(token.len(), 24);
        assert!(store.insert(token.clone(), vec![hop("a.t1.com"), hop("b.e1.com")]));

        assert_eq!(store.hop(&token, 0).unwrap().hostname, "a.t1.com");
        assert_eq!(store.hop(&token, 1).unwrap().hostname, "b.e1.com");
        assert!(store.hop(&token, 2).is_none());
        assert!(store.hop("unknown", 0).is_none());
    }

    #[test]
    fn expired_visits_are_gone() {
        let store = VisitStore::with_limits(Duration::from_millis(0), 10);
        assert!(store.insert("t".to_string(), vec![hop("a.t1.com")]));
        assert!(store.hop("t", 0).is_none());
    }

    #[test]
    fn full_store_refuses_new_visits_and_drops_expired_first() {
        let store = VisitStore::with_limits(Duration::from_secs(60), 2);
        assert!(store.insert("a".to_string(), vec![hop("a.t1.com")]));
        assert!(store.insert("b".to_string(), vec![hop("a.t1.com")]));
        assert!(!store.insert("c".to_string(), vec![hop("a.t1.com")]));
        assert_eq!(store.len(), 2);

        let store = VisitStore::with_limits(Duration::from_millis(0), 2);
        assert!(store.insert("a".to_string(), vec![hop("a.t1.com")]));
        assert!(store.insert("b".to_string(), vec![hop("a.t1.com")]));
        // both are already expired, so there is room again
        assert!(store.insert("c".to_string(), vec![hop("a.t1.com")]));
    }
}
