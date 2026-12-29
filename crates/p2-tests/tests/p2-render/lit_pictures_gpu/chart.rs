use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use bevy::asset::Assets;
use bevy::camera::{Camera3d, Exposure};
use bevy::color::{Color, ColorToPacked, LinearRgba, Mix, Srgba};
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::ecs::entity::Entity;
use bevy::ecs::query::With;
use bevy::ecs::system::{Commands, SystemState};
use bevy::ecs::world::{CommandQueue, World};
use bevy::image::Image;
use bevy::math::{Rect, Vec3};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{Lightmap, MeshMaterial3d, StandardMaterial};
use bevy::prelude::{Mut, Transform, Visibility};
use bevy::render::render_resource::TextureFormat;
use p2_assets::{AlphaOperation, ColorOperation, FrameBufferBlending, MeshSection, StaticMesh};
use p2_bevy_assets::library::{Game, Library};
use p2_render::effects::animated_images::AnimatedImages;
use p2_render::lighting::actor_light::{ActorLightRecord, ActorLitMaterial, HardwareLighting, SkinnedLighting};
use p2_render::world::blended::{BlendedMaterial, OpaqueDecals};
use p2_render::world::level::{MaterialCache, MaterialSwitches, PendingAssets, SectionChunks, SkinMaterial, sections_of_static_mesh, switch_materials, switched_images};
use p2_render::world::lightmapped::{BakedLight, LightmappedMaterial};
use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
use p2_render::world::scene::{MaterialImages, SectionView};
use p2_render::world::view::{ActorLook, ActorMaterialCache, ActorMaterials, AnimatedMaterials, spawn_actor_sections};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

use super::{CONTRAST, DEPTH, HALF, Look, ROUNDING, SIZE, apart, image, quad, scene, seen, settled};

const BGRA8: u8 = 5;
const ALPHA_REF: u8 = 127;
const SOLID: &str = "Panels.Solid";
const TESTED: &str = "Panels.Tested";
const SELF_LIT: &str = "Panels.SelfLit";
const SECOND: &str = "Panels.Second";
const ADD: &str = "Panels.Add";
const VEIL: &str = "Panels.Veil";
const GLOW: &str = "Panels.Glow";
const PLAIN: &str = "Panels.Plain";
const GRADIENT: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
const SAVED: &str = "Panels.Saved";
const CHANGED: &str = "Panels.Changed";
const DECORATION: [u8; 4] = [64, 200, 0, 255];
const NEAR: [f32; 2] = [100.0, 200.0];
const CENTRE: u32 = SIZE / 2 * SIZE + SIZE / 2;

const LOOKS: [Look; 2] = [Look::Retail, Look::Modern];
const ON_CHART: [f32; 4] = [7.0, 3.5, 2.5, 1.0];
const OTHER_CHARTS: [[f32; 4]; 3] = [[0.0; 4], [7.0, 3.5, 2.5, 2.0], [7.0, 3.5, 2.5, 5.0]];

#[derive(Clone, Copy)]
enum Placement {
    Front,
    Mirrored,
    Pair,
}

#[derive(Clone, Copy)]
enum Surface {
    LightMapped { chart: [f32; 4] },
    VertexLit { alpha: [f32; 4] },
    Canvas { alpha: [f32; 4] },
    Attachment { alpha: [f32; 4] },
    Decoration { color: [u8; 4], fade: [f32; 2], placement: Placement },
}

