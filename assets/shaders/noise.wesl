fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

fn unit_of(h: u32) -> f32 {
    return f32(h >> 8u) / 16777216.0;
}

fn lattice_of(c: vec2<i32>) -> f32 {
    return unit_of(pcg(bitcast<u32>(c.x) ^ pcg(bitcast<u32>(c.y))));
}

fn shape_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let c = vec2<i32>(cell);
    let f = p - cell;
    let t = f * f * (3.0 - 2.0 * f);
    let low = mix(lattice_of(c), lattice_of(c + vec2(1, 0)), t.x);
    let high = mix(lattice_of(c + vec2(0, 1)), lattice_of(c + vec2(1, 1)), t.x);
    return mix(low, high, t.y);
}
