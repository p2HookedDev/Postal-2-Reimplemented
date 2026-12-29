use super::*;
use p2_assets::pose::{LocalBone, bone_frames, mesh_to_world};
use p2_assets::{MeshAnimation, read_mesh_animation, read_skeletal_mesh};
use p2_package::Package;
use p2_physics::World;
use p2_physics::{RagdollParams, Shape};
use super::rig::build;

const GRAVITY: [f32; 3] = [0.0, 0.0, -950.0];

fn stock_params(built: Built) -> RagdollParams {
    RagdollParams {
        parts: built.parts,
        joints: built.joint_params,
        no_collision: built.no_collision,
        linear_damping: 0.2,
        angular_damping: 0.2,
        friction: 0.8,
        restitution: 0.3,
        asleep: false,
    }
}

#[test]
fn authored_mass_tensor_and_joint_frames_survive_binding() {
    let xml = r#"<KARMA><ASSET id="test" scale="0.5" mass_scale="2">
        <MODEL id="m" type="dynamics_only"><DYNAMICS>
            <MASS>0.25</MASS><MASS_OFFSET>1,0,0</MASS_OFFSET>
            <INERTIA>3,0.25,0,4,0,5</INERTIA>
        </DYNAMICS></MODEL>
        <PART id="root" model="m"><TM>1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1</TM></PART>
        <PART id="arm" model="m"><TM>1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1</TM></PART>
        <JOINT id="arm" type="skeletal" part1="arm" part2="root">
            <POS1>1,0,0</POS1><POS2>0,3,0</POS2>
            <PRIMARY_AXIS1>1,0,0</PRIMARY_AXIS1><PRIMARY_AXIS2>1,0,0</PRIMARY_AXIS2>
            <ORTHOGONAL_AXIS1>0,1,0</ORTHOGONAL_AXIS1><ORTHOGONAL_AXIS2>0,1,0</ORTHOGONAL_AXIS2>
            <CONE_TYPE>2</CONE_TYPE><CONE_HALF_ANGLE_X>0.7</CONE_HALF_ANGLE_X><CONE_HALF_ANGLE_Y>0.3</CONE_HALF_ANGLE_Y>
            <CONE_STIFFNESS>100</CONE_STIFFNESS><CONE_DAMPING>21</CONE_DAMPING>
            <TWIST_TYPE>1</TWIST_TYPE><TWIST_HALF_ANGLE>0.04</TWIST_HALF_ANGLE>
            <TWIST_STIFFNESS>100</TWIST_STIFFNESS><TWIST_DAMPING>1</TWIST_DAMPING>
        </JOINT>
    </ASSET></KARMA>"#;
    let assets = read_karma_assets(xml).unwrap();
    let rig = build(&assets[0], &["ROOT".into(), "arm".into()], &[Frame::IDENTITY; 2], Vector::ZERO, &[]).unwrap();
    assert_eq!(rig.parts[1].mass, 0.5);
    assert_eq!(rig.parts[1].center_of_mass, Vector::new(2.0, 0.0, 0.0));
    assert_eq!(rig.parts[1].inertia, [24.0, 2.0, 0.0, 32.0, 0.0, 40.0]);
    let joint = &rig.joint_params[0];
    assert_eq!(joint.child_anchor, Vector::new(2.0, 0.0, 0.0));
    assert_eq!(joint.parent_anchor, Vector::new(0.0, 6.0, 0.0));
    let swing = p2_physics::AngularLimit { angles: [0.3, 0.7], stiffness: 100.0, damping: 21.0 };
    assert_eq!(joint.limit, p2_physics::JointLimit::Cone { swing: Some(swing), twist: Some(0.04) });
}

