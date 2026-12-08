//! Enrollment (ADR-025 §7): how a device joins or creates the synced library.
//!
//! The engine is sans-I/O. The app asks it what to do next ([`Action`]),
//! performs that one action against CloudKit or the Keychain, and feeds the
//! result back ([`Reply`]). Every step runs inside one vault transaction: the
//! engine reads the owner's opt-in and the persisted enrollment, decides,
//! commits the new state through [`Store::commit`], and only then returns the
//! action, so nothing reaches CloudKit or the Keychain that the vault hasn't
//! durably authorized.
//!
//! Rules this module enforces (R-18):
//! - Nothing but checking the account and reading `h` and the Keychain item
//!   happens before the owner opts in on this device.
//! - A library is created only when CloudKit has no `h`, there is no Keychain
//!   item, no pin, and the owner confirmed the kit; the create intent is
//!   durable before the first cloud write, and the create itself is
//!   create-only, so two devices can't both create one.
//! - The Keychain is written only after the create is confirmed, add-only.
//! - A missing key never creates a library; a header that changed in any way
//!   other than `seeding` → `ready` pauses sync.
//! - Replies are accepted only for the one outstanding action of the current
//!   epoch; prompts (showing or asking for the kit) are bound the same way.

use serde_json::{Value, json};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::batch::{Record, ReplaceOutcome, SaveOutcome};
use crate::envelope::{Kind, OpenError, Stage};
use crate::header::{self, Header, Seed};
use crate::keys::{PAYLOAD_LEN, RootKey, random_uuid};
use crate::kit::{KitError, decode_kit, encode_kit};
use crate::{RandomUnavailable, hex, json, unhex};

/// Device-local hash of the iCloud account (§7.1); never leaves the device.
pub fn account_hash(container_id: &str, user_record_name: &str) -> [u8; 32] {
    let mut material = Vec::with_capacity(container_id.len() + 1 + user_record_name.len());
    material.extend_from_slice(container_id.as_bytes());
    material.push(0);
    material.extend_from_slice(user_record_name.as_bytes());
    blake3::derive_key("fond.sync.v1 2026-12-06 device account pin", &material)
}

// ── Persisted state ───────────────────────────────────────────────

/// What a device has accepted about a library (§7.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub account: [u8; 32],
    pub library_id: Uuid,
    pub generation: u32,
    pub genesis: Uuid,
    /// The exact `h` record last accepted, so a key can be checked against it
    /// offline (and the library's creation date read from it).
    pub header: Vec<u8>,
    pub state: header::State,
}

impl Pin {
    pub fn header_hash(&self) -> [u8; 32] {
        header::record_hash(&self.header)
    }
}

/// A library this device is creating (§7.2). The root lives here, inside the
/// encrypted vault, until it is published to the Keychain.
#[derive(Clone, PartialEq, Eq)]
pub struct CreateIntent {
    pub account: [u8; 32],
    pub payload: Zeroizing<[u8; PAYLOAD_LEN]>,
    pub genesis: Uuid,
    pub created_ms: u64,
    pub seeding: Vec<u8>,
    pub kit_confirmed: bool,
    pub create_sent: bool,
    pub key_published: bool,
    /// The exact sealed `ready` header, stored before the conditional save
    /// that replaces `seeding` with it (§7.2), and reused by every retry.
    pub ready: Option<Vec<u8>>,
}

impl std::fmt::Debug for CreateIntent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreateIntent")
            .field("genesis", &self.genesis)
            .field("kit_confirmed", &self.kit_confirmed)
            .field("create_sent", &self.create_sent)
            .field("key_published", &self.key_published)
            .field("ready", &self.ready.is_some())
            .finish_non_exhaustive()
    }
}

/// A library this device is joining (§7.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinIntent {
    pub library_id: Uuid,
    pub header_hash: [u8; 32],
    pub stream: Uuid,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Persisted {
    pub pin: Option<Pin>,
    pub create: Option<CreateIntent>,
    pub join: Option<JoinIntent>,
    /// This device's writer stream, once it is an active member of the
    /// pinned library (its seed or join completed).
    pub active: Option<Uuid>,
}

impl Persisted {
    pub fn is_empty(&self) -> bool {
        self.pin.is_none() && self.create.is_none() && self.join.is_none() && self.active.is_none()
    }

    /// The stream this device writes, while it has one.
    pub fn own_stream(&self) -> Option<Uuid> {
        self.active
            .or_else(|| self.join.as_ref().map(|j| j.stream))
            .or_else(|| self.create.as_ref().map(|c| c.genesis))
    }

    fn account(&self) -> Option<[u8; 32]> {
        self.pin
            .as_ref()
            .map(|p| p.account)
            .or_else(|| self.create.as_ref().map(|c| c.account))
    }

    /// The vault's stored form (JSON; secrets as hex inside the encrypted vault).
    pub fn to_json(&self) -> Zeroizing<String> {
        let state = |s: header::State| match s {
            header::State::Seeding => "seeding",
            header::State::Ready => "ready",
        };
        let mut v = json!({ "v": 1 });
        if let Some(p) = &self.pin {
            v["pin"] = json!({
                "account": hex(&p.account), "library": p.library_id.to_string(),
                "generation": p.generation, "genesis": p.genesis.to_string(),
                "header": hex(&p.header), "state": state(p.state),
            });
        }
        if let Some(c) = &self.create {
            v["create"] = json!({
                "account": hex(&c.account), "payload": PAYLOAD_SLOT,
                "genesis": c.genesis.to_string(), "created": c.created_ms,
                "seeding": hex(&c.seeding), "kit_confirmed": c.kit_confirmed,
                "create_sent": c.create_sent, "key_published": c.key_published,
            });
            if let Some(ready) = &c.ready {
                v["create"]["ready"] = json!(hex(ready));
            }
        }
        if let Some(j) = &self.join {
            v["join"] = json!({
                "library": j.library_id.to_string(), "header": hex(&j.header_hash),
                "stream": j.stream.to_string(),
            });
        }
        if let Some(active) = &self.active {
            v["active"] = json!(active.to_string());
        }
        // The root goes in last, into one zeroized buffer sized up front, so
        // no unwiped copy of it is left behind.
        let text = v.to_string();
        let Some(payload) = self.create.as_ref().map(|c| &c.payload) else {
            return Zeroizing::new(text);
        };
        let slot = format!("\"{PAYLOAD_SLOT}\"");
        let at = text.find(&slot).expect("the slot was written");
        let mut out = Zeroizing::new(String::with_capacity(text.len() + 2 * PAYLOAD_LEN + 2));
        out.push_str(&text[..at]);
        out.push('"');
        for b in payload.iter() {
            out.push(char::from_digit(u32::from(b >> 4), 16).expect("nibble"));
            out.push(char::from_digit(u32::from(b & 15), 16).expect("nibble"));
        }
        out.push('"');
        out.push_str(&text[at + slot.len()..]);
        out
    }

