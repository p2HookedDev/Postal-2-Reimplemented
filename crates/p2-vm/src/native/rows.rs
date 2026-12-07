use super::{Field, Untyped, classes};

/// How our engine reads a field of a native class, and whether retail's own code (not its scripts) reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeRead {
    /// Re-read by the host whenever a script writes it.
    Drawn,
    /// Re-read by the host every game tick.
    Tick,
    /// Re-read by the host whenever anything of its object is written.
    Written,
    /// Re-read by the host when a script calls the native that applies it, where retail reads it.
    Attach,
    /// Read once, when the map loads or the object appears.
    Load,
    /// Read by our natives inside the VM.
    Vm,
    /// Only scripts are known to use it, and our VM runs them; no retail C++ reader is checked yet.
    Script,
    /// Only scripts read it: its retail C++ reader candidates were read and none reads it.
    Scripted,
    /// Retail's single-player game never reads it: the editor, path building, the lighting bake or network play does.
    Editor,
    /// Retail's C++ working state (a pointer, cache, counter or handle) that our engine keeps its own way.
    Internal,
    /// Retail reads it and we do not yet; the text says where retail reads it.
    Gap(&'static str),
    /// Neither our code nor a retail script uses it; retail's C++ may, unchecked.
    Unread,
    /// No retail script reads it and no retail function of its class or a subclass touches it (checked against the
    /// field-reader table): setting it changes nothing.
    Unused,
}

impl NativeRead {
    pub fn label(self) -> &'static str {
        match self {
            Self::Drawn => "drawn",
            Self::Tick => "tick",
            Self::Written => "written",
            Self::Attach => "attach",
            Self::Load => "load",
            Self::Vm => "vm",
            Self::Script => "script",
            Self::Scripted => "scripted",
            Self::Editor => "editor",
            Self::Internal => "internal",
            Self::Gap(_) => "gap",
            Self::Unread => "unread",
            Self::Unused => "unused",
        }
    }
}

macro_rules! rows {
    ($($class:ident {
        $(drawn: [$($drawn:ident),* $(,)?],)?
        $(tick: [$($tick:ident),* $(,)?],)?
        $(written: [$($written:ident),* $(,)?],)?
        $(attach: [$($attach:ident),* $(,)?],)?
        $(load: [$($load:ident),* $(,)?],)?
        $(vm: [$($vm:ident),* $(,)?],)?
        $(script: [$($script:ident),* $(,)?],)?
        $(scripted: [$($scripted:ident),* $(,)?],)?
        $(editor: [$($editor:ident),* $(,)?],)?
        $(internal: [$($internal:ident),* $(,)?],)?
        $(gap: [$($gap:ident => $reader:expr),* $(,)?],)?
        $(unread: [$($unread:ident),* $(,)?],)?
        $(unused: [$($unused:ident),* $(,)?],)?
    })*) => {
        /// One row for every field the header holds: a row names the class that declares the field.
        pub const ROWS: &[(Field<Untyped>, NativeRead)] = &[$(
            $($((classes::$class::$drawn.erase(), NativeRead::Drawn),)*)?
            $($((classes::$class::$tick.erase(), NativeRead::Tick),)*)?
            $($((classes::$class::$written.erase(), NativeRead::Written),)*)?
            $($((classes::$class::$attach.erase(), NativeRead::Attach),)*)?
            $($((classes::$class::$load.erase(), NativeRead::Load),)*)?
            $($((classes::$class::$vm.erase(), NativeRead::Vm),)*)?
            $($((classes::$class::$script.erase(), NativeRead::Script),)*)?
            $($((classes::$class::$scripted.erase(), NativeRead::Scripted),)*)?
            $($((classes::$class::$editor.erase(), NativeRead::Editor),)*)?
            $($((classes::$class::$internal.erase(), NativeRead::Internal),)*)?
            $($((classes::$class::$gap.erase(), NativeRead::Gap($reader)),)*)?
            $($((classes::$class::$unread.erase(), NativeRead::Unread),)*)?
            $($((classes::$class::$unused.erase(), NativeRead::Unused),)*)?
        )*];
    };
}

