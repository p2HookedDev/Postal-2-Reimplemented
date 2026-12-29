use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;

use p2_assets::{BspNode, ConvexVolume, Model, poly_flags};

use crate::MeshPlacement;
pub use p2_math::Plane;
use p2_math::{Bounds, Vector};

const MAX_VOLUMES: usize = 512;
const ZONE_VOLUMES: usize = 16;

const IN_PORTAL: f32 = 1.0;

struct Portal {
    polygon: Vec<Vector>,
    plane: Plane,
    zones: [u8; 2],
}

struct Antiportal {
    polygon: Vec<Vector>,
    plane: Plane,
    zones: [u8; 2],
    two_sided: bool,
    min: Vector,
    max: Vector,
}

struct Face {
    plane: Plane,
    vertices: Vec<Vector>,
    neighbours: Vec<Vec<usize>>,
}

pub struct AntiportalActor {
    faces: Vec<Face>,
    centre: Vector,
    zones: Vec<u8>,
    min: Vector,
    max: Vector,
}

impl AntiportalActor {
    pub fn new(volume: &ConvexVolume, placement: &MeshPlacement, zones: impl FnOnce(Vector, Vector) -> Vec<u8>) -> Option<Self> {
        let faces: Vec<Vec<Vector>> =
            volume.faces.iter().map(|face| face.vertices.iter().map(|&v| placement.transform_point(v.into())).collect()).collect();
        let points = || faces.iter().flatten();
        let count = points().count();
        if faces.len() < 4 || count == 0 {
            return None;
        }
        let centre = points().fold(Vector::ZERO, |sum, &p| sum + p) * (1.0 / count as f32);
        let Bounds { min, max } = Bounds::from_points(points().copied());
        let faces: Vec<(Plane, Vec<Vector>)> = faces
            .into_iter()
            .filter(|vertices| vertices.len() >= 3)
            .map(|vertices| {
                let normal = (0..vertices.len()).fold(Vector::ZERO, |sum, i| {
                    sum + vertices[i].cross(vertices[(i + 1) % vertices.len()])
                }).safe_normal();
                let plane = Plane { normal, d: normal.dot(vertices[0]) };
                (if plane.distance(centre) > 0.0 { plane.flipped() } else { plane }, vertices)
            })
            .filter(|(plane, _)| plane.normal != Vector::ZERO)
            .collect();
        let near = |a: Vector, b: Vector| (0..3).all(|k| (a[k] - b[k]).abs() < 0.5);
        let sharing = |a: Vector, b: Vector| -> Vec<usize> {
            (0..faces.len()).filter(|&g| faces[g].1.iter().any(|&v| near(v, a)) && faces[g].1.iter().any(|&v| near(v, b))).collect()
        };
        let neighbours: Vec<Vec<Vec<usize>>> = faces
            .iter()
            .map(|(_, vertices)| (0..vertices.len()).map(|i| sharing(vertices[i], vertices[(i + 1) % vertices.len()])).collect())
            .collect();
        let faces = faces.into_iter().zip(neighbours).map(|((plane, vertices), neighbours)| Face { plane, vertices, neighbours }).collect();
        Some(Self { faces, centre, zones: zones(min, max), min, max })
    }

    fn occluders(&self, eye: Vector, planes: &mut Vec<Plane>, mut each: impl FnMut(Range<usize>)) {
        let front = |face: &Face| face.plane.distance(eye) > 0.0;
        let silhouette = planes.len();
        for (index, face) in self.faces.iter().enumerate().filter(|(_, face)| front(face)) {
            for (i, (&a, neighbours)) in face.vertices.iter().zip(&face.neighbours).enumerate() {
                let b = face.vertices[(i + 1) % face.vertices.len()];
                let mut others = neighbours.iter().filter(|&&g| g != index).peekable();
                let open = others.peek().is_none();
                let normal = (a - eye).cross(b - eye).safe_normal();
                if (open || others.any(|&g| !front(&self.faces[g]))) && normal != Vector::ZERO {
                    let plane = Plane { normal, d: normal.dot(eye) };
                    planes.push(if plane.distance(self.centre) >= 0.0 { plane } else { plane.flipped() });
                }
            }
        }
        let sides = silhouette..planes.len();
        if sides.is_empty() {
            return;
        }
        for (n, face) in self.faces.iter().filter(|face| !front(face)).enumerate() {
            let start = if n == 0 {
                silhouette
            } else {
                let start = planes.len();
                planes.extend_from_within(sides.clone());
                start
            };
            planes.push(face.plane);
            each(start..planes.len());
        }
    }
}

