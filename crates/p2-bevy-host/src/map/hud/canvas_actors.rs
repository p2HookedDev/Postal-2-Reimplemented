use crate::map::*;
use crate::map::spawned::{ModelKey, SpawnModel, static_actor_sections};
use crate::animation::CanvasPose;
use crate::play::{BoneFrame, CanvasDraw, CanvasEffect, DrawKey};
use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut};
use std::task::Poll;
use bevy::camera::visibility::RenderLayers;
use bevy::ecs::prelude::{Component, Local};
use bevy::mesh::Mesh3d;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::pbr::wireframe::{Mesh3dWireframe, Wireframe, WireframeConfig, WireframeMaterial};
use p2_math::{Rotator, Vector};
use p2_render::hud::world_lines::{WorldLine, WorldLines};
use p2_render::world::components::OverlayLook;
use p2_render::world::frame_facts::HudView;
use p2_render::world::view::{PortalView, PortalViews};

pub(super) mod sprites;

/// Bevy's wireframe always draws over the mesh's fill, so a wireframe call hides the section and shows this copy.
#[derive(Component)]
pub(in crate::map) struct WireCopy(Entity);

#[derive(Component)]
pub(in crate::map) struct WireOnly;

#[derive(Debug, PartialEq)]
enum Fill {
    Hide,
    Show,
}

type Draw<'a> = (ObjectId, usize, usize, &'a CanvasItem);

fn canvas_draws<'a>(items: &'a [CanvasItem], plans: &mut Vec<p2_unreal::SlotPlan>) -> Vec<Draw<'a>> {
    let mut draws = Vec::new();
    let mut counts = FxHashMap::default();
    plans.clear();
    for call in p2_unreal::actor_calls(items) {
        if let Some(plan) = call.start {
            plans.push(plan);
        }
        let occurrence = counts.entry(call.actor).or_insert(0);
        draws.push((call.actor, *occurrence, call.slot, call.item));
        *occurrence += 1;
    }
    draws
}

pub(in crate::map) fn show_wire_copies(
    hud: Res<Hud>,
    wired: Query<(Entity, &FollowActor, &CanvasDrawn, &Mesh3d, Option<&SkinnedMesh>, &RenderLayers, Option<&WireCopy>)>,
    wire_copies: Query<(&Visibility, &OverlaySlot), With<WireOnly>>,
    config: Option<Res<WireframeConfig>>,
    mut materials: Option<ResMut<Assets<WireframeMaterial>>>,
    mut shared: Local<Option<Mesh3dWireframe>>,
    mut commands: Commands,
) {
    if config.as_ref().is_some_and(|config| config.is_changed()) {
        *shared = None;
    }
    for (entity, follow, drawn, mesh, skin, layers, copy) in &wired {
        let Some(&ModelDraw { slot, wireframe, .. }) = hud.placed.get(&(follow.actor, drawn.0)) else { continue };
        let shown = OverlaySlot(Some(slot));
        let Some(&WireCopy(wire)) = copy else {
            if wireframe {
                let mut spawned = commands.spawn((mesh.clone(), Transform::IDENTITY, Visibility::Inherited, Wireframe, WireOnly, shown, ChildOf(entity)));
                if let (Some(config), Some(materials)) = (config.as_deref(), materials.as_deref_mut()) {
                    let handle = shared.get_or_insert_with(|| Mesh3dWireframe(materials.add(WireframeMaterial {
                        color: config.default_color,
                        line_width: config.default_line_width,
                        topology: config.default_topology,
                        xray_mode: config.xray_mode,
                    })));
                    spawned.insert(handle.clone());
                }
                if let Some(skin) = skin {
                    spawned.insert(skin.clone());
                }
                let wire = spawned.id();
                commands.entity(entity).try_insert((WireCopy(wire), RenderLayers::none()));
            }
            continue;
        };
        let Ok((&visibility, &at)) = wire_copies.get(wire) else { continue };
        let (copy, fill) = wire_changes(wireframe, (visibility, at), *layers == RenderLayers::none(), shown);
        if let Some(visibility) = copy {
            commands.entity(wire).try_insert((visibility, shown));
        }
        match fill {
            Some(Fill::Hide) => {
                commands.entity(entity).try_insert(RenderLayers::none());
            }
            Some(Fill::Show) => {
                commands.entity(entity).try_insert(shown);
            }
            None => {}
        }
    }
}

