use std::collections::hash_map::Entry;
use bevy::math::Vec3;
use p2_assets::{Influence, SkelMeshSection, SkeletalMesh, Wedge};
use rustc_hash::{FxBuildHasher, FxHashMap};

const ROUNDING: f32 = 0.5;
const CREASE_COS: f32 = 0.5;
const MOVE_CAP: f32 = 0.1;

pub fn smoothed_skeletal_mesh(mesh: &SkeletalMesh) -> Option<SkeletalMesh> {
    let point_count = mesh.positions.len();
    let well_formed = mesh.influence_starts.len() == point_count + 1
        && mesh.influence_starts.last().map(|&end| end as usize) == Some(mesh.influences.len())
        && mesh.wedges.iter().all(|w| (w.point as usize) < point_count)
        && mesh.indices.iter().all(|&w| usize::from(w) < mesh.wedges.len());
    if !well_formed {
        return None;
    }
    let quadrupled = |faces: u16| u16::try_from(usize::from(faces) * 4).ok();
    let sections = mesh
        .sections
        .iter()
        .map(|s| Some(SkelMeshSection { first_face: quadrupled(s.first_face)?, num_faces: quadrupled(s.num_faces)?, ..*s }))
        .collect::<Option<Vec<_>>>()?;
    let faces = mesh.indices.as_chunks::<3>().0;
    let position = |point: u32| Vec3::from(mesh.positions[point as usize]);
    let face_points: Vec<[u32; 3]> = faces.iter().map(|face| face.map(|w| mesh.wedges[usize::from(w)].point)).collect();
    let face_normals: Vec<Vec3> = face_points.iter().map(|&[a, b, c]| (position(b) - position(a)).cross(position(c) - position(a))).collect();
    let mut normals = vec![Vec3::ZERO; point_count];
    let mut edge_faces = FxHashMap::with_capacity_and_hasher(faces.len() * 2, FxBuildHasher);
    for (&[a, b, c], &normal) in face_points.iter().zip(&face_normals) {
        for (p, q) in [(a, b), (b, c), (c, a)] {
            normals[p as usize] += normal;
            let uses: &mut u8 = edge_faces.entry(low_first(p, q)).or_default();
            *uses = uses.saturating_add(1);
        }
    }
    let normals: Vec<Vec3> = normals.into_iter().map(Vec3::normalize_or_zero).collect();
    let mut sharp = vec![false; point_count];
    for (points, normal) in face_points.iter().zip(&face_normals) {
        let Some(normal) = normal.try_normalize() else { continue };
        for &p in points {
            sharp[p as usize] |= normals[p as usize].dot(normal) < CREASE_COS;
        }
    }
    let mut subdivision = Subdivision {
        mesh,
        normals,
        sharp,
        edge_faces,
        points: FxHashMap::with_capacity_and_hasher(faces.len() * 2, FxBuildHasher),
        wedges: FxHashMap::with_capacity_and_hasher(faces.len() * 2, FxBuildHasher),
        out: SkeletalMesh { sections, ..mesh.clone() },
    };
    let mut indices = Vec::with_capacity(faces.len() * 12);
    for &[a, b, c] in faces {
        let ab = subdivision.wedge(a, b)?;
        let bc = subdivision.wedge(b, c)?;
        let ca = subdivision.wedge(c, a)?;
        indices.extend_from_slice(&[a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
    }
    let mut out = subdivision.out;
    out.indices = indices;
    Some(out)
}

struct Subdivision<'a> {
    mesh: &'a SkeletalMesh,
    normals: Vec<Vec3>,
    sharp: Vec<bool>,
    edge_faces: FxHashMap<(u32, u32), u8>,
    points: FxHashMap<(u32, u32), u32>,
    wedges: FxHashMap<(u16, u16), u16>,
    out: SkeletalMesh,
}

impl Subdivision<'_> {
    fn wedge(&mut self, a: u16, b: u16) -> Option<u16> {
        let key = low_first(a, b);
        if let Some(&wedge) = self.wedges.get(&key) {
            return Some(wedge);
        }
        let [wa, wb] = [a, b].map(|w| self.mesh.wedges[usize::from(w)]);
        let wedge = u16::try_from(self.out.wedges.len()).ok()?;
        let point = self.point(wa.point, wb.point);
        self.out.wedges.push(Wedge { point, uv: [(wa.uv[0] + wb.uv[0]) * 0.5, (wa.uv[1] + wb.uv[1]) * 0.5] });
        self.wedges.insert(key, wedge);
        Some(wedge)
    }

    fn point(&mut self, a: u32, b: u32) -> u32 {
        let key = low_first(a, b);
        let entry = match self.points.entry(key) {
            Entry::Occupied(found) => return *found.get(),
            Entry::Vacant(entry) => entry,
        };
        let (ia, ib) = (a as usize, b as usize);
        let ends = [ia, ib].map(|p| Vec3::from(self.mesh.positions[p]));
        let smooth = self.edge_faces.get(&key) == Some(&2) && !self.sharp[ia] && !self.sharp[ib];
        let at = if smooth { rounded_midpoint(ends, [self.normals[ia], self.normals[ib]]) } else { (ends[0] + ends[1]) * 0.5 };
        let point = self.out.positions.len() as u32;
        self.out.positions.push(at.to_array());
        let start = self.out.influences.len();
        for influence in self.mesh.influences_of(ia).iter().chain(self.mesh.influences_of(ib)) {
            let half = influence.weight * 0.5;
            match self.out.influences[start..].iter_mut().find(|merged| merged.bone == influence.bone) {
                Some(merged) => merged.weight += half,
                None => self.out.influences.push(Influence { bone: influence.bone, weight: half }),
            }
        }
        let run = &mut self.out.influences[start..];
        let total: f32 = run.iter().map(|i| i.weight).sum();
        if total > 0.0 {
            run.iter_mut().for_each(|i| i.weight /= total);
        }
        self.out.influence_starts.push(self.out.influences.len() as u32);
        *entry.insert(point)
    }
}

fn low_first<T: Ord + Copy>(a: T, b: T) -> (T, T) {
    (a.min(b), a.max(b))
}

fn rounded_midpoint([a, b]: [Vec3; 2], [na, nb]: [Vec3; 2]) -> Vec3 {
    let middle = (a + b) * 0.5;
    if na.dot(nb) < CREASE_COS {
        return middle;
    }
    let edge = b - a;
    let toward = (nb * edge.dot(nb) - na * edge.dot(na)) * (0.25 * ROUNDING);
    middle + toward.clamp_length_max(MOVE_CAP * edge.length())
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-bevy-assets/smooth.rs"]
mod tests;
