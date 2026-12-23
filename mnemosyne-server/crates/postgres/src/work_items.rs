//! Issues, pull requests and milestones.

use std::collections::HashMap;

use async_trait::async_trait;
use mnemosyne_core::domain::entities::{Issue, Milestone, PullRequest};
use mnemosyne_core::ports::{
    IssueStore, MilestoneStore, PortResult, PullRequestStore, WorkItemFilter,
};
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use uuid::Uuid;

use crate::PgStore;
use crate::rows::{RowExt, all, one};

fn issue(row: &PgRow) -> PortResult<Issue> {
    Ok(Issue {
        id: row.col("id")?,
        repository_id: row.col("repository_id")?,
        github_issue_id: row.col("github_issue_id")?,
        number: row.int("number")?,
        title: row.col("title")?,
        body: row.col("body")?,
        state: row.parsed("state")?,
        author: row.col("author")?,
        labels: row.list("labels")?,
        assignees: row.list("assignees")?,
        milestone: row.col("milestone")?,
        created_at: row.col("created_at")?,
        updated_at: row.col("updated_at")?,
        closed_at: row.col("closed_at")?,
        comments_count: row.int("comments_count")?,
        first_response_at: row.col("first_response_at")?,
        reopened_count: row.int("reopened_count")?,
    })
}

#[async_trait]
impl IssueStore for PgStore {
    async fn save_many(&self, issues: &[Issue]) -> PortResult<()> {
        let mut tx = self.pool.begin().await?;
        for i in issues {
            sqlx::query(
                "INSERT INTO issues (id, repository_id, github_issue_id, number, title, body,
                     state, author, labels, assignees, milestone, created_at, updated_at,
                     closed_at, comments_count, first_response_at, reopened_count)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                     $17)
                 ON CONFLICT (repository_id, number) DO UPDATE SET
                     github_issue_id = excluded.github_issue_id, title = excluded.title,
                     body = excluded.body, state = excluded.state, author = excluded.author,
                     labels = excluded.labels, assignees = excluded.assignees,
                     milestone = excluded.milestone, created_at = excluded.created_at,
                     updated_at = excluded.updated_at, closed_at = excluded.closed_at,
                     comments_count = excluded.comments_count,
                     first_response_at = excluded.first_response_at,
                     reopened_count = excluded.reopened_count",
            )
            .bind(i.id)
            .bind(i.repository_id)
            .bind(i.github_issue_id)
            .bind(i.number)
            .bind(&i.title)
            .bind(&i.body)
            .bind(i.state.as_str())
            .bind(&i.author)
            .bind(Json(&i.labels))
            .bind(Json(&i.assignees))
            .bind(&i.milestone)
            .bind(i.created_at)
            .bind(i.updated_at)
            .bind(i.closed_at)
            .bind(i.comments_count)
            .bind(i.first_response_at)
            .bind(i.reopened_count)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn get_by_number(&self, repository_id: Uuid, number: i64) -> PortResult<Option<Issue>> {
        let row = sqlx::query("SELECT * FROM issues WHERE repository_id = $1 AND number = $2")
            .bind(repository_id)
            .bind(number)
            .fetch_optional(&self.pool)
            .await?;
        one(row, issue)
    }

    async fn list(
        &self,
        repository_id: Uuid,
        filter: WorkItemFilter<'_>,
    ) -> PortResult<Vec<Issue>> {
        let rows = sqlx::query(
            "SELECT id, repository_id, github_issue_id, number, title,
                 CASE WHEN $4 THEN body END AS body, state, author, labels, assignees, milestone,
                 created_at, updated_at, closed_at, comments_count, first_response_at,
                 reopened_count
             FROM issues
             WHERE repository_id = $1 AND ($2::text IS NULL OR state = $2)
                 AND ($3::text IS NULL OR labels ? $3)
             ORDER BY number DESC",
        )
        .bind(repository_id)
        .bind(filter.state)
        .bind(filter.label)
        .bind(filter.with_body)
        .fetch_all(&self.pool)
        .await?;
        all(&rows, issue)
    }
}

fn pull_request(row: &PgRow) -> PortResult<PullRequest> {
    Ok(PullRequest {
        id: row.col("id")?,
        repository_id: row.col("repository_id")?,
        github_pr_id: row.col("github_pr_id")?,
        number: row.int("number")?,
        title: row.col("title")?,
        body: row.col("body")?,
        state: row.parsed("state")?,
        merged: row.col("merged")?,
        author: row.col("author")?,
        reviewers: row.list("reviewers")?,
        created_at: row.col("created_at")?,
        updated_at: row.col("updated_at")?,
        closed_at: row.col("closed_at")?,
        merged_at: row.col("merged_at")?,
        first_review_at: row.col("first_review_at")?,
        changed_files: row.int("changed_files")?,
        additions: row.int("additions")?,
        deletions: row.int("deletions")?,
        review_decision: row.col("review_decision")?,
    })
}