static GAME: LazyLock<PathBuf> = LazyLock::new(|| {
    let mut panels = PackageBuilder::new("Panels");
    let [texture, vertex, combiner, blend, switch] = ["Texture", "VertexColor", "Combiner", "FinalBlend", "MaterialSwitch"].map(|class| panels.class(class, None));
    let shader = panels.class("Shader", None);
    for (class, property, kind) in [
        (shader, "Diffuse", PropertyType::Object),
        (shader, "Opacity", PropertyType::Object),
        (shader, "SelfIllumination", PropertyType::Object),
        (shader, "SelfIlluminationMask", PropertyType::Object),
        (texture, "Format", PropertyType::Byte),
        (switch, "Material", PropertyType::Object),
        (combiner, "Material1", PropertyType::Object),
        (combiner, "Material2", PropertyType::Object),
        (combiner, "Mask", PropertyType::Object),
        (combiner, "CombineOperation", PropertyType::Byte),
        (combiner, "AlphaOperation", PropertyType::Byte),
        (blend, "Material", PropertyType::Object),
        (blend, "FrameBufferBlending", PropertyType::Byte),
        (blend, "AlphaRef", PropertyType::Byte),
        (blend, "AlphaTest", PropertyType::Bool),
        (blend, "ZWrite", PropertyType::Bool),
        (blend, "ZTest", PropertyType::Bool),
    ] {
        panels.property(class, property, kind, 0);
    }
    let [first, second] = [("First", [[60, 80, 140, 255], [60, 140, 60, 255]]), ("Second", [[120, 150, 90, 255], [140, 60, 150, 255]])].map(|(name, bgra)| {
        let bitmap = panels.texture(texture, name, vec![([2, 1], bgra.concat())]);
        panels.default_value(bitmap, "Format", DefaultValue::Byte(BGRA8));
        bitmap
    });
    let fade = panels.object(vertex, "Fade");
    let veil = panels.object(shader, "Veil");
    panels.default_value(veil, "Diffuse", DefaultValue::Object(second));
    panels.default_value(veil, "Opacity", DefaultValue::Object(fade));
    let lamp = panels.object(shader, "SelfLit");
    panels.default_value(lamp, "SelfIllumination", DefaultValue::Object(second));
    let glow = panels.object(shader, "Glow");
    for (field, bitmap) in [("Diffuse", second), ("SelfIllumination", second), ("SelfIlluminationMask", first)] {
        panels.default_value(glow, field, DefaultValue::Object(bitmap));
    }
    let solid = panels.object(combiner, "Solid");
    for (property, value) in [
        ("Material1", DefaultValue::Object(first)),
        ("Material2", DefaultValue::Object(second)),
        ("Mask", DefaultValue::Object(fade)),
        ("CombineOperation", DefaultValue::Byte(ColorOperation::AlphaBlendWithMask as u8)),
        ("AlphaOperation", DefaultValue::Byte(AlphaOperation::Mask as u8)),
    ] {
        panels.default_value(solid, property, value);
    }
    let [_, plain] = [("Tested", solid), ("Plain", second)].map(|(name, material)| {
        let tested = panels.object(blend, name);
        for (property, value) in [
            ("Material", DefaultValue::Object(material)),
            ("FrameBufferBlending", DefaultValue::Byte(FrameBufferBlending::Overwrite.byte())),
            ("AlphaRef", DefaultValue::Byte(ALPHA_REF)),
            ("AlphaTest", DefaultValue::Bool(true)),
            ("ZWrite", DefaultValue::Bool(true)),
            ("ZTest", DefaultValue::Bool(true)),
        ] {
            panels.default_value(tested, property, value);
        }
        tested
    });
    let add = panels.object(blend, "Add");
    panels.default_value(add, "Material", DefaultValue::Object(second));
    panels.default_value(add, "FrameBufferBlending", DefaultValue::Byte(FrameBufferBlending::Translucent.byte()));
    panels.default_value(add, "ZTest", DefaultValue::Bool(true));
    for (name, material) in [("Saved", plain), ("Changed", first)] {
        let saved = panels.object(switch, name);
        panels.default_value(saved, "Material", DefaultValue::Object(material));
    }
    let system = panels.write_to_temp("render-chart/System").expect("the panel package written");
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").expect("the search path written");
    system.parent().map(Path::to_path_buf).expect("the game folder")
});

fn decoration() -> StaticMesh {
    StaticMesh {
        sections: vec![MeshSection { is_strip: false, first_index: 0, min_vertex_index: 0, max_vertex_index: 3, num_triangles: 2, num_primitives: 2 }],
        positions: vec![[-HALF, DEPTH / 2.0, -HALF], [HALF, DEPTH / 2.0, -HALF], [HALF, DEPTH / 2.0, HALF], [-HALF, DEPTH / 2.0, HALF]],
        normals: vec![[0.0, 1.0, 0.0]; 4],
        uvs: vec![vec![[0.25, 0.5]; 4]],
        alphas: [255, 255, 255, 0].map(|a| [0, 0, 0, a]).to_vec(),
        indices: vec![0, 1, 2, 0, 2, 3],
        ..StaticMesh::default()
    }
}