#[test]
fn shared_box_calves_keep_their_local_transform_and_land_on_the_floor() {
    let xml = r#"<KARMA><ASSET id="pair" scale="0.5">
        <GEOMETRY id="shared"><PRIMITIVE type="box">
            <DIMS>12,8,4</DIMS>
            <TM>0,1,0,0,-1,0,0,0,0,0,1,0,1,2,0,1</TM>
        </PRIMITIVE></GEOMETRY>
        <MODEL id="a" geometry="shared" type="dynamics_and_geometry"></MODEL>
        <MODEL id="b" geometry="shared" type="dynamics_and_geometry"></MODEL>
        <PART id="left" model="a"><TM>1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1</TM></PART>
        <PART id="right" model="b"><TM>1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1</TM></PART>
        <NO_COLLISION part1="RIGHT" part2="left"/>
        <NO_COLLISION part1="removed" part2="left"/>
    </ASSET></KARMA>"#;
    let assets = read_karma_assets(xml).unwrap();
    let frames = [-40.0, 40.0].map(|x| Frame { origin: [x, 0.0, 40.0], ..Frame::IDENTITY });
    let built = build(&assets[0], &["left".into(), "right".into()], &frames, Vector::ZERO, &[]).unwrap();
    assert_eq!(built.parts.len(), 2);
    assert_eq!(built.no_collision, [[1, 0]]);
    for part in &built.parts {
        let [Shape::Hull(points)] = part.shapes.as_slice() else { panic!("missing box") };
        assert_eq!(points.len(), 8);
        assert!(points.contains(&[10.0, -8.0, -4.0]));
        assert!(points.contains(&[-6.0, 16.0, 4.0]));
    }
    let mut params = stock_params(built);
    let mut world = ground(0.0);
    params.parts[0].location.z = 2.0;
    let bodies = world.add_ragdoll(&params);
    assert!(world.pose(bodies[0]).unwrap().0.z >= 4.0, "spawn lift must clear the bottom face");
    for _ in 0..180 {
        world.step(1.0 / 60.0);
    }
    for body in bodies {
        let height = world.pose(body).unwrap().0.z;
        assert!((height - 4.0).abs() < 1.0, "box rested at {height}");
    }
}
const STANDING_HEIGHT: f32 = 72.0;
const CROUCH_HEIGHT: f32 = 52.0;
const FLOOR_GAP: f32 = 2.0;

struct Rig {
    mesh: PosedMesh,
    animation: MeshAnimation,
    names: Vec<String>,
    tracks: Vec<Option<usize>>,
    asset: KarmaAsset,
}

fn rig() -> Option<Rig> {
    let dir = std::path::PathBuf::from(std::env::var_os("P2_GAME_DIR")?);
    let data = std::fs::read(dir.join("Animations").join("Characters.ukx")).ok()?;
    let package = Package::parse(&data).ok()?;
    let export = |name: &str| package.exports.iter().find(|e| package.name(e.object_name) == name);
    let read = read_skeletal_mesh(&package, &data, export("Avg_M_SS_Shorts_PB_D")?).ok()?;
    let lower = |index: usize| package.name(index).to_ascii_lowercase();
    let animation = package
        .exports
        .iter()
        .filter(|e| package.object_name(e.class_index) == Some("MeshAnimation"))
        .filter_map(|e| read_mesh_animation(&package, &data, e).ok())
        .find(|a| a.sequences.iter().any(|s| lower(s.name) == "c_beg1"))?;
    let names: Vec<String> = read.bones.iter().map(|b| lower(b.name)).collect();
    let parents = read.bones.iter().map(|b| b.parent).collect();
    let reference = read.bones.iter().enumerate().map(|(bone, b)| crate::bones::reference_frame(bone, b.orientation, b.position)).collect();
    let tracks = names.iter().map(|name| animation.bones.iter().position(|a| lower(a.name) == *name)).collect();
    let sequences = animation.sequences.iter().map(|s| lower(s.name)).collect();
    let mesh = PosedMesh { mesh: read, names, parents, aliases: Vec::new(), reference };
    let text = std::fs::read_to_string(dir.join("KarmaData").join("Avg_Dude.ka")).ok()?;
    let asset = read_karma_assets(&text).ok()?.into_iter().find(|a| a.id.eq_ignore_ascii_case("avg_dude_skel"))?;
    Some(Rig { mesh, animation, names: sequences, tracks, asset })
}

fn params(rig: &Rig, sequence: &str, fraction: f32, crouched: bool) -> Option<RagdollParams> {
    let index = rig.names.iter().position(|n| n == sequence)?;
    let frames = rig.animation.sequences[index].num_frames.max(1) as f32;
    let pose = rig.animation.pose_at(index, fraction * frames);
    let local: Vec<LocalBone> = rig.tracks.iter().zip(&rig.mesh.mesh.bones).map(|(&track, bone)| track.and_then(|t| pose.get(t)).unwrap_or((bone.orientation, bone.position))).collect();
    let bones = bone_frames(&rig.mesh.parents, &local, |_| 1.0, &[]);
    let (height, pre_pivot) = if crouched { (CROUCH_HEIGHT, STANDING_HEIGHT - CROUCH_HEIGHT) } else { (STANDING_HEIGHT, 0.0) };
    let location: Vector = [0.0, 0.0, height + FLOOR_GAP].into();
    let world = mesh_to_world(location, p2_math::Rotator::default(), [1.0; 3].into(), [0.0, 0.0, pre_pivot].into(), rig.mesh.mesh.scale, rig.mesh.mesh.origin, rig.mesh.mesh.rot_origin);
    let frames: Vec<Frame> = bones.iter().map(|frame| world.then(frame)).collect();
    let built = build(&rig.asset, &rig.mesh.names, &frames, [0.0; 3].into(), &[])?;
    Some(stock_params(built))
}

