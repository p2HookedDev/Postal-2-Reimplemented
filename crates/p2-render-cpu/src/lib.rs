#![forbid(unsafe_code)]

mod actor_lights;
pub mod corona;
mod flipbook;
mod light_map;
mod lighting;
mod procedural;
mod zones;

pub use actor_lights::{Walls, leaf_lights, leaves_ambient, relevant_lights};
pub use lighting::{LightEffect, LightType, MAX_HARDWARE_LIGHTS,
    HardwareKind, HardwareLight, LightClock, MeshLight, MeshPlacement, actor_ambient, ambient_glow, hardware_ambient, hsv_color, instance_fits,
    VertexLight, needs_relight, static_mesh_light, static_mesh_lighting,
};
pub use flipbook::FlipbookClock;
pub use light_map::{light_map_texels, runtime_atlas};
pub use procedural::{WetClock, WetSim};
pub use zones::{AntiportalActor, Plane, VisibleZones, ZonePortals};
