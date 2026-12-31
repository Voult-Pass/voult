//! The unlocked vault: everything that needs keys, still without I/O.
//!
//! Methods that write return the new frames. The caller must store them before
//! telling anyone the change succeeded, and reload from storage if that fails.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::crypto::{
    CryptoError, DeviceKeys, DevicePubs, EpochKey, KEM_PUB, PasswordRecord, Principal, Public,
    RecoveryKeys, RecoverySecret, SealedEpochKey,
};
use crate::fold::{Opened, State};
use crate::frame::{Frame, FrameError, FrameKind, Header, MAX_FRAME, MAX_PARENTS, VERSION};
use crate::graph::{Graph, Insert, Reject};
use crate::ids::{EpochId, FolderId, FrameHash, PrincipalId, VaultId};
use crate::items::{DEFAULT_FOLDER_NAME, DEFAULT_VAULT_NAME, normalize_name};
use crate::member::{Cosign, MAX_KEEP, MemberOp, Membership, ResetMember};
use crate::ops::{self, Op, Value};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VaultError {
    #[error("this computer is not a member of the vault")]
    NotMember,
    #[error("that recovery file belongs to another vault")]
    WrongVault,
    #[error("that recovery file has been replaced by a newer one")]
    RecoveryReplaced,
    #[error("no key for the current data is available on this computer")]
    NoEpochKey,
    #[error("one change is too large to save")]
    TooLarge,
    #[error("that computer is not in the vault")]
    UnknownDevice,
    #[error("that computer was removed and cannot come back under the same identity")]
    DeviceRemoved,
    #[error("this file cannot take back control")]
    CannotTakeBack,
    #[error(transparent)]
    Crypto(#[from] CryptoError),
}

impl From<FrameError> for VaultError {
    fn from(error: FrameError) -> Self {
        match error {
            FrameError::Crypto(e) => Self::Crypto(e),
            // Writers build well-formed headers, so size is what is left.
            FrameError::TooLarge | FrameError::Malformed(_) => Self::TooLarge,
        }
    }
}

pub struct Vault {
    graph: Graph,
    device: DeviceKeys,
    epochs: BTreeMap<EpochId, EpochKey>,
    opened: Opened,
    state: State,
}

/// What `receive` did with a batch of frames.
#[derive(Default, Debug)]
pub struct Received {
    pub added: Vec<FrameHash>,
    /// Frames to keep as pending, with the parents they wait for.
    pub waiting: Vec<(Frame, Vec<FrameHash>)>,
    pub rejected: Vec<(FrameHash, Reject)>,
}

/// Inserts frames into a graph in any order. Also used while locked, with no keys.
/// Retries frames whose parents arrive later in the same batch.
pub fn receive_into(graph: &mut Graph, frames: Vec<Frame>) -> Received {
    let mut received = Received::default();
    let mut seen = HashSet::new();
    // Frames blocked on one of their missing parents.
    let mut blocked: HashMap<FrameHash, Vec<Frame>> = HashMap::new();
    for frame in frames {
        if !seen.insert(frame.hash()) {
            continue;
        }
        let mut queue = vec![frame];
        while let Some(frame) = queue.pop() {
            let hash = frame.hash();
            // Another vault's frame is refused even without its parents.
            if frame.header().vault_id == graph.vault_id()
                && let Some(parent) = frame.header().parents.iter().find(|p| !graph.contains(p))
            {
                blocked.entry(*parent).or_default().push(frame);
                continue;
            }
            match graph.insert(frame) {
                Ok(Insert::Added) => {
                    received.added.push(hash);
                    queue.extend(blocked.remove(&hash).unwrap_or_default());
                }
                Ok(Insert::Duplicate | Insert::Missing(_)) => {}
                Err(why) => received.rejected.push((hash, why)),
            }
        }
    }
    received.waiting = blocked
        .into_values()
        .flatten()
        .map(|frame| {
            let parents = &frame.header().parents;
            let missing = parents
                .iter()
                .filter(|p| !graph.contains(p))
                .copied()
                .collect();
            (frame, missing)
        })
        .collect();
    received.waiting.sort_by_key(|(f, _)| f.hash());
    received
}

/// Sealed keys per member frame: half a frame. A log can hold any number of
/// computers that somebody added, so every operation that seals to all of them
/// takes this many and leaves the others to `Share`s ([`Draft::sealing`]).
const SEALED_PER_FRAME: usize = 400;

/// More than a sealed key takes in a frame.
const SEALED_SIZE: usize = 1280;

/// Computers a merging `Reset` brings in with their keys: 650 KB.
const NEW_PER_MERGE: usize = 200;

/// Frames being written. Nothing touches the graph until `commit`, so a failure
/// on the way leaves the vault as it was.
struct Draft {
    vault_id: VaultId,
    /// What the next frame builds on, with each parent's depth.
    parents: Vec<(FrameHash, u64)>,
    now_ms: u64,
    frames: Vec<Frame>,
}

impl Draft {
    /// Builds on every head, so the new frames have seen everything here.
    /// `signer` writes merge frames if there are more heads than one frame takes.
    fn new(graph: &Graph, signer: &impl Principal, now_ms: u64) -> Result<Self, VaultError> {
        let mut draft = Self::unmerged(graph, signer.id(), now_ms);
        while draft.parents.len() > MAX_PARENTS {
            // An empty `Share` is the one frame that needs no key and says nothing.
            draft.merge(&MemberOp::Share { sealed: Vec::new() }, signer)?;
        }
        Ok(draft)
    }

    /// With every head as a parent, which can be too many for a frame.
    fn unmerged(graph: &Graph, signer: PrincipalId, now_ms: u64) -> Self {
        let mut parents: Vec<(FrameHash, u64)> = graph
            .heads()
            .iter()
            .filter_map(|h| Some((*h, graph.get(h)?.header().depth)))
            .collect();
        parents.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        if parents.len() > MAX_PARENTS {
            graph.cover_members_first(&mut parents, signer);
        }
        Self {
            vault_id: graph.vault_id(),
            parents,
            now_ms,
            frames: Vec::new(),
        }
    }

    /// Writes a frame with `op` that takes the place of the first parents.
    fn merge(&mut self, op: &MemberOp, signer: &impl Principal) -> Result<(), VaultError> {
        let rest = self.parents.split_off(self.parents.len().min(MAX_PARENTS));
        self.member(op, signer)?;
        self.parents.extend(rest);
        Ok(())
    }

    fn header(&self, kind: FrameKind, author: PrincipalId, epoch: Option<EpochId>) -> Header {
        let mut parents: Vec<FrameHash> = self.parents.iter().map(|p| p.0).collect();
        parents.sort_unstable();
        Header {
            version: VERSION,
            vault_id: self.vault_id,
            kind,
            author,
            parents,
            depth: self.next_depth(),
            epoch,
            created_ms: self.now_ms,
        }
    }

    fn next_depth(&self) -> u64 {
        let deepest = self.parents.iter().map(|p| p.1).max().unwrap_or(0);
        deepest.saturating_add(1)
    }

    fn push(&mut self, frame: Frame) {
        self.parents = vec![(frame.hash(), frame.header().depth)];
        self.frames.push(frame);
    }

    fn member(&mut self, op: &MemberOp, signer: &impl Principal) -> Result<(), VaultError> {
        let header = self.header(FrameKind::Member, signer.id(), None);
        self.push(Frame::sign_member(header, &op.encode(), signer)?);
        Ok(())
    }

    /// The operation `op` makes of the first of the `sealed` keys, then `Share`s
    /// with the others. The signer must still be allowed to write after `op`.
    fn sealing(
        &mut self,
        mut sealed: Vec<SealedEpochKey>,
        signer: &impl Principal,
        op: impl FnOnce(Vec<SealedEpochKey>) -> MemberOp,
    ) -> Result<(), VaultError> {
        let rest = sealed.split_off(sealed.len().min(SEALED_PER_FRAME));
        self.member(&op(sealed), signer)?;
        self.shares(&rest, signer)
    }

    /// `Share` frames for keys that did not fit into the operation before them.
    fn shares(
        &mut self,
        sealed: &[SealedEpochKey],
        signer: &impl Principal,
    ) -> Result<(), VaultError> {
        for chunk in sealed.chunks(SEALED_PER_FRAME) {
            let op = MemberOp::Share {
                sealed: chunk.to_vec(),
            };
            self.member(&op, signer)?;
        }
        Ok(())
    }

    /// One data frame.
    fn data(
        &mut self,
        ops: &[Op],
        key: &EpochKey,
        signer: &impl Principal,
    ) -> Result<(), VaultError> {
        let header = self.header(FrameKind::Data, signer.id(), Some(key.id()));
        self.push(Frame::sign_data(header, &ops::encode(ops), key, signer)?);
        Ok(())
    }

    /// Data frames holding `ops` in order, split only between operations.
    fn data_split(
        &mut self,
        ops: &[Op],
        key: &EpochKey,
        signer: &impl Principal,
    ) -> Result<(), VaultError> {
        if ops.is_empty() {
            return Ok(());
        }
        // The first frame has the most parents, hence the least room. Three bytes
        // are kept for the operation count.
        let header = self.header(FrameKind::Data, signer.id(), Some(key.id()));
        let room = Frame::max_plain_len(&Header {
            depth: u64::MAX,
            ..header
        })?
        .saturating_sub(3);
        let (mut start, mut used) = (0, 0);
        for (i, op) in ops.iter().enumerate() {
            // A list of one is a one byte count and the operation.
            let size = ops::encode(std::slice::from_ref(op))
                .len()
                .saturating_sub(1);
            if size > room {
                return Err(VaultError::TooLarge);
            }
            if used + size > room {
                self.data(ops.get(start..i).unwrap_or_default(), key, signer)?;
                (start, used) = (i, 0);
            }
            used += size;
        }
        self.data(ops.get(start..).unwrap_or_default(), key, signer)
    }

    fn commit(self, graph: &mut Graph) -> Result<Vec<Frame>, VaultError> {
        for frame in &self.frames {
            // Callers check what admission checks before drafting, so this does
            // not fail; if it did, the first frame would be the one refused.
            graph
                .insert(frame.clone())
                .map_err(|_| VaultError::NotMember)?;
        }
        Ok(self.frames)
    }
}

fn member_ops<'a>(
    graph: &'a Graph,
    hashes: &'a [FrameHash],
) -> impl Iterator<Item = MemberOp> + 'a {
    hashes
        .iter()
        .filter_map(|h| graph.get(h))
        .filter(|f| f.header().kind == FrameKind::Member)
        .filter_map(|f| MemberOp::decode(f.body()))
}

