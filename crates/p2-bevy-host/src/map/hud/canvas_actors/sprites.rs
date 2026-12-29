use super::*;
use p2_render::effects::sprites::SpriteLook;

pub(in crate::map) struct CanvasSprite {
    entity: Entity,
    look: SpriteLook,
    at: Transform,
    /// `None` while the sprite is hidden because its texture is not ready.
    slot: Option<usize>,
    drawn: bool,
}

impl Session {
    pub(super) fn show_canvas_sprite(&mut self, call: ModelDraw, t: &mut HudParams) {
        let Some(world) = t.play.world() else { return };
        let effect = world.canvas_draw(call.key).and_then(|draw| draw.effect.as_ref());
        let Some(CanvasEffect::Sprite { texture, style }) = effect else { return };
        let texture = self.canvas_texture(texture, &mut t.spawned, &t.assets);
        let held = t.hud.sprites.get_mut(&call.key);
        let Some(ActorTexture { image, texels, blending }) = texture else {
            if let Some(sprite) = held {
                sprite.drawn = true;
                if sprite.slot.take().is_some() {
                    t.commands.entity(sprite.entity).insert(Visibility::Hidden);
                }
            }
            return;
        };
        let look = SpriteLook { image, blending, style: *style, texels };
        let camera = t.overlay_look.0.map(|look| look.rotation);
        let facing = camera.or_else(|| t.views.iter().next().map(|view| view.rotation)).unwrap_or_default();
        let at = look.faced(world.origin() + call.center(), facing, call.scale);
        let shown = (OverlaySlot(Some(call.slot)), Visibility::Inherited);
        let Some(sprite) = held else {
            let entity = t.commands.spawn((MapScoped, CanvasDrawn(call.key.1), look.clone(), at, shown)).id();
            t.hud.sprites.insert(call.key, CanvasSprite { entity, look, at, slot: Some(call.slot), drawn: true });
            return;
        };
        sprite.drawn = true;
        let mut entity = t.commands.entity(sprite.entity);
        if sprite.look != look {
            entity.insert(look.clone());
            sprite.look = look;
        }
        if sprite.at != at {
            entity.insert(at);
            sprite.at = at;
        }
        if sprite.slot.replace(call.slot) != Some(call.slot) {
            entity.insert(shown);
        }
    }
}

pub(super) fn retire_undrawn(t: &mut HudParams) {
    t.hud.sprites.retain(|_, sprite| {
        let drawn = std::mem::take(&mut sprite.drawn);
        if !drawn {
            t.commands.entity(sprite.entity).despawn();
        }
        drawn
    });
}
