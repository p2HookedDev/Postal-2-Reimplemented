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

    /// A corona actor shows its corona alone, never its mesh or sprite.
    pub fn drawn_type(&self, actor: ObjectId) -> Option<EDrawType> {
        self.draw_type_of(actor).filter(|_| !self.store.read_or(actor, classes::Actor::bCorona, false))
    }

    /// A corona actor the view filter meets keeps `DT_None` as its draw type from then on.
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
mod tests {
    use super::*;

    #[test]
    fn bytes_round_trip_and_unknown_ones_read_as_none() {
        for byte in 0..=14 {
            assert_eq!(EPhysics::from_byte(byte).map(|physics| physics as u8), Some(byte));
        }
        assert_eq!(EPhysics::from_byte(15), None);
        for byte in [1, 2, 8, 10, 11] {
            assert_eq!(EDrawType::from_byte(byte).map(|draw_type| draw_type as u8), Some(byte));
        }
        assert_eq!(EDrawType::from_byte(0), None);
    }

    #[test]
    fn every_variant_round_trips_through_from_byte() {
        for &physics in EPhysics::ALL {
            assert_eq!(EPhysics::from_byte(physics as u8), Some(physics));
        }
        for &occlusion in ESoundOcclusion::ALL {
            assert_eq!(ESoundOcclusion::from_byte(occlusion as u8), occlusion);
        }
        assert_eq!(ESoundOcclusion::from_byte(5), ESoundOcclusion::Default);
        for &role in ENetRole::ALL {
            assert_eq!(ENetRole::from_byte(role as u8), Some(role));
        }
        for &status in ESAStatus::ALL {
            assert_eq!(ESAStatus::from_byte(status as u8), Some(status));
        }
        for &orientation in ECamOrientation::ALL {
            assert_eq!(ECamOrientation::from_byte(orientation as u8), Some(orientation));
        }
        for &style in EPathStyle::ALL {
            assert_eq!(EPathStyle::from_byte(style as u8), Some(style));
        }
        for &prop in ESceneProp::ALL {
            assert_eq!(ESceneProp::from_byte(prop as u8), Some(prop));
        }
    }

    #[test]
    fn a_corona_actor_draws_nothing_and_the_filter_writes_dt_none() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Actor", None);
        package.property(class, "bCorona", PropertyType::Bool, 0);
        package.property(class, "DrawType", PropertyType::Byte, 0);
        let dir = package.write_to_temp("corona-drawn-type").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let [lamp, sign] = [(); 2].map(|()| vm.new_object(class, None));
        for actor in [lamp, sign] {
            vm.store.set(actor, classes::Actor::DrawType, crate::Value::Byte(EDrawType::StaticMesh as u8));
            vm.filter_corona(actor);
        }
        vm.store.set(lamp, classes::Actor::bCorona, crate::Value::Bool(true));
        assert_eq!([lamp, sign].map(|actor| vm.drawn_type(actor)), [None, Some(EDrawType::StaticMesh)]);
        assert_eq!(vm.draw_type_of(lamp), Some(EDrawType::StaticMesh));
        for actor in [lamp, sign] {
            vm.filter_corona(actor);
        }
        assert_eq!([lamp, sign].map(|actor| vm.draw_type_of(actor)), [None, Some(EDrawType::StaticMesh)]);
    }
}
