use super::*;

fn line(count: usize) -> Vec<Vec3> {
    (0..count).map(|index| Vec3::new(index as f32 * 10.0, 0.0, 0.0)).collect()
}

fn no_hit(_: Vec3, _: Vec3) -> Option<(Vec3, Vec3)> {
    None
}

fn stream(kind: FluidType) -> StreamDraw {
    StreamDraw { kind, width_scale: 1.0, burn_reach: None, light: Vec3::ONE, retch: 0.0, speed: 200.0, fall: 950.0 }
}

#[test]
fn fire_climbs_from_where_the_stream_lands() {
    assert!(stream_radius(FluidType::Gas) > 1.4 * stream_radius(FluidType::Urine));
    let rings = stream_arc(&line(21));
    let lit = StreamDraw { burn_reach: Some(90.0), ..stream(FluidType::Gas) };
    let landing = &rings[RINGS - 1];
    assert_eq!(burning(&lit, landing, landing), 1.0);
    assert_eq!(burning(&lit, &rings[0], landing), 0.0);
    assert!(rings.iter().all(|ring| burning(&stream(FluidType::Gas), ring, landing) == 0.0));
    let mut mesh = AirMesh::default();
    tube_vertices(&rings, &lit, &mut mesh);
    let burn = |vertex: usize| mesh.looks[vertex][3];
    assert_eq!((burn(0), burn((RINGS - 1) * SIDES as usize)), (0.0, 1.0));
}

#[test]
fn the_arc_runs_from_the_nozzle_through_every_strip_point() {
    let mut points = line(5);
    points.reverse();
    let rings = stream_arc(&cut_at_hit(Vec3::ZERO, &points, &no_hit).0);
    assert_eq!(rings.len(), RINGS);
    assert!(rings[0].at.distance(Vec3::ZERO) < 1e-4);
    assert!(rings[RINGS - 1].at.distance(Vec3::new(40.0, 0.0, 0.0)) < 1e-3);
    assert!((rings[RINGS - 1].along - 40.0).abs() < 1e-3);
    assert!(rings.iter().all(|ring| ring.way.distance(Vec3::X) < 1e-4 && ring.at.y.abs() < 1e-4));
    assert!(stream_arc(&points[..1]).is_empty());
}

#[test]
fn the_arc_ends_where_it_first_meets_the_level() {
    let wall = |from: Vec3, to: Vec3| (from.x < 25.0 && to.x >= 25.0).then(|| (Vec3::new(25.0, 0.0, 0.0), Vec3::NEG_X));
    let (path, normal) = cut_at_hit(Vec3::ZERO, &line(5), &wall);
    assert_eq!(normal, Some(Vec3::NEG_X));
    assert_eq!(path.len(), 4);
    let rings = stream_arc(&path);
    assert!(rings[RINGS - 1].at.distance(Vec3::new(25.0, 0.0, 0.0)) < 1e-3);
}

#[test]
fn travel_time_tracks_gravity_and_is_independent_of_the_end_of_the_jet() {
    let mut short = stream_arc(&line(3));
    let mut long = stream_arc(&line(5));
    assert_eq!(time_arc(&mut [], 0.0, 0.0), 0.0);
    time_arc(&mut short, 200.0, 0.0);
    time_arc(&mut long, 200.0, 0.0);
    assert!((short[20].flight - 0.1).abs() < 1e-5);
    assert!((long[10].flight - short[20].flight).abs() < 1e-5);
    let mut falling = stream_arc(&[Vec3::ZERO, Vec3::NEG_Y * 100.0]);
    assert!(time_arc(&mut falling, 200.0, 1000.0) > 400.0);
    assert!(falling.windows(2).all(|pair| pair[0].flight < pair[1].flight));
    assert!(falling[20].flight < 0.5);
}

#[test]
fn a_jet_is_a_closed_tube_that_thins_as_it_falls() {
    let mut mesh = AirMesh::default();
    let falling: Vec<Vec3> = (0..5).map(|index| Vec3::new(0.0, -(index as f32) * 30.0, 0.0)).collect();
    let rings = stream_arc(&falling);
    tube_vertices(&rings, &stream(FluidType::Urine), &mut mesh);
    assert_eq!(mesh.vertex_count(), RINGS as u32 * SIDES);
    assert_eq!(mesh.indices.len(), (RINGS - 1) * SIDES as usize * 6);
    assert_eq!(mesh.indices.iter().max().copied(), Some(RINGS as u32 * SIDES - 1));
    let radius = |vertex: usize| Vec3::from_array(mesh.ways[vertex]).length();
    let (top, bottom) = (radius(0), radius((RINGS - 1) * SIDES as usize));
    assert!((top - stream_radius(FluidType::Urine)).abs() < 1e-4 && bottom < top * 0.9, "{top} {bottom}");
    assert!((0..SIDES as usize).all(|vertex| Vec3::from_array(mesh.ways[vertex]).dot(Vec3::NEG_Y).abs() < 1e-4), "the ring lies across the arc");
}

#[test]
fn puke_pours_as_a_sheet_of_ropes() {
    let mut mesh = AirMesh::default();
    let rings = stream_arc(&line(3));
    ring_vertices(&rings, &stream(FluidType::Puke), &mut mesh);
    let vertices = RINGS * 2 * SHEET_STRANDS as usize;
    assert_eq!(mesh.vertex_count() as usize, vertices);
    assert_eq!(mesh.indices.iter().max().copied(), Some(vertices as u32 - 1));
}

#[test]
fn texture_and_surge_follow_the_same_emission_time() {
    let mut rings = stream_arc(&line(7));
    let mut stream = stream(FluidType::BloodyPuke);
    time_arc(&mut rings, stream.speed, stream.fall);
    stream.retch = 0.4;
    let mut mesh = AirMesh::default();
    sheet_vertices(&rings, &stream, &mut mesh);
    for (i, ring) in rings.iter().enumerate() {
        let when = -mesh.corners[i * 2][1] / stream.speed;
        assert!((when - (stream.retch - ring.flight)).abs() < 1e-5);
        assert!((Vec3::from_array(mesh.ways[i * 2]).length_squared() - gush(stream.kind, when)).abs() < 1e-5);
    }
}

#[test]
fn puke_gushes_but_pours_its_mean_and_other_streams_flow_steady() {
    let samples = 60_000;
    let mean = (0..samples).map(|step| gush(FluidType::Puke, step as f32 * 0.001)).sum::<f32>() / samples as f32;
    assert!((mean - 1.0).abs() < 0.05, "{mean}");
    let (low, high) = (0..600).map(|step| gush(FluidType::Puke, step as f32 * 0.001)).fold((f32::MAX, 0.0_f32), |(low, high), flow| (low.min(flow), high.max(flow)));
    assert!(low < TRICKLE + 0.05 && high > 2.0, "{low} {high}");
    assert_eq!(gush(FluidType::Urine, 0.3), 1.0);
    assert!(!paste(FluidType::Blood) && paste(FluidType::BloodyPuke));
}
