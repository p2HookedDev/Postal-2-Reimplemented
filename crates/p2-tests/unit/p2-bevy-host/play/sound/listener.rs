use super::*;

const TICK: f32 = 0.01;
const APPROACH_STEP: f32 = APPROACH_SPEED * TICK;
const LONGEST_TICK: f32 = 1.0;

fn viewer() -> ObjectId {
    ObjectId::from_index(2)
}

struct Listener {
    stage: MusicStage,
    voice: Entity,
}

impl Listener {
    fn before_the_first_view() -> Self {
        let mut stage = MusicStage::with_vm_answer(None);
        stage.load_silence(HIT);
        stage.look_from_distance(SONG_RADIUS);
        let voice = stage.start_effect(singer_effect());
        stage.open_sink(voice);
        stage.played().frame.view = None;
        Self { stage, voice }
    }

    fn at_song_radius() -> Self {
        let mut listener = Self::before_the_first_view();
        listener.tick(SONG_RADIUS, TICK);
        listener
    }

    fn look_from_distance(&mut self, distance: f32) -> p2_unreal::PlayerView {
        let location = p2_math::Vector::from(SINGER_AT) - p2_math::Vector::new(distance, 0.0, 0.0);
        p2_unreal::PlayerView { actor: Some(viewer()), ..self.stage.view_at(location) }
    }

    fn tick(&mut self, distance: f32, step: f32) -> f32 {
        let view = Some(self.look_from_distance(distance));
        self.present(VmFrame { steps: 1, step, view, ..Default::default() })
    }

    fn present(&mut self, frame: VmFrame) -> f32 {
        let played = self.stage.played();
        played.ready = Some(frame);
        assert!(played.present(0), "the frame is presented");
        self.pitch()
    }

    fn pitch(&mut self) -> f32 {
        self.stage.mix(self.voice, 0.0)[1]
    }

    fn set_velocity(&mut self, actor: ObjectId, along_x: f32) {
        self.stage.played().natives.put_word(actor, p2_unreal::classes::Actor::Velocity, along_x.to_bits());
    }
}

#[track_caller]
fn assert_approach(pitch: f32) {
    assert!(close(pitch, APPROACH_PITCH), "expected pitch {APPROACH_PITCH}, heard {pitch}");
}

#[test]
fn a_camera_moving_towards_a_still_source_raises_its_pitch() {
    let mut listener = Listener::at_song_radius();
    assert_approach(listener.tick(SONG_RADIUS - APPROACH_STEP, TICK));
}

#[test]
fn a_source_moving_towards_a_still_camera_raises_its_pitch() {
    let mut listener = Listener::at_song_radius();
    listener.set_velocity(singer(), -APPROACH_SPEED);
    assert_approach(listener.tick(SONG_RADIUS, TICK));
}

#[test]
fn the_view_actors_velocity_does_not_move_a_still_camera() {
    let mut listener = Listener::at_song_radius();
    listener.set_velocity(viewer(), APPROACH_SPEED);
    assert_eq!(listener.tick(SONG_RADIUS, TICK), 1.0);
}

#[test]
fn the_first_view_has_no_velocity() {
    let mut listener = Listener::before_the_first_view();
    assert_eq!(listener.tick(SONG_RADIUS, LONGEST_TICK), 1.0);
    assert_approach(listener.tick(SONG_RADIUS - APPROACH_STEP, TICK));
}

#[test]
fn a_missing_view_silences_doppler_until_two_views_follow_each_other() {
    let mut listener = Listener::at_song_radius();
    assert_approach(listener.tick(SONG_RADIUS - APPROACH_STEP, TICK));
    assert_eq!(listener.present(VmFrame { steps: 1, step: TICK, ..Default::default() }), 1.0);
    assert_eq!(listener.tick(SONG_RADIUS / 2.0, LONGEST_TICK), 1.0);
    assert_approach(listener.tick(SONG_RADIUS / 2.0 - APPROACH_STEP, TICK));
}

#[test]
fn the_speed_limit_applies_to_the_source_and_camera_together() {
    for (source, camera, expected) in [(0.0, 2.0, 1.0), (-1.0, 1.0, 1.0), (1.0, 2.0, APPROACH_PITCH), (2.0, 2.0, 1.0)] {
        let mut listener = Listener::at_song_radius();
        listener.set_velocity(singer(), source * APPROACH_SPEED);
        let pitch = listener.tick(SONG_RADIUS - camera * APPROACH_STEP, TICK);
        assert!(close(pitch, expected), "source {source} and camera {camera} gave pitch {pitch}, expected {expected}");
    }
}

#[test]
fn a_quiet_update_keeps_the_camera_velocity() {
    let mut listener = Listener::at_song_radius();
    listener.tick(SONG_RADIUS - APPROACH_STEP, TICK);
    let played = listener.stage.played();
    assert!(!played.present(0), "no frame is ready");
    played.frame.step = 0.0;
    assert_approach(listener.pitch());
}

#[test]
fn a_paused_camera_stops_shifting_the_pitch() {
    let mut listener = Listener::at_song_radius();
    listener.set_velocity(viewer(), APPROACH_SPEED);
    listener.tick(SONG_RADIUS - APPROACH_STEP, TICK);
    assert_eq!(listener.tick(SONG_RADIUS - APPROACH_STEP, TICK), 1.0);
}

#[test]
fn very_short_and_long_frames_use_the_device_time_limits() {
    for (elapsed, used) in [(0.00001, 0.0001), (2.0, LONGEST_TICK)] {
        let mut listener = Listener::before_the_first_view();
        listener.tick(2.0 * SONG_RADIUS, TICK);
        assert_approach(listener.tick(2.0 * SONG_RADIUS - APPROACH_SPEED * used, elapsed));
    }
}

#[test]
fn a_frame_of_several_steps_spreads_the_movement_over_all_of_them() {
    let mut listener = Listener::at_song_radius();
    let view = Some(listener.look_from_distance(SONG_RADIUS - 3.0 * APPROACH_STEP));
    assert_approach(listener.present(VmFrame { steps: 3, step: 3.0 * TICK, view, ..Default::default() }));
}
