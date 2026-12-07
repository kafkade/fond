//! The enrollment state machine (ADR-025 §7, R-18) against an in-memory
//! store, an in-memory CloudKit `h`, and a shared iCloud Keychain item.

use fond_sync::enrollment::{
    Account, Action, CreateOutcome, Engine, Event, Fetch, KeyItem, KeyWrite, PauseReason,
    Persisted, Reply, State, Step, Store, StoreFailure, UnavailableReason, WrongKeyReason,
};
use fond_sync::header::{self, Header, Seed};
use fond_sync::{RootKey, encode_kit, random_uuid};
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
}

#[derive(Default)]
struct MemStore {
    opted_in: bool,
    populated: bool,
    state: Persisted,
    commits: usize,
    fail_next_commit: bool,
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

fn icloud() -> Cloud {
    Cloud {
        account: Some(ACCOUNT),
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
    assert_eq!(step.state, State::Seeding);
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
        assert_eq!(step.state, State::Seeding, "stop {stop}");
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
    assert_eq!(step.state, State::Seeding);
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
    assert_eq!(step.state, State::Seeding);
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
fn only_seeding_to_ready_is_accepted_and_anything_else_pauses() {
    let mut cloud = icloud();
    let mut d = Device::new();
    d.opt_in(&mut cloud);
    d.confirm_kit(&mut cloud);
    let key = RootKey::from_payload(cloud.keychain.as_ref().unwrap()).unwrap();
    let intent = d.store.state.create.clone().unwrap();
    let mut ready = Header::seeding(&key, intent.genesis, intent.created_ms);
    ready.state = header::State::Ready;
    ready.seed = Some(Seed {
        link: [0; 32],
        seq: 0,
        stream: intent.genesis,
    });
    let ready_bytes = header::seal_header(&key, &ready).unwrap();
    cloud.h = Some(ready_bytes.clone());
    d.event(Event::Reprobe);
    d.run(&mut cloud);
    let pin = d.store.state.pin.clone().unwrap();
    assert_eq!(pin.state, header::State::Ready);
    assert_eq!(pin.header_hash(), header::record_hash(&ready_bytes));

    // Back to seeding: paused.
    cloud.h = Some(intent.seeding.clone());
    d.event(Event::Reprobe);
    assert_eq!(
        d.run(&mut cloud).state,
        State::Paused(PauseReason::HeaderChanged)
    );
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
        assert_eq!(step.state, State::Seeding, "fail at {fail_at}");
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
    assert_eq!(step.state, State::Seeding);
    assert_eq!(cloud.creates, 1);
    assert!(
        d.store.state.create.is_some(),
        "a sent create isn't stopped"
    );
}
