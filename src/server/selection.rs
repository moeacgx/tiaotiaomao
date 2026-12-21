//! 发布页和自动挑可用共用候选顺序、服务器检测和末跳选线。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use super::board::{board_page, BoardLine};
use super::visitor::Visitor;
use super::{
    count_visit, internal_error, invalid_target, is_web_url, serve_page, DayRanges, EntryHit,
    EntrySnapshot, Hop, HopAction, JumpEngine, PageAction, PublicConfig, PublicState, Reply,
    StatusCode, StayProgress, StdRng, VisitStore,
};
use crate::storage::{Candidate, OpenMode, TargetHealth, TargetRecord, UrlRecord};

pub(super) enum Step<'a> {
    Show,
    Pick(&'a str),
    ConfirmPick(&'a str),
    Confirm,
}

pub(super) fn missing_line() -> Reply {
    Reply::error(
        StatusCode::NOT_FOUND,
        "线路不存在",
        "线路已失效或停用，请重新打开短链。",
    )
}

pub(super) fn ordered(
    targets: &[TargetRecord],
) -> impl Iterator<Item = (&TargetRecord, &Candidate)> {
    let mut enabled: Vec<_> = targets.iter().filter(|t| t.enabled).collect();
    enabled.sort_by_key(|t| (std::cmp::Reverse(t.weight), t.sort_order));
    enabled
        .into_iter()
        .flat_map(|t| t.candidates.iter().map(move |c| (t, c)))
}

pub(super) fn destination(url: &UrlRecord, link: &str, rng: &mut impl rand::Rng) -> String {
    if url.open_mode == OpenMode::Prefix {
        JumpEngine::apply_prefix(link, url.prefix_length.max(3) as usize, rng)
    } else {
        link.to_owned()
    }
}

/// 只检测过期候选。网络请求期间释放存储锁，完成后按当前配置读取结果。
pub(super) async fn refresh(
    state: &PublicState,
    url_id: i64,
    targets: &[TargetRecord],
) -> Result<Vec<TargetRecord>, Reply> {
    const TTL_NS: i64 = 30_000_000_000;
    let now = crate::core::probe_now();
    let mut pending = tokio::task::JoinSet::new();
    let mut fresh = HashMap::new();
    let mut stale = ordered(targets).map(|(_, c)| c).filter(|c| {
        c.status
            .as_ref()
            .is_none_or(|s| !(0..=TTL_NS).contains(&(now - s.checked_at)))
    });
    loop {
        while pending.len() < 6 {
            let Some(candidate) = stale.next().cloned() else {
                break;
            };
            pending.spawn_blocking(move || crate::core::probe_candidate(&candidate));
        }
        let Some(result) = pending.join_next().await else {
            break;
        };
        if let Ok(record) = result {
            if let Err(e) = state.storage.lock().await.save_target_status(&record) {
                tracing::warn!("保存候选检测结果失败：{}", e);
                fresh.insert(record.candidate_id, record);
            }
        }
    }
    let mut current = state
        .storage
        .lock()
        .await
        .list_targets(url_id)
        .map_err(|_| internal_error())?;
    for candidate in current.iter_mut().flat_map(|t| &mut t.candidates) {
        if let Some(result) = fresh.remove(&candidate.id) {
            if candidate
                .status
                .as_ref()
                .is_none_or(|s| s.checked_at < result.checked_at)
            {
                candidate.status = Some(result);
            }
        }
    }
    Ok(current)
}

/// 选线标识只在这次访问内有效，确认标识只在实际显示提醒时签发。
struct Choice {
    key: String,
    destination: OnceLock<String>,
    confirmation: OnceLock<String>,
}

pub(super) struct BoardPlan {
    hit: EntryHit,
    visitor: Visitor,
    user_agent: Option<String>,
    pub(super) nested: bool,
    choices: HashMap<i64, Choice>,
    counted: AtomicBool,
}

impl BoardPlan {
    pub(super) fn new(
        snapshot: &EntrySnapshot,
        hit: EntryHit,
        visitor: Visitor,
        user_agent: Option<String>,
        rng: &mut StdRng,
    ) -> Self {
        let choices = ordered(&snapshot.targets)
            .map(|(_, c)| {
                (
                    c.id,
                    Choice {
                        key: VisitStore::new_token(rng),
                        destination: OnceLock::new(),
                        confirmation: OnceLock::new(),
                    },
                )
            })
            .collect();
        Self {
            hit,
            visitor,
            user_agent,
            nested: false,
            choices,
            counted: AtomicBool::new(false),
        }
    }

    /// 末层开页面时仍停留一次，下一步只换站内序号，保留本次抽到的主机。
    pub(super) fn attach(self, hops: &mut Vec<Hop>, token: &str, config: &PublicConfig) {
        let next = hops.len();
        let last = hops.last_mut().expect("发布页至少有入口");
        let hostname = last.hostname.clone();
        let action = HopAction::Board(Arc::new(self));
        match &mut last.action {
            HopAction::Page(PageAction::ShowTransit { next_url, .. }) => {
                *next_url = config.hop_url(&hostname, token, next);
            }
            HopAction::Page(
                PageAction::ShowExitThenJump { duration_ms, .. }
                | PageAction::ShowExitThenNest { duration_ms, .. },
            ) => {
                last.action = HopAction::Page(PageAction::ShowExitThenJump {
                    hostname: hostname.clone(),
                    target_url: config.hop_url(&hostname, token, next),
                    duration_ms: *duration_ms,
                });
            }
            _ => {
                last.action = action;
                return;
            }
        }
        hops.push(Hop::new(hostname, action));
    }

    pub(super) async fn respond(&self, state: &PublicState, path: &str, step: Step<'_>) -> Reply {
        let mut storage = state.storage.lock().await;
        let Ok(url) = storage.get_url(self.hit.url_id) else {
            return missing_line();
        };
        let Ok(targets) = storage.list_targets(self.hit.url_id) else {
            return internal_error();
        };
        let selected = match step {
            Step::Show => {
                drop(storage);
                return self.show(state, path, &targets).await;
            }
            Step::Pick(key) => self
                .choices
                .iter()
                .find(|(_, c)| c.key == key)
                .map(|(id, c)| (*id, c, false)),
            Step::ConfirmPick(key) => self
                .choices
                .iter()
                .find(|(_, c)| c.confirmation.get().is_some_and(|s| s == key))
                .map(|(id, c)| (*id, c, true)),
            Step::Confirm => None,
        };
        let Some((id, choice, confirm)) = selected else {
            return missing_line();
        };
        let Some((target, candidate)) = ordered(&targets).find(|(_, c)| c.id == id) else {
            return missing_line();
        };
        let link = choice
            .destination
            .get_or_init(|| destination(&url, &candidate.link, &mut rand::thread_rng()));
        if !is_web_url(link) {
            return invalid_target();
        }
        if !confirm && !self.counted.swap(true, Ordering::Relaxed) {
            count_visit(
                &mut storage,
                &self.hit,
                self.user_agent.as_deref(),
                self.visitor.ip,
                &DayRanges::now(),
            );
        }
        drop(storage);
        if !confirm && self.visitor.mainland && target.vpn_required {
            let key = choice
                .confirmation
                .get_or_init(|| VisitStore::new_token(&mut rand::thread_rng()));
            let action = PageAction::VpnWarning {
                target_url: link.clone(),
                nested: self.nested,
                board_url: Some(path.to_owned()),
            };
            return serve_page(
                state,
                action,
                StayProgress::default(),
                &format!("{path}/continue/{key}"),
                false,
            )
            .await;
        }
        if self.nested {
            Reply::Html(StatusCode::OK, super::nested_page(link))
        } else {
            Reply::Redirect(link.clone())
        }
    }

    async fn show(&self, state: &PublicState, path: &str, targets: &[TargetRecord]) -> Reply {
        let targets = match refresh(state, self.hit.url_id, targets).await {
            Ok(rows) => rows,
            Err(reply) => return reply,
        };
        let lines: Vec<_> = ordered(&targets)
            .filter_map(|(t, c)| {
                let choice = self.choices.get(&c.id)?;
                let url = reqwest::Url::parse(&c.link).ok()?;
                let status = c.status.as_ref();
                Some(BoardLine {
                    host: url.host_str()?.to_owned(),
                    vpn_warning: self.visitor.mainland && t.vpn_required,
                    status: status.map_or(TargetHealth::None, |s| s.status),
                    latency_ms: status.and_then(|s| s.latency_ms),
                    action: format!("{path}/pick/{}", choice.key),
                })
            })
            .collect();
        Reply::Html(StatusCode::OK, board_page(&lines))
    }
}
