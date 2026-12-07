//! Sync enrollment through the FFI on a real encrypted vault (#186): the
//! state is committed in the vault, survives a relaunch, and a typed kit is
//! verified against the library before it is stored.

#[cfg(feature = "sqlcipher")]
mod encrypted {
    use fond_ffi::*;
    use tempfile::TempDir;

    const CONTAINER: &str = "iCloud.com.kafkade.fond";

    #[derive(Default)]
    struct Cloud {
        h: Option<Vec<u8>>,
        keychain: Option<Vec<u8>>,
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
        let mut cloud = Cloud::default();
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
}