/// Opens every key in these frames that is sealed to `who`.
fn harvest(
    graph: &Graph,
    hashes: &[FrameHash],
    who: &impl Principal,
    into: &mut BTreeMap<EpochId, EpochKey>,
) {
    let id = who.id();
    for op in member_ops(graph, hashes) {
        for sealed in op.sealed() {
            if sealed.recipient == id
                && !into.contains_key(&sealed.epoch)
                && let Ok(key) = sealed.open(who)
            {
                into.insert(sealed.epoch, key);
            }
        }
    }
}

/// Why this recovery key, which is not usable, is refused.
fn refused_recovery(graph: &Graph, id: PrincipalId) -> VaultError {
    let was_ours = member_ops(graph, graph.ordered()).any(|op| match op {
        MemberOp::Genesis { recovery, .. } | MemberOp::RotateRecovery { recovery, .. } => {
            recovery.id() == id
        }
        _ => false,
    });
    if was_ours {
        VaultError::RecoveryReplaced
    } else {
        VaultError::WrongVault
    }
}

/// Somebody to seal to, and the key to do it with.
type Recipient = (PrincipalId, Public<KEM_PUB>);

fn recipients(members: &BTreeMap<PrincipalId, DevicePubs>) -> Vec<Recipient> {
    let members = members.iter();
    members.map(|(id, m)| (*id, m.kem.clone())).collect()
}

