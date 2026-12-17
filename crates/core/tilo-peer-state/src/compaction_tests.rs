//! A device takes a workspace's history only as its members' devices signed
//! it: a member's write reaches it unchanged through a device that is no
//! member, and a history it holds nothing of yet starts at the workspace's
//! founding or at a compaction its owner or an administrator signed.
use super::*;
use crate::workspace::compaction::{self, CompactionRefusal};

use crate::fixture::{at, primary_cert};
/// A copy of the workspace on a device that has just joined it through the
/// owner's device: it holds nothing yet.
fn newcomer() -> StatePeer {
    let (_, owner) = owner();
    let mut copy = StatePeer::new(WORKSPACE, owner, vec![], RevocationList::new(), at()).unwrap();
    copy.set_surfaces(Surfaces::from_source(Arc::new(Source(true))));
    copy
}

/// `message` as a holder hands on what it kept, sent from `from`'s device:
/// taken in, or why not.
fn handed(copy: &mut StatePeer, from: [u8; 32], message: NeighbourMsg) -> Result<(), String> {
    let report = copy
        .receive_from(TransportOrigin::RetainedServerDelta(from), message, at())
        .map_err(|error| error.to_string())?;
    if report.deferred || report.rejected > 0 || !report.dropped.is_empty() || !report.changed {
        return Err(format!("not taken in: {report:?}"));
    }
    Ok(())
}

/// The workspace document `peer` holds, as it would send it whole.
fn document_of(peer: &StatePeer) -> AutoCommit {
    let NeighbourMsg::SyncResp { changes, .. } = peer.workspace_message() else {
        panic!("a workspace document")
    };
    crate::workspace::candidate(None, &changes).unwrap()
}

/// `doc`'s whole history, as a workspace message of [`WORKSPACE`].
fn sent(doc: &AutoCommit) -> NeighbourMsg {
    NeighbourMsg::SyncResp {
        changes: doc
            .clone()
            .get_changes(&[])
            .into_iter()
            .map(crate::workspace::sent_change)
            .collect(),
        workspace: WORKSPACE.into(),
    }
}

/// A founding of [`WORKSPACE`] in one change, naming `owner` its owner and listing their device:
/// unsigned, or carrying the membership operation `sign` makes of the founding's writes.
fn founding_naming(
    owner: &DeviceCert,
    signer: Option<&SigningKey>,
    sign: Option<&dyn Fn(&AutoCommit) -> crate::members::SignedMembershipOp>,
) -> AutoCommit {
    let mut doc = AutoCommit::new();
    doc.set_actor(automerge::ActorId::from(owner.device_public_key.to_vec()));
    crate::state::seed::founding_rows(
        &mut doc,
        WORKSPACE,
        "Founded",
        &owner.user_public_key,
        &hex::encode(owner.device_public_key),
        std::slice::from_ref(owner),
    )
    .unwrap();
    if let Some(sign) = sign {
        let op = sign(&doc);
        crate::members::put_op(&mut doc, &op).unwrap();
    }
    if let Some(key) = signer {
        crate::fixture::sign_pending(&mut doc, key);
    } else {
        doc.commit();
    }
    doc
}

/// The operation naming the founding's `owner` row, as `device` signs it with `key`, on top of
/// `parents`, over the writes `writes`.
fn owner_row_op(
    (device, key): (&DeviceCert, &SigningKey),
    parents: Vec<crate::members::OpId>,
    writes: [u8; 32],
) -> crate::members::SignedMembershipOp {
    crate::members::SignedMembershipOp::signed_writing(
        WORKSPACE,
        device,
        key,
        (parents, 1),
        crate::members::MembershipOpCommand::Governance {
            rows: vec![crate::workspace::GovernanceRow::Owner],
        },
        Some(writes),
    )
    .unwrap()
}

/// How a device that joined through the owner's device, holding nothing yet, takes `doc`'s
/// whole history, and what checking its start alone says: refused as founded by nobody, or not.
fn first_copy_of(doc: &AutoCommit) -> (Result<(), String>, Result<(), CompactionRefusal>) {
    let (_, owner) = owner();
    (
        handed(&mut newcomer(), owner.device_public_key, sent(doc)),
        compaction::verified_start(doc, WORKSPACE),
    )
}

/// Whether anything `doc` ever held, in any change of its history, holds `text`.
fn ever_held(doc: &AutoCommit, text: &str) -> bool {
    doc.clone()
        .save_nocompress()
        .windows(text.len())
        .any(|window| window == text.as_bytes())
}

/// A saved grant set named `name`.
fn preset(name: &str) -> tilo_action_policy::Preset {
    tilo_action_policy::Preset {
        name: name.into(),
        description: String::new(),
        rules: Vec::new(),
    }
}

