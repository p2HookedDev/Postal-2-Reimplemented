use super::*;

#[test]
fn a_song_missing_from_the_music_folder_is_found_on_an_ogg_search_path() {
    let root = std::env::temp_dir().join(format!("p2-song-path-{}", std::process::id()));
    let (system, music, extra) = (root.join("System"), root.join("Music"), root.join("ExtraMusic"));
    for dir in [&system, &music, &extra] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(music.join("Here.ogg"), b"").unwrap();
    std::fs::write(extra.join("Away.ogg"), b"").unwrap();
    std::fs::write(extra.join("Package.u"), b"").unwrap();
    let loader = Loader::new(&system, &[r"..\ExtraMusic\*.ogg".to_owned(), r"..\ExtraMusic\*.u".to_owned()]).unwrap();
    assert_eq!(song_path(&music, &loader, "Here"), Some(music.join("Here.ogg")));
    assert_eq!(song_path(&music, &loader, "away.ogg").and_then(|path| path.file_name().map(|name| name.to_ascii_lowercase())), Some("away.ogg".into()));
    assert_eq!(song_path(&music, &loader, "Package"), None);
    assert_eq!(song_path(&music, &loader, "Nowhere"), None);
}
