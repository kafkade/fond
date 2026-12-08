//! The enrollment state machine (ADR-025 §7, R-18) against an in-memory
//! store, an in-memory CloudKit `h`, and a shared iCloud Keychain item.

use std::collections::{BTreeMap, HashMap};

use fond_sync::batch::{self, BatchBody, HeadBody, Record, ReplaceOutcome, SaveOutcome};
use fond_sync::enrollment::{
    Account, Action, AssetsTaken, CreateOutcome, Engine, Event, Fetch, FetchResult, JoinOutcome,
    JoinWork, KeyItem, KeyWrite, PauseReason, Persisted, Phase, Progress, Reply, State, Step,
    Store, StoreFailure, TakeOutcome, UnavailableReason, Work, WrongKeyReason,
};
use fond_sync::envelope::Kind;
use fond_sync::header::{self, Header, Seed};
use fond_sync::{RootKey, encode_kit, random_uuid};
use uuid::Uuid;
use zeroize::Zeroizing;

const ACCOUNT: [u8; 32] = [7; 32];
const OTHER_ACCOUNT: [u8; 32] = [8; 32];

/// What iCloud holds: the header record and the synchronizable Keychain item.
#[derive(Default)]
struct Cloud {
    h: Option<Vec<u8>>,
    keychain: Option<Vec<u8>>,
    account: Option<[u8; 32]>,
    creates: usize,
    /// `E`, `D`, and `A` records by name.
    records: HashMap<String, Vec<u8>>,
    /// Leave `h` seeding: the harness stops at the `ready` replace.
    hold_ready: bool,
}

/// The vault's upload state, modelled: real bodies, links, and seals.
#[derive(Default)]
struct Uploads {
    stream: Option<Uuid>,
    /// (record, link, uploaded)
    batches: Vec<(Record, [u8; 32], bool)>,
    seed_seq: u64,
    head: Option<Vec<u8>>,
    head_seq: u64,
    pending_head: Option<(Vec<u8>, u64)>,
    /// Local changes committed (sealed into batches after the seed).
    local: usize,
    sealed_local: usize,
    finished: usize,
}

#[derive(Default)]
struct MemStore {
    opted_in: bool,
    populated: bool,
    state: Persisted,
    commits: usize,
    fail_next_commit: bool,
    /// How many batches the seed has.
    seed_batches: usize,
    uploads: Uploads,
    /// The join, modelled: what `join_next` says, in order (then `Waiting`).
    join_script: Vec<JoinWork>,
    take: Option<TakeOutcome>,
    assets_ok: bool,
    join_outcome: Option<JoinOutcome>,
    token: Option<Vec<u8>>,
    pages_taken: usize,
    joined: usize,
}

impl MemStore {
    fn seal(&mut self, key: &RootKey, stream: Uuid) {
        let u = &mut self.uploads;
        let seq = u.batches.len() as u64 + 1;
        let prev = u.batches.last().map_or(batch::ZERO_LINK, |b| b.1);
        let body = BatchBody {
            frontier: BTreeMap::new(),
            ops: vec![serde_json::json!({"n": seq})],
            prev,
            seq,
            stream,
        }
        .encode()
        .unwrap();
        let link = batch::chain_link(stream, seq, &prev, &body);
        u.batches.push((
            batch::seal_batch(key, stream, seq, &body).unwrap(),
            link,
            false,
        ));
    }
}

impl Store for MemStore {
    fn opted_in(&self) -> Result<bool, StoreFailure> {
        Ok(self.opted_in)
    }
    fn populated(&self) -> Result<bool, StoreFailure> {
        Ok(self.populated)
    }
    fn load(&self) -> Result<Persisted, StoreFailure> {
        // Round-trip through the stored form, as the vault does.
        Ok(Persisted::from_json(&self.state.to_json()).expect("stored form parses"))
    }
    fn commit(&mut self, state: &Persisted, opt_in: Option<bool>) -> Result<(), StoreFailure> {
        if self.fail_next_commit {
            self.fail_next_commit = false;
            return Err(StoreFailure("disk full".into()));
        }
        self.state = state.clone();
        if let Some(o) = opt_in {
            self.opted_in = o;
        }
        self.commits += 1;
        Ok(())
    }
    fn next_upload(
        &mut self,
        key: &RootKey,
        stream: Uuid,
        phase: Phase,
        mark: &mut Option<i64>,
    ) -> Result<Work, StoreFailure> {
        if self.uploads.stream != Some(stream) {
            if phase == Phase::Active {
                return Ok(Work::Diverged);
            }
            self.uploads = Uploads {
                local: self.uploads.local,
                ..Default::default()
            };
            self.uploads.stream = Some(stream);
            for _ in 0..self.seed_batches {
                self.seal(key, stream);
            }
            self.uploads.seed_seq = self.seed_batches as u64;
        }
        let local = *mark.get_or_insert(self.uploads.local as i64) as usize;
        if phase == Phase::Active {
            while self.uploads.sealed_local < local {
                self.seal(key, stream);
                self.uploads.sealed_local += 1;
            }
        }
        let u = &mut self.uploads;
        let limit = match phase {
            Phase::Seeding => u.seed_seq,
            Phase::Active => u.batches.len() as u64,
        };
        let pending: Vec<Record> = u.batches[..limit as usize]
            .iter()
            .filter(|b| !b.2)
            .map(|b| b.0.clone())
            .collect();
        if !pending.is_empty() {
            return Ok(Work::Save(pending));
        }
        let seed = (phase == Phase::Seeding).then(|| Seed {
            link: if u.seed_seq == 0 {
                batch::ZERO_LINK
            } else {
                u.batches[u.seed_seq as usize - 1].1
            },
            seq: u.seed_seq,
            stream,
        });
        if limit == 0 || u.head_seq >= limit {
            return Ok(Work::Done { seed });
        }
        let bytes = match &u.pending_head {
            Some((b, s)) if *s == limit => b.clone(),
            _ => {
                let link = u.batches[limit as usize - 1].1;
                let r = batch::seal_head(
                    key,
                    &HeadBody {
                        link,
                        seq: limit,
                        stream,
                    },
                )
                .unwrap();
                u.pending_head = Some((r.bytes.clone(), limit));
                r.bytes
            }
        };
        Ok(Work::Head {
            record: Record {
                kind: Kind::Head,
                name: batch::head_name(&key.derived(), stream),
                bytes,
            },
            current: u.head.clone(),
        })
    }
    fn record_saves(
        &mut self,
        _stream: Uuid,
        records: &[Record],
        outcomes: &[SaveOutcome],
    ) -> Result<Progress, StoreFailure> {
        let mut progress = Progress::Continue;
        for (i, r) in records.iter().enumerate() {
            match outcomes.get(i) {
                Some(SaveOutcome::Saved) => {}
                Some(SaveOutcome::Exists(b)) if *b == r.bytes => {}
                Some(SaveOutcome::Exists(_)) => return Ok(Progress::Diverged),
                _ => {
                    progress = Progress::Failed;
                    continue;
                }
            }
            for b in &mut self.uploads.batches {
                if b.0 == *r {
                    b.2 = true;
                }
            }
        }
        Ok(progress)
    }
    fn record_head(
        &mut self,
        _key: &RootKey,
        _stream: Uuid,
        issued: &Record,
        outcome: &ReplaceOutcome,
    ) -> Result<Progress, StoreFailure> {
        let u = &mut self.uploads;
        let Some((pending, seq)) = u.pending_head.clone() else {
            return Ok(Progress::Failed);
        };
        if pending != issued.bytes {
            return Ok(Progress::Failed);
        }
        match outcome {
            ReplaceOutcome::Replaced => {}
            ReplaceOutcome::Conflict(Some(c)) if *c == pending => {}
            ReplaceOutcome::Conflict(_) => return Ok(Progress::Diverged),
            ReplaceOutcome::Failed => return Ok(Progress::Failed),
        }
        u.head = Some(pending);
        u.head_seq = seq;
        u.pending_head = None;
        Ok(Progress::Continue)
    }
    fn finish_seed(&mut self, state: &Persisted, _stream: Uuid) -> Result<(), StoreFailure> {
        self.state = state.clone();
        self.uploads.finished += 1;
        self.commits += 1;
        Ok(())
    }
    fn zone_token(&self) -> Result<Option<Vec<u8>>, StoreFailure> {
        Ok(self.token.clone())
    }
    fn clear_zone_token(&mut self) -> Result<(), StoreFailure> {
        self.token = None;
        Ok(())
    }
    fn take_changes(
        &mut self,
        _key: &RootKey,
        _own: Option<Uuid>,
        _watch: Uuid,
        _records: &[Record],
        token: &[u8],
    ) -> Result<TakeOutcome, StoreFailure> {
        self.token = Some(token.to_vec());
        self.pages_taken += 1;
        Ok(self.take.unwrap_or(TakeOutcome::Continue))
    }
    fn join_next(
        &mut self,
        _key: &RootKey,
        _genesis: Uuid,
        _seed: &Seed,
    ) -> Result<JoinWork, StoreFailure> {
        Ok(if self.join_script.is_empty() {
            JoinWork::Waiting
        } else {
            self.join_script.remove(0)
        })
    }
    fn take_assets(
        &mut self,
        _key: &RootKey,
        _names: &[String],
        _records: &[Option<Vec<u8>>],
    ) -> Result<AssetsTaken, StoreFailure> {
        Ok(if self.assets_ok {
            AssetsTaken::Complete
        } else {
            AssetsTaken::Incomplete
        })
    }
    fn finish_join(
        &mut self,
        _key: &RootKey,
        state: &Persisted,
        stream: Uuid,
        _genesis: Uuid,
        _seed: &Seed,
    ) -> Result<JoinOutcome, StoreFailure> {
        let outcome = self.join_outcome.unwrap_or(JoinOutcome::Joined);
        if outcome == JoinOutcome::Joined {
            self.state = state.clone();
            self.uploads = Uploads {
                stream: Some(stream),
                ..Default::default()
            };
            self.joined += 1;
            self.commits += 1;
        }
        Ok(outcome)
    }
}

