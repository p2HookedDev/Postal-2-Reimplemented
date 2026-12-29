use super::*;
use crate::play::{ActorSnapshot, CanvasDraws, PlaySystems};
use bevy::app::{App, PostUpdate};
use bevy::asset::AssetId;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::world::EntityRef;
use bevy::pbr::MeshMaterial3d;
use bevy::transform::components::GlobalTransform;
use p2_assets::Blending;
use p2_render::effects::particle_material::{ParticleMaterial, SpriteSource};
use p2_render::effects::sprites::SpriteLook;
use p2_render::world::view::FIRST_OVERLAY_LAYER;
use p2_unreal::{ERenderStyle, PlayerView};

type View = (Vector, Rotator);

const ICON: ObjectId = ObjectId::from_index(3);
const FIRST: &str = "Icons.First";
const SECOND: &str = "Icons.Second";
const LATE: &str = "Icons.Late";
const SAME_IMAGE: &str = "Icons.FirstMasked";
const TEXELS: f32 = 64.0;
const SCALE: Vector = Vector::new(2.0, 3.0, 7.0);
const SIZE: Vec3 = Vec3::new(128.0, 192.0, 1.0);
const ORIGIN: Vec3 = Vec3::new(1000.0, 200.0, -3000.0);
const HELD: View = (Vector::new(4.0, 2.0, 1.0), Rotator::new(1200, 31000, 400));
const OTHER: View = (Vector::new(-60.0, 35.0, 12.0), Rotator::new(-900, 14000, -350));
const PLAIN: Icon = Icon { at: Vector::new(40.0, 5.0, -3.0), view: HELD, clear_z: false, texture: FIRST, style: ERenderStyle::Translucent };

struct Icon {
    at: Vector,
    view: View,
    clear_z: bool,
    texture: &'static str,
    style: ERenderStyle,
}

impl Icon {
    fn item(&self) -> CanvasItem {
        CanvasItem::Actor {
            actor: ICON, wireframe: false, clear_z: self.clear_z, fov: 90.0,
            location: self.at, rotation: TURNED, scale: SCALE, view: Some(self.view),
        }
    }

    fn effect(&self) -> CanvasEffect {
        CanvasEffect::Sprite { texture: self.texture.into(), style: Some(self.style) }
    }
}

fn camera((location, rotation): View) -> Transform {
    let eye = SceneView::look_from(location, rotation, Vec3::ZERO);
    Transform::from_translation(eye.position).with_rotation(eye.rotation)
}

