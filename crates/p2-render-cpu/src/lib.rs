#![forbid(unsafe_code)]

mod actor_lights;
mod fire;
mod ice;
pub mod corona;
mod flipbook;
mod light_map;
mod lighting;
mod procedural;
mod wave;
mod zones;

pub use actor_lights::{Walls, leaf_lights, leaves_ambient, relevant_lights};
pub use lighting::{LightEffect, LightType, MAX_HARDWARE_LIGHTS,
    HardwareKind, HardwareLight, LightClock, MeshLight, MeshPlacement, actor_ambient, ambient_glow, hardware_ambient, hsv_color, instance_fits,
    VertexLight, needs_relight, static_mesh_light, static_mesh_lighting,
};
pub use flipbook::FlipbookClock;
pub use light_map::{light_map_texels, runtime_atlas, smoothed_shadow};
pub use fire::FireSim;
pub use ice::IceSim;
pub use procedural::{WaterSim, WetClock, WetSim};
pub use zones::{AntiportalActor, Plane, VisibleZones, ZonePortals};