tilo_test_env::scenario! {
    fn a_device_takes_a_history_only_as_members_signed_it;

    phase a_device_that_is_no_member_carries_a_members_write_unchanged;
    // A server keeping the workspace holds no device on its member list: it
    // keeps a member's write as the bytes it was sent and hands them on. The
    // receiver takes the write as its author's, by the author's signature,
    // and refuses any byte the carrier changed.
    {
        let (mut peer, key, guest) = workspace_with(Role::Editor);
        let (owner_key, owner) = owner();
        let mut copy = newcomer();
        for message in peer
            .publication_mut()
            .bootstrap_messages(&owner_key, at())
            .unwrap()
        {
            handed(&mut copy, owner.device_public_key, message).unwrap();
        }
        let write = guest_write_at(
            &peer,
            &key,
            |doc| doc.put(ROOT, "value", "carried").unwrap(),
            edit_value(),
            None,
            1,
        );
        let sent_bytes = postcard::to_stdvec(&write).unwrap();
        let kept = sent_bytes.clone();
        let carried: NeighbourMsg = postcard::from_bytes(&kept).unwrap();
        assert_eq!(postcard::to_stdvec(&carried).unwrap(), sent_bytes);
        let NeighbourMsg::AppDocument { envelope, .. } = &carried else {
            panic!("a document write")
        };
        collab_types::verify_op(envelope).expect("the member signed what was carried");
        let author = *envelope.author.as_bytes();
        assert_eq!(author, guest.device_public_key, "the member is its author");

        let mut tampered = carried.clone();
        let NeighbourMsg::AppDocument { envelope: altered, .. } = &mut tampered else {
            panic!("a document write")
        };
        let last = altered.payload.len() - 1;
        altered.payload[last] ^= 1;
        let mut refusing = copy.clone();
        assert!(handed(&mut refusing, author, tampered).is_err(), "a changed byte is refused");
        assert_eq!(value(&refusing), "\"seed\"");

        handed(&mut copy, author, carried).expect("the member's write, carried unchanged");
        assert_eq!(value(&copy), "\"carried\"");
    }

    phase a_newcomer_refuses_a_history_that_starts_anywhere_else;
    // The device a newcomer joined through hands it a history: one founded by
    // someone else, one starting from a base no one signed, or from a base a
    // member who administers nothing signed. Each is refused.
    {
        let (mut peer, key, guest) = workspace_with(Role::Editor);
        let (_, owner) = owner();

        let stranger_key = SigningKey::from_bytes(&[62; 32]);
        let stranger = primary_cert(&SigningKey::from_bytes(&[61; 32]), &stranger_key, "stranger");
        let mut founded_elsewhere = StatePeer::new(
            WORKSPACE,
            stranger.clone(),
            vec![stranger.clone()],
            RevocationList::new(),
            at(),
        )
        .unwrap();
        crate::fixture::found(
            &mut founded_elsewhere,
            (&stranger_key, &stranger),
            std::slice::from_ref(&stranger),
            Vec::new(),
            at(),
        );
        assert!(
            handed(
                &mut newcomer(),
                owner.device_public_key,
                founded_elsewhere.workspace_message(),
            )
            .is_err(),
            "a founding that lists none of the newcomer's devices administers nothing there"
        );
        // A history whose founding someone other than its owner wrote is refused whoever
        // it lists.
        let mut forged = document_of(&peer);
        forged.put(ROOT, "owner", hex::encode(stranger.user_public_key)).unwrap();
        forged.commit();
        assert_eq!(
            compaction::verified_start(&forged, WORKSPACE),
            Err(CompactionRefusal::NotFounded)
        );
        let refusal = handed(&mut newcomer(), owner.device_public_key, sent(&forged)).unwrap_err();
        assert!(refusal.contains(&CompactionRefusal::NotFounded.to_string()), "{refusal}");

        let held = document_of(&peer);
        let unsigned = crate::workspace::base::rebase(
            &held,
            peer.workspace_actor_for(&owner.device_public_key),
            &key,
        )
        .unwrap();
        let refusal = handed(&mut newcomer(), owner.device_public_key, sent(&unsigned)).unwrap_err();
        assert!(refusal.contains(&CompactionRefusal::Unsigned.to_string()), "{refusal}");

        let next = crate::workspace::base::generation(&held).saturating_add(1);
        let by_an_editor = compaction::compact(
            &held,
            peer.workspace_actor_in(&guest.device_public_key, next),
            (&guest, &key),
            WORKSPACE,
            1,
        )
        .unwrap();
        assert_eq!(
            compaction::compacted_by(&by_an_editor, WORKSPACE, &owner.user_public_key),
            Err(CompactionRefusal::NotAdministrator)
        );
        let refusal =
            handed(&mut newcomer(), owner.device_public_key, sent(&by_an_editor)).unwrap_err();
        assert!(refusal.contains(&CompactionRefusal::NotAdministrator.to_string()), "{refusal}");
        // A device holding the history refuses it as the newer base too.
        let mut holder = newcomer();
        handed(&mut holder, owner.device_public_key, peer.workspace_message()).unwrap();
        let refusal = handed(&mut holder, guest.device_public_key, sent(&by_an_editor)).unwrap_err();
        assert!(refusal.contains(&CompactionRefusal::NotAdministrator.to_string()), "{refusal}");
        assert!(
            peer.compact_workspace(&guest, &key, at()).is_err(),
            "an editor's device makes no compaction"
        );
    }

    phase a_first_copy_takes_its_owner_only_from_a_founding_they_signed;
    // Anyone can write a first change naming the owner and listing the devices a newcomer
    // trusts. The newcomer takes its owner from it only when a device of that owner signed the
    // founding whole: not from one nobody signed, nor one carrying the owner's certificate
    // signed by another key, nor one whose signature the owner made over something else, nor
    // one whose member list has no root operation at all.
    {
        let (owner_key, owner) = owner();
        let stranger_key = SigningKey::from_bytes(&[62; 32]);
        let pending = |doc: &AutoCommit| crate::members::op::pending_writes(doc).unwrap();

        let signed = founding_naming(
            &owner,
            Some(&owner_key),
            Some(&|doc| owner_row_op((&owner, &owner_key), Vec::new(), pending(doc))),
        );
        let mut copy = newcomer();
        handed(&mut copy, owner.device_public_key, sent(&signed))
            .expect("a founding the owner's device signed whole");
        assert_eq!(compaction::verified_start(&signed, WORKSPACE), Ok(()));

        let unsigned = founding_naming(&owner, Some(&owner_key), None);
        let by_another_key = founding_naming(
            &owner,
            Some(&owner_key),
            Some(&|doc| owner_row_op((&owner, &stranger_key), Vec::new(), pending(doc))),
        );
        let over_something_else = founding_naming(
            &owner,
            Some(&owner_key),
            Some(&|_| owner_row_op((&owner, &owner_key), Vec::new(), [7; 32])),
        );
        let without_a_root = founding_naming(
            &owner,
            Some(&owner_key),
            Some(&|doc| {
                owner_row_op(
                    (&owner, &owner_key),
                    vec![crate::members::OpId([9; 32])],
                    pending(doc),
                )
            }),
        );
        assert!(
            crate::members::op::tests_support::held_ops(&without_a_root)
                .values()
                .all(|op| !op.parents.is_empty()),
            "the member list starts from no root"
        );
        let taken: Vec<_> = vec![
            ("a founding nobody signed", unsigned),
            ("the owner's certificate, signed by another key", by_another_key),
            ("the owner's signature over writes not the founding's", over_something_else),
            ("a member list with no root", without_a_root),
        ]
        .into_iter()
        .map(|(forged, doc)| (forged, first_copy_of(&doc)))
        .filter(|(_, (taken, start))| {
            !taken
                .as_ref()
                .is_err_and(|refusal| refusal.contains(&CompactionRefusal::NotFounded.to_string()))
                || *start != Err(CompactionRefusal::NotFounded)
        })
        .collect();
        assert!(taken.is_empty(), "a newcomer takes its owner from {taken:?}");
    }

    phase an_unsigned_founding_is_refused;
    // A first change naming the owner and listing their device, which no device signed: the
    // newcomer takes no owner from it, nor does its start check alone.
    {
        let (owner_key, owner) = owner();
        let (taken, start) = first_copy_of(&founding_naming(&owner, Some(&owner_key), None));
        assert!(
            taken.as_ref().is_err_and(
                |refusal| refusal.contains(&CompactionRefusal::NotFounded.to_string())
            ),
            "{taken:?}"
        );
        assert_eq!(start, Err(CompactionRefusal::NotFounded));
    }

    phase a_founding_signed_with_another_key_is_refused_even_with_the_owners_certificate;
    // The founding's operation carries the owner's device certificate, but another key signed
    // it: the newcomer takes no owner from it, nor does its start check alone.
    {
        let (owner_key, owner) = owner();
        let stranger_key = SigningKey::from_bytes(&[62; 32]);
        let founding = founding_naming(
            &owner,
            Some(&owner_key),
            Some(&|doc| {
                owner_row_op(
                    (&owner, &stranger_key),
                    Vec::new(),
                    crate::members::op::pending_writes(doc).unwrap(),
                )
            }),
        );
        let (taken, start) = first_copy_of(&founding);
        assert!(
            taken.as_ref().is_err_and(
                |refusal| refusal.contains(&CompactionRefusal::NotFounded.to_string())
            ),
            "{taken:?}"
        );
        assert_eq!(start, Err(CompactionRefusal::NotFounded));
    }

    phase a_first_copy_is_anchored_only_on_what_the_device_it_joined_through_signed;
    // A stranger founds a workspace of their own under this workspace's id, signed whole by
    // their own device, admits the newcomer's person and lists the newcomer's device: its
    // certificate is no secret. Whoever hands that over, plain or compacted into a base the
    // stranger signs, the newcomer refuses it: nothing in it was signed by the device it
    // joined through. The workspace's own history, carried by that device, it takes in, plain
    // or compacted, whether it joined through the owner's device or a member's.
    {
        let (owner_key, owner) = owner();
        let newcomer_key = SigningKey::from_bytes(&[72; 32]);
        let newcomer_device =
            primary_cert(&SigningKey::from_bytes(&[71; 32]), &newcomer_key, "newcomer");
        let joined_through = |admitter: &DeviceCert| {
            let mut copy =
                StatePeer::joined(WORKSPACE, admitter.clone(), vec![], RevocationList::new(), at())
                    .unwrap();
            copy.write_as_device(newcomer_device.device_public_key);
            copy.set_surfaces(Surfaces::from_source(Arc::new(Source(true))));
            copy
        };

        let keeper = primary_cert(
            &SigningKey::from_bytes(&[73; 32]),
            &SigningKey::from_bytes(&[74; 32]),
            "keeper",
        );
        let stranger_key = SigningKey::from_bytes(&[62; 32]);
        let stranger = primary_cert(&SigningKey::from_bytes(&[61; 32]), &stranger_key, "stranger");
        let mut theirs = StatePeer::new(
            WORKSPACE,
            stranger.clone(),
            vec![stranger.clone()],
            RevocationList::new(),
            at(),
        )
        .unwrap();
        crate::fixture::found(
            &mut theirs,
            (&stranger_key, &stranger),
            std::slice::from_ref(&stranger),
            Vec::new(),
            at(),
        );
        assert!(
            theirs
                .governance_mut()
                .declare_member(
                    newcomer_device.user_public_key,
                    crate::join::Role::Editor,
                    false,
                    None,
                    &stranger_key,
                    at(),
                )
                .unwrap()
        );
        // The newcomer's device row, written and signed by the stranger's device.
        let mut forged = document_of(&theirs);
        forged.set_actor(automerge::ActorId::from(stranger.device_public_key.to_vec()));
        let Some((automerge::Value::Object(_), identities)) =
            forged.get(ROOT, "peer_identities_v1").unwrap()
        else {
            panic!("the founding's device rows")
        };
        let row = crate::state::DeviceRow {
            device_cert: newcomer_device.clone(),
            revocations: vec![],
            admission: None,
            admissions: vec![],
            delegate: None,
            workspace_delegations: Vec::new(),
            removed: false,
            backup_runner: None,
            entry: None,
        };
        forged
            .put(
                &identities,
                hex::encode(newcomer_device.device_public_key),
                automerge::ScalarValue::Bytes(row.encode().unwrap()),
            )
            .unwrap();
        let op = crate::members::SignedMembershipOp::signed_writing(
            WORKSPACE,
            &stranger,
            &stranger_key,
            (crate::members::heads(&crate::members::op::tests_support::held_ops(&forged)), 2),
            crate::members::MembershipOpCommand::Governance {
                rows: vec![crate::workspace::GovernanceRow::Identities],
            },
            Some(crate::members::op::pending_writes(&forged).unwrap()),
        )
        .unwrap();
        crate::members::put_op(&mut forged, &op).unwrap();
        crate::fixture::sign_pending(&mut forged, &stranger_key);
        assert_eq!(compaction::verified_start(&forged, WORKSPACE), Ok(()));
        let compacted = compaction::compact(
            &forged,
            crate::workspace_device_actor_at(&stranger.device_public_key, 1),
            (&stranger, &stranger_key),
            WORKSPACE,
            3,
        )
        .unwrap();
        assert_eq!(compaction::verified_start(&compacted, WORKSPACE), Ok(()));
        let forgeries = [("their own founding", sent(&forged)), ("their own base", sent(&compacted))];

        let (mut peer, _, guest) = workspace_with(Role::Editor);
        let plain = peer.workspace_message();
        assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
        let compacted = peer.workspace_message();
        assert!(
            compaction::compacted_by(&document_of(&peer), WORKSPACE, &owner.user_public_key)
                .is_ok()
        );
        for (history, message) in [("plain", plain), ("compacted", compacted)] {
            for admitter in [&owner, &guest] {
                let mut copy = joined_through(admitter);
                handed(&mut copy, admitter.device_public_key, message.clone()).unwrap_or_else(
                    |refusal| panic!("the {history} history, through its holder: {refusal}"),
                );
                assert_eq!(copy.owner(), owner.user_public_key, "{history}");
            }
            // A server keeping the workspace for its owner signed nothing in it: the member's
            // device that joins through it takes the history on its own signed admission.
            let mut copy = StatePeer::joined(
                WORKSPACE,
                keeper.clone(),
                vec![],
                RevocationList::new(),
                at(),
            )
            .unwrap();
            copy.write_as_device(guest.device_public_key);
            copy.set_surfaces(Surfaces::from_source(Arc::new(Source(true))));
            handed(&mut copy, keeper.device_public_key, message.clone()).unwrap_or_else(
                |refusal| panic!("the {history} history, through its keeper: {refusal}"),
            );
            assert_eq!(copy.owner(), owner.user_public_key, "{history}");
        }
        let mut taken = Vec::new();
        for (forged, message) in forgeries {
            for admitter in [&owner, &keeper] {
                for from in [stranger.device_public_key, admitter.device_public_key] {
                    let mut copy = joined_through(admitter);
                    if handed(&mut copy, from, message.clone()).is_ok() {
                        taken.push((
                            forged,
                            admitter.device_label.clone(),
                            hex::encode(&from[..4]),
                            hex::encode(copy.owner()),
                        ));
                    }
                }
            }
        }
        assert!(taken.is_empty(), "a newcomer takes a stranger's workspace: {taken:?}");

    }

    phase a_strangers_real_workspace_relabelled_as_this_one_is_refused;
    // A stranger owns a real workspace Y, and the newcomer's person is a member of it: their
    // device signed its own admission there, on top of Y's founding. The stranger relabels Y's
    // history as this workspace, by a later change naming it or by a base they sign naming it,
    // and hands it to a newcomer that joined this workspace. What the newcomer's device signed
    // in Y it signed for Y: none of it counts here, and the copy is refused.
    {
        const Y: &str = "c4e1a7b2-5d3f-4e8a-9b0c-1d2e3f4a5b6c";
        let (_, owner) = owner();
        let (newcomer_key, newcomer_device) = crate::fixture::device(81, 82);
        let stranger_key = SigningKey::from_bytes(&[62; 32]);
        let stranger = primary_cert(&SigningKey::from_bytes(&[61; 32]), &stranger_key, "stranger");
        let mut y = StatePeer::new(Y, stranger.clone(), vec![stranger.clone()], RevocationList::new(), at())
            .unwrap();
        crate::fixture::found(
            &mut y,
            (&stranger_key, &stranger),
            std::slice::from_ref(&stranger),
            Vec::new(),
            at(),
        );
        assert!(crate::fixture::join(
            &mut y,
            &stranger_key,
            (&newcomer_key, &newcomer_device),
            83,
            at()
        ));
        let mut relabelled = document_of(&y);
        relabelled.set_actor(automerge::ActorId::from(stranger.device_public_key.to_vec()));
        relabelled.put(ROOT, "workspace", WORKSPACE).unwrap();
        relabelled.commit();
        let compacted = compaction::compact(
            &relabelled,
            automerge::ActorId::from(stranger.device_public_key.to_vec()),
            (&stranger, &stranger_key),
            WORKSPACE,
            3,
        )
        .unwrap();
        let mut taken = Vec::new();
        for (history, doc) in [("plain", &relabelled), ("compacted", &compacted)] {
            for from in [stranger.device_public_key, owner.device_public_key] {
                let mut copy =
                    StatePeer::joined(WORKSPACE, owner.clone(), vec![], RevocationList::new(), at())
                        .unwrap();
                copy.write_as_device(newcomer_device.device_public_key);
                copy.set_surfaces(Surfaces::from_source(Arc::new(Source(true))));
                if handed(&mut copy, from, sent(doc)).is_ok() {
                    taken.push((history, hex::encode(&from[..4]), hex::encode(copy.owner())));
                }
            }
        }
        assert!(taken.is_empty(), "a newcomer takes a stranger's relabelled workspace: {taken:?}");
    }

    phase a_newcomer_replays_from_an_administrators_compaction_without_what_was_withdrawn;
    // The owner saves a grant set and withdraws it, and makes the member an
    // administrator; the administrator's device compacts the workspace. A
    // device that joins afterwards takes the compaction, made and signed by
    // the administrator, and nothing of the withdrawn set.
    {
        let (mut peer, key, guest) = workspace_with(Role::Editor);
        let (owner_key, owner) = owner();
        assert!(
            peer.governance_mut()
                .put_saved_presets(&[preset("Secret plan")], &owner_key, at())
                .unwrap()
        );
        assert!(
            peer.governance_mut()
                .put_saved_presets(&[], &owner_key, at())
                .unwrap()
        );
        assert!(
            peer.governance_mut()
                .declare_member(guest.user_public_key, crate::join::Role::Editor, true, None, &owner_key, at())
                .unwrap()
        );
        assert!(ever_held(&document_of(&peer), "Secret plan"));
        assert!(peer.compact_workspace(&guest, &key, at()).unwrap());

        let mut copy = newcomer();
        handed(&mut copy, owner.device_public_key, peer.workspace_message())
            .expect("the administrator's compaction, carried by the device it joined through");
        let held = document_of(&copy);
        assert_eq!(
            compaction::compacted_by(&held, WORKSPACE, &owner.user_public_key),
            Ok(guest.user_public_key),
            "the history starts from the administrator's signed compaction"
        );
        assert!(!ever_held(&held, "Secret plan"), "the withdrawn set never reaches it");
        assert!(copy.governance().saved_presets().is_empty());
    }
}

