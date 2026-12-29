pub mod queries;

use std::fmt;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::domain::{Access, one_line};

const ENDPOINT: &str = "https://api.github.com/graphql";

pub struct Reply {
    pub status: u16,
    pub retry_after: Option<i64>,
    pub remaining: Option<i64>,
    pub reset_at: Option<i64>,
    pub body: String,
}

pub trait Transport {
    fn post(&self, token: &str, body: &str, timeout: Duration) -> Result<Reply, String>;
}

pub struct Https(ureq::Agent);

impl Https {
    pub fn new() -> Self {
        Self(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .https_only(true)
                .build()
                .new_agent(),
        )
    }
}

impl Transport for Https {
    fn post(&self, token: &str, body: &str, timeout: Duration) -> Result<Reply, String> {
        let mut response = self
            .0
            .post(ENDPOINT)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("authorization", format!("Bearer {token}"))
            .content_type("application/json")
            .send(body)
            .map_err(|error| error.to_string())?;
        let number = |name| response.headers().get(name)?.to_str().ok()?.parse().ok();
        Ok(Reply {
            status: response.status().as_u16(),
            retry_after: number("retry-after"),
            remaining: number("x-ratelimit-remaining"),
            reset_at: number("x-ratelimit-reset"),
            body: response
                .body_mut()
                .read_to_string()
                .map_err(|error| error.to_string())?,
        })
    }
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    Offline(String),
    NoToken(String),
    Unauthorized,
    RateLimited { retry_after: Option<i64> },
    TimedOut,
    Other(String),
}

impl Failure {
    pub fn affects_every_request(&self) -> bool {
        matches!(
            self,
            Failure::Offline(_) | Failure::NoToken(_) | Failure::Unauthorized
        )
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Failure::Offline(error) => write!(f, "can't reach GitHub: {error}"),
            Failure::NoToken(error) => f.write_str(error),
            Failure::Unauthorized => f.write_str("GitHub rejected the token, run `gh auth login`"),
            Failure::RateLimited { .. } => f.write_str("GitHub is rate limiting this login"),
            Failure::TimedOut => f.write_str("GitHub timed out, even with smaller pages"),
            Failure::Other(error) => f.write_str(error),
        }
    }
}

impl std::error::Error for Failure {}

#[derive(Debug)]
pub struct Answer {
    pub data: Value,
    pub errors: Vec<Value>,
}

#[derive(Default, Deserialize)]
struct Envelope {
    data: Option<Value>,
    #[serde(default)]
    errors: Vec<Value>,
    message: Option<String>,
}

pub fn read(reply: &Reply) -> Result<Answer, Failure> {
    let envelope: Envelope = serde_json::from_str(&reply.body).unwrap_or_default();
    let message = envelope
        .errors
        .first()
        .and_then(|error| error["message"].as_str())
        .or(envelope.message.as_deref())
        .map(one_line)
        .unwrap_or_else(|| format!("GitHub answered HTTP {} without data", reply.status));

    match (reply.status, envelope.data) {
        (200, Some(data)) => Ok(Answer {
            data,
            errors: envelope.errors,
        }),
        (401, _) => Err(Failure::Unauthorized),
        (502 | 504, _) => Err(Failure::TimedOut),
        // GitHub reports some rate limits as HTTP 200 with an error message.
        (status, _)
            if status == 429
                || reply.retry_after.is_some()
                || message.to_lowercase().contains("rate limit") =>
        {
            Err(Failure::RateLimited {
                retry_after: reply.retry_after,
            })
        }
        _ => Err(Failure::Other(message)),
    }
}

/// An error that may hide rows, and whose rows those are if GitHub says so.
#[derive(Debug, PartialEq)]
pub struct Gap {
    pub owner: Option<String>,
    pub access: Access,
    pub message: String,
}

pub fn gaps(answer: &Answer) -> Vec<Gap> {
    let hides_rows = |error: &&Value| !is_inside_a_row(&answer.data, &error["path"]);
    answer
        .errors
        .iter()
        .filter(hides_rows)
        .map(|error| gap(&answer.data, error))
        .collect()
}

fn is_inside_a_row(data: &Value, path: &Value) -> bool {
    let mut node = data;
    path.as_array().into_iter().flatten().any(|step| {
        node = match step {
            Value::String(key) => &node[key.as_str()],
            index => &node[index.as_u64().unwrap_or_default() as usize],
        };
        node["id"].is_string()
    })
}

fn gap(data: &Value, error: &Value) -> Gap {
    let message = one_line(error["message"].as_str().unwrap_or("unknown GitHub error"));
    Gap {
        owner: org_in_message(&message).or_else(|| org_at(data, &error["path"])),
        access: if error["extensions"]["saml_failure"] == true {
            Access::Sso
        } else if message.contains("OAuth App access restrictions") {
            Access::Denied
        } else {
            Access::Unknown
        },
        message,
    }
}

fn org_in_message(message: &str) -> Option<String> {
    let (before, _) = message.split_once("` organization")?;
    Some(before.rsplit_once('`')?.1.to_owned())
}