fn wire_changes(wireframe: bool, copy: (Visibility, OverlaySlot), fill_hidden: bool, shown: OverlaySlot) -> (Option<Visibility>, Option<Fill>) {
    let wanted = if wireframe { Visibility::Inherited } else { Visibility::Hidden };
    let fill = match (wireframe, fill_hidden) {
        (true, hidden) if !hidden || copy.1 != shown => Some(Fill::Hide),
        (false, true) => Some(Fill::Show),
        _ => None,
    };
    ((copy != (wanted, shown)).then_some(wanted), fill)
}

#[derive(SystemParam)]
pub(in crate::map) struct HudParams<'w, 's> {
    pub(in crate::map) assets: AssetStores<'w>,
    pub(in crate::map) spawned: ResMut<'w, SpawnedActors>,
    pub(in crate::map) hud: ResMut<'w, Hud>,
    play: ResMut<'w, Play>,
    settings: Option<Res<'w, p2_host::settings::Settings>>,
    hud_view: ResMut<'w, HudView>,
    overlay_look: Res<'w, OverlayLook>,
    views: Query<'w, 's, &'static SceneView>,
    portals: Option<ResMut<'w, PortalViews>>,
    world_lines: Option<ResMut<'w, WorldLines>>,
    canvas: CanvasModels<'w, 's>,
    pub(in crate::map) commands: Commands<'w, 's>,
    times: ResMut<'w, FrameTimes>,
}

fn seen_from_view(world: Option<&PlayWorld>, item: &CanvasItem, motion: &super::weapon_motion::WeaponMotion) -> Option<Mat4> {
    let &CanvasItem::Actor { actor, view, .. } = item else { return None };
    let shown = world?.hud_view()?;
    let camera = (shown.location, shown.rotation);
    let source = view.unwrap_or(camera);
    let offset = motion.offset(actor);
    if camera == source && offset.is_none() {
        return None;
    }
    let look = |(location, rotation)| {
        let eye = SceneView::look_from(location, rotation, Vec3::ZERO);
        Mat4::from_rotation_translation(eye.rotation, eye.position)
    };
    Some(look(camera) * offset.unwrap_or(Mat4::IDENTITY) * look(source).inverse())
}

fn seen_from_call(view: Option<Mat4>, placed: Transform) -> Transform {
    view.map_or(placed, |view| Transform::from_matrix(view * placed.to_matrix()))
}

#[derive(Clone, Copy)]
enum DrawPlace {
    Actor(Vector, Rotator),
    Bone(Mat4),
}

#[derive(Clone, Copy)]
pub(super) struct ModelDraw {
    key: DrawKey,
    slot: usize,
    wireframe: bool,
    scale: Vector,
    view: Option<Mat4>,
    place: DrawPlace,
}

#[derive(Clone, Copy)]
pub(in crate::map) struct CanvasEmitter {
    pub slot: usize,
    pub place: (Vector, Rotator),
    pub view: Option<Mat4>,
    pub shown: Option<bool>,
}

impl Hud {
    pub(in crate::map) fn canvas_emitters(&self, actor: ObjectId) -> &[CanvasEmitter] {
        self.emitters.get(&actor).map_or(&[][..], Vec::as_slice)
    }
}

impl ModelDraw {
    fn placement(self) -> (Vector, Rotator) {
        match self.place {
            DrawPlace::Actor(location, rotation) => (location, rotation),
            DrawPlace::Bone(frame) => BoneFrame::of(frame).placement(),
        }
    }

    fn emitter(self, shown: Option<bool>) -> CanvasEmitter {
        CanvasEmitter { slot: self.slot, place: self.placement(), view: self.view, shown }
    }

    fn center(self) -> Vec3 {
        let center = Vec3::from(to_bevy(self.placement().0));
        self.view.map_or(center, |view| view.transform_point3(center))
    }

    fn frame(self) -> Mat4 {
        match self.place {
            DrawPlace::Actor(location, rotation) => Mat4::from_translation(Vec3::from_array(location.into())) * rotator_matrix(rotation),
            DrawPlace::Bone(frame) => frame,
        }
    }

    fn transform(self, follow: &FollowActor) -> Transform {
        let follow = FollowActor { scale: self.scale, ..*follow };
        let placed = match self.place {
            DrawPlace::Actor(location, rotation) => follow.transform(location, rotation),
            DrawPlace::Bone(frame) => crate::animation::attached_transform(&follow, frame),
        };
        seen_from_call(self.view, placed)
    }