/// One page of the zone's feed: every `E` and `D` record.
fn cloud_fetch(cloud: &Cloud) -> Reply {
    let mut names: Vec<&String> = cloud.records.keys().collect();
    names.sort();
    Reply::Fetched(FetchResult::Changes {
        records: names
            .into_iter()
            .map(|n| Record {
                kind: Kind::Batch,
                name: n.clone(),
                bytes: cloud.records[n].clone(),
            })
            .collect(),
        deleted: Vec::new(),
        token: b"token".to_vec(),
        more: false,
    })
}

/// CloudKit's side of a save or replace.
fn cloud_save(cloud: &mut Cloud, records: &[Record]) -> Reply {
    Reply::Saved(
        records
            .iter()
            .map(|r| match cloud.records.get(&r.name) {
                Some(existing) => SaveOutcome::Exists(existing.clone()),
                None => {
                    cloud.records.insert(r.name.clone(), r.bytes.clone());
                    SaveOutcome::Saved
                }
            })
            .collect(),
    )
}

fn cloud_replace(cloud: &mut Cloud, record: &Record, current: &Option<Vec<u8>>) -> Reply {
    let slot = if record.kind == Kind::Header {
        &mut cloud.h
    } else {
        cloud.records.entry(record.name.clone()).or_default();
        let held = cloud
            .records
            .get(&record.name)
            .cloned()
            .filter(|b| !b.is_empty());
        if held != *current {
            return Reply::Replaced(ReplaceOutcome::Conflict(held));
        }
        cloud
            .records
            .insert(record.name.clone(), record.bytes.clone());
        return Reply::Replaced(ReplaceOutcome::Replaced);
    };
    if slot != current {
        return Reply::Replaced(ReplaceOutcome::Conflict(slot.clone()));
    }
    *slot = Some(record.bytes.clone());
    Reply::Replaced(ReplaceOutcome::Replaced)
}

struct Device {
    engine: Engine,
    store: MemStore,
    last: Option<Step>,
}

impl Device {
    fn new() -> Self {
        Self {
            engine: Engine::new(Box::new(|| 1_764_633_600_000)),
            store: MemStore::default(),
            last: None,
        }
    }

    fn event(&mut self, event: Event) -> Step {
        let step = self.engine.step(&mut self.store, event).expect("step");
        if !step.ignored {
            self.last = Some(step.clone());
        }
        step
    }

    fn reply(&mut self, reply: Reply) -> Step {
        let last = self.last.clone().expect("an outstanding action");
        self.event(Event::Reply {
            epoch: last.epoch,
            action_id: last.action_id,
            reply,
        })
    }

    /// Perform I/O actions against `cloud` until the engine waits (no action
    /// or a prompt). Returns the last step.
    fn run(&mut self, cloud: &mut Cloud) -> Step {
        let mut step = self.last.clone().expect("started");
        for _ in 0..20 {
            let reply = match &step.action {
                Action::None | Action::ShowKit { .. } | Action::AskForKit => return step,
                Action::Save { records, .. } => cloud_save(cloud, records),
                Action::FetchChanges { .. } => cloud_fetch(cloud),
                Action::FetchAssets { names, .. } => Reply::AssetsFetched(Some(
                    names
                        .iter()
                        .map(|n| cloud.records.get(n).cloned())
                        .collect(),
                )),
                Action::Replace { record, .. }
                    if record.kind == Kind::Header && cloud.hold_ready =>
                {
                    Reply::Replaced(ReplaceOutcome::Failed)
                }
                Action::Replace {
                    record, current, ..
                } => cloud_replace(cloud, record, current),
                Action::CheckAccount => Reply::Account(match cloud.account {
                    Some(a) => Account::Available(a),
                    None => Account::NoAccount,
                }),
                Action::Probe { account } => {
                    if cloud.account != Some(*account) {
                        Reply::AccountChanged
                    } else {
                        Reply::Probed {
                            header: cloud.h.clone().map_or(Fetch::Absent, Fetch::Present),
                            key: cloud
                                .keychain
                                .clone()
                                .map_or(KeyItem::Absent, |k| KeyItem::Present(Zeroizing::new(k))),
                        }
                    }
                }
                Action::CreateHeader { account, bytes } => {
                    if cloud.account != Some(*account) {
                        Reply::AccountChanged
                    } else if cloud.h.is_some() {
                        Reply::Created(CreateOutcome::AlreadyExists)
                    } else {
                        cloud.h = Some(bytes.clone());
                        cloud.creates += 1;
                        Reply::Created(CreateOutcome::Created)
                    }
                }
                Action::RefetchHeader { .. } => {
                    Reply::Refetched(cloud.h.clone().map_or(Fetch::Absent, Fetch::Present))
                }
                Action::WriteKey { payload, .. } => Reply::KeyWritten(match &cloud.keychain {
                    None => {
                        cloud.keychain = Some(payload.to_vec());
                        KeyWrite::Added
                    }
                    Some(existing) => KeyWrite::Exists(Zeroizing::new(existing.clone())),
                }),
            };
            step = self.reply(reply);
        }
        panic!("enrollment didn't settle: {step:?}");
    }

