pub(crate) const DECAL_SHADERS: &str = concat!(
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/decal_walk.wesl")),
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_pool.wesl")),
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/projector.wesl")),
);

pub(crate) fn shader_const(source: &str, name: &str) -> f64 {
    let head = format!("const {name}:");
    let line = source.lines().map(str::trim).find(|line| line.starts_with(&head)).unwrap_or_else(|| panic!("no const {name} in the shader"));
    let value = line.split_once('=').map(|(_, value)| value.trim().trim_end_matches(';').trim()).unwrap_or_else(|| panic!("const {name} has no value"));
    let value = value.strip_suffix(['u', 'i']).unwrap_or(value);
    let parsed = match value.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).map(|bits| bits as f64).ok(),
        None => value.trim_end_matches('f').parse().ok(),
    };
    parsed.unwrap_or_else(|| panic!("const {name} = {value} is not a number"))
}