#[derive(Clone, Default)]
struct ZoneMembers {
    portals: Vec<usize>,
    antiportals: Vec<usize>,
    actors: Vec<usize>,
}

pub struct ZonePortals {
    portals: Vec<Portal>,
    antiportals: Vec<Antiportal>,
    actors: Vec<AntiportalActor>,
    members: Vec<ZoneMembers>,
}

impl ZonePortals {
    pub fn new(model: &Model, actors: Vec<AntiportalActor>) -> Self {
        let polygon = |node: &BspNode| {
            (0..usize::from(node.num_vertices))
                .map(|i| model.verts.get(node.vert_pool + i).and_then(|vert| model.points.get(vert.point).copied().map(Vector::from)))
                .collect::<Option<Vec<_>>>()
        };
        let flags = |node: &BspNode| model.surfaces.get(node.surface).map_or(0, |surface| surface.poly_flags);
        let portals = portal_hulls(
            model
                .nodes
                .iter()
                .filter(|node| node.is_portal(&model.surfaces))
                .filter_map(|node| Some((node.surface, node.zones, node.plane, polygon(node)?))),
        );
        let mut fragments: BTreeMap<usize, (&BspNode, Vec<Vector>)> = BTreeMap::new();
        for node in model.nodes.iter().filter(|node| flags(node) & (poly_flags::ANTI_PORTAL | poly_flags::PORTAL) == poly_flags::ANTI_PORTAL) {
            if let Some(points) = polygon(node) {
                fragments.entry(node.surface).or_insert((node, Vec::new())).1.extend(points);
            }
        }
        let antiportals = fragments
            .into_values()
            .filter_map(|(node, points)| {
                let polygon = hull(&points, node.plane.into());
                let Bounds { min, max } = Bounds::from_points(polygon.iter().copied());
                let two_sided = flags(node) & poly_flags::TWO_SIDED != 0;
                (polygon.len() >= 3).then_some(Antiportal { polygon, plane: node.plane.into(), zones: node.zones, two_sided, min, max })
            })
            .collect();
        Self::indexed(portals, antiportals, actors)
    }

    fn indexed(portals: Vec<Portal>, antiportals: Vec<Antiportal>, actors: Vec<AntiportalActor>) -> Self {
        let mut members = vec![ZoneMembers::default(); 256];
        let add = |list: &mut Vec<usize>, index: usize| {
            if list.last() != Some(&index) {
                list.push(index);
            }
        };
        for (index, portal) in portals.iter().enumerate() {
            portal.zones.iter().for_each(|&z| add(&mut members[usize::from(z)].portals, index));
        }
        for (index, anti) in antiportals.iter().enumerate() {
            anti.zones.iter().for_each(|&z| add(&mut members[usize::from(z)].antiportals, index));
        }
        for (index, actor) in actors.iter().enumerate() {
            actor.zones.iter().for_each(|&z| add(&mut members[usize::from(z)].actors, index));
        }
        Self { portals, antiportals, actors, members }
    }