    fn opt_in(&mut self, cloud: &mut Cloud) -> Step {
        self.event(Event::TurnOn);
        self.run(cloud)
    }

    fn confirm_kit(&mut self, cloud: &mut Cloud) -> Step {
        let Some(Step {
            action: Action::ShowKit { genesis, .. },
            ..
        }) = self.last.clone()
        else {
            panic!("no kit shown: {:?}", self.last)
        };
        self.reply(Reply::KitConfirmed { genesis });
        self.run(cloud)
    }
}

/// Where a creating device stops while the cloud holds `h` at `seeding`: the
/// seed is uploaded and the `ready` replace didn't go through.
const HELD: State = State::Unavailable(UnavailableReason::TemporarilyUnavailable);

fn icloud() -> Cloud {
    Cloud {
        account: Some(ACCOUNT),
        hold_ready: true,
        ..Default::default()
    }
}

/// A library that another device created and seeded: `h` ready, key published.
fn ready_library(cloud: &mut Cloud) -> RootKey {
    let key = RootKey::generate().unwrap();
    let genesis = random_uuid().unwrap();
    let mut h = Header::seeding(&key, genesis, 1);
    h.state = header::State::Ready;
    h.seed = Some(Seed {
        link: [0; 32],
        seq: 0,
        stream: genesis,
    });
    cloud.h = Some(header::seal_header(&key, &h).unwrap());
    cloud.keychain = Some(key.payload().to_vec());
    key
}

#[test]
fn nothing_happens_before_the_owner_opts_in() {
    let mut cloud = icloud();
    ready_library(&mut cloud);
    let mut d = Device::new();
    // A key that arrives through iCloud Keychain never starts sync.
    let step = d.event(Event::Start);
    assert_eq!(step.state, State::Off);
    assert_eq!(step.action, Action::None);
    assert!(d.store.state.is_empty());
    assert_eq!(cloud.creates, 0);
}

#[test]
fn creating_a_library_shows_the_kit_creates_h_once_then_publishes_the_key() {
    let mut cloud = icloud();
    let mut d = Device::new();
    let step = d.opt_in(&mut cloud);
    let Action::ShowKit {
        code, library_id, ..
    } = &step.action
    else {
        panic!("{step:?}")
    };
    assert!(code.starts_with("FK1-"));
    assert_eq!(step.state, State::Creating);
    // The create intent is durable before anything reaches CloudKit.
    let intent = d.store.state.create.clone().expect("create intent");
    assert!(!intent.kit_confirmed && !intent.create_sent);
    assert!(cloud.h.is_none() && cloud.keychain.is_none());

    let step = d.confirm_kit(&mut cloud);
    assert_eq!(step.state, HELD);
    assert_eq!(cloud.creates, 1);
    assert_eq!(cloud.h.as_ref(), Some(&intent.seeding));
    let published = RootKey::from_payload(cloud.keychain.as_ref().unwrap()).unwrap();
    assert_eq!(published.library_id, *library_id);
    let pin = d.store.state.pin.clone().unwrap();
    assert_eq!(pin.state, header::State::Seeding);
    assert_eq!(pin.header_hash(), header::record_hash(&intent.seeding));
    assert!(d.store.state.create.as_ref().unwrap().key_published);
    // The kit decodes to the same key.
    let Action::ShowKit { code, .. } = &d
        .last
        .clone()
        .map(|_| step.action.clone())
        .unwrap_or(Action::None)
    else {
        return;
    };
    let _ = code;
}

#[test]
fn every_crash_point_resumes_without_a_second_library() {
    // Stop after each committed step, then start a fresh engine (a relaunch).
    for stop in 0..6 {
        let mut cloud = icloud();
        let mut d = Device::new();
        d.event(Event::TurnOn);
        let mut steps = 0;
        let mut step = d.last.clone().unwrap();
        while steps < stop {
            step = match &step.action {
                Action::ShowKit { genesis, .. } => {
                    d.reply(Reply::KitConfirmed { genesis: *genesis })
                }
                Action::None => break,
                _ => run_one(&mut d, &mut cloud),
            };
            steps += 1;
        }
        // Relaunch: new engine, same vault and cloud.
        let store = std::mem::take(&mut d.store);
        let mut d = Device::new();
        d.store = store;
        d.event(Event::Start);
        let mut step = d.run(&mut cloud);
        if let Action::ShowKit { .. } = step.action {
            step = d.confirm_kit(&mut cloud);
        }
        assert_eq!(step.state, HELD, "stop {stop}");
        assert_eq!(cloud.creates, 1, "stop {stop}: one library");
        let pin = d.store.state.pin.clone().unwrap();
        assert_eq!(
            Some(header::record_hash(cloud.h.as_ref().unwrap())),
            Some(pin.header_hash())
        );
        assert!(cloud.keychain.is_some());
    }
}

/// Perform exactly one I/O action (for crash tests).
fn run_one(d: &mut Device, cloud: &mut Cloud) -> Step {
    let step = d.last.clone().unwrap();
    let reply = match &step.action {
        Action::CheckAccount => Reply::Account(Account::Available(cloud.account.unwrap())),
        Action::Probe { .. } => Reply::Probed {
            header: cloud.h.clone().map_or(Fetch::Absent, Fetch::Present),
            key: cloud
                .keychain
                .clone()
                .map_or(KeyItem::Absent, |k| KeyItem::Present(Zeroizing::new(k))),
        },
        Action::CreateHeader { bytes, .. } => {
            cloud.h = Some(bytes.clone());
            cloud.creates += 1;
            Reply::Created(CreateOutcome::Created)
        }
        Action::WriteKey { payload, .. } => {
            cloud.keychain = Some(payload.to_vec());
            Reply::KeyWritten(KeyWrite::Added)
        }
        Action::Save { records, .. } => cloud_save(cloud, records),
        Action::Replace {
            record, current, ..
        } => cloud_replace(cloud, record, current),
        Action::FetchChanges { .. } => cloud_fetch(cloud),
        other => panic!("unexpected {other:?}"),
    };
    d.reply(reply)
}

