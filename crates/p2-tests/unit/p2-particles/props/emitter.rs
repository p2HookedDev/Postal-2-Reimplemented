use super::*;

#[test]
fn the_flow_rate_follows_the_simulations_spawn_rule() {
    let mut props = EmitterProperties { max_particles: 13, respawn_dead_particles: true, lifetime_range: Range { min: 0.5, max: 0.5 }, ..EmitterProperties::default() };
    assert_eq!(props.flow_rate(), 26.0);
    props.particles_per_second = 40.0;
    assert_eq!(props.flow_rate(), 40.0);
    props.disabled = true;
    assert_eq!(props.flow_rate(), 0.0);
    props = EmitterProperties { max_particles: 13, respawn_dead_particles: false, lifetime_range: Range { min: 0.5, max: 0.5 }, ..EmitterProperties::default() };
    assert_eq!(props.flow_rate(), 0.0);
}