const CELL: f32 = 64.0;
const CELLS: i32 = 60;

fn bump(x: f32, y: f32, amplitude: f32) -> f32 {
    amplitude * ((x / 90.0).sin() + (y / 70.0).cos() + (x / 37.0 + y / 53.0).sin()) / 3.0
}

fn ground_height(x: f32, y: f32, amplitude: f32) -> f32 {
    let (cx, cy) = (x / CELL, y / CELL);
    let (i, j) = (cx.floor(), cy.floor());
    let (u, v) = (cx - i, cy - j);
    let corner = |a: f32, b: f32| bump((i + a) * CELL, (j + b) * CELL, amplitude);
    if u >= v {
        corner(0.0, 0.0) + (corner(1.0, 0.0) - corner(0.0, 0.0)) * u + (corner(1.0, 1.0) - corner(1.0, 0.0)) * v
    } else {
        corner(0.0, 0.0) + (corner(0.0, 1.0) - corner(0.0, 0.0)) * v + (corner(1.0, 1.0) - corner(0.0, 1.0)) * u
    }
}

fn level_grid(cell: f32, height: impl Fn(f32, f32) -> f32) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let side = CELLS * 2 + 1;
    let mut vertices = Vec::new();
    for j in -CELLS..=CELLS {
        for i in -CELLS..=CELLS {
            let (x, y) = (i as f32 * cell, j as f32 * cell);
            vertices.push([x, y, height(x, y)]);
        }
    }
    let at = |i: i32, j: i32| (j * side + i) as u32;
    let mut triangles = Vec::new();
    for j in 0..side - 1 {
        for i in 0..side - 1 {
            triangles.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            triangles.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
        }
    }
    (vertices, triangles)
}

fn ground(amplitude: f32) -> World {
    let mut world = World::new(GRAVITY.into());
    let (vertices, triangles) = level_grid(CELL, |x, y| bump(x, y, amplitude));
    world.add_static_mesh(&vertices, triangles).unwrap();
    world
}

fn slab(thickness: f32) -> World {
    let mut world = World::new(GRAVITY.into());
    let (mut vertices, mut triangles) = level_grid(CELL, |_, _| 0.0);
    let (underside, below) = level_grid(CELL, |_, _| -thickness);
    let base = vertices.len() as u32;
    vertices.extend(underside);
    triangles.extend(below.into_iter().map(|[a, b, c]| [base + a, base + c, base + b]));
    world.add_static_mesh(&vertices, triangles).unwrap();
    world
}

fn axis_ends(world: &World, bodies: &[BodyId], params: &RagdollParams) -> Vec<(usize, [[f32; 3]; 2], f32)> {
    let mut all = Vec::new();
    for (index, (&body, part)) in bodies.iter().zip(&params.parts).enumerate() {
        let (location, rotation) = world.pose(body).unwrap();
        let frame = Frame::from_quat(rotation, 1.0, location.into());
        for shape in &part.shapes {
            let (ends, radius) = match shape {
                Shape::Capsule(a, b, radius) => ([*a, *b], *radius),
                Shape::Sphere(centre, radius) => ([*centre; 2], *radius),
                Shape::Hull(points) => {
                    for (&a, &b) in points.iter().zip(points.iter().rev()).take(points.len() / 2) {
                        all.push((index, [a, b].map(|p| frame.transform_point(p)), 0.0));
                    }
                    continue;
                }
                _ => continue,
            };
            all.push((index, ends.map(|end| frame.transform_point(end.into())), radius));
        }
    }
    all
}

fn lowest_axis_end(world: &World, bodies: &[BodyId], params: &RagdollParams, height: impl Fn(f32, f32) -> f32) -> f32 {
    axis_ends(world, bodies, params).into_iter().flat_map(|(_, ends, _)| ends).map(|p| p[2] - height(p[0], p[1])).fold(f32::MAX, f32::min)
}