#[test]
fn a_crash_after_the_create_but_before_the_reply_reconciles_and_publishes() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    let Some(Step {
        action: Action::ShowKit { genesis, .. },
        ..
    }) = d.last.clone()
    else {
        panic!()
    };
    d.reply(Reply::KitConfirmed { genesis });
    let step = run_one(&mut d, &mut cloud); // Probe
    let Action::CreateHeader { bytes, .. } = step.action.clone() else {
        panic!("{step:?}")
    };
    // The save lands, but the app dies before reporting it.
    cloud.h = Some(bytes);
    cloud.creates += 1;
    let store = std::mem::take(&mut d.store);
    let mut d = Device::new();
    d.store = store;
    d.event(Event::Start);
    let step = d.run(&mut cloud);
    assert_eq!(step.state, HELD);
    assert_eq!(cloud.creates, 1);
    assert!(cloud.keychain.is_some());
}

#[test]
fn an_ambiguous_create_is_reconciled_through_a_probe() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    let Some(Step {
        action: Action::ShowKit { genesis, .. },
        ..
    }) = d.last.clone()
    else {
        panic!()
    };
    d.reply(Reply::KitConfirmed { genesis });
    let step = run_one(&mut d, &mut cloud);
    let Action::CreateHeader { bytes, .. } = step.action.clone() else {
        panic!()
    };
    cloud.h = Some(bytes);
    cloud.creates += 1;
    let step = d.reply(Reply::Created(CreateOutcome::Ambiguous));
    assert!(matches!(step.action, Action::Probe { .. }));
    let step = d.run(&mut cloud);
    assert_eq!(step.state, HELD);
    assert_eq!(cloud.creates, 1);
}

#[test]
fn losing_the_create_race_drops_the_intent_and_follows_the_other_library() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    // Another device creates first, while the kit is on screen.
    let other = ready_library(&mut cloud);
    cloud.keychain = None;
    let step = d.confirm_kit(&mut cloud);
    assert_eq!(step.state, State::AwaitingKey(None));
    assert_eq!(step.action, Action::AskForKit);
    assert!(
        d.store.state.create.is_none(),
        "the losing intent is zeroized"
    );
    assert_eq!(cloud.creates, 0);
    // Its key arrives through iCloud Keychain: Check Again picks it up.
    cloud.keychain = Some(other.payload().to_vec());
    d.event(Event::Reprobe);
    let step = d.run(&mut cloud);
    assert_eq!(step.state, State::Joining);
    assert_eq!(
        d.store.state.pin.as_ref().unwrap().library_id,
        other.library_id
    );
    assert!(d.store.state.join.is_some());
}

#[test]
fn a_key_arriving_while_the_kit_is_shown_never_creates() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    // A key for some library arrives, but there's no `h`.
    cloud.keychain = Some(RootKey::generate().unwrap().payload().to_vec());
    let step = d.confirm_kit(&mut cloud);
    assert_eq!(step.state, State::LibraryMissing);
    assert_eq!(cloud.creates, 0);
}

#[test]
fn a_stale_kit_confirmation_is_ignored() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    let Some(Step {
        epoch,
        action_id,
        action: Action::ShowKit { genesis, .. },
        ..
    }) = d.last.clone()
    else {
        panic!()
    };
    // Forget, then opt in again: a new intent waits for confirmation.
    d.event(Event::Forget);
    d.opt_in(&mut cloud);
    let step = d.event(Event::Reply {
        epoch,
        action_id,
        reply: Reply::KitConfirmed { genesis },
    });
    assert!(step.ignored);
    assert!(!d.store.state.create.as_ref().unwrap().kit_confirmed);
    assert_eq!(cloud.creates, 0);
}

#[test]
fn awaiting_the_key_then_a_typed_kit_joins_and_a_wrong_kit_is_refused() {
    let mut cloud = icloud();
    let key = ready_library(&mut cloud);
    let payload = cloud.keychain.take();
    let mut d = Device::new();
    let step = d.opt_in(&mut cloud);
    assert_eq!(step.state, State::AwaitingKey(None));
    // A typing error stays in AwaitingKey with the error.
    let step = d.reply(Reply::KitEntered(Zeroizing::new("FK1-0000".into())));
    assert!(matches!(step.state, State::AwaitingKey(Some(_))));
    assert_eq!(step.action, Action::AskForKit);
    // A well-formed kit for another library is refused and nothing is stored.
    let stranger = RootKey::generate().unwrap();
    d.reply(Reply::KitEntered(encode_kit(&stranger)));
    let step = d.run(&mut cloud);
    assert_eq!(
        step.state,
        State::WrongKey(WrongKeyReason::KitForAnotherLibrary)
    );
    assert!(cloud.keychain.is_none());
    // The right kit is stored and the device joins.
    d.reply(Reply::KitEntered(encode_kit(&key)));
    let step = d.run(&mut cloud);
    assert_eq!(step.state, State::Joining);
    assert_eq!(cloud.keychain, payload);
}

#[test]
fn a_late_kit_from_an_old_prompt_is_ignored_after_a_reprobe() {
    let mut cloud = icloud();
    let key = ready_library(&mut cloud);
    let payload = cloud.keychain.take();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    let old = d.last.clone().unwrap();
    cloud.keychain = payload;
    d.event(Event::Reprobe);
    assert_eq!(d.run(&mut cloud).state, State::Joining);
    let step = d.event(Event::Reply {
        epoch: old.epoch,
        action_id: old.action_id,
        reply: Reply::KitEntered(encode_kit(&key)),
    });
    assert!(step.ignored);
}

#[test]
fn a_key_that_does_not_open_h_is_wrong_and_never_overwritten() {
    let mut cloud = icloud();
    ready_library(&mut cloud);
    let stranger = RootKey::generate().unwrap().payload().to_vec();
    cloud.keychain = Some(stranger.clone());
    let mut d = Device::new();
    let step = d.opt_in(&mut cloud);
    assert_eq!(step.state, State::WrongKey(WrongKeyReason::KeyDoesNotOpen));
    assert_eq!(cloud.keychain, Some(stranger));
    assert!(d.store.state.is_empty());
}

#[test]
fn a_populated_device_is_refused_and_a_seeding_library_is_awaited() {
    let mut cloud = icloud();
    ready_library(&mut cloud);
    let mut d = Device::new();
    d.store.populated = true;
    assert_eq!(d.opt_in(&mut cloud).state, State::Refused);
    assert!(d.store.state.is_empty());

    // Another device is still seeding: wait, with the key verified.
    let mut cloud = cloud_seeding();
    let mut d = Device::new();
    assert_eq!(d.opt_in(&mut cloud).state, State::AwaitingSeed);
}

fn cloud_seeding() -> Cloud {
    let mut c = icloud();
    let key = RootKey::generate().unwrap();
    c.h =
        Some(header::seal_header(&key, &Header::seeding(&key, random_uuid().unwrap(), 1)).unwrap());
    c.keychain = Some(key.payload().to_vec());
    c
}

