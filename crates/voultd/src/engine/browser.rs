//! The browser role (DESIGN section 7). Matching, approval and the lock are
//! checked here on every request: the extension is not trusted to have done it.

use std::collections::{BTreeMap, BTreeSet};

use logger::{Logger, Metadata, VoultContext, VoultLogger};
use voult_core::fold::{Item, State as Folded};
use voult_core::icon;
use voult_core::items::{
    DEFAULT_FOLDER_NAME, FOLDER, PASSWORD, SSO, SsoProvider, SsoSignIn, TITLE, TYPE, URLS,
    USERNAME, find_for_account, normalize_account, sso_accounts, upsert_sso,
};
use voult_core::matching::{Rank, canonical_origin, rank};
use voult_core::ops::{Op, Secret, Value};
use voult_core::{FolderId, ItemId};
use voult_proto::browser::{Login, PAGE, Reply, Request, SaveOffer};
use voult_proto::{Error, Text};

use super::items::{
    MAX_LINE, MAX_PASSWORD, MAX_URLS, folders, icons_of, is_login, new_item, origins,
};
use super::{Engine, invalid, not_found};

const LOG: VoultLogger = Logger::create(VoultContext::Browser);

/// Accounts offered for "Continue with X": a picker, not a roster.
const ACCOUNT_CHOICES: usize = 8;

/// Sites named in one `MissingIcons` answer, which keeps it far below 1 MB.
const MAX_ORIGINS: usize = 1_000;

/// Longest symbol list taken for `Generate`, in characters.
const MAX_SYMBOLS: usize = 128;

/// A page's origin, as the browser named it.
fn page(origin: &str) -> Result<String, Error> {
    origin
        .contains("://")
        .then(|| canonical_origin(origin))
        .flatten()
        .ok_or_else(|| invalid("Voult cannot use this page's address."))
}

/// What the vault setting for an origin that is never asked about starts with.
const NEVER: &str = "never/";

fn never_key(origin: &str) -> String {
    format!("{NEVER}{origin}")
}

fn is_never(state: &Folded, origin: &str) -> bool {
    matches!(state.settings.get(&never_key(origin)), Some(Value::Text(_)))
}

fn login(state: &Folded, id: ItemId, item: &Item, rank: Option<Rank>, address: &str) -> Login {
    Login {
        item: id,
        title: item.text(TITLE).to_owned(),
        username: item.text(USERNAME).to_owned(),
        rank,
        address: address.to_owned(),
        has_password: item.has_password(),
        sso: item.sso().to_vec(),
        icon: state.icon_origin(item),
        folder: state.folder_of(item).map(|f| f.to_string()),
    }
}

/// The saved address to show for a match of this rank.
fn address<'a>(item: &'a Item, origin: &str, wanted: Rank) -> &'a str {
    let urls = item.urls();
    let matched = urls
        .iter()
        .find(|u| rank(std::slice::from_ref(*u), origin) == Some(wanted));
    matched.map_or("", String::as_str)
}

/// Where a new login goes: the folder asked for, `""` for none, else
/// "Personal", else the first, else none.
fn destination(state: &Folded, asked: Option<&str>) -> Option<FolderId> {
    if asked == Some("") {
        return None;
    }
    asked
        .and_then(FolderId::from_hex)
        .filter(|f| state.folders.contains_key(f))
        .or_else(|| default_folder(state))
}

fn default_folder(state: &Folded) -> Option<FolderId> {
    let rows = folders(state);
    let personal = rows.iter().find(|f| f.name == DEFAULT_FOLDER_NAME);
    personal.or_else(|| rows.first()).map(|f| f.id)
}

/// The sites of the saved logins that have no icon yet.
fn without_icon(state: &Folded) -> BTreeSet<String> {
    let logins = state.items.values().filter(|item| is_login(item));
    logins
        .flat_map(|item| origins(item.urls()))
        .filter(|origin| state.icon(origin).is_none())
        .collect()
}

fn site_label(origin: &str) -> &str {
    let host = origin.split_once("://").map_or(origin, |(_, host)| host);
    host.strip_prefix("www.").unwrap_or(host)
}

fn check_login_lengths(username: &str, password: &str) -> Result<(), Error> {
    if username.chars().nth(MAX_LINE).is_some() || password.chars().nth(MAX_PASSWORD).is_some() {
        return Err(invalid("That login is too long to save."));
    }
    Ok(())
}

/// The fields every login saved from a page has.
fn captured(
    state: &Folded,
    origin: &str,
    title: Option<&str>,
    folder: Option<&str>,
) -> [(&'static str, Value); 4] {
    let title = title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| site_label(origin));
    let title: String = title.chars().take(MAX_LINE).collect();
    let folder = destination(state, folder);
    [
        (TYPE, Value::Text("login".to_owned())),
        (TITLE, Value::Text(title)),
        (URLS, Value::UrlList(vec![origin.to_owned()])),
        (
            FOLDER,
            folder.map_or(Value::Empty, |f| Value::Text(f.to_string())),
        ),
    ]
}