fn fling(world: &mut World, bodies: &[BodyId], seed: &mut u32) {
    let mut unit = || {
        *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        ((*seed >> 16) & 0x7fff) as f32 / 16383.5 - 1.0
    };
    for &body in bodies {
        world.set_velocity(body, [unit() * 900.0, unit() * 900.0, -300.0 - (unit() + 1.0) * 350.0].into());
    }
}

fn shoot(world: &mut World, bodies: &[BodyId], shot: f32) {
    if shot > 0.0 {
        world.apply_impulse(bodies[1], [shot, shot * 0.5, shot * 0.2].into(), None);
    }
}

#[test]
fn real_skeleton_hit_hard_keeps_its_limbs_above_the_ground() {
    let Some(rig) = rig() else { return };
    let mut seed = 12345u32;
    let (mut limbs_under, mut cases, mut worst) = (0, 0, f32::MAX);
    for sequence in ["c_beg1", "c_death", "s_fall_fore"] {
        for fraction in [0.25, 0.75] {
            for amplitude in [0.0, 15.0, 40.0] {
                for _ in 0..6 {
                    let params = params(&rig, sequence, fraction, sequence.starts_with("c_")).expect("a sequence of this skeleton");
                    let mut world = ground(amplitude);
                    let bodies = world.add_ragdoll(&params);
                    fling(&mut world, &bodies, &mut seed);
                    for _ in 0..240 {
                        world.step(1.0 / 60.0);
                        for &b in &bodies {
                            world.limit_speed(b, MAX_SPEED);
                        }
                    }
                    let axis = lowest_axis_end(&world, &bodies, &params, |x, y| ground_height(x, y, amplitude));
                    cases += 1;
                    worst = worst.min(axis);
                    limbs_under += usize::from(axis < -1.0);
                }
            }
        }
    }
    assert_eq!(limbs_under, 0, "{limbs_under} of {cases} corpses end with a limb under the ground, worst {worst}");
}

fn joint_gap(world: &World, bodies: &[BodyId], params: &RagdollParams) -> f32 {
    let at = |part: usize, anchor: Vector| {
        let (location, rotation) = world.pose(bodies[part]).unwrap();
        Frame::from_quat(rotation, 1.0, location.into()).transform_point(anchor.into())
    };
    params.joints.iter().map(|joint| {
        let (a, b) = (at(joint.child, joint.child_anchor), at(joint.parent, joint.parent_anchor));
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
    }).fold(0.0, f32::max)
}

const DEATH_POSES: [(&str, bool); 5] = [("c_beg1", true), ("c_beg2", true), ("c_base_beg", true), ("c_death", true), ("s_fall_fore", false)];
const FRACTIONS: [f32; 4] = [0.0, 0.25, 0.5, 0.75];
const SHOTS: [f32; 3] = [0.0, 60.0, 300.0];

