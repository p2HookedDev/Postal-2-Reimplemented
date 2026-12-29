use p2_bevy_assets::static_mesh_to_meshes;

use super::super::mesh_sections::static_section;
use super::super::mesh_sections::tests::{faded_mesh, vertex_masked};
use super::*;

#[test]
fn a_null_or_missing_decoration_material_has_none() {
    let materials = [7, 0];
    assert_eq!(decoration_material(&materials, 0), Some(7));
    assert_eq!(decoration_material(&materials, 1), None);
    assert_eq!(decoration_material(&materials, 2), None);
}

#[test]
fn a_vertex_between_texel_centres_reaches_both_texels() {
    let alpha = [0, 255, 0, 0];
    let at = |texel: f32| [(texel + 0.5) / 4.0, 0.5];
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(0.0)), 0.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(1.0 / 3.0)), 1.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(2.0 - 1.0 / 3.0)), 1.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(2.0)), 0.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(3.0)), 0.0);
}

#[test]
fn a_vertex_masked_decoration_stays_unlit_and_keeps_its_light_colour() {
    let mesh = faded_mesh();
    for (combiner, masked) in [(None, true), (Some(1), false)] {
        let found = vertex_masked(combiner);
        let section = static_section(&mut static_mesh_to_meshes(&mesh).remove(0), &mesh, Some(found));
        let drawn = decoration_section(&section, [255, 64, 0]);
        let tint = [modulate_2x(255), modulate_2x(64), modulate_2x(0), 1.0];
        assert_eq!((drawn.tint, drawn.no_scene_lights, drawn.fullbright), (tint, true, masked));
        assert_eq!(drawn.layers.stages.unwrap().tint, if masked { tint } else { [1.0; 4] });
    }
}