tilo_test_env::scenario! {
    fn a_change_of_a_replaced_history_never_refuses_the_new_historys_number;

    phase the_new_change_ahead_of_its_parent_waits_and_the_old_one_goes;
    // A reader catching up from what its holder retained takes changes of the
    // history a base replaced after it took the base: each waits for a change
    // of that history, which never comes. The base's history numbers its
    // writers' changes again from the base, under each writer's actor of the
    // base's generation, and its change at a waiting old change's number can
    // itself come ahead of what it builds on. It is taken in to wait, never
    // refused, and the old one goes.
    {
        let (mut peer, _, _) = workspace_with(Role::Editor);
        let (owner_key, owner) = owner();
        let replaced = peer.workspace_actor_for(&owner.device_public_key);
        for name in ["One", "Two", "Three", "Four"] {
            assert!(
                peer.governance_mut()
                    .put_saved_presets(&[preset(name)], &owner_key, at())
                    .unwrap()
            );
        }
        let old = document_of(&peer).get_changes(&[]);
        assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
        let mut reader = newcomer();
        handed(&mut reader, owner.device_public_key, peer.workspace_message()).unwrap();
        let base = document_of(&peer).get_heads();
        let actor = peer.workspace_actor_for(&owner.device_public_key);
        assert_ne!(actor, replaced, "the base's generation numbers the device apart");
        for name in ["Five", "Six", "Seven"] {
            assert!(
                peer.governance_mut()
                    .put_saved_presets(&[preset(name)], &owner_key, at())
                    .unwrap()
            );
        }
        let new = document_of(&peer).get_changes(&base);
        let ahead = new.get(1..).expect("the base's history goes on");
        let numbered = ahead
            .iter()
            .find(|change| change.actor_id() == &actor)
            .expect("the owner's device writes the base's history");
        let superseded = old
            .iter()
            .find(|change| change.actor_id() == &replaced && change.seq() == numbered.seq())
            .expect("the history the base replaced holds the same number")
            .clone();
        let one = |changes: Vec<automerge::Change>| NeighbourMsg::SyncResp {
            changes: changes
                .into_iter()
                .map(crate::workspace::sent_change)
                .collect(),
            workspace: WORKSPACE.into(),
        };
        let from = TransportOrigin::RetainedServerDelta(owner.device_public_key);
        reader
            .receive_from(from, one(vec![superseded]), at())
            .expect("the old change, as a reader catching up replays it");
        reader
            .receive_from(from, one(ahead.to_vec()), at())
            .expect("the base's change at the old one's number, ahead of its parent");
        // The history it builds on, as the holder sends it once more.
        reader
            .receive_from(from, one(new.clone()), at())
            .expect("the base's history whole");
        assert_eq!(reader.workspace_heads(), peer.workspace_heads());
        let names = |peer: &StatePeer| {
            peer.governance()
                .saved_presets()
                .into_iter()
                .map(|preset| preset.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&reader), names(&peer));
    }
}

