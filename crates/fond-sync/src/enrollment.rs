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

use crate::envelope::{OpenError, Stage};
use crate::header::{self, Header};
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
}

impl std::fmt::Debug for CreateIntent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreateIntent")
            .field("genesis", &self.genesis)
            .field("kit_confirmed", &self.kit_confirmed)
            .field("create_sent", &self.create_sent)
            .field("key_published", &self.key_published)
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
}

impl Persisted {
    pub fn is_empty(&self) -> bool {
        self.pin.is_none() && self.create.is_none() && self.join.is_none()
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
        }
        if let Some(j) = &self.join {
            v["join"] = json!({
                "library": j.library_id.to_string(), "header": hex(&j.header_hash),
                "stream": j.stream.to_string(),
            });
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
        Some(Self { pin, create, join })
    }
}

const PAYLOAD_SLOT: &str = "@@payload@@";

/// The vault, as the engine sees it. `commit` writes the enrollment state
/// and, when given, the owner's opt-in, in one transaction.
pub trait Store {
    fn opted_in(&self) -> Result<bool, StoreFailure>;
    fn populated(&self) -> Result<bool, StoreFailure>;
    fn load(&self) -> Result<Persisted, StoreFailure>;
    fn commit(&mut self, state: &Persisted, opt_in: Option<bool>) -> Result<(), StoreFailure>;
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
    /// This device created the library; uploading the seed arrives with an update (#187).
    Seeding,
    /// Another device is still seeding the library.
    AwaitingSeed,
    /// The library exists; waiting for the key from iCloud Keychain or the kit.
    AwaitingKey(Option<KitError>),
    /// The key is verified; replaying the library arrives with an update (#195).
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
    clock: Box<dyn Fn() -> u64 + Send>,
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
            clock,
        }
    }

    pub fn state(&self) -> State {
        self.state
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
            _ => Ok(self.unchanged()),
        }
    }

    fn probe(&mut self) -> Result<Step, EngineError> {
        let account = self.account.expect("probing needs an account");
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
            match root {
                Some(root) => match check_pin(&root, &bytes, &pin) {
                    Ok(PinCheck::Same) => {}
                    Ok(PinCheck::Ready) => {
                        let mut new_pin = pin.clone();
                        new_pin.header = bytes.clone();
                        new_pin.state = header::State::Ready;
                        persisted.pin = Some(new_pin);
                        store.commit(&persisted, None)?;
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
                return Ok(self.step_out(State::Seeding, Action::None));
            }
            if persisted.join.is_some() {
                if key == KeyItem::Absent {
                    return Ok(self.step_out(State::AwaitingKey(None), Action::AskForKit));
                }
                return Ok(self.step_out(State::Joining, Action::None));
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
        Ok(self.step_out(State::Joining, Action::None))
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
                    Ok(self.step_out(State::Seeding, Action::None))
                }
                // Now the key is in the Keychain: probe again to join.
                AfterKey::Adopt => self.probe(),
            },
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
