//! What the icon shows and what its menu does.

use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use ksni::menu::{MenuItem, StandardItem};
use logger::{Logger, Metadata, VoultContext, VoultLogger};
use voult_proto::app::{Provider, Request, Status, SyncState, SyncStatus, VaultState};
use voult_proto::{Envelope, write};

use crate::icon;

pub const LOG: VoultLogger = Logger::create(VoultContext::Tray);

/// All the tray keeps of the daemon's status: nothing from inside a vault and no
/// vault's name, since a desktop can read what the tray shows.
pub struct View {
    /// Of the selected vault, like `sync`.
    state: VaultState,
    sync: SyncStatus,
    /// A vault that is not selected needs the user.
    other_needs_attention: bool,
}

impl From<Status> for View {
    fn from(status: Status) -> Self {
        let selected = status.vault_id;
        Self {
            state: status.state,
            sync: status.sync,
            other_needs_attention: status
                .vaults
                .iter()
                .any(|vault| vault.attention && Some(vault.id) != selected),
        }
    }
}

impl View {
    /// Whether the selected vault itself needs the user.
    fn selected_needs_attention(&self) -> bool {
        matches!(self.state, VaultState::Removed | VaultState::Damaged)
            || self.sync.state == SyncState::SignInNeeded
    }
}

/// Set apart so a refused status is not taken for a refused menu action.
pub const STATUS_ID: u64 = 0;

#[derive(Default)]
pub struct VoultTray {
    /// `None` while the daemon is not answering.
    pub view: Option<View>,
    pub daemon: Option<UnixStream>,
    pub quitting: bool,
    requests: u64,
    /// Running `voult-app` processes; `true` marks an unlock window.
    apps: Vec<(bool, Child)>,
}

impl VoultTray {
    pub fn new(view: Option<View>, daemon: Option<UnixStream>) -> Self {
        Self {
            view,
            daemon,
            ..Default::default()
        }
    }

    pub fn quit(&mut self) {
        self.quitting = true;
        self.send(Request::Quit);
    }

    pub fn ask_status(&mut self) {
        self.write(STATUS_ID, Request::Status);
    }

    fn send(&mut self, request: Request) {
        self.requests += 1;
        self.write(self.requests, request);
    }

    fn write(&mut self, id: u64, body: Request) {
        let Some(daemon) = &mut self.daemon else {
            return;
        };
        if let Err(error) = write(daemon, &Envelope { id, body }) {
            LOG.warn(
                format!("could not reach the daemon: {error}"),
                Metadata::new(),
            );
        }
    }

    /// Collects windows that have closed.
    pub fn reap(&mut self) {
        self.apps
            .retain_mut(|(_, child)| matches!(child.try_wait(), Ok(None)));
    }

    fn open_app(&mut self, unlock: bool) {
        self.reap();
        // An unlock window is always a new one: GNOME focuses new windows, but
        // will not raise one that got lost behind others.
        if unlock {
            for (_, child) in self.apps.iter_mut().filter(|(unlock, _)| *unlock) {
                let _ = child.kill();
                let _ = child.wait();
            }
            self.reap();
        }
        let mut command = Command::new(app_path());
        if unlock {
            command.arg("--unlock");
        }
        // Only the token of this click counts; one we inherited is long spent.
        command
            .env_remove("XDG_ACTIVATION_TOKEN")
            .env_remove("DESKTOP_STARTUP_ID");
        if let Some(token) = ksni::current_xdg_activation_token() {
            // The second name is what X11 reads.
            command
                .env("XDG_ACTIVATION_TOKEN", &token)
                .env("DESKTOP_STARTUP_ID", token);
        }
        match command.stdin(Stdio::null()).stdout(Stdio::null()).spawn() {
            Ok(child) => self.apps.push((unlock, child)),
            Err(error) => LOG.error(
                format!("could not start voult-app: {error}"),
                Metadata::new(),
            ),
        }
    }

    fn state(&self) -> Option<VaultState> {
        self.view.as_ref().map(|view| view.state)
    }

    fn needs_attention(&self) -> bool {
        self.view
            .as_ref()
            .is_some_and(|view| view.selected_needs_attention() || view.other_needs_attention)
    }