tilo_test_env::scenario! {
    fn a_base_that_names_an_admission_it_does_not_list_offers_it_again;

    phase a_verified_base_that_lists_the_device_holds_its_admission;
    // The copy takes an owner's signed compaction whose member list lists the device: the base
    // holds the admission its coverage names, so nothing is left to build on.
    {
        let (mut peer, _key, guest) = workspace_with(Role::Editor);
        let (owner_key, owner) = owner();
        let mut original = document_of(&peer);
        let guest_actor = peer.workspace_actor_for(&guest.device_public_key);
        let guest_change = original
            .get_changes(&[])
            .into_iter()
            .find(|change| change.actor_id() == &guest_actor)
            .expect("the guest's admission is in the history");
        assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
        let mut copy = newcomer();
        handed(&mut copy, owner.device_public_key, peer.workspace_message()).unwrap();
        assert_eq!(
            copy.base_coverage(&guest.device_public_key, &guest_change),
            crate::BaseCoverage::Held,
            "a verified base whose member list lists the device holds its admission"
        );
    }

    phase a_verified_base_that_does_not_list_the_device_offers_it_again;
    // A base whose coverage names the admission above but whose member list lacks the device
    // holds nothing to drop: the admission stays in the copy's signed store and is offered again,
    // never lost silently.
    {
        let (peer, _key, guest) = workspace_with(Role::Editor);
        let (owner_key, owner) = owner();
        let mut original = document_of(&peer);
        let guest_actor = peer.workspace_actor_for(&guest.device_public_key);
        let guest_change = original
            .get_changes(&[])
            .into_iter()
            .find(|change| change.actor_id() == &guest_actor)
            .expect("the guest's admission is in the history");
        // The base is made from the history with the guest's identity row taken out: its coverage
        // still names the guest's number, its member list does not list the guest.
        let mut stripped = original.clone();
        let identities = stripped
            .get(ROOT, "peer_identities_v1")
            .unwrap()
            .unwrap()
            .1;
        stripped
            .delete(&identities, hex::encode(guest.device_public_key))
            .unwrap();
        stripped.commit();
        let base = compaction::compact(
            &stripped,
            crate::workspace_device_actor_at(&owner.device_public_key, 1),
            (&owner, &owner_key),
            WORKSPACE,
            1,
        )
        .unwrap();
        let mut copy = newcomer();
        handed(&mut copy, owner.device_public_key, sent(&base)).unwrap();
        assert_eq!(
            copy.base_coverage(&guest.device_public_key, &guest_change),
            crate::BaseCoverage::Unlisted,
            "a base that names the number but does not list the device holds nothing to drop"
        );
    }

    phase a_verified_base_that_keeps_the_device_removed_holds_no_admission;
    // A base whose row for the device is kept marked removed is not one that lists the device:
    // the admission is not held, and the copy's governance decides what the device signs next.
    {
        let (mut peer, _key, guest) = workspace_with(Role::Editor);
        let (owner_key, owner) = owner();
        let mut original = document_of(&peer);
        let guest_actor = peer.workspace_actor_for(&guest.device_public_key);
        let guest_change = original
            .get_changes(&[])
            .into_iter()
            .find(|change| change.actor_id() == &guest_actor)
            .expect("the guest's admission is in the history");
        assert!(
            peer.governance_mut()
                .forget_device(guest.device_public_key, &owner_key, at())
                .unwrap(),
            "the workspace takes the guest off its member list"
        );
        assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
        let mut copy = newcomer();
        handed(&mut copy, owner.device_public_key, peer.workspace_message()).unwrap();
        assert_eq!(
            copy.base_coverage(&guest.device_public_key, &guest_change),
            crate::BaseCoverage::Removed,
            "a base that keeps the device's row marked removed does not list it"
        );
    }
}

