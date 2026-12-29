use super::*;
use bevy::math::{Mat4, Vec4};

fn walk_of(volume: &[Vec4], occluder: &[Vec4]) -> WorldZoneVolumes {
    let mut sets = vec![[0; 4]; 256];
    let zone = 3;
    sets[zone] = [256, 1, 257, u32::from(!occluder.is_empty())];
    sets.push([0, volume.len() as u32, 0, 0]);
    sets.push([volume.len() as u32, occluder.len() as u32, 0, 0]);
    WorldZoneVolumes { sets, planes: volume.iter().chain(occluder).copied().collect() }
}

#[test]
fn a_box_is_seen_when_it_touches_a_view_volume_and_no_occluder_holds_it_whole() {
    let right_of_zero = [Vec4::new(1.0, 0.0, 0.0, 0.0)];
    let walk = walk_of(&right_of_zero, &[]);
    assert!(in_view_volumes(&walk, 3, Vec3::new(-5.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)));
    assert!(!in_view_volumes(&walk, 3, Vec3::new(-5.0, 0.0, 0.0), Vec3::new(-1.0, 1.0, 1.0)));
    assert!(!in_view_volumes(&walk, 4, Vec3::new(-5.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)));

    let behind_ten = [Vec4::new(1.0, 0.0, 0.0, -10.0)];
    let walk = walk_of(&right_of_zero, &behind_ten);
    assert!(!in_view_volumes(&walk, 3, Vec3::new(11.0, 0.0, 0.0), Vec3::new(12.0, 1.0, 1.0)));
    assert!(in_view_volumes(&walk, 3, Vec3::new(9.0, 0.0, 0.0), Vec3::new(12.0, 1.0, 1.0)));
}

#[test]
fn the_held_table_keeps_and_drops_entries_as_a_map_would() {
    let held = |used| Held { since: 0, used, look: Look::Primitive, forced: NameId::NONE, shape: None };
    let mut table = HeldTable::default();
    for id in [5, 2, 9, 7] {
        table.push(ObjectId(id), held(1));
    }
    for id in [2, 7] {
        table.get_mut(ObjectId(id)).expect("pushed").used = 2;
    }
    table.retain_used(2);
    let kept: Vec<u32> = (0..12).filter(|&id| table.get_mut(ObjectId(id)).is_some()).collect();
    assert_eq!(kept, [2, 7]);
    table.push(ObjectId(5), held(3));
    assert!(table.get_mut(ObjectId(5)).is_some_and(|held| held.used == 3) && table.get_mut(ObjectId(7)).is_some_and(|held| held.used == 2));
}

#[test]
fn object_bits_hold_exactly_the_last_ids_filled() {
    let mut bits = ObjectBits::default();
    bits.fill(&[ObjectId(3), ObjectId(64), ObjectId(200)]);
    bits.fill(&[ObjectId(64), ObjectId(130)]);
    let held: Vec<u32> = (0..300).filter(|&id| bits.contains(ObjectId(id))).collect();
    assert_eq!(held, [64, 130]);
}

#[test]
fn the_sky_eye_sees_a_sky_point_where_the_view_sees_its_copy() {
    let eye = Transform::from_xyz(5.0, 6.0, 7.0).with_rotation(Quat::from_rotation_y(0.3));
    let (place, turn) = (Vec3::new(100.0, 200.0, 300.0), Quat::from_rotation_z(0.2));
    let copy = Mat4::from_translation(eye.translation) * Mat4::from_quat(turn.inverse()) * Mat4::from_translation(-place);
    let point = Vec3::new(130.0, 190.0, 260.0);
    let through_copy = eye.to_matrix().inverse().transform_point3(copy.transform_point3(point));
    let from_sky = sky_eye(&eye, Some((place, turn))).to_matrix().inverse().transform_point3(point);
    assert!(through_copy.distance(from_sky) < 1e-3, "{through_copy} {from_sky}");
    assert_eq!(sky_eye(&eye, None), eye);
}