/// The members and the current recovery key.
fn audience(membership: &Membership) -> Vec<Recipient> {
    let mut to = recipients(&membership.members);
    let recovery = membership.current_recovery();
    to.extend(recovery.map(|key| (key.id(), key.kem.clone())));
    to
}

fn current_id(membership: &Membership) -> Option<PrincipalId> {
    membership.current_recovery().map(|key| key.id())
}

/// A fresh epoch key sealed to all of `to`. A computer with an unusable public
/// key is left out, or one bad entry would stop everybody from writing; a bad
/// `recovery` key is an error.
///
/// `own` and `recovery` come first. The operation itself then has them, also if
/// there are too many computers for one frame and only a part of a batch arrives.
fn new_epoch(
    mut to: Vec<Recipient>,
    own: PrincipalId,
    recovery: Option<PrincipalId>,
) -> Result<(EpochKey, Vec<SealedEpochKey>), VaultError> {
    to.sort_by_key(|(id, _)| (*id != own, Some(*id) != recovery));
    let key = EpochKey::random();
    let mut sealed = Vec::with_capacity(to.len());
    for (id, kem) in to {
        match SealedEpochKey::seal(&key, id, &kem) {
            Ok(entry) => sealed.push(entry),
            Err(e) if Some(id) == recovery => return Err(e.into()),
            Err(_) => {}
        }
    }
    Ok((key, sealed))
}

fn seal_all<'a>(
    keys: impl Iterator<Item = &'a EpochKey>,
    to: PrincipalId,
    kem: &Public<KEM_PUB>,
) -> Result<Vec<SealedEpochKey>, VaultError> {
    keys.map(|key| SealedEpochKey::seal(key, to, kem).map_err(Into::into))
        .collect()
}

