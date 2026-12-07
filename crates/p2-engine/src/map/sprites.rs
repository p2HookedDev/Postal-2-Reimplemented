use super::*;
use p2_render::effects::sprites::SpriteLook;
use p2_math::{Rotator, Vector};

impl Session {
    pub(super) fn add_sprites(&mut self, sprites: Vec<SpriteActor>, origin: Vec3, t: &mut SpawnTargets) {
        for sprite in sprites {
            let Some(ActorTexture { image, texels, blending }) = t.spawned.texture(&sprite.texture) else { continue };
            let follow = FollowActor { actor: sprite.object, scale: sprite.scale, pre_pivot: Vector::from([0.0; 3]), skeletal: None };
            let (hidden, location) = shown_place(t.play, sprite.object).map_or((sprite.hidden, sprite.location), |(hidden, (location, _))| (hidden, location));
            let placed = follow.transform(location, Rotator::from([0; 3]));
            let shown = if hidden { Visibility::Hidden } else { Visibility::Inherited };
            let parent = spawn_actor_root(t.commands, sprite.object, origin);
            t.commands.spawn((SpriteLook { image, blending, style: sprite.style, texels }, placed, shown, follow, ChildOf(parent)));
        }
    }
}
