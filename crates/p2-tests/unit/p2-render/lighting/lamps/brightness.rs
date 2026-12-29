use super::*;
use bevy::app::{App, Update};

#[test]
fn a_pulse_lamp_takes_retails_intensity_squared_and_a_steady_lamp_stays_whole() {
    let pulse = MeshLight { light_type: LightType::Pulse, period: 32, ..MeshLight::default() };
    let mut app = App::new();
    app.insert_resource(FrameFacts { level_time: 0.25, ..FrameFacts::default() });
    app.init_resource::<LampClock>();
    app.init_resource::<LampBrightness>();
    app.init_resource::<LampSolo>();
    app.add_systems(Update, animate_lamps);
    app.world_mut().resource_mut::<LampClock>().start(&[MeshLight::default(), pulse], Vec3::ZERO);
    app.update();
    let retail = LightClock::default().animate(pulse, 0.25).intensity;
    assert_eq!(app.world().resource::<LampBrightness>().values, [1.0, retail * retail]);
    assert!(retail < 1.0);
}

#[test]
fn a_solo_lamp_keeps_its_light_and_every_other_lamp_goes_dark() {
    let lights = [MeshLight::default(), MeshLight { location: p2_math::Vector::new(10.0, 0.0, 0.0), ..MeshLight::default() }];
    let environment = crate::lighting::actor_light::LightEnvironment::new(FxHashMap::from_iter([(7, lights[1])]), Vec::new(), 1.0);
    let mut app = App::new();
    app.insert_resource(FrameFacts::default());
    app.init_resource::<LampClock>();
    app.init_resource::<LampBrightness>();
    app.insert_resource(ShownScene { lighting: Some(std::sync::Arc::new(environment)), ..ShownScene::default() });
    app.insert_resource(LampSolo(Some(7)));
    app.add_systems(Update, animate_lamps);
    app.world_mut().resource_mut::<LampClock>().start(&lights, Vec3::ZERO);
    app.update();
    assert_eq!(app.world().resource::<LampBrightness>().values, [0.0, 1.0]);
    app.world_mut().resource_mut::<LampSolo>().0 = None;
    app.update();
    assert_eq!(app.world().resource::<LampBrightness>().values, [1.0, 1.0]);
}

#[test]
fn a_lamp_is_found_by_the_place_it_is_drawn_at() {
    let light = MeshLight { location: p2_math::Vector::new(10.0, 20.0, 30.0), ..MeshLight::default() };
    let mut clock = LampClock::default();
    let origin = Vec3::new(1.0, 2.0, 3.0);
    clock.start(&[MeshLight::default(), light], origin);
    assert_eq!(clock.number(scene_place(&light, origin).0), Some(1));
    assert_eq!(clock.number(Vec3::splat(7.0)), None);
}
