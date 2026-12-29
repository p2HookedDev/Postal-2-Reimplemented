use super::{
    Blending, DirectionUsage, DrawStyle, Handle, LIT_LYING, LYING_LIGHT_DEF, PUFF_LIGHT_DEF, ParticleDepth, ParticleKey, ParticleMaterial, ERenderStyle,
    SOFT_UNITS_PER_LEVEL, SpriteBlend, SpriteLight, light_def, light_siblings, modern_params, sprite_blend, sprite_light, takes_light,
};
use p2_particles::EmitterProperties;

const SHADER_SOURCE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/particle.wesl"));

#[test]
fn loading_requests_the_instance_grid_and_lit_strip_once_each() {
    use bevy::app::{App, Update};
    use bevy::asset::Assets;
    use bevy::mesh::{Mesh, Mesh3d};
    use bevy::pbr::MeshMaterial3d;
    use crate::gpu::compiling::LoadHold;
    let mut app = App::new();
    app.init_resource::<Assets<Mesh>>().init_resource::<Assets<ParticleMaterial>>()
        .insert_resource(LoadHold(true)).add_systems(Update, super::prepare_sprite_layout);
    app.update();
    app.update();
    let world = app.world_mut();
    let mut query = world.query::<(&Mesh3d, &MeshMaterial3d<ParticleMaterial>)>();
    let meshes = world.resource::<Assets<Mesh>>();
    let materials = world.resource::<Assets<ParticleMaterial>>();
    let layouts: Vec<_> = query.iter(world).map(|(mesh, material)| {
        let mesh = meshes.get(&mesh.0).unwrap();
        let material = materials.get(&material.0).unwrap();
        assert_eq!(mesh.indices().unwrap().len(), 3);
        (mesh.attributes().count(), material.light)
    }).collect();
    assert_eq!(layouts.len(), 2);
    assert!(layouts.contains(&(1, SpriteLight::SelfLit)));
    assert!(layouts.contains(&(5, SpriteLight::Puff)));
    world.resource_mut::<LoadHold>().0 = false;
    app.update();
    assert_eq!(query.iter(app.world()).count(), 0);
}

#[test]
fn plain_sprite_views_keep_blending_but_drop_scene_textures() {
    use super::MeshPipelineKey as Key;
    let plain = Key::BLEND_ALPHA;
    let scene = plain | Key::VIEW_TRANSMISSION_TEXTURE | Key::NORMAL_PREPASS | Key::DEPTH_PREPASS | Key::DISTANCE_FOG;
    assert_eq!(super::plain_sprite_view(scene), plain);
    assert_eq!(super::plain_sprite_view(plain), plain);
}

#[test]
fn an_emitter_draws_with_its_own_depth_test_and_depth_write() {
    let depth = |z_test, z_write| ParticleMaterial::new(Handle::default(), &EmitterProperties { z_test, z_write, ..EmitterProperties::default() }).depth;
    assert_eq!(depth(true, false), ParticleDepth::TESTED);
    assert_eq!(depth(false, true), ParticleDepth { test: false, write: true });
}

#[test]
fn the_shader_tells_a_lying_sprite_by_the_same_number() {
    assert_eq!(crate::gpu::shaders::shader_const(SHADER_SOURCE, "LIT_LYING"), f64::from(LIT_LYING));
}

#[test]
fn the_pipeline_key_carries_the_light() {
    for (usage, light) in [(DirectionUsage::None, SpriteLight::Puff), (DirectionUsage::Normal, SpriteLight::Lying)] {
        assert_eq!(ParticleKey::from(&material(usage, DrawStyle::AlphaBlend)).light, light, "{usage:?}");
    }
    assert_eq!(ParticleKey::from(&ParticleMaterial::sprite(Handle::default(), SpriteBlend::Alpha)).light, SpriteLight::SelfLit);
}

#[test]
fn each_lit_kind_turns_on_its_own_shader_block() {
    assert_eq!([SpriteLight::SelfLit, SpriteLight::Puff, SpriteLight::Lying].map(light_def), [None, Some(PUFF_LIGHT_DEF), Some(LYING_LIGHT_DEF)]);
    for def in [PUFF_LIGHT_DEF, LYING_LIGHT_DEF] {
        assert!(SHADER_SOURCE.contains(&format!("@if({def})")), "{def}");
    }
}