/// Rule 7: the lowest clean epoch whose key we have.
fn usable_epoch(membership: &Membership, keys: &BTreeMap<EpochId, EpochKey>) -> Option<EpochKey> {
    let mut clean = membership.clean_epochs().into_iter();
    clean.find_map(|epoch| keys.get(&epoch).cloned())
}

/// Writes a `Reset` to `members`, signed by a key in the recovery stack.
/// `history` is what goes into `keep`; `keys` are older epoch keys to hand on.
/// Also returns the key of the epoch the `Reset` makes.
///
/// Nothing is sealed to a recovery key here: which one is current afterwards,
/// if any, shows only once the `Reset` is in the log (the signer may stand on a
/// computer it leaves out). The caller shares with that one in the same batch.
///
/// Fails with `RecoveryReplaced` should the log not make a root line key's
/// `Reset` the base. One that has seen every frame always is, so this is a guard.
///
/// On an error the graph may already hold merge frames: the caller drops it.
fn write_reset(
    graph: &mut Graph,
    recovery: &RecoveryKeys,
    own: PrincipalId,
    members: BTreeMap<PrincipalId, DevicePubs>,
    history: BTreeSet<PrincipalId>,
    keys: &BTreeMap<EpochId, EpochKey>,
    now_ms: u64,
) -> Result<(Vec<Frame>, EpochKey), VaultError> {
    if history.len() > MAX_KEEP {
        return Err(VaultError::TooLarge);
    }
    let signer = recovery.id();
    let is_base = graph.membership().on_root_line(&signer);
    let to = recipients(&members);
    let (key, mut sealed) = new_epoch(to.clone(), own, None)?;

    // Only the current key may merge heads with a `Share`. Any other merges with
    // `Reset`s that keep every member its own view has, so they set nothing
    // aside. The first follows the frames that decide membership, as far as one
    // frame can (`Graph::cover_members_first`).
    let mut draft = if current_id(graph.membership()) == Some(signer) {
        Draft::new(graph, recovery, now_ms)?
    } else {
        let mut draft = Draft::unmerged(graph, signer, now_ms);
        while draft.parents.len() > MAX_PARENTS {
            let parents = draft.parents.iter().take(MAX_PARENTS);
            let parents: Vec<FrameHash> = parents.map(|p| p.0).collect();
            let seen = graph.members_seen_by(&parents);
            // Whoever stays is brought along even where this frame has not seen
            // it join, so that it is never out while the batch is half received.
            // Only a root line key can do that; the last `Reset` lists them all.
            let unseen = members
                .iter()
                .filter(|(id, _)| is_base && !seen.contains(id));
            let unseen = unseen.map(|(_, device)| ResetMember::New(device.clone()));
            let merge = MemberOp::Reset {
                members: (unseen.take(NEW_PER_MERGE))
                    .chain(seen.iter().copied().map(ResetMember::Known))
                    .collect(),
                keep: Vec::new(),
                epoch: key.id(),
                sealed: Vec::new(),
            };
            draft.merge(&merge, recovery)?;
            // The next one's view contains this frame, so it has to be there.
            if let Some(frame) = draft.frames.last() {
                let refused = |_| VaultError::CannotTakeBack;
                graph.insert(frame.clone()).map_err(refused)?;
            }
        }
        draft
    };

    // The last `Reset` follows every frame, so its own view is this.
    let membership = graph.membership();
    let mut listed = Vec::with_capacity(members.len());
    for (id, device) in members {
        listed.push(if membership.is_member(&id) {
            ResetMember::Known(id)
        } else if is_base {
            ResetMember::New(device)
        } else {
            // Said, rather than leaving out somebody the user chose.
            return Err(VaultError::CannotTakeBack);
        });
    }
    let mut reset = MemberOp::Reset {
        members: listed,
        keep: history.into_iter().collect(),
        epoch: key.id(),
        sealed: Vec::new(),
    };
    // Keys that do not fit are left to the caller's sharing: after the `Reset`
    // the signer may not be allowed to write a `Share`. A few KB are for the
    // header and the signature.
    let room = MAX_FRAME.saturating_sub(reset.encode().len() + 8192) / SEALED_SIZE;
    let room = room.min(SEALED_PER_FRAME);
    // Older keys for whoever may lack them: a new computer.
    'full: for (epoch, old) in keys {
        let has = membership.recipients.get(epoch);
        for (who, kem) in &to {
            if sealed.len() >= room {
                break 'full;
            }
            if !has.is_some_and(|has| has.contains(who))
                && let Ok(entry) = SealedEpochKey::seal(old, *who, kem)
            {
                sealed.push(entry);
            }
        }
    }
    sealed.truncate(room);
    if let MemberOp::Reset { sealed: slot, .. } = &mut reset {
        *slot = sealed;
    }
    draft.member(&reset, recovery)?;
    let hash = draft.frames.last().map(Frame::hash);
    let frames = draft.commit(graph)?;
    if is_base && graph.membership().base != hash {
        return Err(VaultError::RecoveryReplaced);
    }
    Ok((frames, key))
}

