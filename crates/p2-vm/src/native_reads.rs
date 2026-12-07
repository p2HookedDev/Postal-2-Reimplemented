use crate::props::{Kind, Prop};

/// How our engine reads a property that retail's own code (not its scripts) reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeRead {
    /// Re-read by the host whenever a script writes it.
    Drawn,
    /// Re-read by the host every game tick.
    Tick,
    /// Read once, when the map loads or the actor appears.
    Load,
    /// Read by our natives inside the VM.
    Vm,
    /// Retail's game never reads it: the editor, path building or the lighting bake does.
    Editor,
    /// Retail reads it and we do not yet; the text says where retail reads it.
    Gap(&'static str),
}

impl NativeRead {
    pub fn label(self) -> &'static str {
        match self {
            Self::Drawn => "drawn",
            Self::Tick => "tick",
            Self::Load => "load",
            Self::Vm => "vm",
            Self::Editor => "editor",
            Self::Gap(_) => "gap",
        }
    }
}

macro_rules! native_reads {
    ($($class:ident {
        drawn: [$($drawn:ident),* $(,)?],
        tick: [$($tick:ident),* $(,)?],
        load: [$($load:ident),* $(,)?],
        vm: [$($vm:ident),* $(,)?],
        editor: [$($editor:ident),* $(,)?],
        gap: [$($gap:ident => $reader:literal),* $(,)?] $(,)?
    })*) => {
        /// Each row names the native class that declares the property; its subclasses share the row.
        pub const NATIVE_READS: &[(Kind, Prop, NativeRead)] = &[$(
            $((Kind::$class, Prop::$drawn, NativeRead::Drawn),)*
            $((Kind::$class, Prop::$tick, NativeRead::Tick),)*
            $((Kind::$class, Prop::$load, NativeRead::Load),)*
            $((Kind::$class, Prop::$vm, NativeRead::Vm),)*
            $((Kind::$class, Prop::$editor, NativeRead::Editor),)*
            $((Kind::$class, Prop::$gap, NativeRead::Gap($reader)),)*
        )*];

        pub(crate) const DRAWN: &[Prop] = &[$($(Prop::$drawn,)*)*];
    };
}

