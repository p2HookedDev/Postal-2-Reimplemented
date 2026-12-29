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