/// Writes the recovery file's `Add` of `device`, with every key in `keys`.
fn write_add(
    graph: &mut Graph,
    recovery: &RecoveryKeys,
    device: DevicePubs,
    keys: &BTreeMap<EpochId, EpochKey>,
    now_ms: u64,
) -> Result<Vec<Frame>, VaultError> {
    let sealed = seal_all(keys.values(), device.id(), &device.kem)?;
    let mut draft = Draft::new(graph, recovery, now_ms)?;
    draft.sealing(sealed, recovery, |sealed| MemberOp::Add { device, sealed })?;
    draft.commit(graph)
}

fn device_name_op(id: PrincipalId, name: &str) -> Op {
    let name = normalize_name(name).unwrap_or_else(|| "Computer".to_owned());
    Op::VaultSet {
        key: format!("device/{id}"),
        value: Value::Text(name),
    }
}

impl Vault {
    /// A new vault: genesis, then one data frame with `PasswordSet`, the vault
    /// name, this computer's name and the default folder.
    pub fn create(
        name: &str,
        device_name: &str,
        password: PasswordRecord,
        recovery: &RecoverySecret,
        device: DeviceKeys,
        now_ms: u64,
    ) -> Result<(Self, Vec<Frame>), VaultError> {
        let recovery = recovery.keys();
        let pubs = device.pubs();
        let key = EpochKey::random();
        let op = MemberOp::Genesis {
            recovery: recovery.pubs(),
            first_device: pubs.clone(),
            epoch: key.id(),
            sealed: vec![
                SealedEpochKey::seal(&key, pubs.id(), &pubs.kem)?,
                SealedEpochKey::seal(&key, recovery.id(), &recovery.kem_pub())?,
            ],
        };
        let header = Header {
            version: VERSION,
            vault_id: VaultId::ZERO,
            kind: FrameKind::Member,
            author: recovery.id(),
            parents: Vec::new(),
            depth: 0,
            epoch: None,
            created_ms: now_ms,
        };
        let genesis = Frame::sign_member(header, &op.encode(), &recovery)?;
        let graph = Graph::new(genesis.clone()).map_err(|_| VaultError::NotMember)?;

        let mut vault = Self::open(graph, device);
        let name = normalize_name(name).unwrap_or_else(|| DEFAULT_VAULT_NAME.to_owned());
        let data = vault.apply(
            vec![
                Op::PasswordSet(password),
                Op::VaultSet {
                    key: "name".to_owned(),
                    value: Value::Text(name),
                },
                device_name_op(pubs.id(), device_name),
                Op::FolderSet {
                    folder: FolderId::random(),
                    name: DEFAULT_FOLDER_NAME.to_owned(),
                },
            ],
            now_ms,
        )?;
        let mut frames = vec![genesis];
        frames.extend(data);
        Ok((vault, frames))
    }

    /// Opens every epoch key sealed to this computer, decrypts and folds.
    pub fn open(graph: Graph, device: DeviceKeys) -> Self {
        let mut epochs = BTreeMap::new();
        harvest(&graph, graph.ordered(), &device, &mut epochs);
        let mut opened = Opened::default();
        opened.update(&graph, &epochs);
        let state = State::fold(&graph, &opened);
        Self {
            graph,
            device,
            epochs,
            opened,
            state,
        }
    }

    /// Drops all keys and plaintext, keeping the graph for sync while locked.
    pub fn lock(self) -> Graph {
        self.graph
    }

    pub fn id(&self) -> VaultId {
        self.graph.vault_id()
    }
    pub fn graph(&self) -> &Graph {
        &self.graph
    }
    pub fn state(&self) -> &State {
        &self.state
    }
    pub fn device(&self) -> &DeviceKeys {
        &self.device
    }
    /// Data frames that count but cannot be read yet (waiting for a `Share`).
    pub fn unreadable(&self) -> usize {
        let waiting = self.opened.unreadable.keys();
        waiting.filter(|hash| self.graph.counts(hash)).count()
    }

