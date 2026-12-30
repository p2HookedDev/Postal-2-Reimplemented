use super::*;

fn door() -> Portal {
    let polygon = [[0.0, -1.0, -1.0], [0.0, 1.0, -1.0], [0.0, 1.0, 1.0], [0.0, -1.0, 1.0]].map(Vector::from).to_vec();
    Portal { polygon, plane: [1.0, 0.0, 0.0, 0.0].into(), zones: [1, 2] }
}

fn doorway() -> ZonePortals {
    ZonePortals::indexed(vec![door()], Vec::new(), Vec::new())
}

fn walk(portals: &ZonePortals, eye: [f32; 3], zone: u8, view: &[Plane]) -> VisibleZones {
    let mut seen = VisibleZones::default();
    portals.visible(eye.into(), zone, view, &[], &mut seen);
    seen
}

#[test]
fn reached_words_match_the_full_walk_after_each_reset_and_fallback() {
    let portals = doorway();
    let mut seen = VisibleZones::default();
    for zone in [0, 1, 2, 31, 32, 63, 128, 255, 0, 1] {
        portals.visible([-10.0, 0.0, 0.0].into(), zone, &[], &[], &mut seen);
        let mut reference = [0u32; 8];
        for index in 0..=u8::MAX {
            let reached = !seen.walked || !seen.volumes[usize::from(index)].is_empty();
            if reached {
                reference[usize::from(index >> 5)] |= 1 << (index & 31);
            }
            assert_eq!(seen.reached(index), reached);
        }
        assert_eq!(seen.reached_words(), reference);
        if zone == 0 {
            assert_eq!((seen.opened(), seen.portal_tests()), (0, 0));
        } else {
            assert_eq!(seen.opened(), seen.volumes.iter().map(Vec::len).sum::<usize>());
        }
    }
    seen.walked = false;
    seen.capped = true;
    assert_eq!(seen.reached_words(), [u32::MAX; 8]);
}

fn cube() -> ConvexVolume {
    let face = |axis: usize, sign: f32| {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let vertices = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
            .map(|[a, b]| {
                let mut p = [0.0; 3];
                (p[axis], p[u], p[v]) = (sign, a, b);
                p
            })
            .to_vec();
        let mut plane = [0.0; 4];
        (plane[axis], plane[3]) = (sign, 1.0);
        p2_assets::ConvexFace { plane, vertices }
    };
    let faces = (0..3).flat_map(|axis| [face(axis, -1.0), face(axis, 1.0)]).collect();
    ConvexVolume { faces, edges: Vec::new() }
}

#[test]
fn an_antiportal_actor_hides_its_shadow_in_its_zones() {
    let placement = MeshPlacement { location: [-2.5, 0.0, 0.0].into(), rotation: [0; 3].into(), scale: [2.0; 3].into(), pre_pivot: [0.0; 3].into() };
    let actor = AntiportalActor::new(ObjectId::from_index(1), &cube(), &placement, |_, _| vec![1]).unwrap();
    let portals = ZonePortals::indexed(vec![door()], Vec::new(), vec![actor]);
    let seen = walk(&portals, [-10.0, 0.0, 0.0], 1, &[]);
    assert!(!seen.reached(2));
    assert!(!seen.sees(1, [-0.4, -0.5, -0.5].into(), [-0.2, 0.5, 0.5].into()));
    assert!(seen.sees(1, [-0.4, 9.0, -0.5].into(), [-0.2, 10.0, 0.5].into()));
    assert!(seen.sees(1, [-6.0, -0.5, -0.5].into(), [-0.2, 0.5, 0.5].into()));
    assert!(walk(&portals, [-2.5, 0.0, 0.0], 1, &[]).reached(2));
}

