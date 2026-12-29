use super::*;

#[test]
fn full_control_lists_reject_edits_before_searching_for_a_name() {
    let mut entries = Vec::new();
    for id in 1..=256 {
        assert!(control_slot(&mut entries, NameId(id), || id).is_some());
    }
    assert!(control_slot(&mut entries, NameId(1), || 0).is_none());
    assert!(control_slot(&mut entries, NameId(257), || 0).is_none());
}

#[test]
fn twist_and_script_rotation_on_one_bone_share_one_entry() {
    let bone = NameId(3);
    let mut controls = Vec::new();
    for (yaw, alpha) in [(-1200, 1.0), (3000, 0.5)] {
        if let Some(entry) = control_slot(&mut controls, bone, || BoneControl::new(bone)) {
            (entry.rotation, entry.rotation_alpha) = (Rotator::from([0, yaw, 0]), alpha);
        }
    }
    assert_eq!(controls.len(), 1);
    assert_eq!((controls[0].1.rotation, controls[0].1.rotation_alpha), (Rotator::from([0, 3000, 0]), 0.5));
}