impl Engine {
    /// The requests about logins. The hub has checked that the browser is
    /// approved, and answers the rest itself.
    pub(super) fn browser(&mut self, request: Request) -> Result<Reply, Error> {
        use Request as R;
        match request {
            R::Connect { .. }
            | R::State
            | R::RequestUnlock
            | R::SwitchVault { .. }
            | R::OpenApp
            | R::SameSite { .. }
            | R::SignInTask
            | R::SignInStep { .. }
            | R::SignInReport { .. }
            | R::Lock => return Err(invalid("Voult cannot do that here.")),
            R::LoginsFor { origin } => return self.logins_for(&origin),
            R::Fill { item, origin } => return self.fill(item, &origin),
            R::LinkOrigin { item, origin } => self.link_origin(item, &origin)?,
            R::Search { text, page } => return self.search(&text, page),
            R::Reveal { item, field } => {
                if ![PASSWORD, USERNAME, "notes"].contains(&field.as_str()) {
                    return Err(invalid("That field cannot be shown."));
                }
                self.live_login(item)?;
                return Ok(Reply::Secret(self.reveal(item, &field, 0)?));
            }
            R::CheckLogin {
                origin,
                username,
                password,
            } => return self.check_login(&origin, &username, password.expose()),
            R::Save {
                origin,
                username,
                password,
                title,
                folder,
            } => {
                let origin = page(&origin)?;
                let password = password.expose();
                check_login_lengths(&username, password)?;
                if password.is_empty() {
                    return Err(invalid("There is no password to save."));
                }
                let state = self.state()?;
                // A repeated save is the same login, not a second one.
                let same = if normalize_account(&username).is_empty() {
                    // No account to find it by: the unnamed login with this password.
                    let unnamed = |item: &Item| {
                        is_login(item)
                            && normalize_account(item.text(USERNAME)).is_empty()
                            && item.text(PASSWORD) == password
                            && rank(item.urls(), &origin) == Some(Rank::Exact)
                    };
                    let found = state.items.iter().find(|(_, item)| unnamed(item));
                    found.map(|(id, _)| *id)
                } else {
                    find_for_account(state.items.iter(), &origin, &username)
                        .filter(|id| state.items[id].text(PASSWORD) == password)
                };
                if let Some(id) = same {
                    return Ok(Reply::Id(id));
                }
                let title = title.as_deref();
                let mut fields = captured(state, &origin, title, folder.as_deref()).to_vec();
                fields.push((USERNAME, Value::Text(username).or_empty()));
                fields.push((PASSWORD, Value::Secret(Secret::new(password))));
                let (id, ops) = new_item(fields);
                self.apply(ops)?;
                return Ok(Reply::Id(id));
            }
            R::Update {
                item,
                origin,
                password,
            } => return self.update(item, &origin, password.expose()),
            R::CheckSso { origin, provider } => return self.check_sso(&origin, provider),
            R::SaveSso {
                origin,
                provider,
                account,
                folder,
            } => {
                return self.save_sso(&origin, provider, &account, folder.as_deref());
            }
            R::Never { origin } => {
                let origin = page(&origin)?;
                self.set_value(never_key(&origin), "1".to_owned())?;
            }
            R::MissingIcons => {
                let missing = without_icon(self.state()?);
                return Ok(Reply::Origins(
                    missing.into_iter().take(MAX_ORIGINS).collect(),
                ));
            }
            R::SaveIcons { icons } => self.save_icons(icons)?,
            R::Icons { origins } => {
                let origins = origins.into_iter().take(PAGE);
                return Ok(Reply::Icons(icons_of(self.state()?, origins)));
            }
            R::Folders => {
                let state = self.state()?;
                return Ok(Reply::Folders {
                    folders: folders(state),
                    default: default_folder(state).map(|f| f.to_string()),
                });
            }
            R::Generate { options, symbols } => {
                self.open()?;
                if symbols
                    .as_ref()
                    .is_some_and(|s| s.chars().nth(MAX_SYMBOLS).is_some())
                {
                    return Err(invalid("That is too long a list of symbols."));
                }
                let password = match symbols {
                    Some(symbols) => voult_core::generator::generate_from(options, &symbols),
                    None => voult_core::generator::generate(options),
                };
                return Ok(Reply::Secret(Text::new(password.expose())));
            }
            R::Copied { text } => self.copied(text.expose())?,
        }
        Ok(Reply::Done)
    }

    /// The origins of "Never for this site", sorted.
    pub(super) fn never_sites(&mut self) -> Result<Vec<String>, Error> {
        let state = self.state()?;
        Ok(state
            .settings
            .keys()
            .filter_map(|key| key.strip_prefix(NEVER))
            .filter(|origin| is_never(state, origin))
            .map(str::to_owned)
            .collect())
    }