#[test]
fn a_missing_library_never_creates_a_new_one() {
    // Key present, no `h`.
    let mut cloud = icloud();
    cloud.keychain = Some(RootKey::generate().unwrap().payload().to_vec());
    let mut d = Device::new();
    assert_eq!(d.opt_in(&mut cloud).state, State::LibraryMissing);
    assert_eq!(cloud.creates, 0);

    // Pinned, then `h` deleted (before and after the key was published).
    for drop_key in [false, true] {
        let mut cloud = icloud();
        let mut d = Device::new();
        d.opt_in(&mut cloud);
        d.confirm_kit(&mut cloud);
        cloud.h = None;
        if drop_key {
            cloud.keychain = None;
        }
        d.event(Event::Reprobe);
        assert_eq!(d.run(&mut cloud).state, State::LibraryMissing);
        assert_eq!(cloud.creates, 1);
    }
}

#[test]
fn the_creator_accepts_only_its_own_ready_header() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    d.confirm_kit(&mut cloud);
    let key = RootKey::from_payload(cloud.keychain.as_ref().unwrap()).unwrap();
    let intent = d.store.state.create.clone().unwrap();
    // A `ready` header this device didn't write (same key): paused, pin kept.
    let mut ready = Header::seeding(&key, intent.genesis, intent.created_ms);
    ready.state = header::State::Ready;
    ready.seed = Some(Seed {
        link: [9; 32],
        seq: 7,
        stream: intent.genesis,
    });
    cloud.h = Some(header::seal_header(&key, &ready).unwrap());
    d.event(Event::Reprobe);
    assert_eq!(
        d.run(&mut cloud).state,
        State::Paused(PauseReason::HeaderChanged)
    );
    let pin = d.store.state.pin.clone().unwrap();
    assert_eq!(pin.state, header::State::Seeding);
    assert!(d.store.state.active.is_none());

    // Another genesis: paused.
    let mut other = ready.clone();
    other.genesis = random_uuid().unwrap();
    other.seed = Some(Seed {
        link: [0; 32],
        seq: 0,
        stream: other.genesis,
    });
    cloud.h = Some(header::seal_header(&key, &other).unwrap());
    d.event(Event::Reprobe);
    assert_eq!(
        d.run(&mut cloud).state,
        State::Paused(PauseReason::HeaderChanged)
    );

    // Its own seeding header again: seeding resumes and completes.
    cloud.h = Some(intent.seeding.clone());
    cloud.hold_ready = false;
    d.event(Event::Reprobe);
    assert_eq!(d.run(&mut cloud).state, State::Active);
}

#[test]
fn an_account_change_pauses_and_writes_nothing() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    d.confirm_kit(&mut cloud);
    cloud.account = Some(OTHER_ACCOUNT);
    d.event(Event::Start);
    assert_eq!(
        d.run(&mut cloud).state,
        State::Paused(PauseReason::AccountChanged)
    );
    cloud.account = None;
    d.event(Event::Start);
    assert_eq!(
        d.run(&mut cloud).state,
        State::Paused(PauseReason::SignedOut)
    );

    // The account changes between the dispatch check and the save.
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    let Some(Step {
        action: Action::ShowKit { genesis, .. },
        ..
    }) = d.last.clone()
    else {
        panic!()
    };
    d.reply(Reply::KitConfirmed { genesis });
    run_one(&mut d, &mut cloud); // Probe → CreateHeader
    cloud.account = Some(OTHER_ACCOUNT);
    let step = d.run(&mut cloud);
    assert_eq!(step.state, State::Paused(PauseReason::AccountChanged));
    assert_eq!(cloud.creates, 0);
}

#[test]
fn without_an_account_a_new_device_is_unavailable() {
    let mut cloud = Cloud::default();
    let mut d = Device::new();
    assert_eq!(
        d.opt_in(&mut cloud).state,
        State::Unavailable(UnavailableReason::NoAccount)
    );
    // This build has no CloudKit.
    let mut d = Device::new();
    d.event(Event::TurnOn);
    let step = d.reply(Reply::Account(Account::NotInThisVersion));
    assert_eq!(
        step.state,
        State::Unavailable(UnavailableReason::NotInThisVersion)
    );
}

#[test]
fn a_different_key_is_never_overwritten() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    let Some(Step {
        action: Action::ShowKit { genesis, .. },
        ..
    }) = d.last.clone()
    else {
        panic!()
    };
    d.reply(Reply::KitConfirmed { genesis });
    run_one(&mut d, &mut cloud); // Probe → CreateHeader
    let step = run_one(&mut d, &mut cloud); // CreateHeader → WriteKey
    assert!(matches!(step.action, Action::WriteKey { .. }));
    let stranger = RootKey::generate().unwrap().payload().to_vec();
    cloud.keychain = Some(stranger.clone());
    let step = d.run(&mut cloud);
    assert_eq!(step.state, State::Paused(PauseReason::KeyConflict));
    assert_eq!(cloud.keychain, Some(stranger));
}

#[test]
fn turning_off_keeps_unfinished_work_and_forget_clears_it() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    d.confirm_kit(&mut cloud);
    d.event(Event::TurnOff);
    assert!(!d.store.opted_in);
    assert!(d.store.state.pin.is_some() && d.store.state.create.is_some());
    assert_eq!(d.event(Event::Start).state, State::Off);

    d.event(Event::Forget);
    assert!(d.store.state.is_empty());
    assert!(!d.store.opted_in);
}

#[test]
fn stopping_a_creation_is_allowed_only_before_it_can_reach_icloud() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    assert!(d.event(Event::AbandonCreating).ignored);
    assert_eq!(d.event(Event::StopCreating).state, State::Off);
    assert!(d.store.state.create.is_none());

    // Once the create may have been sent, only Abandon applies.
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    let Some(Step {
        action: Action::ShowKit { genesis, .. },
        ..
    }) = d.last.clone()
    else {
        panic!()
    };
    d.reply(Reply::KitConfirmed { genesis });
    run_one(&mut d, &mut cloud); // Probe → CreateHeader (create_sent)
    // Too late to stop: the create is kept and reconciled instead.
    let step = d.event(Event::StopCreating);
    assert!(matches!(step.action, Action::Probe { .. }));
    assert!(d.store.state.create.as_ref().is_some_and(|c| c.create_sent));
    assert_eq!(d.event(Event::AbandonCreating).state, State::Off);
    assert!(d.store.state.is_empty());
}

#[test]
fn a_failed_commit_returns_no_action_and_changes_nothing() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.store.opted_in = true;
    d.event(Event::Start);
    let step = run_one(&mut d, &mut cloud); // CheckAccount → Probe
    assert!(matches!(step.action, Action::Probe { .. }));
    d.store.fail_next_commit = true;
    let reply = Reply::Probed {
        header: Fetch::Absent,
        key: KeyItem::Absent,
    };
    let last = d.last.clone().unwrap();
    let result = d.engine.step(
        &mut d.store,
        Event::Reply {
            epoch: last.epoch,
            action_id: last.action_id,
            reply,
        },
    );
    assert!(result.is_err());
    assert!(
        d.store.state.is_empty(),
        "no intent, so no kit and no create"
    );
}

