use super::*;
use crate::actors::CORONA_SIZE;
use p2_render::lighting::coronas::{CoronaLook, CoronaPlace};

impl Session {
    pub(super) fn add_coronas(&mut self, coronas: Vec<CoronaActor>, origin: Vec3, t: &mut SpawnTargets) {
        for corona in coronas {
            let Some(ActorTexture { image, .. }) = t.spawned.texture(&corona.texture) else { continue };
            let CoronaActor { location, rotation, .. } = corona;
            let look = CoronaLook {
                image,
                origin,
                location,
                rotation,
                size: CORONA_SIZE * corona.draw_scale,
                draw_scale3d: corona.draw_scale3d,
                hue: corona.hue,
                saturation: corona.saturation,
                sizes: corona.sizes,
                light_radius: corona.light_radius,
            };
            let parent = spawn_actor_root(t.commands, corona.object, origin);
            t.commands.spawn((look, CoronaPlace { gone: false, location, rotation, blocked: false }, Transform::default(), Visibility::Hidden, ChildOf(parent)));
        }
    }
}

pub(super) fn place_coronas(play: Res<Play>, lights: Query<&ActorModel>, mut coronas: Query<(&CoronaLook, &mut CoronaPlace, &ChildOf)>) {
    let world = play.world();
    for (look, mut place, parent) in &mut coronas {
        let Ok(&ActorModel(light)) = lights.get(parent.parent()) else { continue };
        let (gone, (location, rotation)) = world.and_then(|world| Some((world.is_gone(light), world.tick_place(light)?))).unwrap_or((false, (look.location, look.rotation)));
        *place = CoronaPlace { gone, location, rotation, blocked: world.is_some_and(|world| world.corona_blocked(light)) };
    }
}