    pub(super) fn forget_never(&mut self, origin: &str) -> Result<(), Error> {
        if !is_never(self.state()?, origin) {
            return Ok(());
        }
        self.apply(vec![Op::VaultSet {
            key: never_key(origin),
            value: Value::Empty,
        }])
    }

    /// Keeps icons the browser had, only for sites of saved logins that have none.
    /// Never replaces one: two computers whose browsers show different icons for
    /// a site would otherwise overwrite each other for ever.
    fn save_icons(&mut self, icons: BTreeMap<String, String>) -> Result<(), Error> {
        if icons.len() > PAGE {
            return Err(invalid("Those are too many icons at once."));
        }
        let missing = without_icon(self.state()?);
        let given = icons.len();
        let ops: Vec<Op> = icons
            .into_iter()
            .filter(|(origin, _)| missing.contains(origin))
            .filter_map(|(origin, png)| icon::set(&origin, png))
            .collect();
        // Nothing new is no change, and must not write an empty one.
        if ops.is_empty() {
            return Ok(());
        }
        LOG.debug(
            format!("keeping {} of {given} site icons", ops.len()),
            Metadata::new(),
        );
        self.apply(ops)
    }

    fn logins_for(&mut self, origin: &str) -> Result<Reply, Error> {
        let state = self.state()?;
        let mut logins: Vec<Login> = state
            .items
            .iter()
            .filter(|(_, item)| is_login(item))
            .filter_map(|(id, item)| {
                let found = rank(item.urls(), origin)?;
                let address = address(item, origin, found);
                Some(login(state, *id, item, Some(found), address))
            })
            .collect();
        logins.sort_by_cached_key(|l| (l.rank, l.title.to_lowercase(), l.item));
        logins.truncate(PAGE);
        Ok(Reply::Logins(logins))
    }

    fn fill(&mut self, id: ItemId, origin: &str) -> Result<Reply, Error> {
        let item = self.live_login(id)?;
        match rank(item.urls(), origin) {
            Some(Rank::Exact) => {}
            Some(Rank::Related) => return Err(invalid("Confirm this site first.")),
            None => return Err(not_found()),
        }
        if !item.has_password() && !item.sso().is_empty() {
            return Err(invalid("This login has no password to fill."));
        }
        Ok(Reply::Credentials {
            username: item.text(USERNAME).to_owned(),
            password: Text::new(item.text(PASSWORD)),
        })
    }

    /// The user's "Use here?": only for a site related to one already saved.
    fn link_origin(&mut self, id: ItemId, origin: &str) -> Result<(), Error> {
        let item = self.live_login(id)?;
        match rank(item.urls(), origin) {
            Some(Rank::Exact) => return Ok(()),
            Some(Rank::Related) => {}
            None => return Err(not_found()),
        }
        let mut urls = item.urls().to_vec();
        if urls.len() >= MAX_URLS {
            return Err(invalid("An item can have at most 50 addresses."));
        }
        urls.push(page(origin)?);
        self.apply(vec![Op::Set {
            item: id,
            field: URLS.to_owned(),
            value: Value::UrlList(urls),
        }])
    }

