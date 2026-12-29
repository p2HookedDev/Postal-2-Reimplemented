use super::{Latent, Position, SaveError, SaveGame, SavedObject, SavedState};
use crate::ai_move::LatentMove;

#[derive(serde::Deserialize)]
struct Frame {
    position: Position,
    sleep: f32,
    finish_anim: Option<(u32, i32)>,
    finish_interpolation: u32,
    latent_move: Option<LatentMove>,
}

impl From<Frame> for SavedState {
    fn from(frame: Frame) -> Self {
        let latent = if let Some(action) = frame.latent_move {
            Latent::Move(action)
        } else if let Some((actor, channel)) = frame.finish_anim {
            Latent::Animation(actor, channel)
        } else if frame.finish_interpolation != 0 {
            Latent::Interpolation(frame.finish_interpolation)
        } else if frame.sleep != 0.0 {
            Latent::Sleep(frame.sleep)
        } else {
            // The old writer used zero for both an idle frame and a pending zero sleep.
            Latent::Idle
        };
        Self { position: frame.position, latent }
    }
}

pub(super) fn decode(bytes: &[u8]) -> Result<SaveGame, SaveError> {
    let SaveGame { map, options, names, externals, objects } = postcard::from_bytes::<SaveGame<Frame>>(bytes)?;
    let objects = objects.into_iter().map(|object| SavedObject {
        path: object.path,
        class: object.class,
        mem: object.mem,
        state: object.state.map(SavedState::from),
        probes_disabled: object.probes_disabled,
    }).collect();
    Ok(SaveGame { map, options, names, externals, objects })
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-unreal/save/version3.rs"]
mod tests;
