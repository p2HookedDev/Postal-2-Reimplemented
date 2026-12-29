@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;

@fragment
fn fragment(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let pixel = abs(vec2<f32>(dpdx(uv.x), dpdy(uv.y)));
    let footprint = pixel * vec2<f32>(textureDimensions(scene));
    if max(footprint.x, footprint.y) <= 1.001 {
        return textureSampleLevel(scene, linear_sampler, uv, 0.0);
    }

    // At 200% these land on source texel centres, a 2x2 box in linear colour.
    let a = pixel * 0.25;
    let b = vec2<f32>(a.x, -a.y);
    return 0.25 * (
        textureSampleLevel(scene, linear_sampler, uv + a, 0.0) +
        textureSampleLevel(scene, linear_sampler, uv - a, 0.0) +
        textureSampleLevel(scene, linear_sampler, uv + b, 0.0) +
        textureSampleLevel(scene, linear_sampler, uv - b, 0.0)
    );
}
