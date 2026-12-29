use super::{LoadingBackdrop::*, Session, backdrop, movie_root};
use p2_bevy_assets::library::{PARADISE_LOST_FOLDER, SYSTEM_FOLDER};

#[test]
fn movies_follow_the_active_maps_system_folder() {
    let mut session = Session::new("base".into());
    let expansion = session.root.join(PARADISE_LOST_FOLDER);
    assert_eq!(movie_root(&session), session.root);
    session.map_system = Some(expansion.join(SYSTEM_FOLDER));
    assert_eq!(movie_root(&session), expansion);
    session.map_system = Some(session.root.join(SYSTEM_FOLDER));
    assert_eq!(movie_root(&session), session.root);
}

#[test]
fn keep_the_same_backdrop_until_reveal() {
    for (map, expected) in [(None, Black), (Some("old"), Travel)] {
        let mode = backdrop(Live, true, map, false);
        assert!(mode == expected);
        let mode = backdrop(mode, false, Some("new"), true);
        assert!(mode == expected);
        assert!(backdrop(mode, false, Some("new"), false) == Live);
    }
    assert!(backdrop(Travel, false, None, false) == Live);
}