    pub fn from_json(text: &str) -> Option<Self> {
        let mut v: Value = serde_json::from_str(text).ok()?;
        // Move the root's text out of the parsed value so it's wiped on drop.
        let payload_text: Option<Zeroizing<String>> =
            match v.get_mut("create").map(|c| c["payload"].take()) {
                Some(Value::String(s)) => Some(Zeroizing::new(s)),
                Some(_) => return None,
                None => None,
            };
        if v["v"].as_u64() != Some(1) {
            return None;
        }
        let bytes32 = |x: &Value| -> Option<[u8; 32]> { unhex(x.as_str()?)?.try_into().ok() };
        let state = |x: &Value| match x.as_str()? {
            "seeding" => Some(header::State::Seeding),
            "ready" => Some(header::State::Ready),
            _ => None,
        };
        let pin = match v.get("pin") {
            None => None,
            Some(p) => Some(Pin {
                account: bytes32(&p["account"])?,
                library_id: json::uuid(&p["library"])?,
                generation: u32::try_from(p["generation"].as_u64()?).ok()?,
                genesis: json::uuid(&p["genesis"])?,
                header: unhex(p["header"].as_str()?)?,
                state: state(&p["state"])?,
            }),
        };
        let create = match v.get("create") {
            None => None,
            Some(c) => {
                let raw = Zeroizing::new(unhex(payload_text.as_deref()?)?);
                let mut payload = Zeroizing::new([0u8; PAYLOAD_LEN]);
                if raw.len() != PAYLOAD_LEN {
                    return None;
                }
                payload.copy_from_slice(&raw);
                Some(CreateIntent {
                    account: bytes32(&c["account"])?,
                    payload,
                    genesis: json::uuid(&c["genesis"])?,
                    created_ms: c["created"].as_u64()?,
                    seeding: unhex(c["seeding"].as_str()?)?,
                    kit_confirmed: c["kit_confirmed"].as_bool()?,
                    create_sent: c["create_sent"].as_bool()?,
                    key_published: c["key_published"].as_bool()?,
                    ready: match c.get("ready") {
                        None => None,
                        Some(r) => Some(unhex(r.as_str()?)?),
                    },
                })
            }
        };
        let join = match v.get("join") {
            None => None,
            Some(j) => Some(JoinIntent {
                library_id: json::uuid(&j["library"])?,
                header_hash: bytes32(&j["header"])?,
                stream: json::uuid(&j["stream"])?,
            }),
        };
        let active = match v.get("active") {
            None => None,
            Some(a) => Some(json::uuid(a)?),
        };
        Some(Self {
            pin,
            create,
            join,
            active,
        })
    }
}

const PAYLOAD_SLOT: &str = "@@payload@@";

/// Which uploads a session covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The creating device's seed: the seed batches and the head at the seed.
    Seeding,
    /// Local changes committed up to the session's mark.
    Active,
}

/// The next upload of a session, already sealed and persisted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    /// Create-only saves that don't depend on each other: either asset
    /// records, or batches whose assets are all confirmed (§9).
    Save(Vec<Record>),
    /// A conditional replace of this stream's head `D`, after every batch it
    /// covers is confirmed. `current` is the head iCloud is known to hold.
    Head {
        record: Record,
        current: Option<Vec<u8>>,
    },
    /// Everything up to the session's mark is in iCloud. For the seed, the
    /// commitment the `ready` header carries.
    Done { seed: Option<Seed> },
    /// This device's upload history is missing or inconsistent: stop; a
    /// stream is never restarted.
    Diverged,
}

/// How recorded upload results leave the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Continue with the next upload.
    Continue,
    /// Something wasn't saved; try again in a later session.
    Failed,
    /// iCloud holds a different record where this device's own is expected
    /// (a fork or a removed head): stop, never overwrite.
    Diverged,
}

/// A page of the zone's change feed (ADR-025 §4 "Discovery").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchResult {
    Changes {
        /// Changed `E`, `D` (and possibly `H`, `A`) records, opaque.
        records: Vec<Record>,
        /// Names of records the feed reports deleted.
        deleted: Vec<String>,
        /// The change token to resume from.
        token: Vec<u8>,
        /// More changes are waiting.
        more: bool,
    },
    /// The change token is no longer valid: re-enumerate from the start.
    TokenExpired,
    /// Couldn't fetch (network, throttling): try again later.
    Failed,
}

/// What a clean join needs next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinWork {
    /// The genesis chain isn't complete up to the seed: wait for iCloud.
    Waiting,
    /// Download these asset records (by name).
    Assets(Vec<String>),
    /// Everything the join applies is here and verified.
    Ready,
    /// The genesis chain doesn't match the seed commitment, or is invalid.
    Diverged,
    /// Written by a newer fond.
    Unsupported,
}

/// How a join's apply ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinOutcome {
    /// Applied and committed with the enrollment state.
    Joined,
    /// The vault has authored rows of its own: nothing applied.
    Populated,
    Waiting,
    Diverged,
    Unsupported,
}

/// What staging downloaded images found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetsTaken {
    /// Every required image asked for is staged.
    Complete,
    /// A required image is missing or isn't the one referenced: wait.
    Incomplete,
    /// An image was sealed by a newer fond (R-17).
    Unsupported,
}

/// How a page of changes left the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakeOutcome {
    Continue,
    /// An authenticated record of the stream being joined is invalid or forked.
    Diverged,
    /// A record was written by a newer fond (R-17).
    Unsupported,
}

/// The vault, as the engine sees it. `commit` writes the enrollment state
/// and, when given, the owner's opt-in, in one transaction. Upload state is
/// committed before an upload action is returned, so a retry always sends
/// the same bytes.
pub trait Store {
    fn opted_in(&self) -> Result<bool, StoreFailure>;
    fn populated(&self) -> Result<bool, StoreFailure>;
    fn load(&self) -> Result<Persisted, StoreFailure>;
    fn commit(&mut self, state: &Persisted, opt_in: Option<bool>) -> Result<(), StoreFailure>;
    /// Prepare (the seed, when seeding), seal, and return the next upload of
    /// `stream`. `mark` is `None` at a session's start; the store sets it so
    /// that later work waits for the next session.
    fn next_upload(
        &mut self,
        key: &RootKey,
        stream: Uuid,
        phase: Phase,
        mark: &mut Option<i64>,
    ) -> Result<Work, StoreFailure>;
    /// Record the outcomes of a [`Work::Save`], in the order issued.
    fn record_saves(
        &mut self,
        stream: Uuid,
        records: &[Record],
        outcomes: &[SaveOutcome],
    ) -> Result<Progress, StoreFailure>;
    /// Record the outcome of the [`Work::Head`] that issued `issued`.
    fn record_head(
        &mut self,
        key: &RootKey,
        stream: Uuid,
        issued: &Record,
        outcome: &ReplaceOutcome,
    ) -> Result<Progress, StoreFailure>;
    /// The seed is complete: commit `state` (the `ready` pin, no create
    /// intent, `active` set) and mark every change the seed carried as
    /// published, in one transaction.
    fn finish_seed(&mut self, state: &Persisted, stream: Uuid) -> Result<(), StoreFailure>;
    /// The persisted change-feed token (`None`: enumerate from the start).
    fn zone_token(&self) -> Result<Option<Vec<u8>>, StoreFailure>;
    fn clear_zone_token(&mut self) -> Result<(), StoreFailure>;
    /// Take a page of changes into the inbox and save `token`, in one
    /// transaction. `watch` is the stream being joined.
    fn take_changes(
        &mut self,
        key: &RootKey,
        own: Option<Uuid>,
        watch: Uuid,
        records: &[Record],
        token: &[u8],
    ) -> Result<TakeOutcome, StoreFailure>;
    /// What a clean join of `genesis` up to `seed` needs next.
    fn join_next(
        &mut self,
        key: &RootKey,
        genesis: Uuid,
        seed: &Seed,
    ) -> Result<JoinWork, StoreFailure>;
    /// Stage downloaded asset records (`None`: missing), in the order asked.
    fn take_assets(
        &mut self,
        key: &RootKey,
        names: &[String],
        records: &[Option<Vec<u8>>],
    ) -> Result<AssetsTaken, StoreFailure>;
    /// Apply the verified genesis batches into this clean vault and commit
    /// `state` (join intent cleared, `active` set), in one transaction.
    fn finish_join(
        &mut self,
        key: &RootKey,
        state: &Persisted,
        stream: Uuid,
        genesis: Uuid,
        seed: &Seed,
    ) -> Result<JoinOutcome, StoreFailure>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the library couldn't be read or written: {0}")]
pub struct StoreFailure(pub String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Store(#[from] StoreFailure),
    #[error(transparent)]
    Random(#[from] RandomUnavailable),
}

// ── Inputs and outputs ────────────────────────────────────────────

/// The iCloud account, as CloudKit reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Account {
    Available([u8; 32]),
    NoAccount,
    Restricted,
    TemporarilyUnavailable,
    CouldNotDetermine,
    /// This build has no iCloud sync (no CloudKit entitlement).
    NotInThisVersion,
}

/// A fetch of `h`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetch {
    /// CloudKit authoritatively has no `h`.
    Absent,
    Present(Vec<u8>),
    /// Couldn't tell (network, throttling): never read as absence.
    Failed,
}

/// The synchronizable Keychain item.
#[derive(Clone, PartialEq, Eq)]
pub enum KeyItem {
    Absent,
    Present(Zeroizing<Vec<u8>>),
    /// Couldn't read: never read as absence.
    Failed,
}

impl std::fmt::Debug for KeyItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            KeyItem::Absent => "Absent",
            KeyItem::Present(_) => "Present(..)",
            KeyItem::Failed => "Failed",
        })
    }
}

