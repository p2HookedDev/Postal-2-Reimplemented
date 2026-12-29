use super::*;

#[test]
fn a_tenth_of_the_mass_takes_ten_times_the_depth() {
    let depth = |mass: Real| {
        let mut props = RigidBodyMassProps::from(MassProperties::new(Vector::ZERO, mass, Vector::splat(10.0 * mass)));
        props.update_world_mass_properties(RigidBodyType::Dynamic, &Pose::IDENTITY);
        -0.5 * inverse_effective_mass(&props, Vector::new(0.0, 0.0, -5.0), Vector::Z)
    };
    let (light, heavy) = (depth(0.1), depth(1.0));
    assert!((heavy + 0.5).abs() < 1e-5 && (light - 10.0 * heavy).abs() < 1e-4, "0.1 takes {light}, 1 takes {heavy}");
}
