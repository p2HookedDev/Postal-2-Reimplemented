use super::*;

const MOVE: i32 = 2;

fn start_moving(vm: &mut Vm<Arc<Loader>>, actor: ObjectId) {
    let idle = vm.intern(IDLE);
    channel_call(vm, actor, PARAMS, [Int(MOVE), Float(1.0), Float(0.0), Float(0.0), Name(NameId::NONE), Bool(false)]);
    channel_call(vm, actor, LOOP, [Name(idle), Float(1.0), Float(0.25), Int(MOVE)]);
}

type Layers = (Option<(NameId, f32)>, Vec<(NameId, f32, f32)>);

fn drawn(vm: &mut Vm<Arc<Loader>>, actor: ObjectId) -> Layers {
    let pose = vm.pose_sample(actor).unwrap();
    let base = pose.base.map(|base| (base.sequence, base.frame));
    (base, pose.blends.iter().map(|(channel, alpha, _)| (channel.sequence, channel.frame, *alpha)).collect())
}

#[test]
fn a_movement_loop_without_a_base_clip_tweens_in_wraps_and_stays_drawn() {
    let (mut vm, actor, _, _) = channel_fixture("channel-move-alone");
    let idle = vm.intern(IDLE);
    assert!(vm.store.set(actor, ENDED, Int(-1)));
    start_moving(&mut vm, actor);
    for (delta, frame, ended) in [(0.125, 0.0, -1), (0.125, 0.0, -1), (0.25, 0.25, -1), (0.5, 0.75, -1), (0.25, 0.0, MOVE), (0.25, 0.25, MOVE)] {
        vm.update_animation(actor, delta).unwrap();
        assert_eq!(drawn(&mut vm, actor), (None, vec![(idle, frame, 1.0)]));
        assert_eq!(vm.store.get(actor, ENDED), Some(Int(ended)));
        assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(0)]), Some(Bool(false)));
        assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(MOVE)]), Some(Bool(true)));
    }
}

#[test]
fn movement_returns_over_a_finished_base_clip_that_had_replaced_it() {
    for (interrupt, frames) in [(None, [0.625, 0.75]), (Some(STOP), [0.0, 0.125]), (Some(AT), [0.0, 0.125])] {
        let (mut vm, actor, _, _) = channel_fixture(&format!("channel-move-{}", interrupt.unwrap_or("Kept")));
        let [idle, step] = [IDLE, STEP].map(|name| vm.intern(name));
        assert!(vm.store.set(actor, ENDED, Int(-1)));
        start_moving(&mut vm, actor);
        vm.update_animation(actor, 0.5).unwrap();
        assert_eq!(drawn(&mut vm, actor), (None, vec![(idle, 0.25, 1.0)]));

        channel_call(&mut vm, actor, BLEND, [Int(MOVE), Float(0.0), Float(0.0)]);
        channel_call(&mut vm, actor, AT, [Name(step), Float(1.0), Float(0.0), Int(0), Float(0.5)]);
        for (frame, ended) in [(0.625, -1), (0.75, 0)] {
            vm.update_animation(actor, 0.0625).unwrap();
            assert_eq!(drawn(&mut vm, actor), (Some((step, frame)), vec![]));
            assert_eq!(vm.store.get(actor, ENDED), Some(Int(ended)));
        }

        match interrupt {
            Some(AT) => channel_call(&mut vm, actor, AT, [Name(idle), Float(1.0), Float(0.0), Int(MOVE), Float(0.375)]),
            Some(stop) => channel_call(&mut vm, actor, stop, []),
            None => None,
        };
        start_moving(&mut vm, actor);
        for (delta, frame) in [0.25, 0.125].into_iter().zip(frames) {
            vm.update_animation(actor, delta).unwrap();
            assert_eq!(drawn(&mut vm, actor), (Some((step, 0.75)), vec![(idle, frame, 1.0)]), "{interrupt:?}");
            assert_eq!(channel_call(&mut vm, actor, PLAYING, [Int(MOVE)]), Some(Bool(true)));
        }
    }
}
