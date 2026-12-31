//! Messages for the app, the tray and the developer tool.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use voult_core::generator::{Options, Strength};
use voult_core::import::{SkipReason, Source, Unsupported};
use voult_core::items::{ItemType, SsoSignIn};
use voult_core::{FolderId, ItemId, PrincipalId, VaultId};

use crate::{Bytes, Text};

/// The fewest characters a password being set may have.
pub const MIN_PASSWORD: usize = 8;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    Subscribe,
    Status,
    /// Tells the daemon the user is active; feeds the fallback idle timer.
    Activity,
    /// The app shows the pending prompt in a window that has focus. Without
    /// this within a second the daemon raises a notification.
    PromptSeen,
    Quit,
    DismissNotice {
        notice: Notice,
    },

    // -- first run and recovery. Nothing is written before `CommitSetup`.
    /// Prepares a vault in memory and returns the recovery file.
    PrepareVault {
        name: String,
        device_name: String,
        password: Text,
    },
    /// Opens a vault with only its recovery file and the connected mailbox.
    PrepareRestore {
        file: Bytes,
        device_name: String,
        password: Text,
        /// The user was told that part of the vault is missing, and wants the
        /// rest: there may be no computer left that could complete it.
        partial: bool,
    },
    /// Only on a computer that was removed: deletes its old vault, so that it can
    /// make or join one again.
    StartOver,
    /// Deletes the vault from this computer, locked or not, and nothing
    /// anywhere else. For a forgotten password without a recovery file, or a
    /// computer that is given away. `vault` guards against a stale window.
    RemoveVaultHere {
        vault: VaultId,
    },
    /// The user has saved the file (or confirmed the restore).
    CommitSetup,
    CancelSetup,

    // -- vaults on this computer
    /// Makes this the vault that every client sees. Locks the one before first;
    /// the answer comes only once that one has dropped its keys. `None` is a
    /// place for a new vault: create, join and restore work there.
    SelectVault {
        vault: Option<VaultId>,
    },

    // -- lock
    /// `vault` has to be the selected one, or the answer is `NotFound`: a
    /// password typed for one vault is never tried on another.
    Unlock {
        vault: VaultId,
        password: Text,
    },
    Lock,
    ChangePassword {
        current: Text,
        new: Text,
    },
    /// Forgot the password: the recovery file opens this computer's slot.
    ResetPassword {
        file: Bytes,
        new: Text,
    },

    // -- items
    List,
    /// Every icon the rows of `List` name.
    Icons,
    Item {
        item: ItemId,
    },
    /// One secret. `version` 0 is the current value, higher ones are history.
    Reveal {
        item: ItemId,
        field: String,
        version: u32,
    },
    Save {
        item: Option<ItemId>,
        fields: BTreeMap<String, Input>,
    },
    Trash {
        items: Vec<ItemId>,
    },
    Restore {
        items: Vec<ItemId>,
    },
    Purge {
        items: Vec<ItemId>,
    },
    /// Settles "Two versions" or restores an older value.
    UseVersion {
        item: ItemId,
        field: String,
        version: u32,
    },
    /// Joins two logins for the same account; `from` goes to the trash.
    Merge {
        into: ItemId,
        from: ItemId,
    },
    /// Moves items to a folder, or out of every folder, as one change.
    MoveItems {
        items: Vec<ItemId>,
        folder: Option<FolderId>,
    },
    SaveFolder {
        folder: Option<FolderId>,
        name: String,
    },
    /// Also moves the folder's items to the trash.
    TrashFolder {
        folder: FolderId,
    },
    RenameVault {
        name: String,
    },
    /// The app put this secret on the clipboard. The daemon clears it after the
    /// configured time, and on lock, if the clipboard still holds it.
    Copied {
        text: Text,
    },
    Generate {
        options: Options,
    },
    Strength {
        password: Text,
        context: Vec<String>,
    },

    // -- computers
    Devices,
    RenameDevice {
        device: PrincipalId,
        name: String,
    },
    RemoveDevice {
        device: PrincipalId,
    },
    /// Makes this computer discoverable for joining for 10 minutes.
    AllowNearby {
        on: bool,
    },
    AnswerJoin {
        session: String,
        allow: bool,
    },

    // -- joining, on a computer without a vault
    /// Starts looking. `mailbox` uses the connected account, else the local network.
    StartJoin {
        device_name: String,
        mailbox: bool,
    },
    /// The other computer shows the same number and Allow was pressed there.
    ConfirmJoin,
    CancelJoin,
    /// After Allow: checks the master password, then writes the vault.
    FinishJoin {
        password: Text,
    },

    // -- recovery file
    /// Would `file` be accepted? Asked before a password is typed: against this
    /// computer's vault, or, when there is none, against the connected mailbox.
    CheckRecoveryFile {
        file: Bytes,
    },
    PrepareRecoveryFile {
        old: Option<Bytes>,
    },
    CommitRecoveryFile,
    CancelRecoveryFile,
    TakeBackControl {
        file: Bytes,
        keep: Vec<PrincipalId>,
        /// Removed computers whose saved data counts again. Refused for a
        /// recovery file that can only remove.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        history: Vec<PrincipalId>,
        password: Text,
    },
    /// Who `TakeBackControl` can `keep` and vouch for in `history`. The
    /// password is needed only on a computer that was removed, whose vault is
    /// closed.
    TakeBackChoices {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<Text>,
    },
    /// The user has seen that "Take back control" was undone.
    DismissTakeBackUndone,

    // -- mailbox
    ConnectMailbox {
        provider: Provider,
    },
    /// The code Dropbox shows when no registered port is free.
    MailboxCode {
        code: Text,
    },
    DisconnectMailbox,
    /// Gives up the sign-in under way, or dismisses a failed one. A connected
    /// account stays.
    CancelSignIn,
    SyncNow,

    // -- settings, browsers
    Settings,
    SetSettings {
        settings: Settings,
    },
    Browsers,
    AnswerBrowser {
        browser: String,
        allow: bool,
    },
    RemoveBrowser {
        browser: String,
    },
    /// Answers `Status.sign_in`. No `item` means no. `browser` is one of its
    /// `browsers`.
    AnswerSignIn {
        id: String,
        item: Option<ItemId>,
        browser: Option<String>,
    },
    /// The latest sign-ins that agents asked for, newest first.
    AgentLog,
    /// Addresses the user answered "Never for this site" for.
    NeverSites,
    /// Offers to save on `origin` again.
    ForgetNeverSite {
        origin: String,
    },

    // -- import and export. The daemon reads and writes the file itself.
    /// A `.voult` export is answered with `NeedsRecoveryFile` until the
    /// recovery file it was made for comes with the request.
    PreviewImport {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recovery: Option<Bytes>,
    },
    CommitImport {
        include_duplicates: bool,
    },
    CancelImport,
    /// Refused with `Code::Exists` if there is a file at `path`, unless
    /// `overwrite`: only after the user confirmed replacing it.
    Export {
        path: String,
        kind: ExportKind,
        password: Text,
        overwrite: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "is", content = "with", rename_all = "snake_case")]
