use std::sync::{Arc, OnceLock};

use rustc_hash::FxHashMap;

use p2_assets::{Model, read_model, read_static_mesh};
use p2_collision::{BspHulls, Hit, MeshCollision, MeshTrace, Primitive, coplanar_material, model_triangle_heads, model_triangles, static_mesh_collision};
use p2_package::PackageId;

use p2_math::{Bounds, HEX_ROW_SPACING, Rotator, Vector};
use crate::enums::EPhysics;
use crate::object_table::ObjectTable;
use crate::{Kind, LoaderRef, ObjectId, Vm};
use crate::classes;

type Triangles = Vec<[[f32; 3]; 3]>;

struct LocalShape {
    boxes: Triangles,
    lines: Option<Triangles>,
    box_primitive: Primitive,
    line_primitive: Primitive,
    box_slots: Arc<[u32]>,
    line_slots: Arc<[u32]>,
    line_model: Option<Box<LineModel>>,
    box_and_line_bounds: Option<([f32; 3], [f32; 3])>,
}

struct LineModel {
    package: PackageId,
    model: Arc<Model>,
    heads: OnceLock<Vec<u32>>,
}

impl LineModel {
    fn new(package: PackageId, model: Arc<Model>) -> Box<Self> {
        Box::new(Self { package, model, heads: OnceLock::new() })
    }
}

fn bounds_of<'a>(triangles: impl IntoIterator<Item = &'a [[f32; 3]; 3]>) -> Option<([f32; 3], [f32; 3])> {
    triangles.into_iter().flatten().fold(None, |bounds: Option<([f32; 3], [f32; 3])>, &p| {
        let (min, max) = bounds.unwrap_or((p, p));
        Some(([0, 1, 2].map(|i| min[i].min(p[i])), [0, 1, 2].map(|i| max[i].max(p[i]))))
    })
}

impl LocalShape {
    fn from_mesh(mesh: &p2_assets::StaticMesh, model: Option<&Model>) -> Self {
        let primitives = [MeshTrace::Box, MeshTrace::Line].map(|trace| {
            if trace.simple_model(mesh, model).is_some() { Primitive::Brush } else { Primitive::StaticMesh }
        });
        let (boxes, box_slots) = static_mesh_collision(mesh, model, MeshTrace::Box);
        let (lines, line_slots) = if primitives[0] == primitives[1] {
            (None, Arc::default())
        } else {
            let (lines, slots) = static_mesh_collision(mesh, model, MeshTrace::Line);
            (Some(lines), slots.into())
        };
        Self::new(boxes, lines, box_slots.into(), line_slots, primitives)
    }

    fn new(boxes: Triangles, lines: Option<Triangles>, box_slots: Arc<[u32]>, line_slots: Arc<[u32]>, [box_primitive, line_primitive]: [Primitive; 2]) -> Self {
        let box_and_line_bounds = bounds_of(boxes.iter().chain(lines.iter().flatten()));
        Self { boxes, lines, box_primitive, line_primitive, box_slots, line_slots, line_model: None, box_and_line_bounds }
    }
}

const BOXES_AT_ONCE: usize = 4;
const REACH_SLACK: f32 = 1.0;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    pub location: Vector,
    pub rotation: Rotator,
    pub scale: Vector,
    pub pre_pivot: Vector,
}

impl Placement {
    pub(crate) fn in_body(&self, p: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|i| (p[i] - self.pre_pivot[i]) * self.scale[i])
    }
}

pub(crate) fn box_corners(min: Vector, max: Vector) -> [Vector; 8] {
    std::array::from_fn(|i| [0, 1, 2].map(|axis| if i >> axis & 1 == 0 { min[axis] } else { max[axis] }).into())
}

#[derive(Clone)]
pub(crate) struct PlacedShape {
    pub boxes: Arc<MeshCollision>,
    pub lines: Arc<MeshCollision>,
    pub box_primitive: Primitive,
    pub line_primitive: Primitive,
    local: Arc<LocalShape>,
}