fn displayed(point: Vector, view: View) -> Vec3 {
    let drawn = camera(view);
    let before_eye = drawn.rotation.inverse() * (Vec3::from(to_bevy(point)) - drawn.translation);
    camera(HELD).transform_point(before_eye) + ORIGIN
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shown {
    call: usize,
    entity: Entity,
    slot: usize,
    at: Transform,
    mesh: AssetId<Mesh>,
    material: AssetId<ParticleMaterial>,
}

impl Shown {
    fn assert_at(&self, point: Vector, view: View) {
        let expected = displayed(point, view);
        assert!(self.at.translation.abs_diff_eq(expected, 0.01), "{} instead of {expected}", self.at.translation);
        assert_eq!((self.at.rotation, self.at.scale), (camera(HELD).rotation, SIZE));
    }
}

struct SpriteHost(App);

impl SpriteHost {
    fn new() -> Self {
        let mut app = load::tests::host();
        app.add_systems(PostUpdate, present_canvas_actors.in_set(PlaySystems::Present));
        app.update();
        let mut host = Self(app);
        host.texture(FIRST, None);
        host.texture(SECOND, Some(Blending::Masked));
        let loader = Arc::new(Loader::new(&std::env::temp_dir(), &[]).unwrap());
        let mut play = PlayWorld::new(Vm::new(Arc::clone(&loader)), loader, -ORIGIN, None, PathBuf::new());
        let (location, rotation) = HELD;
        play.set_hud_view(PlayerView { actor: None, location, rotation, behind: false, interpolating: false, cutscene: false, bob_time: 0.0 });
        let held = camera(HELD);
        let world = host.world();
        world.resource_mut::<Play>().set(Some(play));
        world.insert_resource(OverlayLook(Some(held.with_translation(held.translation + ORIGIN))));
        host
    }

    fn world(&mut self) -> &mut World {
        self.0.world_mut()
    }

    fn texture(&mut self, path: &str, blending: Option<Blending>) {
        let world = self.world();
        let image = world.resource_mut::<Assets<Image>>().add(Image::default());
        world.resource_mut::<SpawnedActors>().actor_textures.insert(path.into(), Some(ActorTexture { image, texels: TEXELS, source: SpriteSource::Texture(blending) }));
    }

    fn draw(&mut self, icons: &[Icon]) -> Vec<Shown> {
        let draws = icons.iter().enumerate().map(|(call, icon)| ((ICON, call), flash_draw(None, Some(icon.effect())))).collect();
        self.show(icons.iter().map(Icon::item).collect(), draws)
    }

    fn show(&mut self, items: Vec<CanvasItem>, draws: CanvasDraws) -> Vec<Shown> {
        self.world().resource_mut::<Play>().world_mut().unwrap().show_canvas(items, draws);
        self.present()
    }

    fn present(&mut self) -> Vec<Shown> {
        let world = self.world();
        world.run_schedule(PostUpdate);
        type Drawn<'a> = (
            Entity, &'a CanvasDrawn, &'a OverlaySlot, &'a RenderLayers, &'a Transform, &'a GlobalTransform, &'a Visibility,
            &'a SpriteLook, &'a Mesh3d, &'a MeshMaterial3d<ParticleMaterial>, Option<&'a FollowActor>,
        );
        let mut shown = Vec::new();
        for (entity, drawn, slot, layers, at, global, visibility, look, mesh, material, follow) in world.query::<Drawn>().iter(world) {
            assert!(follow.is_none(), "the world camera would turn it");
            assert_eq!(global.translation(), at.translation, "placed too late for this frame");
            if visibility == Visibility::Hidden {
                continue;
            }
            let slot = slot.0.unwrap();
            assert_eq!(*layers, RenderLayers::layer(FIRST_OVERLAY_LAYER + slot));
            assert_eq!(world.resource::<Assets<ParticleMaterial>>().get(&material.0).unwrap().texture, look.image);
            shown.push(Shown { call: drawn.0, entity, slot, at: *at, mesh: mesh.0.id(), material: material.0.id() });
        }
        shown.sort_unstable_by_key(|sprite| sprite.call);
        shown
    }

    fn assert_look(&mut self, sprite: Shown, icon: &Icon) {
        let world = self.world();
        let ActorTexture { image, texels, source } = world.resource::<SpawnedActors>().actor_textures[icon.texture].clone().unwrap();
        let look = SpriteLook { image, source, style: Some(icon.style), texels };
        assert!(world.get::<SpriteLook>(sprite.entity) == Some(&look), "another look than {}", icon.texture);
        let expected = world.spawn(look).id();
        assert_eq!(world.get::<MeshMaterial3d<ParticleMaterial>>(expected).unwrap().0.id(), sprite.material);
        world.despawn(expected);
    }

    fn assert_draws(&mut self, shown: &[Shown], icons: &[Icon], calls: &[usize]) {
        assert_eq!(shown.iter().map(|sprite| sprite.call).collect::<Vec<_>>(), calls);
        for &sprite in shown {
            let icon = &icons[sprite.call];
            sprite.assert_at(icon.at, icon.view);
            self.assert_look(sprite, icon);
        }
    }

    fn written(&self, sprite: Shown) -> [Tick; 5] {
        fn tick<T: Component>(sprite: EntityRef) -> Tick {
            sprite.get_ref::<T>().unwrap().last_changed()
        }
        let sprite = self.0.world().entity(sprite.entity);
        [
            tick::<SpriteLook>(sprite), tick::<Transform>(sprite), tick::<MeshMaterial3d<ParticleMaterial>>(sprite),
            tick::<OverlaySlot>(sprite), tick::<Visibility>(sprite),
        ]
    }

    fn held_sprites(&self) -> usize {
        self.0.world().resource::<Hud>().sprites.len()
    }

    fn exists(&self, sprite: Shown) -> bool {
        self.0.world().get_entity(sprite.entity).is_ok()
    }
}

#[test]
fn a_canvas_sprite_stands_where_its_own_camera_saw_it_and_faces_the_held_one() {
    let mut host = SpriteHost::new();
    let follow = FollowActor { actor: ICON, scale: SCALE, pre_pivot: Vector::ZERO, skeletal: None };
    let look = SpriteLook { image: Handle::default(), source: SpriteSource::Texture(None), style: None, texels: TEXELS };
    let in_world = Transform::from_xyz(1.0, 2.0, 3.0);
    let live = host.world().spawn((look, follow, in_world, Visibility::Hidden)).id();
    for view in [OTHER, HELD] {
        let [sprite] = host.draw(&[Icon { view, ..PLAIN }])[..] else { panic!("one sprite") };
        sprite.assert_at(PLAIN.at, view);
    }
    let world = host.world();
    assert_eq!(world.get::<Transform>(live), Some(&in_world));
    assert_eq!(world.get::<Visibility>(live), Some(&Visibility::Hidden));

    let turned = Quat::from_rotation_y(0.7);
    world.insert_resource(OverlayLook(None));
    let mut views = world.query::<&mut SceneView>();
    assert_ne!(views.iter(world).count(), 0);
    for mut view in views.iter_mut(world) {
        view.rotation = turned;
    }
    assert_eq!(host.present()[0].at.rotation, turned, "without a held camera");
}