    fn sync_text(&self) -> Option<String> {
        let view = self.view.as_ref()?;
        // What is wrong with the vault in front is said first.
        if view.other_needs_attention && !view.selected_needs_attention() {
            return Some("Another vault needs attention".into());
        }
        match view.state {
            VaultState::Removed => Some("This computer was removed".into()),
            VaultState::Damaged => Some("This vault cannot be read".into()),
            VaultState::Locked | VaultState::Unlocked => Some(sync_line(&view.sync, now_ms())),
            VaultState::None => None,
        }
    }

    fn icon(&self) -> Vec<ksni::Icon> {
        icon::draw(
            self.state() == Some(VaultState::Unlocked),
            self.needs_attention(),
        )
    }
}

impl ksni::Tray for VoultTray {
    fn id(&self) -> String {
        "voult".into()
    }

    fn title(&self) -> String {
        "Voult".into()
    }

    fn status(&self) -> ksni::Status {
        if self.needs_attention() {
            ksni::Status::NeedsAttention
        } else {
            ksni::Status::Active
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icon()
    }

    fn attention_icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icon()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let state = match self.state() {
            Some(VaultState::Locked) => Some("Locked"),
            Some(VaultState::Unlocked) => Some("Unlocked"),
            Some(VaultState::None) => Some("Not set up"),
            _ => None,
        };
        let parts: Vec<String> = state
            .map(str::to_owned)
            .into_iter()
            .chain(self.sync_text())
            .collect();
        ksni::ToolTip {
            title: "Voult".into(),
            description: parts.join(" · "),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.open_app(false);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        fn item(
            label: &str,
            activate: impl Fn(&mut VoultTray) + Send + 'static,
        ) -> MenuItem<VoultTray> {
            StandardItem {
                label: label.into(),
                activate: Box::new(activate),
                ..Default::default()
            }
            .into()
        }
        let mut menu = vec![item("Open Voult", |tray| tray.open_app(false))];
        match self.state() {
            Some(VaultState::Unlocked) => menu.push(item("Lock", |tray| tray.send(Request::Lock))),
            Some(VaultState::Locked) => menu.push(item("Unlock…", |tray| tray.open_app(true))),
            _ => {}
        }
        if let Some(label) = self.sync_text() {
            menu.push(MenuItem::Separator);
            menu.push(
                StandardItem {
                    label,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }
        menu.push(MenuItem::Separator);
        menu.push(item("Quit Voult", VoultTray::quit));
        menu
    }

    /// No watcher, as on GNOME without the extension: wait quietly for one.
    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        LOG.debug(
            format!("no place to show the tray icon yet: {reason:?}"),
            Metadata::new(),
        );
        true
    }
}

/// `VOULT_APP`, unless this is the packaged tray, else the binary next to it.
fn app_path() -> PathBuf {
    std::env::var_os("VOULT_APP")
        .filter(|_| !voult_proto::client::installed())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::current_exe()
                .map(|exe| exe.with_file_name("voult-app"))
                .unwrap_or_else(|_| "voult-app".into())
        })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The one line of plan 8.3.
fn sync_line(sync: &SyncStatus, now_ms: u64) -> String {
    match sync.state {
        SyncState::NotBackedUp => "Not backed up".into(),
        SyncState::Syncing => "Syncing…".into(),
        SyncState::SignInNeeded => match sync.mailbox {
            Some(Provider::Dropbox) => "Sign in to Dropbox again".into(),
            _ => "Sign in to Drive again".into(),
        },
        SyncState::Waiting => match sync.mailbox {
            Some(Provider::Drive) => "Waiting for Drive".into(),
            Some(Provider::Dropbox) => "Waiting for Dropbox".into(),
            Some(Provider::Folder) => "Waiting for the sync folder".into(),
            None => "Waiting to sync".into(),
        },
        SyncState::Synced => {
            let Some(last) = sync.last_ms else {
                return "Synced".into();
            };
            match now_ms.saturating_sub(last) / 60_000 {
                0 => "Synced just now".into(),
                m @ 1..60 => format!("Synced {m} min ago"),
                m @ 60..1440 => format!("Synced {} h ago", m / 60),
                m @ 1440..2880 => format!("Synced {} day ago", m / 1440),
                m => format!("Synced {} days ago", m / 1440),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use voult_core::VaultId;
    use voult_proto::app::VaultEntry;

    use super::*;

    fn status(state: VaultState, sync: SyncState, others: &[bool]) -> Status {
        let entry = |id: u8, attention| VaultEntry {
            id: VaultId([id; 32]),
            name: "Quartz".into(),
            added_ms: 0,
            state: VaultState::Locked,
            attention,
            opened: true,
        };
        // The selected one is flagged too: it must not count as another.
        let mut vaults = vec![entry(0, true)];
        vaults.extend(others.iter().zip(1..).map(|(&flag, id)| entry(id, flag)));
        Status {
            vaults,
            state,
            locked_by: None,
            vault_id: Some(VaultId([0; 32])),
            vault_name: Some("Quartz".into()),
            this_device: None,
            recovery_file_lost: false,
            recovery_made_ms: None,
            sync: SyncStatus {
                state: sync,
                ..Default::default()
            },
            join: None,
            joining: None,
            browser: None,
            sign_in: None,
            notices: Vec::new(),
            take_back_undone: false,
        }
    }

    /// Everything a desktop can read from the tray.
    fn shown(tray: &VoultTray) -> String {
        use ksni::Tray;
        let labels: Vec<String> = tray
            .menu()
            .iter()
            .filter_map(|item| match item {
                MenuItem::Standard(item) => Some(item.label.clone()),
                _ => None,
            })
            .collect();
        format!("{}|{}", labels.join(","), tray.tool_tip().description)
    }

    fn tray(state: VaultState, sync: SyncState, others: &[bool]) -> VoultTray {
        VoultTray::new(Some(status(state, sync, others).into()), None)
    }

    #[test]
    fn other_vaults_are_never_named() {
        use VaultState::{Locked, Unlocked};
        let quiet = tray(Locked, SyncState::NotBackedUp, &[false, false]);
        assert!(!quiet.needs_attention());
        assert_eq!(
            shown(&quiet),
            "Open Voult,Unlock…,Not backed up,Quit Voult|Locked · Not backed up"
        );

        let other = tray(Unlocked, SyncState::Synced, &[false, true]);
        assert!(other.needs_attention());
        assert_eq!(
            shown(&other),
            "Open Voult,Lock,Another vault needs attention,Quit Voult\
             |Unlocked · Another vault needs attention"
        );
        // A new vault being added says it too.
        assert_eq!(
            tray(VaultState::None, SyncState::NotBackedUp, &[true]).sync_text(),
            Some("Another vault needs attention".into())
        );
        // The vault in front comes first.
        assert_eq!(
            tray(Locked, SyncState::SignInNeeded, &[true]).sync_text(),
            Some("Sign in to Drive again".into())
        );
    }

    #[test]
    fn a_damaged_vault_offers_no_lock() {
        let damaged = tray(VaultState::Damaged, SyncState::NotBackedUp, &[]);
        assert!(damaged.needs_attention());
        assert_eq!(
            shown(&damaged),
            "Open Voult,This vault cannot be read,Quit Voult|This vault cannot be read"
        );
    }

    #[test]
    fn sync_lines() {
        let line = |state, mailbox, ago_min: u64| {
            sync_line(
                &SyncStatus {
                    mailbox,
                    state,
                    last_ms: Some(1_000_000_000 - ago_min * 60_000),
                    nearby: 0,
                    ..Default::default()
                },
                1_000_000_000,
            )
        };
        assert_eq!(line(SyncState::Synced, None, 0), "Synced just now");
        assert_eq!(line(SyncState::Synced, None, 2), "Synced 2 min ago");
        assert_eq!(line(SyncState::Synced, None, 185), "Synced 3 h ago");
        assert_eq!(line(SyncState::Synced, None, 1500), "Synced 1 day ago");
        assert_eq!(line(SyncState::Synced, None, 4500), "Synced 3 days ago");
        assert_eq!(
            line(SyncState::Waiting, Some(Provider::Drive), 0),
            "Waiting for Drive"
        );
        assert_eq!(line(SyncState::NotBackedUp, None, 0), "Not backed up");
    }
}
