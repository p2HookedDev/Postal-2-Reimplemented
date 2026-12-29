use super::*;

#[test]
fn remap_lookup() {
    let glyph = |start_u| FontCharacter { start_u, start_v: 0, u_size: 1, v_size: 1, texture: 0 };
    let font = Font { characters: vec![glyph(0), glyph(1)], textures: Vec::new(), kerning: 0, remap: vec![(65, 1), (65, 0), (67, 0)], is_remapped: true };
    assert_eq!(font.glyph('A').map(|g| g.start_u), Some(1));
    assert_eq!(font.glyph('C').map(|g| g.start_u), Some(0));
    assert!(font.glyph('B').is_none());
}

#[test]
fn an_empty_glyph_has_an_entry_but_no_glyph() {
    let glyph = |u_size| FontCharacter { start_u: 0, start_v: 0, u_size, v_size: 1, texture: 0 };
    let font = Font { characters: vec![glyph(0), glyph(1)], textures: Vec::new(), kerning: 0, remap: Vec::new(), is_remapped: false };
    assert_eq!(font.character('\0').map(|g| g.u_size), Some(0));
    assert!(font.glyph('\0').is_none());
    assert!(font.character('\u{2}').is_none());
}
