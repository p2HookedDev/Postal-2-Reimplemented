use crate::map::*;
use crate::map::spawned::{ModelKey, SpawnModel, static_actor_sections, static_model_key};
use crate::animation::CanvasPose;
use crate::play::CanvasDraw;
use bevy::ecs::change_detection::DetectChangesMut;
use std::task::Poll;
use bevy::camera::visibility::RenderLayers;
use bevy::ecs::prelude::Component;
use bevy::mesh::Mesh3d;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::pbr::wireframe::Wireframe;
use p2_bevy_assets::AXIS_SWAP;
use p2_render::hud::world_lines::{WorldLine, WorldLines};
use p2_render::world::frame_facts::HudView;
use p2_render::world::view::{PortalView, PortalViews};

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

fn show_wire_copies(calls: &[Draw<'_>], t: &mut HudParams) {
    for (entity, follow, drawn, mesh, skin, layers, copy) in &t.wired {
        let Some(&(_, _, slot, &CanvasItem::Actor { wireframe, .. })) = calls.iter().find(|&&(a, n, ..)| a == follow.actor && n == drawn.0) else { continue };
        let shown = OverlaySlot(Some(slot));
        let Some(&WireCopy(wire)) = copy else {
            if wireframe {
                let mut spawned = t.commands.spawn((mesh.clone(), Transform::IDENTITY, Visibility::Inherited, Wireframe, WireOnly, shown, ChildOf(entity)));
                if let Some(skin) = skin {
                    spawned.insert(skin.clone());
                }
                let wire = spawned.id();
                t.commands.entity(entity).try_insert((WireCopy(wire), RenderLayers::none()));
            }
            continue;
        };
        let Ok((&visibility, &at)) = t.wire_copies.get(wire) else { continue };
        let (copy, fill) = wire_changes(wireframe, (visibility, at), *layers == RenderLayers::none(), shown);
        if let Some(visibility) = copy {
            t.commands.entity(wire).try_insert((visibility, shown));
        }
        match fill {
            Some(Fill::Hide) => {
                t.commands.entity(entity).try_insert(RenderLayers::none());
            }
            Some(Fill::Show) => {
                t.commands.entity(entity).try_insert(shown);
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
    portals: Option<ResMut<'w, PortalViews>>,
    world_lines: Option<ResMut<'w, WorldLines>>,
    canvas: CanvasModels<'w, 's>,
    wired: Query<
        'w,
        's,
        (Entity, &'static FollowActor, &'static CanvasDrawn, &'static Mesh3d, Option<&'static SkinnedMesh>, &'static RenderLayers, Option<&'static WireCopy>),
    >,
    wire_copies: Query<'w, 's, (&'static Visibility, &'static OverlaySlot), (With<WireOnly>, Without<FollowActor>)>,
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

fn attachment_move(tick: Mat4, drawn: Mat4, view: Option<Mat4>) -> Option<Mat4> {
    if tick.determinant() == 0.0 || drawn.determinant() == 0.0 {
        return None;
    }
    let drawn = view.map_or(drawn, |view| AXIS_SWAP * view * AXIS_SWAP * drawn);
    Some(drawn * tick.inverse())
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

impl CanvasActor {
    fn matches(&self, draw: &CanvasDraw, scale: p2_math::Vector) -> bool {
        draw.model.as_ref().is_some_and(|model| Arc::ptr_eq(model, &self.model) || model == &self.model)
            && self.pre_pivot == draw.pre_pivot
            && (!self.model.static_mesh || self.mirrored == crate::actors::mirrored_scale(scale))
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
                t.commands.entity(shown.entity).despawn();
            }
            keep
        });
        let call_of = |actor: ObjectId, call: usize| calls.iter().find(|&&(a, n, ..)| a == actor && n == call);
        for &(actor, call, slot, item) in calls {
            let CanvasItem::Actor { scale, .. } = *item else { continue };
            let existing = t.hud.canvas_actors.iter().position(|shown| shown.actor == actor && shown.call == call);
            if let Some(at) = existing
                && let Some(world) = t.play.world()
                && let Some(draw) = world.canvas_draw((actor, call))
                && t.hud.canvas_actors[at].matches(draw, scale)
            {
                let shown = &mut t.hud.canvas_actors[at];
                if let Some(pose) = &mut shown.pose {
                    pose.sample(&world.shown, (actor, call), draw);
                }
                if let Some(vertex) = &mut shown.vertex {
                    vertex.show(&mut t.assets.meshes, Some(draw.pose.as_deref()));
                }
                continue;
            }
            let result = self.spawn_canvas_actor((actor, call, slot, item), t);
            if let Some(old) = replace_canvas_call(&mut t.hud.canvas_actors, existing, result) {
                t.commands.entity(old).despawn();
            }
        }
        for CanvasActor { actor, call, entity, slot, .. } in &mut t.hud.canvas_actors {
            let now = call_of(*actor, *call).map(|&(_, _, slot, _)| slot);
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
            let Some(&(_, _, _, item @ &CanvasItem::Actor { location, rotation, scale, .. })) = call_of(follow.actor, drawn.0) else { continue };
            let placed = seen_from_call(seen_from_view(t.play.world(), item, &t.hud.motion), FollowActor { scale, ..*follow }.transform(location, rotation));
            transform.set_if_neq(placed);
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
        show_wire_copies(calls, t);
        let Some(world) = t.play.world() else { return };
        let moves: FxHashMap<ObjectId, Mat4> = t.canvas.canvas_models.iter()
            .filter(|(_, drawn, ..)| drawn.0 == 0)
            .filter_map(|(follow, ..)| {
                let Some(&(_, _, _, item @ &CanvasItem::Actor { location, rotation, scale, .. })) = call_of(follow.actor, 0) else { return None };
                let (stands, turned) = world.tick_place(follow.actor)?;
                let left = follow.mesh_matrix(stands, turned)?;
                let drawn = FollowActor { scale, ..*follow }.mesh_matrix(location, rotation)?;
                let view = seen_from_view(Some(world), item, &t.hud.motion);
                Some((follow.actor, attachment_move(left, drawn, view)?))
            })
            .collect();
        for (entity, follow, mut transform, mut shown, at) in &mut t.canvas.attached {
            let on_overlay = at.is_some_and(|at| at.0.is_some());
            if !on_overlay && !world.attached(follow.actor) {
                continue;
            }
            let Some(actor) = world.actor(follow.actor) else { continue };
            let base = actor.attachment.as_ref().and_then(|attachment| t.hud.canvas_actors.iter().find(|drawn| drawn.actor == attachment.base && drawn.call == 0));
            let Some(base) = base else {
                if on_overlay {
                    t.commands.entity(entity).try_insert(OverlaySlot(None));
                }
                continue;
            };
            let visibility = if base.slot.is_none() || actor.hidden() { Visibility::Hidden } else { Visibility::Inherited };
            if *shown != visibility {
                *shown = visibility;
            }
            let Some(slot) = base.slot else { continue };
            let wanted = OverlaySlot(Some(slot));
            if at != Some(&wanted) {
                t.commands.entity(entity).try_insert(wanted);
            }
            if let (Some(&moved), Some(frame)) = (moves.get(&base.actor), world.shown.places.bone_frame(follow.actor)) {
                let placed = crate::animation::attached_transform(follow, moved * frame.matrix());
                if *transform != placed {
                    *transform = placed;
                }
            }
        }
    }

    fn spawn_canvas_actor(&mut self, (actor, call, slot, item): Draw<'_>, t: &mut HudParams) -> Poll<Option<CanvasActor>> {
        let CanvasItem::Actor { location, rotation, scale, .. } = *item else { return Poll::Ready(None) };
        let Some(world) = t.play.world() else { return Poll::Ready(None) };
        let Some(draw) = world.canvas_draw((actor, call)) else { return Poll::Ready(None) };
        let Some(model) = draw.model.as_ref() else { return Poll::Ready(None) };
        let key = if model.static_mesh {
            static_model_key(&model.path, &model.skins)
        } else {
            ModelKey::Skeletal { path: model.path.clone(), skins: model.skins.clone() }
        };
        let Some(built) = t.spawned.spawn_models.get(&key) else {
            return self.queue_canvas_model(key, t);
        };
        let mut follow = FollowActor { actor, scale, pre_pivot: draw.pre_pivot, skeletal: None };
        let lighting = ActorLighting { unlit: model.unlit, glow: 0, max_lights: DEFAULT_MAX_LIGHTS };
        let mut pose = None;
        let mut vertex = None;
        let (sections, lit, look) = match built {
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
        let placed = seen_from_call(seen_from_view(Some(world), item, &t.hud.motion), follow.transform(location, rotation));
        let entity = t.commands.spawn((MapScoped, Transform::from_translation(world.origin()), Visibility::default())).id();
        let light = p2_render::lighting::actor_light::ActorFrame { place: Some(draw.place), base: None };
        spawn_actor_sections(&mut t.commands, entity, sections, placed, (actor, follow), (&mut t.assets.actor_materials, look), lit, (OverlaySlot(Some(slot)), CanvasDrawn(call), light));
        Poll::Ready(Some(CanvasActor {
            actor, call, entity, slot: Some(slot), model: Arc::clone(model), pose, vertex, pre_pivot: follow.pre_pivot, mirrored: crate::actors::mirrored_scale(scale),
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