// A few replies a second at most; boxing would only add noise.
#[allow(clippy::large_enum_variant)]
pub enum Reply {
    Done,
    Status(Status),
    /// PDF bytes to save, and the suggested name.
    RecoveryFile {
        file: Bytes,
        name: String,
    },
    List(List),
    /// By origin: 32 x 32 PNGs in base64 (`voult_core::icon`).
    Icons(BTreeMap<String, String>),
    Item(Box<ItemView>),
    Secret(Text),
    Id(ItemId),
    Folder(FolderId),
    Password(Text),
    Strength(Strength),
    Devices(Vec<Device>),
    /// Neither list holds this computer.
    TakeBackChoices {
        members: Vec<Device>,
        removed: Vec<Device>,
    },
    Settings(Settings),
    Browsers(Vec<Browser>),
    AgentLog(Vec<AgentLogEntry>),
    /// Origins, sorted.
    NeverSites(Vec<String>),
    ImportPreview(ImportPreview),
    /// The chosen file is an encrypted export.
    NeedsRecoveryFile,
    /// Address to open in the system browser.
    OpenUrl(String),
}

/// What the user typed for a field.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Clear,
    Text(Text),
    Urls(Vec<String>),
    Sso(Vec<SsoSignIn>),
    Folder(Option<FolderId>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// Every vault on this computer, in the order to show them. All other
    /// fields describe the selected one, `vault_id`.
    pub vaults: Vec<VaultEntry>,
    pub state: VaultState,
    /// Why it is locked. `None` when it is not, and after a start.
    #[serde(default)]
    pub locked_by: Option<LockedBy>,
    /// The selected vault. `None` while a new one is being added.
    pub vault_id: Option<VaultId>,
    /// Also while locked. Then it is the name at the last unlock.
    pub vault_name: Option<String>,
    pub this_device: Option<PrincipalId>,
    /// No recovery file works any more: the user has to make a new one.
    pub recovery_file_lost: bool,
    /// When the current recovery file was made.
    pub recovery_made_ms: Option<u64>,
    pub sync: SyncStatus,
    pub join: Option<JoinPrompt>,
    pub joining: Option<Joining>,
    pub browser: Option<BrowserPrompt>,
    pub sign_in: Option<SignInPrompt>,
    /// Notices not dismissed yet.
    pub notices: Vec<Notice>,
    /// A "Take back control" stopped counting. Kept until
    /// `DismissTakeBackUndone`, also while locked or removed.
    #[serde(default)]
    pub take_back_undone: bool,
}

