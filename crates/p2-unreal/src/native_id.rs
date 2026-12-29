use crate::native::{NOT_ROUTED, Why};

const SCRIPTED_TEXTURE: &str = "ScriptedTexture";

macro_rules! natives {
    ($($group:ident: [$($name:ident),* $(,)?]),* $(,)?) => {
        #[expect(non_camel_case_types, reason = "named as the natives' declarations (`Add_IntInt`, `actorReachable`)")]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Native {
            $($($name,)*)*
        }

        pub(crate) mod group {
            $(
                #[allow(non_camel_case_types, clippy::enum_variant_names, reason = "named as the natives' declarations")]
                #[derive(Debug, Clone, Copy, PartialEq, Eq)]
                pub(crate) enum $group {
                    $($name,)*
                }

                impl From<$group> for super::Native {
                    fn from(native: $group) -> Self {
                        match native {
                            $($group::$name => Self::$name,)*
                        }
                    }
                }
            )*
        }

        pub(crate) enum NativeGroup {
            $($group(group::$group)),*
        }

        impl Native {
            #[cfg(test)]
            pub(crate) const ALL: &[Self] = &[$($(Self::$name,)*)*];

            pub(crate) fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($(stringify!($name) => Some(Self::$name),)*)*
                    _ => {
                        // Package name tables can preserve a different spelling of the same FName.
                        const NAMES: &[(&str, Native)] = &[$($((stringify!($name), Native::$name),)*)*];
                        NAMES.iter().find(|(declared, _)| declared.eq_ignore_ascii_case(name)).map(|&(_, native)| native)
                    }
                }
            }

            pub(crate) fn group(self) -> NativeGroup {
                match self {
                    $($(Self::$name => NativeGroup::$group(group::$group::$name),)*)*
                }
            }
        }
    };
}

