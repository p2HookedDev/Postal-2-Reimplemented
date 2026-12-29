pub(super) fn low_sun() -> Quat {
    Quat::from_rotation_y(0.6) * Quat::from_rotation_x(-0.5)
}

pub(super) fn sun_of(light: Quat, half_widths: &[f32]) -> SunLight {
    SunLight { light: Some(light), half_widths: half_widths.to_vec() }
}

pub(super) fn eye_over(light: Quat, across: Vec2, height: f32) -> Vec3 {
    let [right, up, toward] = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| light * axis);
    let base = across.x * right + across.y * up;
    base + toward * ((height - base.y) / toward.y)
}