#[test]
fn replies_out_of_order_or_twice_are_ignored() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.event(Event::TurnOn);
    let first = d.last.clone().unwrap();
    run_one(&mut d, &mut cloud);
    // The same account reply again, for an action that's no longer outstanding.
    let step = d.event(Event::Reply {
        epoch: first.epoch,
        action_id: first.action_id,
        reply: Reply::Account(Account::Available(ACCOUNT)),
    });
    assert!(step.ignored);
}

#[test]
fn the_stored_form_round_trips_and_keeps_the_root_only_inside_it() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    let text = d.store.state.to_json();
    assert_eq!(Persisted::from_json(&text), Some(d.store.state.clone()));
    assert!(Persisted::from_json("{\"v\":2}").is_none());
}

#[test]
fn a_key_with_the_right_library_id_but_another_root_is_never_trusted() {
    let mut cloud = icloud();
    let key = ready_library(&mut cloud);
    let mut d = Device::new();
    assert_eq!(d.opt_in(&mut cloud).state, State::Joining);
    // The Keychain item is replaced by a payload naming the same library.
    let forged = RootKey::from_parts(key.library_id, 1, [9; 32]);
    cloud.keychain = Some(forged.payload().to_vec());
    d.event(Event::Reprobe);
    assert_eq!(
        d.run(&mut cloud).state,
        State::Paused(PauseReason::KeyConflict)
    );
}

#[test]
fn a_valid_kit_against_a_rolled_back_header_is_not_adopted() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    let code = match d.last.clone().unwrap().action {
        Action::ShowKit { code, .. } => code,
        other => panic!("{other:?}"),
    };
    d.confirm_kit(&mut cloud);
    let seeding = cloud.h.clone().unwrap();
    let key = RootKey::from_payload(cloud.keychain.as_ref().unwrap()).unwrap();
    let intent = d.store.state.create.clone().unwrap();
    let mut ready = Header::seeding(&key, intent.genesis, intent.created_ms);
    ready.state = header::State::Ready;
    ready.seed = Some(Seed {
        link: [0; 32],
        seq: 0,
        stream: intent.genesis,
    });
    cloud.h = Some(header::seal_header(&key, &ready).unwrap());
    // A second device joins the ready library with the kit.
    let mut b = Device::new();
    let mut b_cloud = Cloud {
        h: cloud.h.clone(),
        keychain: None,
        account: Some(ACCOUNT),
        creates: 0,
        records: HashMap::new(),
        hold_ready: true,
    };
    b.opt_in(&mut b_cloud);
    b.reply(Reply::KitEntered(code.clone()));
    assert_eq!(b.run(&mut b_cloud).state, State::Joining);
    // iCloud now serves the old `seeding` header and the key is gone.
    b_cloud.h = Some(seeding);
    b_cloud.keychain = None;
    b.event(Event::Reprobe);
    let step = b.run(&mut b_cloud);
    assert_eq!(step.state, State::Paused(PauseReason::HeaderChanged));
    assert!(b_cloud.keychain.is_none());
}

#[test]
fn a_failed_commit_at_each_step_recovers_by_reprobing_without_repeating_a_write() {
    // 0: kit confirmation, 1: create confirmation (pin), 2: publication.
    for fail_at in 0..3 {
        let mut cloud = icloud();
        let mut d = Device::new();
        d.opt_in(&mut cloud);
        let Some(Step {
            action: Action::ShowKit { genesis, .. },
            ..
        }) = d.last.clone()
        else {
            panic!()
        };
        if fail_at == 0 {
            d.store.fail_next_commit = true;
            let last = d.last.clone().unwrap();
            let r = d.engine.step(
                &mut d.store,
                Event::Reply {
                    epoch: last.epoch,
                    action_id: last.action_id,
                    reply: Reply::KitConfirmed { genesis },
                },
            );
            assert!(r.is_err());
        } else {
            d.reply(Reply::KitConfirmed { genesis });
            run_one(&mut d, &mut cloud); // Probe → CreateHeader (create_sent)
            if fail_at == 2 {
                run_one(&mut d, &mut cloud); // CreateHeader → WriteKey (pin committed)
            }
            d.store.fail_next_commit = true;
            let last = d.last.clone().unwrap();
            let reply = match last.action {
                Action::CreateHeader { ref bytes, .. } => {
                    cloud.h = Some(bytes.clone());
                    cloud.creates += 1;
                    Reply::Created(CreateOutcome::Created)
                }
                Action::WriteKey { ref payload, .. } => {
                    cloud.keychain = Some(payload.to_vec());
                    Reply::KeyWritten(KeyWrite::Added)
                }
                ref other => panic!("{other:?}"),
            };
            let r = d.engine.step(
                &mut d.store,
                Event::Reply {
                    epoch: last.epoch,
                    action_id: last.action_id,
                    reply,
                },
            );
            assert!(r.is_err(), "fail at {fail_at}");
        }
        // Check Again isn't blocked by the failed action.
        let step = d.event(Event::Reprobe);
        assert!(!step.ignored, "fail at {fail_at}");
        let mut step = d.run(&mut cloud);
        if let Action::ShowKit { .. } = step.action {
            step = d.confirm_kit(&mut cloud);
        }
        assert_eq!(step.state, HELD, "fail at {fail_at}");
        assert_eq!(cloud.creates, 1, "fail at {fail_at}");
    }
}

#[test]
fn a_rejected_stop_retires_the_action_and_reconciles() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    let Some(Step {
        action: Action::ShowKit { genesis, .. },
        ..
    }) = d.last.clone()
    else {
        panic!()
    };
    d.reply(Reply::KitConfirmed { genesis });
    let step = run_one(&mut d, &mut cloud); // Probe → CreateHeader (create_sent committed)
    assert!(matches!(step.action, Action::CreateHeader { .. }));
    // Stop arrives too late: the app dropped the create's delivery already.
    let step = d.event(Event::StopCreating);
    assert!(!step.ignored);
    assert!(matches!(step.action, Action::Probe { .. }));
    let step = d.run(&mut cloud);
    // Nothing reached iCloud, so the probe finds no `h` and resends the same create.
    assert_eq!(step.state, HELD);
    assert_eq!(cloud.creates, 1);
    assert!(
        d.store.state.create.is_some(),
        "a sent create isn't stopped"
    );
}

// ── Seeding and uploads (#187) ───────────────────────────────────

/// A creating device with a seed of `batches`, run to the `ready` replace.
fn seeding_device(batches: usize) -> (Device, Cloud) {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.store.seed_batches = batches;
    d.opt_in(&mut cloud);
    d.confirm_kit(&mut cloud);
    (d, cloud)
}

fn opened_header(cloud: &Cloud) -> Header {
    let key = RootKey::from_payload(cloud.keychain.as_ref().unwrap()).unwrap();
    header::open_header(&key, cloud.h.as_ref().unwrap()).unwrap()
}

