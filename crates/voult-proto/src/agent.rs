//! Messages for programs that act for the user: coding agents, through the
//! `voult` command and its MCP server (plan `agent-access`). They have a socket
//! of their own, open to every program of the user, so nothing here may give
//! anything away: no reply holds a secret or says what is in the vault.

use serde::{Deserialize, Serialize};

/// Longest message in either direction.
pub const MAX_AGENT: usize = 8 * 1024;
/// Longest address of a sign-in page, in bytes.
pub const MAX_URL: usize = 2048;
/// Longest name an agent gives itself, in characters.
pub const MAX_NAME: usize = 60;
/// Longest reason, in characters.
pub const MAX_REASON: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// Asks the user to let Voult sign in at `url`, the page with the form.
    /// Answered at once with the state. `reason` and `name`, what the agent
    /// calls itself, are claims and are shown as such.
    SignIn {
        url: String,
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        name: Option<String>,
    },
    /// `after`: answers once the sign-in is in another state than this one,
    /// or after 50 seconds. Without it, at once.
    Status {
        #[serde(default)]
        after: Option<SignIn>,
    },
    Lock,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Reply {
    Done,
    Status {
        vault: Vault,
        /// The latest sign-in, whoever asked for it, without its site. `None`
        /// ten minutes after it ended.
        sign_in: Option<SignIn>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vault {
    None,
    Locked,
    Unlocked,
}

/// How far a sign-in is. Declined, nothing saved, closed, expired and refused
/// by the site are all `NotSignedIn`: telling them apart would tell what is in
/// the vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignIn {
    /// Waiting for the user's answer, for the master password, or for the
    /// browser. That the user said yes is not told: with a site that then
    /// refuses, it would say that there is a login.
    Asking,
    /// The site wants something only the user can do, in Voult's own window.
    PersonNeeded,
    SignedIn,
    NoForm,
    NotSignedIn,
    /// No approved browser is connected.
    NoBrowser,
    /// A program controls the whole browser.
    Controlled,
}

impl SignIn {
    /// Whether it will still change by itself.
    pub fn pending(self) -> bool {
        matches!(self, Self::Asking | Self::PersonNeeded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_have_the_shape_of_the_plan() {
        let ask = r#"{"do":"sign_in","url":"https://a.example/login"}"#;
        assert_eq!(
            serde_json::from_str::<Request>(ask).unwrap(),
            Request::SignIn {
                url: "https://a.example/login".into(),
                reason: None,
                name: None
            }
        );
        let wait = r#"{"do":"status","after":"person_needed"}"#;
        assert_eq!(
            serde_json::from_str::<Request>(wait).unwrap(),
            Request::Status {
                after: Some(SignIn::PersonNeeded)
            }
        );
        let status = Reply::Status {
            vault: Vault::Locked,
            sign_in: Some(SignIn::NotSignedIn),
        };
        let wire = serde_json::to_string(&status).unwrap();
        assert_eq!(
            wire,
            r#"{"is":"status","vault":"locked","sign_in":"not_signed_in"}"#
        );
        assert_eq!(serde_json::from_str::<Reply>(&wire).unwrap(), status);
    }

    /// Whatever the app or a browser may ask is not understood here.
    #[test]
    fn nothing_else_is_a_request() {
        for other in [
            r#"{"do":"list"}"#,
            r#"{"do":"reveal","item":"00","field":"password","version":0}"#,
            r#"{"do":"unlock","vault":"00","password":"x"}"#,
            r#"{"do":"logins_for","origin":"https://a.example"}"#,
            r#"{"do":"fill","item":"00","origin":"https://a.example"}"#,
            r#"{"do":"export","path":"/tmp/x"}"#,
            r#"{"do":"sign_in","url":"https://a.example","item":"00"}"#,
        ] {
            assert!(serde_json::from_str::<Request>(other).is_err(), "{other}");
        }
    }
}
