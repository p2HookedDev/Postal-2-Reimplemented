use super::*;
use crate::ai_move::LatentMove;
use crate::memory::{Array, Heap};

fn sample() -> SaveGame {
    let mem = Mem {
        words: vec![1, 0, 3, 0x3f80_0000],
        heap: vec![
            Heap::Str("Hello, \"world\"".into()),
            Heap::Array(Array { len: 2, mem: Mem { words: vec![2, 1], heap: vec![Heap::Str(String::new().into())] } }),
        ],
    };
    let state = SavedState {
        position: Position {
            state: ("Postal2Game".to_owned(), 12),
            name: 1,
            code_state: ("Engine".to_owned(), 7),
            code: Some(4),
        },
        latent: Latent::Sleep(0.5),
    };
    SaveGame {
        map: "Suburbs-3".to_owned(),
        options: vec!["Game=GameTypes.GameSinglePlayer".to_owned()],
        names: vec!["None".to_owned(), "Walking".to_owned()],
        externals: vec![("Engine.Actor".to_owned(), "Class".to_owned())],
        objects: vec![
            SavedObject { path: "Suburbs-3.Pawn3".to_owned(), class: "Postal2Game.P2Pawn".to_owned(), mem, state: Some(state), probes_disabled: 1 << 40 },
            SavedObject { path: "Transient.Foo0".to_owned(), class: "Engine.Foo".to_owned(), mem: Mem::default(), state: None, probes_disabled: 0 },
        ],
    }
}

#[test]
fn round_trips() {
    let mut save = sample();
    let actions = [
        Latent::Idle, Latent::Sleep(0.0), Latent::Animation(1, -2),
        Latent::Interpolation(2), Latent::Move(LatentMove::FinishRotation),
    ];
    for (index, action) in actions.into_iter().enumerate() {
        assert_eq!(postcard::to_extend(&action, Vec::new()).unwrap()[0], index as u8);
        save.objects[0].state.as_mut().unwrap().latent = action;
        let bytes = save.encode().unwrap();
        assert_eq!(body(&bytes).unwrap().0, 4);
        assert_eq!(SaveGame::decode(&bytes).unwrap(), save);
        assert_eq!(save_map(&bytes).unwrap(), "Suburbs-3");
    }
}

#[test]
fn refuses_bad_files() {
    let bytes = sample().encode().unwrap();
    assert!(matches!(SaveGame::decode(b"nonsense"), Err(SaveError::BadMagic)));
    let mut other = bytes.clone();
    other[MAGIC.len()] = 99;
    assert!(matches!(SaveGame::decode(&other), Err(SaveError::Version(99))));
    for cut in [MAGIC.len() + 4, bytes.len() / 2, bytes.len() - 1] {
        assert!(SaveGame::decode(&bytes[..cut]).is_err(), "cut at {cut}");
    }
    let mut huge = bytes[..MAGIC.len() + 4].to_vec();
    huge.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x0f]);
    assert!(matches!(SaveGame::decode(&huge), Err(SaveError::Data(_))));
}

#[test]
fn refuses_old_versions() {
    let mut old = MAGIC.to_vec();
    old.extend_from_slice(&2u32.to_le_bytes());
    old.extend_from_slice(&9u32.to_le_bytes());
    old.extend_from_slice(b"Suburbs-3");
    assert!(matches!(SaveGame::decode(&old), Err(SaveError::Version(2))));
    assert!(matches!(save_map(&old), Err(SaveError::Version(2))));
}

#[test]
fn console_commands() {
    let empty = std::env::temp_dir();
    let loader = p2_package::Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let command = |vm: &mut Vm<&p2_package::Loader>, text: &str| match vm.call_native("ConsoleCommand", None, &mut [Value::Str(text.into())]) {
        Ok(Some(Value::Str(answer))) => answer,
        other => panic!("{text}: {other:?}"),
    };
    assert_eq!(command(&mut vm, "SaveGame 3"), "0".into());
    let dir = crate::test_dir::TestDir::new("save-test");
    std::fs::write(dir.join(save_file_name(7)), sample().encode().unwrap()).unwrap();
    vm.set_save_dir(dir.to_path_buf());
    assert_eq!(command(&mut vm, "CHECKSAVEGAME 7"), "1".into());
    assert_eq!(command(&mut vm, "CHECKSAVEGAME 8"), "0".into());
    assert_eq!(command(&mut vm, "checksavegame nonsense"), "0".into());
    assert!(command(&mut vm, "GETGMTIME").parse::<u64>().unwrap() > 1_700_000_000);
    assert!(vm.delete_save(7));
    assert_eq!(command(&mut vm, "CHECKSAVEGAME 7"), "0".into());
    assert!(dir.join(DELETED).join(save_file_name(7)).is_file());
    assert!(!vm.delete_save(7));
}

#[test]
fn delete_save_keeps_each_reused_slot_and_rejects_nonfiles() {
    let root = crate::test_dir::TestDir::new("delete-slot");
    let loader = p2_package::Loader::new(&root, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    let slot = 7;
    let delete = |vm: &mut Vm<_>| vm.call_native("DeleteSave", None, &mut [Value::Int(slot)]).unwrap();
    let missing = Some(Value::Bool(false));
    assert_eq!(delete(&mut vm), missing);
    vm.set_save_dir(root.to_path_buf());
    let source = root.join(save_file_name(slot));
    let deleted = root.join(DELETED);
    let retail = root.join("Save7.usa");
    std::fs::write(&retail, b"original").unwrap();
    assert_eq!(delete(&mut vm), missing);
    assert!(!deleted.exists());
    vm.host.saved_slots.insert(slot);
    std::fs::write(&source, b"first").unwrap();
    std::fs::write(&deleted, b"blocked").unwrap();
    assert_eq!(delete(&mut vm), missing);
    assert!(vm.host.saved_slots.contains(&slot));
    assert_eq!(std::fs::read(&source).unwrap(), b"first");
    std::fs::remove_file(&deleted).unwrap();
    for bytes in [b"first".as_slice(), b"second", b"third"] {
        std::fs::write(&source, bytes).unwrap();
        assert_eq!(delete(&mut vm), Some(Value::Bool(true)));
        assert!(!vm.save_exists(slot));
        assert_eq!(delete(&mut vm), missing);
    }
    let mut copies: Vec<_> = std::fs::read_dir(&deleted).unwrap().map(|e| std::fs::read(e.unwrap().path()).unwrap()).collect();
    copies.sort();
    assert_eq!(copies, [b"first".as_slice(), b"second", b"third"]);
    assert_eq!(std::fs::read(deleted.join(save_file_name(slot))).unwrap(), b"first");
    std::fs::create_dir(&source).unwrap();
    assert_eq!(delete(&mut vm), missing);
    assert!(source.is_dir());
    assert_eq!(std::fs::read(retail).unwrap(), b"original");
}

#[test]
fn latent_moves_keep_their_numbers() {
    let moves = [
        LatentMove::MoveTo,
        LatentMove::MoveToward,
        LatentMove::FinishRotation,
        LatentMove::WaitForLanding,
        LatentMove::MoveToWithRadius,
        LatentMove::MoveTowardWithRadius,
        LatentMove::WaitToSeeEnemy,
    ];
    for (number, latent) in moves.into_iter().enumerate() {
        let bytes = postcard::to_extend(&latent, Vec::new()).unwrap();
        assert_eq!(bytes, [number as u8]);
        assert_eq!(postcard::from_bytes::<LatentMove>(&bytes).unwrap(), latent);
    }
}