#[test]
fn a_filtered_antiportal_actor_blocks_no_portal_and_shadows_no_zone() {
    let [covering, beside] = [1, 2].map(ObjectId::from_index);
    let actor = |id, y| {
        let placement = MeshPlacement { location: [-2.5, y, 0.0].into(), rotation: [0; 3].into(), scale: [2.0; 3].into(), pre_pivot: [0.0; 3].into() };
        AntiportalActor::new(id, &cube(), &placement, |_, _| vec![1, 2]).unwrap()
    };
    let portals = ZonePortals::indexed(vec![door()], vec![wall(-20.0, 2.0)], vec![actor(covering, 0.0), actor(beside, 20.0)]);
    let mut seen = VisibleZones::default();
    let both = [beside, covering];
    for filtered in [&[][..], &[covering], &[beside], &both, &[]] {
        portals.visible([-10.0, 0.0, 0.0].into(), 1, &[], filtered, &mut seen);
        let [covering_off, beside_off] = [covering, beside].map(|id| filtered.contains(&id));
        assert_eq!(seen.reached(2), covering_off, "{filtered:?}");
        assert_eq!(seen.sees(1, [-0.4, -0.5, -0.5].into(), [-0.2, 0.5, 0.5].into()), covering_off, "{filtered:?}");
        assert_eq!(seen.sees(2, [3.0, -0.5, -0.5].into(), [4.0, 0.5, 0.5].into()), covering_off, "{filtered:?}");
        assert_eq!(seen.sees(1, [1.2, 29.9, -0.1].into(), [1.3, 30.1, 0.1].into()), beside_off, "{filtered:?}");
        assert!(!seen.sees(1, [-0.9, -24.0, -0.1].into(), [-0.8, -23.0, 0.1].into()), "a surface stays: {filtered:?}");
        assert_eq!(seen.occluders[2].is_empty(), covering_off && beside_off, "{filtered:?}");
    }
}

#[test]
fn what_lies_inside_an_antiportal_actor_stays_seen() {
    let placement = MeshPlacement { location: [-2.5, 0.0, 0.0].into(), rotation: [0; 3].into(), scale: [2.0; 3].into(), pre_pivot: [0.0; 3].into() };
    let actor = AntiportalActor::new(ObjectId::from_index(1), &cube(), &placement, |_, _| vec![1]).unwrap();
    let portals = ZonePortals::indexed(vec![door()], Vec::new(), vec![actor]);
    let seen = walk(&portals, [-10.0, 0.0, 0.0], 1, &[]);
    assert!(seen.sees(1, [-4.0, -0.5, -0.5].into(), [-4.0, 0.5, 0.5].into()));
    assert!(seen.sees(1, [-1.0, -0.5, -0.5].into(), [-0.8, 0.5, 0.5].into()));
    assert!(!seen.sees(1, [-0.4, 0.5, -0.5].into(), [-0.2, 0.8, 0.5].into()));
}

#[test]
fn a_flat_face_of_an_antiportal_actor_hides_nothing() {
    let mut volume = cube();
    volume.faces.push(p2_assets::ConvexFace { plane: [0.0; 4], vertices: vec![[-1.0, -1.0, -1.0], [0.0, -1.0, -1.0], [1.0, -1.0, -1.0]] });
    let placement = MeshPlacement { location: [-2.5, 0.0, 0.0].into(), rotation: [0; 3].into(), scale: [2.0; 3].into(), pre_pivot: [0.0; 3].into() };
    let actor = AntiportalActor::new(ObjectId::from_index(1), &volume, &placement, |_, _| vec![1]).unwrap();
    let portals = ZonePortals::indexed(vec![door()], Vec::new(), vec![actor]);
    let seen = walk(&portals, [-10.0, 0.0, 0.0], 1, &[]);
    assert!(seen.sees(1, [-8.0, -0.1, -0.1].into(), [-7.0, 0.1, 0.1].into()));
    assert!(!seen.sees(1, [-0.4, -0.5, -0.5].into(), [-0.2, 0.5, 0.5].into()));
}

