use super::{backdrop, LoadingBackdrop::*};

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
