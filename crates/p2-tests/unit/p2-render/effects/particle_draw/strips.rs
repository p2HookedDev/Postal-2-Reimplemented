use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{PrimitiveTopology, VertexAttributeValues};

fn point(x: f32, z: f32) -> StripPoint {
    StripPoint { location: [x, 0.0, z].into(), size: 2.0, color: [255; 4] }
}

fn at(p: &StripPoint) -> Vec3 {
    Vec3::from_array(p.location.into())
}

fn positions(mesh: &Mesh) -> Vec<Vec3> {
    let Some(VertexAttributeValues::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("no positions") };
    positions.iter().map(|&p| Vec3::from(to_bevy(p))).collect()
}

fn eye() -> Vec3 {
    Vec3::new(-1000.0, 0.0, 0.0)
}

#[test]
fn strip_is_a_ribbon_facing_the_eye() {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    let falling = [0.0, -10.0, -20.0, -30.0].map(|z| StripPoint { location: [0.0, 0.0, z].into(), size: 2.0, color: [255; 4] });
    fill_strip(&mut mesh, &falling, None, eye());
    let p = positions(&mesh);
    assert_eq!(p.len(), 8);
    for corner in &p {
        assert!((corner.y.abs() - 2.0).abs() < 1e-4 && corner.x.abs() < 1e-4, "{p:?}");
    }
    assert_eq!((p[0].z, p[2].z), (0.0, -10.0));
    let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!() };
    assert_eq!((uvs[0][1], uvs[2][1]), (1.0, 0.0));
    fill_strip(&mut mesh, &falling[..2], None, eye());
    assert!(positions(&mesh).iter().all(|&c| c == Vec3::ZERO));
}

#[test]
fn beam_sheets_turn_about_the_beam() {
    use p2_particles::BeamPoint;
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    let points = [(0.0, 0.0), (-10.0, 0.5), (-20.0, 1.0)].map(|(z, fraction)| BeamPoint { location: [0.0, 0.0, z].into(), fraction }).to_vec();
    fill_beams(&mut mesh, &[Beam { points, size: 2.0, color: [255; 4] }], [2.0, 3.0], 2, eye());
    let p = positions(&mesh);
    assert_eq!(p.len(), 12);
    for corner in &p[..6] {
        assert!((corner.y.abs() - 2.0).abs() < 1e-4 && corner.x.abs() < 1e-4, "{p:?}");
    }
    for corner in &p[6..] {
        assert!((corner.x.abs() - 2.0).abs() < 1e-4 && corner.y.abs() < 1e-4, "{p:?}");
    }
    assert_eq!(p[0] + p[1], Vec3::ZERO);
    let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!() };
    assert_eq!((uvs[0], uvs[1], uvs[2], uvs[5]), ([0.0, 0.0], [0.0, 3.0], [1.0, 0.0], [2.0, 3.0]));
    let indices: Vec<usize> = mesh.indices().expect("indices").iter().collect();
    assert_eq!(indices.len(), 24);
    assert_eq!(indices[..6], [0, 1, 2, 1, 3, 2]);
    assert_eq!(indices[12..18], [6, 7, 8, 7, 9, 8]);
}

#[test]
fn ribbon_passes_through_the_script_points() {
    let points = [point(0.0, 0.0), point(10.0, -5.0), point(20.0, -20.0), point(25.0, -40.0)];
    let smooth = ribbon(&points);
    assert_eq!(smooth.len(), 3 * PIECES + 1);
    for (i, p) in points.iter().enumerate() {
        assert!(at(&smooth[i * PIECES]).abs_diff_eq(at(p), 1e-4), "{i}");
    }
}

#[test]
fn a_straight_stream_stays_straight() {
    assert!(ribbon(&[point(0.0, 0.0), point(10.0, 0.0), point(20.0, 0.0)]).iter().all(|p| at(p).z == 0.0));
    assert!(ribbon(&[point(0.0, 0.0), point(0.0, -10.0), point(0.0, -20.0)]).iter().all(|p| at(p).x.abs() < 1e-4));
}