#[test]
fn an_antiportal_actor_with_an_open_edge_hides_no_more_than_its_cone() {
    let mut volume = cube();
    volume.faces.retain(|face| face.plane[1] <= 0.0);
    let placement = MeshPlacement { location: [-2.5, 0.0, 0.0].into(), rotation: [0; 3].into(), scale: [2.0; 3].into(), pre_pivot: [0.0; 3].into() };
    let actor = AntiportalActor::new(ObjectId::from_index(1), &volume, &placement, |_, _| vec![1]).unwrap();
    let portals = ZonePortals::indexed(vec![door()], Vec::new(), vec![actor]);
    let seen = walk(&portals, [-10.0, 0.0, 0.0], 1, &[]);
    assert!(!seen.sees(1, [-0.4, -0.5, -0.5].into(), [-0.2, 0.5, 0.5].into()));
    assert!(seen.sees(1, [-0.4, 9.0, -0.5].into(), [-0.2, 10.0, 0.5].into()));
}

fn wall(y: f32, half: f32) -> Antiportal {
    let corners = [[-half, -half], [half, -half], [half, half], [-half, half]];
    let polygon: Vec<Vector> = corners.iter().map(|&[dy, dz]| Vector::new(-2.0, y + dy, dz)).collect();
    let plane = Plane::from([-1.0, 0.0, 0.0, 2.0]);
    Antiportal { min: [-2.0, y - half, -half].into(), max: [-2.0, y + half, half].into(), polygon: hull(&polygon, plane), plane, zones: [1, 1], two_sided: false }
}

#[test]
fn an_antiportal_hides_what_lies_wholly_behind_it() {
    let portals = ZonePortals::indexed(vec![door()], vec![wall(0.0, 10.0)], Vec::new());
    let seen = walk(&portals, [-5.0, 0.0, 0.0], 1, &[]);
    assert!(!seen.reached(2));
    assert!(!seen.sees(1, [-0.9, -1.0, -1.0].into(), [-0.5, 1.0, 1.0].into()));
    assert!(seen.sees(1, [-3.0, -1.0, -1.0].into(), [-0.5, 1.0, 1.0].into()));
    assert!(seen.sees(1, [-2.0, -1.0, -1.0].into(), [-2.0, 1.0, 1.0].into()));
    assert!(seen.sees(1, [-0.9, 20.0, -1.0].into(), [-0.5, 21.0, 1.0].into()));
    let seen = walk(&portals, [-1.0, 0.0, 0.0], 1, &[]);
    assert!(seen.sees(1, [-4.0, -1.0, -1.0].into(), [-3.5, 1.0, 1.0].into()));
}

#[test]
fn an_antiportal_beside_a_portal_leaves_it_open() {
    let portals = ZonePortals::indexed(vec![door()], vec![wall(5.0, 2.0)], Vec::new());
    assert!(walk(&portals, [-5.0, 0.0, 0.0], 1, &[]).reached(2));
}

#[test]
fn hull_of_fragments() {
    let points = [[0.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 2.0, 2.0], [0.0, 0.0, 0.0], [0.0, 2.0, 2.0], [0.0, 0.0, 2.0], [0.0, 1.0, 1.0]];
    assert_eq!(hull(&points.map(Vector::from), [1.0, 0.0, 0.0, 0.0].into()).len(), 4);
}

#[test]
fn a_portal_opens_the_zone_behind_it_narrowed() {
    let seen = walk(&doorway(), [-5.0, 0.0, 0.0], 1, &[]);
    assert!(seen.reached(2) && !seen.reached(3));
    assert!(seen.sees(2, [10.0, -0.5, -0.5].into(), [11.0, 0.5, 0.5].into()));
    assert!(!seen.sees(2, [10.0, 50.0, -0.5].into(), [11.0, 51.0, 0.5].into()));
    assert!(seen.sees(1, [-100.0, 50.0, 0.0].into(), [-99.0, 51.0, 1.0].into()));
}