    /// Picks up keys in the new frames, decrypts and folds.
    fn refresh(&mut self, added: &[FrameHash]) {
        harvest(&self.graph, added, &self.device, &mut self.epochs);
        self.opened.update(&self.graph, &self.epochs);
        self.state = State::fold(&self.graph, &self.opened);
    }

    /// Stores drafted frames and the new epoch key they introduced.
    fn commit(
        &mut self,
        draft: Draft,
        new_key: Option<EpochKey>,
    ) -> Result<Vec<Frame>, VaultError> {
        let frames = draft.commit(&mut self.graph)?;
        if let Some(key) = new_key {
            self.epochs.insert(key.id(), key);
        }
        let added: Vec<FrameHash> = frames.iter().map(Frame::hash).collect();
        self.refresh(&added);
        Ok(frames)
    }

    /// This computer's id, if it is still a member.
    fn member_id(&self) -> Result<PrincipalId, VaultError> {
        let id = self.device.id();
        let is_member = self.graph.membership().is_member(&id);
        is_member.then_some(id).ok_or(VaultError::NotMember)
    }

    /// Writes one or more data frames holding `ops` in order. Operations that must
    /// stay together (one folder deletion) are passed in one call and stay in one
    /// frame when they fit. Creates a clean epoch first when none is usable.
    pub fn apply(&mut self, ops: Vec<Op>, now_ms: u64) -> Result<Vec<Frame>, VaultError> {
        let own = self.member_id()?;
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        let mut draft = Draft::new(&self.graph, &self.device, now_ms)?;
        let membership = self.graph.membership();
        let mut created = None;
        let key = match usable_epoch(membership, &self.epochs) {
            Some(key) => key,
            None => {
                let recovery = current_id(membership);
                let (key, sealed) = new_epoch(audience(membership), own, recovery)?;
                let epoch = key.id();
                draft.sealing(sealed, &self.device, |sealed| MemberOp::Epoch {
                    epoch,
                    sealed,
                })?;
                created = Some(key.clone());
                key
            }
        };
        draft.data_split(&ops, &key, &self.device)?;
        self.commit(draft, created)
    }

    /// Adds received frames, picks up new epoch keys and refolds.
    pub fn receive(&mut self, frames: Vec<Frame>) -> Received {
        let received = receive_into(&mut self.graph, frames);
        if !received.added.is_empty() {
            self.refresh(&received.added);
        }
        received
    }

    /// Hands out epoch keys that current computers or the recovery file lack.
    /// Empty when there is nothing to do.
    pub fn share_missing(&mut self, now_ms: u64) -> Result<Vec<Frame>, VaultError> {
        if self.member_id().is_err() {
            return Ok(Vec::new());
        }
        let membership = self.graph.membership();
        let to: BTreeMap<PrincipalId, Public<KEM_PUB>> = audience(membership).into_iter().collect();
        let sealed: Vec<SealedEpochKey> = membership
            .missing_shares()
            .into_iter()
            .filter_map(|(epoch, who)| {
                let key = self.epochs.get(&epoch)?;
                SealedEpochKey::seal(key, who, to.get(&who)?).ok()
            })
            .collect();
        if sealed.is_empty() {
            return Ok(Vec::new());
        }
        let mut draft = Draft::new(&self.graph, &self.device, now_ms)?;
        draft.shares(&sealed, &self.device)?;
        self.commit(draft, None)
    }

    /// `Add` for a new computer, then a data frame with its name.
    pub fn add_device(
        &mut self,
        pubs: DevicePubs,
        name: &str,
        now_ms: u64,
    ) -> Result<Vec<Frame>, VaultError> {
        let own = self.member_id()?;
        let (id, kem) = (pubs.id(), pubs.kem.clone());
        let membership = self.graph.membership();
        if membership.removed.contains(&id) {
            return Err(VaultError::DeviceRemoved);
        }
        let sealed = seal_all(self.epochs.values(), id, &kem)?;
        let mut draft = Draft::new(&self.graph, &self.device, now_ms)?;
        draft.sealing(sealed, &self.device, |sealed| MemberOp::Add {
            device: pubs,
            sealed,
        })?;

        // A clean epoch stays clean when its holders gain a member.
        let mut created = None;
        let key = match usable_epoch(membership, &self.epochs) {
            Some(key) => key,
            None => {
                let mut to = audience(membership);
                to.push((id, kem));
                let (key, sealed) = new_epoch(to, own, current_id(membership))?;
                let epoch = key.id();
                draft.sealing(sealed, &self.device, |sealed| MemberOp::Epoch {
                    epoch,
                    sealed,
                })?;
                created = Some(key.clone());
                key
            }
        };
        draft.data(&[device_name_op(id, name)], &key, &self.device)?;
        self.commit(draft, created)
    }