fn section(world: &mut World, game: &mut Game, cache: &MaterialCache, surface: Surface, material: &str) -> SectionView {
    let mut pending = PendingAssets::new(world.resource(), world.resource(), &Assets::default());
    let found = cache.skin_images(game, &mut pending, &SkinMaterial::Path(material.into())).expect("a panel material");
    let view = match surface {
        Surface::Decoration { color, fade, .. } => {
            let sections = sections_of_static_mesh(&decoration(), &mut pending, SectionChunks::Whole, |_, _| Some(found.clone()));
            sections[0].for_decoration(color, fade)
        }
        Surface::LightMapped { chart } => section_mesh(world, [chart; 4], found),
        Surface::VertexLit { alpha } => section_mesh(world, alpha.map(|a| [0.5, 0.5, 0.5, a]), found),
        Surface::Attachment { alpha } | Surface::Canvas { alpha } => section_mesh(world, alpha.map(|a| [1.0, 1.0, 1.0, a]), found),
    };
    world.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
        pending.insert(&mut meshes, &mut world.resource_mut::<Assets<Image>>(), &mut Assets::default(), &mut AnimatedImages::default());
    });
    view
}

fn section_mesh(world: &mut World, colors: [[f32; 4]; 4], material: MaterialImages) -> SectionView {
    let mut faces = face(0.25, 0.0, colors);
    faces.merge(&face(0.75, 0.25, colors)).expect("faces with the same attributes");
    SectionView::textured(world.resource_mut::<Assets<Mesh>>().add(faces), Some(material))
}

fn face(column: f32, behind: f32, colors: [[f32; 4]; 4]) -> Mesh {
    let mut mesh = quad(colors).translated_by(Vec3::NEG_Z * behind);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[column, 0.5]; 4]);
    mesh
}