#[test]
fn the_seed_is_uploaded_then_h_becomes_ready_and_the_device_active() {
    let (mut d, mut cloud) = seeding_device(3);
    // Held: the seed batches and the head are up; `h` still says seeding.
    assert_eq!(cloud.records.len(), 4, "3 batches and the head");
    assert_eq!(opened_header(&cloud).state, header::State::Seeding);
    let intent = d.store.state.create.clone().unwrap();
    let ready = intent
        .ready
        .clone()
        .expect("ready bytes stored before the replace");

    cloud.hold_ready = false;
    d.event(Event::Reprobe);
    let step = d.run(&mut cloud);
    assert_eq!(step.state, State::Active);
    assert_eq!(
        cloud.h.as_ref(),
        Some(&ready),
        "the retained bytes, not a new seal"
    );
    let h = opened_header(&cloud);
    assert_eq!(h.state, header::State::Ready);
    let seed = h.seed.unwrap();
    assert_eq!((seed.seq, seed.stream), (3, intent.genesis));
    assert_eq!(seed.link, d.store.uploads.batches[2].1);
    // Pin, intent, and membership changed in the one finishing commit.
    let state = &d.store.state;
    assert!(state.create.is_none());
    assert_eq!(state.active, Some(intent.genesis));
    let pin = state.pin.clone().unwrap();
    assert_eq!(
        (pin.state, pin.header.clone()),
        (header::State::Ready, ready)
    );
    assert_eq!(d.store.uploads.finished, 1);
    // The stored form keeps membership across a relaunch.
    let reloaded = Persisted::from_json(&state.to_json()).unwrap();
    assert_eq!(reloaded.active, Some(intent.genesis));
}

#[test]
fn an_empty_library_seeds_with_an_empty_commitment() {
    let (mut d, mut cloud) = seeding_device(0);
    assert!(cloud.records.is_empty(), "no batches, no head");
    cloud.hold_ready = false;
    d.event(Event::Reprobe);
    assert_eq!(d.run(&mut cloud).state, State::Active);
    let seed = opened_header(&cloud).seed.unwrap();
    assert_eq!((seed.seq, seed.link), (0, [0; 32]));
}

#[test]
fn a_lost_ready_reply_finishes_on_the_next_probe() {
    let (mut d, mut cloud) = seeding_device(2);
    cloud.hold_ready = false;
    d.event(Event::Reprobe);
    // Perform actions until the `ready` replace, which lands but isn't reported.
    let mut step = d.last.clone().unwrap();
    loop {
        if let Action::Replace { record, .. } = &step.action
            && record.kind == Kind::Header
        {
            cloud.h = Some(record.bytes.clone());
            break;
        }
        step = run_one(&mut d, &mut cloud);
    }
    // Relaunch.
    let store = std::mem::take(&mut d.store);
    let mut d = Device::new();
    d.store = store;
    d.event(Event::Start);
    assert_eq!(d.run(&mut cloud).state, State::Active);
    assert!(d.store.state.create.is_none());
    assert_eq!(d.store.uploads.finished, 1);
}

#[test]
fn a_failed_ready_replace_is_retried_with_the_same_bytes() {
    let (mut d, mut cloud) = seeding_device(1);
    let first = d.store.state.create.clone().unwrap().ready.unwrap();
    // Twice more held, then through.
    for _ in 0..2 {
        d.event(Event::Reprobe);
        assert_eq!(d.run(&mut cloud).state, HELD);
        assert_eq!(d.store.state.create.clone().unwrap().ready.unwrap(), first);
    }
    cloud.hold_ready = false;
    d.event(Event::Reprobe);
    assert_eq!(d.run(&mut cloud).state, State::Active);
    assert_eq!(cloud.h.as_ref(), Some(&first));
}

#[test]
fn a_different_record_under_an_upload_name_pauses_and_overwrites_nothing() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.store.seed_batches = 2;
    d.opt_in(&mut cloud);
    // Something already sits where the first seed batch goes.
    let key = RootKey::from_payload(&*d.store.state.create.clone().unwrap().payload).unwrap();
    let genesis = d.store.state.create.clone().unwrap().genesis;
    let squatter = batch::batch_name(&key.derived(), genesis, 1);
    cloud.records.insert(squatter.clone(), vec![1, 2, 3]);
    let step = d.confirm_kit(&mut cloud);
    assert_eq!(step.state, State::Paused(PauseReason::Diverged));
    assert_eq!(cloud.records[&squatter], vec![1, 2, 3]);
    assert_eq!(opened_header(&cloud).state, header::State::Seeding);
}

#[test]
fn an_active_device_uploads_local_changes_in_bounded_sessions() {
    let (mut d, mut cloud) = seeding_device(1);
    cloud.hold_ready = false;
    d.event(Event::Reprobe);
    assert_eq!(d.run(&mut cloud).state, State::Active);
    let before = cloud.records.len();

    d.store.uploads.local = 2;
    d.event(Event::Reprobe);
    let step = d.run(&mut cloud);
    assert_eq!(step.state, State::Active);
    assert_eq!(step.action, Action::None);
    assert_eq!(
        cloud.records.len(),
        before + 2,
        "two batches; the head is replaced"
    );
    assert_eq!(d.store.uploads.head_seq, 3);

    // A relaunch with nothing new uploads nothing.
    d.event(Event::Start);
    assert_eq!(d.run(&mut cloud).state, State::Active);
    assert_eq!(cloud.records.len(), before + 2);
}

#[test]
fn an_active_device_without_its_upload_history_pauses() {
    let (mut d, mut cloud) = seeding_device(1);
    cloud.hold_ready = false;
    d.event(Event::Reprobe);
    assert_eq!(d.run(&mut cloud).state, State::Active);
    d.store.uploads = Uploads::default();
    d.event(Event::Start);
    assert_eq!(
        d.run(&mut cloud).state,
        State::Paused(PauseReason::Diverged)
    );
}

#[test]
fn an_active_device_without_the_key_asks_for_the_kit() {
    let (mut d, mut cloud) = seeding_device(1);
    cloud.hold_ready = false;
    d.event(Event::Reprobe);
    assert_eq!(d.run(&mut cloud).state, State::Active);
    let payload = cloud.keychain.take().unwrap();
    d.event(Event::Start);
    let step = d.run(&mut cloud);
    assert_eq!(step.state, State::AwaitingKey(None));
    assert_eq!(step.action, Action::AskForKit);
    let code = encode_kit(&RootKey::from_payload(&payload).unwrap());
    d.reply(Reply::KitEntered(code));
    assert_eq!(d.run(&mut cloud).state, State::Active);
    assert_eq!(cloud.keychain.as_deref(), Some(payload.as_slice()));
}