natives! {
    Scalar: [
        Not_PreBool,
        EqualEqual_BoolBool,
        NotEqual_BoolBool,
        XorXor_BoolBool,
        AndAnd_BoolBool,
        OrOr_BoolBool,
        Subtract_PreInt,
        Complement_PreInt,
        Add_IntInt,
        Subtract_IntInt,
        Multiply_IntInt,
        Divide_IntInt,
        LessLess_IntInt,
        GreaterGreater_IntInt,
        GreaterGreaterGreater_IntInt,
        And_IntInt,
        Or_IntInt,
        Xor_IntInt,
        Less_IntInt,
        Greater_IntInt,
        LessEqual_IntInt,
        GreaterEqual_IntInt,
        EqualEqual_IntInt,
        NotEqual_IntInt,
        Min,
        Max,
        Clamp,
        Subtract_PreFloat,
        Add_FloatFloat,
        Subtract_FloatFloat,
        Multiply_FloatFloat,
        Divide_FloatFloat,
        Percent_FloatFloat,
        MultiplyMultiply_FloatFloat,
        Less_FloatFloat,
        Greater_FloatFloat,
        LessEqual_FloatFloat,
        GreaterEqual_FloatFloat,
        EqualEqual_FloatFloat,
        NotEqual_FloatFloat,
        ComplementEqual_FloatFloat,
        Abs,
        Sqrt,
        Square,
        Sin,
        Cos,
        Tan,
        Atan,
        Exp,
        Loge,
        FMin,
        FMax,
        FClamp,
        Lerp,
        FloatSpringInterp,
        VectorSpringInterp,
        EqualEqual_ObjectObject,
        NotEqual_ObjectObject,
        EqualEqual_NameName,
        NotEqual_NameName,
        Subtract_ColorColor,
        Add_ColorColor,
        Multiply_FloatColor,
        Multiply_ColorFloat,
        ClockwiseFrom_IntInt,
        Asin,
        Acos,
        Atan2,
        Log10,
        Ceil,
        Smerp,
    ],
    Spatial: [
        Subtract_PreVector,
        Add_VectorVector,
        Subtract_VectorVector,
        Multiply_VectorVector,
        Multiply_VectorFloat,
        Multiply_FloatVector,
        Divide_VectorFloat,
        Dot_VectorVector,
        Cross_VectorVector,
        EqualEqual_VectorVector,
        NotEqual_VectorVector,
        VSize,
        Normal,
        VLerp,
        MirrorVectorByNormal,
        GreaterGreater_VectorRotator,
        LessLess_VectorRotator,
        Normalize,
        RLerp,
        OrthoRotation,
        Add_RotatorRotator,
        Subtract_RotatorRotator,
        Multiply_RotatorFloat,
        Multiply_FloatRotator,
        Divide_RotatorFloat,
        EqualEqual_RotatorRotator,
        NotEqual_RotatorRotator,
    ],
    Assignment: [
        AddEqual_ByteByte,
        SubtractEqual_ByteByte,
        MultiplyEqual_ByteByte,
        DivideEqual_ByteByte,
        MultiplyEqual_VectorFloat,
        MultiplyEqual_VectorVector,
        DivideEqual_VectorFloat,
        AddEqual_VectorVector,
        SubtractEqual_VectorVector,
        MultiplyEqual_RotatorFloat,
        DivideEqual_RotatorFloat,
        AddEqual_RotatorRotator,
        SubtractEqual_RotatorRotator,
        AddEqual_IntInt,
        SubtractEqual_IntInt,
        MultiplyEqual_IntFloat,
        DivideEqual_IntFloat,
        AddEqual_FloatFloat,
        SubtractEqual_FloatFloat,
        MultiplyEqual_FloatFloat,
        DivideEqual_FloatFloat,
        ConcatEqual_StrStr,
        AtEqual_StrStr,
    ],
    Increment: [
        AddAdd_PreInt,
        AddAdd_PreByte,
        AddAdd_Int,
        AddAdd_Byte,
        SubtractSubtract_PreInt,
        SubtractSubtract_PreByte,
        SubtractSubtract_Int,
        SubtractSubtract_Byte,
    ],
    VectorOut: [
        GetAxes,
        GetUnAxes,
        Invert,
    ],
    Text: [
        SplitString,
        SplitStringSingle,
    ],
    PureText: [
        Concat_StrStr,
        At_StrStr,
        EqualEqual_StrStr,
        NotEqual_StrStr,
        Less_StrStr,
        Greater_StrStr,
        LessEqual_StrStr,
        GreaterEqual_StrStr,
        ComplementEqual_StrStr,
        Len,
        Caps,
        Left,
        Right,
        Mid,
        Asc,
        Chr,
        InStr,
    ],
    Random: [
        RotRand,
        FRand,
        Rand,
        VRand,
    ],
    Reflect: [
        GetEnum,
        GetPropertyText,
        SetPropertyText,
        FindObject,
        DynamicLoadObject,
        IsA,
        ClassIsChildOf,
    ],
    State: [
        GotoState,
        GetStateName,
        IsInState,
        Sleep,
        FinishInterpolation,
        SetTimer,
        Disable,
        Enable,
        Initialize,
    ],
    Lifetime: [
        Destroy,
        Spawn,
    ],
    Placement: [
        SetLocation,
        Move,
        SetBase,
        SetCollision,
        SetCollisionSize,
        SetDrawScale,
        SetDrawScale3D,
        SetStaticMesh,
        SetDrawType,
        SetRotation,
        SetRelativeLocation,
        SetRelativeRotation,
        SetOwner,
        LinkMesh,
        AttachToBone,
        DetachFromBone,
        OnlyAffectPawns,
        SetPhysics,
        Warp,
        UnWarp,
    ],
    Sound: [
        PlaySound,
        PlayOwnedSound,
        ClientHearSound,
        PlayMusicAttenuate,
        PlayMusic,
        StopAllMusic,
        StopMusic,
        GetSoundDuration,
    ],
    Platform: [
        ConsoleCommand,
        IsDemoBuild,
        PlatformIsSteamDeck,
        PlatformIsMacOS,
        PlatformIsUnix,
        IsSteamBuild,
        SteamOwnsDLC,
        SteamOwnsGame,
        SteamViewStorePage,
        LaunchSocialNetwork,
        PlatformIsWindows,
        SteamGetWorkshopStatus,
        GetBuildDate,
        GetCountryCode,
        SaveConfig,
        StaticSaveConfig,
        ResetConfig,
        FileSize,
        GetEntryLevel,
        GetLocalURL,
        GetMillisecondsFrom,
        ClientTravel,
        Travel,
        Log,
        Warn,
    ],
    Sense: [
        AddController,
        RemoveController,
        MakeNoise,
        LineOfSightTo,
        PlayerCanSeeMe,
        Encompasses,
        PickTarget,
    ],
    Mesh: [
        GetBoneCoords,
        GetRenderBoundingSphere,
        GetBoneRotation,
        SetTwistLook,
        GetRootLocation,
        GetRootRotation,
        GetRootLocationDelta,
        GetRootRotationDelta,
        LockRootMotion,
        GetNotifyChannel,
    ],
    Presentation: [
        AbandonProjector,
        AttachProjector,
        DetachProjector,
        SetViewTarget,
        ShowSubtitle,
        GetTotalSceneTime,
    ],
    Canvas: [
        StrLen,
        TextSize,
        DrawText,
        DrawTextClipped,
        DrawTile,
        DrawTileClipped,
        DrawActor,
        DrawPortal,
        Draw3DLine,
        WorldToScreen,
    ],
    Trace: [
        Trace,
        FastTrace,
    ],
    Iterator: [
        AllActors,
        DynamicActors,
        TouchingActors,
        ChildActors,
        BasedActors,
        RadiusActors,
        CollidingActors,
        VisibleCollidingActors,
        VisibleActors,
        TraceActors,
        ZoneActors,
    ],
    Ai: [
        CanSee,
        PickWallAdjust,
        FindPathTowardNearest,
        MoveSmooth,
        AutonomousPhysics,
        GetAssistedAimTarget,
        PickAnyTarget,
    ],
    Move: [
        MoveTo,
        MoveToward,
        MoveToWithRadius,
        MoveTowardWithRadius,
        FinishRotation,
        WaitForLanding,
        InLatentExecution,
        ReachedDestination,
        EndClimbLadder,
        StopWaiting,
        FindStairRotation,
        WaitToSeeEnemy,
        EAdjustJump,
    ],
    Nav: [
        FindPathToward,
        FindPathTo,
        FindRandomDest,
        actorReachable,
        pointReachable,
        ClearPaths,
        BuildPathNodeLists,
        BuildHomeNodeLists,
        FindBestInventoryPath,
    ],
    Karma: [
        KAddImpulse,
        KAddForce,
        KAddTorque,
        KWake,
        KDisableKarma,
        KSetMass,
        KGetMass,
        KSetFriction,
        KGetFriction,
        KSetRestitution,
        KGetRestitution,
        KSetDampingProps,
        KGetDampingProps,
        KSetImpactThreshold,
        KGetImpactThreshold,
        KSetStayUpright,
        KSetBlockKarma,
        KEnableCollision,
        KDisableCollision,
        KGetCOMPosition,
        KSetSkelVel,
        KFreezeRagdoll,
    ],
    Game: [
        SafeToGoIntoStasis,
        GetGameMap,
        PointToLineDist,
        VectorsInFuzz,
        ThickLineCylinderCollide,
        FireHurtRadius,
        ForceInit,
        ForceSpawn,
        SetProjectionNormal,
        SetMaxParticles,
        SetLiveParticleTimes,
        SpawnParticleLength,
    ],
    Util: [
        Floor,
        Localize,
        InterpCurveEval,
        LoadFileToString,
        SaveStringToFile,
        FindFiles,
        OpenLog,
        Logf,
        CloseLog,
        Error,
        GetMapName,
        GetURLMap,
        DoesMapExist,
        GetAddressURL,
        GetDefaultURL,
        UpdateURL,
        GetNextInt,
        GetNextIntDesc,
        IsSteamDeck,
        IsWorkshopBuild,
        SteamUnlockAchievement,
        SteamLockAchievement,
        SteamGetAchievement,
        SteamGetStatFloat,
        SteamGetStatInt,
        SteamRequestStats,
        SteamSetStatInt,
        SteamSetStatFloat,
        SteamResetStats,
        SteamIndicateAchievementProgress,
        SteamPurgeWorkshop,
        CopyToClipboard,
        PasteFromClipboard,
        ResetKeyboard,
        GetNetworkNumber,
        GetPlayerNetworkAddress,
        ParseKillMessage,
        DeleteSave,
        GetMapFileName,
        LaunchDLC,
        GetNextSkin,
    ],
    HurtRadius: [
        HurtRadius,
        HurtRadiusEX,
    ],
    Anim: [
        PlayAnim,
        PlayAnimAt,
        LoopAnim,
        TweenAnim,
        IsAnimating,
        FinishAnim,
        HasAnim,
        StopAnimating,
        FreezeAnimAt,
        IsTweening,
        AnimIsInGroup,
        LinkSkelAnim,
        GetDefaultAnim,
        AnimBlendParams,
        AnimBlendToAlpha,
        GetAnimParams,
        EnableChannelNotify,
        SetBoneScale,
    ],
    Actor: [
        AttachActor,
        DetachActor,
        Kill,
        SpawnParticle,
        Pling,
        GetCameraLocation,
        ScreenToWorld,
        PlayFlashbangSound,
        AddSpawnProperty,
        GetCacheEntry,
        MoveCacheEntry,
        DrawColoredText,
        ReplaceTexture,
        GraphData,
    ],
    Bone: [
        SetBoneRotation,
        SetBoneDirection,
        SetBoneLocation,
    ],
    Lod: [
        SetLodStaticMesh,
        ClearLodStaticMesh,
        DeleteLodStaticMesh,
    ],
    KarmaState: [
        KSetCOMOffset,
        KGetCOMOffset,
        KSetInertiaTensor,
        KGetInertiaTensor,
        KGetConstraintForce,
        KGetConstraintTorque,
        KUpdateConstraintParams,
    ],
    Movie: [
        Play,
        Pause,
        IsPlaying,
        IsPaused,
        GetWidth,
        GetHeight,
        InitializeMovie,
        StopNow,
        StopAtEnd,
    ],
    Internet: [
        GameSpyGameName,
        GameSpyValidate,
        GetLastError,
        GetLocalIP,
        IpAddrToString,
        IsDataPending,
        ParseURL,
        Resolve,
        StringToIpAddr,
    ],
    Link: [
        BindPort,
        Close,
        IsConnected,
        Listen,
        Open,
        ReadBinary,
        ReadText,
        SendBinary,
        SendText,
    ],
    Web: [
        AddVariable,
        DecodeBase64,
        GetVariable,
        GetVariableCount,
        GetVariableNumber,
        ClearSubst,
        GetHTTPExpiration,
        IncludeBinaryFile,
        IncludeUHTM,
        LoadParsedUHTM,
        Subst,
    ],
}