/// A device that signed itself into a workspace and was away while its history started over
/// enters it again: the holder it asks answers the newer base, which holds the admission the
/// device still offers from the history that base replaced. The device signs nothing new on it
/// rather than refusing, though every device that held its older history is gone. A change of
/// another history under a number the base covers stays refused.
#[test]
fn a_device_whose_admission_a_newer_base_holds_enters_on_that_base() {
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    let (owner_key, owner) = owner();
    let earlier = peer.own_admissions(&guest.device_public_key);
    assert!(!earlier.is_empty(), "the guest signed itself in");
    // The guest's first change again, under the number the base covers, of another history.
    let mut elsewhere =
        AutoCommit::new().with_actor(peer.workspace_actor_for(&guest.device_public_key));
    elsewhere.put(ROOT, "value", "elsewhere").unwrap();
    elsewhere.commit();
    let elsewhere = elsewhere
        .get_last_local_change()
        .unwrap()
        .raw_bytes()
        .to_vec();
    assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
    let governance = vec![postcard::to_stdvec(&peer.workspace_message()).unwrap()];
    let enter = |earlier: &[Vec<u8>]| {
        crate::own_admission::further_device_row_turn(
            WORKSPACE,
            (&governance, earlier),
            &guest,
            &key,
            at(),
        )
    };
    let row = enter(&earlier).expect("the base holds what the device signed before");
    assert!(row.is_empty(), "the base lists the device already: {row:?}");
    let refused = enter(&[earlier, vec![elsewhere]].concat())
        .expect_err("a change of another history under a covered number is not held")
        .to_string();
    assert!(refused.contains("does not build on"), "{refused}");
}

