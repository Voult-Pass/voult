//! Settings › Agents: whether coding agents may ask for sign-ins, how to set
//! one up, what they asked for, and whether this account's programs can read the
//! keyboard (plan `agent-access`, 6.4 and 7).

use std::path::Path;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use voult_proto::agent::SignIn;
use voult_proto::app::{AgentLogEntry, Reply, Request};

use super::SettingsScreen;
use super::common::{muted, ruled, section, warning};
use super::sections::toggle_row;
use crate::daemon;
use crate::prompts;
use crate::theme::{self, color};
use crate::ui;

/// What to type to add Voult to an agent.
const SETUP: [(&str, &str); 2] = [
    (
        "Claude Code",
        "claude mcp add --scope user voult -- voult mcp",
    ),
    ("Codex", "codex mcp add voult -- voult mcp"),
];

const SWITCH: &str = "Let agents ask Voult to sign in";

#[derive(Default)]
pub(super) struct Agents {
    /// `None` until read.
    log: Option<Vec<AgentLogEntry>>,
    /// The account is in the group `input`, as seen when the page was opened.
    reads_keys: bool,
}

/// How a sign-in ended, in plain words.
fn outcome(result: SignIn) -> &'static str {
    match result {
        SignIn::SignedIn => "Signed in",
        SignIn::NotSignedIn => "Not signed in",
        SignIn::NoForm => "No sign-in form",
        SignIn::Controlled => "Browser was controlled",
        SignIn::NoBrowser => "No browser",
        // The daemon logs none of these.
        SignIn::Asking | SignIn::PersonNeeded => "Not finished",
    }
}

/// The file name of the program that asked: the whole path is long, and was
/// shown when it asked.
fn program_name(program: Option<&str>) -> String {
    let name = program
        .and_then(|p| Path::new(p).file_name())
        .map(|n| n.to_string_lossy().into_owned());
    name.map_or_else(|| "Unknown program".into(), |n| ui::short_name(&n))
}

/// Whether this process is in the group `input`. `status` is its
/// `/proc/self/status`, `groups` the group file.
fn in_input(status: &str, groups: &str) -> bool {
    let gid = groups.lines().find_map(|line| {
        let mut fields = line.split(':');
        (fields.next() == Some("input"))
            .then(|| fields.nth(1)?.parse::<u32>().ok())
            .flatten()
    });
    let Some(gid) = gid else { return false };
    status.lines().any(|line| {
        let Some((key, ids)) = line.split_once(':') else {
            return false;
        };
        matches!(key, "Gid" | "Groups") && ids.split_whitespace().any(|id| id.parse() == Ok(gid))
    })
}

fn reads_keys() -> bool {
    // Tests stand a file of their own in for the group file.
    let groups = std::env::var_os("VOULT_GROUP_FILE")
        .filter(|_| cfg!(debug_assertions))
        .unwrap_or_else(|| "/etc/group".into());
    match (
        std::fs::read_to_string("/proc/self/status"),
        std::fs::read_to_string(groups),
    ) {
        (Ok(status), Ok(groups)) => in_input(&status, &groups),
        // Nothing to say without them.
        _ => false,
    }
}

/// What takes the account out of the group. The user's name is written out
/// where it is one that a shell takes as it is.
fn leave_group(user: Option<&str>) -> String {
    let plain = |user: &&str| {
        user.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
            && (user.chars()).all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
    };
    let user = user.filter(plain).unwrap_or("\"$USER\"");
    format!("sudo gpasswd -d {user} input")
}

/// A command to copy. It is no secret, so it stays on the clipboard.
fn command(id: &'static str, label: &str, command: impl Into<SharedString>) -> Div {
    let command: SharedString = command.into();
    let copied = command.clone();
    div()
        .flex()
        .items_center()
        .gap_2()
        .pl_3()
        .pr_1()
        .py_1()
        .rounded(theme::RADIUS)
        .bg(color(theme::WELL))
        .child(div().flex_1().min_w_0().py_1().child(ui::text(command)))
        .child(
            ui::icon_button(id, "copy", "Copy")
                .name(format!("Copy the command {label}"))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string()));
                    ui::toast(cx, "Copied.");
                }),
        )
}

impl SettingsScreen {
    /// Looks at what may have changed since the page was last open.
    pub(super) fn open_agents(&mut self, cx: &mut Context<Self>) {
        self.agents.reads_keys = reads_keys();
        self.load_agent_log(cx);
    }

