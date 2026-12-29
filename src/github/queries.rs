use graphql_client::GraphQLQuery;
use serde::Deserialize;

use crate::domain::{Pr, Repo, SearchHit};

pub const DIRECT: &str = "is:pr is:open archived:false draft:false user-review-requested:@me";
pub const REQUESTED: &str = "is:pr is:open archived:false draft:false review-requested:@me";
pub const REVIEWED: &str = "is:pr is:open archived:false draft:false reviewed-by:@me -author:@me";
pub const MINE: &str = "is:pr is:open archived:false author:@me";

type DateTime = jiff::Timestamp;
type GitObjectID = String;
#[allow(clippy::upper_case_acronyms)]
type URI = String;

// Plain strings, so a value GitHub adds later is stored instead of failing the sync.
type CheckConclusionState = String;
type CheckStatusState = String;
type PatchStatus = String;
type PullRequestReviewDecision = String;
type PullRequestReviewState = String;
type PullRequestState = String;
type RepositoryVisibility = String;
type StatusState = String;

#[rustfmt::skip] // rustfmt indents this attribute further on every run
macro_rules! operation {
    ($name:ident, $file:tt) => {
        #[derive(GraphQLQuery)]
        #[graphql(
            schema_path = "graphql/schema.graphql",
            query_path = $file,
            fragments_other_variant = "true",
            extern_enums(
                "CheckConclusionState",
                "CheckStatusState",
                "PatchStatus",
                "PullRequestReviewDecision",
                "PullRequestReviewState",
                "PullRequestState",
                "RepositoryVisibility",
                "StatusState"
            )
        )]
        pub struct $name;
    };
}

operation!(Inbox, "graphql/inbox.graphql");
operation!(InboxPage, "graphql/inbox.graphql");
operation!(Repos, "graphql/repos.graphql");
operation!(Orgs, "graphql/orgs.graphql");
operation!(RepoPrs, "graphql/repo_prs.graphql");
operation!(PrDetail, "graphql/pr_detail.graphql");

pub use pr_detail::PrDetailNode;
pub use pr_detail::PrDetailNodeOnPullRequest as PrDetailFields;
pub use pr_detail::PrDetailNodeOnPullRequestStatusCheckRollupContextsNodes as CheckNode;

#[derive(Deserialize)]
pub struct SearchPage {
    pub search: inbox::PrPage,
}

/// Each query gets its own generated PR type, with the same fields.
macro_rules! pr {
    ($node:ident, $repo_id:expr) => {{
        let (my_review_state, my_review_oid) = match $node.viewer_latest_review {
            Some(review) => (Some(review.state), review.commit.map(|commit| commit.oid)),
            None => (None, None),
        };
        Pr {
            id: $node.id,
            repo_id: $repo_id,
            number: $node.number,
            title: $node.title,
            url: $node.url,
            author: $node.author.map(|author| author.login),
            is_draft: $node.is_draft,
            additions: $node.additions,
            deletions: $node.deletions,
            review_decision: $node.review_decision,
            ci_state: $node.status_check_rollup.map(|rollup| rollup.state),
            head_oid: $node.head_ref_oid,
            my_review_oid,
            my_review_state,
            created_at: $node.created_at.as_second(),
            updated_at: $node.updated_at.as_second(),
        }
    }};
}

pub fn search_hit(node: inbox::PrPageNodes) -> Option<SearchHit> {
    use inbox::PrPageNodesOnPullRequestReviewRequestsNodesRequestedReviewer as Reviewer;

    let inbox::PrPageNodes::PullRequest(node) = node else {
        return None;
    };
    let teams = node
        .review_requests
        .and_then(|requests| requests.nodes)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|request| match request.requested_reviewer {
            Some(Reviewer::Team(team)) => Some(team.combined_slug),
            _ => None,
        })
        .collect();
    let repo = Repo {
        id: node.repository.id,
        name: node.repository.name_with_owner,
        owner: node.repository.owner.login,
        visibility: node.repository.visibility,
        is_fork: node.repository.is_fork,
        pushed_at: node.repository.pushed_at.map(DateTime::as_second),
        open_prs: None,
        open_issues: None,
        ci_state: None,
    };
    Some(SearchHit {
        pr: pr!(node, repo.id.clone()),
        repo,
        teams,
    })
}

pub fn repo(node: repos::ReposViewerRepositoriesNodes) -> Repo {
    use repos::ReposViewerRepositoriesNodesDefaultBranchRefTarget as Target;

    let ci_state = match node.default_branch_ref.and_then(|branch| branch.target) {
        Some(Target::Commit(commit)) => commit.status_check_rollup.map(|rollup| rollup.state),
        _ => None,
    };
    Repo {
        id: node.id,
        name: node.name_with_owner,
        owner: node.owner.login,
        visibility: node.visibility,
        is_fork: node.is_fork,
        pushed_at: node.pushed_at.map(DateTime::as_second),
        open_prs: Some(node.pull_requests.total_count),
        open_issues: Some(node.issues.total_count),
        ci_state,
    }
}

pub fn repo_pr(node: repo_prs::RepoPrsNodeOnRepositoryPullRequestsNodes, repo_id: &str) -> Pr {
    pr!(node, repo_id.to_owned())
}