/// What a base replaced is read from the base itself: an editor's later write of the live key,
/// naming a change of another history, does not make that change read as held.
#[test]
fn a_live_write_of_what_a_base_replaced_holds_nothing() {
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    let (owner_key, owner) = owner();
    let earlier = peer.own_admissions(&guest.device_public_key);
    let mut elsewhere =
        AutoCommit::new().with_actor(peer.workspace_actor_for(&guest.device_public_key));
    elsewhere.put(ROOT, "value", "elsewhere").unwrap();
    elsewhere.commit();
    let elsewhere = elsewhere.get_last_local_change().unwrap();
    assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
    let mut doc = document_of(&peer).with_actor(peer.workspace_actor_for(&guest.device_public_key));
    let mut forged: Vec<u8> = crate::workspace::base::replaced(&doc)
        .into_iter()
        .flatten()
        .collect();
    forged.extend_from_slice(&elsewhere.hash().0);
    let forged = automerge::ScalarValue::Bytes(forged);
    doc.put(ROOT, crate::workspace::base::REPLACED_KEY, forged)
        .unwrap();
    doc.commit();
    let governance = vec![postcard::to_stdvec(&sent(&doc)).unwrap()];
    let offered = [earlier, vec![elsewhere.raw_bytes().to_vec()]].concat();
    let refused = crate::own_admission::further_device_row_turn(
        WORKSPACE,
        (&governance, &offered),
        &guest,
        &key,
        at(),
    )
    .expect_err("the base never replaced the change of another history")
    .to_string();
    assert!(refused.contains("does not build on"), "{refused}");
}

