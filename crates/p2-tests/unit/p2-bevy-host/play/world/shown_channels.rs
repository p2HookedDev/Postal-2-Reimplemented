use p2_assets::{AnalogTrack, AnimSequence, NamedBone};
use p2_bevy_assets::from_bevy;
use p2_render::world::scene::SkinJoint;

use super::*;

const TICKS: u16 = 48;
const TICK: Duration = Duration::from_nanos(SECOND / 60);
const ACTING: std::ops::Range<f32> = 16.0..32.0;
const MOVEMENT_FRAMES: f32 = 64.0;
const ACTION_FRAMES: f32 = 9.0;
const MOVEMENT_SEQUENCE: usize = 0;
const ACTION_SEQUENCE: usize = 1;
const LONGEST_DELAY: f32 = 2.0;

struct BonePath {
    start: Vec3,
    per_frame: Vec3,
}

const MOVEMENT: [BonePath; 2] = [BonePath { start: Vec3::ZERO, per_frame: Vec3::Y }, BonePath { start: Vec3::new(10.0, 0.0, 5.0), per_frame: Vec3::Z }];
const ACTION: [BonePath; 2] = [BonePath { start: Vec3::new(0.0, 0.0, 20.0), per_frame: Vec3::Z }, BonePath { start: Vec3::new(10.0, -5.0, 0.0), per_frame: Vec3::X }];

impl BonePath {
    fn at(&self, frame: f32) -> Vec3 {
        self.start + self.per_frame * frame
    }
}

fn clip(frames: f32, bones: &[BonePath; 2]) -> AnimSequence {
    let track = |path: &BonePath| AnalogTrack {
        flags: 0,
        rotations: vec![[0.0, 0.0, 0.0, 1.0]],
        positions: vec![path.at(0.0).to_array(), path.at(frames).to_array()],
        times: vec![0.0, frames],
        times_sorted: true,
    };
    AnimSequence {
        name: 0,
        groups: vec![],
        start_frame: 0,
        num_frames: frames as i32,
        rate: 60.0,
        notifies: vec![],
        root_speed: Vector::ZERO,
        track_time: frames,
        start_bone: 0,
        flags: 0,
        bone_indices: vec![],
        tracks: bones.iter().map(track).collect(),
        root_track: AnalogTrack::default(),
    }
}

fn action_frame(tick: f32) -> f32 {
    (tick - ACTING.start).clamp(0.0, ACTION_FRAMES - 1.0)
}

fn pose(animation: &Arc<PlayedAnimation>, tick: f32) -> ActorPose {
    let channel = |sequence, time, looping| ChannelPose { animation: Arc::clone(animation), sequence, time, looping, tween: None };
    let base = (tick >= ACTING.start).then(|| channel(ACTION_SEQUENCE, action_frame(tick), false));
    let movement = (!ACTING.contains(&tick)).then(|| (channel(MOVEMENT_SEQUENCE, tick, true), 1.0, Arc::from("")));
    ActorPose { base, blends: movement.into_iter().collect(), scales: vec![], controls: vec![], directions: vec![], root_pin: None, vertex: None }
}

fn check_joints(app: &App, joints: [Entity; 2], tick: f32) {
    let shown = joints.map(|joint| Vec3::from(from_bevy(app.world().get::<Transform>(joint).expect("the joint stays").translation)));
    let acting = ACTING.contains(&tick);
    let [root, child] = if acting { &ACTION } else { &MOVEMENT };
    let frame = (shown[0] - root.start).dot(root.per_frame);
    let expected = [root.at(frame), root.at(frame) + child.at(frame)];
    assert!(shown.iter().zip(expected).all(|(shown, expected)| shown.abs_diff_eq(expected, ROUNDING)), "tick {tick}, acting {acting}, got {shown:?}, expected {expected:?}");
    let [oldest, newest] = [tick - LONGEST_DELAY, tick].map(|tick| if acting { action_frame(tick) } else { tick });
    assert!((oldest - ROUNDING..=newest + ROUNDING).contains(&frame), "tick {tick}, acting {acting}, frame {frame} outside {oldest}..{newest}");
}

#[test]
fn joints_follow_movement_before_and_after_a_base_action() {
    let animation = MeshAnimation {
        version: 0,
        bones: vec![NamedBone { name: 0, flags: 0, parent: 0 }; 2],
        sequences: vec![clip(MOVEMENT_FRAMES, &MOVEMENT), clip(ACTION_FRAMES, &ACTION)],
    };
    let played = PlayedAnimation { path: "Moves.Body".into(), animation: Arc::new(animation), bone_names: vec!["b0".into(), "b1".into()], sequences: HashMap::new() };
    let route = Route { animation: Arc::new(played), ..Route::new() };
    let (jobs, inbox) = std::sync::mpsc::channel();
    let (outbox, done) = std::sync::mpsc::channel();
    let (mut app, _) = host(Ticks::PerFrame, Worker { jobs, done: Mutex::new(done) }, &route);
    let joints = [0, 1].map(|bone| app.world_mut().spawn((SkinJoint { actor: route.corpse, bone }, Transform::default())).id());
    for tick in 0..=TICKS {
        app.world_mut().resource_mut::<Time>().advance_by(TICK);
        app.world_mut().run_schedule(Update);
        if tick > 0 {
            assert!(app.world().resource::<Play>().world().is_some_and(PlayWorld::fresh_tick), "tick {tick} is presented");
            check_joints(&app, joints, f32::from(tick));
        }
        let (sim, mut job) = inbox.try_recv().expect("every frame hands off a job");
        let mut report = std::mem::take(&mut job.frame).recycle(job.batch.step);
        report.steps = job.batch.count;
        report.poses.insert(route.corpse, Some(pose(&route.animation, f32::from(tick + 1))));
        outbox.send((sim, report)).expect("the world waits for its report");
    }
}
