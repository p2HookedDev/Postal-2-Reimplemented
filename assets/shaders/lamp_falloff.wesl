// Half of retail's point light curve 2a^3 - 3a^2 + 1; each caller squares x its own way and keeps its rounding.
fn lamp_radial(x: f32, x2: f32) -> f32 {
    return 1.0 - x2 * (3.0 - 2.0 * x);
}

fn spot_cone(share: f32) -> f32 {
    let clamped = saturate(share);
    return clamped * clamped;
}