#[async_trait]
impl PullRequestStore for PgStore {
    async fn save_many(&self, pull_requests: &[PullRequest]) -> PortResult<()> {
        let mut tx = self.pool.begin().await?;
        for p in pull_requests {
            sqlx::query(
                "INSERT INTO pull_requests (id, repository_id, github_pr_id, number, title, body,
                     state, merged, author, reviewers, created_at, updated_at, closed_at,
                     merged_at, first_review_at, changed_files, additions, deletions,
                     review_decision)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                     $17, $18, $19)
                 ON CONFLICT (repository_id, number) DO UPDATE SET
                     github_pr_id = excluded.github_pr_id, title = excluded.title,
                     body = excluded.body, state = excluded.state, merged = excluded.merged,
                     author = excluded.author, reviewers = excluded.reviewers,
                     created_at = excluded.created_at, updated_at = excluded.updated_at,
                     closed_at = excluded.closed_at, merged_at = excluded.merged_at,
                     first_review_at = excluded.first_review_at,
                     changed_files = excluded.changed_files, additions = excluded.additions,
                     deletions = excluded.deletions, review_decision = excluded.review_decision",
            )
            .bind(p.id)
            .bind(p.repository_id)
            .bind(p.github_pr_id)
            .bind(p.number)
            .bind(&p.title)
            .bind(&p.body)
            .bind(p.state.as_str())
            .bind(p.merged)
            .bind(&p.author)
            .bind(Json(&p.reviewers))
            .bind(p.created_at)
            .bind(p.updated_at)
            .bind(p.closed_at)
            .bind(p.merged_at)
            .bind(p.first_review_at)
            .bind(p.changed_files)
            .bind(p.additions)
            .bind(p.deletions)
            .bind(&p.review_decision)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn get_by_number(
        &self,
        repository_id: Uuid,
        number: i64,
    ) -> PortResult<Option<PullRequest>> {
        let row =
            sqlx::query("SELECT * FROM pull_requests WHERE repository_id = $1 AND number = $2")
                .bind(repository_id)
                .bind(number)
                .fetch_optional(&self.pool)
                .await?;
        one(row, pull_request)
    }

    async fn list(
        &self,
        repository_id: Uuid,
        filter: WorkItemFilter<'_>,
    ) -> PortResult<Vec<PullRequest>> {
        let rows = sqlx::query(
            "SELECT id, repository_id, github_pr_id, number, title,
                 CASE WHEN $4 THEN body END AS body, state, merged, author, reviewers,
                 created_at, updated_at, closed_at, merged_at, first_review_at, changed_files,
                 additions, deletions, review_decision
             FROM pull_requests
             WHERE repository_id = $1 AND ($2::text IS NULL OR state = $2)
                 AND ($3::text IS NULL OR author = $3)
             ORDER BY number DESC",
        )
        .bind(repository_id)
        .bind(filter.state)
        .bind(filter.author)
        .bind(filter.with_body)
        .fetch_all(&self.pool)
        .await?;
        all(&rows, pull_request)
    }
}

fn milestone(row: &PgRow) -> PortResult<Milestone> {
    Ok(Milestone {
        id: row.col("id")?,
        repository_id: row.col("repository_id")?,
        number: row.int("number")?,
        title: row.col("title")?,
        state: row.col("state")?,
        due_on: row.col("due_on")?,
        open_issues: row.int("open_issues")?,
        closed_issues: row.int("closed_issues")?,
        updated_at: row.col("updated_at")?,
    })
}

#[async_trait]
impl MilestoneStore for PgStore {
    async fn replace_for_repository(
        &self,
        repository_id: Uuid,
        milestones: &[Milestone],
    ) -> PortResult<()> {
        let numbers: Vec<i64> = milestones.iter().map(|m| m.number).collect();
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM milestones WHERE repository_id = $1 AND number <> ALL ($2)")
            .bind(repository_id)
            .bind(numbers)
            .execute(&mut *tx)
            .await?;
        for m in milestones {
            sqlx::query(
                "INSERT INTO milestones (id, repository_id, number, title, state, due_on,
                     open_issues, closed_issues, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                 ON CONFLICT (repository_id, number) DO UPDATE SET
                     title = excluded.title, state = excluded.state, due_on = excluded.due_on,
                     open_issues = excluded.open_issues, closed_issues = excluded.closed_issues,
                     updated_at = excluded.updated_at",
            )
            .bind(m.id)
            .bind(repository_id)
            .bind(m.number)
            .bind(&m.title)
            .bind(&m.state)
            .bind(m.due_on)
            .bind(m.open_issues)
            .bind(m.closed_issues)
            .bind(m.updated_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<Milestone>> {
        let rows = sqlx::query("SELECT * FROM milestones WHERE repository_id = $1 ORDER BY number")
            .bind(repository_id)
            .fetch_all(&self.pool)
            .await?;
        all(&rows, milestone)
    }

    async fn list_all(&self) -> PortResult<HashMap<Uuid, Vec<Milestone>>> {
        let rows =
            sqlx::query("SELECT * FROM milestones ORDER BY number").fetch_all(&self.pool).await?;
        let mut by_repository: HashMap<_, Vec<_>> = HashMap::new();
        for m in all(&rows, milestone)? {
            by_repository.entry(m.repository_id).or_default().push(m);
        }
        Ok(by_repository)
    }
}
