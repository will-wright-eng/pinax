use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tier {
    Queue,
    Repos,
    Orgs,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Queue, Tier::Repos, Tier::Orgs];

    pub fn name(self) -> &'static str {
        match self {
            Tier::Queue => "queue",
            Tier::Repos => "repos",
            Tier::Orgs => "orgs",
        }
    }

    pub fn interval(self) -> i64 {
        match self {
            Tier::Queue => 2 * 60,
            Tier::Repos => 10 * 60,
            Tier::Orgs => 6 * 60 * 60,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    Ok,
    Sso,
    Denied,
    Unknown,
}

impl Access {
    pub fn name(self) -> &'static str {
        match self {
            Access::Ok => "ok",
            Access::Sso => "sso",
            Access::Denied => "denied",
            Access::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Repo {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub visibility: String,
    pub is_fork: bool,
    pub pushed_at: Option<i64>,
    pub open_prs: Option<i64>,
    pub open_issues: Option<i64>,
    pub ci_state: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Pr {
    pub id: String,
    pub repo_id: String,
    pub number: i64,
    pub title: String,
    pub url: String,
    pub author: Option<String>,
    pub is_draft: bool,
    pub additions: i64,
    pub deletions: i64,
    pub review_decision: Option<String>,
    pub ci_state: Option<String>,
    pub head_oid: String,
    pub my_review_oid: Option<String>,
    pub my_review_state: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    Direct,
    Team,
    Rereview,
    Mine,
}

impl Reason {
    pub fn name(self) -> &'static str {
        match self {
            Reason::Direct => "direct",
            Reason::Team => "team",
            Reason::Rereview => "rereview",
            Reason::Mine => "mine",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub pr: Pr,
    pub repo: Repo,
    pub teams: Vec<String>,
}

#[derive(Default, Debug)]
pub struct Queue {
    pub direct: Vec<SearchHit>,
    pub requested: Vec<SearchHit>,
    pub reviewed: Vec<SearchHit>,
    pub mine: Vec<SearchHit>,
}

impl Queue {
    pub fn hits(&self) -> impl Iterator<Item = &SearchHit> {
        [&self.direct, &self.requested, &self.reviewed, &self.mine]
            .into_iter()
            .flatten()
    }

    pub fn reasons(&self) -> Vec<(&SearchHit, Reason)> {
        let ids = |hits: &[SearchHit]| -> HashSet<String> {
            hits.iter().map(|hit| hit.pr.id.clone()).collect()
        };
        let direct = ids(&self.direct);
        let requested = ids(&self.requested);

        let team = self
            .requested
            .iter()
            .filter(|hit| !direct.contains(&hit.pr.id));
        let rereview = self.reviewed.iter().filter(|hit| {
            !requested.contains(&hit.pr.id)
                && hit.pr.my_review_oid.as_ref() != Some(&hit.pr.head_oid)
        });

        self.direct
            .iter()
            .map(|hit| (hit, Reason::Direct))
            .chain(team.map(|hit| (hit, Reason::Team)))
            .chain(rereview.map(|hit| (hit, Reason::Rereview)))
            .chain(self.mine.iter().map(|hit| (hit, Reason::Mine)))
            .collect()
    }
}

/// GitHub text is untrusted: a raw escape sequence could control the terminal.
pub fn one_line(text: &str) -> String {
    text.split_whitespace()
        .map(|word| word.replace(char::is_control, ""))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
pub mod fixtures {
    use super::*;

    pub fn repo(name: &str) -> Repo {
        Repo {
            id: format!("R_{name}"),
            name: name.into(),
            owner: name.split('/').next().unwrap().into(),
            visibility: "PRIVATE".into(),
            is_fork: false,
            pushed_at: Some(1_000),
            open_prs: Some(1),
            open_issues: Some(0),
            ci_state: Some("SUCCESS".into()),
        }
    }

    pub fn pr(repo_name: &str, number: i64) -> Pr {
        Pr {
            id: format!("PR_{repo_name}#{number}"),
            repo_id: format!("R_{repo_name}"),
            number,
            title: format!("Change {number}"),
            url: format!("https://github.com/{repo_name}/pull/{number}"),
            author: Some("alice".into()),
            is_draft: false,
            additions: 1,
            deletions: 1,
            review_decision: None,
            ci_state: None,
            head_oid: "head".into(),
            my_review_oid: None,
            my_review_state: None,
            created_at: 1_000,
            updated_at: 1_000,
        }
    }

    pub fn hit(repo_name: &str, number: i64) -> SearchHit {
        SearchHit {
            pr: pr(repo_name, number),
            repo: Repo {
                open_prs: None,
                open_issues: None,
                ci_state: None,
                ..repo(repo_name)
            },
            teams: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::hit;
    use super::*;

    #[test]
    fn derives_reasons_from_the_four_searches() {
        let reviewed_at = |number, oid: &str| {
            let mut hit = hit("acme/api", number);
            hit.pr.my_review_oid = Some(oid.into());
            hit
        };
        let queue = Queue {
            direct: vec![hit("acme/api", 1)],
            requested: vec![hit("acme/api", 1), hit("acme/api", 2)],
            reviewed: vec![
                reviewed_at(2, "old"),
                reviewed_at(3, "old"),
                reviewed_at(4, "head"),
                hit("acme/api", 5),
            ],
            mine: vec![hit("acme/api", 6)],
        };

        let reasons: Vec<_> = queue
            .reasons()
            .into_iter()
            .map(|(hit, reason)| (hit.pr.number, reason))
            .collect();

        assert_eq!(
            reasons,
            [
                (1, Reason::Direct),
                (2, Reason::Team),
                (3, Reason::Rereview),
                (5, Reason::Rereview),
                (6, Reason::Mine),
            ]
        );
    }

    #[test]
    fn strips_terminal_escapes() {
        assert_eq!(
            one_line("Fix\n\u{1b}[31mred\u{9b}2J  text"),
            "Fix [31mred2J text"
        );
    }
}