impl PlacedShape {
    fn trace_bounds(&self) -> Bounds {
        let (min, max) = self.boxes.bounds();
        let boxes = Bounds { min, max };
        if Arc::ptr_eq(&self.boxes, &self.lines) {
            return boxes;
        }
        let (min, max) = self.lines.bounds();
        boxes.union(Bounds { min, max })
    }
}

#[derive(Default)]
pub(crate) struct Primitives {
    local: FxHashMap<ObjectId, Option<Arc<LocalShape>>>,
    placed: ObjectTable<(Placement, PlacedShape)>,
    bounds: ObjectTable<(Placement, (Vector, Vector))>,
    models: FxHashMap<ObjectId, Option<Arc<Model>>>,
    hulls: FxHashMap<ObjectId, BspHulls>,
    pub(crate) physics_volumes: Option<Arc<[ObjectId]>>,
    pub(crate) volume_table: Vec<crate::volumes::VolumeBox>,
    pub(crate) volume_table_frame: Option<u64>,
    pub(crate) volumes: FxHashMap<ObjectId, crate::volumes::VolumePlace>,
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn fill_shape(&mut self, actor: ObjectId) -> Option<Placement> {
        let found = self.primitive_placement(actor)?;
        self.fill_shape_at(actor, found)
    }

    pub(crate) fn fill_shape_at(&mut self, actor: ObjectId, (primitive, brush, placement): (ObjectId, bool, Placement)) -> Option<Placement> {
        if self.placed_shape(actor, &placement).is_some() {
            return Some(placement);
        }
        let local = self.local_shape(primitive, brush)?;
        self.count(crate::profiling::Work::ShapePlaced);
        let phase = self.profile_start();
        let before = self.world.primitives.placed.remove(actor).map(|(_, shape)| shape).filter(|shape| Arc::ptr_eq(&shape.local, &local));
        let (old_boxes, old_lines) = match before {
            Some(PlacedShape { boxes, lines, .. }) => (Some(boxes), local.lines.is_some().then_some(lines)),
            None => (None, None),
        };
        let place = |triangles: &Triangles, slots: &Arc<[u32]>, old: Option<Arc<MeshCollision>>| match old {
            Some(mut shape) => {
                Arc::make_mut(&mut shape).place_again(triangles, placement.location, placement.rotation, placement.scale, placement.pre_pivot);
                shape
            }
            None => Arc::new(MeshCollision::placed(triangles, placement.location, placement.rotation, placement.scale, placement.pre_pivot).with_slots(slots.clone())),
        };
        let boxes = place(&local.boxes, &local.box_slots, old_boxes);
        let lines = local.lines.as_ref().map_or_else(|| boxes.clone(), |lines| place(lines, &local.line_slots, old_lines));
        let shape = PlacedShape { boxes, lines, box_primitive: local.box_primitive, line_primitive: local.line_primitive, local };
        self.world.primitives.placed.insert(actor, (placement, shape));
        if phase.is_some() {
            let class = self.store.names[self.store.object(actor).class_name.0 as usize].as_str();
            let name = format!("collision shape placed: {class}");
            self.profile_phase(&name, phase);
        }
        Some(placement)
    }

    pub(crate) fn prepare_bounds(&mut self, places: &[(ObjectId, Vector, Rotator)]) {
        use rayon::prelude::*;
        let work: Vec<(ObjectId, Placement, Arc<LocalShape>)> = places
            .iter()
            .filter_map(|&(actor, location, rotation)| {
                let (primitive, brush, placement) = self.primitive_placement(actor)?;
                let placement = Placement { location, rotation, ..placement };
                let kept = self.world.primitives.bounds.get(actor).is_some_and(|(placed, _)| *placed == placement);
                if kept || self.placed_shape(actor, &placement).is_some() {
                    return None;
                }
                Some((actor, placement, self.local_shape(primitive, brush)?))
            })
            .collect();
        if work.len() < BOXES_AT_ONCE {
            return;
        }
        let phase = self.profile_start();
        let boxes: Vec<(Vector, Vector)> = work
            .par_iter()
            .map(|(_, placed, local)| MeshCollision::placed_bounds(&local.boxes, placed.location, placed.rotation, placed.scale, placed.pre_pivot))
            .collect();
        for ((actor, placement, _), bounds) in work.into_iter().zip(boxes) {
            self.world.primitives.bounds.insert(actor, (placement, bounds));
        }
        self.profile_phase("collision boxes of moved shapes, at once", phase);
    }

