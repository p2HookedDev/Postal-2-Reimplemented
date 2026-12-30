use super::*;
use bevy::app::Update;
use bevy::ecs::prelude::{ResMut, Resource};
use p2_render_cpu::MeshLight;
use crate::lighting::bsp_light::FrameLights;

include!("light/support.rs");

#[test]
fn a_lamps_sum_is_taken_again_after_30_frames_or_16_units() {
    let aged = |age| LampLight { light: Vec3::ZERO, alone: Vec3::ZERO, at: Vec3::ZERO, age };
    let near = Vec3::new(LAMP_RECHECK_UNITS, 0.0, 0.0);
    for age in 0..LAMP_RECHECK_FRAMES {
        assert!(!aged(age).due(near), "{age}");
    }
    assert!(aged(LAMP_RECHECK_FRAMES).due(Vec3::ZERO));
    assert!(aged(1).due(Vec3::new(LAMP_RECHECK_UNITS + 0.1, 0.0, 0.0)));
}

const MOVED_INTO_VIEW: Sight = Sight { seen: true, drawn: false };

#[test]
fn particle_light_turned_on_out_of_view_is_there_on_the_first_frame_in_view() {
    for coming in [IN_VIEW, MOVED_INTO_VIEW] {
        let mut sprite = LitSprite::new(Settings::read(|_| String::new()));
        for settings in [Settings::read(|_| String::new()), modern()] {
            sprite.app.insert_resource(settings);
            assert_eq!(sprite.frame(OUT_OF_VIEW, HERE), None);
        }
        assert_eq!(sprite.frame(coming, HERE), Some(AMBIENT), "{coming:?}");
    }
}

#[test]
fn a_sprite_placed_after_its_first_frame_is_lit_as_soon_as_it_shows() {
    let mut sprite = LitSprite::new(modern());
    assert_eq!(sprite.frame(OUT_OF_VIEW, None), None);
    assert_eq!(sprite.frame(IN_VIEW, HERE), Some(AMBIENT));
}

#[test]
fn a_sprite_never_sampled_is_unlit_and_one_in_a_dark_zone_is_black() {
    let mut sprite = LitSprite::new(modern());
    let dark = LightEnvironment::new(Default::default(), vec![[0.0; 3]], 1.0);
    sprite.app.insert_resource(ShownScene { lighting: Some(dark.into()), ..ShownScene::default() });
    sprite.app.insert_resource(FrameFacts::default());
    assert_eq!(sprite.frame(IN_VIEW, HERE), Some(Vec3::NEG_ONE));
    sprite.app.insert_resource(FrameFacts { in_play: true, ..FrameFacts::default() });
    assert_eq!(sprite.frame(IN_VIEW, HERE), Some(Vec3::ZERO));
}

#[derive(Resource)]
struct ScriptLights(Vec<MeshLight>);

fn publish_script_lights(lights: Res<ScriptLights>, frame: ResMut<FrameLights>) {
    FrameLights::publish(frame, &lights.0);
}

fn light_on_return(coming: Sight, before: Vec<MeshLight>, after: Vec<MeshLight>) -> Option<Vec3> {
    let mut sprite = LitSprite::new(modern());
    sprite.app.insert_resource(ScriptLights(before)).add_systems(Update, publish_script_lights);
    for _ in 0..2 {
        sprite.frame(IN_VIEW, HERE);
    }
    assert_eq!(sprite.frame(OUT_OF_VIEW, HERE), None);
    sprite.app.insert_resource(ScriptLights(after));
    assert_eq!(sprite.frame(OUT_OF_VIEW, HERE), None);
    sprite.frame(coming, HERE)
}

#[test]
fn a_sprite_coming_back_into_view_has_the_script_lights_of_that_frame() {
    let fire = MeshLight { dynamic: true, brightness: 128.0, ..MeshLight::default() };
    let burning = AMBIENT + Vec3::from(fire.color(1.0)) * 0.5;
    for coming in [IN_VIEW, MOVED_INTO_VIEW] {
        let (lit, put_out) = (light_on_return(coming, vec![], vec![fire]), light_on_return(coming, vec![fire], vec![]));
        assert_eq!((lit, put_out), (Some(burning), Some(AMBIENT)), "{coming:?}");
    }
}
