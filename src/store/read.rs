use anyhow::Result;
use rusqlite::Row;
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

#[derive(Serialize, Debug)]
pub struct QueueRow {
    pub reason: String,
    pub teams: Option<Value>,
    pub name: String,
    pub number: i64,
    pub ci_state: Option<String>,
    pub updated_at: i64,
    pub author: Option<String>,
    pub title: String,
    pub fetched_at: i64,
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

    pub fn queue(&self) -> Result<Vec<QueueRow>> {
        // With MIN(), SQLite takes the other columns from the row that holds the minimum.
        self.rows(
            "SELECT x.reason, x.teams, r.name, p.number, p.ci_state, p.updated_at, p.author,
                    p.title, p.fetched_at,
                    MIN(CASE x.reason WHEN 'direct' THEN 0 WHEN 'team' THEN 1
                                      WHEN 'rereview' THEN 2 ELSE 3 END) AS place
             FROM pr_reason x
             JOIN pr p   ON p.id = x.pr_id
             JOIN repo r ON r.id = p.repo_id
             GROUP BY p.id
             ORDER BY place, p.updated_at DESC",
            [],
            |row| {
                Ok(QueueRow {
                    reason: row.get(0)?,
                    teams: row.get(1)?,
                    name: row.get(2)?,
                    number: row.get(3)?,
                    ci_state: row.get(4)?,
                    updated_at: row.get(5)?,
                    author: row.get(6)?,
                    title: row.get(7)?,
                    fetched_at: row.get(8)?,
                })
            },
        )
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