    pub(crate) fn shape_reach(&mut self, actor: ObjectId) -> Option<(Vector, Vector)> {
        let found = self.primitive_placement(actor)?;
        self.shape_reach_at(actor, found)
    }

    pub(crate) fn shape_reach_at(&mut self, actor: ObjectId, (primitive, brush, placement): (ObjectId, bool, Placement)) -> Option<(Vector, Vector)> {
        if let Some(shape) = self.placed_shape(actor, &placement) {
            let Bounds { min, max } = shape.trace_bounds();
            return Some((min, max));
        }
        let Some((min, max)) = self.local_shape(primitive, brush)?.box_and_line_bounds else { return Some((Bounds::EMPTY.min, Bounds::EMPTY.max)) };
        let (min, max) = MeshCollision::placed_box(min, max, placement.location, placement.rotation, placement.scale, placement.pre_pivot);
        Some((min - Vector::new(REACH_SLACK, REACH_SLACK, REACH_SLACK), max + Vector::new(REACH_SLACK, REACH_SLACK, REACH_SLACK)))
    }

    pub(crate) fn reach_misses_box(&mut self, actor: ObjectId, center: Vector, extent: Vector) -> bool {
        self.shape_reach(actor).is_some_and(|(min, max)| !Bounds { min, max }.overlaps(Bounds { min: center - extent, max: center + extent }))
    }

    pub(crate) fn placed_bounds(&mut self, actor: ObjectId) -> Option<(Vector, Vector)> {
        let found = self.primitive_placement(actor)?;
        self.placed_bounds_at(actor, found)
    }

    pub(crate) fn placed_bounds_at(&mut self, actor: ObjectId, (primitive, brush, placement): (ObjectId, bool, Placement)) -> Option<(Vector, Vector)> {
        if let Some(shape) = self.placed_shape(actor, &placement) {
            return Some(shape.boxes.bounds());
        }
        if let Some(&(_, bounds)) = self.world.primitives.bounds.get(actor).filter(|(placed, _)| *placed == placement) {
            return Some(bounds);
        }
        let local = self.local_shape(primitive, brush)?;
        let phase = self.profile_start();
        let bounds = MeshCollision::placed_bounds(&local.boxes, placement.location, placement.rotation, placement.scale, placement.pre_pivot);
        self.world.primitives.bounds.insert(actor, (placement, bounds));
        self.profile_phase("collision box of a moved shape", phase);
        Some(bounds)
    }

    pub(crate) fn body_triangles(&mut self, actor: ObjectId) -> Option<(Triangles, Placement)> {
        let (primitive, brush, placement) = self.primitive_placement(actor)?;
        let local = self.local_shape(primitive, brush)?;
        Some((local.boxes.iter().map(|t| t.map(|p| placement.in_body(p))).collect(), placement))
    }

    pub(crate) fn primitive_placement(&self, actor: ObjectId) -> Option<(ObjectId, bool, Placement)> {
        let (primitive, brush) = self.collision_primitive(actor)?;
        Some((primitive, brush, self.placement(actor)))
    }

    fn collision_primitive(&self, actor: ObjectId) -> Option<(ObjectId, bool)> {
        let brush = self.store.is_a(actor, Kind::Brush);
        let primitive = if brush {
            self.store.read_or(actor, classes::Actor::Brush, None)?
        } else {
            if self.store.read_or(actor, classes::Actor::Mesh, None).is_some() || self.store.read_or(actor, classes::Actor::bUseCylinderCollision, false) {
                return None;
            }
            self.store.read_or(actor, classes::Actor::StaticMesh, None)?
        };
        Some((primitive, brush))
    }

    pub(crate) fn placement(&self, actor: ObjectId) -> Placement {
        self.placement_scaled(actor, self.store.read_or(actor, classes::Actor::DrawScale, 0.0))
    }