fn panel(world: &mut World, look: Look, game: &mut Game, material: &str, surface: Surface) -> MaterialSwitches {
    world.init_resource::<AnimatedMaterials>();
    let camera = world.query_filtered::<Entity, With<Camera3d>>().single(world).expect("one camera");
    world.entity_mut(camera).insert(DepthPrepass);

    let backdrop = StandardMaterial { base_color: Color::srgb_u8(200, 60, 40), unlit: true, ..StandardMaterial::default() };
    let backdrop = world.resource_mut::<Assets<StandardMaterial>>().add(backdrop);
    let behind = world.resource_mut::<Assets<Mesh>>().add(face(0.5, 0.5, [[1.0; 4]; 4]));
    world.spawn((Mesh3d(behind), MeshMaterial3d(backdrop), Transform::default(), seen(look)));

    let cache = MaterialCache::default();
    let section = section(world, game, &cache, surface, material);
    let mut switches = MaterialSwitches::default();
    switches.extend(switched_images(game, &cache));
    if let Surface::Decoration { placement, .. } = surface {
        world.init_resource::<ActorMaterialCache>();
        let parent = world.spawn((Transform::default(), Visibility::Inherited)).id();
        let mut state = SystemState::<(Commands, ActorMaterials)>::new(world);
        let (mut commands, mut materials) = state.get_mut(world).expect("section materials");
        let range = section.decoration_range().expect("a decoration has a cull distance");
        let mut place = |transform| {
            spawn_actor_sections(&mut commands, parent, vec![section.clone()], transform, (p2_handoff::ObjectId(0), seen(look)), (&mut materials, ActorLook::Spawned), None, range.clone());
        };
        let front = Transform::from_xyz(0.0, 0.0, DEPTH / 2.0);
        match placement {
            Placement::Front => place(front),
            Placement::Mirrored => place(front.with_scale(Vec3::new(-1.0, 1.0, 1.0))),
            Placement::Pair => {
                place(Transform::from_xyz(-6.0, 0.0, -8.0).with_scale(Vec3::new(0.6, 1.0, 1.2)));
                place(Transform::from_xyz(6.0, 0.0, -17.5).with_scale(Vec3::new(0.6, 1.0, 0.25)));
            }
        }
        state.apply(world);
        if matches!(placement, Placement::Pair) {
            let mut query = world.query::<&MeshMaterial3d<MeshLitMaterial>>();
            let handles = query.iter(world).map(|material| material.id()).collect::<Vec<_>>();
            assert_eq!(handles.len(), 2);
            assert_eq!(handles[0], handles[1]);
        }
        return switches;
    }
    let [r, g, b, a] = section.tint;
    let layers = &section.layers;
    let base = layers.lit(StandardMaterial {
        base_color: Color::linear_rgba(r, g, b, a),
        base_color_texture: section.texture,
        emissive: if section.glow.is_some() { LinearRgba::WHITE } else { LinearRgba::BLACK },
        emissive_texture: section.glow,
        alpha_mode: section.alpha_mode,
        unlit: section.no_scene_lights || matches!(surface, Surface::VertexLit { .. } | Surface::Canvas { .. }),
        lightmap_exposure: 2.0 / Exposure::default().exposure(),
        ..StandardMaterial::default()
    });
    let drawn = (Mesh3d(section.mesh), Transform::default(), seen(look));
    match surface {
        Surface::LightMapped { .. } => {
            let baked = world.resource_mut::<Assets<Image>>().add(image(1, vec![160, 160, 160, 255], TextureFormat::Rgba8UnormSrgb));
            let material = world.resource_mut::<Assets<LightmappedMaterial>>().add(LightmappedMaterial { base, extension: BakedLight::new(layers) });
            let lightmap = Lightmap { image: baked, uv_rect: Rect::new(0.0, 0.0, 1.0, 1.0), bicubic_sampling: false };
            world.spawn((drawn, MeshMaterial3d(material), lightmap));
        }
        Surface::Attachment { .. } => {
            let extension = HardwareLighting { overlay: true, ..Default::default() };
            let material = world.resource_mut::<Assets<ActorLitMaterial>>().add(ActorLitMaterial { base, extension });
            let lighting = SkinnedLighting { ambient: Vec3::splat(0.5), ..Default::default() };
            world.spawn((drawn, MeshMaterial3d(material), ActorLightRecord { lighting, overlay: 1, ..Default::default() }));
        }
        Surface::VertexLit { .. } => {
            let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base, extension: DynamicLit::new(layers) });
            world.spawn((drawn, MeshMaterial3d(material)));
        }
        _ => {
            let material = world.resource_mut::<Assets<BlendedMaterial>>().add(BlendedMaterial { base, extension: OpaqueDecals::new(layers) });
            world.spawn((drawn, MeshMaterial3d(material)));
        }
    }
    switches
}

fn panels<const N: usize>(look: Look, material: &str, surface: Surface, choices: [Option<&str>; N]) -> [Vec<u8>; N] {
    let mut library = Library::new(None);
    let (game, _) = library.open(&GAME, "System/Panels.u").expect("the panel package");
    let (mut app, mut switches) = scene(look, |world, look, _| panel(world, look, game, material, surface));
    choices.map(|choice| {
        if let Some(choice) = choice {
            let world = app.world_mut();
            let mut queue = CommandQueue::default();
            let mut images = world.remove_resource::<Assets<Image>>().expect("panel textures");
            let changes = vec![(material.into(), Some(choice.into()))];
            switch_materials(game, &mut switches, &mut images, &mut Commands::new(&mut queue, world), changes);
            world.insert_resource(images);
            queue.apply(world);
        }
        settled(&mut app, look)
    })
}

fn drawn(look: Look, material: &str, surface: Surface) -> Vec<u8> {
    let [frame] = panels(look, material, surface, [None]);
    frame
}

fn shown(picture: &[u8], pixel: u32) -> [u8; 3] {
    let at = pixel as usize * 4;
    [picture[at], picture[at + 1], picture[at + 2]]
}

fn shows_front_second_bitmap([red, green, _]: [u8; 3]) -> bool {
    green > red.saturating_add(CONTRAST)
}

