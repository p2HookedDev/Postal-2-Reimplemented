use crate::bolton::BoltonHook;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScriptHook {
    TakeDamage,
    ProcessTraceHit,
    WeaponFlash,
    Bolton(BoltonHook),
    FluidHit,
    BodyLocation,
    GroundSpeed,
}

const HOOKS: [(&str, usize, ScriptHook); 10] = [
    ("IncrementFlashCount", 0, ScriptHook::WeaponFlash),
    ("TakeDamage", 5, ScriptHook::TakeDamage),
    ("ProcessTraceHit", 4, ScriptHook::ProcessTraceHit),
    ("DropBoltons", 0, ScriptHook::Bolton(BoltonHook::DropBoltons)),
    ("DestroyHeadBoltons", 0, ScriptHook::Bolton(BoltonHook::DestroyHeadBoltons)),
    ("PopOffHead", 0, ScriptHook::Bolton(BoltonHook::PopOffHead)),
    ("PinataStyleExplodeEffects", 0, ScriptHook::Bolton(BoltonHook::PinataStyleExplodeEffects)),
    ("CheckForFluidHit", 6, ScriptHook::FluidHit),
    ("ModifyDamageByBodyLocation", 6, ScriptHook::BodyLocation),
    ("SetGroundSpeedOn", 1, ScriptHook::GroundSpeed),
];

impl ScriptHook {
    pub(crate) fn of(function: &str, params: usize) -> Option<Self> {
        HOOKS.iter().find(|&&(name, least, _)| params >= least && name.eq_ignore_ascii_case(function)).map(|&(_, _, hook)| hook)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_by_name_and_parameters() {
        assert_eq!(ScriptHook::of("dropboltons", 0), Some(ScriptHook::Bolton(BoltonHook::DropBoltons)));
        assert_eq!(ScriptHook::of("TakeDamage", 5), Some(ScriptHook::TakeDamage));
        assert_eq!(ScriptHook::of("TakeDamage", 4), None);
        assert_eq!(ScriptHook::of("ProcessTraceHit", 4), Some(ScriptHook::ProcessTraceHit));
        assert_eq!(ScriptHook::of("CheckForFluidHit", 6), Some(ScriptHook::FluidHit));
        assert_eq!(ScriptHook::of("ModifyDamageByBodyLocation", 6), Some(ScriptHook::BodyLocation));
        assert_eq!(ScriptHook::of("SetGroundSpeedOn", 1), Some(ScriptHook::GroundSpeed));
        assert_eq!(ScriptHook::of("incrementflashcount", 0), Some(ScriptHook::WeaponFlash));
        assert_eq!(ScriptHook::of("Touch", 1), None);
    }
}