    pub fn visible(&self, eye: Vector, zone: u8, view: &[Plane], seen: &mut VisibleZones) {
        let VisibleZones { walked, capped, stats, planes, volumes, open, occluders, antiportals_used, actors_used, antiportal_sides, portal_sides, whole, queue, clip_scratch } =
            seen;
        *walked = false;
        *capped = false;
        *stats = WalkStats::default();
        if zone == 0 || self.portals.is_empty() {
            return;
        }
        planes.clear();
        planes.extend_from_slice(view);
        volumes.resize_with(256, Vec::new);
        occluders.resize_with(256, Vec::new);
        volumes.iter_mut().chain(occluders.iter_mut()).for_each(Vec::clear);
        open.clear();
        open.resize(256, false);
        volumes[usize::from(zone)].push(0..planes.len());
        antiportals_used.clear();
        antiportals_used.resize(self.antiportals.len(), false);
        actors_used.clear();
        actors_used.resize(self.actors.len(), false);
        antiportal_sides.clear();
        antiportal_sides.extend(self.antiportals.iter().map(|anti| anti.plane.distance(eye)));
        portal_sides.clear();
        portal_sides.extend(self.portals.iter().map(|portal| portal.plane.distance(eye)));
        whole.clear();
        whole.resize(self.portals.len(), false);
        queue.clear();
        queue.push_back((zone, 0));
        stats.open(zone);
        while let Some((zone, i)) = queue.pop_front() {
            let here = usize::from(zone);
            let (members, volume) = (&self.members[here], volumes[here][i].clone());
            for &index in &members.antiportals {
                if antiportals_used[index] {
                    continue;
                }
                let (anti, side) = (&self.antiportals[index], antiportal_sides[index]);
                let near = anti.zones[usize::from(side >= 0.0)];
                if near != zone || side.abs() < IN_PORTAL || (side < 0.0 && !anti.two_sided) {
                    continue;
                }
                if !touches(&planes[volume.clone()], anti.min, anti.max) {
                    continue;
                }
                let start = planes.len();
                if through(eye, &anti.polygon, &anti.plane, side, planes) {
                    planes[start..].rotate_right(1);
                    planes[start].d += IN_PORTAL;
                    occluders[here].push(start..planes.len());
                    antiportals_used[index] = true;
                }
            }
            for &index in &members.actors {
                let actor = &self.actors[index];
                if actors_used[index] || !touches(&planes[volume.clone()], actor.min, actor.max) {
                    continue;
                }
                actors_used[index] = true;
                actor.occluders(eye, planes, |occluder| {
                    for &z in &actor.zones {
                        occluders[usize::from(z)].push(occluder.clone());
                    }
                });
            }
            stats.portal_tests += members.portals.len();
            for &index in &members.portals {
                let (portal, side) = (&self.portals[index], portal_sides[index]);
                let [back, front] = portal.zones;
                let (near, far) = if side >= 0.0 { (front, back) } else { (back, front) };
                if near != zone || whole[index] {
                    continue;
                }
                let hidden = occluders[here]
                    .iter()
                    .any(|o| portal.polygon.iter().all(|&p| planes[o.clone()].iter().all(|plane| plane.distance(p) >= 0.0)));
                if hidden {
                    continue;
                }
                let seen_whole = side.abs() >= IN_PORTAL
                    && portal.polygon.iter().all(|&p| planes[volume.clone()].iter().all(|plane| plane.distance(p) >= 0.0));
                let start = planes.len();
                let opens = if side.abs() < IN_PORTAL {
                    planes.extend_from_within(volume.clone());
                    true
                } else {
                    let clipped = clip(&portal.polygon, &planes[volume.clone()], clip_scratch);
                    through(eye, clipped, &portal.plane, side, planes)
                };
                if !opens {
                    continue;
                }
                let beyond = usize::from(far);
                if open[beyond] {
                    planes.truncate(start);
                    continue;
                }
                if stats.opened >= MAX_VOLUMES {
                    *capped = true;
                    return;
                }
                if volumes[beyond].len() >= ZONE_VOLUMES {
                    planes.truncate(start);
                    open[beyond] = true;
                }
                whole[index] = seen_whole;
                volumes[beyond].push(start..planes.len());
                queue.push_back((far, volumes[beyond].len() - 1));
                stats.open(far);
            }
        }
        *walked = true;
    }
}

#[derive(Default)]
struct WalkStats {
    reached: [u32; 8],
    opened: usize,
    portal_tests: usize,
}