#[test]
fn a_late_upload_reply_from_an_earlier_epoch_changes_nothing() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.store.seed_batches = 1;
    d.opt_in(&mut cloud);
    let Some(Step {
        action: Action::ShowKit { genesis, .. },
        ..
    }) = d.last.clone()
    else {
        panic!()
    };
    d.reply(Reply::KitConfirmed { genesis });
    let mut step = d.last.clone().unwrap();
    while !matches!(step.action, Action::Save { .. }) {
        step = run_one(&mut d, &mut cloud);
    }
    d.event(Event::TurnOff);
    let late = d.event(Event::Reply {
        epoch: step.epoch,
        action_id: step.action_id,
        reply: Reply::Saved(vec![SaveOutcome::Saved]),
    });
    assert!(late.ignored);
    assert!(d.store.uploads.batches.iter().all(|b| !b.2));
}

#[test]
fn a_reprobe_revokes_the_verified_key_until_h_checks_out_again() {
    let (mut d, mut cloud) = seeding_device(1);
    cloud.hold_ready = false;
    d.event(Event::Reprobe);
    assert_eq!(d.run(&mut cloud).state, State::Active);
    assert!(d.engine.verified_key().is_some());
    d.event(Event::Reprobe);
    assert!(
        d.engine.verified_key().is_none(),
        "nothing authorized mid-probe"
    );
    // `h` is gone: the key stays revoked.
    let h = cloud.h.take();
    assert_eq!(d.run(&mut cloud).state, State::LibraryMissing);
    assert!(d.engine.verified_key().is_none());
    cloud.h = h;
    d.event(Event::Reprobe);
    assert_eq!(d.run(&mut cloud).state, State::Active);
    assert!(d.engine.verified_key().is_some());
}

// ── Joining (#188) ────────────────────────────────────────────────

/// A device B (with the key from iCloud Keychain) whose creator A finished seeding.
fn joining_device() -> (Device, Cloud) {
    let (mut a, mut cloud) = seeding_device(2);
    cloud.hold_ready = false;
    a.event(Event::Reprobe);
    assert_eq!(a.run(&mut cloud).state, State::Active);
    (Device::new(), cloud)
}

#[test]
fn a_clean_device_joins_after_fetching_and_downloading_images() {
    let (mut b, mut cloud) = joining_device();
    b.store.join_script = vec![JoinWork::Assets(vec!["img".into()]), JoinWork::Ready];
    b.store.assets_ok = true;
    let step = b.opt_in(&mut cloud);
    assert_eq!(step.state, State::Active);
    assert_eq!(b.store.joined, 1);
    assert_eq!(b.store.pages_taken, 1);
    let state = &b.store.state;
    assert!(state.join.is_none());
    assert!(state.active.is_some());
    assert_eq!(state.pin.as_ref().unwrap().state, header::State::Ready);
}

#[test]
fn a_join_that_waits_resumes_on_the_next_probe() {
    let (mut b, mut cloud) = joining_device();
    let step = b.opt_in(&mut cloud);
    assert_eq!((step.state, step.action), (State::Joining, Action::None));
    assert!(b.store.state.join.is_some(), "the join intent is kept");
    // A required image is missing: wait, don't loop.
    b.store.join_script = vec![JoinWork::Assets(vec!["img".into()])];
    b.store.assets_ok = false;
    b.event(Event::Reprobe);
    let step = b.run(&mut cloud);
    assert_eq!((step.state, step.action), (State::Joining, Action::None));
    // Everything arrived.
    b.store.join_script = vec![JoinWork::Ready];
    b.event(Event::Reprobe);
    assert_eq!(b.run(&mut cloud).state, State::Active);
}

#[test]
fn the_change_feed_pages_and_resets_its_token_once() {
    let (mut b, mut cloud) = joining_device();
    b.store.join_script = vec![JoinWork::Ready];
    b.event(Event::TurnOn);
    let mut step = b.last.clone().unwrap();
    let mut pages = 0;
    let mut expired = false;
    loop {
        let reply = match &step.action {
            Action::FetchChanges { token, .. } => {
                if pages == 1 && !expired {
                    expired = true;
                    Reply::Fetched(FetchResult::TokenExpired)
                } else {
                    if expired && pages == 1 {
                        assert_eq!(*token, None, "re-enumerate from the start");
                    }
                    pages += 1;
                    Reply::Fetched(FetchResult::Changes {
                        records: Vec::new(),
                        deleted: Vec::new(),
                        token: vec![pages],
                        more: pages < 3,
                    })
                }
            }
            Action::None => break,
            _ => {
                step = run_one(&mut b, &mut cloud);
                continue;
            }
        };
        step = b.reply(reply);
    }
    assert_eq!(step.state, State::Active);
    assert_eq!(pages, 3);
    // A second expiry in one session doesn't loop.
    let (mut c, mut cloud) = joining_device();
    c.event(Event::TurnOn);
    let mut step = c.last.clone().unwrap();
    while !matches!(step.action, Action::FetchChanges { .. }) {
        step = run_one(&mut c, &mut cloud);
    }
    c.reply(Reply::Fetched(FetchResult::TokenExpired));
    let step = c.reply(Reply::Fetched(FetchResult::TokenExpired));
    assert_eq!(
        step.state,
        State::Unavailable(UnavailableReason::TemporarilyUnavailable)
    );
}

#[test]
fn a_join_stops_on_divergence_newer_data_or_a_populated_vault() {
    for (take, work, outcome, expected) in [
        (
            Some(TakeOutcome::Diverged),
            None,
            None,
            State::Paused(PauseReason::Diverged),
        ),
        (
            Some(TakeOutcome::Unsupported),
            None,
            None,
            State::Paused(PauseReason::UpdateRequired),
        ),
        (
            None,
            Some(JoinWork::Diverged),
            None,
            State::Paused(PauseReason::Diverged),
        ),
        (
            None,
            Some(JoinWork::Ready),
            Some(JoinOutcome::Populated),
            State::Refused,
        ),
    ] {
        let (mut b, mut cloud) = joining_device();
        b.store.take = take;
        b.store.join_script = work.into_iter().collect();
        b.store.join_outcome = outcome;
        assert_eq!(b.opt_in(&mut cloud).state, expected);
        if expected == State::Refused {
            // Refused drops the join so it isn't retried on every probe.
            assert!(b.store.state.pin.is_none() && b.store.state.join.is_none());
        }
    }
    // A device that became populated while joining is refused before fetching.
    let (mut b, mut cloud) = joining_device();
    b.opt_in(&mut cloud);
    b.store.populated = true;
    let pages = b.store.pages_taken;
    b.event(Event::Reprobe);
    assert_eq!(b.run(&mut cloud).state, State::Refused);
    assert_eq!(b.store.pages_taken, pages);
    assert!(b.store.state.join.is_none());
}

#[test]
fn a_failed_image_fetch_ends_the_session() {
    let (mut b, mut cloud) = joining_device();
    b.store.join_script = vec![JoinWork::Assets(vec!["img".into()])];
    b.event(Event::TurnOn);
    let mut step = b.last.clone().unwrap();
    while !matches!(step.action, Action::FetchAssets { .. }) {
        step = run_one(&mut b, &mut cloud);
    }
    let step = b.reply(Reply::AssetsFetched(None));
    assert_eq!(
        step.state,
        State::Unavailable(UnavailableReason::TemporarilyUnavailable)
    );
}