/// The result of a create-only save of `h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateOutcome {
    Created,
    AlreadyExists,
    /// The result is unknown (timeout, network): it may have been created.
    Ambiguous,
}

/// The result of an add-only Keychain write.
#[derive(Clone, PartialEq, Eq)]
pub enum KeyWrite {
    Added,
    /// An item already existed; this is its payload as re-read.
    Exists(Zeroizing<Vec<u8>>),
    Failed,
}

impl std::fmt::Debug for KeyWrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            KeyWrite::Added => "Added",
            KeyWrite::Exists(_) => "Exists(..)",
            KeyWrite::Failed => "Failed",
        })
    }
}

/// A result for the outstanding action.
#[derive(Debug, Clone)]
pub enum Reply {
    Account(Account),
    Probed {
        header: Fetch,
        key: KeyItem,
    },
    /// The owner confirmed saving the kit shown for this create intent.
    KitConfirmed {
        genesis: Uuid,
    },
    KitEntered(Zeroizing<String>),
    Created(CreateOutcome),
    Refetched(Fetch),
    KeyWritten(KeyWrite),
    /// Outcomes of a `Save`, in the order issued (a shorter list means the
    /// rest weren't attempted).
    Saved(Vec<SaveOutcome>),
    /// A page of the zone's change feed.
    Fetched(FetchResult),
    /// Asset records in the order asked (`None`: not there); `None` overall:
    /// the fetch failed.
    AssetsFetched(Option<Vec<Option<Vec<u8>>>>),
    /// The outcome of a `Replace`.
    Replaced(ReplaceOutcome),
    /// The account changed while the action ran; nothing was read or written.
    AccountChanged,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Sync is on: begin (launch, unlock, opt-in).
    Start,
    /// The owner turned sync on.
    TurnOn,
    /// Look again (Check Again, foreground).
    Reprobe,
    /// The owner turned sync off: stop; keep the pin and intents.
    TurnOff,
    /// Turn sync off and forget this library: clear the pin and every intent.
    Forget,
    /// Cancel a library creation that hasn't reached CloudKit.
    StopCreating,
    /// Give up on a creation that may have reached CloudKit.
    AbandonCreating,
    /// The iCloud account changed or signed out.
    AccountChanged,
    Reply {
        epoch: u64,
        action_id: u64,
        reply: Reply,
    },
}

/// What the app does next. Exactly one action is outstanding at a time.
#[derive(Clone, PartialEq, Eq)]
pub enum Action {
    None,
    CheckAccount,
    /// Fetch `h` and read the Keychain item, under `account`.
    Probe {
        account: [u8; 32],
    },
    /// Show the kit once; reply `KitConfirmed` with this `genesis`.
    ShowKit {
        code: Zeroizing<String>,
        library_id: Uuid,
        generation: u32,
        created_ms: u64,
        genesis: Uuid,
    },
    /// Create-only save of `h` under `account`.
    CreateHeader {
        account: [u8; 32],
        bytes: Vec<u8>,
    },
    /// Fetch `h` again under `account`.
    RefetchHeader {
        account: [u8; 32],
    },
    /// Add the Keychain item (add-only; on duplicate, re-read it), under
    /// `account`.
    WriteKey {
        payload: Zeroizing<Vec<u8>>,
        account: [u8; 32],
    },
    /// Ask the owner for the kit.
    AskForKit,
    /// Create-only saves of these records, under `account`. They don't
    /// depend on each other; each is reported.
    Save {
        account: [u8; 32],
        records: Vec<Record>,
    },
    /// Replace `record` (by type and name) only if iCloud holds exactly
    /// `current` (`None`: no record), under `account`.
    Replace {
        account: [u8; 32],
        record: Record,
        current: Option<Vec<u8>>,
    },
    /// Fetch the zone's changes since `token` (`None`: from the start),
    /// under `account`.
    FetchChanges {
        account: [u8; 32],
        token: Option<Vec<u8>>,
    },
    /// Fetch these asset records by name, under `account`.
    FetchAssets {
        account: [u8; 32],
        names: Vec<String>,
    },
}

impl std::fmt::Debug for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Action::None => "None",
            Action::CheckAccount => "CheckAccount",
            Action::Probe { .. } => "Probe",
            Action::ShowKit { .. } => "ShowKit",
            Action::CreateHeader { .. } => "CreateHeader",
            Action::RefetchHeader { .. } => "RefetchHeader",
            Action::WriteKey { .. } => "WriteKey",
            Action::AskForKit => "AskForKit",
            Action::Save { .. } => "Save",
            Action::Replace { .. } => "Replace",
            Action::FetchChanges { .. } => "FetchChanges",
            Action::FetchAssets { .. } => "FetchAssets",
        })
    }
}