impl WalkStats {
    fn open(&mut self, zone: u8) {
        self.reached[usize::from(zone >> 5)] |= 1 << (zone & 31);
        self.opened += 1;
    }
}

#[derive(Default)]
pub struct VisibleZones {
    walked: bool,
    stats: WalkStats,
    capped: bool,
    planes: Vec<Plane>,
    volumes: Vec<Vec<Range<usize>>>,
    open: Vec<bool>,
    occluders: Vec<Vec<Range<usize>>>,
    antiportals_used: Vec<bool>,
    actors_used: Vec<bool>,
    antiportal_sides: Vec<f32>,
    portal_sides: Vec<f32>,
    whole: Vec<bool>,
    queue: VecDeque<(u8, usize)>,
    clip_scratch: [Vec<Vector>; 2],
}

impl VisibleZones {
    pub fn capped(&self) -> bool {
        self.capped
    }

    pub fn opened(&self) -> usize {
        self.stats.opened
    }

    pub fn portal_tests(&self) -> usize {
        self.stats.portal_tests
    }

    /// One bit per BSP zone. A missing or capped walk leaves every bit set.
    pub fn reached_words(&self) -> [u32; 8] {
        if self.walked { self.stats.reached } else { [u32::MAX; 8] }
    }

    pub fn reached(&self, zone: u8) -> bool {
        !self.walked || self.stats.reached[usize::from(zone >> 5)] & (1 << (zone & 31)) != 0
    }

    #[expect(clippy::type_complexity, reason = "the walk's own layout, read as it is")]
    pub fn zone_sets(&self) -> Option<(&[Plane], &[Vec<Range<usize>>], &[Vec<Range<usize>>])> {
        self.walked.then_some((self.planes.as_slice(), self.volumes.as_slice(), self.occluders.as_slice()))
    }

    pub fn sees(&self, zone: u8, min: Vector, max: Vector) -> bool {
        if !self.walked {
            return true;
        }
        let zone = usize::from(zone);
        self.volumes[zone].iter().any(|volume| touches(&self.planes[volume.clone()], min, max))
            && !self.occluders[zone].iter().any(|occluder| {
                self.planes[occluder.clone()].iter().all(|plane| {
                    let corner = [0, 1, 2].map(|k| if plane.normal[k] >= 0.0 { min[k] } else { max[k] }).into();
                    plane.distance(corner) >= 0.0
                })
            })
    }
}

fn touches(volume: &[Plane], min: Vector, max: Vector) -> bool {
    volume.iter().all(|plane| {
        let corner = [0, 1, 2].map(|k| if plane.normal[k] >= 0.0 { max[k] } else { min[k] }).into();
        plane.distance(corner) >= 0.0
    })
}

fn portal_hulls(fragments: impl IntoIterator<Item = (usize, [u8; 2], [f32; 4], Vec<Vector>)>) -> Vec<Portal> {
    let mut merged: BTreeMap<(usize, [u8; 2], [u32; 4]), Vec<Vector>> = BTreeMap::new();
    for (surface, [back, front], plane, points) in fragments {
        let (zones, plane) = if back > front { ([front, back], plane.map(|v| -v)) } else { ([back, front], plane) };
        // `+ 0.0` turns -0.0 into 0.0, so a plane and its flipped twin key the same.
        merged.entry((surface, zones, plane.map(|v| (v + 0.0).to_bits()))).or_default().extend(points);
    }
    merged
        .into_iter()
        .filter_map(|((_, zones, plane), points)| {
            let plane = Plane::from(plane.map(f32::from_bits));
            let polygon = hull(&points, plane);
            (polygon.len() >= 3).then_some(Portal { polygon, plane, zones })
        })
        .collect()
}

