use super::*;
use bevy::ecs::world::World;

#[test]
fn the_new_frame_takes_retails_byte_share_by_frame_time() {
    let bullet_time = p2_handoff::MotionBlur { blur_alpha: 128, alpha: 1.0 };
    assert_eq!(new_frame_share(bullet_time, 1.0 / 60.0), 149.0 / 255.0);
    assert_eq!(new_frame_share(bullet_time, 0.0), 128.0 / 255.0);
    assert_eq!(new_frame_share(bullet_time, 0.1), 1.0);
    assert_eq!(new_frame_share(bullet_time, 0.5), 1.0);
    assert_eq!(new_frame_share(p2_handoff::MotionBlur { blur_alpha: 128, alpha: 0.0 }, 0.0), 1.0);
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(SceneBlur as "Blur" in FILE, { weight });
}

const NOW: BlurMoment = BlurMoment { world: 3, level_time: 10.0 };
const VIEW: Entity = Entity::from_raw_u32(1).unwrap();
const OTHER: Entity = Entity::from_raw_u32(2).unwrap();

fn drawn(view: Entity, frame: u32, written: TextureId) -> DrawnBlurs {
    let mut drawn = DrawnBlurs::default();
    drawn.record(view, DrawnBlur { frame, written, moment: NOW });
    drawn
}

#[test]
fn history_is_read_only_after_a_draw_wrote_it_the_frame_before() {
    let [a, b] = [(); 2].map(|()| TextureId::new());
    let mut blurs = DrawnBlurs::default();
    assert!(!blurs.hold(VIEW, a, 6, NOW), "the pipeline was not ready on the frames before");
    blurs.record(VIEW, DrawnBlur { frame: 6, written: b, moment: NOW });
    assert!(blurs.hold(VIEW, b, 7, NOW));
    assert!(!blurs.hold(VIEW, b, 6, NOW), "the frame's own draw is not its history");
    assert!(!blurs.hold(VIEW, b, 8, NOW), "frame 7 was skipped, or the blur was off for it");
    blurs.record(VIEW, DrawnBlur { frame: 8, written: b, moment: NOW });
    assert!(blurs.hold(VIEW, b, 9, NOW), "the draw after the gap starts a new history");
}

#[test]
fn a_replaced_texture_or_another_view_has_no_history() {
    let [written, resized] = [(); 2].map(|()| TextureId::new());
    let blurs = drawn(VIEW, 6, written);
    assert!(!blurs.hold(VIEW, resized, 7, NOW));
    assert!(!blurs.hold(OTHER, written, 7, NOW));
}

#[test]
fn a_new_world_or_an_earlier_time_has_no_history() {
    let written = TextureId::new();
    let blurs = drawn(VIEW, 6, written);
    assert!(blurs.hold(VIEW, written, 7, NOW), "a paused game keeps its time");
    assert!(blurs.hold(VIEW, written, 7, BlurMoment { level_time: 10.1, ..NOW }));
    assert!(!blurs.hold(VIEW, written, 7, BlurMoment { level_time: 9.9, ..NOW }));
    assert!(!blurs.hold(VIEW, written, 7, BlurMoment { world: 4, level_time: 10.1 }));
}

#[test]
fn alternating_views_never_read_across_the_gap() {
    let [a, b] = [(); 2].map(|()| TextureId::new());
    let mut blurs = DrawnBlurs::default();
    for frame in 0..8 {
        let (view, written) = if frame % 2 == 0 { (VIEW, a) } else { (OTHER, b) };
        assert!(!blurs.hold(view, a, frame, NOW) && !blurs.hold(view, b, frame, NOW));
        blurs.record(view, DrawnBlur { frame, written, moment: NOW });
    }
}

#[test]
fn views_drawn_together_keep_their_own_history_and_old_views_are_dropped() {
    let [a, b] = [(); 2].map(|()| TextureId::new());
    let mut blurs = drawn(VIEW, 6, a);
    blurs.record(OTHER, DrawnBlur { frame: 6, written: b, moment: NOW });
    blurs.record(VIEW, DrawnBlur { frame: 7, written: b, moment: NOW });
    assert!(blurs.hold(OTHER, b, 7, NOW), "the first view's draw leaves the second its history");
    for raw in 3..100 {
        let view = Entity::from_raw_u32(raw).unwrap();
        blurs.record(view, DrawnBlur { frame: raw + 6, written: a, moment: NOW });
        assert!(blurs.0.len() <= 2);
    }
}

#[test]
fn history_follows_the_frame_counter_past_its_end() {
    let written = TextureId::new();
    assert!(drawn(VIEW, u32::MAX, written).hold(VIEW, written, 0, NOW));
}

#[test]
fn the_blur_carries_the_world_and_its_time() {
    let blur = Some(p2_handoff::MotionBlur { blur_alpha: 128, alpha: 1.0 });
    let mut world = World::new();
    world.init_resource::<BlurMoment>();
    let view = world.spawn(SceneView::default()).id();
    let follow = world.register_system(follow_blur);
    let mut step = |facts: FrameFacts| {
        world.insert_resource(facts);
        world.run_system(follow).unwrap();
        (*world.resource::<BlurMoment>(), world.get::<SceneBlur>(view).map(|blur| blur.weight.x))
    };
    let at = |world_generation, level_time, motion_blur| FrameFacts { world_generation, level_time, motion_blur, ..Default::default() };
    assert_eq!(step(at(1, 50.0, blur)), (BlurMoment { world: 1, level_time: 50.0 }, Some(1.0)));
    assert_eq!(step(at(1, 50.0, blur)), (BlurMoment { world: 1, level_time: 50.0 }, Some(128.0 / 255.0)));
    assert_eq!(step(at(2, 50.0, blur)), (BlurMoment { world: 2, level_time: 50.0 }, Some(1.0)));
    assert_eq!(step(at(2, 0.5, blur)), (BlurMoment { world: 2, level_time: 0.5 }, Some(1.0)));
    assert_eq!(step(at(2, 1.0, None)), (BlurMoment { world: 2, level_time: 0.5 }, None));
    assert_eq!(step(at(2, 0.5, blur)).1, Some(1.0));
}