fn death_poses(rig: &Rig) -> impl Iterator<Item = (&'static str, f32, RagdollParams)> + '_ {
    DEATH_POSES.into_iter().flat_map(move |(sequence, crouched)| {
        FRACTIONS.into_iter().map(move |fraction| {
            let pose = params(rig, sequence, fraction, crouched).expect("a sequence of this skeleton");
            (sequence, fraction, pose)
        })
    })
}

fn ground_cases(rig: &Rig) -> (Vec<String>, Vec<String>, f32) {
    let (mut failures, mut kicked) = (Vec::new(), Vec::new());
    let mut worst_gap = 0.0f32;
    for (sequence, fraction, params) in death_poses(rig) {
        for amplitude in [0.0, 15.0, 40.0] {
            for shot in SHOTS {
                let mut world = ground(amplitude);
                let bodies = world.add_ragdoll(&params);
                shoot(&mut world, &bodies, shot);
                let height = |world: &World| bodies.iter().map(|&b| world.center_of_mass(b).unwrap()).map(|c| c[2] - ground_height(c[0], c[1], amplitude)).collect::<Vec<f32>>();
                let start = height(&world);
                let (mut top, mut rise, mut gap) = (0.0f32, 0.0f32, 0.0f32);
                for _ in 0..420 {
                    world.step(1.0 / 60.0);
                    gap = gap.max(joint_gap(&world, &bodies, &params));
                    for &b in &bodies {
                        world.limit_speed(b, MAX_SPEED);
                        let v = world.velocity(b).unwrap();
                        top = top.max((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt());
                    }
                    rise = height(&world).iter().zip(&start).map(|(n, s)| n - s).fold(rise, f32::max);
                }
                let end = height(&world);
                let axis = lowest_axis_end(&world, &bodies, &params, |x, y| ground_height(x, y, amplitude));
                let under = end.iter().filter(|&&h| h < 0.0).count();
                let lowest = end.iter().copied().fold(f32::MAX, f32::min);
                let asleep = bodies.iter().all(|&b| world.is_sleeping(b));
                let before: Vec<_> = bodies.iter().map(|&b| world.pose(b).unwrap()).collect();
                world.wake_ragdoll(&bodies);
                for _ in 0..30 {
                    world.step(1.0 / 60.0);
                }
                let turned = bodies.iter().zip(&before).map(|(&b, (_, q0))| {
                    let q1 = world.pose(b).unwrap().1;
                    2.0 * (0..4).map(|k| q0[k] * q1[k]).sum::<f32>().abs().min(1.0).acos().to_degrees()
                }).fold(0.0f32, f32::max);
                worst_gap = worst_gap.max(gap);
                let case = || format!("{sequence} {fraction} bumps {amplitude} shot {shot}: {under}/{} under, lowest {lowest:.1}, axis end {axis:.1}, top {top:.0}, rise {rise:.0}, gap {gap:.1}, asleep {asleep}, woken turn {turned:.1}", bodies.len());
                if under > 0 || lowest < 0.0 || axis < -1.0 || gap > 30.0 || (shot == 0.0 && top > 600.0) {
                    failures.push(case());
                }
                if asleep && turned > 20.0 {
                    kicked.push(case());
                }
            }
        }
    }
    (failures, kicked, worst_gap)
}

#[test]
fn real_skeleton_stays_on_the_ground() {
    let Some(rig) = rig() else { return };
    let (failures, _, worst_gap) = ground_cases(&rig);
    assert!(failures.is_empty(), "{} cases, worst joint gap {worst_gap}:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn a_corpse_at_rest_barely_turns_once_woken() {
    let Some(rig) = rig() else { return };
    let (_, kicked, _) = ground_cases(&rig);
    assert!(kicked.is_empty(), "{} cases:\n{}", kicked.len(), kicked.join("\n"));
}

#[derive(Clone, Copy, PartialEq)]
enum Landing {
    Dropped,
    Flung,
}

fn slab_failures(rig: &Rig, landing: Landing) -> Vec<String> {
    let mut seed = 12345u32;
    let mut failures = Vec::new();
    for (sequence, fraction, params) in death_poses(rig) {
        for shot in SHOTS {
            let mut world = slab(1.0);
            let bodies = world.add_ragdoll(&params);
            if landing == Landing::Flung {
                fling(&mut world, &bodies, &mut seed);
            }
            shoot(&mut world, &bodies, shot);
            for _ in 0..420 {
                world.step(1.0 / 60.0);
                for &b in &bodies {
                    world.limit_speed(b, MAX_SPEED);
                }
            }
            let axis = lowest_axis_end(&world, &bodies, &params, |_, _| 0.0);
            if axis < 0.0 {
                failures.push(format!("{sequence} {fraction} shot {shot}: axis end {axis:.2}"));
            }
        }
    }
    failures
}

#[test]
fn a_real_ragdoll_dropped_on_a_one_unit_slab_rests_on_top() {
    let Some(rig) = rig() else { return };
    let failures = slab_failures(&rig, Landing::Dropped);
    assert!(failures.is_empty(), "{} corpses rest with an axis end under the slab's top face:
{}", failures.len(), failures.join("
"));
}

#[test]
fn a_real_ragdoll_flung_onto_a_one_unit_slab_rests_on_top() {
    let Some(rig) = rig() else { return };
    let failures = slab_failures(&rig, Landing::Flung);
    assert!(failures.is_empty(), "{} corpses rest with an axis end under the slab's top face:
{}", failures.len(), failures.join("
"));
}

const LANDING_SPEEDS: [f32; 3] = [300.0, 600.0, 1200.0];
const SLOPE_DEGREES: f32 = 15.0;
const BSP_CELL: f32 = 1024.0;
const RETAIL_REST_DEPTH: f32 = 4.0;

#[derive(Clone, Copy, Debug)]
enum Floor {
    Terrain,
    Slope,
    Bsp,
}

impl Floor {
    fn height(self, x: f32) -> f32 {
        if let Self::Slope = self { x * SLOPE_DEGREES.to_radians().tan() } else { 0.0 }
    }

    fn world(self) -> World {
        let cell = if let Self::Bsp = self { BSP_CELL } else { CELL };
        let mut world = World::new(crate::physics::DEFAULT_GRAVITY);
        let (vertices, triangles) = level_grid(cell, |x, _| self.height(x));
        world.add_static_mesh(&vertices, triangles).unwrap();
        world
    }

    fn track(self, world: &mut World, bodies: &[BodyId], params: &RagdollParams, measured: std::ops::Range<usize>, mut before_step: impl FnMut(&mut World, usize)) -> (usize, f32, f32) {
        let (mut lost, mut deepest) = (vec![false; bodies.len()], f32::MAX);
        let mut sunk = f32::MIN;
        for frame in 0..measured.end {
            before_step(world, frame);
            world.step(1.0 / 60.0);
            for &b in bodies {
                world.limit_speed(b, MAX_SPEED);
            }
            if frame < measured.start {
                continue;
            }
            for (part, ends, radius) in axis_ends(world, bodies, params) {
                let [a, b] = ends.map(|p| self.in_front(p));
                deepest = deepest.min(a.min(b));
                lost[part] |= a.max(b) < -radius;
                if frame + 1 == measured.end {
                    sunk = sunk.max(radius - a.min(b));
                }
            }
        }
        (lost.into_iter().filter(|&l| l).count(), deepest, sunk)
    }

    fn in_front(self, p: [f32; 3]) -> f32 {
        let tilt = if let Self::Slope = self { SLOPE_DEGREES.to_radians().cos() } else { 1.0 };
        (p[2] - self.height(p[0])) * tilt
    }
}

#[derive(Clone, Copy, Debug)]
enum FloorCase {
    Drop(f32),
    Volley,
}

fn floor_failures(rig: &Rig, cases: &[FloorCase]) -> Vec<String> {
    let mut failures = Vec::new();
    for floor in [Floor::Terrain, Floor::Slope, Floor::Bsp] {
        for (sequence, fraction, params) in death_poses(rig) {
            for &case in cases {
                let mut world = floor.world();
                let bodies = world.add_ragdoll(&params);
                let mut spawned = 0.0;
                let (lost, deepest, sunk) = match case {
                    FloorCase::Drop(speed) => {
                        spawned = axis_ends(&world, &bodies, &params).into_iter().flat_map(|(_, ends, _)| ends).map(|p| floor.in_front(p)).fold(f32::MAX, f32::min);
                        for &b in &bodies {
                            world.set_velocity(b, [0.0, 0.0, -speed].into());
                        }
                        floor.track(&mut world, &bodies, &params, 0..420, |_, _| {})
                    }
                    FloorCase::Volley => floor.track(&mut world, &bodies, &params, 120..600, |world, frame| volley(world, &bodies, frame)),
                };
                if spawned < 0.0 || lost > 0 || sunk > RETAIL_REST_DEPTH {
                    failures.push(format!("{floor:?} {sequence} {fraction} {case:?}: spawn {spawned:.1}, deepest axis {deepest:.1}, {lost} parts lost, rests {sunk:.1} deep"));
                }
            }
        }
    }
    failures
}

#[test]
fn real_corpses_landing_on_terrain_slopes_and_bsp_stay_on_top() {
    let Some(rig) = rig() else { return };
    let failures = floor_failures(&rig, &LANDING_SPEEDS.map(FloorCase::Drop));
    assert!(failures.is_empty(), "{} of {} landings fail:
{}", failures.len(), 3 * DEATH_POSES.len() * FRACTIONS.len() * LANDING_SPEEDS.len(), failures.join("
"));
}

const VOLLEYS: usize = 4;
const PELLETS: usize = 8;

fn volley(world: &mut World, bodies: &[BodyId], frame: usize) {
    if frame >= 120 && frame.is_multiple_of(36) && (frame - 120) / 36 < VOLLEYS {
        let impulse = Vector::new(0.35, 0.15, -0.92).normalize() * 20.0;
        for pellet in 0..PELLETS {
            let body = bodies[(frame / 36 * 7 + pellet * 5) % bodies.len()];
            world.apply_impulse(body, impulse, None);
        }
    }
}

#[test]
fn real_corpses_shot_from_above_stay_on_top() {
    let Some(rig) = rig() else { return };
    let failures = floor_failures(&rig, &[FloorCase::Volley]);
    assert!(failures.is_empty(), "{} of {} shot corpses sink:
{}", failures.len(), 3 * DEATH_POSES.len() * FRACTIONS.len(), failures.join("
"));
}
