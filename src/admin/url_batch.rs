//! 短链列表的批量预览和提交。前端只提供操作规则，写入值由服务端复算。

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::OnceLock;

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::handlers::{check_entry_domain, ApiJson, AppState, Authed, CategoryRef};
use super::{validate, AdminError};
use crate::storage::{DomainPool, OpenMode, Storage, TargetRecord};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    Add,
    Remove,
    Replace,
    Empty,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Rule {
    Categories {
        operation: Operation,
        picked: BTreeSet<i64>,
    },
    Targets {
        exact: bool,
        find: String,
        replacement: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Batch {
    ids: Vec<i64>,
    rule: Rule,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Confirmation {
    batch: Batch,
    token: String,
}

#[derive(Serialize)]
struct Line {
    id: i64,
    number: usize,
    before: String,
    after: String,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Difference {
    Categories {
        before: Vec<CategoryRef>,
        after: Vec<CategoryRef>,
    },
    Targets {
        lines: Vec<Line>,
    },
}

#[derive(Serialize)]
struct Change {
    id: i64,
    name: String,
    code: Option<String>,
    difference: Difference,
}

#[derive(Serialize)]
pub(super) struct Preview {
    changes: Vec<Change>,
    issues: Vec<String>,
    token: Option<String>,
}

fn batch_link(value: &str) -> Result<(), String> {
    validate::target_link(value)?;
    reqwest::Url::parse(value).map_err(|_| "目标网址无效")?;
    let authority = value.split(['/', '?', '#']).nth(2).unwrap_or_default();
    if value.contains(['\\', '"', '<', '>']) || authority.contains('@') {
        return Err("目标网址不能含反斜杠、双引号、尖括号或登录信息".into());
    }
    Ok(())
}

fn validate_rule(storage: &Storage, rule: &Rule) -> Result<BTreeMap<i64, String>, AdminError> {
    let mut names = BTreeMap::new();
    match rule {
        Rule::Categories { operation, picked } => {
            if matches!(operation, Operation::Empty) != picked.is_empty() {
                return Err(AdminError::InvalidInput("请核对要操作的分类".into()));
            }
            for category in storage.list_categories()? {
                if let Some(id) = category.id {
                    names.insert(id, category.name);
                }
            }
            if picked.iter().any(|id| !names.contains_key(id)) {
                return Err(AdminError::Conflict("分类已删除，请刷新列表后重试".into()));
            }
        }
        Rule::Targets {
            exact,
            find,
            replacement,
        } => {
            for value in [find, replacement] {
                if value.trim().is_empty() || value.len() > 2048 || value.trim() != value {
                    return Err(AdminError::InvalidInput(
                        "请填写查找与替换内容，首尾不能有空格，最长 2048 字节".into(),
                    ));
                }
                if *exact {
                    batch_link(value).map_err(AdminError::InvalidInput)?;
                }
            }
            if find == replacement {
                return Err(AdminError::InvalidInput("查找与替换内容相同".into()));
            }
        }
    }
    Ok(names)
}

fn category_difference(
    storage: &Storage,
    id: i64,
    operation: &Operation,
    picked: &BTreeSet<i64>,
    names: &BTreeMap<i64, String>,
) -> Result<Option<Difference>, AdminError> {
    let current: BTreeSet<_> = storage
        .get_url_categories(id)?
        .into_iter()
        .filter_map(|c| c.id)
        .collect();
    let next = match operation {
        Operation::Add => current.union(picked).copied().collect(),
        Operation::Remove => current.difference(picked).copied().collect(),
        Operation::Replace => picked.clone(),
        Operation::Empty => BTreeSet::new(),
    };
    if current == next {
        return Ok(None);
    }
    let labels = |ids: BTreeSet<i64>| {
        ids.into_iter()
            .map(|id| {
                let name = names
                    .get(&id)
                    .ok_or_else(|| AdminError::Conflict("分类已变化，请重新预览".into()))?;
                Ok(CategoryRef {
                    id,
                    name: name.clone(),
                })
            })
            .collect::<Result<Vec<_>, AdminError>>()
    };
    Ok(Some(Difference::Categories {
        before: labels(current)?,
        after: labels(next)?,
    }))
}

fn target_difference(
    targets: &[TargetRecord],
    prefix: bool,
    exact: bool,
    find: &str,
    replacement: &str,
    issues: &mut Vec<String>,
) -> Result<Option<Difference>, AdminError> {
    let mut lines = Vec::new();
    let mut seen = HashSet::new();
    let mut errors = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        let number = index + 1;
        let mut link = target.link.clone();
        if (exact && link == find) || (!exact && link.contains(find)) {
            // str::replace 按字面量逐处替换，美元符号、括号等没有特殊含义。
            if link.matches(find).count() * replacement.len() > 2048 {
                return Err(AdminError::InvalidInput(format!(
                    "#{} 线路 {number} 替换后目标链接太长",
                    target.url_id
                )));
            }
            link = link.replace(find, replacement);
            lines.push(Line {
                id: target.id,
                number,
                before: target.link.clone(),
                after: link.clone(),
            });
            if let Err(message) = batch_link(&link) {
                errors.push(format!("线路 {number}：{message}"));
            } else if let Err(message) =
                validate::target_mirrors(&link, &target.mirrors(), prefix && target.enabled)
            {
                errors.push(format!("线路 {number}：{message}"));
            }
        }
        if prefix && target.enabled && validate::root_domain_target(&link).is_none() {
            errors.push(format!("线路 {number} 启用了随机二级前缀，只能使用根域名"));
        }
        if !seen.insert(link) {
            errors.push(format!("线路 {number} 与同一短链的其他目标重复"));
        }
    }
    if lines.is_empty() {
        return Ok(None);
    }
    issues.extend(errors);
    Ok(Some(Difference::Targets { lines }))
}

fn fingerprint(hash: &mut Sha256, value: &impl Serialize) -> Result<(), AdminError> {
    let bytes = serde_json::to_vec(value)
        .map_err(|_| AdminError::Internal("生成预览失败，请重试".into()))?;
    hash.update(bytes);
    Ok(())
}

fn plan(storage: &Storage, batch: &Batch) -> Result<Preview, AdminError> {
    let mut ids = HashSet::new();
    if batch.ids.is_empty() || batch.ids.iter().any(|&id| id <= 0 || !ids.insert(id)) {
        return Err(AdminError::InvalidInput("请重新勾选短链".into()));
    }
    let names = validate_rule(storage, &batch.rule)?;
    let entries = storage.list_domains_by_pool(DomainPool::Entry)?;

    // 仅把有变化的短链纳入确认范围。提交时即使跳过项后来变成命中项，也不会写入。
    static SALT: OnceLock<[u8; 32]> = OnceLock::new();
    let mut hash = Sha256::new();
    hash.update(SALT.get_or_init(rand::random));
    fingerprint(&mut hash, &batch.rule)?;
    let mut changes = Vec::new();
    let mut issues = Vec::new();
    for &id in &batch.ids {
        let url = storage.get_url(id)?;
        let mut errors = Vec::new();
        let difference = match &batch.rule {
            Rule::Categories { operation, picked } => {
                category_difference(storage, id, operation, picked, &names)?
            }
            Rule::Targets {
                exact,
                find,
                replacement,
            } => {
                let targets = storage.list_targets(id)?;
                let diff = target_difference(
                    &targets,
                    url.open_mode == OpenMode::Prefix,
                    *exact,
                    find,
                    replacement,
                    &mut errors,
                )?;
                if diff.is_some() {
                    fingerprint(&mut hash, &targets)?;
                }
                diff
            }
        };
        let Some(difference) = difference else {
            continue;
        };
        check_entry_domain(&entries, &url.entry_domain)?;
        fingerprint(&mut hash, &url)?;
        let code = storage
            .list_short_codes(id)?
            .into_iter()
            .find(|(host, _)| host == &url.entry_domain)
            .map(|(_, code)| code);
        issues.extend(errors.into_iter().map(|e| format!("#{id} {e}")));
        changes.push(Change {
            id,
            name: url.name,
            code,
            difference,
        });
    }
    fingerprint(&mut hash, &changes)?;
    let token =
        (issues.is_empty() && !changes.is_empty()).then(|| format!("{:x}", hash.finalize()));
    Ok(Preview {
        changes,
        issues,
        token,
    })
}

pub(super) async fn preview(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(batch): ApiJson<Batch>,
) -> Result<Json<Preview>, AdminError> {
    state
        .with_core(move |core| plan(core.storage(), &batch))
        .await
        .map(Json)
}

fn commit(storage: &Storage, request: &Confirmation) -> Result<(), AdminError> {
    let preview = plan(storage, &request.batch)?;
    if preview.token.as_deref() != Some(request.token.as_str())
        || preview.changes.len() != request.batch.ids.len()
    {
        return Err(AdminError::Conflict(
            "数据已变化或预览已过期，请重新预览后再应用".into(),
        ));
    }
    for change in preview.changes {
        match change.difference {
            Difference::Categories { after, .. } => {
                let ids: Vec<_> = after.iter().map(|category| category.id).collect();
                storage.set_url_categories(change.id, &ids)?;
            }
            Difference::Targets { lines } => {
                for line in lines {
                    storage.set_target_link(change.id, line.id, &line.after)?;
                }
                storage.sync_first_link(change.id)?;
            }
        }
    }
    Ok(())
}

pub(super) async fn apply(
    _auth: Authed,
    State(state): State<AppState>,
    ApiJson(request): ApiJson<Confirmation>,
) -> Result<Json<serde_json::Value>, AdminError> {
    let count = request.batch.ids.len();
    state
        .with_core(move |core| {
            core.storage_mut()
                .with_url_transaction(|storage| commit(storage, &request))
        })
        .await?;
    Ok(Json(serde_json::json!({ "updated": count })))
}