/// A computer holds at most this many vaults: each keeps its log and a network
/// endpoint in memory.
pub const MAX_VAULTS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultEntry {
    pub id: VaultId,
    pub name: String,
    /// When it came to this computer.
    pub added_ms: u64,
    pub state: VaultState,
    /// Something needs the user: signed out of the mailbox, removed, damaged.
    pub attention: bool,
    /// Unlocked at least once since the daemon started. Before that it has no
    /// network keys, so it does not sync.
    pub opened: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultState {
    None,
    Locked,
    Unlocked,
    /// Another computer removed this one.
    Removed,
    /// Its file cannot be read. It can only be removed from this computer.
    Damaged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockedBy {
    User,
    /// Nobody used the computer for the time in Settings.
    Idle,
    /// The screen was locked or the user switched away.
    Screen,
    Sleep,
    /// Another vault was selected.
    Switched,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatus {
    pub mailbox: Option<Provider>,
    pub state: SyncState,
    pub last_ms: Option<u64>,
    /// Computers connected right now over the local network.
    pub nearby: u32,
    /// Progress of `ConnectMailbox`.
    pub signing_in: Option<SigningIn>,
    /// Until when `AllowNearby` lets other computers find this one.
    pub joinable_until_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SigningIn {
    /// Waiting for the browser.
    Browser,
    /// Dropbox shows a code that has to be pasted: `MailboxCode`.
    Code,
    /// Refused, expired or offline. Cleared by the next `ConnectMailbox`,
    /// `CancelSignIn` or `DisconnectMailbox`.
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    /// No mailbox and no other computer.
    #[default]
    NotBackedUp,
    Synced,
    Syncing,
    /// Trying again by itself; nothing for the user to do.
    Waiting,
    /// The sign-in expired.
    SignInNeeded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Drive,
    Dropbox,
    /// A plain folder. Tests and development only.
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinPrompt {
    pub session: String,
    /// The vault that the other computer would get.
    pub vault_name: String,
    pub device_name: String,
    /// Six digits.
    pub number: String,
    pub expires_ms: u64,
}

/// Progress on the computer that is joining.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Joining {
    Searching,
    /// `confirmed` after `ConfirmJoin`, while the other computer is still sending.
    Compare {
        number: String,
        confirmed: bool,
    },
    /// Allowed; waiting for the master password.
    Password,
    Failed {
        reason: JoinFailure,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinFailure {
    Refused,
    Expired,
    /// The other side's messages did not add up. Possibly tampering.
    Mismatch,
    NoVaultFound,
    /// The other computer sent a vault that this one has already.
    AlreadyHere,
    Offline,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserPrompt {
    pub browser: String,
    /// What the browser calls itself. A claim: nothing checks it.
    pub name: String,
    /// What the daemon saw itself: the executable of the program that started
    /// the browser helper, or of the asking program when it is not the helper.
    #[serde(default)]
    pub program: Option<String>,
}

/// "Sign in to bookstore.example?", asked by an agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInPrompt {
    pub id: String,
    /// The canonical origin, such as `https://bookstore.example`.
    pub site: String,
    /// The program that asks, as the kernel names it: an executable's path.
    pub program: Option<String>,
    /// What the agent calls itself, and why it asks. Claims.
    pub name: Option<String>,
    pub reason: Option<String>,
    /// The logins with a password saved for exactly this site. `None` while the
    /// vault is locked, and for a moment after.
    pub logins: Option<Vec<SignInLogin>>,
    /// Where it can be done: approved browsers that are connected.
    pub browsers: Vec<SignInBrowser>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInLogin {
    pub item: ItemId,
    pub title: String,
    pub username: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInBrowser {
    pub id: String,
    pub name: String,
}

/// A sign-in the user was asked about, kept sealed on this computer only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentLogEntry {
    pub at_ms: u64,
    pub site: String,
    pub program: Option<String>,
    /// Never one that is pending.
    pub result: crate::agent::SignIn,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "notice", rename_all = "snake_case")]
pub enum Notice {
    PasswordChangedElsewhere {
        device_name: String,
    },
    /// By another computer. `at_ms` is that computer's clock.
    RecoveryFileReplaced {
        device_name: String,
        #[serde(default)]
        at_ms: u64,
    },
    DeviceAdded {
        device_name: String,
    },
    RemovedHere,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct List {
    pub items: Vec<ItemRow>,
    pub trash: Vec<ItemRow>,
    pub folders: Vec<FolderRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemRow {
    pub id: ItemId,
    pub kind: ItemType,
    pub title: String,
    pub username: String,
    pub urls: Vec<String>,
    pub folder: Option<FolderId>,
    pub sso: Vec<SsoSignIn>,
    pub has_password: bool,
    pub two_versions: bool,
    pub modified_ms: u64,
    /// The origin whose icon stands for the item, if one is kept.
    pub icon: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderRow {
    pub id: FolderId,
    pub name: String,
    pub count: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemView {
    pub row: ItemRow,
    pub trashed: bool,
    pub created_ms: u64,
    pub has_notes: bool,
    /// Per field, newest first; index 0 is current. No values, only when and where.
    pub history: BTreeMap<String, Vec<Version>>,
    /// Versions of the password that disagree with the current one.
    pub password_rivals: Vec<u32>,
    /// Another item with the same address and username.
    pub duplicate_of: Option<ItemId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub created_ms: u64,
    pub device_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: PrincipalId,
    pub name: String,
    pub this: bool,
    /// When it joined the vault.
    pub added_ms: u64,
    /// Newest frame seen from it. Shown as "Last synced 3 days ago".
    pub last_seen_ms: Option<u64>,
    pub nearby: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `None` is "never". Otherwise 1 to 240.
    pub idle_minutes: Option<u32>,
    pub sync_nearby: bool,
    pub clear_clipboard_seconds: u32,
    /// Agents may ask for sign-ins.
    pub agents: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            idle_minutes: Some(15),
            sync_nearby: true,
            clear_clipboard_seconds: 30,
            agents: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Browser {
    pub id: String,
    pub name: String,
    pub approved_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImportPreview {
    pub source: Source,
    pub logins: u32,
    pub notes: u32,
    pub duplicates: u32,
    pub skipped: Vec<(u32, SkipReason)>,
    pub unsupported: BTreeMap<Unsupported, u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportKind {
    /// Encrypted `.voult`, opened with the recovery file.
    Voult,
    /// Plain text. The app warns first.
    Csv,
}