/// A device the workspace took off its member list after the base that holds its admission signs
/// nothing new on it: the base holds what it signed before, and the removal written after that
/// base is what refuses it, as it refuses any device the workspace no longer lists.
#[test]
fn a_device_taken_off_the_member_list_after_a_base_is_refused_by_that_removal() {
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    let (owner_key, owner) = owner();
    let earlier = peer.own_admissions(&guest.device_public_key);
    assert!(!earlier.is_empty(), "the guest signed itself in");
    assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
    assert!(
        peer.governance_mut()
            .forget_device(guest.device_public_key, &owner_key, at())
            .unwrap(),
        "the workspace takes the guest off its member list"
    );
    let governance = vec![postcard::to_stdvec(&peer.workspace_message()).unwrap()];
    let refused = crate::own_admission::further_device_row_turn(
        WORKSPACE,
        (&governance, &earlier),
        &guest,
        &key,
        at(),
    )
    .expect_err("a device off the member list signs nothing new")
    .to_string();
    assert!(
        refused.contains("took this device off its member list"),
        "{refused}"
    );
}

/// The same for a device the workspace took off its member list before the base that replaced
/// its admission: the base keeps its row marked removed and holds what it signed before, and the
/// governance that took it off the member list is what refuses it. Its person is a member still:
/// the device is refused for what the workspace took away, not for who its person is.
#[test]
fn a_device_taken_off_the_member_list_before_a_base_is_refused_the_same_way() {
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    let (owner_key, owner) = owner();
    let earlier = peer.own_admissions(&guest.device_public_key);
    assert!(!earlier.is_empty(), "the guest signed itself in");
    assert!(
        peer.governance_mut()
            .forget_device(guest.device_public_key, &owner_key, at())
            .unwrap(),
        "the workspace takes the guest off its member list"
    );
    assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
    let governance = vec![postcard::to_stdvec(&peer.workspace_message()).unwrap()];
    let refused = crate::own_admission::further_device_row_turn(
        WORKSPACE,
        (&governance, &earlier),
        &guest,
        &key,
        at(),
    )
    .expect_err("a device off the member list signs nothing new")
    .to_string();
    assert!(
        refused.contains("took this device off its member list"),
        "{refused}"
    );
}

