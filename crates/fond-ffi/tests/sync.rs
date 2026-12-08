//! Sync enrollment through the FFI on a real encrypted vault (#186): the
//! state is committed in the vault, survives a relaunch, and a typed kit is
//! verified against the library before it is stored. Seeding, uploads, and
//! the inbox cross as opaque records only (#187).

#[cfg(feature = "sqlcipher")]
mod encrypted {
    use fond_ffi::*;
    use tempfile::TempDir;

    const CONTAINER: &str = "iCloud.com.kafkade.fond";

    #[derive(Default)]
    struct Cloud {
        h: Option<Vec<u8>>,
        keychain: Option<Vec<u8>>,
        /// `E`, `D`, and `A` records by name.
        records: std::collections::BTreeMap<String, SyncRecordDto>,
        /// Stop at the `ready` replace (the library stays seeding).
        hold_ready: bool,
    }

    fn drive(
        vault: &FondVault,
        engine: &std::sync::Arc<SyncEngine>,
        mut step: SyncStepDto,
        cloud: &mut Cloud,
    ) -> SyncStepDto {
        for _ in 0..20 {
            let reply = match &step.action {
                SyncActionDto::None | SyncActionDto::ShowKit { .. } | SyncActionDto::AskForKit => {
                    return step;
                }
                SyncActionDto::Replace { record, .. }
                    if record.record_type == SyncRecordTypeDto::Header && cloud.hold_ready =>
                {
                    return step;
                }
                SyncActionDto::Save { records, .. } => SyncReplyDto::Saved {
                    outcomes: records
                        .iter()
                        .map(|r| match cloud.records.get(&r.name) {
                            Some(held) => SyncSaveOutcomeDto::Exists {
                                bytes: held.bytes.clone(),
                            },
                            None => {
                                cloud.records.insert(r.name.clone(), r.clone());
                                SyncSaveOutcomeDto::Saved
                            }
                        })
                        .collect(),
                },
                SyncActionDto::FetchChanges { .. } => SyncReplyDto::Fetched {
                    changes: SyncChangesDto::Changes {
                        records: cloud
                            .records
                            .values()
                            .filter(|r| r.record_type != SyncRecordTypeDto::Asset)
                            .cloned()
                            .collect(),
                        deleted: Vec::new(),
                        token: b"token".to_vec(),
                        more: false,
                    },
                },
                SyncActionDto::FetchAssets { names, .. } => SyncReplyDto::AssetsFetched {
                    records: Some(
                        names
                            .iter()
                            .map(|n| cloud.records.get(n).map(|r| r.bytes.clone()))
                            .collect(),
                    ),
                },
                SyncActionDto::Replace {
                    record, current, ..
                } => {
                    let held = if record.record_type == SyncRecordTypeDto::Header {
                        cloud.h.clone()
                    } else {
                        cloud.records.get(&record.name).map(|r| r.bytes.clone())
                    };
                    let outcome = if held == *current {
                        if record.record_type == SyncRecordTypeDto::Header {
                            cloud.h = Some(record.bytes.clone());
                        } else {
                            cloud.records.insert(record.name.clone(), record.clone());
                        }
                        SyncReplaceOutcomeDto::Replaced
                    } else {
                        SyncReplaceOutcomeDto::Conflict { current: held }
                    };
                    SyncReplyDto::Replaced { outcome }
                }
                SyncActionDto::CheckAccount => SyncReplyDto::Account {
                    account: SyncAccountDto::Available {
                        container_id: CONTAINER.into(),
                        user_record_name: "_owner".into(),
                    },
                },
                SyncActionDto::Probe { account } => {
                    assert_eq!(
                        *account,
                        sync_account_hash(CONTAINER.into(), "_owner".into())
                    );
                    SyncReplyDto::Probed {
                        header: cloud.h.clone().map_or(SyncFetchDto::Absent, |bytes| {
                            SyncFetchDto::Present { bytes }
                        }),
                        key: cloud
                            .keychain
                            .clone()
                            .map_or(SyncKeyItemDto::Absent, |payload| SyncKeyItemDto::Present {
                                payload,
                            }),
                    }
                }
                SyncActionDto::CreateHeader { bytes, .. } => {
                    assert!(cloud.h.is_none());
                    cloud.h = Some(bytes.clone());
                    SyncReplyDto::Created {
                        outcome: SyncCreateOutcomeDto::Created,
                    }
                }
                SyncActionDto::RefetchHeader { .. } => SyncReplyDto::Refetched {
                    header: cloud.h.clone().map_or(SyncFetchDto::Absent, |bytes| {
                        SyncFetchDto::Present { bytes }
                    }),
                },
                SyncActionDto::WriteKey { payload, .. } => {
                    assert!(cloud.keychain.is_none());
                    cloud.keychain = Some(payload.clone());
                    SyncReplyDto::KeyWritten {
                        result: SyncKeyWriteDto::Added,
                    }
                }
            };
            step = vault
                .sync_step(
                    engine.clone(),
                    SyncEventDto::Reply {
                        epoch: step.epoch,
                        action_id: step.action_id,
                        reply,
                    },
                )
                .unwrap();
        }
        panic!("didn't settle");
    }

