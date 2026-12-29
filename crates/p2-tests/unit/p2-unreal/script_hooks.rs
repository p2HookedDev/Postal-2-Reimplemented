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