    /// As drawn a missing `DrawScale` reads 1; for collision (`placement`) it reads 0.
    pub(crate) fn drawn_placement(&self, actor: ObjectId) -> Placement {
        self.placement_scaled(actor, self.store.get(actor, classes::Actor::DrawScale).as_ref().map_or(1.0, crate::interp::float))
    }

    fn placement_scaled(&self, actor: ObjectId, draw_scale: f32) -> Placement {
        Placement {
            location: self.store.vector(actor, classes::Actor::Location),
            rotation: self.store.rotator_of(actor, classes::Actor::Rotation),
            scale: self.store.vector(actor, classes::Actor::DrawScale3D) * draw_scale,
            pre_pivot: self.store.vector(actor, classes::Actor::PrePivot),
        }
    }

    pub(crate) fn placed_shape(&self, actor: ObjectId, placement: &Placement) -> Option<&PlacedShape> {
        self.world.primitives.placed.get(actor).filter(|(placed, _)| placed == placement).map(|(_, shape)| shape)
    }

    pub(crate) fn forget_placed_shape(&mut self, actor: ObjectId) {
        self.world.primitives.placed.remove(actor);
        self.world.primitives.bounds.remove(actor);
    }

    pub(crate) fn collision_reach(&mut self, actor: ObjectId) -> f32 {
        let placement = self.fill_shape(actor);
        self.reach_of(actor, placement.and_then(|placement| self.placed_shape(actor, &placement)))
    }

    pub(crate) fn moved_reach(&mut self, actor: ObjectId) -> f32 {
        let radius = self.store.read_or(actor, classes::Actor::CollisionRadius, 0.0);
        let Some((primitive, brush, placement)) = self.primitive_placement(actor) else { return self.reach_of(actor, None) };
        let Some((min, max)) = self.local_shape(primitive, brush).and_then(|local| local.box_and_line_bounds) else { return radius };
        let farthest = box_corners(min.into(), max.into())
            .into_iter()
            .map(|corner| placement.in_body(corner.into()))
            .map(|p| p.iter().map(|c| c * c).sum::<f32>())
            .fold(0.0, f32::max)
            .sqrt();
        (farthest * std::f32::consts::SQRT_2).max(radius)
    }

    pub(crate) fn placed_reach(&self, actor: ObjectId) -> Option<f32> {
        match self.primitive_placement(actor) {
            None => Some(self.reach_of(actor, None)),
            Some((_, _, placement)) => self.placed_shape(actor, &placement).map(|shape| self.reach_of(actor, Some(shape))),
        }
    }

    fn reach_of(&self, actor: ObjectId, shape: Option<&PlacedShape>) -> f32 {
        let radius = self.store.read_or(actor, classes::Actor::CollisionRadius, 0.0);
        let Some(shape) = shape else {
            if self.store.is_a(actor, self.script.lookups.class_names.fluid_surface_info) {
                return fluid_reach(self.fluid_bounds(actor)).max(radius);
            }
            return radius;
        };
        let Bounds { min, max } = shape.trace_bounds();
        if min[0] > max[0] {
            return radius;
        }
        let at = self.store.vector(actor, classes::Actor::Location);
        let reach = |i: usize| (min[i] - at[i]).abs().max((max[i] - at[i]).abs());
        reach(0).hypot(reach(1)).max(radius)
    }

    pub(crate) fn brush_model(&mut self, model: ObjectId) -> Option<Arc<Model>> {
        if let Some(found) = self.world.primitives.models.get(&model) {
            return found.clone();
        }
        let loader = self.loader.clone();
        let read = loader.loaded_export_by_path_of_class(&self.store.object(model).path, crate::bones::MODEL).and_then(|(package, export)| {
            let source = loader.package(package);
            read_model(&source.package, &source.data, &source.package.exports[export]).ok().map(Arc::new)
        });
        self.world.primitives.models.insert(model, read.clone());
        read
    }