    fn open(dir: &TempDir) -> std::sync::Arc<FondVault> {
        FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap()
    }

    #[test]
    fn create_then_join_with_the_kit_on_a_second_device() {
        let mut cloud = Cloud {
            hold_ready: true,
            ..Default::default()
        };
        let a_dir = TempDir::new().unwrap();
        let a = open(&a_dir);
        let engine = SyncEngine::new();
        let step = a.sync_step(engine.clone(), SyncEventDto::TurnOn).unwrap();
        let step = drive(&a, &engine, step, &mut cloud);
        let SyncActionDto::ShowKit { kit, genesis } = step.action.clone() else {
            panic!()
        };
        assert!(step.can_stop_creating && step.has_enrollment);
        assert!(
            cloud.h.is_none(),
            "nothing reaches iCloud before the kit is confirmed"
        );

        // Relaunch before confirming: the same kit comes back.
        a.close();
        let a = open(&a_dir);
        let engine = SyncEngine::new();
        let step = a.sync_step(engine.clone(), SyncEventDto::Start).unwrap();
        let step = drive(&a, &engine, step, &mut cloud);
        let SyncActionDto::ShowKit {
            kit: again,
            genesis: g2,
        } = step.action.clone()
        else {
            panic!()
        };
        assert_eq!(
            (again.code.clone(), g2.clone()),
            (kit.code.clone(), genesis.clone())
        );
        let step = a
            .sync_step(
                engine.clone(),
                SyncEventDto::Reply {
                    epoch: step.epoch,
                    action_id: step.action_id,
                    reply: SyncReplyDto::KitConfirmed { genesis },
                },
            )
            .unwrap();
        let step = drive(&a, &engine, step, &mut cloud);
        assert_eq!(step.state, SyncStateDto::Seeding);
        assert!(step.can_abandon_creating);
        let shown = a
            .sync_recovery_kit(cloud.keychain.clone().unwrap())
            .unwrap();
        assert_eq!(shown.code, kit.code);

        // Device B: the key hasn't arrived; the kit is typed. The library is
        // still seeding, so B waits.
        let payload = cloud.keychain.take();
        let b_dir = TempDir::new().unwrap();
        let b = open(&b_dir);
        let engine_b = SyncEngine::new();
        let step = b.sync_step(engine_b.clone(), SyncEventDto::TurnOn).unwrap();
        let step = drive(&b, &engine_b, step, &mut cloud);
        assert_eq!(step.state, SyncStateDto::AwaitingKey { kit_error: None });
        let step = b
            .sync_step(
                engine_b.clone(),
                SyncEventDto::Reply {
                    epoch: step.epoch,
                    action_id: step.action_id,
                    reply: SyncReplyDto::KitEntered {
                        // Typed loosely: lowercase, spaces between groups.
                        code: format!("fk1-{}", kit.code[4..].to_lowercase().replace('-', " ")),
                    },
                },
            )
            .unwrap();
        let step = drive(&b, &engine_b, step, &mut cloud);
        assert_eq!(step.state, SyncStateDto::AwaitingSeed);
        assert_eq!(
            cloud.keychain, payload,
            "the verified kit is stored in the Keychain"
        );
        assert!(
            b.sync_recovery_kit(payload.clone().unwrap()).is_err(),
            "B pinned nothing yet"
        );

        // Forget clears B and turns sync off.
        let step = b.sync_step(engine_b, SyncEventDto::Forget).unwrap();
        assert_eq!(step.state, SyncStateDto::Off);
        assert!(!step.has_enrollment);
        assert_eq!(b.sync_opt_in().unwrap(), Some(false));
    }

    const MARKER: &str = "FOND-FFI-SYNC-MARKER-3e91";

    fn turn_on_and_create(
        vault: &FondVault,
        cloud: &mut Cloud,
    ) -> (std::sync::Arc<SyncEngine>, SyncStepDto) {
        let engine = SyncEngine::new();
        let step = vault
            .sync_step(engine.clone(), SyncEventDto::TurnOn)
            .unwrap();
        let step = drive(vault, &engine, step, cloud);
        let SyncActionDto::ShowKit { genesis, .. } = step.action.clone() else {
            panic!("{:?}", step.state)
        };
        let step = vault
            .sync_step(
                engine.clone(),
                SyncEventDto::Reply {
                    epoch: step.epoch,
                    action_id: step.action_id,
                    reply: SyncReplyDto::KitConfirmed { genesis },
                },
            )
            .unwrap();
        let step = drive(vault, &engine, step, cloud);
        (engine, step)
    }