#[test]
fn emitters_warm_exactly_the_other_lights_their_style_can_take() {
    let styles = [DrawStyle::Regular, DrawStyle::AlphaBlend, DrawStyle::Modulated, DrawStyle::Translucent, DrawStyle::AlphaModulate, DrawStyle::Darken, DrawStyle::Brighten];
    let usages = [DirectionUsage::None, DirectionUsage::Up, DirectionUsage::Right, DirectionUsage::Forward, DirectionUsage::Normal, DirectionUsage::UpAndNormal, DirectionUsage::RightAndNormal];
    let mut keys: Vec<ParticleKey> = Vec::new();
    for style in styles {
        for usage in usages {
            for texture in ["nathans.Skins.smoke5", "nathans.Skins.expl1color"] {
                let mut emitter = material(usage, style);
                emitter.light = sprite_light(style, texture, usage);
                keys.push(ParticleKey::from(&emitter));
            }
        }
    }
    for key in &keys {
        let reachable = |light: SpriteLight| keys.iter().any(|other| other.style == key.style && other.shape == key.shape && other.light == light);
        for other in keys.iter().filter(|other| other.style == key.style && other.shape == key.shape && other.light != key.light) {
            assert!(light_siblings(*key).contains(&other.light), "{:?}: {:?} -> {:?}", key.style, key.light, other.light);
        }
        assert!(light_siblings(*key).iter().all(|&light| reachable(light)), "{:?}: {:?} warms a light no emitter takes", key.style, key.light);
    }
}

#[test]
fn actor_sprites_warm_no_siblings() {
    for blend in [SpriteBlend::Opaque, SpriteBlend::Masked, SpriteBlend::Alpha, SpriteBlend::Translucent, SpriteBlend::Modulated] {
        assert!(light_siblings(ParticleKey::from(&ParticleMaterial::sprite(Handle::default(), blend))).is_empty());
    }
}

fn material(use_direction_as: DirectionUsage, draw_style: DrawStyle) -> ParticleMaterial {
    ParticleMaterial::new(Handle::default(), &EmitterProperties { use_direction_as, draw_style, ..EmitterProperties::default() })
}

#[test]
fn modern_params_are_off_at_level_zero_and_for_exempt_materials() {
    assert_eq!(modern_params(0, 0, &material(DirectionUsage::None, DrawStyle::AlphaBlend)), (0.0, 0));
    assert_eq!(modern_params(5, 1, &material(DirectionUsage::Up, DrawStyle::Translucent)), (0.0, 0));
    assert_eq!(modern_params(5, 1, &material(DirectionUsage::None, DrawStyle::AlphaBlend)), (5.0 * SOFT_UNITS_PER_LEVEL, 1));
    assert_eq!(modern_params(10, 0, &material(DirectionUsage::None, DrawStyle::AlphaBlend)), (10.0 * SOFT_UNITS_PER_LEVEL, 0));
}

#[test]
fn a_sprite_lying_on_a_surface_takes_its_light_and_one_in_the_air_a_puffs() {
    for usage in [DirectionUsage::Normal, DirectionUsage::UpAndNormal, DirectionUsage::RightAndNormal] {
        assert_eq!(modern_params(5, 1, &material(usage, DrawStyle::AlphaBlend)), (0.0, LIT_LYING), "{usage:?}");
        assert_eq!(modern_params(5, 0, &material(usage, DrawStyle::AlphaBlend)), (0.0, 0), "{usage:?}");
    }
    for usage in [DirectionUsage::None, DirectionUsage::Up, DirectionUsage::Right, DirectionUsage::Forward] {
        assert_eq!(modern_params(5, 1, &material(usage, DrawStyle::AlphaBlend)).1, 1, "{usage:?}");
    }
}

#[test]
fn additive_and_multiplying_sprites_stay_self_lit() {
    for style in [DrawStyle::Regular, DrawStyle::AlphaBlend, DrawStyle::AlphaModulate] {
        assert!(takes_light(style, "nathans.Skins.firegroup3"));
    }
    for style in [DrawStyle::Translucent, DrawStyle::Brighten, DrawStyle::Modulated, DrawStyle::Darken] {
        assert!(!takes_light(style, "nathans.Skins.firegroup3"));
    }
}

#[test]
fn a_brighten_puff_takes_light_and_a_brighten_flame_does_not() {
    for texture in ["nathans.Skins.smoke5", "nathans.Skins.wispsmoke", "CigSmoke3", "nathans.Skins.bloodimpacts"] {
        assert!(takes_light(DrawStyle::Brighten, texture), "{texture}");
        assert!(!takes_light(DrawStyle::Translucent, texture), "{texture}");
    }
    for texture in ["nathans.Skins.expl1color", "nathans.Skins.softwhitedot", "nathans.Skins.blast1", ""] {
        assert!(!takes_light(DrawStyle::Brighten, texture), "{texture}");
    }
}

