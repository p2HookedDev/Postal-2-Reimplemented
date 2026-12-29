use super::*;

mod shown_route;

#[test]
fn canvas_interpolation_tracks_each_occurrence_and_forgets_a_replaced_mesh() {
    let actor = ObjectId::from_index(7);
    let animation = Arc::new(PlayedAnimation {
        path: "Moves.Hand".into(),
        animation: Arc::new(MeshAnimation { version: 0, bones: vec![], sequences: vec![] }),
        bone_names: Vec::new(),
        sequences: HashMap::new(),
    });
    let channel = |time| ChannelPose { animation: Arc::clone(&animation), sequence: 0, time, looping: false, tween: None };
    let frame = |swap: bool| {
        let mut frame = VmFrame::default();
        let draws = [0.0, 0.4, 0.6, 0.2, 0.1].into_iter().enumerate().map(|(call, time)| {
            let path = if swap && call == 2 { "Rifle" } else { "Hands" };
            let model = Arc::new(CanvasMesh { path: path.into(), skins: vec![], static_mesh: false, unlit: false });
            let pose = ActorPose {
                base: Some(channel(time)), blends: vec![], scales: vec![], controls: vec![], directions: vec![], root_pin: None, vertex: None,
            };
            let place = p2_render::lighting::actor_light::ActorPlace { location: Vector::ZERO, rotation: Rotator::ZERO, glow: 0 };
            let root = (call >= 3).then_some((ObjectId::from_index(1), usize::from(swap && call == 3)));
            ((actor, call), CanvasDraw { root, children: Vec::new(), place, model: Some(model), effect: None, pre_pivot: Vector::ZERO, pose: Some(Box::new(pose)), ragdoll: None })
        });
        frame.hud.draws = Arc::new(draws.collect());
        frame
    };
    let mut shown = Shown::default();
    shown.tick(&frame(false), &frame(true), &FxHashMap::default(), &mut FxHashSet::default());
    shown.glide = Glide { to_mid: 1.0, to_newest: 0.5 };
    let next = channel(0.8);
    for (call, expected) in [0.4, 0.6, 0.8, 0.8, 0.45].into_iter().enumerate() {
        assert!((shown.canvas_time((actor, call), 0, &next) - expected).abs() < 1e-6);
    }
    assert_eq!(shown.channel_time(actor, 0, &next), 0.8);
    shown.tick(&frame(true), &VmFrame::default(), &FxHashMap::default(), &mut FxHashSet::default());
    assert!(shown.canvas_from.is_empty());
}

#[test]
fn ragdoll_glides_kept_in_place_match_glides_made_anew() {
    let bones = |x: f32, count: usize| (0..count).map(|i| Frame { axes: [[1.0, x, 0.0], [0.0, 1.0, x], [x, 0.0, 1.0]], origin: [x, i as f32, 0.0] }).collect::<Vec<_>>();
    let frame = |entries: &[(u32, f32, usize)]| VmFrame { ragdolls: entries.iter().map(|&(id, x, count)| (ObjectId::from_index(id), bones(x, count))).collect(), ..VmFrame::default() };
    let frames = [
        frame(&[(1, 0.0, 3), (2, 0.0, 2)]),
        frame(&[(1, 1.0, 3), (2, 0.5, 2)]),
        frame(&[(1, 2.5, 3), (2, 0.7, 4)]),
        frame(&[(1, 3.0, 3), (2, 0.9, 4), (3, 1.0, 1)]),
        frame(&[(1, 4.0, 3), (3, 1.5, 1)]),
        frame(&[(1, 4.5, 3), (3, 2.0, 1)]),
    ];
    let glides = [(0.3, 0.0), (1.0, 0.4), (0.6, 0.0), (1.0, 0.9), (0.2, 0.0)].map(|(to_mid, to_newest)| Glide { to_mid, to_newest });
    let mut shown = Shown::default();
    let mut made: FxHashMap<ObjectId, [Vec<Frame>; 2]> = FxHashMap::default();
    for (pair, glide) in frames.windows(2).zip(glides) {
        let [old, new] = pair else { unreachable!() };
        made = old
            .ragdolls
            .iter()
            .filter(|(actor, bones)| new.ragdolls.get(*actor).is_some_and(|now| now.len() == bones.len()))
            .map(|(&actor, bones)| {
                let mut glided = bones.clone();
                if let Some([from, mid]) = made.get(&actor) {
                    glide.pick(&from[..], &mid[..], &bones[..], |a, b, t| glide_bones(a, b, t, &mut glided));
                }
                (actor, [glided, bones.clone()])
            })
            .collect();
        shown.glide = glide;
        shown.tick(old, new, &FxHashMap::default(), &mut FxHashSet::default());
        assert_eq!(shown.ragdoll_from, made);
    }
}