// The VM's own natives read many more properties than the `vm` rows list (collision, physics, paths): those are the
// `Prop` names they use. A `vm` row records a property that was a gap before.
native_reads! {
    Actor {
        drawn: [
            Location, Rotation, DrawScale, DrawScale3D, PrePivot, Velocity, Owner, bDeleteMe, bHidden, bOwnerNoSee,
            bOnlyOwnerSee, Base, AttachmentBone, RelativeLocation, RelativeRotation, Mesh, StaticMesh, Skins, DrawType,
            bUnlit, AmbientGlow, MaxLights, StaticMeshInstance, bCollideActors, bBlockActors, ForcedVisibilityZoneTag,
            bStatic, bAcceptsProjectors, Texture, Style, Tag, bCorona, CullDistance,
            // Script classes whose effects the renderer draws itself: fluids and burning.
            MyType, bOnFire,
            bUseLightingFromBase,
        ],
        tick: [
            LightType, LightHue, LightSaturation, LightRadius, LightPeriod, LightPhase, LightEffect, LightBrightness,
            LightCone, bDynamicLight, bSpecialLit, AmbientSound, SoundRadius, SoundVolume, SoundPitch, SoundOcclusion,
        ],
        // Only the editor sets bLightChanged and its bake clears it, and no game script changes StaticMeshLOD; the rest are
        // script classes again: explosions and splats.
        load: [bLightChanged, StaticMeshLOD, AntiPortal, LifeSpan, ExplosionRadius, ExplosionMag, UseLife],
        vm: [AttachTag, bShouldBaseAtStartup],
        editor: [bStaticLighting, ColLocation, bHiddenEd, bHiddenEdGroup, bEdShouldSnap, bPathColliding, bDirectional],
        gap: [],
    }
    Pawn { drawn: [Controller], tick: [], load: [], vm: [], editor: [], gap: [] }
    Controller { drawn: [bIsPlayer], tick: [], load: [], vm: [], editor: [], gap: [] }
    LevelInfo { drawn: [TimeDilation], tick: [], load: [], vm: [], editor: [bPathsRebuilt], gap: [] }
    Emitter { drawn: [Emitters], tick: [], load: [], vm: [], editor: [], gap: [] }
    ParticleEmitter {
        drawn: [Disabled],
        tick: [],
        load: [],
        vm: [],
        editor: [ResetAfterChange],
        gap: [],
    }
    BeamEmitter {
        drawn: [],
        tick: [],
        load: [BranchProbability, BranchSpawnAmountRange, LinkupLifetime, BranchEmitter],
        vm: [],
        editor: [],
        gap: [],
    }
    Combiner {
        drawn: [Material1, Material2, Mask, CombineOperation, AlphaOperation, InvertMask, Modulate2X, Modulate4X],
        tick: [],
        load: [],
        vm: [],
        editor: [],
        gap: [],
    }
    Light { drawn: [], tick: [], load: [MinCoronaSize, MaxCoronaSize], vm: [], editor: [], gap: [] }
    ZoneInfo {
        drawn: [],
        tick: [bDistanceFog, DistanceFogColor, DistanceFogStart, DistanceFogEnd],
        load: [AmbientHue, AmbientSaturation, AmbientBrightness],
        vm: [],
        editor: [bFogZone],
        gap: [],
    }
    WarpZoneInfo {
        drawn: [],
        tick: [],
        load: [],
        vm: [],
        editor: [],
        gap: [iWarpZone => "the BSP walk finds the warp zone's sub-scene by this zone number; warp portals are not drawn yet"],
    }
    Projector {
        drawn: [],
        tick: [],
        load: [
            ProjTexture, MaxTraceDistance, FOV, FrameBufferBlendingOp, MaterialBlendingOp, bProjectBSP, bProjectTerrain,
            bProjectStaticMesh, bProjectActor, bProjectOnUnlit, ProjectTag, bGradient, GradientTexture, bClipBSP,
        ],
        vm: [],
        editor: [bProjectOnParallelBSP, bProjectOnAlpha],
        gap: [bProjectParticles => "an emitter puts up to four projectors whose box meets its bounds on its particles"],
    }
    Mover {
        drawn: [],
        tick: [],
        load: [],
        vm: [],
        editor: [SavedPos, SavedRot, WorldRaytraceKey, BrushRaytraceKey, bAutoDoor, bDynamicLightMover],
        gap: [],
    }
    NavigationPoint { drawn: [], tick: [], load: [], vm: [], editor: [ProscribedPaths, ForcedPaths, bPathsChanged], gap: [] }
    Brush { drawn: [], tick: [], load: [], vm: [], editor: [MainScale, PostScale], gap: [] }
    KConstraint { drawn: [], tick: [KForceThreshold], load: [bKDisableCollision], vm: [KStiffness], editor: [], gap: [] }
    Pickup { drawn: [], tick: [], load: [], vm: [], editor: [bAmbientGlow], gap: [] }
    FluidSurfaceInfo {
        drawn: [],
        tick: [],
        load: [],
        vm: [],
        editor: [TestRipple, TestRippleSpeed, TestRippleRadius, TestRippleStrength, ClampTerrain],
        gap: [],
    }
    TexRotator { drawn: [], tick: [], load: [OscillationRate], vm: [], editor: [], gap: [] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_property_has_one_row_per_class() {
        for (index, &(class, property, _)) in NATIVE_READS.iter().enumerate() {
            assert!(!NATIVE_READS[index + 1..].iter().any(|&(other, again, _)| (other, again) == (class, property)), "{class:?}.{property:?} twice");
        }
    }

    #[test]
    fn the_drawn_list_is_the_drawn_rows() {
        let rows = NATIVE_READS.iter().filter(|&&(.., read)| read == NativeRead::Drawn).count();
        assert_eq!(DRAWN.len(), rows);
    }
}
