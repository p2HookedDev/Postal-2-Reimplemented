use super::*;

#[test]
fn load_urls() {
    assert_eq!(load_slot("?load=21"), Some(21));
    assert_eq!(load_slot("?Game=GameTypes.AWPGameInfo?LOAD=3"), Some(3));
    assert_eq!(load_slot("Suburbs-3?peer#Telepad"), None);
    assert_eq!(load_slot("?load=x"), None);
}

#[test]
fn a_waiting_save_is_written_to_the_game_folder_it_was_made_in() {
    use p2_bevy_assets::library::{PARADISE_LOST_FOLDER, SYSTEM_FOLDER};
    use p2_host::game_dir::{enter_game, user_data};

    const SLOT: i32 = 3;
    if !crate::isolated::game_folder(module_path!(), "a_waiting_save_is_written_to_the_game_folder_it_was_made_in") {
        return;
    }

    let install = format!("p2-no-such-install-{}", std::process::id());
    let root = std::env::temp_dir().join(&install);
    let own = user_data().unwrap().join(&install);
    assert!(!root.exists() && !own.exists());
    let save = SaveGame::decode(b"P2RSAVE\0\x04\0\0\0\x01M\0\0\0\0").unwrap();

    enter_game(&root, &root.join(PARADISE_LOST_FOLDER).join(SYSTEM_FOLDER));
    let made_in = save_file(save_dir(), SLOT).unwrap();
    let expected = save.encode().unwrap();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let earlier = IoTaskPool::get_or_init(bevy::tasks::TaskPool::default).spawn(async move { held.recv().unwrap() });
    *LAST_WRITE.lock().unwrap() = Some(earlier);
    write(SLOT, save_dir(), Box::new(save));

    enter_game(&root, &root.join(SYSTEM_FOLDER));
    let entered = save_file(save_dir(), SLOT).unwrap();
    assert!(made_in.starts_with(&own) && entered.starts_with(&own) && made_in != entered);
    std::fs::create_dir_all(entered.parent().unwrap()).unwrap();
    std::fs::write(&entered, b"preserve").unwrap();
    release.send(()).unwrap();
    finish_writes();
    let written = [made_in, entered].map(std::fs::read);
    std::fs::remove_dir_all(own).unwrap();
    assert_eq!(written.map(Result::unwrap), [expected, b"preserve".to_vec()]);
}
