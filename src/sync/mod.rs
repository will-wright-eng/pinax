mod log;
mod schedule;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use graphql_client::GraphQLQuery;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::domain::{Access, Queue, SearchHit, Tier};
use crate::github::queries::*;
use crate::github::{self, Answer, Failure, Gap, Transport};
use crate::store::{Batch, Store};

pub use log::Log;
pub use schedule::{Budget, budget, is_due};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

pub struct Syncer<'a> {
    store: Store,
    transport: &'a dyn Transport,
    gh_token: &'a dyn Fn() -> Result<String>,
    clock: &'a dyn Fn() -> i64,
    deadline: Instant,
    log: &'a mut Log,
    token: Option<String>,
    page_size: i64,
}

impl<'a> Syncer<'a> {
    pub fn new(
        store: Store,
        transport: &'a dyn Transport,
        gh_token: &'a dyn Fn() -> Result<String>,
        clock: &'a dyn Fn() -> i64,
        deadline: Instant,
        log: &'a mut Log,
    ) -> Self {
        Self {
            store,
            transport,
            gh_token,
            clock,
            deadline,
            log,
            token: None,
            page_size: 50,
        }
    }

    pub fn sync_due(&mut self) -> Result<()> {
        let mut problems = Vec::new();
        for tier in Tier::ALL {
            if !schedule::is_due(self.store.tier(tier)?.next_due_at, (self.clock)()) {
                continue;
            }
            match budget(&self.store.rate_limit()?, (self.clock)()) {
                Budget::Nothing { until } => {
                    problems.push(rate_limited(until));
                    break;
                }
                Budget::QueueOnly if tier != Tier::Queue => {
                    let name = tier.name();
                    self.log.show(format!("{name}: skipped to save points"));
                    continue;
                }
                _ => {}
            }
            let result = match tier {
                Tier::Queue => self.sync_queue(),
                Tier::Repos => self.sync_repos(),
                Tier::Orgs => self.sync_orgs(),
            };
            match result {
                Ok(batch) if batch.protected.is_some() => {}
                Ok(batch) => {
                    let gap = batch.error.unwrap_or_default();
                    problems.push(format!("{}: {gap}", tier.name()));
                }
                Err(error) => {
                    let failure = error.downcast::<Failure>()?;
                    self.store.tier_failed(tier, &failure.to_string())?;
                    problems.push(format!("{}: {failure}", tier.name()));
                    if failure.affects_every_request() {
                        break;
                    }
                }
            }
        }
        if !problems.is_empty() {
            bail!(problems.join("; "));
        }
        Ok(())
    }

    fn sync_queue(&mut self) -> Result<Batch> {
        let sent_at = (self.clock)();
        let mut gaps = Vec::new();
        let first: inbox::ResponseData =
            self.request::<Inbox, _>(&mut gaps, |first| inbox::Variables {
                first,
                direct: DIRECT.into(),
                requested: REQUESTED.into(),
                reviewed: REVIEWED.into(),
                mine: MINE.into(),
            })?;
        let queue = Queue {
            direct: self.hits(first.direct, DIRECT, &mut gaps)?,
            requested: self.hits(first.requested, REQUESTED, &mut gaps)?,
            reviewed: self.hits(first.reviewed, REVIEWED, &mut gaps)?,
            mine: self.hits(first.mine, MINE, &mut gaps)?,
        };
        let batch = self.batch(Tier::Queue, sent_at, &gaps)?;
        self.store
            .write_queue(&first.viewer.login, &queue, &batch)?;
        Ok(batch)
    }

    fn hits(
        &mut self,
        mut page: inbox::PrPage,
        query: &str,
        gaps: &mut Vec<Gap>,
    ) -> Result<Vec<SearchHit>> {
        let mut hits = Vec::new();
        loop {
            let nodes = page.nodes.into_iter().flatten().flatten();
            hits.extend(nodes.filter_map(search_hit));
            let info = page.page_info;
            let Some(after) = info.end_cursor.filter(|_| info.has_next_page) else {
                return Ok(hits);
            };
            let next: SearchPage =
                self.request::<InboxPage, _>(gaps, |first| inbox_page::Variables {
                    first,
                    after: after.clone(),
                    query: query.into(),
                })?;
            page = next.search;
        }
    }