#[test]
fn a_portal_out_of_view_opens_nothing() {
    let seen = walk(&doorway(), [-5.0, 0.0, 0.0], 1, &[Plane::from([-1.0, 0.0, 0.0, 6.0])]);
    assert!(!seen.reached(2));
    assert!(!seen.sees(2, [10.0, -0.5, -0.5].into(), [11.0, 0.5, 0.5].into()));
}

#[test]
fn a_zone_reached_many_ways_is_seen_whole_within_the_cap() {
    let portals = ZonePortals::indexed((0..=MAX_VOLUMES).map(|_| door()).collect(), Vec::new(), Vec::new());
    let seen = walk(&portals, [-5.0, 0.0, 0.0], 1, &[]);
    assert!(!seen.capped());
    assert_eq!(seen.opened(), ZONE_VOLUMES + 2);
    assert!(seen.sees(2, [10.0, 50.0, -0.5].into(), [11.0, 51.0, 0.5].into()));
}

#[test]
fn a_walk_past_its_cap_sees_all() {
    let zones = (MAX_VOLUMES / (ZONE_VOLUMES + 1) + 2) as u8;
    let doors = (1..=zones)
        .flat_map(|zone| {
            let x = 2.0 * f32::from(zone - 1);
            (0..=ZONE_VOLUMES).map(move |_| Portal { polygon: rect(x, [-1.0, 1.0], 1.0), plane: [1.0, 0.0, 0.0, x].into(), zones: [zone, zone + 1] })
        })
        .collect();
    let seen = walk(&ZonePortals::indexed(doors, Vec::new(), Vec::new()), [-5.0, 0.0, 0.0], 1, &[]);
    assert!(seen.capped());
    assert!(seen.sees(zones + 1, [500.0, 50.0, -0.5].into(), [501.0, 51.0, 0.5].into()));
}

#[test]
fn outside_the_world_or_in_the_portal_sees_all() {
    assert!(walk(&doorway(), [-5.0, 0.0, 0.0], 0, &[]).sees(7, [0.0; 3].into(), [1.0; 3].into()));
    let seen = walk(&doorway(), [-0.5, 0.0, 0.0], 1, &[]);
    assert!(seen.sees(2, [10.0, 50.0, -0.5].into(), [11.0, 51.0, 0.5].into()));
}

fn rect(x: f32, [low, high]: [f32; 2], half: f32) -> Vec<Vector> {
    [[low, -half], [high, -half], [high, half], [low, half]].iter().map(|&[y, z]| Vector::new(x, y, z)).collect()
}

fn sheets(count: u8) -> Vec<(usize, [u8; 2], [f32; 4], Vec<Vector>)> {
    (0..count)
        .flat_map(|k| {
            let x = 2.0 * f32::from(k);
            [[-4.0, 0.0], [0.0, 4.0]].into_iter().flat_map(move |half| {
                let polygon = rect(x, half, 4.0);
                [(usize::from(k), [k + 1, k + 2], [1.0, 0.0, 0.0, x], polygon.clone()), (usize::from(k), [k + 2, k + 1], [-1.0, 0.0, 0.0, -x], polygon)]
            })
        })
        .collect()
}

fn by_fragment(fragments: Vec<(usize, [u8; 2], [f32; 4], Vec<Vector>)>) -> ZonePortals {
    let portals = fragments.into_iter().map(|(_, zones, plane, polygon)| Portal { polygon, plane: plane.into(), zones }).collect();
    ZonePortals::indexed(portals, Vec::new(), Vec::new())
}

fn by_surface(fragments: Vec<(usize, [u8; 2], [f32; 4], Vec<Vector>)>) -> ZonePortals {
    ZonePortals::indexed(portal_hulls(fragments), Vec::new(), Vec::new())
}

#[test]
fn split_two_sided_portals_open_one_volume_per_zone() {
    let eye = [-5.0, 0.5, 0.0];
    let split = walk(&by_fragment(sheets(10)), eye, 1, &[]);
    assert!(!split.capped() && split.opened() > 4 * 11);
    let merged = walk(&by_surface(sheets(10)), eye, 1, &[]);
    assert!(!merged.capped());
    assert_eq!(merged.opened(), 11);
    assert!((1..=11).all(|zone| merged.reached(zone)));
}

