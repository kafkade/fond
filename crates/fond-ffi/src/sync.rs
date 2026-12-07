//! Sync enrollment over the FFI (#186, ADR-025 §7).
//!
//! The app holds one [`SyncEngine`] per unlock and drives it with
//! [`FondVault::sync_step`]: each step runs inside one vault job, reads the
//! owner's opt-in and the enrollment state, commits the new state, and returns
//! the one action the app should perform (a CloudKit or Keychain call, or a
//! prompt). CloudKit and the Keychain stay in Swift; every decision is here.
//!
//! Secrets cross the boundary only where the app must act on them: the
//! Keychain payload in `WriteKey` and `Probed`, and the kit text in
//! `ShowKit`/`KitEntered`. Rust zeroizes its own copies; copies in the
//! bridge and in Swift are best-effort.

use std::sync::{Arc, Mutex};

use fond_store::vault::Vault;
use fond_sync::enrollment::{
    self, Account, Action, CreateOutcome, Engine, Event, Fetch, KeyItem, KeyWrite, PauseReason,
    Persisted, Reply, State, Store, StoreFailure, UnavailableReason, WrongKeyReason,
};
use fond_sync::kit::KitError;
use fond_sync::{RootKey, encode_kit, hex};
use zeroize::Zeroizing;

use crate::error::FondError;
use crate::handle::Ctx;
use crate::vault::FondVault;

/// One enrollment run; create a new one after every unlock.
#[derive(uniffi::Object)]
pub struct SyncEngine {
    inner: Mutex<Engine>,
}

#[uniffi::export]
impl SyncEngine {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        let clock = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0)
        };
        Arc::new(Self {
            inner: Mutex::new(Engine::new(Box::new(clock))),
        })
    }
}

/// The hash a device pins for its iCloud account (device-local), as hex.
#[uniffi::export]
pub fn sync_account_hash(container_id: String, user_record_name: String) -> String {
    hex(&enrollment::account_hash(&container_id, &user_record_name))
}