    fn sync_repos(&mut self) -> Result<Batch> {
        let sent_at = (self.clock)();
        let (mut gaps, mut found, mut after) = (Vec::new(), Vec::new(), None);
        loop {
            let page: repos::ResponseData =
                self.request::<Repos, _>(&mut gaps, |first| repos::Variables {
                    first,
                    after: after.clone(),
                })?;
            let repositories = page.viewer.repositories;
            found.extend(repositories.nodes.into_iter().flatten().flatten().map(repo));
            let info = repositories.page_info;
            after = info.end_cursor.filter(|_| info.has_next_page);
            if after.is_none() {
                let batch = self.batch(Tier::Repos, sent_at, &gaps)?;
                self.store.write_repos(&page.viewer.login, &found, &batch)?;
                return Ok(batch);
            }
        }
    }

    fn sync_orgs(&mut self) -> Result<Batch> {
        let sent_at = (self.clock)();
        let (mut gaps, mut found, mut after) = (Vec::new(), BTreeMap::new(), None);
        loop {
            let page: orgs::ResponseData =
                self.request::<Orgs, _>(&mut gaps, |first| orgs::Variables {
                    first,
                    after: after.clone(),
                })?;
            let names = page.viewer.names;
            for org in names.nodes.into_iter().flatten().flatten() {
                found.insert(org.login, Access::Ok);
            }
            let info = names.page_info;
            after = info.end_cursor.filter(|_| info.has_next_page);
            if after.is_none() {
                break;
            }
        }
        for gap in &gaps {
            if let Some(org) = &gap.owner {
                found.insert(org.clone(), gap.access);
            }
        }
        // While an org is blocked, check often so its warning clears soon after a fix.
        let pace = if gaps.is_empty() {
            Tier::Orgs
        } else {
            Tier::Queue
        };
        let unnamed = gaps.iter().find(|gap| gap.owner.is_none());
        let batch = Batch {
            tier: Tier::Orgs,
            sent_at,
            next_due_at: sent_at + pace.interval(),
            protected: schedule::protected(&gaps, &[]),
            error: unnamed.map(|gap| gap.message.clone()),
            recheck_orgs: false,
        };
        self.store
            .write_orgs(&found.into_iter().collect::<Vec<_>>(), &batch)?;
        Ok(batch)
    }

    pub fn sync_repo(&mut self, id: &str) -> Result<()> {
        if !self.store.has_repo(id)? {
            bail!("no repo with ID {id} in the cache");
        }
        self.check_budget()?;
        let sent_at = (self.clock)();
        let (mut gaps, mut found, mut after) = (Vec::new(), Vec::new(), None);
        loop {
            let page: repo_prs::ResponseData =
                self.request::<RepoPrs, _>(&mut gaps, |first| repo_prs::Variables {
                    id: id.into(),
                    first,
                    after: after.clone(),
                })?;
            let Some(repo_prs::RepoPrsNode::Repository(node)) = page.node else {
                bail!(missing(&gaps));
            };
            let nodes = node.pull_requests.nodes.into_iter().flatten().flatten();
            found.extend(nodes.map(|node| repo_pr(node, id)));
            let info = node.pull_requests.page_info;
            after = info.end_cursor.filter(|_| info.has_next_page);
            if after.is_none() {
                break;
            }
        }
        self.store
            .write_repo_prs(id, &found, sent_at, gaps.is_empty())?;
        report(&gaps)
    }

    pub fn sync_pr(&mut self, id: &str) -> Result<()> {
        if !self.store.has_pr(id)? {
            bail!("no PR with ID {id} in the cache");
        }
        self.check_budget()?;
        let sent_at = (self.clock)();
        let mut gaps = Vec::new();
        let answer: Value =
            self.request::<PrDetail, _>(&mut gaps, |_| pr_detail::Variables { id: id.into() })?;
        if answer["node"].is_null() {
            bail!(missing(&gaps));
        }
        self.store
            .write_pr_detail(id, &answer["node"].to_string(), sent_at)?;
        report(&gaps)
    }