    pub fn remove_device(
        &mut self,
        id: PrincipalId,
        now_ms: u64,
    ) -> Result<Vec<Frame>, VaultError> {
        let own = self.member_id()?;
        let membership = self.graph.membership();
        if !membership.is_member(&id) {
            return Err(VaultError::UnknownDevice);
        }
        let mut to = audience(membership);
        to.retain(|(who, _)| *who != id);
        let (key, mut sealed) = new_epoch(to, own, current_id(membership))?;
        if id == own {
            // It may write nothing after its own removal. Those left out get the
            // key from one that has it, or make a new epoch.
            sealed.truncate(SEALED_PER_FRAME);
        }
        let mut draft = Draft::new(&self.graph, &self.device, now_ms)?;
        let epoch = key.id();
        draft.sealing(sealed, &self.device, |sealed| MemberOp::Remove {
            device: id,
            epoch,
            sealed,
        })?;
        // Removing itself, this computer keeps no key to what comes after.
        self.commit(draft, (id != own).then_some(key))
    }

    /// Replaces the recovery file. With `old`, the old file is retired fully.
    pub fn rotate_recovery(
        &mut self,
        new: &RecoverySecret,
        old: Option<&RecoverySecret>,
        now_ms: u64,
    ) -> Result<Vec<Frame>, VaultError> {
        self.member_id()?;
        let new = new.keys();
        let new_id = new.id();
        let membership = self.graph.membership();
        // A key is named once: a rotation to one that was is not admitted.
        if membership.named.contains(&new_id) {
            return Err(VaultError::RecoveryReplaced);
        }
        let old = match old {
            Some(old) => {
                let old = old.keys();
                if !membership.recovery.iter().any(|k| k.id() == old.id()) {
                    return Err(refused_recovery(&self.graph, old.id()));
                }
                Some(old)
            }
            None => None,
        };
        let author = self.device.id();
        let mut to = recipients(&membership.members);
        to.push((new_id, new.kem_pub()));
        let (key, mut sealed) = new_epoch(to, author, Some(new_id))?;
        // The new file must read everything saved before it, too.
        sealed.extend(seal_all(self.epochs.values(), new_id, &new.kem_pub())?);

        let mut draft = Draft::new(&self.graph, &self.device, now_ms)?;
        // The co-signature covers the position of the frame that carries it.
        let cosign = old.map(|old| {
            let at = draft.header(FrameKind::Member, author, None);
            Cosign::sign(at.vault_id, &old, new_id, author, &at.parents)
        });
        let epoch = key.id();
        draft.sealing(sealed, &self.device, |sealed| MemberOp::RotateRecovery {
            recovery: new.pubs(),
            epoch,
            sealed,
            cosign,
        })?;
        self.commit(draft, Some(key))
    }

    /// Lost every computer: the recovery file signs `Add` for this new computer.
    /// Fails with `RecoveryReplaced` when the file is no longer current.
    pub fn recover(
        mut graph: Graph,
        recovery: &RecoverySecret,
        device: DeviceKeys,
        device_name: &str,
        now_ms: u64,
    ) -> Result<(Self, Vec<Frame>), VaultError> {
        let recovery = recovery.keys();
        let membership = graph.membership();
        if current_id(membership) != Some(recovery.id()) {
            return Err(refused_recovery(&graph, recovery.id()));
        }
        let pubs = device.pubs();
        let id = pubs.id();
        if membership.removed.contains(&id) {
            return Err(VaultError::DeviceRemoved);
        }
        let mut keys = BTreeMap::new();
        harvest(&graph, graph.ordered(), &recovery, &mut keys);

        let mut frames = write_add(&mut graph, &recovery, pubs, &keys, now_ms)?;

        // The current key stands for whatever has seen every frame, so the `Add`
        // takes; this only guards against a membership rule that says otherwise.
        let membership = graph.membership();
        if !membership.is_member(&id) {
            return Err(VaultError::RecoveryReplaced);
        }
        let mut draft = Draft::new(&graph, &device, now_ms)?;
        let key = match usable_epoch(membership, &keys) {
            Some(key) => key,
            None => {
                let recovery = current_id(membership);
                let (key, sealed) = new_epoch(audience(membership), id, recovery)?;
                let epoch = key.id();
                draft.sealing(sealed, &device, |sealed| MemberOp::Epoch { epoch, sealed })?;
                key
            }
        };
        draft.data(&[device_name_op(id, device_name)], &key, &device)?;
        frames.extend(draft.commit(&mut graph)?);
        Ok((Self::open(graph, device), frames))
    }