#[test]
fn merged_portals_keep_every_point_the_fragments_saw() {
    let eye = [-5.0, 0.5, 0.0];
    let split = walk(&by_fragment(sheets(2)), eye, 1, &[]);
    let merged = walk(&by_surface(sheets(2)), eye, 1, &[]);
    assert!(!split.capped() && !split.open.contains(&true));
    assert!(merged.opened() < split.opened());
    for zone in 1..=3 {
        assert!(!split.reached(zone) || merged.reached(zone));
        for (i, j, k) in (0u8..34).flat_map(|i| (0u8..34).flat_map(move |j| (0u8..3).map(move |k| (i, j, k)))) {
            let p = Vector::new(-4.93 + 0.7 * f32::from(i), -15.13 + 0.9 * f32::from(j), -3.79 + 3.1 * f32::from(k));
            assert!(!split.sees(zone, p, p) || merged.sees(zone, p, p), "zone {zone} at {p:?}");
        }
    }
}

#[test]
fn a_zone_behind_a_narrow_chain_of_portals_is_seen() {
    let fragments = vec![
        (0, [1, 2], [1.0, 0.0, 0.0, 0.0], rect(0.0, [-1.0, 0.0], 1.0)),
        (0, [1, 2], [1.0, 0.0, 0.0, 0.0], rect(0.0, [0.0, 1.0], 1.0)),
        (1, [2, 3], [1.0, 0.0, 0.0, 5.0], rect(5.0, [1.5, 3.5], 1.0)),
    ];
    let seen = walk(&by_surface(fragments), [-5.0, 0.0, 0.0], 1, &[]);
    assert!(seen.reached(3));
    assert!(seen.sees(3, [10.0, 2.5, -0.1].into(), [10.2, 2.7, 0.1].into()));
    assert!(!seen.sees(3, [10.0, -0.1, -0.1].into(), [10.2, 0.1, 0.1].into()));
}

#[test]
fn a_clip_through_kept_scratch_matches_a_clip_into_new_polygons() {
    let fresh = |polygon: &[Vector], planes: &[Plane]| {
        let mut out = polygon.to_vec();
        for plane in planes {
            if out.len() < 3 {
                break;
            }
            let input = std::mem::take(&mut out);
            for (i, &a) in input.iter().enumerate() {
                let b = input[(i + 1) % input.len()];
                let (da, db) = (plane.distance(a), plane.distance(b));
                if da >= 0.0 {
                    out.push(a);
                }
                if (da >= 0.0) != (db >= 0.0) {
                    out.push(a.lerp(b, da / (da - db)));
                }
            }
        }
        out
    };
    let planes = [[0.0, 1.0, 0.3, 0.2], [0.0, -0.7, 1.0, 0.45], [0.2, 0.1, -1.0, 0.6], [0.0, 1.0, 0.0, -5.0]].map(Plane::from);
    let mut scratch = [vec![Vector::new(9.0, 9.0, 9.0); 7], Vec::new()];
    for count in 0..=planes.len() {
        for polygon in [door().polygon, rect(1.0, [-3.0, 0.5], 2.0)] {
            assert_eq!(clip(&polygon, &planes[..count], &mut scratch), fresh(&polygon, &planes[..count]).as_slice());
        }
    }
}

#[test]
fn a_portal_seen_whole_opens_once() {
    let far = Portal { polygon: rect(5.0, [-1.0, 1.0], 1.0), plane: [1.0, 0.0, 0.0, 5.0].into(), zones: [2, 3] };
    let portals = ZonePortals::indexed(vec![door(), door(), far], Vec::new(), Vec::new());
    let seen = walk(&portals, [-5.0, 0.0, 0.0], 1, &[]);
    assert_eq!((seen.volumes[2].len(), seen.volumes[3].len()), (2, 1));
}