#[test]
fn sprite_blend_follows_retail_order() {
    assert_eq!(sprite_blend(Some(Blending::Masked), Some(ERenderStyle::Translucent)), SpriteBlend::Masked);
    assert_eq!(sprite_blend(Some(Blending::Alpha), Some(ERenderStyle::Masked)), SpriteBlend::Masked);
    assert_eq!(sprite_blend(None, Some(ERenderStyle::Masked)), SpriteBlend::Masked);
    assert_eq!(sprite_blend(Some(Blending::Alpha), Some(ERenderStyle::Translucent)), SpriteBlend::Alpha);
    assert_eq!(sprite_blend(Some(Blending::Alpha), Some(ERenderStyle::Modulated)), SpriteBlend::Alpha);
    assert_eq!(sprite_blend(None, Some(ERenderStyle::Translucent)), SpriteBlend::Translucent);
    assert_eq!(sprite_blend(None, Some(ERenderStyle::Modulated)), SpriteBlend::Modulated);
    for style in [0, 1, 5, 6] {
        assert_eq!(sprite_blend(None, ERenderStyle::from_byte(style)), SpriteBlend::Opaque);
    }
}

#[test]
fn the_actor_style_only_wraps_a_texture_and_masked_sprites_write_depth() {
    use super::SpriteSource;
    use p2_assets::{Depth, FinalBlend, FrameBufferBlending, RenderState};

    let draw = |source: SpriteSource| source.draw(Handle::default(), Some(ERenderStyle::Masked));
    let masked = draw(SpriteSource::Texture(Some(Blending::Alpha)));
    assert_eq!(masked.style, DrawStyle::Regular);
    assert_eq!(masked.depth, ParticleDepth { test: true, write: true });
    assert_eq!((masked.params.alpha_test, masked.params.alpha_ref), (1, 127.0 / 255.0));
    let film = SpriteSource::Texture(Some(Blending::Alpha)).draw(Handle::default(), Some(ERenderStyle::Translucent));
    assert_eq!(film.style, DrawStyle::AlphaBlend);
    assert_eq!(film.depth, ParticleDepth::TESTED);
    assert_eq!((film.params.alpha_test, film.params.alpha_ref), (1, 0.0));

    let mut keys = std::collections::HashSet::new();
    for (mode, style) in [
        (FrameBufferBlending::Overwrite, DrawStyle::Regular),
        (FrameBufferBlending::Modulate, DrawStyle::Modulated),
        (FrameBufferBlending::AlphaBlend, DrawStyle::AlphaBlend),
        (FrameBufferBlending::AlphaModulate, DrawStyle::AlphaModulate),
        (FrameBufferBlending::Translucent, DrawStyle::Translucent),
        (FrameBufferBlending::Darken, DrawStyle::Darken),
        (FrameBufferBlending::Brighten, DrawStyle::Brighten),
    ] {
        for alpha_ref in [None, Some(0), Some(219)] {
            let state = RenderState {
                final_blend: Some(FinalBlend { blending: mode, alpha_ref }),
                depth: Some(Depth { test: false, write: true }),
                ..RenderState::default()
            };
            let material = draw(SpriteSource::material(&state).unwrap());
            assert_eq!(material.style, style);
            assert_eq!(material.depth, ParticleDepth { test: false, write: true });
            assert_eq!(material.params.alpha_test, u32::from(alpha_ref.is_some()));
            assert_eq!(material.params.alpha_ref, f32::from(alpha_ref.unwrap_or(0)) / 255.0);
            assert!(keys.insert(material.shared_key()));
        }
    }
    let cut = RenderState { blending: Some(Blending::Masked), color_blend: true, ..Default::default() };
    let tinted = draw(SpriteSource::material(&cut).unwrap());
    assert_eq!(tinted.style, DrawStyle::AlphaBlend);
    assert_eq!(tinted.params.alpha_ref, 127.0 / 255.0);
    assert!(tinted.depth.write);
    let dark = RenderState { blending: Some(Blending::Modulate), darken: true, ..Default::default() };
    assert_eq!(draw(SpriteSource::material(&dark).unwrap()).style, DrawStyle::Darken);
    let invisible = RenderState { blending: Some(Blending::Invisible), ..Default::default() };
    assert!(SpriteSource::material(&invisible).is_none());
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(super::ParticleParams as "Params" in super::FILE, { style, alpha_ref, alpha_test, blend_frames, fogged, soft, lit, uv });
}
