const DISPLAY_GAMMA: f32 = 2.2;

fn to_display(linear: vec3<f32>) -> vec3<f32> {
    return pow(max(linear, vec3(0.0)), vec3(1.0 / DISPLAY_GAMMA));
}

fn to_linear(display: vec3<f32>) -> vec3<f32> {
    return pow(max(display, vec3(0.0)), vec3(DISPLAY_GAMMA));
}

const BLOOD_BODY: vec3<f32> = vec3(0.114, 0.0006, 0.0006);
const BLOOD_SIGMA: vec3<f32> = vec3(30.0, 420.0, 400.0);
const BLOOD_THIN_GAIN: f32 = 0.5;
const BLOOD_DEEP_GAIN: f32 = 0.2;

fn blood_body(t: f32) -> vec3<f32> {
    return BLOOD_BODY * mix(BLOOD_THIN_GAIN, BLOOD_DEEP_GAIN, smoothstep(0.0, 1.0, t));
}