    fn local_shape(&mut self, primitive: ObjectId, model: bool) -> Option<Arc<LocalShape>> {
        if let Some(found) = self.world.primitives.local.get(&primitive) {
            return found.clone();
        }
        let phase = self.profile_start();
        let loader = self.loader.clone();
        let read = if model {
            self.brush_model(primitive).map(|model| {
                let mut shape = LocalShape::new(model_triangles(&model), None, Arc::default(), Arc::default(), [Primitive::Brush; 2]);
                let export = loader.loaded_export_by_path_of_class(&self.store.object(primitive).path, crate::bones::MODEL);
                shape.line_model = export.map(|(package, _)| LineModel::new(package, model));
                shape
            })
        } else {
            let path = &self.store.object(primitive).path;
            loader.loaded_export_by_path_of_class(path, crate::bones::STATIC_MESH).and_then(|(package, export)| {
                let source = loader.package(package);
                let mesh = read_static_mesh(&source.package, &source.data, &source.package.exports[export]).ok()?;
                let collision_model = loader.resolve_loaded(package, mesh.collision_model).and_then(|found| {
                    let source = loader.package(found.package);
                    let model = read_model(&source.package, &source.data, &source.package.exports[found.export?]).ok()?;
                    Some((found.package, model))
                });
                let mut shape = LocalShape::from_mesh(&mesh, collision_model.as_ref().map(|(_, model)| model));
                if shape.line_primitive == Primitive::Brush {
                    shape.line_model = collision_model.map(|(package, model)| LineModel::new(package, Arc::new(model)));
                }
                Some(shape)
            })
        };
        let read = read.map(Arc::new);
        self.world.primitives.local.insert(primitive, read.clone());
        self.profile_phase("load: collision shape", phase);
        read
    }

    pub(crate) fn line_model_material(&mut self, actor: ObjectId, triangle: usize, location: Vector) -> Option<(PackageId, i32)> {
        let (primitive, brush) = self.collision_primitive(actor)?;
        let shape = self.local_shape(primitive, brush)?;
        let LineModel { package, model, heads } = shape.line_model.as_deref()?;
        let head = *heads.get_or_init(|| model_triangle_heads(model)).get(triangle)?;
        Some((*package, coplanar_material(model, head as usize, location)?))
    }

    pub(crate) fn is_player_pawn(&self, actor: ObjectId) -> bool {
        self.store.is_a(actor, Kind::Pawn)
            && self.store.read_or(actor, classes::Pawn::Controller, None).is_some_and(|c| self.store.is_a(c, Kind::PlayerController) && self.store.read_or(c, classes::PlayerController::Player, None).is_some())
    }

    pub(crate) fn is_encroacher(&self, actor: ObjectId) -> bool {
        let physics = self.store.physics_of(actor);
        (self.store.read_or(actor, classes::Actor::StaticMesh, None).is_some() && self.store.is_a(actor, Kind::Mover))
            || physics == Some(EPhysics::KarmaRagDoll)
            || (physics == Some(EPhysics::Karma) && !self.store.is_a(actor, Kind::KConstraint))
    }

    pub(crate) fn is_blocked_by(&self, actor: ObjectId, other: ObjectId) -> bool {
        self.blocked_by_actor(self.blocking(actor), other)
    }

    pub(crate) fn blocked_by_actor(&self, mine: Blocking, other: ObjectId) -> bool {
        if self.store.read_or(other, classes::Actor::bWorldGeometry, false) {
            return mine.collide_world;
        }
        let other_blocks = |for_player: bool| self.store.read_or(other, if for_player { classes::Actor::bBlockPlayers } else { classes::Actor::bBlockActors }, false);
        if self.brush_or_encroacher(other) {
            return mine.collide_world && other_blocks(mine.player);
        }
        if mine.brush_or_encroacher {
            return self.store.read_or(other, classes::Actor::bCollideWorld, false) && mine.blocks(self.is_player_pawn(other));
        }
        other_blocks(mine.fast) && mine.blocks(self.is_player_pawn(other) || self.store.is_a(other, Kind::Projectile))
    }

