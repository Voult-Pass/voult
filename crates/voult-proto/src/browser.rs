//! Messages for the browser extension (plan 10.2). The host passes them through.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use voult_core::generator::Options;
use voult_core::items::{SsoProvider, SsoSignIn};
use voult_core::matching::Rank;
use voult_core::{ItemId, VaultId};

use crate::Text;
use crate::app::FolderRow;

/// Results of `Search` per page, so a reply stays under Chrome's 1 MB limit.
pub const PAGE: usize = 100;

/// Everything except `Connect` answers `NeedsApproval` until the user has approved
/// this browser, and `Locked` while locked unless noted.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    /// First message on every connection. `secret` is random and belongs to one
    /// browser profile; the daemon stores only its hash. An unknown secret asks
    /// the user "Allow Chrome to use Voult?".
    Connect {
        secret: Text,
        browser: String,
    },
    /// Allowed in any state.
    State,
    /// Opens the unlock window; answers when unlocked or dismissed.
    RequestUnlock,
    /// Selects another vault, which locks this one, and then does what
    /// `RequestUnlock` does.
    SwitchVault {
        vault: VaultId,
    },
    LoginsFor {
        origin: String,
    },
    Fill {
        item: ItemId,
        origin: String,
    },
    LinkOrigin {
        item: ItemId,
        origin: String,
    },
    Search {
        text: String,
        page: u32,
    },
    Reveal {
        item: ItemId,
        field: String,
    },
    /// What to offer after a sign-in: save, update, or nothing.
    CheckLogin {
        origin: String,
        username: String,
        password: Text,
    },
    Save {
        origin: String,
        username: String,
        password: Text,
        title: Option<String>,
        folder: Option<String>,
    },
    Update {
        item: ItemId,
        origin: String,
        password: Text,
    },
    /// What to offer after "Continue with X".
    CheckSso {
        origin: String,
        provider: SsoProvider,
    },
    SaveSso {
        origin: String,
        provider: SsoProvider,
        account: String,
        folder: Option<String>,
    },
    /// Never offer to save on this site.
    Never {
        origin: String,
    },
    /// Sites of saved logins that have no icon yet.
    MissingIcons,
    /// Icons from the browser's own cache, by origin: 32 x 32 PNGs in base64
    /// (`voult_core::icon`), at most `PAGE`. Ones that are not needed or not
    /// usable are left out silently.
    SaveIcons {
        icons: BTreeMap<String, String>,
    },
    /// The icons of at most `PAGE` origins.
    Icons {
        origins: Vec<String>,
    },
    Folders,
    Generate {
        options: Options,
        /// The only symbols the site takes (`generator::generate_from`).
        #[serde(default)]
        symbols: Option<String>,
    },
    /// Whether a login typed on `origin` may be offered on `page`: the same
    /// origin or registrable domain. Reads no items, so needs no unlock.
    SameSite {
        origin: String,
        page: String,
    },
    /// See `app::Request::Copied`.
    Copied {
        text: Text,
    },
    OpenApp,
    Lock,
    /// After `Event::SignInWaiting`: the sign-in this browser was chosen for.
    /// Given once; any other time, and to any other browser, `None`.
    SignInTask,
    /// The login the user chose, for the page Voult's own window is on now.
    /// `password`: with the password, which is given once. Without it, for a
    /// page that asks only for the name, it is empty.
    SignInStep {
        id: String,
        origin: String,
        password: bool,
    },
    SignInReport {
        id: String,
        state: SignInState,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInState {
    Working,
    PersonNeeded,
    SignedIn,
    NoForm,
    Controlled,
    /// Refused by the site, closed by the user, or given up.
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInTask {
    pub id: String,
    /// The page with the form.
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "is", content = "with", rename_all = "snake_case")]
pub enum Reply {
    Done,
    State {
        state: State,
        clear_clipboard_seconds: u32,
        /// Both are empty until this browser is approved: before that it learns
        /// neither how many vaults there are nor their names.
        vaults: Vec<VaultName>,
        /// `None` also while a new vault is being added in the app.
        selected: Option<VaultId>,
        /// A program controls the whole browser, so it gets nothing but this,
        /// `RequestUnlock`, `SwitchVault`, `Lock` and `OpenApp`.
        controlled: bool,
    },
    Logins(Vec<Login>),
    Credentials {
        username: String,
        password: Text,
    },
    Search {
        items: Vec<Login>,
        more: bool,
    },
    Secret(Text),
    SaveOffer(SaveOffer),
    SsoOffer {
        offer: bool,
        accounts: Vec<String>,
    },
    Folders {
        folders: Vec<FolderRow>,
        default: Option<String>,
    },
    Id(ItemId),
    Origins(Vec<String>),
    SameSite(bool),
    /// By origin; those without one are left out.
    Icons(BTreeMap<String, String>),
    SignInTask(Option<SignInTask>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    NeedsApproval,
    NoVault,
    /// Another computer removed this one.
    Removed,
    Locked,
    Unlocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultName {
    pub id: VaultId,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Login {
    pub item: ItemId,
    pub title: String,
    pub username: String,
    /// Only in `LoginsFor`.
    pub rank: Option<Rank>,
    /// The saved address to show, next to the page's own for `related`.
    pub address: String,
    pub has_password: bool,
    pub sso: Vec<SsoSignIn>,
    /// The origin to ask `Icons` for; `None` when no icon is kept.
    pub icon: Option<String>,
    pub folder: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "offer", rename_all = "snake_case")]
pub enum SaveOffer {
    Nothing,
    Save,
    Update { item: ItemId, title: String },
}