    /// "Take back control": the recovery file signs `Reset` with this computer and
    /// `stay` as the only members. `known` are epoch keys this computer already
    /// has, needed when the file is an older one. `device` must be a new identity
    /// if this computer was removed.
    ///
    /// The saved data of those that stay counts, and that of `history`: this
    /// computer's old identity, and removed computers the user names.
    ///
    /// A file off the root line can only remove: `history` has no effect, its
    /// `Reset` lists computers that are members now, and a removed computer gets
    /// back in by an `Add`, which needs the file to be current. Fails with
    /// `CannotTakeBack` when that does not work.
    #[allow(clippy::too_many_arguments)]
    pub fn take_back_control(
        mut graph: Graph,
        recovery: &RecoverySecret,
        known: BTreeMap<EpochId, EpochKey>,
        device: DeviceKeys,
        device_name: &str,
        stay: &[PrincipalId],
        history: &[PrincipalId],
        now_ms: u64,
    ) -> Result<(Self, Vec<Frame>), VaultError> {
        let recovery = recovery.keys();
        let signer = recovery.id();
        let membership = graph.membership();
        if !membership.recovery.iter().any(|k| k.id() == signer) {
            return Err(refused_recovery(&graph, signer));
        }
        let pubs = device.pubs();
        let id = pubs.id();
        if membership.removed.contains(&id) {
            return Err(VaultError::DeviceRemoved);
        }
        let root = membership.on_root_line(&signer);
        let mut members = BTreeMap::new();
        if root || membership.is_member(&id) {
            members.insert(id, pubs.clone());
        }
        for who in stay {
            if *who != id {
                let device = membership.members.get(who);
                let device = device.ok_or(VaultError::UnknownDevice)?;
                members.insert(*who, device.clone());
            }
        }
        // A `Reset` lists somebody.
        if members.is_empty() {
            return Err(VaultError::CannotTakeBack);
        }
        let history = if root {
            members.keys().chain(history).copied().collect()
        } else {
            BTreeSet::new()
        };

        let mut keys = known;
        harvest(&graph, graph.ordered(), &recovery, &mut keys);
        harvest(&graph, graph.ordered(), &device, &mut keys);

        let (mut frames, key) =
            write_reset(&mut graph, &recovery, id, members, history, &keys, now_ms)?;
        keys.insert(key.id(), key);
        let membership = graph.membership();
        if !membership.is_member(&id) {
            if current_id(membership) != Some(signer) {
                return Err(VaultError::CannotTakeBack);
            }
            frames.extend(write_add(&mut graph, &recovery, pubs, &keys, now_ms)?);
            if !graph.membership().is_member(&id) {
                return Err(VaultError::CannotTakeBack);
            }
        }
        let mut vault = Self::open(graph, device);
        vault.keep_keys(keys.into_values());
        // A file that stood on a computer the `Reset` leaves out signs it and then
        // stops being current (`Membership::recovery_lost`). It made the epoch of
        // the `Reset`, which is then not clean, so `apply` starts a new one.
        // Every key, for the recovery key that is current now; before any data, so
        // that a partly received batch holds nothing the file cannot read.
        frames.extend(vault.share_missing(now_ms)?);
        frames.extend(vault.apply(vec![device_name_op(id, device_name)], now_ms)?);
        Ok((vault, frames))
    }

    /// What a computer that is out may still export (DESIGN 4.8): the fold of
    /// the frames it last `shown`ed as a member, plus, as marked copies, what
    /// only the fold of everything `noted` has. Read only; nothing written
    /// depends on it.
    pub fn salvage(&self, noted: &HashSet<FrameHash>, shown: &HashSet<FrameHash>) -> State {
        let fold = |set: &HashSet<FrameHash>| {
            State::fold_only(&self.graph, &self.opened, |hash| set.contains(hash))
        };
        fold(shown).with_copies_from(fold(noted))
    }

    /// Adds keys known from elsewhere that no frame seals to this computer.
    fn keep_keys(&mut self, keys: impl IntoIterator<Item = EpochKey>) {
        for key in keys {
            self.epochs.entry(key.id()).or_insert(key);
        }
        self.refresh(&[]);
    }

    /// The epoch keys this computer holds, for `take_back_control`.
    pub fn epoch_keys(&self) -> &BTreeMap<EpochId, EpochKey> {
        &self.epochs
    }
}

#[cfg(test)]
#[path = "vault_tests.rs"]
mod tests;
