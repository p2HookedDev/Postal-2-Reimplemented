pub(crate) use p2_assets::EDrawType;
pub use p2_handoff::{ERenderStyle, FluidType};

use crate::{LoaderRef, ObjectId, Vm};
use crate::classes;

const DT_NONE: u8 = 0;

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum EPhysics or None {
        None = 0,
        Walking = 1,
        Falling = 2,
        Swimming = 3,
        Flying = 4,
        Rotating = 5,
        Projectile = 6,
        Interpolating = 7,
        MovingBrush = 8,
        Spider = 9,
        Trailer = 10,
        Ladder = 11,
        RootMotion = 12,
        Karma = 13,
        KarmaRagDoll = 14,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ENetMode or None {
        Standalone = 0,
        DedicatedServer = 1,
        ListenServer = 2,
        Client = 3,
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn net_mode(&self) -> Option<ENetMode> {
        self.level.map_or(Some(ENetMode::Standalone), |level| ENetMode::from_byte(self.store.read_or(level, classes::LevelInfo::NetMode, 0u8)))
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum EHingeType or None {
        Normal = 0,
        Springy = 1,
        Motor = 2,
        Controlled = 3,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub enum ESoundOcclusion or Self::Default {
        #[default]
        Default = 0,
        None = 1,
        Bsp = 2,
        StaticMeshes = 3,
        All = 4,
    }
}

impl ESoundOcclusion {
    pub fn checks_fast_line(self) -> bool {
        matches!(self, Self::Default | Self::Bsp | Self::All)
    }

    pub fn checks_world_line(self) -> bool {
        matches!(self, Self::StaticMeshes | Self::All)
    }

    pub fn of<L: LoaderRef>(vm: &Vm<L>, actor: Option<ObjectId>) -> Self {
        actor.map_or(Self::Default, |actor| Self::from_byte(vm.store.read_or(actor, classes::Actor::SoundOcclusion, 0u8)))
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd)]
    pub(crate) enum ENetRole or None {
        SimulatedProxy = 2,
        AutonomousProxy = 3,
        Authority = 4,
    }
}

impl<L: LoaderRef> Vm<L> {

    pub fn draw_type_of(&self, actor: ObjectId) -> Option<EDrawType> {
        EDrawType::from_byte(self.store.read_or(actor, classes::Actor::DrawType, DT_NONE))
    }

    pub fn drawn_type(&self, actor: ObjectId) -> Option<EDrawType> {
        self.draw_type_of(actor).filter(|_| !self.store.read_or(actor, classes::Actor::bCorona, false))
    }

    pub fn filter_corona(&mut self, actor: ObjectId) {
        if self.store.read_or(actor, classes::Actor::bCorona, false) && self.store.read_or(actor, classes::Actor::DrawType, DT_NONE) != DT_NONE {
            self.store.set(actor, classes::Actor::DrawType, crate::Value::Byte(DT_NONE));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum EProbe {
    Touch = 13,
    AnimEnd = 24,
    MayFall = 33,
    Tick = 36,
    SeePlayer = 40,
    EnemyNotVisible = 41,
    HearNoise = 42,
    UpdateEyeHeight = 43,
    SeeMonster = 44,
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ESAStatus or None {
        Waiting = 0,
        Running = 1,
        Ending = 2,
        Expired = 3,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum EPathStyle or None {
        Linear = 0,
        Bezier = 1,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ESceneProp or None {
        LetPlayerSkip = 0,
        Looping = 1,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ECamOrientation or None {
        LookAtActor = 1,
        FacePath = 2,
        Interpolate = 3,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum EInputAction {
    Press = 1,
    Release = 3,
    Axis = 4,
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/enums.rs"]
mod tests;