/// A device the workspace took off its member list before a base and took back after it enters
/// on that base: the base keeps its row marked removed, which lists no device but holds what it
/// signed before, and the governance lists it again.
#[test]
fn a_device_taken_back_after_a_base_that_keeps_it_removed_enters_on_that_base() {
    use tilo_user_identity::StatementSigner as _;
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    let (owner_key, owner) = owner();
    let earlier = peer.own_admissions(&guest.device_public_key);
    let administrator = tilo_action_policy::roles::administrator_grant(
        WORKSPACE,
        &hex::encode(guest.user_public_key),
        tilo_action_policy::Grantee::person(hex::encode(owner.user_public_key)),
    );
    let granted = peer
        .governance_mut()
        .put_member_grants(&[administrator], &owner_key, at());
    assert!(
        granted.unwrap(),
        "the guest's person administers the workspace"
    );
    let forgotten = peer
        .governance_mut()
        .forget_device(guest.device_public_key, &owner_key, at());
    assert!(
        forgotten.unwrap(),
        "the workspace takes the guest off its member list"
    );
    assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
    // The guest's other device, keeping its person's root, takes it back.
    let root = SigningKey::from_bytes(&[41; 32]);
    let holder_key = SigningKey::from_bytes(&[45; 32]);
    let holder = crate::fixture::member_cert(&root, &holder_key, "holder");
    let listed = peer
        .governance_mut()
        .admit_member_device(&holder, &holder_key, at());
    assert!(listed.unwrap(), "the guest's other device lists itself");
    let digest = tilo_user_identity::root_holder::root_holder_digest(&holder.device_public_key);
    let marked = root.sign_digest(&digest).unwrap();
    let taken_back = peer
        .governance_mut()
        .readmit_device(&guest, marked, &holder_key, at());
    assert!(
        taken_back.unwrap(),
        "the device keeping the root takes the guest back"
    );
    let governance = vec![postcard::to_stdvec(&peer.workspace_message()).unwrap()];
    let row = crate::own_admission::further_device_row_turn(
        WORKSPACE,
        (&governance, &earlier),
        &guest,
        &key,
        at(),
    )
    .expect("the base holds what the device signed before, and the governance lists it");
    assert!(
        row.is_empty(),
        "the governance lists the device again: {row:?}"
    );
}

/// A base names every change of the history it replaced by its whole hash, so the change a device
/// offers again is held only when the base replaced exactly that change; the histories before
/// that one it names by their governance heads alone.
#[test]
fn a_base_names_every_change_it_replaced_by_its_whole_hash() {
    use crate::workspace::base::{replaced, replaced_heads};
    use std::collections::BTreeSet;
    let (mut peer, _key, guest) = workspace_with(Role::Editor);
    let (owner_key, owner) = owner();
    let hashes = |peer: &StatePeer| -> BTreeSet<[u8; 32]> {
        let mut doc = document_of(peer);
        doc.get_changes(&[])
            .iter()
            .map(|change| change.hash().0)
            .collect()
    };
    let first = hashes(&peer);
    assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
    assert_eq!(replaced(&document_of(&peer)), first);
    let forgotten = peer
        .governance_mut()
        .forget_device(guest.device_public_key, &owner_key, at());
    assert!(forgotten.unwrap(), "something is written past the base");
    let second = hashes(&peer);
    assert!(peer.compact_workspace(&owner, &owner_key, at()).unwrap());
    let doc = document_of(&peer);
    assert_eq!(
        replaced(&doc),
        second,
        "only the history just replaced, in full"
    );
    let heads = first
        .union(&second)
        .map(collab_types::governance_head)
        .collect();
    assert_eq!(
        replaced_heads(&doc),
        heads,
        "every history before it by its heads"
    );
}

/// A base made before bases named what they replaced by whole hashes names none of it: it holds a
/// device's admission by its number, as it did, and the device enters on it as it did.
#[test]
fn a_base_from_before_whole_hashes_holds_an_admission_by_its_number() {
    let (peer, key, guest) = workspace_with(Role::Editor);
    let (owner_key, owner) = owner();
    let earlier = peer.own_admissions(&guest.device_public_key);
    // The base as a build of before made it: what it replaced under the key that build wrote.
    let actor = peer.workspace_actor_in(&owner.device_public_key, 1);
    let mut made =
        crate::workspace::base::rebase(&document_of(&peer), actor.clone(), &owner_key).unwrap();
    let mut change = made.get_last_local_change().unwrap().decode();
    for op in &mut change.operations {
        if op.key == automerge::legacy::Key::Map(crate::workspace::base::REPLACED_KEY.into()) {
            op.key = automerge::legacy::Key::Map("base_replaced_v1".into());
        }
    }
    change.hash = None;
    let change =
        crate::workspace::signature::sign_stored(&automerge::Change::from(change), &owner_key)
            .unwrap();
    let mut old = crate::workspace::candidate(None, &[change.raw_bytes().to_vec()]).unwrap();
    let command = crate::members::MembershipOpCommand::Compact {
        workspace: WORKSPACE.into(),
        generation: 1,
        base: change.hash().0,
    };
    let signed = crate::members::SignedMembershipOp::signed(
        WORKSPACE,
        &owner,
        &owner_key,
        Vec::new(),
        1,
        command,
    );
    old.set_actor(actor);
    old.put(
        ROOT,
        compaction::COMPACTION_KEY,
        signed.unwrap().to_bytes().unwrap(),
    )
    .unwrap();
    crate::workspace::signature::commit(
        &mut old,
        &owner_key,
        &automerge::transaction::CommitOptions::default(),
    )
    .unwrap();
    let governance = vec![postcard::to_stdvec(&sent(&old)).unwrap()];
    let row = crate::own_admission::further_device_row_turn(
        WORKSPACE,
        (&governance, &earlier),
        &guest,
        &key,
        at(),
    )
    .expect("the base holds the admission by its number");
    assert!(row.is_empty(), "the base lists the device already: {row:?}");
}
