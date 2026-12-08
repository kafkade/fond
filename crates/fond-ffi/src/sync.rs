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
//!
//! Uploads and the inbox (#187) cross as opaque records only: a CloudKit
//! record type, a keyed-PRF record name, and ciphertext. Swift never sees an
//! op, an entity ID, or a key that opens them.

use std::sync::{Arc, Mutex};

use fond_store::vault::Vault;
use fond_sync::batch::{ReceiveOutcome, Record, ReplaceOutcome, SaveOutcome};
use fond_sync::enrollment::{
    self, Account, Action, AssetsTaken, CreateOutcome, Engine, Event, Fetch, FetchResult,
    JoinOutcome, JoinWork, KeyItem, KeyWrite, PauseReason, Persisted, Phase, Progress, Reply,
    State, Store, StoreFailure, TakeOutcome, UnavailableReason, Work, WrongKeyReason,
};
use fond_sync::envelope::Kind;
use fond_sync::header::Seed;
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

/// A CloudKit record type (ADR-025 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncRecordTypeDto {
    /// `H`, the library header.
    Header,
    /// `E`, an op batch.
    Batch,
    /// `D`, a stream head.
    Head,
    /// `A`, an asset (uploaded as a `CKAsset`).
    Asset,
}

/// An opaque record: its type, its keyed-PRF name, and its ciphertext.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncRecordDto {
    pub record_type: SyncRecordTypeDto,
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncSaveOutcomeDto {
    Saved,
    /// A record already exists under that name; these are its bytes.
    Exists {
        bytes: Vec<u8>,
    },
    /// Not saved, or unknown (timeout, network, quota).
    Failed,
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncReplaceOutcomeDto {
    Replaced,
    /// iCloud doesn't hold the expected record; `current` is what it holds.
    Conflict {
        current: Option<Vec<u8>>,
    },
    /// Not replaced, or unknown.
    Failed,
}

/// What a fetched record became.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncReceiveOutcomeDto {
    Stored,
    Duplicate,
    Own,
    Ignored,
    /// Couldn't be authenticated or attributed: skipped, reported.
    Unreadable,
    /// Written by a newer fond: kept; sync must pause (R-17).
    Unsupported,
    /// Authenticated but invalid: kept as evidence.
    Invalid,
    /// Conflicts with a known record: kept as evidence.
    Fork,
}

/// A page of the zone's change feed.
#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncChangesDto {
    Changes {
        /// Changed records, opaque (asset records may be left out).
        records: Vec<SyncRecordDto>,
        /// Names of records reported deleted.
        deleted: Vec<String>,
        /// The token to resume from.
        token: Vec<u8>,
        /// More changes are waiting.
        more: bool,
    },
    /// The token expired: the engine re-enumerates from the start.
    TokenExpired,
    /// Couldn't fetch; never read as "no changes".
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
    /// Outcomes of a `Save`, in the order issued.
    Saved {
        outcomes: Vec<SyncSaveOutcomeDto>,
    },
    Replaced {
        outcome: SyncReplaceOutcomeDto,
    },
    Fetched {
        changes: SyncChangesDto,
    },
    /// Asset records in the order asked (`None`: not in iCloud); `records`
    /// is `None` when the fetch failed.
    AssetsFetched {
        records: Option<Vec<Option<Vec<u8>>>>,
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
    /// Create-only saves under the expected `account`. The records don't
    /// depend on each other; report each one, in order.
    Save {
        account: String,
        records: Vec<SyncRecordDto>,
    },
    /// Replace `record` (same type and name) only if iCloud holds exactly
    /// `current` (`None`: no record), under the expected `account`.
    Replace {
        account: String,
        record: SyncRecordDto,
        current: Option<Vec<u8>>,
    },
    /// Fetch the zone's changes since `token` (`None`: from the start),
    /// under the expected `account`.
    FetchChanges {
        account: String,
        token: Option<Vec<u8>>,
    },
    /// Fetch these asset records (`A`) by name, under the expected `account`.
    FetchAssets {
        account: String,
        names: Vec<String>,
    },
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
    Diverged,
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
        SyncReplyDto::Saved { outcomes } => Reply::Saved(
            outcomes
                .into_iter()
                .map(|o| match o {
                    SyncSaveOutcomeDto::Saved => SaveOutcome::Saved,
                    SyncSaveOutcomeDto::Exists { bytes } => SaveOutcome::Exists(bytes),
                    SyncSaveOutcomeDto::Failed => SaveOutcome::Failed,
                })
                .collect(),
        ),
        SyncReplyDto::Replaced { outcome } => Reply::Replaced(match outcome {
            SyncReplaceOutcomeDto::Replaced => ReplaceOutcome::Replaced,
            SyncReplaceOutcomeDto::Conflict { current } => ReplaceOutcome::Conflict(current),
            SyncReplaceOutcomeDto::Failed => ReplaceOutcome::Failed,
        }),
        SyncReplyDto::Fetched { changes } => Reply::Fetched(match changes {
            SyncChangesDto::Changes {
                records,
                deleted,
                token,
                more,
            } => FetchResult::Changes {
                records: records.into_iter().map(record).collect(),
                deleted,
                token,
                more,
            },
            SyncChangesDto::TokenExpired => FetchResult::TokenExpired,
            SyncChangesDto::Failed => FetchResult::Failed,
        }),
        SyncReplyDto::AssetsFetched { records } => Reply::AssetsFetched(records),
        SyncReplyDto::AccountChanged => Reply::AccountChanged,
    })
}