/// Names the org behind an error in the `access` list of `orgs.graphql`.
fn org_at(data: &Value, path: &Value) -> Option<String> {
    if path[1] != "access" {
        return None;
    }
    let index = path[3].as_u64()? as usize;
    let login = data["viewer"]["names"]["nodes"][index]["login"].as_str()?;
    Some(login.to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn reply(status: u16, retry_after: Option<i64>, body: Value) -> Reply {
        Reply {
            status,
            retry_after,
            remaining: None,
            reset_at: None,
            body: body.to_string(),
        }
    }

    fn failure(status: u16, retry_after: Option<i64>, body: Value) -> Failure {
        read(&reply(status, retry_after, body)).unwrap_err()
    }

    #[test]
    fn classifies_failures() {
        let limited = |retry_after| Failure::RateLimited { retry_after };
        let secondary = json!({"message": "You have exceeded a secondary rate limit."});
        let primary = json!({"errors": [
            {"type": "RATE_LIMITED", "message": "API rate limit exceeded for user ID 1."}
        ]});

        assert_eq!(failure(403, Some(30), secondary.clone()), limited(Some(30)));
        assert_eq!(failure(403, None, secondary), limited(None));
        assert_eq!(failure(429, None, json!({})), limited(None));
        assert_eq!(failure(200, None, primary), limited(None));
        assert_eq!(failure(502, None, json!({})), Failure::TimedOut);
        assert_eq!(failure(504, None, json!({})), Failure::TimedOut);
        assert_eq!(failure(401, None, json!({})), Failure::Unauthorized);
        assert_eq!(
            failure(403, None, json!({"message": "Forbidden"})),
            Failure::Other("Forbidden".into())
        );
        assert_eq!(
            failure(
                200,
                None,
                json!({"data": null, "errors": [{"message": "Bad\nquery"}]})
            ),
            Failure::Other("Bad query".into())
        );
    }

    #[test]
    fn unreadable_body_is_a_failure() {
        let mut garbled = reply(200, None, json!({}));
        garbled.body = "<html>".into();
        assert!(matches!(read(&garbled), Err(Failure::Other(_))));
    }

    #[test]
    fn keeps_partial_data() {
        let body = json!({"data": {"direct": {}}, "errors": [{"message": "Some nodes failed"}]});
        let answer = read(&reply(200, None, body)).unwrap();
        assert_eq!(answer.errors.len(), 1);
    }

    const SAML: &str = "Resource protected by organization SAML enforcement. You must grant your OAuth token access to this organization.";

    fn gaps_in(data: Value, error: Value) -> Vec<Gap> {
        gaps(&Answer {
            data,
            errors: vec![error],
        })
    }

    #[test]
    fn names_the_org_that_restricts_oauth_apps() {
        let error = json!({
            "type": "FORBIDDEN",
            "path": ["direct", "nodes", 0],
            "extensions": {"saml_failure": false},
            "message": "Although you appear to have the correct authorization credentials,\nthe `beta` organization has enabled OAuth App access restrictions, meaning that data\naccess to third-parties is limited.",
        });
        let gap = &gaps_in(json!({"direct": {"nodes": [null]}}), error)[0];
        assert_eq!(gap.owner.as_deref(), Some("beta"));
        assert_eq!(gap.access, Access::Denied);
    }

    #[test]
    fn sso_errors_are_only_named_in_the_orgs_query() {
        let error = |path: Value| {
            json!({
                "type": "FORBIDDEN",
                "path": path,
                "extensions": {"saml_failure": true},
                "message": SAML,
            })
        };
        let sso = |owner: Option<&str>| Gap {
            owner: owner.map(str::to_owned),
            access: Access::Sso,
            message: SAML.into(),
        };

        let search = json!({"direct": {"nodes": [null]}});
        assert_eq!(
            gaps_in(search, error(json!(["direct", "nodes", 0]))),
            [sso(None)]
        );

        let orgs = json!({"viewer": {
            "names": {"nodes": [{"login": "acme"}, {"login": "beta"}]},
            "access": {"nodes": [{"repositories": {"nodes": []}}, null]},
        }});
        assert_eq!(
            gaps_in(
                orgs,
                error(json!(["viewer", "access", "nodes", 1, "repositories"]))
            ),
            [sso(Some("beta"))]
        );
    }

    #[test]
    fn an_error_inside_a_row_hides_nothing() {
        let data = json!({"direct": {"nodes": [{"id": "PR_1", "statusCheckRollup": null}, null]}});
        let error = |path: Value| json!({"message": "Something went wrong", "path": path});

        let inside = error(json!(["direct", "nodes", 0, "statusCheckRollup"]));
        assert_eq!(gaps_in(data.clone(), inside), []);
        for path in [json!(["direct", "nodes", 1]), json!(null)] {
            let gaps = gaps_in(data.clone(), error(path));
            assert_eq!((gaps.len(), &gaps[0].owner), (1, &None));
        }
    }
}