// ── DTOs ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncAccountDto {
    Available {
        container_id: String,
        user_record_name: String,
    },
    NoAccount,
    Restricted,
    TemporarilyUnavailable,
    CouldNotDetermine,
    NotInThisVersion,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncFetchDto {
    Absent,
    Present { bytes: Vec<u8> },
    Failed,
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncKeyItemDto {
    Absent,
    Present { payload: Vec<u8> },
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncCreateOutcomeDto {
    Created,
    AlreadyExists,
    Ambiguous,
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncKeyWriteDto {
    Added,
    Exists { payload: Vec<u8> },
    Failed,
}

#[derive(Clone, uniffi::Enum)]
pub enum SyncReplyDto {
    Account {
        account: SyncAccountDto,
    },
    Probed {
        header: SyncFetchDto,
        key: SyncKeyItemDto,
    },
    KitConfirmed {
        genesis: String,
    },
    KitEntered {
        code: String,
    },
    Created {
        outcome: SyncCreateOutcomeDto,
    },
    Refetched {
        header: SyncFetchDto,
    },
    KeyWritten {
        result: SyncKeyWriteDto,
    },
    AccountChanged,
}

#[derive(Clone, uniffi::Enum)]
pub enum SyncEventDto {
    Start,
    TurnOn,
    Reprobe,
    TurnOff,
    Forget,
    StopCreating,
    AbandonCreating,
    AccountChanged,
    Reply {
        epoch: u64,
        action_id: u64,
        reply: SyncReplyDto,
    },
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncActionDto {
    None,
    CheckAccount,
    /// Fetch `h` and read the Keychain item; `account` is the expected account hash.
    Probe {
        account: String,
    },
    ShowKit {
        kit: SyncKitDto,
        genesis: String,
    },
    CreateHeader {
        account: String,
        bytes: Vec<u8>,
    },
    RefetchHeader {
        account: String,
    },
    /// Add the Keychain item, under the expected `account`.
    WriteKey {
        payload: Vec<u8>,
        account: String,
    },
    AskForKit,
}

/// The recovery kit, for showing and printing.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncKitDto {
    pub code: String,
    pub library_id: String,
    pub generation: u32,
    /// When the library was created (Unix ms), when known.
    pub created_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncUnavailableDto {
    NoAccount,
    Restricted,
    TemporarilyUnavailable,
    NotInThisVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncPauseDto {
    AccountChanged,
    SignedOut,
    HeaderChanged,
    UpdateRequired,
    KeyConflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncWrongKeyDto {
    KeyDoesNotOpen,
    KeyUnreadable,
    KitForAnotherLibrary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncKitErrorDto {
    Malformed,
    BadCheck,
    UnsupportedGeneration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncStateDto {
    Off,
    CheckingAccount,
    Unavailable { reason: SyncUnavailableDto },
    Probing,
    Creating,
    Seeding,
    AwaitingSeed,
    AwaitingKey { kit_error: Option<SyncKitErrorDto> },
    Joining,
    Refused,
    WrongKey { reason: SyncWrongKeyDto },
    LibraryMissing,
    Paused { reason: SyncPauseDto },
    Active,
}

#[derive(Clone, uniffi::Record)]
pub struct SyncStepDto {
    pub epoch: u64,
    pub action_id: u64,
    pub state: SyncStateDto,
    pub action: SyncActionDto,
    /// The event didn't match the outstanding action; nothing changed.
    pub ignored: bool,
    /// Whether **Stop Creating Library** applies (nothing can have reached iCloud).
    pub can_stop_creating: bool,
    /// Whether **Abandon Library Creation** applies (a create may have reached iCloud).
    pub can_abandon_creating: bool,
    /// Whether this device holds a library or an intent that **Forget** would clear.
    pub has_enrollment: bool,
}

// ── Conversions ────────────────────────────────────────────────────

fn fetch(dto: SyncFetchDto) -> Fetch {
    match dto {
        SyncFetchDto::Absent => Fetch::Absent,
        SyncFetchDto::Present { bytes } => Fetch::Present(bytes),
        SyncFetchDto::Failed => Fetch::Failed,
    }
}

fn reply(dto: SyncReplyDto) -> Result<Reply, FondError> {
    let bad = |what: &str| FondError::InvalidArgument {
        message: format!("invalid {what}"),
    };
    Ok(match dto {
        SyncReplyDto::Account { account } => Reply::Account(match account {
            SyncAccountDto::Available {
                container_id,
                user_record_name,
            } => Account::Available(enrollment::account_hash(&container_id, &user_record_name)),
            SyncAccountDto::NoAccount => Account::NoAccount,
            SyncAccountDto::Restricted => Account::Restricted,
            SyncAccountDto::TemporarilyUnavailable => Account::TemporarilyUnavailable,
            SyncAccountDto::CouldNotDetermine => Account::CouldNotDetermine,
            SyncAccountDto::NotInThisVersion => Account::NotInThisVersion,
        }),
        SyncReplyDto::Probed { header, key } => Reply::Probed {
            header: fetch(header),
            key: match key {
                SyncKeyItemDto::Absent => KeyItem::Absent,
                SyncKeyItemDto::Present { payload } => KeyItem::Present(Zeroizing::new(payload)),
                SyncKeyItemDto::Failed => KeyItem::Failed,
            },
        },
        SyncReplyDto::KitConfirmed { genesis } => Reply::KitConfirmed {
            genesis: uuid::Uuid::parse_str(&genesis).map_err(|_| bad("genesis"))?,
        },
        SyncReplyDto::KitEntered { code } => Reply::KitEntered(Zeroizing::new(code)),
        SyncReplyDto::Created { outcome } => Reply::Created(match outcome {
            SyncCreateOutcomeDto::Created => CreateOutcome::Created,
            SyncCreateOutcomeDto::AlreadyExists => CreateOutcome::AlreadyExists,
            SyncCreateOutcomeDto::Ambiguous => CreateOutcome::Ambiguous,
        }),
        SyncReplyDto::Refetched { header } => Reply::Refetched(fetch(header)),
        SyncReplyDto::KeyWritten { result } => Reply::KeyWritten(match result {
            SyncKeyWriteDto::Added => KeyWrite::Added,
            SyncKeyWriteDto::Exists { payload } => KeyWrite::Exists(Zeroizing::new(payload)),
            SyncKeyWriteDto::Failed => KeyWrite::Failed,
        }),
        SyncReplyDto::AccountChanged => Reply::AccountChanged,
    })
}

fn event(dto: SyncEventDto) -> Result<Event, FondError> {
    Ok(match dto {
        SyncEventDto::Start => Event::Start,
        SyncEventDto::TurnOn => Event::TurnOn,
        SyncEventDto::Reprobe => Event::Reprobe,
        SyncEventDto::TurnOff => Event::TurnOff,
        SyncEventDto::Forget => Event::Forget,
        SyncEventDto::StopCreating => Event::StopCreating,
        SyncEventDto::AbandonCreating => Event::AbandonCreating,
        SyncEventDto::AccountChanged => Event::AccountChanged,
        SyncEventDto::Reply {
            epoch,
            action_id,
            reply: r,
        } => Event::Reply {
            epoch,
            action_id,
            reply: reply(r)?,
        },
    })
}

fn kit_error(e: KitError) -> SyncKitErrorDto {
    match e {
        KitError::Malformed => SyncKitErrorDto::Malformed,
        KitError::BadCheck => SyncKitErrorDto::BadCheck,
        KitError::UnsupportedGeneration => SyncKitErrorDto::UnsupportedGeneration,
    }
}

fn state(s: State) -> SyncStateDto {
    match s {
        State::Off => SyncStateDto::Off,
        State::CheckingAccount => SyncStateDto::CheckingAccount,
        State::Unavailable(r) => SyncStateDto::Unavailable {
            reason: match r {
                UnavailableReason::NoAccount => SyncUnavailableDto::NoAccount,
                UnavailableReason::Restricted => SyncUnavailableDto::Restricted,
                UnavailableReason::TemporarilyUnavailable => {
                    SyncUnavailableDto::TemporarilyUnavailable
                }
                UnavailableReason::NotInThisVersion => SyncUnavailableDto::NotInThisVersion,
            },
        },
        State::Probing => SyncStateDto::Probing,
        State::Creating => SyncStateDto::Creating,
        State::Seeding => SyncStateDto::Seeding,
        State::AwaitingSeed => SyncStateDto::AwaitingSeed,
        State::AwaitingKey(e) => SyncStateDto::AwaitingKey {
            kit_error: e.map(kit_error),
        },
        State::Joining => SyncStateDto::Joining,
        State::Refused => SyncStateDto::Refused,
        State::WrongKey(r) => SyncStateDto::WrongKey {
            reason: match r {
                WrongKeyReason::KeyDoesNotOpen => SyncWrongKeyDto::KeyDoesNotOpen,
                WrongKeyReason::KeyUnreadable => SyncWrongKeyDto::KeyUnreadable,
                WrongKeyReason::KitForAnotherLibrary => SyncWrongKeyDto::KitForAnotherLibrary,
            },
        },
        State::LibraryMissing => SyncStateDto::LibraryMissing,
        State::Paused(r) => SyncStateDto::Paused {
            reason: match r {
                PauseReason::AccountChanged => SyncPauseDto::AccountChanged,
                PauseReason::SignedOut => SyncPauseDto::SignedOut,
                PauseReason::HeaderChanged => SyncPauseDto::HeaderChanged,
                PauseReason::UpdateRequired => SyncPauseDto::UpdateRequired,
                PauseReason::KeyConflict => SyncPauseDto::KeyConflict,
            },
        },
        State::Active => SyncStateDto::Active,
    }
}

fn action(a: Action) -> SyncActionDto {
    match a {
        Action::None => SyncActionDto::None,
        Action::CheckAccount => SyncActionDto::CheckAccount,
        Action::Probe { account } => SyncActionDto::Probe {
            account: hex(&account),
        },
        Action::ShowKit {
            code,
            library_id,
            generation,
            created_ms,
            genesis,
        } => SyncActionDto::ShowKit {
            kit: SyncKitDto {
                code: code.to_string(),
                library_id: library_id.to_string(),
                generation,
                created_ms: Some(created_ms),
            },
            genesis: genesis.to_string(),
        },
        Action::CreateHeader { account, bytes } => SyncActionDto::CreateHeader {
            account: hex(&account),
            bytes,
        },
        Action::RefetchHeader { account } => SyncActionDto::RefetchHeader {
            account: hex(&account),
        },
        Action::WriteKey { payload, account } => SyncActionDto::WriteKey {
            payload: payload.to_vec(),
            account: hex(&account),
        },
        Action::AskForKit => SyncActionDto::AskForKit,
    }
}

// ── The vault as the engine's store ───────────────────────────────

struct VaultStore<'a>(&'a Vault);

fn failure(e: impl std::fmt::Display) -> StoreFailure {
    StoreFailure(e.to_string())
}

impl Store for VaultStore<'_> {
    fn opted_in(&self) -> Result<bool, StoreFailure> {
        Ok(self.0.sync_opt_in().map_err(failure)? == Some(true))
    }
    fn populated(&self) -> Result<bool, StoreFailure> {
        self.0.is_populated().map_err(failure)
    }
    fn load(&self) -> Result<Persisted, StoreFailure> {
        match self.0.sync_enrollment().map_err(failure)? {
            None => Ok(Persisted::default()),
            Some(text) => Persisted::from_json(&text)
                .ok_or_else(|| StoreFailure("the sync enrollment state is damaged".into())),
        }
    }
    fn commit(&mut self, state: &Persisted, opt_in: Option<bool>) -> Result<(), StoreFailure> {
        let text = (!state.is_empty()).then(|| state.to_json());
        self.0
            .commit_sync_enrollment(text.as_ref().map(|t| t.as_str()), opt_in)
            .map_err(failure)
    }
}

#[uniffi::export]
impl FondVault {
    /// Feed one enrollment event; returns the next state and the one action
    /// to perform. Commits before returning.
    pub fn sync_step(
        &self,
        engine: Arc<SyncEngine>,
        event_dto: SyncEventDto,
    ) -> Result<SyncStepDto, FondError> {
        let event = event(event_dto)?;
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            let mut engine = engine.inner.lock().unwrap_or_else(|p| p.into_inner());
            let mut store = VaultStore(ctx.db);
            let step = engine
                .step(&mut store, event)
                .map_err(|e| FondError::Internal {
                    message: e.to_string(),
                })?;
            let persisted = store
                .load()
                .map_err(|e| FondError::Internal { message: e.0 })?;
            let create = persisted.create.as_ref();
            Ok(SyncStepDto {
                epoch: step.epoch,
                action_id: step.action_id,
                state: state(step.state),
                action: action(step.action),
                ignored: step.ignored,
                can_stop_creating: create.is_some_and(|c| !c.create_sent),
                can_abandon_creating: create.is_some_and(|c| c.create_sent),
                has_enrollment: !persisted.is_empty(),
            })
        })
    }

    /// The recovery kit for the Keychain item's payload, to show it again
    /// (after a fresh authentication). Refused unless it is the pinned library's.
    pub fn sync_recovery_kit(&self, payload: Vec<u8>) -> Result<SyncKitDto, FondError> {
        let payload = Zeroizing::new(payload);
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            let key =
                RootKey::from_payload(&payload).ok_or_else(|| FondError::InvalidArgument {
                    message: "the sync key isn't one fond can read".into(),
                })?;
            let persisted = VaultStore(ctx.db)
                .load()
                .map_err(|e| FondError::Internal { message: e.0 })?;
            let Some(pin) = persisted.pin else {
                return Err(FondError::InvalidArgument {
                    message: "this device isn't part of a synced library".into(),
                });
            };
            // The key must open the pinned `h`, not just name its library.
            let Some(created) = enrollment::verify_pinned_key(&key, &pin) else {
                return Err(FondError::InvalidArgument {
                    message: "the key in iCloud Keychain doesn't open this device's library".into(),
                });
            };
            Ok(SyncKitDto {
                code: encode_kit(&key).to_string(),
                library_id: key.library_id.to_string(),
                generation: key.generation,
                created_ms: Some(created),
            })
        })
    }
}