fn hull(points: &[Vector], plane: Plane) -> Vec<Vector> {
    let Vector { x, y, z } = plane.normal;
    let normal = [x.abs(), y.abs(), z.abs()];
    let drop = if normal[0] >= normal[1] && normal[0] >= normal[2] { 0 } else if normal[1] >= normal[2] { 1 } else { 2 };
    let (u, v) = ((drop + 1) % 3, (drop + 2) % 3);
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a[u].total_cmp(&b[u]).then(a[v].total_cmp(&b[v])));
    sorted.dedup_by(|a, b| (a[u] - b[u]).abs() < 0.01 && (a[v] - b[v]).abs() < 0.01);
    if sorted.len() < 3 {
        return sorted;
    }
    let turn = |o: Vector, a: Vector, b: Vector| (a[u] - o[u]) * (b[v] - o[v]) - (a[v] - o[v]) * (b[u] - o[u]);
    let mut chain: Vec<Vector> = Vec::new();
    for pass in [sorted.clone(), sorted.into_iter().rev().collect()] {
        let start = chain.len();
        for p in pass {
            while chain.len() >= start + 2 && turn(chain[chain.len() - 2], chain[chain.len() - 1], p) <= 0.0 {
                chain.pop();
            }
            chain.push(p);
        }
        chain.pop();
    }
    chain
}

fn clip<'a>(polygon: &[Vector], planes: &[Plane], [out, input]: &'a mut [Vec<Vector>; 2]) -> &'a [Vector] {
    out.clear();
    out.extend_from_slice(polygon);
    for plane in planes {
        if out.len() < 3 {
            break;
        }
        std::mem::swap(out, input);
        out.clear();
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
}

fn through(eye: Vector, polygon: &[Vector], portal: &Plane, side: f32, planes: &mut Vec<Plane>) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let center = polygon.iter().fold(Vector::ZERO, |sum, &p| sum + p) * (1.0 / polygon.len() as f32);
    planes.extend(polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .filter_map(|(&a, &b)| {
            let normal = (a - eye).cross(b - eye).safe_normal();
            (normal != Vector::ZERO).then(|| {
                let plane = Plane { normal, d: normal.dot(eye) };
                if normal.dot(center) >= plane.d { plane } else { plane.flipped() }
            })
        }));
    let s = -side.signum();
    planes.push(Plane { normal: portal.normal * s, d: portal.d * s });
    true
}

#[cfg(test)]
mod tests {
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
        portals.visible(eye.into(), zone, view, &mut seen);
        seen
    }

    #[test]
    fn reached_words_match_the_full_walk_after_each_reset_and_fallback() {
        let portals = doorway();
        let mut seen = VisibleZones::default();
        for zone in [0, 1, 2, 31, 32, 63, 128, 255, 0, 1] {
            portals.visible([-10.0, 0.0, 0.0].into(), zone, &[], &mut seen);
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
        let actor = AntiportalActor::new(&cube(), &placement, |_, _| vec![1]).unwrap();
        let portals = ZonePortals::indexed(vec![door()], Vec::new(), vec![actor]);
        let seen = walk(&portals, [-10.0, 0.0, 0.0], 1, &[]);
        assert!(!seen.reached(2));
        assert!(!seen.sees(1, [-0.4, -0.5, -0.5].into(), [-0.2, 0.5, 0.5].into()));
        assert!(seen.sees(1, [-0.4, 9.0, -0.5].into(), [-0.2, 10.0, 0.5].into()));
        assert!(seen.sees(1, [-6.0, -0.5, -0.5].into(), [-0.2, 0.5, 0.5].into()));
        assert!(walk(&portals, [-2.5, 0.0, 0.0], 1, &[]).reached(2));
    }

    #[test]
    fn what_lies_inside_an_antiportal_actor_stays_seen() {
        let placement = MeshPlacement { location: [-2.5, 0.0, 0.0].into(), rotation: [0; 3].into(), scale: [2.0; 3].into(), pre_pivot: [0.0; 3].into() };
        let actor = AntiportalActor::new(&cube(), &placement, |_, _| vec![1]).unwrap();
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
        let actor = AntiportalActor::new(&volume, &placement, |_, _| vec![1]).unwrap();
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
        let actor = AntiportalActor::new(&volume, &placement, |_, _| vec![1]).unwrap();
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
}