#[test]
fn repeated_sprites_keep_their_entities_when_the_depth_slots_split() {
    let mut host = SpriteHost::new();
    let away = Icon { at: Vector::new(-20.0, 8.0, 6.0), view: OTHER, ..PLAIN };
    let split = [PLAIN, Icon { clear_z: true, ..away }];
    let grouped = host.draw(&[PLAIN, away]);
    let kept = |host: &SpriteHost| [0, 1].map(|call: usize| host.written(grouped[call])[..3].to_vec());
    let spawned = kept(&host);
    assert_ne!(grouped[0].entity, grouped[1].entity);
    assert_eq!((grouped[0].mesh, grouped[0].material), (grouped[1].mesh, grouped[1].material));
    for (icons, slots) in [(None, [0, 0]), (Some(&split), [0, 1]), (None, [0, 1])] {
        let shown = match icons {
            Some(icons) => host.draw(icons),
            None => host.present(),
        };
        assert_eq!(shown.iter().map(|sprite| sprite.slot).collect::<Vec<_>>(), slots);
        assert_eq!([shown[0].entity, shown[1].entity], [grouped[0].entity, grouped[1].entity]);
        shown[0].assert_at(PLAIN.at, HELD);
        shown[1].assert_at(split[1].at, OTHER);
        assert_eq!(kept(&host), spawned, "an unchanged look or place was written again");
    }
    let alone = host.draw(&[PLAIN]);
    assert_eq!(alone, grouped[..1]);
    assert!(!host.exists(grouped[1]));
}

#[test]
fn a_new_texture_blend_size_or_style_changes_the_look_of_the_same_sprite() {
    let mut host = SpriteHost::new();
    let mut spawned = host.world().resource_mut::<SpawnedActors>();
    let first = spawned.actor_textures[FIRST].clone().unwrap();
    let same_image = ActorTexture { texels: TEXELS / 2.0, source: SpriteSource::Texture(Some(Blending::Masked)), ..first };
    spawned.actor_textures.insert(SAME_IMAGE.into(), Some(same_image));
    let mut looks: Vec<Shown> = Vec::new();
    for (texture, style, texels) in [
        (FIRST, ERenderStyle::Translucent, TEXELS),
        (SAME_IMAGE, ERenderStyle::Translucent, TEXELS / 2.0),
        (FIRST, ERenderStyle::Translucent, TEXELS),
        (SECOND, ERenderStyle::Translucent, TEXELS),
        (FIRST, ERenderStyle::Modulated, TEXELS),
    ] {
        let icon = Icon { texture, style, ..PLAIN };
        let [sprite] = host.draw(std::slice::from_ref(&icon))[..] else { panic!("one sprite") };
        host.assert_look(sprite, &icon);
        assert_eq!(sprite.at.scale, Vec3::new(texels * SCALE.x, texels * SCALE.y, 1.0));
        looks.push(sprite);
    }
    assert!(looks.iter().all(|sprite| (sprite.entity, sprite.mesh) == (looks[0].entity, looks[0].mesh)));
    assert_eq!(looks[2], looks[0]);
    for changed in [1, 3, 4] {
        assert_ne!(looks[changed].material, looks[0].material);
    }
}

#[test]
fn draws_of_one_frame_keep_their_own_looks_when_they_swap_around_a_missing_texture() {
    let mut host = SpriteHost::new();
    let mut icons = [(40.0, FIRST, ERenderStyle::Translucent), (-20.0, LATE, ERenderStyle::Translucent), (9.0, FIRST, ERenderStyle::Modulated)]
        .map(|(x, texture, style)| Icon { at: Vector::new(x, 5.0, -3.0), texture, style, ..PLAIN });
    let waiting = host.draw(&icons);
    host.assert_draws(&waiting, &icons, &[0, 2]);
    let unaffected = host.written(waiting[1]);

    icons.swap(0, 1);
    let swapped = host.draw(&icons);
    host.assert_draws(&swapped, &icons, &[1, 2]);
    let written = [host.written(swapped[0]), unaffected];

    host.texture(LATE, Some(Blending::Masked));
    let ready = host.present();
    host.assert_draws(&ready, &icons, &[0, 1, 2]);
    assert_eq!(ready[0].entity, waiting[0].entity, "the hidden sprite is reused");
    assert_eq!(ready[1..], swapped[..]);
    assert_eq!([host.written(ready[1]), host.written(ready[2])], written);
    let [first, second, third] = [0, 1, 2].map(|call: usize| ready[call].material);
    assert!(first != second && second != third && first != third);

    icons.swap(0, 1);
    let back = host.draw(&icons);
    host.assert_draws(&back, &icons, &[0, 1, 2]);
    assert!(back.iter().zip(&ready).all(|(now, before)| now.entity == before.entity));
    assert_eq!(host.written(back[2]), unaffected);
}

