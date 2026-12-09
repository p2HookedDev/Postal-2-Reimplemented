//! Plain types and pure helpers the VM hands to the host and the renderer, free of the VM and of Bevy.

#![forbid(unsafe_code)]

mod actor_fx;
mod canvas;
mod enums;
pub mod portal;
pub mod projector;
mod screen;
mod script_trace;
mod show;
mod window;

pub use actor_fx::{FluidHit, HeadLoss, PersonHit};
pub use canvas::{CanvasItem, SlotPlan, call_slots, slot_plans};
pub use enums::{ERenderStyle, FluidType};
pub use portal::{orthogonal_rotation, warp_clip_plane, warp_view};
pub use screen::{CameraEffect, Flash, MotionBlur, Overlay, ScreenEffects, Title};
pub use script_trace::{FunctionTime, LoggedCall, ScriptFrame, Slice};
pub use show::{RenderMode, SHOW_ACTORS, SHOW_CORONAS, SHOW_FOG, SHOW_PARTICLES, SHOW_SKY, SHOW_TERRAIN, show_bit_on};
pub use window::{VideoMode, WindowRequest};

pub const DEFAULT_FOV: f32 = 85.0;
/// Our own `Modern*` settings stay in the Direct3D device's section whatever device the system ini names, so choosing
/// another device keeps them.
pub const MODERN_SETTINGS_SECTION: &str = "D3DDrv.D3DRenderDevice";
pub const NEAR_CLIPPING_PLANE: f32 = 5.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct NameId(pub u32);

impl NameId {
    pub const NONE: Self = Self(0);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId(pub u32);

impl ObjectId {
    pub const fn from_index(index: u32) -> Self {
        Self(index)
    }
}
