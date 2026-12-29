use crate::effects::liquids::layer::{EMIT_FROM, EMIT_WORDS, MOST_EMITS};
use crate::gpu::shaders::shader_const;

#[test]
fn source_writes_match_shader_layout_and_keep_unchanged_ends() {
    use super::{LayerSource, shader_bytes, source_span};
    let a = LayerSource { x: 1.0, y: 2.0, radius: 3.0, amount: 4.0, kind: 5.0, adds: 6, seed: 7, z: 8.0, grade_x: 9.0, grade_y: 10.0 };
    let b = LayerSource::default();
    let old = [a, b, a];
    assert_eq!(bytemuck::cast_slice::<_, u8>(&old), shader_bytes(&old[..]));
    assert_eq!(source_span(&old, &[a, a, a]), 1..2);
    assert!(source_span(&old, &old).is_empty());
    assert_eq!(source_span(&old[..1], &old), 1..3);
    assert!(source_span(&old, &old[..1]).is_empty());
    assert_eq!(source_span(&old, &[b, a]), 0..2);
}

#[test]
fn the_shader_knows_the_emit_ring() {
    let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
    assert_eq!(["EMIT_FROM", "MOST_EMITS", "EMIT_WORDS"].map(|name| shader_const(layer, name) as u32), [EMIT_FROM, MOST_EMITS, EMIT_WORDS]);
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(super::LayerStep as "Step" in super::FILE, { seconds, film, drying, pull, damping, seed, elapsed, pad });
    shader_layout!(super::super::layer::LayerSlot as "Slot" in super::FILE, { around, first_source, sources, atlas_x, atlas_y, mid, first_kick, kicks, plane, down });
    shader_layout!(super::super::layer::LayerSource as "Source" in super::FILE, { x, y, radius, amount, kind, adds, seed, z, grade_x, grade_y });
    shader_layout!(super::super::kicks::Kick as "Kick" in super::FILE, { x, y, z, reach, crater, push, way_x, way_y, age, wave, probe, kind });
}