    pub(super) fn load_agent_log(&mut self, cx: &mut Context<Self>) {
        let reply = daemon::request(cx, Request::AgentLog);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| {
                match reply {
                    Ok(Reply::AgentLog(log)) => this.agents.log = Some(log),
                    Ok(_) => {}
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn agents_page(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(settings) = self.settings else {
            return Vec::new();
        };
        let on = settings.agents;
        let mut rows = Vec::new();
        if self.agents.reads_keys {
            let user = std::env::var("USER").ok();
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pb_5()
                    .child(warning(
                        "Your account is in the group \u{201c}input\u{201d}, so any program you \
                         run can record every key you press, your master password too. To take it \
                         out, run this, then log out and in again.",
                    ))
                    .child(command(
                        "copy-leave-group",
                        "that leaves the group",
                        leave_group(user.as_deref()),
                    )),
            );
        }
        let switch = ui::switch(
            "agents",
            SWITCH,
            on,
            cx.listener(move |this, _, _, cx| this.change(|s| s.agents = !on, cx)),
        );
        rows.push(toggle_row(
            SWITCH,
            "Each sign-in asks you first. Agents never see your passwords.",
            // Switching it off gives nothing away.
            if on { switch } else { switch.person_only() },
        ));
        if on {
            rows.push(ruled().child(section("Set up your agent").child(muted(
                "Run its line once in a terminal, then start it again.",
            ))));
            for (i, (name, line)) in SETUP.into_iter().enumerate() {
                rows.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pb_3()
                        .child(ui::text(name).font_weight(FontWeight::MEDIUM))
                        .child(command(["copy-claude", "copy-codex"][i], name, line)),
                );
            }
        }
        rows.extend(self.agent_log(on));
        rows
    }

    /// Newest first, as the daemon gives it. While the switch is off, only what
    /// there is.
    fn agent_log(&self, on: bool) -> Vec<Div> {
        let log = self.agents.log.as_deref().unwrap_or_default();
        if !on && log.is_empty() {
            return Vec::new();
        }
        let mut rows = vec![section("Sign-ins")];
        if self.agents.log.is_none() {
            rows.push(div().child(muted("Loading\u{2026}")));
        } else if log.is_empty() {
            rows.push(div().child(muted("No agent has asked yet.")));
        }
        rows.extend(log.iter().map(|entry| {
            let about = format!(
                "{} \u{b7} {}",
                program_name(entry.program.as_deref()),
                ui::ago(entry.at_ms)
            );
            let result = outcome(entry.result);
            ruled()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x_3()
                .py(theme::at(12.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(theme::at(200.))
                        .child(ui::text(prompts::host(&entry.site)).font_weight(FontWeight::MEDIUM))
                        .child(muted(about).text_size(theme::SMALL)),
                )
                .child(
                    ui::text(result)
                        .flex_none()
                        .ml_auto()
                        .when(entry.result != SignIn::SignedIn, |d| {
                            d.text_color(color(theme::MUTED))
                        }),
                )
        }));
        rows
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: see `daemon.rs`.
    use super::{in_input, leave_group, program_name};

    #[test]
    fn the_input_group_is_found_by_its_number() {
        let groups = "root:x:0:\nplugdev:x:46:sam\ninput:x:995:sam\n";
        let status = "Name:\tx\nGid:\t1000\t1000\t1000\t1000\nGroups:\t4 46 995 1000 \n";
        assert!(in_input(status, groups));
        // Listed in the file but not in this session, and the other way round.
        assert!(!in_input("Groups:\t4 46 1000\n", groups));
        assert!(!in_input(status, "root:x:0:\nnoinput:x:995:\n"));
        // The primary group counts.
        assert!(in_input("Gid:\t995\t995\t995\t995\n", groups));
        // A number elsewhere in the status is not a group.
        assert!(!in_input("Pid:\t995\n", groups));
    }

    #[test]
    fn the_command_names_the_user_or_lets_the_shell() {
        assert_eq!(leave_group(Some("sam")), "sudo gpasswd -d sam input");
        for odd in [None, Some("a b"), Some("x;rm"), Some("-d"), Some("")] {
            assert_eq!(leave_group(odd), "sudo gpasswd -d \"$USER\" input");
        }
    }

    #[test]
    fn a_program_is_named_by_its_file() {
        assert_eq!(program_name(Some("/usr/lib/claude/claude")), "claude");
        assert_eq!(program_name(None), "Unknown program");
    }
}
