use super::*;
use crate::gpu::shaders::shader_const;

struct FaceAt(f32);

impl Surfaces for FaceAt {
    fn hit(&self, from: Vector, to: Vector) -> Option<(Vector, Vector)> {
        let t = (self.0 - from.x) / (to.x - from.x);
        (0.0..=1.0).contains(&t).then(|| (from + (to - from) * t, Vector::new(1.0, 0.0, 0.0)))
    }
}

fn word(texel: u32, kind: u32, turn: u32, pace: u32) -> u32 {
    texel | kind << 14 | turn << 16 | pace << 24
}

#[test]
fn the_shader_writes_the_records_this_reads() {
    let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
    assert_eq!(["FOOT", "DRIP", "SPILL", "BOW"].map(|name| shader_const(layer, name) as u32), [FOOT, DRIP, SPILL, BOW]);
    assert_eq!(shader_const(layer, "SPEED_STEP") as f32, SPEED_STEP);
}

#[test]
fn a_record_reads_its_texel_kind_way_speed_liquid_and_volume() {
    let record = Record::read(&[7, word(2 * SIDE + 10, BOW, 64, 30), f32::from(FluidType::Urine as u8).to_bits(), 2.0_f32.to_bits()]);
    assert_eq!((record.slot, record.texel, record.kind, record.speed, record.liquid, record.volume), (7, 2 * SIDE + 10, BOW, 120.0, FluidType::Urine, 2.0));
    assert!(record.way.x.abs() < 1e-6 && (record.way.y - 1.0).abs() < 1e-6, "a quarter turn is +y: {:?}", record.way);
}

#[test]
fn a_foot_or_drip_record_falls_off_the_real_face_with_its_volume_and_kind() {
    let tile = PlaneTile { corner: Vector::new(100.0, 0.0, 50.0), along: Vector::new(0.0, 1.0, 0.0), across: Vector::new(0.0, 0.0, 1.0), normal: Vector::new(1.0, 0.0, 0.0), shift: 0.0, slot: 3 };
    let origin = Vec3::new(5.0, 6.0, 7.0);
    let record = Record::read(&[3, word(2 * SIDE + 10, DRIP, 0, 0), f32::from(FluidType::Urine as u8).to_bits(), 2.0_f32.to_bits()]);
    let radius = sphere_radius(2.0);
    let out = Vec3::from(to_bevy(tile.normal));
    for (face, surfaces) in [(104.0, Some(&FaceAt(104.0))), (100.0 + WALL_FIT, None)] {
        let drop = plane_drop(&tile, &record, origin, surfaces);
        let on_face = Vec3::from(to_bevy(Vector::new(face, 10.5 * TEXEL, 50.0 + 2.5 * TEXEL))) + origin;
        assert_eq!((drop.volume, drop.kind, drop.radius), (2.0, FluidType::Urine, radius));
        assert!(((drop.at - on_face).dot(out) - (radius + CLEAR)).abs() < 1e-4 && (drop.at - on_face).reject_from(out).length() < 1e-4, "{drop:?}");
        assert!(drop.velocity.y == -FALL && (drop.velocity.dot(out) - OUT).abs() < 1e-5, "it falls, a little out from the face");
    }
}

#[test]
fn a_spill_leaves_past_the_edge_at_the_ledge_height_along_its_pour() {
    let record = Record::read(&[0, word(0, SPILL, 0, 200), f32::from(FluidType::Blood as u8).to_bits(), 3.0_f32.to_bits()]);
    let floor = Vector::new(11.0, 21.0, 40.0);
    let drop = spill_drop(&record, floor, Vec3::ZERO);
    let ahead = Vec3::from(to_bevy(floor + Vector::new(TEXEL, 0.0, drop.radius + CLEAR)));
    assert!(drop.at.distance(ahead) < 1e-4, "{drop:?}");
    assert!(drop.velocity.distance(Vec3::from(to_bevy(Vector::new(SPILL_PACE[1], 0.0, 0.0)))) < 1e-3, "a fast pour leaves at the most pace");
    assert_eq!(drop.volume, 3.0);
}

#[test]
fn spray_flies_ahead_and_up_and_spray_off_a_held_puddle_carries_nothing() {
    let record = Record::read(&[0, word(0, BOW, 0, 25), f32::from(FluidType::Blood as u8).to_bits(), 0.0_f32.to_bits()]);
    let drop = bow_drop(&record, Vector::new(0.0, 0.0, 10.0), Vec3::ZERO, [0.5, 1.0]);
    let velocity = Vector::new(drop.velocity.x, drop.velocity.z, drop.velocity.y);
    assert!((velocity.x - 100.0).abs() < 1e-3 && velocity.y.abs() < 1e-3 && (velocity.z - 100.0 * BOW_LIFT).abs() < 1e-3, "{velocity:?}");
    assert!(drop.volume == 0.0 && (drop.radius - BOW_RADIUS[1]).abs() < 1e-6, "{drop:?}");
}
