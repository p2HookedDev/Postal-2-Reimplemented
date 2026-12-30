use bevy::app::{App, PostUpdate};
use bevy::asset::Handle;
use bevy::ecs::prelude::Entity;
use bevy::math::Vec3;
use bevy::transform::components::Transform;
use p2_host::settings::{MODERN_GRAPHICS, Settings};
use p2_particles::{DrawStyle, EmitterProperties, SpriteParticle};
use crate::effects::particle_draw::{ParticleDraws, draw_particles, init_drawing_resources};
use crate::effects::particle_frame::{DrawnActor, DrawnEmitter, DrawnParticles, EmitterLook};
use crate::lighting::actor_light::LightEnvironment;
use crate::world::frame_facts::FrameFacts;
use crate::world::view::ShownScene;

const HERE: Option<[f32; 3]> = Some([0.0; 3]);
const AMBIENT: Vec3 = Vec3::new(0.25, 0.5, 0.125);

#[derive(Clone, Copy, Debug)]
struct Sight {
    seen: bool,
    drawn: bool,
}

const IN_VIEW: Sight = Sight { seen: true, drawn: true };
const OUT_OF_VIEW: Sight = Sight { seen: false, drawn: false };

struct LitSprite {
    app: App,
    parent: Entity,
}

fn modern() -> Settings {
    Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() })
}

impl LitSprite {
    fn new(settings: Settings) -> Self {
        let mut app = App::new();
        init_drawing_resources(&mut app);
        let lighting = LightEnvironment::new(Default::default(), vec![AMBIENT.to_array()], 1.0);
        app.insert_resource(ShownScene { lighting: Some(lighting.into()), ..ShownScene::default() });
        app.insert_resource(FrameFacts { in_play: true, ..FrameFacts::default() });
        app.insert_resource(settings).add_systems(PostUpdate, draw_particles);
        let parent = app.world_mut().spawn(Transform::default()).id();
        let props = EmitterProperties { draw_style: DrawStyle::AlphaBlend, ..EmitterProperties::default() };
        let look = EmitterLook { after_serial: 0, parent, order: 0, image: Handle::default(), props, name: String::new(), fogless: false };
        app.world_mut().resource_mut::<DrawnParticles>().born.push(look);
        Self { app, parent }
    }

    fn frame(&mut self, Sight { seen, drawn }: Sight, place: Option<[f32; 3]>) -> Option<Vec3> {
        let place = place.map(Into::into);
        let sprites = place.filter(|_| seen).map(|at| SpriteParticle {
            location: at, previous: at, size: [2.0; 2], up: [0.0, 0.0, 2.0].into(), right: [0.0, 2.0, 0.0].into(), color: [255; 4], uv: [0.0, 0.0, 1.0, 1.0], blend: None, serial: 1,
        });
        let emitters = vec![DrawnEmitter { sprites: sprites.into_iter().collect(), ..DrawnEmitter::default() }];
        self.app.world_mut().resource_mut::<DrawnParticles>().actors = vec![DrawnActor { parent: self.parent, seen, drawn, place, emitters, ..DrawnActor::default() }];
        self.app.update();
        let header = self.app.world().resource::<ParticleDraws>().records.first()?;
        Some(Vec3::from_array([0, 1, 2].map(|word| f32::from_bits(header[word]))))
    }
}