    fn add_children(self, shown: &CanvasActor, draw: &CanvasDraw, pending: &mut Vec<Self>) {
        if draw.children.is_empty() {
            return;
        }
        let Some(pose) = shown.pose.as_ref() else { return };
        let Some(body) = pose.body(self.frame(), self.scale, draw.pre_pivot) else { return };
        for child in draw.children.iter().rev() {
            if let Some(frame) = pose.child_frame(body, &child.attachment) {
                pending.push(Self { key: child.key, place: DrawPlace::Bone(frame), scale: child.scale, ..self });
            }
        }
    }
}

pub(in crate::map) fn present_canvas_actors(mut session: ResMut<Session>, mut t: HudParams) {
    let items = t.play.world().filter(|world| world.has_first_frame()).map(PlayWorld::hud_items).unwrap_or_default();
    let started = std::time::Instant::now();
    session.show_hud_actors(&items, &mut t);
    let [width, height] = t.play.canvas().size;
    let portals = items.iter().filter_map(|item| match *item {
        CanvasItem::Portal { rect: [left, top, wide, high], location, rotation, fov } => {
            Some(PortalView { rect: [left / width, top / height, wide / width, high / height], location, rotation, fov })
        }
        _ => None,
    });
    if let Some(shown) = t.portals.as_mut() {
        let portals: Vec<PortalView> = portals.collect();
        if shown.0 != portals {
            shown.0 = portals;
        }
    }
    if let Some(shown) = t.world_lines.as_mut() {
        let lines: Vec<WorldLine> = items
            .iter()
            .filter_map(|item| match *item {
                CanvasItem::WorldLine { from, to, color } => Some(WorldLine { from, to, color }),
                _ => None,
            })
            .collect();
        if shown.0 != lines {
            shown.0 = lines;
        }
    }
    t.times.add("canvas actors", started);
}

#[derive(PartialEq)]
enum CanvasChange {
    Keep,
    Reskin,
    Replace,
}

impl CanvasActor {
    fn change(&mut self, draw: &CanvasDraw, scale: Vector, materials: &mut ActorMaterials) -> CanvasChange {
        let Some(model) = &draw.model else { return CanvasChange::Replace };
        if self.root != draw.root || self.pre_pivot != draw.pre_pivot || (self.model.static_mesh && self.mirrored != crate::actors::mirrored_scale(scale)) {
            return CanvasChange::Replace;
        }
        if Arc::ptr_eq(model, &self.model) || model == &self.model {
            return CanvasChange::Keep;
        }
        if model.static_mesh != self.model.static_mesh || model.path != self.model.path {
            return CanvasChange::Replace;
        }
        if model.unlit != self.model.unlit {
            return CanvasChange::Reskin;
        }
        let (mut current, mut next) = (self.model.skins.clone(), model.skins.clone());
        spawned::take_skin_colors(&mut current);
        let colors = spawned::take_skin_colors(&mut next);
        if current != next {
            return CanvasChange::Reskin;
        }
        materials.set_skin_colors(self.actor, Some(self.call), colors);
        self.model = Arc::clone(model);
        CanvasChange::Keep
    }
}

impl Session {
    pub(in crate::map) fn show_hud_actors(&mut self, items: &[CanvasItem], t: &mut HudParams) {
        let drawn = canvas_draws(items, &mut t.hud_view.overlays);
        let world = t.play.world().filter(|world| world.hud_view().is_some_and(|view| !view.behind && !view.cutscene));
        let level = t.settings.as_deref().map_or(0, |settings| settings.modern_level(p2_host::settings::ModernLevel::HitReactions));
        let dt = world.map_or(0.0, |world| world.game_seconds(t.play.canvas().frame_seconds));
        t.hud.motion.step(dt, level, world.and_then(PlayWorld::weapon_shot), |weapon| {
            world.is_some() && drawn.iter().any(|&(actor, ..)| actor == weapon)
        });
        if let Some((actor, shake)) = world.and_then(PlayWorld::weapon_shot) {
            let pull = t.hud.motion.offset(actor).map_or(0.0, |offset| offset.w_axis.z);
            if t.hud.last_shot_weapon.replace(actor) != Some(actor) {
                bevy::log::info!("first-person shot: weapon {actor:?}, hit reactions {level}, script shake {shake:.1}, canvas pull {pull:.2} UU");
            }
            p2_host::trace_sink::counter("shot canvas pull UU", f64::from(pull));
        }
        self.show_canvas_actors(&drawn, t);
    }

