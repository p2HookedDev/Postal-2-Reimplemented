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
mod tests {
    use super::*;
    use crate::save::save_map;

    #[test]
    fn old_frames_keep_their_position_and_unambiguous_waits() {
        let mut bytes = b"P2RSAVE\0\x03\0\0\0\x03Map\0\0\0\x01\0\0\0\0\x01\x01P\x02\x01\x01P\x01\x01\x04".to_vec();
        let prefix = bytes.len();
        let none = &[0, 0, 0, 1][..];
        for (seconds, tail, expected) in [
            (-1.0_f32, none, Latent::Sleep(-1.0)),
            (0.0, none, Latent::Idle),
            (0.25, none, Latent::Sleep(0.25)),
            (0.0, &[1, 2, 6, 0, 0, 1], Latent::Animation(2, 3)),
            (0.0, &[0, 2, 0, 1], Latent::Interpolation(2)),
            (0.0, &[0, 0, 1, 1, 1], Latent::Move(LatentMove::MoveToward)),
        ] {
            bytes.truncate(prefix);
            bytes.extend(seconds.to_le_bytes());
            bytes.extend_from_slice(tail);
            assert_eq!(save_map(&bytes).unwrap(), "Map");
            let save = SaveGame::decode(&bytes).unwrap();
            let frame = save.objects[0].state.as_ref().unwrap();
            assert_eq!((frame.position.state.1, frame.position.code_state.1, frame.position.code), (2, 1, Some(4)));
            assert_eq!(save.objects[0].probes_disabled, 1);
            assert_eq!(frame.latent, expected);
            assert_eq!(SaveGame::decode(&save.encode().unwrap()).unwrap(), save);
            assert!(SaveGame::decode(&bytes[..bytes.len() - 1]).is_err());
        }
    }
}
