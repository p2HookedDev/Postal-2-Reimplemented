use super::Event::*;
use super::{EVENT_NAMES, PROBE_NAMES, probe_bit};

#[test]
fn each_event_name_is_its_variant_and_keeps_its_probe_bit() {
    let all = super::Event::ALL;
    assert_eq!(all.len(), EVENT_NAMES.len());
    for (index, event) in all.into_iter().enumerate() {
        let name = EVENT_NAMES[index];
        assert_eq!(event as usize, index);
        assert_eq!(format!("{event:?}"), name);
        let exact = PROBE_NAMES.iter().position(|&probe| probe == name).map(|bit| bit as u32);
        assert_eq!(probe_bit(name), exact, "{name}");
    }
    assert_eq!(probe_bit(EVENT_NAMES[Touch as usize]), Some(13));
    assert_eq!(probe_bit(EVENT_NAMES[PhysicsVolumeChange as usize]), Some(12));
    assert_eq!(probe_bit(EVENT_NAMES[NotifyHeadVolumeChange as usize]), Some(51));
}