impl Action {
    fn is_prompt(&self) -> bool {
        matches!(self, Action::ShowKit { .. } | Action::AskForKit)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnavailableReason {
    NoAccount,
    Restricted,
    TemporarilyUnavailable,
    NotInThisVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    AccountChanged,
    SignedOut,
    /// `h` changed other than `seeding` → `ready`, or isn't valid.
    HeaderChanged,
    /// The library needs a newer fond.
    UpdateRequired,
    /// A different key is in the Keychain; nothing was overwritten.
    KeyConflict,
    /// iCloud holds a different record where this device's own upload
    /// belongs, or this device's upload history is missing; nothing was
    /// overwritten.
    Diverged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrongKeyReason {
    /// The Keychain's key doesn't open this library.
    KeyDoesNotOpen,
    /// The Keychain item isn't a key fond can read.
    KeyUnreadable,
    /// The kit is for a different library.
    KitForAnotherLibrary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Off,
    CheckingAccount,
    Unavailable(UnavailableReason),
    Probing,
    /// Making a new library (the kit is shown, then `h` is created).
    Creating,
    /// This device created the library and is uploading its seed.
    Seeding,
    /// Another device is still seeding the library.
    AwaitingSeed,
    /// The library exists; waiting for the key from iCloud Keychain or the kit.
    AwaitingKey(Option<KitError>),
    /// The key is verified; downloading and checking the library.
    Joining,
    /// This device has its own library and the iCloud one exists.
    Refused,
    WrongKey(WrongKeyReason),
    /// The library this device knew is gone from iCloud.
    LibraryMissing,
    Paused(PauseReason),
    Active,
}

/// One engine step.
#[derive(Debug, Clone)]
pub struct Step {
    pub epoch: u64,
    pub action_id: u64,
    pub state: State,
    pub action: Action,
    /// The event didn't match the outstanding action and changed nothing.
    pub ignored: bool,
}

// ── Engine ────────────────────────────────────────────────────────

/// One enrollment run (create a new one per unlock).
pub struct Engine {
    epoch: u64,
    action_id: u64,
    outstanding: Action,
    state: State,
    account: Option<[u8; 32]>,
    /// A kit the owner typed, awaiting verification against a fresh `h`.
    candidate: Option<RootKey>,
    /// After a key write: what to do on success.
    after_key: AfterKey,
    /// The library key, verified against `h` and the pin in this epoch.
    key: Option<RootKey>,
    /// The upload session in progress.
    session: Option<Session>,
    /// The join in progress.
    join: Option<JoinSession>,
    clock: Box<dyn Fn() -> u64 + Send>,
}

#[derive(Debug, Clone)]
struct JoinSession {
    genesis: Uuid,
    seed: Seed,
    stream: Uuid,
    /// The change token already expired once in this session.
    token_reset: bool,
}

#[derive(Debug, Clone, Copy)]
struct Session {
    stream: Uuid,
    phase: Phase,
    mark: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterKey {
    Publish,
    Adopt,
}

impl Engine {
    pub fn new(clock: Box<dyn Fn() -> u64 + Send>) -> Self {
        Self {
            epoch: 1,
            action_id: 0,
            outstanding: Action::None,
            state: State::Off,
            account: None,
            candidate: None,
            after_key: AfterKey::Publish,
            key: None,
            session: None,
            join: None,
            clock,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// The library key verified against `h` and the pin in this epoch, with
    /// the account it was verified under.
    pub fn verified_key(&self) -> Option<(&RootKey, [u8; 32])> {
        Some((self.key.as_ref()?, self.account?))
    }

    fn step_out(&mut self, state: State, action: Action) -> Step {
        if action != Action::None {
            self.action_id += 1;
        }
        self.state = state;
        self.outstanding = action.clone();
        Step {
            epoch: self.epoch,
            action_id: self.action_id,
            state,
            action,
            ignored: false,
        }
    }

    fn unchanged(&self) -> Step {
        Step {
            epoch: self.epoch,
            action_id: self.action_id,
            state: self.state,
            action: Action::None,
            ignored: true,
        }
    }

    fn new_epoch(&mut self) {
        self.epoch += 1;
        self.outstanding = Action::None;
        self.candidate = None;
        self.key = None;
        self.session = None;
        self.join = None;
    }

    /// Feed one event. Commits before returning an action; on a store failure
    /// nothing is committed and no action is returned.
    pub fn step(&mut self, store: &mut dyn Store, event: Event) -> Result<Step, EngineError> {
        let result = self.step_inner(store, event);
        if result.is_err() {
            // Nothing was committed for this step: free the action so a
            // reprobe recovers from the persisted state, which never repeats a
            // write (a create or key write is reconciled, not replayed).
            self.outstanding = Action::None;
            self.candidate = None;
            self.session = None;
            self.join = None;
        }
        result
    }

    fn step_inner(&mut self, store: &mut dyn Store, event: Event) -> Result<Step, EngineError> {
        match event {
            Event::Start | Event::TurnOn => {
                if matches!(event, Event::TurnOn) {
                    let state = store.load()?;
                    store.commit(&state, Some(true))?;
                }
                if !store.opted_in()? {
                    self.new_epoch();
                    return Ok(self.step_out(State::Off, Action::None));
                }
                self.new_epoch();
                self.account = None;
                Ok(self.step_out(State::CheckingAccount, Action::CheckAccount))
            }
            Event::Reprobe => {
                if !store.opted_in()? {
                    return Ok(self.unchanged());
                }
                if self.outstanding != Action::None && !self.outstanding.is_prompt() {
                    // An I/O action is in flight: coalesce.
                    return Ok(self.unchanged());
                }
                self.candidate = None;
                // Nothing is authorized until the fresh probe verifies again.
                self.key = None;
                self.session = None;
                self.join = None;
                match self.account {
                    Some(account) => Ok(self.step_out(State::Probing, Action::Probe { account })),
                    None => Ok(self.step_out(State::CheckingAccount, Action::CheckAccount)),
                }
            }
            Event::TurnOff => {
                let state = store.load()?;
                store.commit(&state, Some(false))?;
                self.new_epoch();
                Ok(self.step_out(State::Off, Action::None))
            }
            Event::Forget => {
                store.commit(&Persisted::default(), Some(false))?;
                self.new_epoch();
                Ok(self.step_out(State::Off, Action::None))
            }
            Event::StopCreating | Event::AbandonCreating => {
                let mut state = store.load()?;
                let allowed = match (&state.create, &event) {
                    (Some(c), Event::StopCreating) => !c.create_sent,
                    (Some(c), _) => c.create_sent,
                    (None, _) => false,
                };
                if !allowed {
                    // The app may already have dropped the outstanding action
                    // for this cancellation: retire it and reconcile from the
                    // persisted state (a sent create is reconciled, never
                    // resent blindly).
                    if !store.opted_in()?
                        || self.outstanding == Action::None
                        || self.outstanding.is_prompt()
                    {
                        return Ok(self.unchanged());
                    }
                    self.new_epoch();
                    return Ok(match self.account {
                        Some(account) => self.step_out(State::Probing, Action::Probe { account }),
                        None => self.step_out(State::CheckingAccount, Action::CheckAccount),
                    });
                }
                state.create = None;
                if matches!(event, Event::AbandonCreating) {
                    state.pin = None;
                }
                store.commit(&state, Some(false))?;
                self.new_epoch();
                Ok(self.step_out(State::Off, Action::None))
            }
            Event::AccountChanged => {
                self.new_epoch();
                self.account = None;
                if !store.opted_in()? {
                    return Ok(self.step_out(State::Off, Action::None));
                }
                if store.load()?.is_empty() {
                    Ok(self.step_out(State::CheckingAccount, Action::CheckAccount))
                } else {
                    Ok(self.step_out(State::Paused(PauseReason::AccountChanged), Action::None))
                }
            }
            Event::Reply {
                epoch,
                action_id,
                reply,
            } => {
                if epoch != self.epoch
                    || action_id != self.action_id
                    || self.outstanding == Action::None
                {
                    return Ok(self.unchanged());
                }
                if !store.opted_in()? {
                    return Ok(self.unchanged());
                }
                self.reply(store, reply)
            }
        }
    }

    fn reply(&mut self, store: &mut dyn Store, reply: Reply) -> Result<Step, EngineError> {
        if matches!(reply, Reply::AccountChanged) {
            self.new_epoch();
            self.account = None;
            return Ok(self.step_out(State::Paused(PauseReason::AccountChanged), Action::None));
        }
        match (self.outstanding.clone(), reply) {
            (Action::CheckAccount, Reply::Account(account)) => self.on_account(store, account),
            (Action::Probe { .. }, Reply::Probed { header, key }) => {
                self.on_probe(store, header, key)
            }
            (Action::ShowKit { genesis: shown, .. }, Reply::KitConfirmed { genesis }) => {
                let mut state = store.load()?;
                let Some(create) = state.create.as_mut() else {
                    return Ok(self.unchanged());
                };
                if create.genesis != genesis || shown != genesis {
                    return Ok(self.unchanged());
                }
                create.kit_confirmed = true;
                store.commit(&state, None)?;
                self.probe()
            }
            (Action::AskForKit, Reply::KitEntered(text)) => match decode_kit(&text) {
                Err(e) => Ok(self.step_out(State::AwaitingKey(Some(e)), Action::AskForKit)),
                Ok(key) => {
                    self.candidate = Some(key);
                    let account = self.account.expect("probed under an account");
                    Ok(self.step_out(State::Probing, Action::RefetchHeader { account }))
                }
            },
            (Action::RefetchHeader { .. }, Reply::Refetched(fetch)) => {
                self.on_kit_header(store, fetch)
            }
            (Action::CreateHeader { .. }, Reply::Created(outcome)) => match outcome {
                CreateOutcome::Created => self.confirm_create(store),
                // It may or may not exist: look again, through the same path.
                CreateOutcome::AlreadyExists | CreateOutcome::Ambiguous => self.probe(),
            },
            (Action::WriteKey { payload, .. }, Reply::KeyWritten(result)) => {
                self.on_key_written(store, &payload, result)
            }
            (Action::Save { records, .. }, Reply::Saved(outcomes)) => {
                self.on_saved(store, &records, &outcomes)
            }
            (Action::FetchChanges { .. }, Reply::Fetched(result)) => self.on_fetched(store, result),
            (Action::FetchAssets { names, .. }, Reply::AssetsFetched(result)) => {
                self.on_assets(store, &names, result)
            }
            (Action::Replace { record, .. }, Reply::Replaced(outcome)) => match record.kind {
                Kind::Head => self.on_head_replaced(store, &record, &outcome),
                _ => self.on_ready_replaced(store, &record.bytes, outcome),
            },
            _ => Ok(self.unchanged()),
        }
    }

    fn probe(&mut self) -> Result<Step, EngineError> {
        let account = self.account.expect("probing needs an account");
        self.key = None;
        self.session = None;
        self.join = None;
        Ok(self.step_out(State::Probing, Action::Probe { account }))
    }

    fn on_account(&mut self, store: &mut dyn Store, account: Account) -> Result<Step, EngineError> {
        let persisted = store.load()?;
        let reason = match account {
            Account::Available(hash) => {
                if persisted.account().is_some_and(|a| a != hash) {
                    return Ok(
                        self.step_out(State::Paused(PauseReason::AccountChanged), Action::None)
                    );
                }
                self.account = Some(hash);
                return self.probe();
            }
            Account::NoAccount => UnavailableReason::NoAccount,
            Account::Restricted => UnavailableReason::Restricted,
            Account::TemporarilyUnavailable | Account::CouldNotDetermine => {
                UnavailableReason::TemporarilyUnavailable
            }
            Account::NotInThisVersion => UnavailableReason::NotInThisVersion,
        };
        // An enrolled device that loses its account is paused, not "unavailable".
        if !persisted.is_empty() && reason == UnavailableReason::NoAccount {
            return Ok(self.step_out(State::Paused(PauseReason::SignedOut), Action::None));
        }
        Ok(self.step_out(State::Unavailable(reason), Action::None))
    }

    fn on_probe(
        &mut self,
        store: &mut dyn Store,
        header: Fetch,
        key: KeyItem,
    ) -> Result<Step, EngineError> {
        if header == Fetch::Failed || key == KeyItem::Failed {
            return Ok(self.step_out(
                State::Unavailable(UnavailableReason::TemporarilyUnavailable),
                Action::None,
            ));
        }
        let mut persisted = store.load()?;
        let account = self.account.expect("probed under an account");

        // A pinned library.
        if let Some(pin) = persisted.pin.clone() {
            let Fetch::Present(bytes) = header else {
                return Ok(self.step_out(State::LibraryMissing, Action::None));
            };
            // The key to check `h` with: the Keychain's, or this device's own
            // (creating). A key is never trusted for its library ID alone.
            let root = match (&key, &persisted.create) {
                (KeyItem::Present(p), _) => match RootKey::from_payload(p) {
                    Some(k) => Some(k),
                    None => {
                        return Ok(
                            self.step_out(State::Paused(PauseReason::KeyConflict), Action::None)
                        );
                    }
                },
                (_, Some(c)) => RootKey::from_payload(&*c.payload),
                _ => None,
            };
            let mut verified = None;
            match root {
                Some(root) => match check_pin(&root, &bytes, &pin) {
                    Ok(PinCheck::Same) => verified = Some(root),
                    // The device creating the library moves to `ready` only
                    // through its own retained bytes (below).
                    Ok(PinCheck::Ready) if persisted.create.is_some() => verified = Some(root),
                    Ok(PinCheck::Ready) => {
                        let mut new_pin = pin.clone();
                        new_pin.header = bytes.clone();
                        new_pin.state = header::State::Ready;
                        persisted.pin = Some(new_pin);
                        store.commit(&persisted, None)?;
                        verified = Some(root);
                    }
                    // A different key in the Keychain is never adopted or overwritten.
                    Err(None) => {
                        return Ok(
                            self.step_out(State::Paused(PauseReason::KeyConflict), Action::None)
                        );
                    }
                    Err(Some(state)) => return Ok(self.step_out(state, Action::None)),
                },
                // No key yet: `h` must be exactly what was pinned.
                None if header::record_hash(&bytes) != pin.header_hash() => {
                    return Ok(
                        self.step_out(State::Paused(PauseReason::HeaderChanged), Action::None)
                    );
                }
                None => {}
            }
            let pin = persisted.pin.clone().expect("pinned");
            if let Some(create) = &persisted.create {
                if !create.key_published {
                    // Resume publication: add-only, never a second create.
                    self.after_key = AfterKey::Publish;
                    let payload = Zeroizing::new(create.payload.to_vec());
                    return Ok(self.step_out(
                        State::Creating,
                        Action::WriteKey {
                            payload,
                            account: create.account,
                        },
                    ));
                }
                // This device's own key opens `h` (checked above).
                let root = RootKey::from_payload(&*create.payload).expect("a valid stored payload");
                self.key = Some(root);
                if bytes == pin.header && pin.state == header::State::Seeding {
                    // Still seeding: a fresh upload session.
                    self.session = Some(Session {
                        stream: create.genesis,
                        phase: Phase::Seeding,
                        mark: None,
                    });
                    return self.upload_next(store);
                }
                if create.ready.as_deref() == Some(bytes.as_slice()) {
                    // The `ready` save landed; its reply was lost.
                    return self.finish_seed(store, &bytes);
                }
                // A `ready` header this device didn't write.
                return Ok(self.step_out(State::Paused(PauseReason::HeaderChanged), Action::None));
            }
            if persisted.join.is_some() {
                if key == KeyItem::Absent {
                    return Ok(self.step_out(State::AwaitingKey(None), Action::AskForKit));
                }
                let Some(root) = verified else {
                    return Ok(self.step_out(State::AwaitingKey(None), Action::AskForKit));
                };
                return self.start_join(store, root);
            }
            if let Some(stream) = persisted.active {
                let Some(root) = verified else {
                    return Ok(self.step_out(State::AwaitingKey(None), Action::AskForKit));
                };
                if pin.state != header::State::Ready {
                    return Ok(
                        self.step_out(State::Paused(PauseReason::HeaderChanged), Action::None)
                    );
                }
                self.key = Some(root);
                self.session = Some(Session {
                    stream,
                    phase: Phase::Active,
                    mark: None,
                });
                return self.upload_next(store);
            }
            return Ok(self.step_out(
                if pin.state == header::State::Seeding {
                    State::AwaitingSeed
                } else {
                    State::Joining
                },
                Action::None,
            ));
        }

        // A library this device is creating (no pin yet).
        if let Some(create) = persisted.create.clone() {
            match &header {
                Fetch::Present(bytes) if *bytes == create.seeding => {
                    return self.confirm_create(store);
                }
                Fetch::Present(_) => {
                    // Lost the race: another device created the library.
                    persisted.create = None;
                    store.commit(&persisted, None)?;
                    return self.decide_fresh(store, header, key);
                }
                _ => {}
            }
            if matches!(key, KeyItem::Present(_)) {
                // `h` is gone but a key exists: never create.
                if !create.create_sent {
                    persisted.create = None;
                    store.commit(&persisted, None)?;
                }
                return Ok(self.step_out(State::LibraryMissing, Action::None));
            }
            if !create.kit_confirmed {
                return Ok(self.show_kit(&create));
            }
            let mut sent = create.clone();
            sent.create_sent = true;
            persisted.create = Some(sent);
            store.commit(&persisted, None)?;
            return Ok(self.step_out(
                State::Creating,
                Action::CreateHeader {
                    account,
                    bytes: create.seeding,
                },
            ));
        }
        self.decide_fresh(store, header, key)
    }

    /// No pin and no create intent.
    fn decide_fresh(
        &mut self,
        store: &mut dyn Store,
        header: Fetch,
        key: KeyItem,
    ) -> Result<Step, EngineError> {
        let account = self.account.expect("probed under an account");
        match (header, key) {
            (Fetch::Absent, KeyItem::Absent) => {
                let root = RootKey::generate()?;
                let genesis = random_uuid()?;
                let created_ms = (self.clock)();
                let seeding =
                    header::seal_header(&root, &Header::seeding(&root, genesis, created_ms))
                        .map_err(|_| RandomUnavailable)?;
                let create = CreateIntent {
                    account,
                    payload: root.payload(),
                    genesis,
                    created_ms,
                    seeding,
                    kit_confirmed: false,
                    create_sent: false,
                    key_published: false,
                    ready: None,
                };
                let mut persisted = store.load()?;
                persisted.create = Some(create.clone());
                store.commit(&persisted, None)?;
                Ok(self.show_kit(&create))
            }
            (Fetch::Absent, _) => Ok(self.step_out(State::LibraryMissing, Action::None)),
            (Fetch::Present(_), KeyItem::Absent) => {
                Ok(self.step_out(State::AwaitingKey(None), Action::AskForKit))
            }
            (Fetch::Present(bytes), KeyItem::Present(payload)) => {
                let Some(root) = RootKey::from_payload(&payload) else {
                    return Ok(
                        self.step_out(State::WrongKey(WrongKeyReason::KeyUnreadable), Action::None)
                    );
                };
                self.adopt(store, &root, &bytes)
            }
            _ => Ok(self.step_out(
                State::Unavailable(UnavailableReason::TemporarilyUnavailable),
                Action::None,
            )),
        }
    }

    /// A key that opens `h`: pin it and join, or wait.
    fn adopt(
        &mut self,
        store: &mut dyn Store,
        root: &RootKey,
        bytes: &[u8],
    ) -> Result<Step, EngineError> {
        let h = match header::open_header(root, bytes) {
            Ok(h) => h,
            Err(OpenError::Unsupported) => {
                return Ok(self.step_out(State::Paused(PauseReason::UpdateRequired), Action::None));
            }
            Err(OpenError::Unreadable(Stage::Authentication)) => {
                return Ok(self.step_out(
                    State::WrongKey(WrongKeyReason::KeyDoesNotOpen),
                    Action::None,
                ));
            }
            Err(_) => {
                return Ok(self.step_out(State::Paused(PauseReason::HeaderChanged), Action::None));
            }
        };
        if h.state == header::State::Seeding {
            return Ok(self.step_out(State::AwaitingSeed, Action::None));
        }
        if store.populated()? {
            return Ok(self.step_out(State::Refused, Action::None));
        }
        let hash = header::record_hash(bytes);
        let stream = random_uuid()?;
        let mut persisted = store.load()?;
        persisted.pin = Some(Pin {
            account: self.account.expect("probed under an account"),
            library_id: h.library,
            generation: h.generation,
            genesis: h.genesis,
            header: bytes.to_vec(),
            state: h.state,
        });
        persisted.join = Some(JoinIntent {
            library_id: h.library,
            header_hash: hash,
            stream,
        });
        store.commit(&persisted, None)?;
        self.start_join(store, root.clone())
    }

    fn show_kit(&mut self, create: &CreateIntent) -> Step {
        let root = RootKey::from_payload(&*create.payload).expect("a valid stored payload");
        self.step_out(
            State::Creating,
            Action::ShowKit {
                code: encode_kit(&root),
                library_id: root.library_id,
                generation: root.generation,
                created_ms: create.created_ms,
                genesis: create.genesis,
            },
        )
    }

    /// `h` holds this device's seeding header: pin it, then publish the key.
    fn confirm_create(&mut self, store: &mut dyn Store) -> Result<Step, EngineError> {
        let mut persisted = store.load()?;
        let Some(create) = persisted.create.clone() else {
            return Ok(self.unchanged());
        };
        let root = RootKey::from_payload(&*create.payload).expect("a valid stored payload");
        persisted.pin = Some(Pin {
            account: create.account,
            library_id: root.library_id,
            generation: root.generation,
            genesis: create.genesis,
            header: create.seeding.clone(),
            state: header::State::Seeding,
        });
        store.commit(&persisted, None)?;
        self.after_key = AfterKey::Publish;
        Ok(self.step_out(
            State::Creating,
            Action::WriteKey {
                payload: Zeroizing::new(create.payload.to_vec()),
                account: create.account,
            },
        ))
    }

    /// A typed kit, checked against a fresh `h` and the pin before storing.
    fn on_kit_header(&mut self, store: &mut dyn Store, fetch: Fetch) -> Result<Step, EngineError> {
        let Some(candidate) = self.candidate.take() else {
            return Ok(self.unchanged());
        };
        let bytes = match fetch {
            Fetch::Present(b) => b,
            Fetch::Absent => return Ok(self.step_out(State::LibraryMissing, Action::None)),
            Fetch::Failed => {
                return Ok(self.step_out(
                    State::Unavailable(UnavailableReason::TemporarilyUnavailable),
                    Action::None,
                ));
            }
        };
        let pin = store.load()?.pin;
        let verified = match &pin {
            // A device that knows the library: the kit must open the pinned
            // `h` or its authenticated `seeding` → `ready` successor.
            Some(pin) => check_pin(&candidate, &bytes, pin).map(|_| ()),
            None => match header::open_header(&candidate, &bytes) {
                Ok(_) => Ok(()),
                Err(OpenError::Unsupported) => {
                    Err(Some(State::Paused(PauseReason::UpdateRequired)))
                }
                Err(OpenError::Unreadable(Stage::Authentication)) => Err(None),
                Err(_) => Err(Some(State::Paused(PauseReason::HeaderChanged))),
            },
        };
        match verified {
            Ok(()) => {
                self.after_key = AfterKey::Adopt;
                Ok(self.step_out(
                    State::Probing,
                    Action::WriteKey {
                        payload: Zeroizing::new(candidate.payload().to_vec()),
                        account: self.account.expect("probed under an account"),
                    },
                ))
            }
            Err(None) => Ok(self.step_out(
                State::WrongKey(WrongKeyReason::KitForAnotherLibrary),
                Action::AskForKit,
            )),
            Err(Some(state)) => Ok(self.step_out(state, Action::None)),
        }
    }

    fn on_key_written(
        &mut self,
        store: &mut dyn Store,
        wrote: &[u8],
        result: KeyWrite,
    ) -> Result<Step, EngineError> {
        match result {
            KeyWrite::Failed => Ok(self.step_out(
                State::Unavailable(UnavailableReason::TemporarilyUnavailable),
                Action::None,
            )),
            KeyWrite::Exists(existing) if existing.as_slice() != wrote => {
                Ok(self.step_out(State::Paused(PauseReason::KeyConflict), Action::None))
            }
            KeyWrite::Added | KeyWrite::Exists(_) => match self.after_key {
                AfterKey::Publish => {
                    let mut persisted = store.load()?;
                    if let Some(create) = persisted.create.as_mut() {
                        create.key_published = true;
                    }
                    store.commit(&persisted, None)?;
                    // Every upload session starts from a fresh `h` (§7.1).
                    self.probe()
                }
                // Now the key is in the Keychain: probe again to join.
                AfterKey::Adopt => self.probe(),
            },
        }
    }
}

impl Engine {
    /// The next upload of the session, or what follows it.
    fn upload_next(&mut self, store: &mut dyn Store) -> Result<Step, EngineError> {
        let (Some(key), Some(mut session)) = (self.key.clone(), self.session) else {
            return Ok(self.unchanged());
        };
        let account = self.account.expect("uploads run under an account");
        let work = store.next_upload(&key, session.stream, session.phase, &mut session.mark)?;
        self.session = Some(session);
        let state = match session.phase {
            Phase::Seeding => State::Seeding,
            Phase::Active => State::Active,
        };
        match work {
            Work::Save(records) => Ok(self.step_out(state, Action::Save { account, records })),
            Work::Head { record, current } => Ok(self.step_out(
                state,
                Action::Replace {
                    account,
                    record,
                    current,
                },
            )),
            Work::Diverged => {
                self.session = None;
                Ok(self.step_out(State::Paused(PauseReason::Diverged), Action::None))
            }
            Work::Done { seed } => match session.phase {
                Phase::Active => {
                    self.session = None;
                    Ok(self.step_out(State::Active, Action::None))
                }
                Phase::Seeding => self.replace_header(store, seed),
            },
        }
    }

    /// The seed is in iCloud: replace `seeding` with `ready`, using the
    /// retained `ready` bytes, sealed and stored first if there are none yet.
    fn replace_header(
        &mut self,
        store: &mut dyn Store,
        seed: Option<Seed>,
    ) -> Result<Step, EngineError> {
        let mut persisted = store.load()?;
        let (Some(pin), Some(mut create)) = (persisted.pin.clone(), persisted.create.clone())
        else {
            return Ok(self.unchanged());
        };
        let root = RootKey::from_payload(&*create.payload).expect("a valid stored payload");
        let ready = match &create.ready {
            Some(bytes) => bytes.clone(),
            None => {
                let (Some(seed), Ok(mut h)) = (seed, header::open_header(&root, &create.seeding))
                else {
                    return Ok(self.step_out(State::Paused(PauseReason::Diverged), Action::None));
                };
                h.state = header::State::Ready;
                h.seed = Some(seed);
                let bytes = header::seal_header(&root, &h).map_err(|_| RandomUnavailable)?;
                create.ready = Some(bytes.clone());
                persisted.create = Some(create);
                store.commit(&persisted, None)?;
                bytes
            }
        };
        let account = self.account.expect("uploads run under an account");
        Ok(self.step_out(
            State::Seeding,
            Action::Replace {
                account,
                record: Record {
                    kind: Kind::Header,
                    name: header::NAME.into(),
                    bytes: ready,
                },
                current: Some(pin.header),
            },
        ))
    }

    /// `h` holds this device's retained `ready` bytes: pin them, publish the
    /// seed, drop the create intent, and continue as an active member.
    fn finish_seed(&mut self, store: &mut dyn Store, ready: &[u8]) -> Result<Step, EngineError> {
        let mut persisted = store.load()?;
        let (Some(pin), Some(create)) = (persisted.pin.as_mut(), persisted.create.clone()) else {
            return Ok(self.unchanged());
        };
        if create.ready.as_deref() != Some(ready) {
            return Ok(self.step_out(State::Paused(PauseReason::HeaderChanged), Action::None));
        }
        pin.header = ready.to_vec();
        pin.state = header::State::Ready;
        persisted.create = None;
        persisted.active = Some(create.genesis);
        store.finish_seed(&persisted, create.genesis)?;
        self.key = RootKey::from_payload(&*create.payload);
        self.session = Some(Session {
            stream: create.genesis,
            phase: Phase::Active,
            mark: None,
        });
        self.upload_next(store)
    }

    fn on_saved(
        &mut self,
        store: &mut dyn Store,
        records: &[Record],
        outcomes: &[SaveOutcome],
    ) -> Result<Step, EngineError> {
        let Some(session) = self.session else {
            return Ok(self.unchanged());
        };
        let progress = store.record_saves(session.stream, records, outcomes)?;
        self.after_progress(store, progress)
    }

    fn on_head_replaced(
        &mut self,
        store: &mut dyn Store,
        issued: &Record,
        outcome: &ReplaceOutcome,
    ) -> Result<Step, EngineError> {
        let (Some(session), Some(key)) = (self.session, self.key.clone()) else {
            return Ok(self.unchanged());
        };
        let progress = store.record_head(&key, session.stream, issued, outcome)?;
        self.after_progress(store, progress)
    }

    fn after_progress(
        &mut self,
        store: &mut dyn Store,
        progress: Progress,
    ) -> Result<Step, EngineError> {
        match progress {
            Progress::Continue => self.upload_next(store),
            Progress::Failed => {
                self.session = None;
                Ok(self.step_out(
                    State::Unavailable(UnavailableReason::TemporarilyUnavailable),
                    Action::None,
                ))
            }
            Progress::Diverged => {
                self.session = None;
                Ok(self.step_out(State::Paused(PauseReason::Diverged), Action::None))
            }
        }
    }

    fn on_ready_replaced(
        &mut self,
        store: &mut dyn Store,
        ready: &[u8],
        outcome: ReplaceOutcome,
    ) -> Result<Step, EngineError> {
        match outcome {
            ReplaceOutcome::Replaced => self.finish_seed(store, ready),
            // `h` isn't what was pinned: reconcile against a fresh `h` (§7.2).
            ReplaceOutcome::Conflict(_) => {
                self.session = None;
                self.probe()
            }
            // Unknown: the next session reconciles (the save may have landed).
            ReplaceOutcome::Failed => self.after_progress(store, Progress::Failed),
        }
    }
}

impl Engine {
    /// A verified key and a join intent: download, check, and apply the
    /// library into this clean vault. A vault with rows of its own is never
    /// merged: the join is dropped and the device refused (§7.3).
    fn start_join(&mut self, store: &mut dyn Store, root: RootKey) -> Result<Step, EngineError> {
        let persisted = store.load()?;
        let (Some(pin), Some(join)) = (persisted.pin.clone(), persisted.join.clone()) else {
            return Ok(self.unchanged());
        };
        if store.populated()? {
            return self.refuse_join(store);
        }
        let seed = match header::open_header(&root, &pin.header) {
            Ok(h) if h.state == header::State::Ready => h.seed,
            _ => None,
        };
        let Some(seed) = seed else {
            return Ok(self.step_out(State::Paused(PauseReason::HeaderChanged), Action::None));
        };
        self.key = Some(root);
        self.join = Some(JoinSession {
            genesis: pin.genesis,
            seed,
            stream: join.stream,
            token_reset: false,
        });
        self.fetch_changes(store)
    }

    fn refuse_join(&mut self, store: &mut dyn Store) -> Result<Step, EngineError> {
        let mut persisted = store.load()?;
        persisted.pin = None;
        persisted.join = None;
        store.commit(&persisted, None)?;
        self.join = None;
        self.key = None;
        Ok(self.step_out(State::Refused, Action::None))
    }

    fn fetch_changes(&mut self, store: &mut dyn Store) -> Result<Step, EngineError> {
        let token = store.zone_token()?;
        let account = self.account.expect("joins run under an account");
        Ok(self.step_out(State::Joining, Action::FetchChanges { account, token }))
    }

    fn end_join(&mut self, state: State) -> Result<Step, EngineError> {
        self.join = None;
        Ok(self.step_out(state, Action::None))
    }

    fn on_fetched(
        &mut self,
        store: &mut dyn Store,
        result: FetchResult,
    ) -> Result<Step, EngineError> {
        let (Some(join), Some(key)) = (self.join.clone(), self.key.clone()) else {
            return Ok(self.unchanged());
        };
        match result {
            FetchResult::Failed => self.end_join(State::Unavailable(
                UnavailableReason::TemporarilyUnavailable,
            )),
            FetchResult::TokenExpired => {
                if join.token_reset {
                    return self.end_join(State::Unavailable(
                        UnavailableReason::TemporarilyUnavailable,
                    ));
                }
                store.clear_zone_token()?;
                if let Some(j) = self.join.as_mut() {
                    j.token_reset = true;
                }
                self.fetch_changes(store)
            }
            FetchResult::Changes {
                records,
                token,
                more,
                ..
            } => {
                match store.take_changes(&key, Some(join.stream), join.genesis, &records, &token)? {
                    TakeOutcome::Diverged => self.end_join(State::Paused(PauseReason::Diverged)),
                    TakeOutcome::Unsupported => {
                        self.end_join(State::Paused(PauseReason::UpdateRequired))
                    }
                    TakeOutcome::Continue if more => self.fetch_changes(store),
                    TakeOutcome::Continue => self.join_step(store),
                }
            }
        }
    }

    fn join_step(&mut self, store: &mut dyn Store) -> Result<Step, EngineError> {
        let (Some(join), Some(key)) = (self.join.clone(), self.key.clone()) else {
            return Ok(self.unchanged());
        };
        match store.join_next(&key, join.genesis, &join.seed)? {
            // Retried on the next probe (foreground, Check Again).
            JoinWork::Waiting => self.end_join(State::Joining),
            JoinWork::Diverged => self.end_join(State::Paused(PauseReason::Diverged)),
            JoinWork::Unsupported => self.end_join(State::Paused(PauseReason::UpdateRequired)),
            JoinWork::Assets(names) => {
                let account = self.account.expect("joins run under an account");
                Ok(self.step_out(State::Joining, Action::FetchAssets { account, names }))
            }
            JoinWork::Ready => self.finish_join(store, join, key),
        }
    }

    fn on_assets(
        &mut self,
        store: &mut dyn Store,
        names: &[String],
        result: Option<Vec<Option<Vec<u8>>>>,
    ) -> Result<Step, EngineError> {
        let Some(key) = self.key.clone() else {
            return Ok(self.unchanged());
        };
        if self.join.is_none() {
            return Ok(self.unchanged());
        }
        let Some(records) = result else {
            return self.end_join(State::Unavailable(
                UnavailableReason::TemporarilyUnavailable,
            ));
        };
        match store.take_assets(&key, names, &records)? {
            AssetsTaken::Complete => self.join_step(store),
            // A required image isn't in iCloud (yet): wait, don't loop.
            AssetsTaken::Incomplete => self.end_join(State::Joining),
            AssetsTaken::Unsupported => self.end_join(State::Paused(PauseReason::UpdateRequired)),
        }
    }

    fn finish_join(
        &mut self,
        store: &mut dyn Store,
        join: JoinSession,
        key: RootKey,
    ) -> Result<Step, EngineError> {
        let mut persisted = store.load()?;
        persisted.join = None;
        persisted.active = Some(join.stream);
        match store.finish_join(&key, &persisted, join.stream, join.genesis, &join.seed)? {
            JoinOutcome::Joined => {
                self.join = None;
                self.session = Some(Session {
                    stream: join.stream,
                    phase: Phase::Active,
                    mark: None,
                });
                self.upload_next(store)
            }
            JoinOutcome::Populated => self.refuse_join(store),
            JoinOutcome::Waiting => self.end_join(State::Joining),
            JoinOutcome::Diverged => self.end_join(State::Paused(PauseReason::Diverged)),
            JoinOutcome::Unsupported => self.end_join(State::Paused(PauseReason::UpdateRequired)),
        }
    }
}

/// How an authenticated `h` relates to the pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PinCheck {
    /// Exactly the pinned record.
    Same,
    /// The pinned library's `seeding` header, now `ready`.
    Ready,
}

/// Check `h` against the pin with `root`: it must authenticate, belong to the
/// pinned library (same library, generation, genesis), and be either the
/// pinned bytes or the one allowed change, `seeding` → `ready`. `Err(None)`
/// means the key doesn't open it; `Err(Some(state))` is where to stop.
fn check_pin(root: &RootKey, bytes: &[u8], pin: &Pin) -> Result<PinCheck, Option<State>> {
    let h = match header::open_header(root, bytes) {
        Ok(h) => h,
        Err(OpenError::Unsupported) => {
            return Err(Some(State::Paused(PauseReason::UpdateRequired)));
        }
        Err(OpenError::Unreadable(Stage::Authentication)) => return Err(None),
        Err(_) => return Err(Some(State::Paused(PauseReason::HeaderChanged))),
    };
    if h.library != pin.library_id || h.generation != pin.generation || h.genesis != pin.genesis {
        return Err(Some(State::Paused(PauseReason::HeaderChanged)));
    }
    if header::record_hash(bytes) == pin.header_hash() {
        return Ok(PinCheck::Same);
    }
    if pin.state == header::State::Seeding && h.state == header::State::Ready {
        return Ok(PinCheck::Ready);
    }
    Err(Some(State::Paused(PauseReason::HeaderChanged)))
}

/// Check a key against the pinned `h` offline (to show the kit again), and
/// read the library's creation time from it.
pub fn verify_pinned_key(root: &RootKey, pin: &Pin) -> Option<u64> {
    match check_pin(root, &pin.header, pin) {
        Ok(_) => header::open_header(root, &pin.header)
            .ok()
            .map(|h| h.created.0),
        Err(_) => None,
    }
}