#[test]
fn the_view_and_an_actor_stand_at_the_same_shown_time() {
    let view = |x: f32| p2_unreal::PlayerView { actor: None, location: [x, 0.0, 0.0].into(), rotation: [0; 3].into(), behind: false, interpolating: false, cutscene: false, bob_time: 0.0 };
    let (old, new) = (VmFrame { view: Some(view(0.0)), ..VmFrame::default() }, VmFrame { view: Some(view(10.0)), ..VmFrame::default() });
    let mover = ObjectId::from_index(1);
    let (before, now) = (ActorSnapshot::kept_at([0.0; 3], None), ActorSnapshot::kept_at([10.0, 0.0, 0.0], None));
    let mut shown = Shown::default();
    shown.tick(&old, &new, &FxHashMap::default(), &mut FxHashSet::default());
    shown.places.changed(mover, Some(&before), &now);
    for (glide, at) in [(Glide { to_mid: 1.0, to_newest: 0.25 }, 2.5), (Glide { to_mid: 1.0, to_newest: 0.5 }, 5.0), (Glide { to_mid: 1.0, to_newest: 1.0 }, 10.0)] {
        shown.glide = glide;
        let seen = shown.view((new.view.unwrap().location, [0; 3].into())).0;
        let stands = shown.actor_place(mover, &now).unwrap().0;
        assert_eq!((seen, stands), (Vector::from([at, 0.0, 0.0]), Vector::from([at, 0.0, 0.0])));
    }
}

fn eye_and_behind() -> [p2_unreal::PlayerView; 2] {
    let (location, turned) = (Vector::new(100.0, -40.0, 72.0), Rotator::new(60000, 8192 + 32768, 0));
    let eye = p2_unreal::PlayerView { actor: Some(ObjectId::from_index(1)), location, rotation: Rotator::new(0, 8192, 0), behind: false, interpolating: false, cutscene: false, bob_time: 0.0 };
    [eye, p2_unreal::PlayerView { location: location - turned.vector() * 166.0, rotation: turned, behind: true, ..eye }]
}

fn tick_view(shown: &mut Shown, [old, new]: [p2_unreal::PlayerView; 2]) {
    let [old, new] = [old, new].map(|view| VmFrame { view: Some(view), ..VmFrame::default() });
    shown.tick(&old, &new, &FxHashMap::default(), &mut FxHashSet::default());
}

#[test]
fn a_view_that_changes_shot_shows_its_new_place_at_once_however_near() {
    let [eye, behind] = eye_and_behind();
    let near = eye.location + Vector::new(10.0, 0.0, 0.0);
    let other_target = p2_unreal::PlayerView { actor: Some(ObjectId::from_index(2)), location: near, ..eye };
    let cutscene = p2_unreal::PlayerView { location: near, interpolating: true, cutscene: true, ..eye };
    for (name, other) in [("behind", behind), ("another target", other_target), ("a cutscene", cutscene)] {
        for [old, new] in [[eye, other], [other, eye]] {
            assert!((new.location - old.location).size() < GLIDE_REACH, "{name}: the distance alone does not cut");
            let place = (new.location, new.rotation);
            let mut shown = Shown::default();
            tick_view(&mut shown, [old, new]);
            for glide in [Glide { to_mid: 0.0, to_newest: 0.0 }, Glide { to_mid: 1.0, to_newest: 0.5 }] {
                shown.glide = glide;
                assert_eq!(shown.view(place), place, "{name}");
            }
            tick_view(&mut shown, [new, new]);
            shown.glide = Glide { to_mid: 0.5, to_newest: 0.0 };
            assert_eq!(shown.view(place), place, "{name}: the next tick does not bring the old shot back");
        }
    }
}

#[test]
fn a_view_that_keeps_its_shot_glides_until_it_jumps() {
    let [eye, behind] = eye_and_behind();
    let cutscene = p2_unreal::PlayerView { interpolating: true, cutscene: true, ..eye };
    for old in [eye, behind, cutscene] {
        for (moved, glides) in [(10.0, true), (GLIDE_REACH - 1.0, true), (GLIDE_REACH + 1.0, false)] {
            let new = p2_unreal::PlayerView { location: old.location + Vector::new(moved, 0.0, 0.0), rotation: old.rotation + Rotator::new(0, 200, 0), ..old };
            let [from, to] = [old, new].map(|view| (view.location, view.rotation));
            let mut shown = Shown::default();
            tick_view(&mut shown, [old, new]);
            shown.glide = Glide { to_mid: 1.0, to_newest: 0.5 };
            assert_eq!(shown.view(to), if glides { glided(from, to, 0.5) } else { to }, "{moved} units, behind: {}, cutscene: {}", old.behind, old.cutscene);
        }
    }
}