    fn show_canvas_actors(&mut self, calls: &[Draw<'_>], t: &mut HudParams) {
        let Some(world) = t.play.world() else { return };
        t.hud.canvas_actors.retain(|shown| {
            let keep = !world.is_gone(shown.actor) || world.canvas_draw((shown.actor, shown.call)).is_some();
            if !keep {
                t.assets.actor_materials.set_skin_colors(shown.actor, Some(shown.call), Vec::new());
                t.commands.entity(shown.entity).despawn();
            }
            keep
        });
        let mut placed = std::mem::take(&mut t.hud.placed);
        placed.clear();
        t.hud.emitters.clear();
        let mut pending = Vec::new();
        for &(actor, call, slot, item) in calls {
            let CanvasItem::Actor { location, rotation, scale, wireframe, .. } = *item else { continue };
            let view = seen_from_view(t.play.world(), item, &t.hud.motion);
            pending.push(ModelDraw { key: (actor, call), slot, wireframe, scale, view, place: DrawPlace::Actor(location, rotation) });
            while let Some(call) = pending.pop() {
                placed.insert(call.key, call);
                let effect = t.play.world().and_then(|world| world.canvas_draw(call.key)?.effect.as_ref());
                match effect {
                    Some(&CanvasEffect::Particle { shown }) => t.hud.emitters.entry(call.key.0).or_default().push(call.emitter(shown)),
                    Some(CanvasEffect::Sprite { .. }) => self.show_canvas_sprite(call, t),
                    None => {}
                }
                if let Some(index) = self.prepare_canvas_actor(call, t)
                    && let Some(draw) = t.play.world().and_then(|world| world.canvas_draw(call.key))
                {
                    call.add_children(&t.hud.canvas_actors[index], draw, &mut pending);
                }
            }
        }
        sprites::retire_undrawn(t);
        for CanvasActor { actor, call, entity, slot, .. } in &mut t.hud.canvas_actors {
            let now = placed.get(&(*actor, *call)).map(|draw| draw.slot);
            if *slot == now {
                continue;
            }
            match now {
                Some(now) => {
                    t.commands.entity(*entity).insert(Visibility::Inherited);
                    if slot.is_none_or(|before| before != now) {
                        for (section, _) in t.canvas.canvas_sections.iter().filter(|(_, parent)| parent.parent() == *entity) {
                            t.commands.entity(section).insert(OverlaySlot(Some(now)));
                        }
                    }
                }
                None => {
                    t.commands.entity(*entity).insert(Visibility::Hidden);
                }
            }
            *slot = now;
        }
        for (follow, drawn, mut transform, skin, lighting) in &mut t.canvas.canvas_models {
            let Some(call) = placed.get(&(follow.actor, drawn.0)) else { continue };
            transform.set_if_neq(call.transform(follow));
            let scale = call.scale;
            if let Some((mut lit, mut cache)) = lighting
                && let p2_render::lighting::actor_light::Shading::Vertices { scale: previous, .. } = &lit.shading
                && *previous != scale
            {
                lit.resize_static_mesh(&mut cache, scale, follow.pre_pivot);
            }
            if let Some(skin) = skin
                && let Some(pose) = t.hud.canvas_actors.iter().find(|shown| shown.actor == follow.actor && shown.call == drawn.0).and_then(|shown| shown.pose.as_deref())
                && pose.changed()
            {
                for (&joint, at) in skin.joints.iter().zip(pose.joints()) {
                    if let Ok(mut transform) = t.canvas.joints.get_mut(joint) {
                        transform.set_if_neq(at);
                    }
                }
            }
        }
        t.hud.placed = placed;
    }

    fn prepare_canvas_actor(&mut self, call: ModelDraw, t: &mut HudParams) -> Option<usize> {
        let existing = t.hud.canvas_actors.iter().position(|shown| (shown.actor, shown.call) == call.key);
        let change = match (existing, t.play.world()?.canvas_draw(call.key)) {
            (Some(at), Some(draw)) => t.hud.canvas_actors[at].change(draw, call.scale, &mut t.assets.actor_materials),
            _ => CanvasChange::Replace,
        };
        if change != CanvasChange::Keep {
            let result = self.spawn_canvas_actor(call, t);
            if result.is_ready() || change == CanvasChange::Replace {
                let ready = matches!(result, Poll::Ready(Some(_)));
                if let Some(old) = replace_canvas_call(&mut t.hud.canvas_actors, existing, result) {
                    t.commands.entity(old).despawn();
                }
                return ready.then(|| t.hud.canvas_actors.len() - 1);
            }
        }
        let at = existing?;
        let world = t.play.world()?;
        let draw = world.canvas_draw(call.key)?;
        let shown = &mut t.hud.canvas_actors[at];
        if let Some(pose) = &mut shown.pose {
            pose.sample(&world.shown, call.key, draw);
        }
        if let Some(vertex) = &mut shown.vertex {
            vertex.show(&mut t.assets.meshes, Some(draw.pose.as_deref()));
        }
        Some(at)
    }

    fn spawn_canvas_actor(&mut self, placement: ModelDraw, t: &mut HudParams) -> Poll<Option<CanvasActor>> {
        let ModelDraw { key: (actor, call), scale, slot, .. } = placement;
        let Some(world) = t.play.world() else { return Poll::Ready(None) };
        let Some(draw) = world.canvas_draw((actor, call)) else { return Poll::Ready(None) };
        let Some(model) = draw.model.as_ref() else { return Poll::Ready(None) };
        let mut skins = model.skins.clone();
        let colors = spawned::take_skin_colors(&mut skins);
        let key = if model.static_mesh {
            ModelKey::Static { path: model.path.clone(), skins }
        } else {
            ModelKey::Skeletal { path: model.path.clone(), skins }
        };
        let Some(built) = t.spawned.spawn_models.get(&key) else {
            return self.queue_canvas_model(key, t);
        };
        let mut follow = FollowActor { actor, scale, pre_pivot: draw.pre_pivot, skeletal: None };
        let lighting = ActorLighting { unlit: model.unlit, glow: 0, max_lights: DEFAULT_MAX_LIGHTS };
        let mut pose = None;
        let mut vertex = None;
        let (mut sections, lit, look) = match built {
            Some(SpawnModel::Static { mesh, sections }) => {
                let (sections, lit) = static_actor_sections(&mut t.assets.meshes, mesh, sections, follow, model.unlit);
                (sections, lit, ActorLook::Spawned)
            }
            Some(SpawnModel::Skeletal { mesh, sections, animated }) => {
                let frame = (mesh.scale, mesh.origin, mesh.rot_origin);
                follow.skeletal = Some(frame);
                let mut sections = sections.clone();
                let mut sample = Box::new(CanvasPose::new(animated));
                sample.sample(&world.shown, (actor, call), draw);
                let joints: Arc<[Transform]> = sample.joints().collect();
                for skin in sections.iter_mut().filter_map(|section| section.skin.as_mut()).filter(|skin| skin.bind.len() == joints.len()) {
                    skin.bind = Arc::clone(&joints);
                }
                pose = Some(sample);
                (sections, ActorLit::mesh_points(actor, &mesh.positions, frame, scale, &lighting), ActorLook::Canvas)
            }
            Some(SpawnModel::Vertex(mesh)) => {
                let (sections, handles) = mesh.instance(|mesh| t.assets.meshes.add(mesh));
                let mut sample = Box::new(VertexMeshItem::new(actor, Arc::clone(mesh), handles));
                sample.show(&mut t.assets.meshes, Some(draw.pose.as_deref()));
                vertex = Some(sample);
                let frame = mesh.mesh_frame();
                follow.skeletal = Some(frame);
                (sections, ActorLit::mesh_points(actor, &mesh.mesh.positions, frame, scale, &lighting), ActorLook::Canvas)
            }
            None => {
                bevy::log::warn_once!("HUD actor {actor:?}: mesh {} not built", model.path);
                return Poll::Ready(None);
            }
        };
        if !colors.is_empty() {
            for section in &mut sections {
                section.bind_skin_color(actor, Some(call));
            }
        }
        t.assets.actor_materials.set_skin_colors(actor, Some(call), colors);
        let placed = placement.transform(&follow);
        let entity = t.commands.spawn((MapScoped, Transform::from_translation(world.origin()), Visibility::default())).id();
        let light = draw.light_frame();
        spawn_actor_sections(&mut t.commands, entity, sections, placed, (actor, follow), (&mut t.assets.actor_materials, look), lit, (OverlaySlot(Some(slot)), CanvasDrawn(call), light));
        Poll::Ready(Some(CanvasActor {
            actor, call, entity, root: draw.root, slot: Some(slot), model: Arc::clone(model), pose, vertex, pre_pivot: follow.pre_pivot, mirrored: crate::actors::mirrored_scale(scale),
        }))
    }
}

fn replace_canvas_call(shown: &mut Vec<CanvasActor>, existing: Option<usize>, result: Poll<Option<CanvasActor>>) -> Option<Entity> {
    let Poll::Ready(next) = result else { return None };
    let old = existing.map(|at| shown.swap_remove(at).entity);
    if let Some(next) = next {
        shown.push(next);
    }
    old
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/map/hud/canvas_actors.rs"]
mod tests;
