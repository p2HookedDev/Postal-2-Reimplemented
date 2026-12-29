use super::*;
use bevy::asset::uuid_handle;

const BUFFER: Handle<ShaderBuffer> = uuid_handle!("3f6b2d90-81c4-4e57-a0d3-5c19e7b8a246");

fn uploaded(buffers: &Assets<ShaderBuffer>) -> Vec<[f32; 4]> {
    buffers.get(BUFFER.id()).and_then(|buffer| buffer.cast_slice::<[f32; 4]>()).unwrap().to_vec()
}

#[test]
fn a_slot_given_back_is_taken_again_before_a_new_one() {
    let mut slots = SlotBuffer::<[f32; 4]>::new(BUFFER, 4);
    assert_eq!(slots.take(), 0);
    assert_eq!(slots.take(), 1);
    slots.free(0);
    assert_eq!(slots.take(), 0);
    assert_eq!(slots.take(), 2);
    assert_eq!(slots.used, 3);
}

#[test]
fn it_doubles_when_the_slots_run_out() {
    let mut slots = SlotBuffer::<[f32; 4]>::new(BUFFER, 2);
    for _ in 0..3 {
        slots.take();
    }
    assert_eq!(slots.records().len(), 4);
    for _ in 0..2 {
        slots.take();
    }
    assert_eq!(slots.records().len(), 8);
}

#[test]
fn it_uploads_only_what_changed() {
    let mut buffers = Assets::<ShaderBuffer>::default();
    let mut slots = SlotBuffer::<[f32; 4]>::new(BUFFER, 2);
    slots.upload(&mut buffers);
    assert_eq!(uploaded(&buffers), vec![[0.0; 4]; 2], "made at its first size");
    let slot = slots.take();
    slots.set(slot, [1.0; 4]);
    assert!(slots.dirty);
    slots.upload(&mut buffers);
    assert_eq!(uploaded(&buffers), vec![[1.0; 4], [0.0; 4]]);
    slots.set(slot, [1.0; 4]);
    assert!(!slots.dirty, "the same record again is no change");
    slots.set(9, [2.0; 4]);
    assert!(!slots.dirty, "a slot past the end is skipped");
    for _ in 0..2 {
        slots.take();
    }
    slots.upload(&mut buffers);
    assert_eq!(uploaded(&buffers).len(), 4, "a grown buffer is uploaded at its new size");
}