    pub(crate) fn blocking(&self, actor: ObjectId) -> Blocking {
        let player = self.is_player_pawn(actor);
        Blocking {
            collide_world: self.store.read_or(actor, classes::Actor::bCollideWorld, false),
            brush_or_encroacher: self.brush_or_encroacher(actor),
            player,
            fast: player || self.store.is_a(actor, Kind::Projectile),
            block_actors: self.store.read_or(actor, classes::Actor::bBlockActors, false),
            block_players: self.store.read_or(actor, classes::Actor::bBlockPlayers, false),
        }
    }

    fn brush_or_encroacher(&self, actor: ObjectId) -> bool {
        (self.store.read_or(actor, classes::Actor::Brush, None).is_some() && self.store.is_a(actor, Kind::Brush)) || self.is_encroacher(actor)
    }

    pub(crate) fn is_class_blocker(&self, volume: ObjectId) -> bool {
        self.store.is_a(volume, Kind::BlockingVolume) && self.store.read_or(volume, classes::BlockingVolume::bClassBlocker, false)
    }

    /// `bAllowOnlySpecifiedClasses` is read as retail; its comment suggests the reverse (unverified).
    pub fn class_blocks(&self, volume: ObjectId, actor: ObjectId) -> bool {
        if !self.is_class_blocker(volume) {
            return true;
        }
        let exact = self.store.read_or(volume, classes::BlockingVolume::bExactClassesOnly, false);
        let class = self.store.object(actor).class;
        let listed = self.store.objects_of(volume, classes::BlockingVolume::BlockedClasses).flatten().any(|blocked| {
            let name = self.store.object(blocked).path.rsplit('.').next().unwrap_or_default();
            if exact { class.is_some_and(|c| self.store.name(self.store.class(c).name).eq_ignore_ascii_case(name)) } else { self.store.is_a(actor, name) }
        });
        listed || self.store.read_or(volume, classes::BlockingVolume::bAllowOnlySpecifiedClasses, false)
    }

    pub(crate) fn shapes_overlap(&mut self, a: ObjectId, b: ObjectId) -> bool {
        let tests: [fn(&Self, ObjectId) -> bool; 3] = [|vm, actor| vm.store.is_a(actor, Kind::Projector), Self::volume_or_fluid, Self::is_encroacher];
        let tested = tests.into_iter().find_map(|test| if test(self, a) { Some((a, b)) } else { test(self, b).then_some((b, a)) });
        let Some((primitive, other)) = tested else { return self.cylinders_overlap(a, b) };
        let (center, extent) = self.encroach_box(other);
        self.primitive_meets_box(primitive, center, extent)
    }

    pub(crate) fn fluid_bounds(&self, actor: ObjectId) -> [Vector; 2] {
        fluid_box(
            self.store.vector(actor, classes::Actor::Location),
            [self.store.read_or(actor, classes::FluidSurfaceInfo::FluidXSize, 0.0), self.store.read_or(actor, classes::FluidSurfaceInfo::FluidYSize, 0.0)],
            self.store.read_or(actor, classes::FluidSurfaceInfo::FluidGridSpacing, 0.0),
            self.store.read_or(actor, classes::FluidSurfaceInfo::FluidGridType, 0u8) == FGT_HEXAGONAL,
        )
    }

    fn volume_or_fluid(&self, actor: ObjectId) -> bool {
        (self.store.read_or(actor, classes::Actor::Brush, None).is_some() && self.store.is_a(actor, Kind::Volume)) || self.store.is_a(actor, self.script.lookups.class_names.fluid_surface_info)
    }

    pub(crate) fn overlaps_by_primitive(&self, actor: ObjectId) -> bool {
        self.store.is_a(actor, Kind::Projector) || self.volume_or_fluid(actor) || self.is_encroacher(actor)
    }

    pub(crate) fn encroach_box(&mut self, actor: ObjectId) -> (Vector, Vector) {
        if !self.store.is_a(actor, Kind::Brush)
            && let Some((min, max)) = self.placed_bounds(actor)
            && min[0] <= max[0]
        {
            return ([0, 1, 2].map(|i| (min[i] + max[i]) * 0.5).into(), [0, 1, 2].map(|i| (max[i] - min[i]) * 0.5).into());
        }
        let (radius, height) = self.store.collision_size(actor);
        (self.store.vector(actor, classes::Actor::Location), [radius, radius, height].into())
    }

