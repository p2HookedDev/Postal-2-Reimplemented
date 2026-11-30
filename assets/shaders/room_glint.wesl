const ROOM_KEY: vec3<f32> = vec3(-0.4, 0.6, 0.693);
const ROOM_FILL: vec3<f32> = vec3(0.6, 0.25, 0.76);
const ROOM_TOP: vec3<f32> = vec3(0.16, 0.95, -0.27);
const ROOM_FILL_SHARE: f32 = 0.35;
const ROOM_TOP_SHARE: f32 = 0.6;
const ROOM_SHARP: f32 = 48.0;

fn glint_room(r: vec3<f32>, a2: f32) -> f32 {
    let sharp = ROOM_SHARP / (1.0 + 2.0 * ROOM_SHARP * a2);
    let lamps = exp(sharp * (dot(r, ROOM_KEY) - 1.0)) + ROOM_FILL_SHARE * exp(sharp * (dot(r, ROOM_FILL) - 1.0)) + ROOM_TOP_SHARE * exp(sharp * (dot(r, ROOM_TOP) - 1.0));
    return lamps * (sharp / ROOM_SHARP);
}