fn record_dto(r: Record) -> SyncRecordDto {
    SyncRecordDto {
        record_type: match r.kind {
            Kind::Header => SyncRecordTypeDto::Header,
            Kind::Batch => SyncRecordTypeDto::Batch,
            Kind::Head => SyncRecordTypeDto::Head,
            Kind::Asset => SyncRecordTypeDto::Asset,
        },
        name: r.name,
        bytes: r.bytes,
    }
}

fn record(dto: SyncRecordDto) -> Record {
    Record {
        kind: match dto.record_type {
            SyncRecordTypeDto::Header => Kind::Header,
            SyncRecordTypeDto::Batch => Kind::Batch,
            SyncRecordTypeDto::Head => Kind::Head,
            SyncRecordTypeDto::Asset => Kind::Asset,
        },
        name: dto.name,
        bytes: dto.bytes,
    }
}

fn receive_outcome(o: ReceiveOutcome) -> SyncReceiveOutcomeDto {
    match o {
        ReceiveOutcome::Stored => SyncReceiveOutcomeDto::Stored,
        ReceiveOutcome::Duplicate => SyncReceiveOutcomeDto::Duplicate,
        ReceiveOutcome::Own => SyncReceiveOutcomeDto::Own,
        ReceiveOutcome::Ignored => SyncReceiveOutcomeDto::Ignored,
        ReceiveOutcome::Unreadable(_) => SyncReceiveOutcomeDto::Unreadable,
        ReceiveOutcome::Unsupported => SyncReceiveOutcomeDto::Unsupported,
        ReceiveOutcome::Invalid(_) => SyncReceiveOutcomeDto::Invalid,
        ReceiveOutcome::Fork => SyncReceiveOutcomeDto::Fork,
    }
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
                PauseReason::Diverged => SyncPauseDto::Diverged,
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
        Action::Save { account, records } => SyncActionDto::Save {
            account: hex(&account),
            records: records.into_iter().map(record_dto).collect(),
        },
        Action::Replace {
            account,
            record,
            current,
        } => SyncActionDto::Replace {
            account: hex(&account),
            record: record_dto(record),
            current,
        },
        Action::FetchChanges { account, token } => SyncActionDto::FetchChanges {
            account: hex(&account),
            token,
        },
        Action::FetchAssets { account, names } => SyncActionDto::FetchAssets {
            account: hex(&account),
            names,
        },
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
    fn next_upload(
        &mut self,
        key: &RootKey,
        stream: uuid::Uuid,
        phase: Phase,
        mark: &mut Option<i64>,
    ) -> Result<Work, StoreFailure> {
        self.0
            .sync_next_upload(key, stream, phase, mark)
            .map_err(failure)
    }
    fn record_saves(
        &mut self,
        stream: uuid::Uuid,
        records: &[Record],
        outcomes: &[SaveOutcome],
    ) -> Result<Progress, StoreFailure> {
        self.0
            .sync_record_saves(stream, records, outcomes)
            .map_err(failure)
    }
    fn record_head(
        &mut self,
        key: &RootKey,
        stream: uuid::Uuid,
        issued: &Record,
        outcome: &ReplaceOutcome,
    ) -> Result<Progress, StoreFailure> {
        self.0
            .sync_record_head(key, stream, &issued.bytes, outcome)
            .map_err(failure)
    }
    fn finish_seed(&mut self, state: &Persisted, stream: uuid::Uuid) -> Result<(), StoreFailure> {
        self.0
            .sync_finish_seed(&state.to_json(), stream)
            .map_err(failure)
    }
    fn zone_token(&self) -> Result<Option<Vec<u8>>, StoreFailure> {
        self.0.sync_zone_token().map_err(failure)
    }
    fn clear_zone_token(&mut self) -> Result<(), StoreFailure> {
        self.0.sync_clear_zone_token().map_err(failure)
    }
    fn take_changes(
        &mut self,
        key: &RootKey,
        own: Option<uuid::Uuid>,
        watch: uuid::Uuid,
        records: &[Record],
        token: &[u8],
    ) -> Result<TakeOutcome, StoreFailure> {
        self.0
            .sync_take_changes(key, own, watch, records, token)
            .map_err(failure)
    }
    fn join_next(
        &mut self,
        key: &RootKey,
        genesis: uuid::Uuid,
        seed: &Seed,
    ) -> Result<JoinWork, StoreFailure> {
        self.0.sync_join_next(key, genesis, seed).map_err(failure)
    }
    fn take_assets(
        &mut self,
        key: &RootKey,
        names: &[String],
        records: &[Option<Vec<u8>>],
    ) -> Result<AssetsTaken, StoreFailure> {
        self.0
            .sync_take_assets(key, names, records)
            .map_err(failure)
    }
    fn finish_join(
        &mut self,
        key: &RootKey,
        state: &Persisted,
        stream: uuid::Uuid,
        genesis: uuid::Uuid,
        seed: &Seed,
    ) -> Result<JoinOutcome, StoreFailure> {
        self.0
            .sync_finish_join(key, &state.to_json(), stream, genesis, seed)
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

    /// Take records fetched from iCloud into the inbox (opaque in, outcomes
    /// out). Only while `engine` holds a key verified against this vault's
    /// pinned library, under the pinned account, with sync on.
    pub fn sync_receive(
        &self,
        engine: Arc<SyncEngine>,
        records: Vec<SyncRecordDto>,
    ) -> Result<Vec<SyncReceiveOutcomeDto>, FondError> {
        let records: Vec<Record> = records.into_iter().map(record).collect();
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            let engine = engine.inner.lock().unwrap_or_else(|p| p.into_inner());
            let store = VaultStore(ctx.db);
            let refused = || FondError::InvalidArgument {
                message: "sync isn't connected to this device's library".into(),
            };
            if !store
                .opted_in()
                .map_err(|e| FondError::Internal { message: e.0 })?
            {
                return Err(refused());
            }
            let persisted = store
                .load()
                .map_err(|e| FondError::Internal { message: e.0 })?;
            let (Some(pin), Some((key, account))) = (&persisted.pin, engine.verified_key()) else {
                return Err(refused());
            };
            if account != pin.account || enrollment::verify_pinned_key(key, pin).is_none() {
                return Err(refused());
            }
            let outcomes = ctx
                .db
                .sync_receive(key, persisted.own_stream(), &records)
                .map_err(|e| FondError::Internal {
                    message: e.to_string(),
                })?;
            Ok(outcomes.into_iter().map(receive_outcome).collect())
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
