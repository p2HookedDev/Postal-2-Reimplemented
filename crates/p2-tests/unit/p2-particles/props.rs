use super::*;

#[test]
fn initialized_capacity_sets_the_particle_pool_and_the_refill_rate() {
    use crate::{Emitter, EmitterSettings, FirstUpdate};
    for (initialized, allocated, slots) in [(false, Some(0), 2), (true, Some(0), 0), (true, Some(4), 4), (true, None, 2)] {
        let props = EmitterProperties::from_lookup(|name| match name {
            "Initialized" => Some(PropertyValue::Bool(initialized)),
            "MaxParticles" => Some(PropertyValue::Int(2)),
            "MaxActiveParticles" => allocated.map(PropertyValue::Int),
            _ => None,
        });
        let mut sim = Emitter::new(EmitterSettings::default(), vec![props], 1);
        for _ in 0..5 {
            sim.spawn_one(0, Vector::ZERO, FirstUpdate::Run);
        }
        let child = &sim.emitters()[0];
        assert_eq!(child.active_particles(), slots, "{initialized} {allocated:?}");
        assert_eq!(child.props().max_particles, 2);
        let rate = slots as f32 / child.props().lifetime_range.center();
        assert_eq!(child.flow_rate(), rate);
        sim.set_properties(0, EmitterProperties { max_particles: 6, ..Default::default() });
        assert_eq!(sim.emitters()[0].flow_rate(), rate);
        for (limit, expected) in [(0, 0.0), (6, if slots > 0 { 40.0 } else { 0.0 })] {
            sim.set_properties(0, EmitterProperties { max_particles: limit, particles_per_second: 40.0, ..Default::default() });
            assert_eq!(sim.emitters()[0].flow_rate(), expected);
        }
    }
}

#[test]
fn scale_keys_keep_script_order_and_distinct_defaults_for_missing_values() {
    use PropertyValue::{Array, Float, Struct};

    let props = EmitterProperties::from_lookup(|name| match name {
        "SizeScale" => Some(Array(vec![Struct(vec![Float(0.75), Float(2.5)]), Struct(vec![Float(0.25)]), Struct(Vec::new())])),
        "ColorScale" => Some(Array(vec![Struct(vec![Float(0.25)]), Struct(Vec::new())])),
        _ => None,
    });
    assert_eq!(props.size_scale, [SizeKey { time: 0.75, size: 2.5 }, SizeKey { time: 0.25, size: 0.0 }, SizeKey { time: 0.0, size: 0.0 }]);
    assert_eq!(props.color_scale, [ColorKey { time: 0.25, color: [255; 4] }, ColorKey { time: 0.0, color: [255; 4] }]);
}

#[test]
fn lookup_overrides_defaults() {
    let lookup = |name: &str| match name {
        "MaxParticles" => Some(PropertyValue::Int(30)),
        "StartSizeRange" => Some(PropertyValue::Struct(
            [(5.0, 10.0), (6.0, 11.0), (7.0, 12.0)]
                .map(|(min, max)| PropertyValue::Struct(vec![PropertyValue::Float(min), PropertyValue::Float(max)]))
                .to_vec(),
        )),
        "ColorScale" => Some(PropertyValue::Array(vec![PropertyValue::Struct(vec![
            PropertyValue::Float(0.5),
            PropertyValue::Struct([10, 20, 30, 40].map(PropertyValue::Int).to_vec()),
        ])])),
        "DrawStyle" | "KillPending" => Some(PropertyValue::Int(1)),
        _ => None,
    };
    let p = EmitterProperties::from_lookup(lookup);
    assert_eq!(p.max_particles, 30);
    assert_eq!(p.start_size_range.y, Range::new(6.0, 11.0));
    assert_eq!(p.color_scale, vec![ColorKey { time: 0.5, color: [30, 20, 10, 40] }]);
    assert_eq!(p.draw_style, DrawStyle::AlphaBlend);
    assert!(p.kill_pending);
    assert_eq!(p.lifetime_range, Range::new(4.0, 4.0));
}
