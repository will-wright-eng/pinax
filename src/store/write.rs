use anyhow::Result;
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;

use super::{Store, recreate};
use crate::domain::{Access, Pr, Queue, Reason, Repo, Tier};

const UNQUEUED_PR_LIFETIME: i64 = 24 * 60 * 60;

/// What a finished fetch means for the rows it didn't return.
pub struct Batch {
    pub tier: Tier,
    pub sent_at: i64,
    pub next_due_at: i64,
    /// Owners whose missing rows must stay. `None` means nothing may be removed.
    pub protected: Option<Vec<String>>,
    pub error: Option<String>,
    pub recheck_orgs: bool,
}

impl Store {
    pub fn write_queue(&mut self, viewer: &str, queue: &Queue, batch: &Batch) -> Result<()> {
        let tx = self.begin()?;
        keep_viewer(&tx, viewer)?;
        for hit in queue.hits() {
            insert_foreign_repo(&tx, &hit.repo, batch.sent_at)?;
            upsert_pr(&tx, &hit.pr, batch.sent_at)?;
        }
        if let Some(protected) = &batch.protected {
            tx.execute(
                "DELETE FROM pr_reason WHERE pr_id IN (
                   SELECT p.id FROM pr p JOIN repo r ON r.id = p.repo_id
                   WHERE r.owner NOT IN (SELECT value FROM json_each(?)))",
                [json!(protected)],
            )?;
        }
        for (hit, reason) in queue.reasons() {
            let teams = (reason == Reason::Team).then(|| json!(hit.teams));
            tx.execute(
                "INSERT OR REPLACE INTO pr_reason (pr_id, reason, teams) VALUES (?, ?, ?)",
                params![hit.pr.id, reason.name(), teams],
            )?;
        }
        if let Some(protected) = &batch.protected {
            tx.execute(
                "DELETE FROM pr WHERE fetched_at < ?
                   AND id NOT IN (SELECT pr_id FROM pr_reason)
                   AND repo_id IN (
                     SELECT id FROM repo WHERE owner NOT IN (SELECT value FROM json_each(?)))",
                params![batch.sent_at - UNQUEUED_PR_LIFETIME, json!(protected)],
            )?;
        }
        finish(&tx, batch)?;
        Ok(tx.commit()?)
    }

    pub fn write_repos(&mut self, viewer: &str, repos: &[Repo], batch: &Batch) -> Result<()> {
        let tx = self.begin()?;
        keep_viewer(&tx, viewer)?;
        for repo in repos {
            upsert_repo(&tx, repo, batch.sent_at)?;
        }
        if let Some(protected) = &batch.protected {
            tx.execute(
                "DELETE FROM repo WHERE fetched_at < ?
                   AND owner NOT IN (SELECT value FROM json_each(?))
                   AND id NOT IN (
                     SELECT p.repo_id FROM pr p JOIN pr_reason x ON x.pr_id = p.id)",
                params![batch.sent_at, json!(protected)],
            )?;
        }
        finish(&tx, batch)?;
        Ok(tx.commit()?)
    }

    pub fn write_orgs(&mut self, orgs: &[(String, Access)], batch: &Batch) -> Result<()> {
        let tx = self.begin()?;
        for (org, access) in orgs {
            tx.execute(
                "INSERT OR REPLACE INTO org_access (org, status, checked_at) VALUES (?, ?, ?)",
                params![org, access.name(), batch.sent_at],
            )?;
        }
        if batch.protected.is_some() {
            tx.execute(
                "DELETE FROM org_access WHERE checked_at < ?",
                [batch.sent_at],
            )?;
        }
        finish(&tx, batch)?;
        Ok(tx.commit()?)
    }

    pub fn write_repo_prs(
        &mut self,
        repo_id: &str,
        prs: &[Pr],
        sent_at: i64,
        complete: bool,
    ) -> Result<()> {
        let tx = self.begin()?;
        for pr in prs {
            upsert_pr(&tx, pr, sent_at)?;
        }
        if complete {
            tx.execute(
                "DELETE FROM pr WHERE repo_id = ? AND fetched_at < ?",
                params![repo_id, sent_at],
            )?;
            tx.execute(
                "UPDATE repo SET prs_fetched_at = ? WHERE id = ?",
                params![sent_at, repo_id],
            )?;
        }
        Ok(tx.commit()?)
    }

    pub fn write_pr_detail(&mut self, pr_id: &str, json: &str, sent_at: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO pr_detail (pr_id, json, fetched_at) VALUES (?, ?, ?)
             ON CONFLICT(pr_id) DO UPDATE SET json = excluded.json, fetched_at = excluded.fetched_at
             WHERE excluded.fetched_at >= pr_detail.fetched_at",
            params![pr_id, json, sent_at],
        )?;
        Ok(())
    }

    pub fn tier_failed(&mut self, tier: Tier, error: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE sync_state SET failures = failures + 1, last_error = ? WHERE tier = ?",
            [error, tier.name()],
        )?;
        Ok(())
    }

    pub fn record_limits(
        &mut self,
        remaining: Option<i64>,
        reset_at: Option<i64>,
        blocked_until: Option<i64>,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE rate_limit SET
               remaining = COALESCE(?1, remaining), reset_at = COALESCE(?2, reset_at),
               blocked_until = COALESCE(?3, blocked_until),
               backoffs = CASE WHEN ?3 IS NULL THEN 0 ELSE backoffs + 1 END",
            [remaining, reset_at, blocked_until],
        )?;
        Ok(())
    }
}