    fn primitive_meets_box(&mut self, actor: ObjectId, center: Vector, extent: Vector) -> bool {
        let cylinder = |vm: &Self| {
            let (radius, height) = vm.store.collision_size(actor);
            cylinder_meets_box(vm.store.vector(actor, classes::Actor::Location), radius, height, center, extent)
        };
        if self.store.is_a(actor, Kind::Projector) {
            return self.projector_meets_box(actor, center, extent).unwrap_or_else(|| cylinder(self));
        }
        if self.store.is_a(actor, self.script.lookups.class_names.fluid_surface_info) {
            return boxes_meet(self.fluid_bounds(actor), center, extent);
        }
        let placed = self.primitive_placement(actor);
        if self.store.is_a(actor, Kind::Brush)
            && let Some((model, _, Placement { location, rotation, scale, pre_pivot })) = placed
        {
            let Some(brush) = self.brush_model(model) else { return false };
            let axes = rotation.axes();
            let Some(local) = p2_collision::world_to_local(center, location, &axes, scale, pre_pivot) else { return false };
            let hulls = self.world.primitives.hulls.entry(model).or_insert_with(|| BspHulls::new(&brush));
            return p2_collision::point_check(&brush, hulls, local, local_extent(extent, &axes, scale)).is_some();
        }
        let Some(found) = placed else { return cylinder(self) };
        if let Some((min, max)) = self.shape_reach_at(actor, found)
            && !(Bounds { min, max }).overlaps(Bounds { min: center - extent, max: center + extent })
        {
            return false;
        }
        match self.fill_shape_at(actor, found).and_then(|placement| self.placed_shape(actor, &placement)) {
            Some(shape) => p2_collision::mesh_box_overlaps([&*shape.boxes], center, extent),
            None => cylinder(self),
        }
    }
}

impl<L: LoaderRef> Vm<L> {
    /// Without `ProjTexture` retail's planes stay zero and meet every box; ours use current properties.
    fn projector_meets_box(&mut self, projector: ObjectId, center: Vector, extent: Vector) -> Option<bool> {
        let Some(texture) = self.store.read_or(projector, classes::Projector::ProjTexture, None) else { return Some(true) };
        let frustum = self.projector_frustum(projector, texture)?;
        Some(crate::projector::frustum_meets_box(&frustum.planes, center, extent))
    }

    pub(crate) fn projector_frustum(&mut self, projector: ObjectId, texture: ObjectId) -> Option<crate::projector::Frustum> {
        let [u, v] = self.material_size(texture, 0);
        if u <= 0 || v <= 0 {
            return None;
        }
        let shape = crate::projector::ProjectorShape {
            location: self.store.vector(projector, classes::Actor::Location),
            rotation: self.store.rotator_of(projector, classes::Actor::Rotation),
            texels: [u as f32, v as f32],
            draw_scale: self.store.read_or(projector, classes::Actor::DrawScale, 0.0),
            fov: self.store.read_or(projector, classes::Projector::FOV, 0),
            max_trace_distance: self.store.read_or(projector, classes::Projector::MaxTraceDistance, 0),
            rotating: self.store.physics_of(projector) == Some(EPhysics::Rotating),
        };
        Some(crate::projector::frustum(&shape))
    }

    fn material_size(&mut self, material: ObjectId, depth: usize) -> [i32; 2] {
        if depth == MAX_MATERIAL_DEPTH {
            return [0, 0];
        }
        self.load_stub(material);
        let size_of = |vm: &mut Self, property: crate::native::Field<Option<ObjectId>>| vm.store.read_or(material, property, None).map(|next| vm.material_size(next, depth + 1));
        if self.store.is_a(material, Kind::Shader) {
            size_of(self, classes::Shader::Diffuse).or_else(|| size_of(self, classes::Shader::SelfIllumination)).unwrap_or([0, 0])
        } else if self.store.is_a(material, Kind::Combiner) {
            let [one, two] = [classes::Combiner::Material1, classes::Combiner::Material2].map(|property| size_of(self, property).unwrap_or([0, 0]));
            [one[0].max(two[0]), one[1].max(two[1])]
        } else if self.store.is_a(material, Kind::Modifier) {
            size_of(self, classes::Modifier::Material).unwrap_or([0, 0])
        } else {
            self.texture_size(material)
        }
    }
}