    fn search(&mut self, text: &str, page: u32) -> Result<Reply, Error> {
        let state = self.state()?;
        let needle = text.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&needle);
        // Whether it was found only by a sign-in method: those come last.
        let found_by = |item: &Item| -> Option<bool> {
            if [item.text(TITLE), item.text(USERNAME)].into_iter().any(has)
                || item.urls().iter().any(|url| has(url))
            {
                return Some(false);
            }
            let methods = item.sso();
            (methods.iter())
                .any(|m| has(m.provider.label()) || has(&m.account))
                .then_some(true)
        };
        let mut found: Vec<(bool, String, ItemId, &Item)> = state
            .items
            .iter()
            .filter(|(_, item)| is_login(item))
            .filter_map(|(id, item)| {
                let title = item.text(TITLE).to_lowercase();
                Some((found_by(item)?, title, *id, item))
            })
            .collect();
        found.sort_by(|a, b| (a.0, &a.1, a.2).cmp(&(b.0, &b.1, b.2)));
        let skip = usize::try_from(page).map_or(usize::MAX, |p| p.saturating_mul(PAGE));
        let more = found.len() > skip.saturating_add(PAGE);
        let items = found
            .into_iter()
            .skip(skip)
            .take(PAGE)
            .map(|(_, _, id, item)| {
                let shown = item.urls().first().map_or("", String::as_str);
                login(state, id, item, None, shown)
            })
            .collect();
        Ok(Reply::Search { items, more })
    }

    fn check_login(
        &mut self,
        origin: &str,
        username: &str,
        password: &str,
    ) -> Result<Reply, Error> {
        let state = self.state()?;
        let nothing = Ok(Reply::SaveOffer(SaveOffer::Nothing));
        let Ok(origin) = page(origin) else {
            return nothing;
        };
        if password.is_empty() || is_never(state, &origin) {
            return nothing;
        }
        // Empty when the page did not ask for it: then every login here counts.
        let account = normalize_account(username);
        let same: Vec<(&ItemId, &Item)> = state
            .items
            .iter()
            .filter(|(_, item)| {
                is_login(item)
                    && (account.is_empty() || normalize_account(item.text(USERNAME)) == account)
                    && rank(item.urls(), &origin) == Some(Rank::Exact)
            })
            .collect();
        let offer = if same.iter().any(|(_, i)| i.text(PASSWORD) == password) {
            SaveOffer::Nothing
        } else if let Some((id, item)) = if account.is_empty() {
            // A step or a change form names nobody: only a single password at
            // this origin says which login it is.
            let mut with = same.iter().filter(|(_, i)| i.has_password());
            with.next().filter(|_| with.next().is_none())
        } else {
            same.first()
        } {
            SaveOffer::Update {
                item: **id,
                title: item.text(TITLE).to_owned(),
            }
        } else {
            SaveOffer::Save
        };
        Ok(Reply::SaveOffer(offer))
    }

    fn update(&mut self, id: ItemId, origin: &str, password: &str) -> Result<Reply, Error> {
        check_login_lengths("", password)?;
        let item = self.live_login(id)?;
        if rank(item.urls(), origin) != Some(Rank::Exact) {
            return Err(not_found());
        }
        if password.is_empty() {
            return Err(invalid("There is no password to save."));
        }
        if item.text(PASSWORD) != password {
            self.apply(vec![Op::Set {
                item: id,
                field: PASSWORD.to_owned(),
                value: Value::Secret(Secret::new(password)),
            }])?;
        }
        Ok(Reply::Id(id))
    }

    fn check_sso(&mut self, origin: &str, provider: SsoProvider) -> Result<Reply, Error> {
        let state = self.state()?;
        let nothing = Ok(Reply::SsoOffer {
            offer: false,
            accounts: Vec::new(),
        });
        let Ok(origin) = page(origin) else {
            return nothing;
        };
        // One method per provider and site is offered; more are added by hand.
        let known = state.items.values().any(|item| {
            !item.trashed
                && rank(item.urls(), &origin) == Some(Rank::Exact)
                && item.sso().iter().any(|s| s.provider == provider)
        });
        if known || is_never(state, &origin) {
            return nothing;
        }
        let mut accounts = sso_accounts(state.items.values(), provider);
        accounts.truncate(ACCOUNT_CHOICES);
        Ok(Reply::SsoOffer {
            offer: true,
            accounts,
        })
    }

    fn save_sso(
        &mut self,
        origin: &str,
        provider: SsoProvider,
        account: &str,
        folder: Option<&str>,
    ) -> Result<Reply, Error> {
        let origin = page(origin)?;
        let account = account.trim();
        if account
            .chars()
            .nth(voult_core::items::MAX_ACCOUNT)
            .is_some()
        {
            return Err(invalid("That account name is too long."));
        }
        let state = self.state()?;
        let has = |item: &Item| {
            item.sso().iter().any(|s| {
                s.provider == provider
                    && normalize_account(&s.account) == normalize_account(account)
            })
        };
        let saved = state.items.iter().find(|(_, item)| {
            is_login(item) && rank(item.urls(), &origin) == Some(Rank::Exact) && has(item)
        });
        if let Some((id, _)) = saved {
            return Ok(Reply::Id(*id));
        }
        let method = SsoSignIn {
            provider,
            account: account.to_owned(),
        };
        // Only a named account can join an existing login: one item, one account.
        let (id, ops) = match find_for_account(state.items.iter(), &origin, account) {
            Some(id) => {
                let sso = upsert_sso(state.items[&id].sso(), method);
                let set = Op::Set {
                    item: id,
                    field: SSO.to_owned(),
                    value: Value::SsoList(sso),
                };
                (id, vec![set])
            }
            None => {
                let mut fields = captured(state, &origin, None, folder).to_vec();
                fields.push((USERNAME, Value::Text(account.to_owned()).or_empty()));
                fields.push((SSO, Value::SsoList(vec![method])));
                new_item(fields)
            }
        };
        self.apply(ops)?;
        Ok(Reply::Id(id))
    }
}

trait OrEmpty {
    fn or_empty(self) -> Value;
}

impl OrEmpty for Value {
    /// An empty text is a cleared field, not a value.
    fn or_empty(self) -> Value {
        match self {
            Value::Text(t) if t.is_empty() => Value::Empty,
            other => other,
        }
    }
}