fn keep_viewer(tx: &Transaction, viewer: &str) -> Result<()> {
    let known: Option<String> = tx
        .query_row("SELECT viewer_login FROM meta", [], |row| row.get(0))
        .optional()?;
    if known.as_deref() == Some(viewer) {
        return Ok(());
    }
    if known.is_some() {
        recreate(tx)?;
    }
    tx.execute(
        "INSERT INTO meta (id, viewer_login) VALUES (1, ?)",
        [viewer],
    )?;
    Ok(())
}

fn finish(tx: &Transaction, batch: &Batch) -> Result<()> {
    tx.execute(
        "UPDATE sync_state SET
           last_success_at = CASE WHEN ?1 THEN ?2 ELSE last_success_at END,
           failures = CASE WHEN ?1 THEN 0 ELSE failures + 1 END,
           next_due_at = ?3, last_error = ?4
         WHERE tier = ?5",
        params![
            batch.protected.is_some(),
            batch.sent_at,
            batch.next_due_at,
            batch.error,
            batch.tier.name()
        ],
    )?;
    if batch.recheck_orgs {
        tx.execute(
            "UPDATE sync_state SET next_due_at = 0 WHERE tier = 'orgs'",
            [],
        )?;
    }
    Ok(())
}

/// The queue can reach repos the `repos` tier never lists, so only it keeps those fresh.
fn insert_foreign_repo(tx: &Transaction, repo: &Repo, sent_at: i64) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO repo (id, name, owner, visibility, is_fork, pushed_at, fetched_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
           name = excluded.name, owner = excluded.owner, visibility = excluded.visibility,
           is_fork = excluded.is_fork, pushed_at = excluded.pushed_at,
           fetched_at = excluded.fetched_at
         WHERE repo.open_prs IS NULL AND excluded.fetched_at >= repo.fetched_at",
    )?
    .execute(params![
        repo.id,
        repo.name,
        repo.owner,
        repo.visibility,
        repo.is_fork,
        repo.pushed_at,
        sent_at
    ])?;
    Ok(())
}

fn upsert_repo(tx: &Transaction, repo: &Repo, sent_at: i64) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO repo (id, name, owner, visibility, is_fork, pushed_at, open_prs,
                           open_issues, ci_state, fetched_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
           name = excluded.name, owner = excluded.owner, visibility = excluded.visibility,
           is_fork = excluded.is_fork, pushed_at = excluded.pushed_at,
           open_prs = excluded.open_prs, open_issues = excluded.open_issues,
           ci_state = excluded.ci_state, fetched_at = excluded.fetched_at
         WHERE excluded.fetched_at >= repo.fetched_at",
    )?
    .execute(params![
        repo.id,
        repo.name,
        repo.owner,
        repo.visibility,
        repo.is_fork,
        repo.pushed_at,
        repo.open_prs,
        repo.open_issues,
        repo.ci_state,
        sent_at
    ])?;
    Ok(())
}

fn upsert_pr(tx: &Transaction, pr: &Pr, sent_at: i64) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO pr (id, repo_id, number, title, url, author, is_draft, additions, deletions,
                         review_decision, ci_state, head_oid, my_review_oid, my_review_state,
                         created_at, updated_at, fetched_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
           repo_id = excluded.repo_id, number = excluded.number, title = excluded.title,
           url = excluded.url, author = excluded.author, is_draft = excluded.is_draft,
           additions = excluded.additions, deletions = excluded.deletions,
           review_decision = excluded.review_decision, ci_state = excluded.ci_state,
           head_oid = excluded.head_oid, my_review_oid = excluded.my_review_oid,
           my_review_state = excluded.my_review_state, created_at = excluded.created_at,
           updated_at = excluded.updated_at, fetched_at = excluded.fetched_at
         WHERE excluded.fetched_at >= pr.fetched_at",
    )?
    .execute(params![
        pr.id,
        pr.repo_id,
        pr.number,
        pr.title,
        pr.url,
        pr.author,
        pr.is_draft,
        pr.additions,
        pr.deletions,
        pr.review_decision,
        pr.ci_state,
        pr.head_oid,
        pr.my_review_oid,
        pr.my_review_state,
        pr.created_at,
        pr.updated_at,
        sent_at
    ])?;
    Ok(())
}