// A row is unverified until its retail read is checked.
rows! {
    Fluid {
        drawn: [MyType, bOnFire],
        vm: [Health, bStoppedOnce, UseColRadius],
        script: [
            Prev, Next, bBeingLit, bCanBeDamaged, bNeedsDirectHit, Quantity, bInfiniteQuantity, bStoppedFlow, MyOwner,
            FireClass,
        ],
    }
    StripEmitter {
        written: [RealProjectionNormal, UseDirectionAs, ProjectionNormal, LineEnd, AllowParticleSpawn],
        internal: [OrderedIndices, RealActiveParticles],
    }
    SuperSpriteEmitter {
        written: [LineStart, LineEnd, LocationShapeExtend, AllowParticleSpawn],
        unused: [CoordinateSystemExtend],
    }
    Commandlet {
        editor: [
            HelpCmd, HelpOneLiner, HelpUsage, HelpWebLink, HelpParm, HelpDesc, LogToStdout, IsServer, IsClient,
            IsEditor, LazyLoad, ShowErrorCount, ShowBanner,
        ],
    }
    Object {
        vm: [ObjectInternal, Outer, ObjectFlags, Name, Class],
    }
    Subsystem {
        internal: [ExecVtbl],
    }
    ActionMoveCamera {
        vm: [PathStyle],
    }
    Actor {
        drawn: [
            bStatic, bHidden, bDeleteMe, bOwnerNoSee, bOnlyOwnerSee, bAcceptsProjectors, DrawType, Tag, Owner, Base,
            Location, Rotation, Velocity, RelativeLocation, RelativeRotation, AttachmentBone, Texture, Mesh, StaticMesh,
            StaticMeshInstance, DrawScale, DrawScale3D, PrePivot, Skins, AmbientGlow, MaxLights, Style, bUnlit,
            bUseLightingFromBase, ForcedVisibilityZoneTag, CullDistance, bCollideActors, bBlockActors, bSpecialLit,
            bCorona, bLightChanged,
        ],
        tick: [
            bDynamicLight, AmbientSound, SoundRadius, SoundVolume, SoundPitch, SoundOcclusion, LightType, LightEffect,
            LightBrightness, LightHue, LightSaturation, LightRadius, LightPeriod, LightPhase, LightCone,
        ],
        // No game script changes StaticMeshLOD.
        load: [bDisturbFluidSurface, AntiPortal, StaticMeshLOD],
        vm: [
            LifeSpan, PendingTouch, bPendingDelete, DeletedOnTick, bNoDelete, bTimerLoop, bAlwaysTick, bStasis, bTrailerSameRotation, bTrailerPrePivot,
            bWorldGeometry, bOnlyAffectPawns, bTearOff, Physics, Role, LastRenderTime, KarmaMaxSpeed, TimerRate,
            TimerCounter, Level, Instigator, Inventory, Region, LatentFloat, Touching, PhysicsVolume, Acceleration,
            AttachTag, Attached, Brush, bCollideWhenPlacing, bTravel, bMovable, bShouldBaseAtStartup,
            TransientSoundVolume, TransientSoundRadius, CollisionRadius, CollisionHeight, bCollideWorld, bBlockPlayers,
            bProjTarget, bBlockZeroExtentTraces, bBlockNonZeroExtentTraces, bUseCylinderCollision, bBlockKarma,
            bSkipEncroachmentCheck, bIgnoreOutOfWorld, bBounce, bFixedRotationDir, bRotateToDesired, bInterpolating,
            bJustTeleported, Mass, Buoyancy, RotationRate, DesiredRotation, KParams, ForceType, ForceRadius, ForceScale,
            ActorID, bOrientOnSlope, SpawnPropertyText, SpawnPropertyValue, JoinedTag,
        ],
        script: [
            bAnimByOwner, bCanTeleport, bHighDetail, bClientAnim, bNetDirty, bAlwaysRelevant, bReplicateInstigator,
            bReplicateMovement, bSkipActorPropertyReplication, bUpdateSimulatedPosition, LODBias, InitialState, Group,
            Event, bHurtEntry, bGameRelevant, bDestroyInPainVolume, SurfaceType, SaveAnim,
            SaveRate, bNetInitial, bNetOwner, bDemoRecording, bClientDemoRecording, bClientDemoNetFunc,
            bScriptInitialized, bReplicateSkin,
        ],
        scripted: [bActorShadows, MessageClass],
        editor: [
            LineColor, bShadowCast, bStaticLighting, bAutoAlignToTerrain, ColLocation, bHiddenEd, bHiddenEdGroup,
            bDirectional, bSelected, bEdShouldSnap, bPathColliding, RepSkin, bNetTemporary, bNetOptional,
            bOnlyDirtyReplication, bAlwaysZeroBoneOffset, NetTag, DrawLineActors, NetUpdateFrequency, bNetRelevant,
            bEdSnap, bTempEditor, bObsolete, bPathTemp, bLockLocation, Leaves, bReplicateAnimations, SimAnimChannel,
            RemoteRole, SimAnim, SaveFrame, NetPriority,
        ],
        internal: [bTicked, MeshInstance, CollisionTag, Projectors, ActorTag, LightingTag, XLevel],
        unused: [Deleted],
    }
    AdminBase {
        script: [bAdmin],
    }
    AIController {
        vm: [bAdjustFromWalls],
        script: [MyScript, Skill],
        unused: [bHunting],
    }
    AIMarker {
        editor: [markedScript],
    }
    AIScript {
        script: [ControllerClass, bLoggingEnabled, myMarker],
        editor: [bNavigate],
    }
    Ammo {
        script: [AmmoAmount],
    }
    Ammunition {
        script: [
            bRecommendSplashDamage, bTossed, bTrySplash, bLeadTarget, bInstantHit, bSplashDamage, ProjectileClass,
            WarnTargetPct, RefireRate,
        ],
        editor: [MaxAmmo, AmmoAmount],
        unused: [PickupAmmo, MyDamageType, FireSound],
    }
    AnimNotify {
        editor: [Revision],
    }
    AnimNotify_DestroyEffect {
        vm: [DestroyTag, bExpireParticles],
    }
    AnimNotify_Effect {
        vm: [EffectClass, Bone, OffsetLocation, OffsetRotation, Attach, Tag, DrawScale, DrawScale3D],
        unused: [LastSpawnedEffect],
    }
    AnimNotify_MatSubAction {
        vm: [SubAction],
    }
    AnimNotify_Script {
        vm: [NotifyName],
    }
    AnimNotify_Sound {
        vm: [Sound, Volume, Radius],
    }
    BeamEmitter {
        written: [
            BeamDistanceRange, BeamEndPoints, DetermineEndPointBy, BeamTextureUScale, BeamTextureVScale, RotatingSheets,
            LowFrequencyNoiseRange, LowFrequencyPoints, HighFrequencyNoiseRange, HighFrequencyPoints, LFScaleFactors,
            HFScaleFactors, LFScaleRepeats, HFScaleRepeats, UseHighFrequencyScale, UseLowFrequencyScale,
            NoiseDeterminesEndPoint, UseBranching,
        ],
        load: [BranchProbability, BranchEmitter, BranchSpawnAmountRange, LinkupLifetime],
        internal: [
            HFPoints, LFPoints, SheetsUsed, VerticesPerParticle, IndicesPerParticle, PrimitivesPerParticle,
            BeamValueSum, HitActors,
        ],
    }
    BitmapMaterial {
        load: [Format, UClampMode, VClampMode],
        vm: [UClamp, VClamp],
        script: [USize, VSize],
        internal: [UBits, VBits],
    }
    BlockingVolume {
        vm: [bClassBlocker, bAllowOnlySpecifiedClasses, bExactClassesOnly, BlockedClasses],
    }
    Brush {
        editor: [CsgOper, MainScale, PostScale, PolyFlags, PostPivot, TempScale, BrushColor, bColored],
        unused: [UnusedLightMesh],
    }
    CameraEffect {
        vm: [Alpha, FinalEffect],
    }
    CameraOverlay {
        vm: [OverlayMaterial, OverlayColor],
    }
    Canvas {
        vm: [
            Font, FontScaleX, FontScaleY, SpaceX, OrgX, OrgY, ClipX, ClipY, CurX, CurY, Style, CurYL, DrawColor,
            bCenter, SizeX, SizeY, Viewport, MedFont,
        ],
        script: [SpaceY, Z, bNoSmooth, SmallFont],
        internal: [pCanvasUtil],
        unused: [BigFont, HugeFont],
    }
    CheatManager {
        script: [LockedRotation],
    }
    ColorModifier {
        drawn: [Color, RenderTwoSided, AlphaBlend],
    }
    Combiner {
        drawn: [CombineOperation, AlphaOperation, Material1, Material2, Mask, InvertMask, Modulate2X, Modulate4X],
    }
    Console {
        script: [
            ConsoleKey, TypingKey, bTypingKey, HistoryTop, HistoryBot, HistoryCur, TypedStr, History, bTyping,
            bIgnoreKeys, bGotKeyBindings,
        ],
        unused: [bAlt],
    }
    ConstantColor {
        load: [Color],
    }
    Controller {
        drawn: [bIsPlayer],
        vm: [
            Pawn, SightCounter, FovAngle, bLOSflag, bAdvancedTactics, bCanOpenDoors, bCanDoSpecial, bAdjusting,
            bPreparingMove, bEnemyInfoValid, AdjustLoc, nextController, Stimulus, MoveTimer, MoveTarget, Destination,
            FocalPoint, Focus, PendingMover, GoalList, MinHitWall, Enemy, LastSeenPos, LastSeeingPos, LastSeenTime,
            RouteCache, CurrentPath, RouteGoal, RouteDist, PlayerReplicationInfo, GroundPitchTime, MonitorStartLoc,
            MonitoredPawn, MonitorMaxDistSq,
        ],
        script: [
            Handedness, bGodMode, bControlAnimations, bRun, bDuck, bFire, bAltFire, Target, VoiceType, OldMessageTime,
            PlayerReplicationInfoClass, PawnClass, PreviousPawnClass, ViewX, ViewY, ViewZ, StartSpot, LastPawnWeapon,
        ],
        scripted: [AttitudeToPlayer],
        unused: [home],
    }
    Cubemap {
        load: [Faces],
        internal: [CubemapRenderInterface],
    }
    DamageType {
        vm: [FlashFog],
        script: [
            DeathString, FemaleSuicide, MaleSuicide, bArmorStops, GibModifier, PawnDamageEffect, PawnDamageEmitter,
            PawnDamageSounds, LowGoreDamageEffect, LowGoreDamageEmitter, LowGoreDamageSounds, LowDetailEffect,
            LowDetailEmitter, DamageDesc, DamageThreshold,
        ],
        unused: [
            ViewFlash, ViewFog, DamageEffect, DamageWeaponName, bInstantHit, bFastInstantHit, FlashScale, DamageKick,
        ],
    }
    Decoration {
        vm: [bPushable, Health, numLandings],
        script: [
            bDamageable, bPushSoundPlaying, bSplash, PushSound, EndPushSound, contents, NumFrags, FragSkin, FragType,
            FragMomentum, SplashTime,
        ],
        unused: [EffectWhenDestroyed],
    }
    DecorationList {
        load: [Decorations],
    }
    Door {
        vm: [MyDoor],
        script: [DoorTag, DoorTrigger, RecommendedTrigger, bInitiallyClosed, bBlockedWhenClosed, bDoorOpen],
        editor: [bTempNoCollide],
    }
    Emitter {
        drawn: [Emitters],
        written: [AutoDestroy],
        load: [AutoReset, GlobalOffsetRange, TimeTillResetRange, DisableFogging],
        internal: [
            Initialized, BoundingBox, GlobalOffset, TimeTillReset, UseParticleProjectors, ParticleMaterial,
            DeleteParticleEmitters, EmitterRadius, EmitterHeight, ActorForcesEnabled,
        ],
    }
    Engine {
        drawn: [bShowFrameRate, bShowRenderStats, bShowGameStats, bShowHardwareStats, bShowAnimStats],
        load: [UseSound],
        vm: [bShowNetStats, bShowHistograph, bShowXboxMemStats, bShowMatineeStats, bShowAudioStats],
        editor: [
            C_WorldBox, C_GroundPlane, C_GroundHighlight, C_BrushWire, C_Pivot, C_Select, C_Current, C_AddWire,
            C_SubtractWire, C_GreyWire, C_BrushVertex, C_BrushSnap, C_Invalid, C_ActorWire, C_ActorHiWire, C_Black,
            C_White, C_Mask, C_SemiSolidWire, C_NonSolidWire, C_WireBackground, C_WireGridAxis, C_ActorArrow,
            C_ScaleBox, C_ScaleBoxHi, C_ZoneWire, C_Mover, C_OrthoBackground, C_StaticMesh, C_VolumeBrush,
            C_ConstraintLine, C_AnimMesh, C_TerrainWire, C_KActor, C_ExplodableActor, C_DayBlocker,
        ],
        internal: [Cylinder, Client, Audio, GRenDev, GSteam, TickCycles, GameCycles, ClientCycles],
        unused: [CacheSizeMegs, CurrentTickRate],
    }
    FadeColor {
        load: [Color1, Color2, FadePeriod, FadePhase, ColorFadeType],
    }
    FileLog {
        internal: [LogAr, LogFileName],
    }
    FinalBlend {
        load: [FrameBufferBlending, AlphaTest, TwoSided, AlphaRef, ZWrite, ZTest],
    }
    FluidSurfaceInfo {
        drawn: [bShowBoundingBox],
        load: [
            FluidHeightScale, FluidSpeed, FluidDamping, FluidNoiseFrequency, FluidNoiseStrength, UTiles, UOffset,
            VTiles, VOffset, AlphaCurveScale, AlphaHeightScale, AlphaMax, RippleVelocityFactor, ClampBitmap, WarmUpTime,
            UpdateRate,
        ],
        vm: [FluidGridType, FluidGridSpacing, FluidXSize, FluidYSize],
        script: [ShootStrength, ShootEffect, OrientShootEffect, TouchEffect, OrientTouchEffect],
        scripted: [TouchStrength],
        editor: [TestRipple, TestRippleSpeed, TestRippleStrength, TestRippleRadius, ClampTerrain, TestRippleAng],
        internal: [
            Verts0, Verts1, VertAlpha, LatestVerts, FluidBoundingBox, FluidOrigin, TimeRollover, Primitive, Oscillators,
            bHasWarmedUp,
        ],
    }
    FluidSurfaceOscillator {
        load: [FluidInfo, Frequency, Phase, Strength],
        vm: [Radius],
        internal: [OscTime],
    }
    GameEngine {
        editor: [GPendingLevel, ServerActors, ServerPackages],
        internal: [
            GLevel, GEntry, LastURL, FramePresentPending, ProgressBarController, ProgressBarTotalSteps,
            ProgressBarSteps, ProgressBarPhase, ProgressBarEnabled, ProgressBarPercent, ProgressBarTimer,
            ProgressBarDummy, ProgressBarMap, DrawToAllFrameBuffers,
        ],
    }
    GameInfo {
        vm: [bTeamGame, AutoAim, GameSpeed, MatineeFastForwardSpeed],
        script: [
            bIsSingleplayer, bRestartLevel, bPauseable, bWeaponStay, bGameEnded, bOverTime, bAlternateMode,
            bCanViewOthers, bDelayedStart, bWaitingToStartMatch, bChangeLevels, bAlreadyChanged, bLoggingGame,
            bEnableStatLogging, bAllowBehindView, bGameRestarted, GameDifficulty, GoreLevel, StartTime,
            DefaultPlayerClassName, ScoreBoardType, BotMenuType, RulesMenuType, SettingsMenuType, HUDType, MapListType,
            MapPrefix, BeaconName, MaxSpectators, NumSpectators, MaxPlayers, NumPlayers, NumBots, CurrentID,
            DefaultPlayerName, GameName, GoalScore, MaxLives, TimeLimit, bGameHighDetail, DeathMessageClass,
            GameMessageClass, MutatorClass, BaseMutator, AccessControlClass, AccessControl, GameRulesModifiers,
            BroadcastHandlerClass, BroadcastHandler, PlayerControllerClass, PlayerControllerClassName,
            GameReplicationInfoClass, GameReplicationInfo, GameStats, GameStatsClass, bAllowMatineeFastForward,
        ],
        editor: [bCanChangeSkin],
        unused: [GameUMenuType, MultiplayerUMenuType, GameOptionsMenuType, OtherMesgGroup, bUseDynamicShadows],
    }
    GameReplicationInfo {
        vm: [bTeamGame],
        script: [
            GameName, GameClass, bStopCountDown, bMatchHasBegun, RemainingTime, ElapsedTime, RemainingMinute,
            SecondCount, TimeLimit, MaxLives, Teams, ServerName, AdminName, MOTDLine4, PRIArray, FlagPos, FlagState,
            FlagHolder,
        ],
        editor: [ShortName, ServerRegion, GoalScore, AdminEmail, MOTDLine1, MOTDLine2, MOTDLine3, Winner],
    }
    GameStats {
        script: [TempLog, GRI, LogFileName],
    }
    HUD {
        vm: [TextureMovie, Movie],
        script: [
            SmallFont, MedFont, BigFont, LargeFont, nextHUD, PlayerOwner, bCinematicView, ScoreBoard, bShowScores,
            bShowDebugInfo, bHideCenterMessages, bBadConnectionAlert, bMessageBeep, PausedMessage, PrecachingMessage,
            MoviePosX, MoviePosY, TexMovieTop, TexMovieLeft, TexMovieBottom, TexMovieRight, TexMovieTranslucent,
            bHideHUD, TextMessages, MessageLife,
        ],
        editor: [ConnectingMessage],
        unused: [HUDConfigWindowType, LoadingMessage, SavingMessage],
    }
    I3DL2Listener {
        tick: [
            EnvironmentSize, EnvironmentDiffusion, Room, RoomHF, RoomLF, DecayTime, DecayHFRatio, DecayLFRatio,
            Reflections, ReflectionsDelay, ReflectionsPan, Reverb, ReverbDelay, ReverbPan, EchoTime, EchoDepth,
            ModulationTime, ModulationDepth, RoomRolloffFactor, AirAbsorptionHF, HFReference, LFReference,
            bDecayTimeScale, bReflectionsScale, bReflectionsDelayScale, bReverbScale, bReverbDelayScale, bEchoTimeScale,
            bModulationTimeScale, bDecayHFLimit, Updated,
        ],
        unused: [Environment],
    }
    Interaction {
        script: [bActive, bVisible, bRequiresTick, ViewportOwner, Master],
    }
    InteractionMaster {
        vm: [BaseMenu, Console, GlobalInteractions],
        internal: [Client],
    }
    Inventory {
        script: [
            InventoryGroup, GroupOffset, bDisplayableInv, bTossedOut, PickupClass, Charge, PlayerViewOffset, BobDamping,
            ThirdPersonActor, ThirdPersonMesh, ThirdPersonStaticMesh, ThirdPersonScale, ThirdPersonRelativeLocation,
            ThirdPersonRelativeRotation, AttachmentClass, Icon, ItemName,
        ],
        unused: [StatusIcon],
    }
    InventorySpot {
        vm: [markedItem],
    }
    JumpDest {
        script: [UpstreamPaths],
        editor: [NumUpstreamPaths, NeededJump],
    }
    JumpPad {
        script: [JumpVelocity, JumpModifier],
        editor: [JumpTarget],
    }
    KActor {
        script: [bKTakeShot, ImpactSounds, ImpactVolume, ImpactInterval, LastImpactTime, bPawnMovesMe],
    }
    KarmaParams {
        vm: [
            KMass, KLinearDamping, KAngularDamping, KStartEnabled, bKNonSphericalInertia, bKStayUpright, bKAllowRotate,
        ],
        internal: [KAng3],
    }
    KarmaParamsCollision {
        vm: [KFriction, KRestitution, KImpactThreshold],
        internal: [KarmaData, KScale],
    }
    KarmaParamsRBFull {
        vm: [KInertiaTensor, KCOMOffset],
    }
    KarmaParamsSkel {
        vm: [KSkeleton],
    }
    KCarWheelJoint {
        vm: [bKSteeringLocked, KSuspLowLimit, KSuspHighLimit, KSuspStiffness, KSuspDamping, KSuspRef],
        unused: [
            KSteerAngle, KProportionalGap, KMaxSteerTorque, KMaxSteerSpeed, KMotorTorque, KMaxSpeed, KBraking,
            KWheelOnGround, KWheelHeight,
        ],
    }
    KConeLimit {
        vm: [KHalfAngle, KStiffness, KDamping],
    }
    KConstraint {
        tick: [KForceThreshold],
        load: [bKDisableCollision],
        vm: [
            KConstraintActor1, KConstraintActor2, KPos1, KPriAxis1, KSecAxis1, KPos2, KPriAxis2, KSecAxis2,
            bKForceFrameUpdate,
        ],
        internal: [KConstraintData],
    }
    KHinge {
        vm: [
            KHingeType, KStiffness, KDamping, KDesiredAngVel, KMaxTorque, KDesiredAngle, KAltDesiredAngle,
            KUseAltDesired,
        ],
        script: [KCurrentAngle],
        unused: [KProportionalGap],
    }
    KTire {
        unused: [
            WheelJoint, RollFriction, LateralFriction, RollSlip, LateralSlip, MinSlip, SlipRate, Softness, Adhesion,
            Restitution, GroundSlipVel, GroundSlipVec, SpinSpeed,
        ],
    }
    KVehicle {
        script: [Steering, Throttle, CamPosIndex, CamPos, Driver, ExitPos, bLookSteer, LookSteerSens],
        unused: [ExitRot, DrivePos, DriveRot, bAutoDrive],
    }
    Ladder {
        vm: [MyLadder],
        editor: [LadderList],
    }
    LadderVolume {
        vm: [LookDir, ClimbDir, bNoPhysicalLadder],
        script: [ClimbingAnimation, LadderList, bAutoPath, PendingClimber],
        editor: [TopAnimation, WallDir],
    }
    LevelInfo {
        drawn: [TimeDilation, DefaultTexture],
        load: [Brightness, bBegunPlay, HubStackLevel],
        vm: [
            TimeSeconds, TimeSecondsAlways, Year, Month, Day, DayOfWeek, Hour, Minute, Second, Millisecond, Pauser,
            bStartup, NetMode, Game, NavigationPointList, ControllerList, NextURL, NextSwitchCountdown,
            bPhysicsVolumesInitialized, PhysicsVolumeList,
        ],
        script: [
            PauseDelay, Author, IdealPlayerCountMax, LevelEnterText, bPlayersOnly, bHighDetailMode, bDropDetail,
            bLevelChange, Song, LevelAction, ComputerName, EngineVersion, MinNetVersion, bNextItems, ObjectPool,
            AchievementManager, bStatsValid,
        ],
        // The level summary the menus list; only net-game script reads IdealPlayerCountMin.
        editor: [
            Description, Screenshot, DecoTextName, IdealPlayerCountMin, Summary, VisibleGroups, bPathsRebuilt,
            CameraLocationDynamic, CameraLocationTop, CameraLocationFront, CameraLocationSide, CameraRotationDynamic,
            SinglePlayerTeamSize, SelectedGroups, HideFromMenus, bLonePlayer, WireframeTexture, WhiteSquareTexture,
            LargeVertex, Title,
        ],
        internal: [DefaultGameType],
        unused: [bGrabBagCompatible, LocalizedPkg, bAggressiveLOD, PlayerDoppler, bNeverPrecache],
    }
    LevelSummary {
        script: [Title, Author, Description, Screenshot, DecoTextName, IdealPlayerCountMin, IdealPlayerCountMax],
        editor: [bGrabBagCompatible, HideFromMenus, SinglePlayerTeamSize, LevelEnterText],
    }
    LiftCenter {
        script: [LiftTrigger, RecommendedTrigger, MaxDist2D],
        editor: [LiftTag, MyLift, LiftOffset],
    }
    LiftExit {
        script: [LiftTag, MyLift, KeyFrame],
        unused: [SuggestedKeyFrame],
    }
    Light {
        load: [MinCoronaSize, MaxCoronaSize],
    }
    LineOfSightTrigger {
        vm: [MaxViewDist, OldTickTime, bEnabled, bTriggered, SeenActor, RequiredViewDir],
        script: [SeenActorTag, MaxViewAngle],
    }
    MatAction {
        vm: [
            IntPoint, Duration, SubActions, StartControlPoint, EndControlPoint, bConstantPathVelocity, PathVelocity,
            PathLength, SampleLocations, PctStarting, PctEnding, PctDuration,
        ],
        editor: [Comment, bSmoothCorner],
    }
    Material {
        drawn: [DefaultMaterial],
        script: [FallbackMaterial, SurfaceType],
        internal: [Validated, UseFallback],
    }
    MaterialSwitch {
        load: [Materials],
        script: [Current],
    }
    MatSubAction {
        vm: [Delay, Duration, Status, PctStarting, PctEnding, PctDuration],
        editor: [Icon, Desc],
    }
    MeshEmitter {
        written: [UseMeshBlendMode, RenderTwoSided],
        load: [UseParticleColor],
        vm: [StaticMesh],
        internal: [MeshExtent],
    }
    Modifier {
        drawn: [Material],
    }
    MotionBlur {
        vm: [BlurAlpha],
        internal: [RenderTargets, LastFrameTime],
    }
    Mover {
        vm: [MoverGlideType, KeyNum, Follower, KeyPos, KeyRot, BasePos, OldPos, BaseRot, OldRot, PhysAlpha, PhysRate],
        script: [
            MoverEncroachType, BumpType, PrevKeyNum, NumKeys, MoveTime, StayOpenTime, OtherTime, EncroachDamage,
            bTriggerOnceOnly, bSlave, bUseTriggered, bDamageTriggered, PlayerBumpEvent, BumpEvent, SavedTrigger,
            DamageThreshold, numTriggerEvents, Leader, ReturnGroup, DelayTime, OpeningSound, OpenedSound, ClosingSound,
            ClosedSound, MoveAmbientSound, bOpening, bDelaying, bClientPause, bClosed, SimInterpolate, RealPosition,
            ClientUpdate,
        ],
        // Retail turns a rotating mover whether or not it was drawn; only the editor's path review reads bNoAIRelevance.
        editor: [
            WorldRaytraceKey, BrushRaytraceKey, bDynamicLightMover, SavedPos, SavedRot, bAutoDoor, bNoAIRelevance,
            myMarker, SimOldPos, SimOldRotPitch, SimOldRotYaw, SimOldRotRoll, RealRotation,
        ],
        unused: [OldPrePivot, bPlayerOnly],
    }
    Movie {
        internal: [FMovie],
    }
    MovieTexture {
        script: [Movie, MovieFilename],
        unused: [FrameRate],
    }
    Mutator {
        script: [NextMutator, DefaultWeapon, DefaultWeaponName, bUserAdded, GroupName, FriendlyName, Description],
    }
    NavigationPoint {
        vm: [
            PathList, nextNavigationPoint, cost, ExtraCost, bEndPoint, bBlocked, bPropagatesSound, bNeverUseStrafing,
            bForceNoStrafing, bSpecialMove, bSpecialForced,
        ],
        script: [nextOrdered, prevOrdered, taken, bOneWayPath, bAlwaysUseStrafing],
        editor: [
            ProscribedPaths, ForcedPaths, bPathsChanged, bAutoBuilt, bNoAutoConnect, bNotBased, bDestinationOnly,
            bSourceOnly, bMustBeReachable,
        ],
        internal: [visitedWeight, previousPath],
        unused: [bestPathWeight],
    }
    // Retail's note code is only the editor's map check.
    Note {
        editor: [Text, DisplayInEditor, TextColor, FontSize],
    }
    OpacityModifier {
        load: [Opacity],
        unused: [bOverrideTexModifier],
    }
    Palette {
        load: [Colors],
    }
    ParticleEmitter {
        drawn: [Disabled],
        written: [
            Acceleration, UseCollision, DampingFactorRange, UseMaxCollisions, MaxCollisions, SpawnFromOtherEmitter,
            SpawnAmount, SpawnedVelocityScaleRange, UseSpawnedVelocityScale, CollisionSound, CollisionSoundIndex,
            CollisionSoundProbability, Sounds, UseColorScale, ColorScale, ColorScaleRepeats, ColorMultiplierRange,
            FadeOutFactor, FadeOutStartTime, FadeOut, FadeInFactor, FadeInEndTime, FadeIn, UseActorForces,
            CoordinateSystem, MaxParticles, EffectAxis, RespawnDeadParticles, AutoDestroy, AutoReset, DisableFogging,
            AutoResetTimeRange, StartLocationOffset, StartLocationRange, AddLocationFromOtherEmitter,
            StartLocationShape, SphereRadiusRange, StartLocationPolarRange, StartMassRange, AlphaRef, AlphaTest,
            AcceptsProjectors, ZTest, ZWrite, UseRotationFrom, SpinParticles, RotationOffset, SpinCCWorCW,
            SpinsPerSecondRange, StartSpinRange, DampRotation, RotationDampingFactorRange, RotationNormal, UseSizeScale,
            UseRegularSizeScale, SizeScale, SizeScaleRepeats, StartSizeRange, UniformSize, ParticlesPerSecond,
            InitialParticlesPerSecond, AutomaticInitialSpawning, DrawStyle, TextureUSubdivisions, TextureVSubdivisions,
            BlendBetweenSubdivisions, UseSubdivisionScale, SubdivisionScale, SubdivisionStart, SubdivisionEnd,
            UseRandomSubdivision, SecondsBeforeInactive, MinSquaredVelocity, InitialTimeRange, LifetimeRange,
            InitialDelayRange, StartVelocityRange, StartVelocityRadialRange, MaxAbsVelocity, VelocityLossRange,
            AddVelocityFromOtherEmitter, AddVelocityMultiplierRange, GetVelocityDirectionFrom, WarmupTicksPerSecond,
            RelativeWarmupTime, Texture,
        ],
        load: [UseCollisionPlanes, CollisionPlanes],
        vm: [Owner, ActiveParticles],
        editor: [ResetAfterChange, Name],
        // Retail scales a collision direction by ExtentMultiplier (as RealExtentMultiplier) and then discards it.
        internal: [
            Initialized, Inactive, InactiveTime, Particles, ParticleIndex, PPSFraction, BoundingBox, RealDisableFogging,
            AllParticlesDead, WarmedUp, OtherIndex, InitialDelay, GlobalOffset, TimeTillReset, MaxActiveParticles,
            CurrentCollisionSoundIndex, MaxSizeScale, KillPending, ExtentMultiplier, RealExtentMultiplier,
        ],
        unused: [PS2Data],
    }
    ParticleMaterial {
        load: [RenderTwoSided, AlphaTest, AlphaRef],
        internal: [
            ParticleBlending, BlendBetweenSubdivisions, UseTFactor, BitmapMaterial, ZTest, ZWrite, AcceptsProjectors,
            NumProjectors, Projectors, Wireframe,
        ],
    }
    PathNode {
        vm: [NextNode],
        script: [bNoRandomCost],
    }
    Pawn {
        drawn: [Controller],
        vm: [
            bIsWalking, bWantsToCrouch, bIsCrouched, bTryToUncrouch, bCanCrouch, bCrawler, bReducedSpeed, bCanJump,
            bCanWalk, bCanSwim, bCanFly, bCanClimbLadders, bCanStrafe, bAvoidLedges, bStopAtLedges, bNoJumpAdjust,
            bUpdateEyeheight, bNoVelocityUpdate, bCanWalkOffLedges, bAmbientCreature, bLOSHearing, bSameZoneHearing,
            bAdjacentZoneHearing, bMuffledHearing, bAroundCornerHearing, Visibility, DesiredSpeed, MaxDesiredSpeed,
            HearingThreshold, Alertness, SightRadius, PeripheralVision, AvgPhysicsTime, MeleeRange, Anchor,
            DestinationOffset, NextPathRadius, SerpentineDir, SerpentineDist, SerpentineTime, UncrouchTime, GroundSpeed,
            WaterSpeed, AirSpeed, LadderSpeed, AccelRate, JumpZ, AirControl, WalkingPct, MaxFallSpeed,
            ConstantAcceleration, WalkFriction, Weapon, SelectedItem, BaseEyeHeight, EyeHeight, Floor, CrouchHeight,
            CrouchRadius, OldZ, HeadVolume, Health, BreathTime, noise1spot, noise1time, noise1loudness, noise2spot,
            noise2time, noise2loudness, SoundDampening, PlayerReplicationInfo, OnLadder, AnimAction, TakeHitLocation,
            HitDamageType, bPhysicsAnimUpdate, bWasCrouched, bWasWalking, bWasOnGround, bInitializeAnimation,
            bPlayedDeath, OldPhysics, OldRotYaw, OldAcceleration, BaseMovementRate, MovementAnims, TurnLeftAnim,
            TurnRightAnim, BlendChangeTime, MovementBlendStartTime, ForwardStrafeBias, BackwardStrafeBias, FootRot,
            TurnDir, HeadBone, SpineBone1, SpineBone2, bDoTorsoTwist, FootTurning, FootStill, ViewPitch,
            ReducedDamageType, bRollToDesired,
        ],
        script: [
            bUpdatingDisplay, bDontPossess, bIgnorePlayFiring, FlashCount, UnderWaterTime, Bob, LandBob, AppliedBob,
            bobtime, WalkBob, DamageScaling, MenuName, Shadow, BloodEffect, LowDetailBlood, LowGoreBlood,
            ControllerClass, CarcassCollisionHeight, LandMovementState, LastStartSpot, LastStartTime,
        ],
        scripted: [
            bJustLanded, bUpAndOut, bWarping, bCountJumps, bIgnoreForces, bSteadyFiring, bCanBeBaseForPawns, bThumped,
            bInvulnerableBody, bIsFemale, bAutoActivate, bCanPickupInventory, AIScriptTag, SkillModifier, SpawnTime,
            OwnerName, PendingWeapon, SplashTime, LastPainTime, WaterMovementState,
        ],
        // Retail's walking caps a crouched pawn's speed with WalkingPct; no native code reads CrouchedPct.
        editor: [
            CrouchedPct, bSimulateGravity, bAutoFire, RepMovementAnim, AnimStatus, TearOffMomentum,
            bReplicateMovementAnim,
        ],
        unused: [noise1other, noise2other, LastPainSound, RootBone],
    }
    PhysicsVolume {
        load: [bDistanceFog, DistanceFogColor, DistanceFogStart, DistanceFogEnd],
        vm: [
            ZoneVelocity, Gravity, GroundFriction, TerminalVelocity, Priority, FluidFriction, bBounceVelocity,
            bWaterVolume, CullTag, bPainCausing, DamageType, DamagePerSec, NextPhysicsVolume,
        ],
        script: [
            EntrySound, ExitSound, EntryActor, ExitActor, ViewFlash, ViewFog, bDestructive, bNoInventory,
            bMoveProjectiles, bNeutralZone, PainTimer,
        ],
    }
    // Retail's pickup code reads only bOnlyReplicateHidden, for net play.
    Pickup {
        vm: [MaxDesireability],
        script: [myMarker, InventoryType, bOnlyReplicateHidden, RespawnTime, PickupMessage, PickupSound],
        editor: [bInstantRespawn, bAmbientGlow],
    }
    Player {
        vm: [
            Actor, Console, bWindowsMouseAvailable, bShowWindowsMouse, WindowsMouseX, WindowsMouseY, InteractionMaster,
            LocalInteractions,
        ],
        script: [bSuspendPrecaching, CurrentNetSpeed, ConfiguredInternetSpeed, SelectedCursor],
        editor: [ConfiguredLanSpeed],
        unused: [vfOut, vfExec],
    }
    PlayerController {
        drawn: [ShowFlags, RendMap],
        vm: [
            Player, bWantsToSkip, bBehindView, ViewTarget, CameraEffects, DefaultFOV, FlashFog, myHUD, CheatManager,
            PlayerInput, AdminManager, SubtitleManager, FlashScale, EnemyTurnSpeed,
        ],
        script: [
            bLookUpStairs, bSnapToLevel, bAlwaysMouseLook, bKeyboardLook, bCenterView, bPrevWeapon, bNextWeapon,
            bFrozen, bPressedJump, bUpdatePosition, bIsTyping, bFixedCamera, bJumpStatus, bUpdating,
            bNeverSwitchOnPickup, bNeverSwitchItemOnPickup, bZooming, bAlwaysLevel, bSetTurnRot, bCheatFlying,
            bFreeCamera, bZeroRoll, bCameraPositionLocked, ReceivedSecretChecksum, AimingHelp, WaitDelay, aBaseX,
            aBaseY, aMouseX, aMouseY, aForward, aTurn, aStrafe, aUp, aLookUp, bStrafe, bSnapLevel, bLook, bFreeLook,
            bTurn180, bTurnToNearest, bXAxis, bYAxis, DoubleClickDir, CameraDist, DesiredFOV, ZoomLevel,
            DesiredFlashScale, ConstantGlowScale, InstantFlash, DesiredFlashFog, ConstantGlowFog, InstantFog,
            TargetViewRotation, LastPlaySound, Song, Transition, SavedMoves, FreeMoves, PendingMove, CurrentTimeStamp,
            LastUpdateTime, ServerTimeStamp, TimeMargin, ClientUpdateTime, MaxTimeMargin, ProgressMessage,
            ProgressColor, ProgressTimeOut, QuickSaveString, ViewingFrom, OwnCamera, TravelFailTitle, TravelFailText,
            GameReplicationInfo, ngWorldSecret, ShakeOffsetRate, ShakeOffset, ShakeOffsetTime, ShakeOffsetMax,
            ShakeRotRate, ShakeRotMax, ShakeRot, ShakeRotTime, TurnTarget, GroundPitch, TurnRot180, OldFloor,
            CheatClass, InputClass, LastPingUpdate, ExactPing, OldPing, OldMouseX, OldMouseY, UseMouseX, UseMouseY,
            LastMouseTimeX, LastMouseTimeY, SubtitleLangIndex, HackedFOV,
        ],
        editor: [
            ngSecretSet, Misc1, Misc2, OrthoZoom, OldClientWeapon, WeaponUpdate, DemoViewPitch, DemoViewYaw,
            TargetEyeHeight, TargetWeaponViewOffset,
        ],
        unused: [
            aBaseZ, AnnouncerVolume, NoPauseMessage, LocalMessageClass, MaxShakeRoll, MaxShakeOffset, ShakeRollRate,
            ShakeRollTime, StartedFiring, OldAmmo, AddUp, AddRot,
        ],
    }
    PlayerInput {
        script: [
            bInvertMouse, bWasForward, bWasBack, bWasLeft, bWasRight, bEdgeForward, bEdgeBack, bEdgeLeft, bEdgeRight,
            bAdjustSampling, MouseDampingMode, MouseSmoothingStrength, MouseSensitivity, MouseSamplingTime,
            SmoothedMouse, ZeroTime, SamplingTime, MaybeTime, OldSamples, MouseSamples, DoubleClickTimer,
            DoubleClickTime,
        ],
    }
    PlayerReplicationInfo {
        vm: [Team],
        script: [
            Score, Deaths, HasFlag, Ping, PlayerVolume, PlayerZone, NumLives, PlayerName, OldName, PlayerID, VoiceType,
            bAdmin, bIsFemale, bIsSpectator, bOnlySpectator, bWaitingPlayer, bReadyToPlay, bOutOfLives, bBot,
            bReceivedPing, StringDead, StringSpectating, StringUnknown, GoalsScored,
        ],
        editor: [PreviousName, TeamID, StartTime, Kills],
    }
    PlayerStart {
        vm: [bEnabled],
        script: [TeamNumber, bSinglePlayerStart, bPrimaryStart, LastSpawnCampTime],
        editor: [bCoopStart],
    }
    Powerups {
        script: [
            bCanHaveMultipleCopies, bAutoActivate, bActivatable, bActive, ExpireMessage, ActivateSound, DeActivateSound,
        ],
        editor: [NumCopies],
    }
    Projectile {
        vm: [MaxSpeed],
        script: [speed, TossZ, Damage, DamageRadius, MomentumTransfer, MyDamageType, ExplosionDecal, ExploWallOut],
        unused: [SpawnSound, ImpactSound],
    }
    Projector {
        // Retail reads them when AttachProjector builds the projection.
        attach: [
            MaterialBlendingOp, FrameBufferBlendingOp, ProjTexture, FOV, MaxTraceDistance, bProjectBSP, bProjectTerrain,
            bProjectStaticMesh, bProjectParticles, bProjectActor, bClipBSP, bProjectOnUnlit, bGradient, ProjectTag,
            GradientTexture,
        ],
        script: [bLevelStatic, bUseProjectors, bReprojectAfterLoad],
        editor: [bProjectOnAlpha, bProjectOnParallelBSP, OldLocation],
        internal: [FrustumPlanes, FrustumVertices, Box, RenderInfo, GradientMatrix, Matrix],
    }
    ReachSpec {
        vm: [Start, End, CollisionRadius, CollisionHeight, reachFlags, MaxLandingVelocity, bForced, Distance],
        editor: [bPruned],
    }
    SavedMove {
        script: [NextMove, TimeStamp, Delta, bRun, bDuck, bPressedJump, DoubleClickMove],
    }
    SceneManager {
        vm: [
            Actions, bLooping, NextSceneTag, bLetPlayerSkip, bLetPlayerFastForward, PctSceneComplete, CurrentAction,
            SceneSpeed, TotalSceneTime, Viewer, OldPawn, bIsRunning, bIsSceneStarted, CurrentTime, SampleLocations,
            SubActions, CamOrientation, PrevOrientation, RotInterpolator, CameraShake, TimeDilation,
        ],
        script: [
            Affect, AffectedActor, bCinematicView, PlayerScriptTag, bLetPlayerSkipIfSeen, PrecedingScenesPawn,
            bForbidPausing, CantSkipMessage,
        ],
        unused: [DollyOffset],
    }
    Scout {
        vm: [MaxLandingVelocity],
    }
    Shader {
        load: [
            Opacity, Specular, SpecularityMask, SelfIlluminationMask, Detail, DetailScale, OutputBlending, TwoSided,
            Wireframe, ModulateStaticLighting2X,
        ],
        vm: [Diffuse, SelfIllumination],
        unused: [PerformLightingOnSpecularPass],
    }
    ShadowBitmapMaterial {
        vm: [CullDistance],
        script: [ShadowActor, LightDirection, LightDistance, LightFOV, Dirty, Invalid],
        internal: [TextureInterfaces],
        unused: [bBlobShadow, ShadowDarkness, BlobShadow],
    }
    SparkEmitter {
        load: [LineSegmentsRange, TimeBeforeVisibleRange, TimeBetweenSegmentsRange],
        internal: [
            VertexBuffer, IndexBuffer, VerticesPerParticle, IndicesPerParticle, PrimitivesPerParticle, SparkData,
            NumSegments,
        ],
    }
    SpriteEmitter {
        written: [UseDirectionAs, ProjectionNormal, RealProjectionNormal],
    }
    StaticMeshActor {
        script: [MyDamageType, DamagePerHit, ThrowStrength],
    }
    StationaryWeapons {
        script: [TeamIndex, Meshes, bActive],
        editor: [bLastActive],
        unused: [bIgnoreTeammates],
    }
    SubActionCameraEffect {
        vm: [CameraEffect, StartAlpha, EndAlpha, DisableAfterDuration],
    }
    SubActionCameraShake {
        vm: [Shake],
    }
    SubActionFade {
        vm: [bFadeOut, FadeColor],
    }
    SubActionFOV {
        vm: [FOV],
    }
    SubActionGameSpeed {
        vm: [GameSpeed],
    }
    SubActionOrientation {
        vm: [CamOrientation],
    }
    SubActionSceneSpeed {
        vm: [SceneSpeed],
    }
    SubActionTrigger {
        vm: [EventName],
    }
    SubtitleManager {
        vm: [SubSound, Priority, InvalidSounds, InvalidTime, PendingSounds, SubTag, ActorID],
        script: [
            TextColor, NameColor, Subtitle, SpeakerName, DisplayTime, ActorTextColor, ActorName, ActorNameColor,
            DefaultColor, DefaultNameColor, AppealForPlayerColor, EnemyColor, PlayerColor,
        ],
    }
    TeamInfo {
        script: [TeamName, Size, Score, TeamIndex, TeamIcon, HomeBase, DefaultPlayerClass, ColorNames],
        editor: [TeamColor, AltTeamColor],
    }
    Teleporter {
        load: [URL],
        vm: [bEnabled],
        script: [
            bChangesVelocity, bChangesYaw, bReversesX, bReversesY, bReversesZ, TargetVelocity, TriggerActor,
            TriggerActor2, LastFired,
        ],
        unused: [ProductRequired],
    }
    TerrainInfo {
        load: [
            TerrainMap, TerrainScale, Layers, DecoLayers, QuadVisibilityBitmap, EdgeTurnBitmap, TerrainSectorSize,
            Inverted, Vertices, HeightmapX, HeightmapY, VertexColors, OldHeightmap,
        ],
        editor: [ShowGrid, PaintedColor, OldTerrainMap, SelectedVertices],
        internal: [
            JustLoaded, DecoLayerData, Sectors, SectorsX, SectorsY, Primitive, FaceNormals, ToWorld, ToHeightmap,
            RenderCombinations, VertexStreams,
        ],
    }
    TerrainMaterial {
        internal: [Layers, RenderMethod, FirstPass],
    }
    TexCoordSource {
        load: [SourceChannel],
    }
    TexEnvMap {
        load: [EnvMapType],
    }
    TexMatrix {
        internal: [Matrix],
    }
    TexModifier {
        load: [TexCoordSource, TexCoordProjected],
        internal: [TexCoordCount],
    }
    TexOscillator {
        load: [
            UOscillationRate, VOscillationRate, UOscillationPhase, VOscillationPhase, UOscillationAmplitude,
            VOscillationAmplitude, UOscillationType, VOscillationType, UOffset, VOffset,
        ],
        internal: [M],
    }
    TexPanner {
        load: [PanDirection, PanRate],
        internal: [M],
    }
    TexRotator {
        load: [
            TexRotationType, UOffset, VOffset, OscillationRate, OscillationAmplitude, OscillationPhase,
            ConstantRotation,
        ],
        vm: [Rotation],
        internal: [M],
    }
    TexScaler {
        load: [UScale, VScale, UOffset, VOffset],
        internal: [M],
    }
    Texture {
        load: [
            Palette, Detail, DetailScale, Specular, bMasked, bAlphaTexture, bTwoSided, LODSet, AnimNext, MinFrameRate,
            MaxFrameRate, Mips, MinLOD, PrimeCount,
        ],
        editor: [bHasComp, CompFormat],
        internal: [
            __LastUpdateTime, AnimCurrent, Accumulator, RenderInterface, bRealtime, bRealtimeChanged, bParametric,
            PrimeCurrent,
        ],
        unused: [
            MipZero, MaxColor, InternalTime, DetailTexture, EnvironmentMap, EnvMapTransformType, bHighColorQuality,
            bHighTextureQuality, NormalLOD, MaxLOD,
        ],
    }
    Trigger {
        script: [
            TriggerType, Message, bTriggerOnceOnly, bInitiallyActive, ClassProximityType, RepeatTriggerTime,
            ReTriggerDelay, TriggerTime, DamageThreshold, TriggerActor, TriggerActor2, bSavedInitialCollision,
            bSavedInitialActive,
        ],
    }
    Vehicle {
        vm: [bActivated],
        script: [PartClass, VehicleParts, PartOffset, NumParts, bUpdating],
    }
    VehiclePart {
        script: [bUpdating],
    }
    Volume {
        load: [ZoneSounds, DecoList],
        script: [AssociatedActor, AssociatedActorTag, LocationPriority, LocationName],
    }
    WarpZoneInfo {
        // The other side's iWarpZone is the zone its warp scene starts in.
        tick: [iWarpZone, WarpCoords, OtherSideActor],
        script: [OtherSideURL, ThisTag, bNoTeleFrag, OtherSideLevel, Destinations, numDestinations],
    }
    WarpZoneMarker {
        vm: [markedWarpZone],
        script: [TriggerActor],
        editor: [TriggerActor2],
    }
    Weapon {
        vm: [bMeleeWeapon],
        script: [
            AmmoName, PickupAmmoCount, bPointing, bWeaponUp, bChangeWeapon, bCanThrow, bRapidFire, bForceReload,
            StopFiringTime, AutoSwitchPriority, FireOffset, CrossHair, ShakeRotMag, ShakeRotRate, ShakeRotTime,
            ShakeOffsetMag, ShakeOffsetRate, ShakeOffsetTime, TraceAccuracy, bSniping, aimerror, AIRating, MaxRange,
            AdjustedAim, FireSound, SelectSound, MessageNoAmmo, bForceFire, bForceAltFire, LeftHandedMesh, DisplayFOV,
            FlashTime, MuzzleScale, FlashOffsetY, FlashOffsetX, FlashLength, MuzzleFlashSize, MFTexture, FlashCount,
            bMuzzleFlash, bSetFlashTime, bDrawMuzzleFlash, InstFlash, InstFog,
        ],
        scripted: [TraceDist],
        editor: [bAutoFire, AmmoType, ReloadCount, Affector],
        unused: [
            WeaponDescription, NameColor, bSteadyToggle, bMuzzleFlashParticles, MuzzleFlashMesh, MuzzleFlashScale,
            MuzzleFlashStyle, MuzzleFlashTexture, FireAdjust,
        ],
    }
    WeaponAttachment {
        script: [FlashCount, FiringMode],
        editor: [bAutoFire],
        unused: [FiringSpeed],
    }
    ZoneInfo {
        tick: [bDistanceFog, DistanceFogColor, DistanceFogStart, DistanceFogEnd, ZoneEffect, EnvironmentMap, SkyZone],
        // Retail rebuilds Terrains from the TerrainInfo actors when the level loads; we gather those actors then.
        load: [
            bTerrainZone, Terrains, AmbientBrightness, AmbientHue, AmbientSaturation, ZoneSounds,
            bClearToFogColor,
        ],
        vm: [KillZ, bSoftKillZ],
        script: [ZoneTag, LocationName, bUseGlobalFog],
        // Retail's surface drawing never reads the two pan speeds: zone panning is not a retail feature.
        editor: [bFogZone, TexUPanSpeed, TexVPanSpeed],
    }
    FireTexture {
        load: [RenderHeat, bRising, SparksLimit, NumSparks, Sparks],
        editor: [
            SparkType, FX_Heat, FX_Size, FX_AuxSize, FX_Area, FX_Phase, FX_HorizSpeed, FX_VertSpeed, DrawMode, PenDownX,
            PenDownY, FX_Frequency,
        ],
        internal: [OldRenderHeat, RenderTable, StarStatus],
    }
    FractalTexture {
        editor: [DrawPhase, AuxPhase],
        internal: [UMask, VMask, GlobalPhase],
        unused: [LightOutput, SoundOutput],
    }
    IceTexture {
        load: [
            SourceTexture, Frequency, GlassTexture, PanningStyle, TimeMethod, HorizPanSpeed, VertPanSpeed, Amplitude,
            MoveIce, MasterCount, UDisplace, VDisplace, UPosition, VPosition,
        ],
        internal: [OldUDisplace, OldVDisplace, OldGlassTex, OldSourceTex, LocalSource, ForceRefresh],
        unused: [TickAccu],
    }
    WaterTexture {
        load: [WaveAmp, NumDrops, Drops],
        editor: [DropType, FX_Frequency, FX_Phase, FX_Size, FX_Depth],
        internal: [SourceFields, RenderTable, WaterParity, OldWaveAmp],
        unused: [FX_Amplitude, FX_Speed, FX_Radius, FX_Time, WaterTable],
    }
    WaveTexture {
        editor: [BumpMapLight],
        unused: [BumpMapAngle, PhongRange, PhongSize],
    }
    WetTexture {
        load: [SourceTexture],
        internal: [OldSourceTex, LocalSourceBitmap],
    }
    ACTION_WaitForEvent {
        script: [ExternalEvent, t],
    }
    FPSController {
        vm: [TargetRadius, bPendingStasis],
    }
    FPSGameInfo {
        vm: [HomeNodeLists, PathNodeList],
        script: [
            LivePawns, StasisPawns, MaxStasisPercent, bIsDemo, bIsValid, WaitingList, SongInfos, UnknownDiffStr,
            DebugTextX, DebugTextY, DebugTextHeight, DebugTextIndent,
        ],
    }
    FPSPawn {
        vm: [
            TimeTillStasis, bAllowStasis, PathCheckTimeActor, PathCheckTimePoint, bSliderStasis, bWantsToDeathCrawl,
            bIsDeathCrawling, bWasDeathCrawling, DeathCrawlRadius, DeathCrawlHeight, bIgnoreTimeDilation, bPersistent,
            HealthMax, bSimpleBasedPhysicsAnim,
        ],
        script: [
            bPlayerIsFriend, bPlayerIsEnemy, bIgnoresSenses, Gang, DonutLove, PawnInitialState, AttackTag,
            bCanEnterHomes, HomeTag, StartTimeTillStasis, bCanTeleportWithPlayer, SeeViewCone, bFriendWithAuthority,
            bAngryWithHomeInvaders, DamageMult, HeroTag, FriendDamageThreshold, StartAnimation, bBodyDisappears,
            bReportDeath, bIgnoresHearing, bUsePawnSlider, bKeepForMovie, bUseForErrands, bNoTriggerAttackPlayer,
            bRiotMode, CustomAnimLoop, GuitarMusicTag, CustomAnim, OneUnitInHealth, HealthPctConversion,
            bExtraFlammable, MyBodyFire, AttackRange, SafeRangeMin, MovementPct, DamageInstigator, MyLoopPoint,
            RagDollStartTime, bPlayer, NoisySpeed, StasisPartner, MyPrevDead, MyNextDead, DeathCrawlingPct,
            DeathCrawlRotationRate, bIsCowering, bPostLoadCalled, MyUrethra, bTravelledWithPlayer, OrigLevelName,
            bChunkedUp, MyBodyChem,
        ],
        scripted: [bIsKnockedOut],
        unused: [bDupPawn, DupPawn],
    }
    FPSPlayer {
        script: [
            bEnableDebugMenu, DefEmptySay, DefEmptyTeamSay, EmptySayDone, EmptyTeamSayDone, SayDoneStart, SayDoneEnd,
            TeamSayDoneStart, TeamSayDoneEnd, SExtra, TSExtra, JoyMouseInteractionClass, InputTrackerInteractionClass,
            JoyMouse, InputTracker,
        ],
    }
    ScriptedAction {
        script: [ActionString, bValidForTrigger, bRequiresValidGameInfo],
    }
    ScriptedController {
        vm: [CurrentAction],
        script: [
            PendingController, ActionNum, AnimsRemaining, SequenceScript, CurrentAnimation, bBroken, bShootTarget,
            bShootSpray, bPendingShoot, bFakeShot, bUseScriptFacing, ScriptedFocus, MyPlayerController, NumShots,
            FiringMode, IterationCounter, IterationSectionStart, SongHandle, bPendingDestroy, ShortCircuitScript,
        ],
    }
    ScriptedSequence {
        vm: [Actions],
        script: [ScriptControllerClass, bRequiresValidGameInfo],
    }
    SongThing {
        script: [
            bInitiallyTurnedOn, SongName, FadeInTime, FadeOutTime, bAttenuate, AttenuateVolume, AttenuateRadius,
            VolumeOverride, bLegacy, MusicHandle, bChannelInUse, bTurnedOn, bDelayedStart, NumTriesToStart,
        ],
    }
    SunCorona {
        tick: [SunDist, bActive],
        script: [Coronas],
    }
    InternetLink {
        scripted: [Port],
        editor: [LinkMode, Socket, RemoteSocket, PrivateResolveInfo, DataPending, ReceiveMode],
    }
    TcpLink {
        editor: [LinkState, RemoteAddr, AcceptClass, SendFIFO],
    }
    UdpLink {
        script: [BroadcastAddr],
    }
    WebRequest {
        script: [URI, Username, Password, ContentLength, ContentType, RequestType],
        editor: [VariableMap],
    }
    WebResponse {
        script: [Connection, bSentText, bSentResponse],
        editor: [ReplacementMap, IncludePath, CharSet],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::classes::CLASSES;


    #[test]
    fn every_field_of_the_header_has_exactly_one_row() {
        let mut seen: Vec<Vec<u8>> = CLASSES.iter().map(|class| vec![0; class.fields.len()]).collect();
        for (field, _) in ROWS {
            let (class, own) = field.id();
            seen[class as usize][own as usize] += 1;
        }
        for (class, counts) in CLASSES.iter().zip(&seen) {
            for (declared, &count) in class.fields.iter().zip(counts) {
                assert_eq!(count, 1, "{}.{} has {count} rows", class.name, declared.name);
            }
        }
    }

    #[test]
    fn no_row_is_left_unread() {
        let unread: Vec<_> = ROWS.iter().filter(|(_, read)| *read == NativeRead::Unread).map(|(field, _)| field.declared().name).collect();
        assert!(unread.is_empty(), "unread rows: {unread:?}");
    }
}