    #[test]
    fn the_seed_and_later_changes_leave_only_as_ciphertext_and_reach_a_joiners_inbox() {
        let mut cloud = Cloud::default();
        let a_dir = TempDir::new().unwrap();
        let a = open(&a_dir);
        let recipe = a
            .create_recipe(format!("Whisk @eggs{{2}} {MARKER}.\n"), None)
            .unwrap();
        let mut photo = vec![0x42u8; 4096];
        photo[..MARKER.len()].copy_from_slice(MARKER.as_bytes());
        a.attach_photo(recipe.clone(), photo).unwrap();

        let (engine, step) = turn_on_and_create(&a, &mut cloud);
        assert_eq!(step.state, SyncStateDto::Active);
        assert!(step.action == SyncActionDto::None);
        assert!(!step.can_abandon_creating && step.has_enrollment);
        let types: Vec<SyncRecordTypeDto> = cloud.records.values().map(|r| r.record_type).collect();
        assert!(types.contains(&SyncRecordTypeDto::Asset));
        assert!(types.contains(&SyncRecordTypeDto::Batch));
        assert!(types.contains(&SyncRecordTypeDto::Head));

        // A delete while active uploads on the next session.
        let before = cloud.records.len();
        assert!(a.delete_recipe(recipe.clone()).unwrap());
        let step = a.sync_step(engine.clone(), SyncEventDto::Reprobe).unwrap();
        let step = drive(&a, &engine, step, &mut cloud);
        assert_eq!(step.state, SyncStateDto::Active);
        assert_eq!(cloud.records.len(), before + 1, "one batch; the head moves");

        // Nothing readable in any record, name, or the header.
        let leaks = [
            MARKER.as_bytes().to_vec(),
            recipe.as_bytes().to_vec(),
            b"\"op\":\"del\"".to_vec(),
            b"\"entity\"".to_vec(),
        ];
        let everything = cloud
            .records
            .values()
            .flat_map(|r| [r.bytes.clone(), r.name.clone().into_bytes()])
            .chain(cloud.h.clone());
        for bytes in everything {
            for m in &leaks {
                assert!(!bytes.windows(m.len()).any(|w| w == m.as_slice()));
            }
        }

        // Device B (clean) joins with the key: it downloads, checks, and
        // applies A's library, including the delete and the photo.
        let b_dir = TempDir::new().unwrap();
        let b = open(&b_dir);
        let engine_b = SyncEngine::new();
        assert!(
            b.sync_receive(engine_b.clone(), Vec::new()).is_err(),
            "no verified key, no inbox"
        );
        let step = b.sync_step(engine_b.clone(), SyncEventDto::TurnOn).unwrap();
        let step = drive(&b, &engine_b, step, &mut cloud);
        assert_eq!(step.state, SyncStateDto::Active);
        assert!(b.is_populated().unwrap());
        let deleted = b.list_deleted_recipes().unwrap();
        assert_eq!(deleted.len(), 1, "the delete travelled");
        b.restore_recipe_text(recipe.clone()).unwrap();
        let joined = b.get_recipe(recipe.clone()).unwrap().unwrap();
        assert!(joined.text.contains(MARKER));
        let records: Vec<SyncRecordDto> = cloud.records.values().cloned().collect();
        // Already in its inbox: duplicates. A tampered batch: unreadable.
        let again = b.sync_receive(engine_b.clone(), records.clone()).unwrap();
        assert!(again.iter().all(|o| matches!(
            o,
            SyncReceiveOutcomeDto::Duplicate | SyncReceiveOutcomeDto::Ignored
        )));
        let mut tampered = records
            .iter()
            .find(|r| r.record_type == SyncRecordTypeDto::Batch)
            .unwrap()
            .clone();
        tampered.bytes[40] ^= 1;
        assert_eq!(
            b.sync_receive(engine_b.clone(), vec![tampered]).unwrap(),
            vec![SyncReceiveOutcomeDto::Unreadable]
        );
        // A's own records come back as its own.
        let own = a.sync_receive(engine.clone(), records).unwrap();
        assert!(own.iter().all(|o| matches!(
            o,
            SyncReceiveOutcomeDto::Own | SyncReceiveOutcomeDto::Ignored
        )));
        // Another vault can't use B's engine.
        let c_dir = TempDir::new().unwrap();
        let c = open(&c_dir);
        assert!(c.sync_receive(engine_b, Vec::new()).is_err());
    }
}
