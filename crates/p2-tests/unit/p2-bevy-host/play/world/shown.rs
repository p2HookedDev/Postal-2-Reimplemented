use super::*;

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
