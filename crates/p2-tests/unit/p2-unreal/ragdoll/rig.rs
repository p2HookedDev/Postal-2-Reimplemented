use super::*;
use p2_math::Rotator;

#[test]
fn body_axes_turn_by_whole_units() {
    let axes = body_axes([[2.0, 0.0, 0.0].into(), [1.0, 3.0, 0.0].into(), [0.0; 3].into()]);
    assert_eq!(axes, Rotator::ZERO.axes());
}

#[test]
fn a_scaled_bone_shrinks_its_chain_onto_its_joint() {
    let at = |x: f32| Frame { origin: [x, 0.0, 0.0], ..Frame::IDENTITY };
    let parents = [0, 0, 1, 0];
    let original = [at(0.0), at(10.0), at(20.0), at(5.0)];
    let mut frames = original;
    scale_frames(&mut frames, &[1.0, 0.5, 1.0, 1.0], &parents);
    assert_eq!(frames[2].origin, [15.0, 0.0, 0.0]);
    assert_eq!((frames[1].axes[0], frames[2].axes[0]), ([0.5, 0.0, 0.0], [0.5, 0.0, 0.0]));
    assert_eq!(frames[3], original[3]);
    let mut frames = original;
    scale_frames(&mut frames, &[1.0, 0.0, 1.0, 1.0], &parents);
    assert_eq!(frames[2].origin, [10.0, 0.0, 0.0]);
    assert_eq!(frames[2].axes, [[0.0; 3]; 3]);
}