const MAX_MATERIAL_DEPTH: usize = 8;

fn cylinder_meets_box(at: Vector, radius: f32, height: f32, center: Vector, extent: Vector) -> bool {
    crate::actors::cylinders_meet(at, center, radius + extent[0], height + extent[2])
}

const FGT_HEXAGONAL: u8 = 1;

fn fluid_box(location: Vector, counts: [f32; 2], spacing: f32, hexagonal: bool) -> [Vector; 2] {
    let half = |count: f32| (count.clamp(0.0, 256.0) - 1.0) * 0.5 * spacing;
    let (x, y) = (half(counts[0]), half(counts[1]) * if hexagonal { HEX_ROW_SPACING } else { 1.0 });
    let low = [location[0] - x, location[1] - y, location[2] - 5.0];
    let high = [location[0] + x, location[1] + y, location[2] + 5.0];
    [[0, 1, 2].map(|i| low[i].min(high[i])).into(), [0, 1, 2].map(|i| low[i].max(high[i])).into()]
}

fn boxes_meet(bounds: [Vector; 2], center: Vector, extent: Vector) -> bool {
    (0..3).all(|i| bounds[0][i] <= center[i] + extent[i] && center[i] - extent[i] <= bounds[1][i])
}

fn fluid_reach(bounds: [Vector; 2]) -> f32 {
    (bounds[1][0] - bounds[0][0]).hypot(bounds[1][1] - bounds[0][1]) * 0.5
}


pub(crate) fn fluid_line_check(bounds: [Vector; 2], height: f32, start: Vector, end: Vector, extent: Vector) -> Option<Hit> {
    let d = end - start;
    if extent == Vector::ZERO {
        let time = (height - start[2]) / d[2];
        if !(0.0..=1.0).contains(&time) {
            return None;
        }
        let location = start + d * time;
        let inside = (0..2).all(|i| bounds[0][i] <= location[i] && location[i] <= bounds[1][i]);
        return inside.then(|| Hit { time, location, normal: Vector::new(0.0, 0.0, 1.0) });
    }
    let (mut enter, mut exit) = (0.0_f32, 1.0_f32);
    let mut normal = Vector::new(0.0, 0.0, 1.0);
    for i in 0..3 {
        let (low, high) = (bounds[0][i] - extent[i], bounds[1][i] + extent[i]);
        if d[i].abs() < 1e-6 {
            if start[i] < low || start[i] > high {
                return None;
            }
            continue;
        }
        let (near, far, side) = if d[i] > 0.0 { ((low - start[i]) / d[i], (high - start[i]) / d[i], -1.0) } else { ((high - start[i]) / d[i], (low - start[i]) / d[i], 1.0) };
        if near > enter {
            enter = near;
            let mut axis = [0.0_f32; 3];
            axis[i] = side;
            normal = axis.into();
        }
        exit = exit.min(far);
        if enter > exit {
            return None;
        }
    }
    Some(Hit { time: enter, location: start + d * enter, normal })
}

fn local_extent(extent: Vector, axes: &[Vector; 3], scale: Vector) -> Vector {
    [0, 1, 2].map(|k| (0..3).map(|c| (axes[k][c] * extent[c]).abs()).sum::<f32>() / scale[k].abs()).into()
}

#[derive(Debug, Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "the flags retail's IsBlockedBy reads")]
pub(crate) struct Blocking {
    collide_world: bool,
    brush_or_encroacher: bool,
    player: bool,
    fast: bool,
    block_actors: bool,
    block_players: bool,
}

impl Blocking {
    fn blocks(self, for_player: bool) -> bool {
        if for_player { self.block_players } else { self.block_actors }
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/collision.rs"]
mod tests;

#[cfg(test)]
include!("../../p2-tests/unit/p2-unreal/collision/support.rs");
