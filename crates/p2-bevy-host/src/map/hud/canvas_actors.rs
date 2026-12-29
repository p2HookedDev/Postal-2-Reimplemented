use crate::map::*;
use crate::map::spawned::{ModelKey, SpawnModel};
use bevy::camera::visibility::RenderLayers;
use bevy::ecs::prelude::Component;
use bevy::mesh::Mesh3d;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::pbr::wireframe::Wireframe;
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

fn show_wire_copies(calls: &[(ObjectId, usize, usize, &CanvasItem)], t: &mut HudParams) {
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
    animated: ResMut<'w, Animated>,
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

impl Session {
    pub(in crate::map) fn show_hud_actors(&mut self, items: &[CanvasItem], t: &mut HudParams) {
        let calls = items.iter().filter(|item| matches!(item, CanvasItem::Actor { .. }));
        let drawn: Vec<(&CanvasItem, usize)> = calls.zip(p2_unreal::call_slots(items)).filter(|&(_, slot)| slot < OVERLAY_LAYERS.len()).collect();
        let mut plans = p2_unreal::slot_plans(items);
        plans.truncate(OVERLAY_LAYERS.len());
        t.hud_view.overlays = plans;
        let world = t.play.world().filter(|world| world.hud_view().is_some_and(|view| !view.behind && !view.cutscene));
        let level = t.settings.as_deref().map_or(0, |settings| settings.modern_level(p2_host::settings::ModernLevel::HitReactions));
        let dt = world.map_or(0.0, |world| world.game_seconds(t.play.canvas().frame_seconds));
        t.hud.motion.step(dt, level, world.and_then(PlayWorld::weapon_shot), |weapon| {
            world.is_some() && drawn.iter().any(|(item, _)| matches!(item, CanvasItem::Actor { actor, .. } if *actor == weapon))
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

    pub(in crate::map) fn show_canvas_actors(&mut self, drawn: &[(&CanvasItem, usize)], t: &mut HudParams) {
        let Some(world) = t.play.world() else { return };
        t.hud.canvas_actors.retain(|shown| {
            let keep = !world.is_gone(shown.actor);
            if !keep {
                t.animated.0.retain(|item| item.actor != Some(shown.actor));
                t.commands.entity(shown.entity).despawn();
            }
            keep
        });
        let calls: Vec<(ObjectId, usize, usize, &CanvasItem)> = drawn
            .iter()
            .enumerate()
            .filter_map(|(at, &(item, slot))| match *item {
                CanvasItem::Actor { actor, .. } => {
                    let before = drawn[..at].iter().filter(|(other, _)| matches!(other, CanvasItem::Actor { actor: a, .. } if *a == actor)).count();
                    Some((actor, before, slot, item))
                }
                _ => None,
            })
            .collect();
        let call_of = |actor: ObjectId, call: usize| calls.iter().find(|&&(a, n, ..)| a == actor && n == call);
        for &(actor, call, slot, item) in &calls {
            let existing = t.hud.canvas_actors.iter().position(|shown| shown.actor == actor && shown.call == call);
            if existing.is_some_and(|at| !t.hud.canvas_actors[at].restyled) {
                continue;
            }
            let result = self.spawn_canvas_actor(actor, call, slot, item, t);
            if let Some(old) = replace_canvas_call(&mut t.hud.canvas_actors, existing, actor, call, slot, result) {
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
        for (follow, drawn, mut transform) in &mut t.canvas.canvas_models {
            let Some(&(_, _, _, item @ &CanvasItem::Actor { location, rotation, scale, .. })) = call_of(follow.actor, drawn.0) else { continue };
            let placed = seen_from_call(seen_from_view(t.play.world(), item, &t.hud.motion), FollowActor { scale, ..*follow }.transform(location, rotation));
            if *transform != placed {
                *transform = placed;
            }
        }
        show_wire_copies(&calls, t);
        let Some(world) = t.play.world() else { return };
        let moves: FxHashMap<ObjectId, Mat4> = t.canvas.canvas_models.iter()
            .filter(|(_, drawn, _)| drawn.0 == 0)
            .filter_map(|(follow, _, _)| {
                let Some(&(_, _, _, item @ &CanvasItem::Actor { location, rotation, scale, .. })) = call_of(follow.actor, 0) else { return None };
                let (stands, turned) = world.tick_place(follow.actor)?;
                let left = follow.mesh_matrix(stands, turned)?;
                let drawn = FollowActor { scale, ..*follow }.mesh_matrix(location, rotation)?;
                Some((follow.actor, seen_from_view(Some(world), item, &t.hud.motion).map_or(drawn, |view| view * drawn) * left.inverse()))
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

    pub(in crate::map) fn spawn_canvas_actor(&mut self, actor: ObjectId, call: usize, slot: usize, item: &CanvasItem, t: &mut HudParams) -> std::task::Poll<Option<Entity>> {
        let view = seen_from_view(t.play.world(), item, &t.hud.motion);
        let placed = |follow: FollowActor| match *item {
            CanvasItem::Actor { location, rotation, scale, .. } => seen_from_call(view, FollowActor { scale, ..follow }.transform(location, rotation)),
            _ => Transform::default(),
        };
        if let Some((a, origin)) = t.play.world().and_then(|world| world.canvas_static(actor).map(|a| (a.clone(), world.origin()))) {
            return self.spawn_canvas_static(&a, origin, call, slot, placed, t);
        }
        let Some((path, skins, follow, origin)) =
            t.play.world().and_then(|world| world.canvas_mesh(actor).map(|mesh| (mesh.path.clone(), mesh.skins.clone(), mesh.follow, world.origin())))
        else {
            bevy::log::warn_once!("HUD actor {actor:?}: no mesh read for it");
            return std::task::Poll::Ready(None);
        };
        let key = ModelKey::Skeletal { path: path.clone(), skins };
        let Some(model) = t.spawned.spawn_models.get(&key) else {
            return self.queue_canvas_model(key, t);
        };
        let Some(SpawnModel::Skeletal { mesh, sections, animated }) = model else {
            bevy::log::warn_once!("HUD actor {actor:?}: skeletal mesh {path} not built");
            return std::task::Poll::Ready(None);
        };
        let (mesh, mut sections) = (Arc::clone(mesh), sections.clone());
        bevy::log::info!("HUD actor {actor:?}: {path}, {} sections, overlay slot {slot}", sections.len());
        let follow = FollowActor { skeletal: Some((mesh.scale, mesh.origin, mesh.rot_origin)), ..follow };
        if let Some(mut item) = animated.clone() {
            item.actor = Some(actor);
            if let Some(joints) = t.play.world().and_then(|world| crate::animation::first_joints(&mut item, world)) {
                for skin in sections.iter_mut().filter_map(|section| section.skin.as_mut()).filter(|skin| skin.bind.len() == joints.len()) {
                    skin.bind = Arc::clone(&joints);
                }
            }
            t.animated.0.push(item);
        }
        let parent = t.commands.spawn((MapScoped, Transform::from_translation(origin), Visibility::default())).id();
        let lighting = ActorLighting { unlit: false, glow: 0, max_lights: DEFAULT_MAX_LIGHTS };
        let lit = ActorLit::mesh_points(actor, &mesh.positions, (mesh.scale, mesh.origin, mesh.rot_origin), follow.scale, &lighting);
        spawn_actor_sections(&mut t.commands, parent, sections, placed(follow), (follow.actor, follow), (&mut t.assets.actor_materials, ActorLook::Canvas), lit, (OverlaySlot(Some(slot)), CanvasDrawn(call)));
        std::task::Poll::Ready(Some(parent))
    }
}

fn replace_canvas_call(
    shown: &mut Vec<CanvasActor>, existing: Option<usize>, actor: ObjectId, call: usize, slot: usize, result: std::task::Poll<Option<Entity>>,
) -> Option<Entity> {
    let std::task::Poll::Ready(entity) = result else { return None };
    let old = existing.map(|at| shown.swap_remove(at).entity);
    if let Some(entity) = entity {
        shown.push(CanvasActor { actor, call, entity, slot: Some(slot), restyled: false });
    }
    old
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_model_keeps_the_old_call_until_ready_or_failed() {
        use std::task::Poll::{Pending, Ready};
        let actor = ObjectId::from_index(1);
        let mut world = bevy::prelude::World::new();
        let [first, second, replacement] = std::array::from_fn(|_| world.spawn_empty().id());
        let mut shown = vec![
            CanvasActor { actor, call: 0, entity: first, slot: Some(0), restyled: true },
            CanvasActor { actor, call: 1, entity: second, slot: Some(1), restyled: true },
        ];
        assert_eq!(replace_canvas_call(&mut shown, Some(1), actor, 1, 2, Pending), None);
        assert!(shown[1].restyled && shown[1].entity == second);
        assert_eq!(replace_canvas_call(&mut shown, Some(1), actor, 1, 2, Ready(Some(replacement))), Some(second));
        assert!(!shown[1].restyled && shown[1].entity == replacement && shown[1].slot == Some(2));
        assert_eq!(replace_canvas_call(&mut shown, Some(0), actor, 0, 0, Ready(None)), Some(first));
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].entity, replacement);
    }

    #[test]
    fn a_wireframe_call_shows_only_the_edges_and_a_plain_call_only_the_fill() {
        let (slot, moved) = (OverlaySlot(Some(0)), OverlaySlot(Some(1)));
        assert_eq!(wire_changes(true, (Visibility::Inherited, slot), true, slot), (None, None));
        assert_eq!(wire_changes(true, (Visibility::Hidden, slot), false, slot), (Some(Visibility::Inherited), Some(Fill::Hide)));
        assert_eq!(wire_changes(true, (Visibility::Inherited, slot), true, moved), (Some(Visibility::Inherited), Some(Fill::Hide)));
        assert_eq!(wire_changes(false, (Visibility::Inherited, slot), true, slot), (Some(Visibility::Hidden), Some(Fill::Show)));
        assert_eq!(wire_changes(false, (Visibility::Hidden, slot), false, slot), (None, None));
        assert_eq!(wire_changes(false, (Visibility::Hidden, slot), false, moved), (Some(Visibility::Hidden), None));
    }
}
