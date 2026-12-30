use super::*;
use p2_assets::Zone;

const UNREACHED: u8 = u8::MAX;

fn hop_rows(count: usize, links: impl IntoIterator<Item = (usize, usize)>) -> Vec<Vec<u8>> {
    let mut zones = vec![Zone { actor: 0, connectivity: [0; 4], last_render_time: 0.0 }; count];
    for (from, to) in links {
        zones[from].connectivity[to / 64] |= 1 << (to % 64);
    }
    zone_hops(&Model { zones, ..Model::default() }).chunks_exact(count).map(<[u8]>::to_vec).collect()
}

#[test]
fn zones_linked_to_themselves_double_their_reach_each_pass() {
    let rows = hop_rows(10, (0..10).map(|zone| (zone, zone)).chain((0..9).map(|zone| (zone, zone + 1))));
    assert_eq!(rows[0], [0, 1, 2, 3, 3, 4, 4, 4, 4, 5]);
}

#[test]
fn zones_not_linked_to_themselves_reach_only_a_power_of_two_links_away() {
    let rows = hop_rows(5, (0..4).map(|zone| (zone, zone + 1)));
    assert_eq!(rows[0], [0, 1, 2, UNREACHED, 3]);
    assert_eq!(rows[1], [UNREACHED, 0, 1, 2, UNREACHED]);
}

#[test]
fn a_directed_ring_has_different_distances_in_each_direction() {
    let rows = hop_rows(3, (0..3).flat_map(|zone| [(zone, zone), (zone, (zone + 1) % 3)]));
    assert_eq!(rows, [[0, 1, 2], [2, 0, 1], [1, 2, 0]]);
}

#[test]
fn the_next_pass_can_find_a_link_after_one_without_new_pairs() {
    let rows = hop_rows(4, [(0, 1), (0, 2), (1, 0), (1, 2), (2, 3), (3, 1)]);
    assert_eq!(rows[2], [4, 2, 0, 1]);
}

#[test]
fn stray_zone_bits_and_extra_rows_cannot_change_the_table_stride() {
    assert_eq!(zone_hops(&Model::default()), [0]);
    assert_eq!(hop_rows(2, [(0, 255), (1, 0)]), [[0, UNREACHED], [1, 0]]);

    let mut zones = vec![Zone { actor: 0, connectivity: [0; 4], last_render_time: 0.0 }; 257];
    zones[255].connectivity[0] = 1;
    let model = Model { zones, ..Model::default() };
    assert_eq!(zone_hops(&model).len(), 256 * 256);
    let world = crate::StaticWorld::new(Some(model), Vec::new(), None);
    assert_eq!(world.zone_hops_between(255, 0), 1);
    assert_eq!(world.zone_hops_between(0, 255), UNREACHED);
}

#[test]
fn one_way_links_cross_every_word_of_the_zone_mask() {
    let path = [63, 64, 127, 128, 255];
    let rows = hop_rows(256, path.windows(2).map(|pair| (pair[0], pair[1])).chain(path.map(|zone| (zone, zone))));
    assert_eq!(path.map(|to| rows[63][to]), [0, 1, 2, 3, 3]);
    assert_eq!(path.map(|to| rows[255][to]), [UNREACHED, UNREACHED, UNREACHED, UNREACHED, 0]);
}

#[test]
fn sound_reach_uses_the_squared_pass_and_rounds_once() {
    assert_eq!(radius_multiplier(0), 1.0);
    assert_eq!(radius_multiplier(1), 0.85);
    assert_eq!(radius_multiplier(2), 0.85_f64.powi(4) as f32);
    assert_eq!(radius_multiplier(u8::MAX), 0.0);
}

#[test]
fn a_light_in_a_level_without_a_tree_names_no_zone() {
    assert!(light_zones(&Model::default(), Vector::default(), 1625.0).is_empty());
}