    fn check_budget(&self) -> Result<()> {
        match budget(&self.store.rate_limit()?, (self.clock)()) {
            Budget::Nothing { until } => bail!(rate_limited(until)),
            _ => Ok(()),
        }
    }

    fn batch(&self, tier: Tier, sent_at: i64, gaps: &[Gap]) -> Result<Batch> {
        let orgs = self.store.orgs()?.into_iter();
        let sso_orgs: Vec<_> = orgs
            .filter(|(_, status)| status == Access::Sso.name())
            .map(|(org, _)| org)
            .collect();
        Ok(Batch {
            tier,
            sent_at,
            next_due_at: sent_at + tier.interval(),
            protected: schedule::protected(gaps, &sso_orgs),
            error: gaps.first().map(|gap| gap.message.clone()),
            recheck_orgs: !gaps.is_empty(),
        })
    }

    fn request<Q: GraphQLQuery, T: DeserializeOwned>(
        &mut self,
        gaps: &mut Vec<Gap>,
        variables: impl Fn(i64) -> Q::Variables,
    ) -> Result<T> {
        let (mut token_renewed, mut page_halved) = (false, false);
        let answer = loop {
            let query = Q::build_query(variables(self.page_size));
            let body = serde_json::to_string(&query)?;
            let error = match self.post(query.operation_name, &body) {
                Ok(answer) => break answer,
                Err(error) => error,
            };
            match error.downcast::<Failure>()? {
                Failure::Unauthorized if !token_renewed => {
                    token_renewed = true;
                    self.token = None;
                }
                Failure::TimedOut if !page_halved => {
                    page_halved = true;
                    self.page_size = (self.page_size / 2).max(1);
                }
                failure => return Err(failure.into()),
            }
        };
        gaps.extend(github::gaps(&answer));
        serde_json::from_value(answer.data).map_err(|error| {
            Failure::Other(format!("unexpected answer from GitHub: {error}")).into()
        })
    }

    fn post(&mut self, operation: &str, body: &str) -> Result<Answer> {
        let token = match &self.token {
            Some(token) => token,
            None => {
                let token = (self.gh_token)();
                self.token
                    .insert(token.map_err(|error| Failure::NoToken(format!("{error:#}")))?)
            }
        };
        let started = Instant::now();
        let timeout = REQUEST_TIMEOUT.min(self.deadline.saturating_duration_since(started));
        if timeout.is_zero() {
            bail!(Failure::Other("ran out of time".into()));
        }
        let reply = self
            .transport
            .post(token, body, timeout)
            .map_err(Failure::Offline)?;
        let elapsed = started.elapsed().as_millis();

        let answer = github::read(&reply);
        let blocked_until = match &answer {
            Err(Failure::RateLimited { retry_after }) => {
                let backoffs = self.store.rate_limit()?.backoffs;
                Some((self.clock)() + retry_after.unwrap_or_else(|| schedule::backoff(backoffs)))
            }
            _ => None,
        };
        self.store
            .record_limits(reply.remaining, reply.reset_at, blocked_until)?;

        let cost = answer
            .as_ref()
            .map_or(&Value::Null, |answer| &answer.data["rateLimit"]["cost"]);
        let left = reply.remaining.map_or("?".into(), |left| left.to_string());
        self.log.show(format!(
            "{operation}: HTTP {}, cost {cost}, {left} left, {elapsed} ms",
            reply.status
        ));
        let answer = answer?;
        for error in &answer.errors {
            self.log.show(format!("{operation}: {error}"));
        }
        Ok(answer)
    }
}

fn rate_limited(until: i64) -> String {
    let until = jiff::Timestamp::from_second(until).unwrap_or_default();
    let until = until.to_zoned_datetime(jiff::tz::TimeZone::system());
    format!(
        "GitHub's rate limit is used up until {}",
        until.strftime("%H:%M")
    )
}

fn missing(gaps: &[Gap]) -> String {
    gaps.first()
        .map_or("GitHub returned nothing", |gap| &gap.message)
        .to_owned()
}

fn report(gaps: &[Gap]) -> Result<()> {
    match gaps.first() {
        Some(gap) => bail!("incomplete: {}", gap.message),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