impl Native {
    pub(crate) fn of(class: &str, name: &str) -> Option<Self> {
        if class.eq_ignore_ascii_case(SCRIPTED_TEXTURE) {
            // A new declaration from a mod must still show up in the gap report.
            return match Self::from_name(name) {
                Some(Self::DrawText | Self::DrawTile | Self::TextSize | Self::DrawColoredText | Self::ReplaceTexture) => Some(Self::DrawColoredText),
                _ => None,
            };
        }
        let row = NOT_ROUTED.iter().find(|&&(c, n, _)| c.eq_ignore_ascii_case(class) && n.eq_ignore_ascii_case(name));
        match row {
            None | Some((_, _, Why::Stub(_))) => Self::from_name(name),
            Some(_) => None,
        }
    }

    pub(crate) fn is_fast(self) -> bool {
        matches!(self.group(), NativeGroup::Scalar(_) | NativeGroup::Spatial(_) | NativeGroup::Assignment(_) | NativeGroup::Increment(_) | NativeGroup::PureText(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_resolve_to_their_native() {
        for &native in Native::ALL {
            let name = format!("{native:?}");
            assert_eq!(Native::from_name(&name.to_ascii_lowercase()), Some(native));
            assert_eq!(Native::from_name(&name.to_ascii_uppercase()), Some(native));
        }
        assert_eq!(Native::from_name("Add_IntInt"), Some(Native::Add_IntInt));
        assert_eq!(Native::from_name("actorReachable"), Some(Native::actorReachable));
        assert_eq!(Native::from_name("AddEqual_IntInt"), Some(Native::AddEqual_IntInt));
        assert_eq!(Native::from_name("NoSuchNative"), None);
        assert_eq!(Native::of("ScriptedTexture", "NewDrawingOp"), None);
        assert_eq!(Native::of("ScriptedTexture", "drawtext"), Some(Native::DrawColoredText));
        assert_eq!(Native::of("Canvas", "drawtext"), Some(Native::DrawText));
    }

    #[test]
    fn iterator_names_resolve_to_their_native() {
        let iterators: Vec<_> = Native::ALL.iter().copied().filter(|native| matches!(native.group(), NativeGroup::Iterator(_))).collect();
        assert!(!iterators.is_empty());
        for native in iterators {
            let name = format!("{native:?}");
            assert_eq!(Native::from_name(&name), Some(native), "{name}");
        }
    }
}
