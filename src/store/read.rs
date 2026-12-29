use anyhow::Result;
use rusqlite::{OptionalExtension, Row};
use serde::Serialize;
use serde_json::Value;

use super::Store;
use crate::domain::Tier;

#[derive(Serialize, Debug)]
pub struct BoardRow {
    #[serde(skip)]
    pub id: String,
    pub name: String,
    pub review: i64,
    pub mine: i64,
    pub open_prs: Option<i64>,
    pub ci_state: Option<String>,
    pub pushed_at: Option<i64>,
    pub fetched_at: i64,
}

#[derive(Clone, Serialize, Debug)]
pub struct PrRow {
    #[serde(skip)]
    pub id: String,
    pub reason: Option<String>,
    pub teams: Option<Value>,
    pub name: String,
    pub number: i64,
    pub ci_state: Option<String>,
    pub updated_at: i64,
    pub author: Option<String>,
    pub title: String,
    pub fetched_at: i64,
    #[serde(skip)]
    pub url: String,
    #[serde(skip)]
    pub is_draft: bool,
    #[serde(skip)]
    pub additions: i64,
    #[serde(skip)]
    pub deletions: i64,
    #[serde(skip)]
    pub review_decision: Option<String>,
}

#[derive(Default, Debug)]
pub struct RateLimit {
    pub remaining: Option<i64>,
    pub reset_at: Option<i64>,
    pub blocked_until: Option<i64>,
    pub backoffs: i64,
}

#[derive(Debug)]
pub struct TierState {
    pub last_success_at: Option<i64>,
    pub next_due_at: i64,
    pub failures: i64,
    pub last_error: Option<String>,
}

impl Store {
    pub fn board(&self, pushed_since: i64) -> Result<Vec<BoardRow>> {
        self.rows(
            "SELECT r.id, r.name,
                    COUNT(DISTINCT CASE WHEN x.reason <> 'mine' THEN p.id END) AS review,
                    COUNT(DISTINCT CASE WHEN x.reason =  'mine' THEN p.id END) AS mine,
                    r.open_prs, r.ci_state, r.pushed_at, r.fetched_at
             FROM repo r
             LEFT JOIN pr p        ON p.repo_id = r.id
             LEFT JOIN pr_reason x ON x.pr_id = p.id
             GROUP BY r.id
             HAVING review > 0 OR mine > 0 OR (r.is_fork = 0 AND r.pushed_at >= ?)
             ORDER BY review DESC, r.pushed_at DESC",
            [pushed_since],
            |row| {
                Ok(BoardRow {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    review: row.get(2)?,
                    mine: row.get(3)?,
                    open_prs: row.get(4)?,
                    ci_state: row.get(5)?,
                    pushed_at: row.get(6)?,
                    fetched_at: row.get(7)?,
                })
            },
        )
    }

    pub fn queue(&self) -> Result<Vec<PrRow>> {
        self.prs("x.reason IS NOT ?", None)
    }

    pub fn repo_prs(&self, repo_id: &str) -> Result<Vec<PrRow>> {
        self.prs("p.repo_id = ?", Some(repo_id))
    }

    pub fn pr(&self, id: &str) -> Result<Option<PrRow>> {
        Ok(self.prs("p.id = ?", Some(id))?.pop())
    }

    /// Lists each PR once under its first reason, with those that need you on top.
    fn prs(&self, filter: &str, value: Option<&str>) -> Result<Vec<PrRow>> {
        // With MIN(), SQLite takes the other columns from the row that holds the minimum.
        self.rows(
            &format!(
                "SELECT p.id, x.reason, x.teams, r.name, p.number, p.ci_state, p.updated_at,
                        p.author, p.title, p.fetched_at, p.url, p.is_draft, p.additions,
                        p.deletions, p.review_decision,
                        MIN(CASE x.reason WHEN 'direct' THEN 0 WHEN 'team' THEN 1
                                          WHEN 'rereview' THEN 2 WHEN 'mine' THEN 3
                                          ELSE 4 END) AS place
                 FROM pr p
                 JOIN repo r           ON r.id = p.repo_id
                 LEFT JOIN pr_reason x ON x.pr_id = p.id
                 WHERE {filter}
                 GROUP BY p.id
                 ORDER BY place, p.updated_at DESC"
            ),
            [value],
            |row| {
                Ok(PrRow {
                    id: row.get(0)?,
                    reason: row.get(1)?,
                    teams: row.get(2)?,
                    name: row.get(3)?,
                    number: row.get(4)?,
                    ci_state: row.get(5)?,
                    updated_at: row.get(6)?,
                    author: row.get(7)?,
                    title: row.get(8)?,
                    fetched_at: row.get(9)?,
                    url: row.get(10)?,
                    is_draft: row.get(11)?,
                    additions: row.get(12)?,
                    deletions: row.get(13)?,
                    review_decision: row.get(14)?,
                })
            },
        )
    }

    pub fn prs_fetched_at(&self, repo_id: &str) -> Result<Option<i64>> {
        let sql = "SELECT prs_fetched_at FROM repo WHERE id = ?";
        let row = self.conn.query_row(sql, [repo_id], |row| row.get(0));
        Ok(row.optional()?.flatten())
    }

    /// The JSON written by a PR sync, and when it was requested.
    pub fn pr_detail(&self, pr_id: &str) -> Result<Option<(String, i64)>> {
        let sql = "SELECT json, fetched_at FROM pr_detail WHERE pr_id = ?";
        let row = self
            .conn
            .query_row(sql, [pr_id], |row| Ok((row.get(0)?, row.get(1)?)));
        Ok(row.optional()?)
    }

    pub fn tier(&self, tier: Tier) -> Result<TierState> {
        Ok(self.conn.query_row(
            "SELECT last_success_at, next_due_at, failures, last_error
             FROM sync_state WHERE tier = ?",
            [tier.name()],
            |row| {
                Ok(TierState {
                    last_success_at: row.get(0)?,
                    next_due_at: row.get(1)?,
                    failures: row.get(2)?,
                    last_error: row.get(3)?,
                })
            },
        )?)
    }

    pub fn rate_limit(&self) -> Result<RateLimit> {
        Ok(self.conn.query_row(
            "SELECT remaining, reset_at, blocked_until, backoffs FROM rate_limit",
            [],
            |row| {
                Ok(RateLimit {
                    remaining: row.get(0)?,
                    reset_at: row.get(1)?,
                    blocked_until: row.get(2)?,
                    backoffs: row.get(3)?,
                })
            },
        )?)
    }

    pub fn orgs(&self) -> Result<Vec<(String, String)>> {
        self.rows(
            "SELECT org, status FROM org_access ORDER BY org",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    pub fn has_repo(&self, id: &str) -> Result<bool> {
        Ok(self
            .conn
            .prepare("SELECT 1 FROM repo WHERE id = ?")?
            .exists([id])?)
    }

    pub fn has_pr(&self, id: &str) -> Result<bool> {
        Ok(self
            .conn
            .prepare("SELECT 1 FROM pr WHERE id = ?")?
            .exists([id])?)
    }

    pub(super) fn rows<T>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
        read: impl FnMut(&Row) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let mut statement = self.conn.prepare(sql)?;
        let rows = statement.query_map(params, read)?.collect::<Result<_, _>>();
        Ok(rows?)
    }
}