#[test]
fn a_sprite_is_hidden_while_its_texture_is_missing_and_returns_when_it_is_ready() {
    let mut host = SpriteHost::new();
    let late = Icon { texture: LATE, at: Vector::new(9.0, 9.0, 9.0), ..PLAIN };
    assert!(host.draw(std::slice::from_ref(&late)).is_empty());
    assert_eq!(host.held_sprites(), 0);

    let first = host.draw(&[PLAIN]);
    for _ in 0..2 {
        assert!(host.draw(std::slice::from_ref(&late)).is_empty(), "the old picture stayed");
        assert!(host.exists(first[0]));
    }
    host.texture(LATE, None);
    let [ready] = host.present()[..] else { panic!("the held draw has its texture") };
    assert_eq!(ready.entity, first[0].entity);
    assert_ne!(ready.material, first[0].material);
    ready.assert_at(late.at, HELD);

    host.world().resource_mut::<SpawnedActors>().actor_textures.insert(SECOND.into(), None);
    assert!(host.draw(&[Icon { texture: SECOND, ..PLAIN }]).is_empty(), "an unreadable texture");
    assert_eq!(host.draw(&[PLAIN]), first);
}

#[test]
fn direct_and_attached_sprites_use_the_call_and_the_drawn_bone() {
    let mut host = SpriteHost::new();
    let weapon = register_model(host.world(), "Weapon");
    for (pin, view) in [(1.0, OTHER), (5.0, HELD)] {
        let mut item = marker(WEAPON, 0);
        if let CanvasItem::Actor { location, rotation, view: drawn, .. } = &mut item {
            (*location, *rotation, *drawn) = ([20.0, 0.0, 0.0].into(), TURNED, Some(view));
        }
        let mut child = child_on(ICON, 1, WEAPON, "b1", 3.0);
        child.scale = SCALE;
        let mut body = sample(&weapon, pin);
        body.children.push(child);
        let draws = [
            ((WEAPON, 0), body),
            ((ICON, 0), flash_draw(None, Some(PLAIN.effect()))),
            ((ICON, 1), flash_draw(Some((WEAPON, 0)), Some(PLAIN.effect()))),
        ];
        let shown = host.show(vec![item, Icon { clear_z: true, ..PLAIN }.item()], draws.into_iter().collect());
        let [direct, attached] = shown[..] else { panic!("{shown:?}") };
        assert_eq!([direct.slot, attached.slot], [1, 0]);
        direct.assert_at(PLAIN.at, HELD);
        attached.assert_at(Vector::new(20.0, pin + 13.0, 0.0), view);
    }
}

#[test]
fn a_sprite_leaves_with_its_draw_type_its_call_its_actor_and_the_level() {
    let mut host = SpriteHost::new();
    let body = register_model(host.world(), "Body");
    let meshes = |host: &SpriteHost| host.0.world().resource::<Hud>().canvas_actors.len();
    for (draw, models) in [(sample(&body, 1.0), 1), (flash_draw(None, ON), 0), (flash_draw(None, None), 0)] {
        let [sprite] = host.draw(&[PLAIN])[..] else { panic!("one sprite") };
        assert_eq!(meshes(&host), 0);
        assert!(host.show(vec![PLAIN.item()], [((ICON, 0), draw)].into_iter().collect()).is_empty());
        assert_eq!((meshes(&host), host.held_sprites(), host.exists(sprite)), (models, 0, false));
    }

    let [sprite] = host.draw(&[PLAIN])[..] else { panic!("one sprite") };
    assert!(host.draw(&[]).is_empty());
    assert!(!host.exists(sprite));

    let [sprite] = host.draw(&[PLAIN])[..] else { panic!("one sprite") };
    let mut gone = ActorSnapshot::kept_at([0.0; 3], None);
    gone.gone = true;
    host.world().resource_mut::<Play>().set(Some(PlayWorld::with_actors([(ICON, gone)])));
    assert!(host.draw(&[]).is_empty());
    assert!(!host.exists(sprite));

    let [sprite] = host.draw(&[PLAIN])[..] else { panic!("one sprite") };
    host.world().run_system_once(|mut session: ResMut<Session>, mut targets: SceneTargets| session.clear(&mut targets)).unwrap();
    assert_eq!((host.held_sprites(), host.exists(sprite)), (0, false));
}
