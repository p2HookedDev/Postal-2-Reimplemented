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
#[path = "../../p2-tests/unit/p2-unreal/script_hooks.rs"]
mod tests;