fn chart_data_never_shows(material: &str) {
    let mut strays = Vec::new();
    for look in LOOKS {
        let expected = drawn(look, material, Surface::LightMapped { chart: ON_CHART });
        let centre = shown(&expected, CENTRE);
        assert!(shows_front_second_bitmap(centre), "{material} {look:?}: chart {ON_CHART:?} drew {centre:?}");
        for chart in OTHER_CHARTS {
            let found = drawn(look, material, Surface::LightMapped { chart });
            let differing = (0..SIZE * SIZE).filter(|&pixel| apart(shown(&found, pixel), shown(&expected, pixel)) > ROUNDING).count();
            if differing > 0 {
                strays.push(format!("{material} {look:?}: chart {chart:?} changes {differing} pixels, the centre from {centre:?} to {:?}", shown(&found, CENTRE)));
            }
        }
    }
    assert!(strays.is_empty(), "{}", strays.join("\n"));
}

#[test]
#[ignore = "needs a GPU"]
fn chart_data_never_reaches_a_light_mapped_combiner() {
    chart_data_never_shows(SOLID);
}

#[test]
#[ignore = "needs a GPU"]
fn chart_data_never_cuts_a_light_mapped_alpha_test() {
    chart_data_never_shows(TESTED);
}

#[test]
#[ignore = "needs a GPU"]
fn mesh_alpha_still_blends_a_vertex_lit_combiner() {
    for look in LOOKS {
        let [none, half, full] = [0.0, 0.5, 1.0].map(|alpha| shown(&drawn(look, SOLID, Surface::VertexLit { alpha: [alpha; 4] }), CENTRE));
        assert!(!shows_front_second_bitmap(none) && shows_front_second_bitmap(full), "{look:?}: {none:?} to {full:?}");
        assert!(none[0] > half[0] && half[0] > full[0], "{look:?}: {none:?}, {half:?}, {full:?}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn mesh_alpha_still_cuts_a_vertex_lit_alpha_test() {
    for look in LOOKS {
        let [cut, kept] = [0.0, 1.0].map(|alpha| shown(&drawn(look, TESTED, Surface::VertexLit { alpha: [alpha; 4] }), CENTRE));
        assert!(apart(cut, [200, 60, 40]) <= ROUNDING, "{look:?}: a cut panel drew {cut:?}");
        assert!(shows_front_second_bitmap(kept), "{look:?}: a kept panel drew {kept:?}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_plain_switch_choice_ignores_the_alpha_kept_for_a_combiner() {
    let mut errors = Vec::new();
    for look in LOOKS {
        let expected = drawn(look, PLAIN, Surface::VertexLit { alpha: [1.0; 4] });
        let centre = shown(&expected, CENTRE);
        assert!(shows_front_second_bitmap(centre), "{look:?}: the plain panel drew {centre:?}");
        for (material, choice) in [(SAVED, None), (CHANGED, Some(PLAIN))] {
            let [frame] = panels(look, material, Surface::VertexLit { alpha: GRADIENT }, [choice]);
            let differing = (0..SIZE * SIZE).filter(|&pixel| apart(shown(&frame, pixel), shown(&expected, pixel)) > ROUNDING).count();
            if differing > 0 {
                errors.push(format!("{material} {look:?}: {differing} pixels differ, the first pixel is {:?} instead of {:?}", shown(&frame, 0), shown(&expected, 0)));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
#[ignore = "needs a GPU"]
fn repeated_switches_change_both_colour_and_depth_on_the_drawn_mesh() {
    for look in LOOKS {
        let surface = Surface::VertexLit { alpha: GRADIENT };
        let choices = [None, Some(TESTED), Some(PLAIN), Some(TESTED)];
        let [plain, cut, restored, repeated] = panels(look, SAVED, surface, choices);
        let solid = drawn(look, PLAIN, Surface::VertexLit { alpha: [1.0; 4] });
        let gradient = drawn(look, TESTED, surface);
        assert!(shows_front_second_bitmap(shown(&solid, CENTRE)));
        let left = shown(&gradient, CENTRE - SIZE / 4);
        let right = shown(&gradient, CENTRE + SIZE / 4);
        assert!(apart(left, [200, 60, 40]) <= ROUNDING && apart(right, left) > CONTRAST, "{look:?}: left {left:?}, right {right:?}");
        let mut mismatches = [0; 4];
        for pixel in 0..SIZE * SIZE {
            let front = shown(&plain, pixel);
            let masked = shown(&cut, pixel);
            mismatches[0] += u32::from(apart(front, shown(&solid, pixel)) > ROUNDING);
            mismatches[1] += u32::from(apart(masked, shown(&gradient, pixel)) > ROUNDING);
            mismatches[2] += u32::from(apart(shown(&restored, pixel), front) > ROUNDING);
            mismatches[3] += u32::from(apart(shown(&repeated, pixel), masked) > ROUNDING);
        }
        assert_eq!(mismatches, [0; 4], "{look:?}: saved, cut, restored and cut again");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_hud_attachment_uses_its_fade_only_for_the_masked_combiner() {
    let mut errors = Vec::new();
    for look in LOOKS {
        for attached in [false, true] {
            let surface = |alpha| if attached { Surface::Attachment { alpha } } else { Surface::Canvas { alpha } };
            let [plain, full] = panels(look, CHANGED, surface([1.0; 4]), [Some(PLAIN), Some(TESTED)]);
            let [held, masked, back] = panels(look, CHANGED, surface(GRADIENT), [Some(PLAIN), Some(TESTED), Some(PLAIN)]);
            let [clear] = panels(look, CHANGED, surface([0.0; 4]), [Some(TESTED)]);
            let behind = shown(&clear, CENTRE);
            assert!(apart(behind, [200, 60, 40]) <= ROUNDING, "{look:?}: the hole drew {behind:?}");
            assert!(apart(shown(&plain, CENTRE), behind) > CONTRAST, "{look:?}: the plain surface is missing");
            let mut wrong = [0; 3];
            for pixel in 0..SIZE * SIZE {
                let front = shown(&plain, pixel);
                assert!(apart(shown(&full, pixel), front) <= ROUNDING, "{look:?} attached={attached}: a full mask should show the same texture at {pixel}");
                wrong[0] += u32::from(apart(shown(&held, pixel), front) > ROUNDING);
                let hole = apart(shown(&masked, pixel), shown(&clear, pixel)) <= ROUNDING;
                wrong[1] += u32::from(hole != (pixel % SIZE < SIZE / 2));
                wrong[2] += u32::from(apart(shown(&back, pixel), front) > ROUNDING);
            }
            if wrong != [0; 3] {
                errors.push(format!("{look:?} attached={attached}: {wrong:?} wrong pixels for plain, masked, plain again"));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
#[ignore = "needs a GPU"]
fn a_decoration_keeps_its_color_through_a_combiner_and_a_self_lit_choice() {
    let mut errors = Vec::new();
    for look in LOOKS {
        let surface = Surface::Decoration { color: DECORATION, fade: NEAR, placement: Placement::Front };
        let plain = shown(&drawn(look, PLAIN, surface), CENTRE);
        let unlit = shown(&drawn(look, PLAIN, Surface::Canvas { alpha: [1.0; 4] }), CENTRE);
        assert!(plain[0] < unlit[0] && plain[1] > unlit[1] && plain[2] == 0, "{look:?}: lit {plain:?}, original {unlit:?}");
        let [saved, combined, bright, back] = panels(look, SAVED, surface, [None, Some(TESTED), Some(SELF_LIT), Some(PLAIN)]);
        for (case, frame, expected) in [
            ("Combiner", drawn(look, TESTED, surface), plain),
            ("masked", drawn(look, VEIL, surface), plain),
            ("self-lit", drawn(look, SELF_LIT, surface), plain),
            ("shared glow", drawn(look, GLOW, surface), plain),
            ("saved", saved, plain),
            ("switched Combiner", combined, plain),
            ("switched self-lit", bright, plain),
            ("plain again", back, plain),
        ] {
            let got = shown(&frame, CENTRE);
            if apart(got, expected) > ROUNDING {
                errors.push(format!("{look:?} {case} drew {got:?}, expected {expected:?}"));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
#[ignore = "needs a GPU"]
fn a_decoration_shows_both_sides_unless_the_chosen_final_blend_overrides_it() {
    let mut errors = Vec::new();
    for look in LOOKS {
        let front = shown(&drawn(look, PLAIN, Surface::Decoration { color: DECORATION, fade: NEAR, placement: Placement::Front }), CENTRE);
        let back = Surface::Decoration { color: DECORATION, fade: NEAR, placement: Placement::Mirrored };
        let [hidden, visible, hidden_again] = panels(look, SAVED, back, [None, Some(SECOND), Some(PLAIN)]);
        let backdrop = shown(&hidden, CENTRE);
        assert!(backdrop[0] > backdrop[1].saturating_add(CONTRAST) && shows_front_second_bitmap(front), "{look:?} front {front:?}, background {backdrop:?}");
        for (case, frame, expected) in [("bitmap", drawn(look, SECOND, back), front), ("switched bitmap", visible, front), ("FinalBlend again", hidden_again, backdrop)] {
            let got = shown(&frame, CENTRE);
            if apart(got, expected) > ROUNDING {
                errors.push(format!("{look:?} {case} drew {got:?}, expected {expected:?}"));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

fn over_background([r, g, b]: [u8; 3], alpha: u8) -> [u8; 3] {
    let backdrop = Color::srgb_u8(200, 60, 40).to_linear();
    let front = Color::srgb_u8(r, g, b).to_linear();
    Srgba::from(backdrop.mix(&front, f32::from(alpha) / 255.0)).to_u8_array_no_alpha()
}

#[test]
#[ignore = "needs a GPU"]
fn a_decoration_fades_at_its_origin_before_the_chosen_alpha_test() {
    let mut errors = Vec::new();
    for look in LOOKS {
        let surface = Surface::Decoration { color: DECORATION, fade: [10.0, 27.0], placement: Placement::Pair };
        let [tested, bitmap, lamp, combined, added] = panels(look, SAVED, surface, [None, Some(SECOND), Some(SELF_LIT), Some(TESTED), Some(ADD)]);
        let pair = |frame: &[u8]| [CENTRE - SIZE / 4, CENTRE + SIZE / 4].map(|p| shown(frame, p));
        let [front, _] = pair(&bitmap);
        assert!(shows_front_second_bitmap(front), "{look:?} full colour {front:?}");
        // Truncate 255 * 0.5 to 127. The mask requires strictly more than 127.
        let half = over_background(front, 127);
        let clear = over_background(front, 0);
        for (case, frame, expected) in [("masked", tested, clear), ("bitmap", bitmap, half), ("self-lit", lamp, half), ("Combiner", combined, clear)] {
            let [near, far] = pair(&frame);
            if apart(near, front) > ROUNDING || apart(far, expected) > ROUNDING {
                errors.push(format!("{look:?} {case} drew {near:?} and {far:?}, expected {front:?} and {expected:?}"));
            }
        }
        let [near, far] = pair(&added);
        assert!(near[1] > clear[1] && near[0] >= clear[0] && apart(near, far) <= ROUNDING, "{look:?} additive {near:?}, {far:?}");
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
#[ignore = "needs a GPU"]
fn a_decoration_keeps_source_alpha_and_hides_only_beyond_the_maximum() {
    let mut errors = Vec::new();
    for look in LOOKS {
        let at = |material, alpha, fade| {
            let mut color = DECORATION;
            color[3] = alpha;
            shown(&drawn(look, material, Surface::Decoration { color, fade, placement: Placement::Front }), CENTRE)
        };
        let full = at(SECOND, 255, NEAR);
        assert!(shows_front_second_bitmap(full));
        for (material, alpha, fade, expected) in [
            (SECOND, 255, [10.0, 10.0], 255),
            (SECOND, 255, [50.0, 10.0], 255),
            (SECOND, 255, [0.0, 9.0], 0),
            (SECOND, 255, [0.0, 0.0], 0),
            (SECOND, 128, NEAR, 128),
            (SECOND, 128, [5.0, 15.0], 64),
            (SELF_LIT, 128, [5.0, 15.0], 64),
            (PLAIN, 127, NEAR, 0),
            (PLAIN, 128, NEAR, 128),
        ] {
            let got = at(material, alpha, fade);
            let want = over_background(full, expected);
            if apart(got, want) > ROUNDING {
                errors.push(format!("{look:?} {material} alpha {alpha} range {fade:?} drew {got:?}, expected {want:?}"));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
