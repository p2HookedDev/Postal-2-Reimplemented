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
    /// Read once, when the map loads or the object appears.
    Load,
    /// Read by our natives inside the VM.
    Vm,
    /// Only scripts are known to use it, and our VM runs them; no retail C++ reader is checked yet.
    Script,
    /// Retail's single-player game never reads it: the editor, path building, the lighting bake or network play does.
    Editor,
    /// Retail reads it and we do not yet; the text says where retail reads it.
    Gap(&'static str),
    /// Neither our code nor a retail script uses it; retail's C++ may, unchecked.
    Unread,
}

impl NativeRead {
    pub fn label(self) -> &'static str {
        match self {
            Self::Drawn => "drawn",
            Self::Tick => "tick",
            Self::Written => "written",
            Self::Load => "load",
            Self::Vm => "vm",
            Self::Script => "script",
            Self::Editor => "editor",
            Self::Gap(_) => "gap",
            Self::Unread => "unread",
        }
    }
}

macro_rules! rows {
    ($($class:ident {
        $(drawn: [$($drawn:ident),* $(,)?],)?
        $(tick: [$($tick:ident),* $(,)?],)?
        $(written: [$($written:ident),* $(,)?],)?
        $(load: [$($load:ident),* $(,)?],)?
        $(vm: [$($vm:ident),* $(,)?],)?
        $(script: [$($script:ident),* $(,)?],)?
        $(editor: [$($editor:ident),* $(,)?],)?
        $(gap: [$($gap:ident => $reader:literal),* $(,)?],)?
        $(unread: [$($unread:ident),* $(,)?],)?
    })*) => {
        /// One row for every field the header holds: a row names the class that declares the field.
        pub const ROWS: &[(Field<Untyped>, NativeRead)] = &[$(
            $($((classes::$class::$drawn.erase(), NativeRead::Drawn),)*)?
            $($((classes::$class::$tick.erase(), NativeRead::Tick),)*)?
            $($((classes::$class::$written.erase(), NativeRead::Written),)*)?
            $($((classes::$class::$load.erase(), NativeRead::Load),)*)?
            $($((classes::$class::$vm.erase(), NativeRead::Vm),)*)?
            $($((classes::$class::$script.erase(), NativeRead::Script),)*)?
            $($((classes::$class::$editor.erase(), NativeRead::Editor),)*)?
            $($((classes::$class::$gap.erase(), NativeRead::Gap($reader)),)*)?
            $($((classes::$class::$unread.erase(), NativeRead::Unread),)*)?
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
        unread: [OrderedIndices, RealActiveParticles],
    }
    SuperSpriteEmitter {
        written: [LineStart, LineEnd, LocationShapeExtend, AllowParticleSpawn],
        unread: [CoordinateSystemExtend],
    }
    Commandlet {
        unread: [
            HelpCmd, HelpOneLiner, HelpUsage, HelpWebLink, HelpParm, HelpDesc, LogToStdout, IsServer, IsClient,
            IsEditor, LazyLoad, ShowErrorCount, ShowBanner,
        ],
    }
    Object {
        vm: [ObjectInternal, Outer, ObjectFlags, Name, Class],
    }
    Subsystem {
        unread: [ExecVtbl],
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
        load: [bDisturbFluidSurface, LifeSpan, AntiPortal, StaticMeshLOD],
        vm: [
            bNoDelete, bTimerLoop, bAlwaysTick, bStasis, bTrailerSameRotation, bTrailerPrePivot, bWorldGeometry,
            bOnlyAffectPawns, bTearOff, Physics, Role, LastRenderTime, KarmaMaxSpeed, TimerRate, TimerCounter, Level,
            Instigator, Inventory, Region, LatentFloat, Touching, PhysicsVolume, Acceleration, AttachTag, Attached,
            Brush, bCollideWhenPlacing, bTravel, bMovable, bShouldBaseAtStartup, TransientSoundVolume,
            TransientSoundRadius, CollisionRadius, CollisionHeight, bCollideWorld, bBlockPlayers, bProjTarget,
            bBlockZeroExtentTraces, bBlockNonZeroExtentTraces, bUseCylinderCollision, bBlockKarma,
            bSkipEncroachmentCheck, bIgnoreOutOfWorld, bBounce, bFixedRotationDir, bRotateToDesired, bInterpolating,
            bJustTeleported, Mass, Buoyancy, RotationRate, DesiredRotation, KParams, ForceType, ForceRadius, ForceScale,
        ],
        script: [
            bAnimByOwner, bCanTeleport, bHighDetail, bClientAnim, bNetDirty, bAlwaysRelevant, bReplicateInstigator,
            bReplicateMovement, bSkipActorPropertyReplication, bUpdateSimulatedPosition, bReplicateAnimations,
            SimAnimChannel, RemoteRole, LODBias, InitialState, Group, XLevel, Event, bHurtEntry, bGameRelevant,
            bDestroyInPainVolume, bPendingDelete, SurfaceType, bActorShadows, PendingTouch, SimAnim, SaveAnim,
            SaveFrame, SaveRate, NetPriority, bNetInitial, bNetOwner, bDemoRecording, bClientDemoRecording,
            bClientDemoNetFunc, bScriptInitialized, MessageClass, bReplicateSkin,
        ],
        editor: [
            LineColor, bShadowCast, bStaticLighting, bAutoAlignToTerrain, ColLocation, bHiddenEd, bHiddenEdGroup,
            bDirectional, bSelected, bEdShouldSnap, bPathColliding, RepSkin,
        ],
        unread: [
            bTicked, bOrientOnSlope, bNetTemporary, bNetOptional, bOnlyDirtyReplication, bAlwaysZeroBoneOffset,
            DeletedOnTick, NetTag, DrawLineActors, MeshInstance, ActorID, Leaves, Deleted, CollisionTag, LightingTag,
            ActorTag, JoinedTag, Projectors, NetUpdateFrequency, bNetRelevant, bEdSnap, bTempEditor, bObsolete,
            bPathTemp, bLockLocation, SpawnPropertyText, SpawnPropertyValue,
        ],
    }
    AdminBase {
        script: [bAdmin],
    }
    AIController {
        vm: [bAdjustFromWalls],
        script: [MyScript, Skill],
        unread: [bHunting],
    }
    AIMarker {
        unread: [markedScript],
    }
    AIScript {
        script: [ControllerClass, bLoggingEnabled, myMarker],
        unread: [bNavigate],
    }
    Ammo {
        script: [AmmoAmount],
    }
    Ammunition {
        script: [
            MaxAmmo, AmmoAmount, bRecommendSplashDamage, bTossed, bTrySplash, bLeadTarget, bInstantHit, bSplashDamage,
            ProjectileClass, WarnTargetPct, RefireRate,
        ],
        unread: [PickupAmmo, MyDamageType, FireSound],
    }
    AnimNotify {
        unread: [Revision],
    }
    AnimNotify_DestroyEffect {
        vm: [DestroyTag],
        unread: [bExpireParticles],
    }
    AnimNotify_Effect {
        vm: [EffectClass, Bone, OffsetLocation, OffsetRotation, Attach, Tag, DrawScale, DrawScale3D],
        unread: [LastSpawnedEffect],
    }
    AnimNotify_MatSubAction {
        unread: [SubAction],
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
        unread: [
            SheetsUsed, VerticesPerParticle, IndicesPerParticle, PrimitivesPerParticle, BeamValueSum, HFPoints,
            LFPoints, HitActors,
        ],
    }
    BitmapMaterial {
        load: [Format, UClampMode, VClampMode],
        script: [USize, VSize],
        unread: [UBits, VBits, UClamp, VClamp],
    }
    BlockingVolume {
        vm: [bClassBlocker, bAllowOnlySpecifiedClasses, bExactClassesOnly, BlockedClasses],
    }
    Brush {
        editor: [CsgOper, MainScale, PostScale, PolyFlags],
        unread: [UnusedLightMesh, PostPivot, TempScale, BrushColor, bColored],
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
            bCenter, SizeX, SizeY, Viewport,
        ],
        script: [SpaceY, Z, bNoSmooth, SmallFont],
        unread: [MedFont, BigFont, HugeFont, pCanvasUtil],
    }
    CheatManager {
        script: [LockedRotation],
    }
    ColorModifier {
        load: [Color, RenderTwoSided, AlphaBlend],
    }
    Combiner {
        drawn: [CombineOperation, AlphaOperation, Material1, Material2, Mask, InvertMask, Modulate2X, Modulate4X],
    }
    Console {
        script: [
            ConsoleKey, TypingKey, bTypingKey, HistoryTop, HistoryBot, HistoryCur, TypedStr, History, bTyping,
            bIgnoreKeys, bGotKeyBindings,
        ],
        unread: [bAlt],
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
            Handedness, bGodMode, bControlAnimations, AttitudeToPlayer, bRun, bDuck, bFire, bAltFire, Target, VoiceType,
            OldMessageTime, PlayerReplicationInfoClass, PawnClass, PreviousPawnClass, ViewX, ViewY, ViewZ, StartSpot,
            LastPawnWeapon,
        ],
        unread: [home],
    }
    Cubemap {
        load: [Faces],
        unread: [CubemapRenderInterface],
    }
    DamageType {
        vm: [FlashFog],
        script: [
            DeathString, FemaleSuicide, MaleSuicide, bArmorStops, GibModifier, PawnDamageEffect, PawnDamageEmitter,
            PawnDamageSounds, LowGoreDamageEffect, LowGoreDamageEmitter, LowGoreDamageSounds, LowDetailEffect,
            LowDetailEmitter, DamageDesc, DamageThreshold,
        ],
        unread: [
            ViewFlash, ViewFog, DamageEffect, DamageWeaponName, bInstantHit, bFastInstantHit, FlashScale, DamageKick,
        ],
    }
    Decoration {
        vm: [bPushable, Health],
        script: [
            bDamageable, bPushSoundPlaying, bSplash, PushSound, EndPushSound, contents, NumFrags, FragSkin, FragType,
            FragMomentum, SplashTime,
        ],
        unread: [EffectWhenDestroyed, numLandings],
    }
    DecorationList {
        unread: [Decorations],
    }
    Door {
        vm: [MyDoor],
        script: [DoorTag, DoorTrigger, RecommendedTrigger, bInitiallyClosed, bBlockedWhenClosed, bDoorOpen],
        editor: [bTempNoCollide],
    }
    Emitter {
        drawn: [Emitters],
        load: [AutoReset, AutoDestroy, GlobalOffsetRange, TimeTillResetRange, DisableFogging],
        unread: [
            Initialized, BoundingBox, EmitterRadius, EmitterHeight, ActorForcesEnabled, GlobalOffset, TimeTillReset,
            UseParticleProjectors, ParticleMaterial, DeleteParticleEmitters,
        ],
    }
    Engine {
        unread: [
            Cylinder, Client, Audio, GRenDev, GSteam, bShowFrameRate, bShowRenderStats, bShowHardwareStats,
            bShowGameStats, bShowAnimStats, bShowNetStats, bShowHistograph, bShowXboxMemStats, bShowMatineeStats,
            bShowAudioStats, TickCycles, GameCycles, ClientCycles, CacheSizeMegs, UseSound, CurrentTickRate, C_WorldBox,
            C_GroundPlane, C_GroundHighlight, C_BrushWire, C_Pivot, C_Select, C_Current, C_AddWire, C_SubtractWire,
            C_GreyWire, C_BrushVertex, C_BrushSnap, C_Invalid, C_ActorWire, C_ActorHiWire, C_Black, C_White, C_Mask,
            C_SemiSolidWire, C_NonSolidWire, C_WireBackground, C_WireGridAxis, C_ActorArrow, C_ScaleBox, C_ScaleBoxHi,
            C_ZoneWire, C_Mover, C_OrthoBackground, C_StaticMesh, C_VolumeBrush, C_ConstraintLine, C_AnimMesh,
            C_TerrainWire, C_KActor, C_ExplodableActor, C_DayBlocker,
        ],
    }
    FadeColor {
        unread: [Color1, Color2, FadePeriod, FadePhase, ColorFadeType],
    }
    FileLog {
        unread: [LogAr, LogFileName],
    }
    FinalBlend {
        load: [FrameBufferBlending, AlphaTest, TwoSided, AlphaRef],
        unread: [ZWrite, ZTest],
    }
    FluidSurfaceInfo {
        load: [
            FluidHeightScale, FluidSpeed, FluidDamping, FluidNoiseFrequency, FluidNoiseStrength, UTiles, UOffset,
            VTiles, VOffset, AlphaCurveScale, AlphaHeightScale, AlphaMax, RippleVelocityFactor, ClampBitmap, WarmUpTime,
            UpdateRate,
        ],
        vm: [FluidGridType, FluidGridSpacing, FluidXSize, FluidYSize],
        script: [ShootStrength, TouchStrength, ShootEffect, OrientShootEffect, TouchEffect, OrientTouchEffect],
        editor: [TestRipple, TestRippleSpeed, TestRippleStrength, TestRippleRadius, ClampTerrain],
        unread: [
            bShowBoundingBox, Verts0, Verts1, VertAlpha, LatestVerts, FluidBoundingBox, FluidOrigin, TimeRollover,
            TestRippleAng, Primitive, Oscillators, bHasWarmedUp,
        ],
    }
    FluidSurfaceOscillator {
        load: [FluidInfo, Frequency, Phase, Strength],
        vm: [Radius],
        unread: [OscTime],
    }
    GameEngine {
        unread: [
            GLevel, GEntry, GPendingLevel, LastURL, ServerActors, ServerPackages, FramePresentPending,
            ProgressBarController, ProgressBarTotalSteps, ProgressBarSteps, ProgressBarPhase, ProgressBarEnabled,
            ProgressBarPercent, ProgressBarTimer, ProgressBarDummy, ProgressBarMap, DrawToAllFrameBuffers,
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
        unread: [
            bCanChangeSkin, GameUMenuType, MultiplayerUMenuType, GameOptionsMenuType, OtherMesgGroup,
            bUseDynamicShadows,
        ],
    }
    GameReplicationInfo {
        vm: [bTeamGame],
        script: [
            GameName, GameClass, bStopCountDown, bMatchHasBegun, RemainingTime, ElapsedTime, RemainingMinute,
            SecondCount, GoalScore, TimeLimit, MaxLives, Teams, ServerName, AdminName, AdminEmail, MOTDLine1, MOTDLine2,
            MOTDLine3, MOTDLine4, Winner, PRIArray, FlagPos, FlagState, FlagHolder,
        ],
        unread: [ShortName, ServerRegion],
    }
    GameStats {
        script: [TempLog, GRI, LogFileName],
    }
    HUD {
        vm: [TextureMovie],
        script: [
            SmallFont, MedFont, BigFont, LargeFont, nextHUD, PlayerOwner, bCinematicView, ScoreBoard, bShowScores,
            bShowDebugInfo, bHideCenterMessages, bBadConnectionAlert, bMessageBeep, PausedMessage, PrecachingMessage,
            Movie, MoviePosX, MoviePosY, TexMovieTop, TexMovieLeft, TexMovieBottom, TexMovieRight, TexMovieTranslucent,
            bHideHUD, TextMessages, MessageLife,
        ],
        unread: [HUDConfigWindowType, LoadingMessage, SavingMessage, ConnectingMessage],
    }
    I3DL2Listener {
        unread: [
            EnvironmentSize, EnvironmentDiffusion, Room, RoomHF, RoomLF, DecayTime, DecayHFRatio, DecayLFRatio,
            Reflections, ReflectionsDelay, ReflectionsPan, Reverb, ReverbDelay, ReverbPan, EchoTime, EchoDepth,
            ModulationTime, ModulationDepth, RoomRolloffFactor, AirAbsorptionHF, HFReference, LFReference,
            bDecayTimeScale, bReflectionsScale, bReflectionsDelayScale, bReverbScale, bReverbDelayScale, bEchoTimeScale,
            bModulationTimeScale, bDecayHFLimit, Environment, Updated,
        ],
    }
    Interaction {
        script: [bActive, bVisible, bRequiresTick, ViewportOwner, Master],
    }
    InteractionMaster {
        vm: [BaseMenu, Console, GlobalInteractions],
        unread: [Client],
    }
    Inventory {
        script: [
            InventoryGroup, GroupOffset, bDisplayableInv, bTossedOut, PickupClass, Charge, PlayerViewOffset, BobDamping,
            ThirdPersonActor, ThirdPersonMesh, ThirdPersonStaticMesh, ThirdPersonScale, ThirdPersonRelativeLocation,
            ThirdPersonRelativeRotation, AttachmentClass, Icon, ItemName,
        ],
        unread: [StatusIcon],
    }
    InventorySpot {
        vm: [markedItem],
    }
    JumpDest {
        script: [UpstreamPaths, NeededJump],
        unread: [NumUpstreamPaths],
    }
    JumpPad {
        script: [JumpVelocity, JumpTarget, JumpModifier],
    }
    KActor {
        script: [bKTakeShot, ImpactSounds, ImpactVolume, ImpactInterval, LastImpactTime, bPawnMovesMe],
    }
    KarmaParams {
        vm: [
            KMass, KLinearDamping, KAngularDamping, KStartEnabled, bKNonSphericalInertia, bKStayUpright, bKAllowRotate,
        ],
        unread: [KAng3],
    }
    KarmaParamsCollision {
        vm: [KFriction, KRestitution, KImpactThreshold],
        unread: [KarmaData, KScale],
    }
    KarmaParamsRBFull {
        vm: [KInertiaTensor, KCOMOffset],
    }
    KarmaParamsSkel {
        vm: [KSkeleton],
    }
    KCarWheelJoint {
        vm: [bKSteeringLocked, KSuspLowLimit, KSuspHighLimit, KSuspStiffness, KSuspDamping, KSuspRef],
        unread: [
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
        unread: [KConstraintData],
    }
    KHinge {
        vm: [
            KHingeType, KStiffness, KDamping, KDesiredAngVel, KMaxTorque, KDesiredAngle, KAltDesiredAngle,
            KUseAltDesired,
        ],
        script: [KCurrentAngle],
        unread: [KProportionalGap],
    }
    KTire {
        unread: [
            WheelJoint, RollFriction, LateralFriction, RollSlip, LateralSlip, MinSlip, SlipRate, Softness, Adhesion,
            Restitution, GroundSlipVel, GroundSlipVec, SpinSpeed,
        ],
    }
    KVehicle {
        script: [Steering, Throttle, CamPosIndex, CamPos, Driver, ExitPos, bLookSteer, LookSteerSens],
        unread: [ExitRot, DrivePos, DriveRot, bAutoDrive],
    }
    Ladder {
        vm: [MyLadder],
        script: [LadderList],
    }
    LadderVolume {
        vm: [LookDir, ClimbDir, bNoPhysicalLadder],
        script: [ClimbingAnimation, WallDir, LadderList, bAutoPath, PendingClimber],
        unread: [TopAnimation],
    }
    LevelInfo {
        drawn: [TimeDilation],
        load: [Brightness],
        vm: [
            TimeSeconds, TimeSecondsAlways, Year, Month, Day, DayOfWeek, Hour, Minute, Second, Millisecond, Pauser,
            bStartup, NetMode, Game, NavigationPointList, ControllerList, NextURL, NextSwitchCountdown,
        ],
        script: [
            PauseDelay, Title, Author, IdealPlayerCountMax, LevelEnterText, bPlayersOnly, bHighDetailMode, bDropDetail,
            bLevelChange, Song, LevelAction, ComputerName, EngineVersion, MinNetVersion, PhysicsVolumeList, bNextItems,
            ObjectPool, AchievementManager, bStatsValid,
        ],
        // The level summary the menus list; only net-game script reads IdealPlayerCountMin.
        editor: [
            Description, Screenshot, DecoTextName, IdealPlayerCountMin, Summary, VisibleGroups, bPathsRebuilt,
            CameraLocationDynamic, CameraLocationTop, CameraLocationFront, CameraLocationSide, CameraRotationDynamic,
        ],
        unread: [
            bGrabBagCompatible, SinglePlayerTeamSize, LocalizedPkg, SelectedGroups, HideFromMenus, bLonePlayer,
            bBegunPlay, bAggressiveLOD, bPhysicsVolumesInitialized, PlayerDoppler, DefaultTexture, WireframeTexture,
            WhiteSquareTexture, LargeVertex, HubStackLevel, bNeverPrecache, DefaultGameType,
        ],
    }
    LevelSummary {
        script: [Title, Author, Description, Screenshot, DecoTextName, IdealPlayerCountMin, IdealPlayerCountMax],
        unread: [bGrabBagCompatible, HideFromMenus, SinglePlayerTeamSize, LevelEnterText],
    }
    LiftCenter {
        script: [MyLift, LiftTrigger, RecommendedTrigger, MaxDist2D, LiftOffset],
        unread: [LiftTag],
    }
    LiftExit {
        script: [LiftTag, MyLift, KeyFrame],
        unread: [SuggestedKeyFrame],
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
        unread: [Comment, bSmoothCorner],
    }
    Material {
        script: [FallbackMaterial, SurfaceType],
        unread: [DefaultMaterial, UseFallback, Validated],
    }
    MaterialSwitch {
        load: [Materials],
        script: [Current],
    }
    MatSubAction {
        vm: [Delay, Duration, Status, PctStarting, PctEnding, PctDuration],
        unread: [Icon, Desc],
    }
    MeshEmitter {
        written: [UseMeshBlendMode, RenderTwoSided],
        vm: [StaticMesh],
        unread: [UseParticleColor, MeshExtent],
    }
    Modifier {
        vm: [Material],
    }
    MotionBlur {
        vm: [BlurAlpha],
        unread: [RenderTargets, LastFrameTime],
    }
    Mover {
        vm: [MoverGlideType, KeyNum, Follower, KeyPos, KeyRot, BasePos, OldPos, BaseRot, OldRot, PhysAlpha, PhysRate],
        script: [
            MoverEncroachType, BumpType, PrevKeyNum, NumKeys, MoveTime, StayOpenTime, OtherTime, EncroachDamage,
            bTriggerOnceOnly, bSlave, bUseTriggered, bDamageTriggered, PlayerBumpEvent, BumpEvent, SavedTrigger,
            DamageThreshold, numTriggerEvents, Leader, ReturnGroup, DelayTime, OpeningSound, OpenedSound, ClosingSound,
            ClosedSound, MoveAmbientSound, myMarker, bOpening, bDelaying, bClientPause, bClosed, SimOldPos,
            SimOldRotPitch, SimOldRotYaw, SimOldRotRoll, SimInterpolate, RealPosition, RealRotation, ClientUpdate,
        ],
        // Retail turns a rotating mover whether or not it was drawn; only the editor's path review reads bNoAIRelevance.
        editor: [WorldRaytraceKey, BrushRaytraceKey, bDynamicLightMover, SavedPos, SavedRot, bAutoDoor, bNoAIRelevance],
        unread: [OldPrePivot, bPlayerOnly],
    }
    Movie {
        unread: [FMovie],
    }
    MovieTexture {
        script: [Movie, MovieFilename],
        unread: [FrameRate],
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
        editor: [ProscribedPaths, ForcedPaths, bPathsChanged],
        unread: [
            visitedWeight, bestPathWeight, previousPath, bAutoBuilt, bNoAutoConnect, bNotBased, bDestinationOnly,
            bSourceOnly, bMustBeReachable,
        ],
    }
    // Retail's note code is only the editor's map check.
    Note {
        editor: [Text, DisplayInEditor, TextColor, FontSize],
    }
    OpacityModifier {
        load: [Opacity],
        unread: [bOverrideTexModifier],
    }
    Palette {
        unread: [Colors],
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
            RelativeWarmupTime,
        ],
        load: [Texture],
        vm: [Owner, ActiveParticles],
        editor: [ResetAfterChange],
        unread: [
            ExtentMultiplier, UseCollisionPlanes, CollisionPlanes, Name, Initialized, Inactive, InactiveTime, Particles,
            ParticleIndex, PPSFraction, BoundingBox, RealExtentMultiplier, RealDisableFogging, AllParticlesDead,
            WarmedUp, OtherIndex, InitialDelay, GlobalOffset, TimeTillReset, PS2Data, MaxActiveParticles,
            CurrentCollisionSoundIndex, MaxSizeScale, KillPending,
        ],
    }
    ParticleMaterial {
        load: [RenderTwoSided, AlphaTest, AlphaRef],
        unread: [
            ParticleBlending, BlendBetweenSubdivisions, UseTFactor, BitmapMaterial, ZTest, ZWrite, Wireframe,
            AcceptsProjectors, NumProjectors, Projectors,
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
            ReducedDamageType,
        ],
        script: [
            bJustLanded, bUpAndOut, bWarping, bCountJumps, bIgnoreForces, bSteadyFiring, bCanBeBaseForPawns, bThumped,
            bInvulnerableBody, bIsFemale, bAutoActivate, bCanPickupInventory, bUpdatingDisplay, bDontPossess,
            bIgnorePlayFiring, FlashCount, AIScriptTag, SkillModifier, SpawnTime, OwnerName, PendingWeapon, SplashTime,
            UnderWaterTime, LastPainTime, Bob, LandBob, AppliedBob, bobtime, WalkBob, DamageScaling, MenuName, Shadow,
            BloodEffect, LowDetailBlood, LowGoreBlood, ControllerClass, CarcassCollisionHeight, LandMovementState,
            WaterMovementState, LastStartSpot, LastStartTime, AnimStatus, TearOffMomentum, bReplicateMovementAnim,
        ],
        // Retail's walking caps a crouched pawn's speed with WalkingPct; no native code reads CrouchedPct.
        editor: [CrouchedPct],
        unread: [
            bSimulateGravity, bAutoFire, bRollToDesired, noise1other, noise2other, LastPainSound, RootBone,
            RepMovementAnim,
        ],
    }
    PhysicsVolume {
        load: [bDistanceFog, DistanceFogColor, DistanceFogStart, DistanceFogEnd],
        vm: [
            ZoneVelocity, Gravity, GroundFriction, TerminalVelocity, Priority, FluidFriction, bBounceVelocity,
            bWaterVolume, CullTag, bPainCausing, DamageType, DamagePerSec,
        ],
        script: [
            EntrySound, ExitSound, EntryActor, ExitActor, ViewFlash, ViewFog, bDestructive, bNoInventory,
            bMoveProjectiles, bNeutralZone, PainTimer, NextPhysicsVolume,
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
        unread: [vfOut, vfExec, ConfiguredLanSpeed],
    }
    PlayerController {
        vm: [
            Player, bWantsToSkip, bBehindView, ViewTarget, CameraEffects, DefaultFOV, FlashFog, myHUD, CheatManager,
            PlayerInput, AdminManager, SubtitleManager, FlashScale,
        ],
        script: [
            bLookUpStairs, bSnapToLevel, bAlwaysMouseLook, bKeyboardLook, bCenterView, bPrevWeapon, bNextWeapon,
            bFrozen, bPressedJump, bUpdatePosition, bIsTyping, bFixedCamera, bJumpStatus, bUpdating,
            bNeverSwitchOnPickup, bNeverSwitchItemOnPickup, bZooming, bAlwaysLevel, bSetTurnRot, bCheatFlying,
            bFreeCamera, bZeroRoll, bCameraPositionLocked, ReceivedSecretChecksum, AimingHelp, WaitDelay, aBaseX,
            aBaseY, aMouseX, aMouseY, aForward, aTurn, aStrafe, aUp, aLookUp, bStrafe, bSnapLevel, bLook, bFreeLook,
            bTurn180, bTurnToNearest, bXAxis, bYAxis, DoubleClickDir, CameraDist, DesiredFOV, ZoomLevel,
            DesiredFlashScale, ConstantGlowScale, InstantFlash, DesiredFlashFog, ConstantGlowFog, InstantFog,
            TargetViewRotation, TargetEyeHeight, TargetWeaponViewOffset, LastPlaySound, Song, Transition, SavedMoves,
            FreeMoves, PendingMove, CurrentTimeStamp, LastUpdateTime, ServerTimeStamp, TimeMargin, ClientUpdateTime,
            MaxTimeMargin, ProgressMessage, ProgressColor, ProgressTimeOut, QuickSaveString, ViewingFrom, OwnCamera,
            TravelFailTitle, TravelFailText, GameReplicationInfo, ngWorldSecret, ShakeOffsetRate, ShakeOffset,
            ShakeOffsetTime, ShakeOffsetMax, ShakeRotRate, ShakeRotMax, ShakeRot, ShakeRotTime, TurnTarget, GroundPitch,
            TurnRot180, OldFloor, CheatClass, InputClass, LastPingUpdate, ExactPing, OldPing, OldMouseX, OldMouseY,
            UseMouseX, UseMouseY, LastMouseTimeX, LastMouseTimeY, SubtitleLangIndex, HackedFOV,
        ],
        unread: [
            ngSecretSet, aBaseZ, ShowFlags, Misc1, Misc2, RendMap, OrthoZoom, AnnouncerVolume, OldClientWeapon,
            WeaponUpdate, NoPauseMessage, LocalMessageClass, MaxShakeRoll, MaxShakeOffset, ShakeRollRate, ShakeRollTime,
            EnemyTurnSpeed, DemoViewPitch, DemoViewYaw, StartedFiring, OldAmmo, AddUp, AddRot,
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
            Score, Deaths, HasFlag, Ping, PlayerVolume, PlayerZone, NumLives, PlayerName, OldName, PlayerID, TeamID,
            VoiceType, bAdmin, bIsFemale, bIsSpectator, bOnlySpectator, bWaitingPlayer, bReadyToPlay, bOutOfLives, bBot,
            bReceivedPing, StartTime, StringDead, StringSpectating, StringUnknown, GoalsScored, Kills,
        ],
        unread: [PreviousName],
    }
    PlayerStart {
        vm: [bEnabled],
        script: [TeamNumber, bSinglePlayerStart, bPrimaryStart, LastSpawnCampTime],
        unread: [bCoopStart],
    }
    Powerups {
        script: [
            NumCopies, bCanHaveMultipleCopies, bAutoActivate, bActivatable, bActive, ExpireMessage, ActivateSound,
            DeActivateSound,
        ],
    }
    Projectile {
        vm: [MaxSpeed],
        script: [speed, TossZ, Damage, DamageRadius, MomentumTransfer, MyDamageType, ExplosionDecal, ExploWallOut],
        unread: [SpawnSound, ImpactSound],
    }
    Projector {
        load: [
            MaterialBlendingOp, FrameBufferBlendingOp, ProjTexture, FOV, MaxTraceDistance, bProjectBSP, bProjectTerrain,
            bProjectStaticMesh, bProjectParticles, bProjectActor, bClipBSP, bProjectOnUnlit, bGradient, ProjectTag,
            GradientTexture,
        ],
        script: [bLevelStatic, bUseProjectors, bReprojectAfterLoad],
        editor: [bProjectOnAlpha, bProjectOnParallelBSP],
        unread: [FrustumPlanes, FrustumVertices, Box, RenderInfo, GradientMatrix, Matrix, OldLocation],
    }
    ReachSpec {
        vm: [Start, End, CollisionRadius, CollisionHeight, reachFlags, MaxLandingVelocity, bForced, Distance],
        unread: [bPruned],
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
        unread: [DollyOffset],
    }
    Scout {
        vm: [MaxLandingVelocity],
    }
    Shader {
        load: [Opacity, Specular, SpecularityMask, SelfIlluminationMask, Detail, DetailScale, OutputBlending, TwoSided],
        vm: [Diffuse, SelfIllumination],
        unread: [Wireframe, ModulateStaticLighting2X, PerformLightingOnSpecularPass],
    }
    ShadowBitmapMaterial {
        vm: [CullDistance],
        script: [ShadowActor, LightDirection, LightDistance, LightFOV, Dirty, Invalid],
        unread: [TextureInterfaces, bBlobShadow, ShadowDarkness, BlobShadow],
    }
    SparkEmitter {
        unread: [
            LineSegmentsRange, TimeBeforeVisibleRange, TimeBetweenSegmentsRange, SparkData, VertexBuffer, IndexBuffer,
            NumSegments, VerticesPerParticle, IndicesPerParticle, PrimitivesPerParticle,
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
        unread: [bIgnoreTeammates, bLastActive],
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
        vm: [SubSound, Priority, InvalidSounds, InvalidTime, PendingSounds, SubTag],
        script: [
            TextColor, NameColor, Subtitle, SpeakerName, DisplayTime, ActorTextColor, ActorName, ActorNameColor,
            DefaultColor, DefaultNameColor, AppealForPlayerColor, EnemyColor, PlayerColor,
        ],
        unread: [ActorID],
    }
    TeamInfo {
        script: [TeamName, Size, Score, TeamIndex, TeamIcon, HomeBase, DefaultPlayerClass, ColorNames],
        unread: [TeamColor, AltTeamColor],
    }
    Teleporter {
        load: [URL],
        vm: [bEnabled],
        script: [
            bChangesVelocity, bChangesYaw, bReversesX, bReversesY, bReversesZ, TargetVelocity, TriggerActor,
            TriggerActor2, LastFired,
        ],
        unread: [ProductRequired],
    }
    TerrainInfo {
        load: [TerrainMap, TerrainScale, Layers, DecoLayers, QuadVisibilityBitmap, EdgeTurnBitmap],
        unread: [
            TerrainSectorSize, Inverted, JustLoaded, DecoLayerData, Sectors, Vertices, HeightmapX, HeightmapY, SectorsX,
            SectorsY, Primitive, FaceNormals, ToWorld, ToHeightmap, SelectedVertices, ShowGrid, RenderCombinations,
            VertexStreams, VertexColors, PaintedColor, OldTerrainMap, OldHeightmap,
        ],
    }
    TerrainMaterial {
        unread: [Layers, RenderMethod, FirstPass],
    }
    TexCoordSource {
        load: [SourceChannel],
    }
    TexEnvMap {
        load: [EnvMapType],
    }
    TexMatrix {
        unread: [Matrix],
    }
    TexModifier {
        load: [TexCoordSource],
        unread: [TexCoordCount, TexCoordProjected],
    }
    TexOscillator {
        load: [
            UOscillationRate, VOscillationRate, UOscillationPhase, VOscillationPhase, UOscillationAmplitude,
            VOscillationAmplitude, UOscillationType, VOscillationType, UOffset, VOffset,
        ],
        unread: [M],
    }
    TexPanner {
        load: [PanDirection, PanRate],
        unread: [M],
    }
    TexRotator {
        load: [TexRotationType, UOffset, VOffset, OscillationRate, OscillationAmplitude, OscillationPhase],
        vm: [Rotation],
        unread: [M, ConstantRotation],
    }
    TexScaler {
        load: [UScale, VScale, UOffset, VOffset],
        unread: [M],
    }
    Texture {
        load: [
            Palette, Detail, DetailScale, Specular, bMasked, bAlphaTexture, bTwoSided, LODSet, AnimNext, MinFrameRate,
            MaxFrameRate,
        ],
        unread: [
            MipZero, MaxColor, InternalTime, DetailTexture, EnvironmentMap, EnvMapTransformType, bHighColorQuality,
            bHighTextureQuality, bRealtime, bParametric, bRealtimeChanged, bHasComp, NormalLOD, MinLOD, MaxLOD,
            AnimCurrent, PrimeCount, PrimeCurrent, Accumulator, Mips, CompFormat, RenderInterface, __LastUpdateTime,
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
        script: [PartClass, VehicleParts, PartOffset, NumParts, bUpdating],
        unread: [bActivated],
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
        load: [iWarpZone, WarpCoords, OtherSideActor],
        script: [OtherSideURL, ThisTag, bNoTeleFrag, OtherSideLevel, Destinations, numDestinations],
    }
    WarpZoneMarker {
        vm: [markedWarpZone],
        script: [TriggerActor],
        unread: [TriggerActor2],
    }
    Weapon {
        vm: [bMeleeWeapon],
        script: [
            AmmoName, PickupAmmoCount, AmmoType, ReloadCount, bPointing, bWeaponUp, bChangeWeapon, bCanThrow,
            bRapidFire, bForceReload, StopFiringTime, AutoSwitchPriority, FireOffset, CrossHair, Affector, ShakeRotMag,
            ShakeRotRate, ShakeRotTime, ShakeOffsetMag, ShakeOffsetRate, ShakeOffsetTime, TraceAccuracy, bSniping,
            aimerror, AIRating, TraceDist, MaxRange, AdjustedAim, FireSound, SelectSound, MessageNoAmmo, bForceFire,
            bForceAltFire, LeftHandedMesh, DisplayFOV, FlashTime, MuzzleScale, FlashOffsetY, FlashOffsetX, FlashLength,
            MuzzleFlashSize, MFTexture, FlashCount, bMuzzleFlash, bSetFlashTime, bDrawMuzzleFlash, InstFlash, InstFog,
        ],
        unread: [
            WeaponDescription, NameColor, bSteadyToggle, bAutoFire, bMuzzleFlashParticles, MuzzleFlashMesh,
            MuzzleFlashScale, MuzzleFlashStyle, MuzzleFlashTexture, FireAdjust,
        ],
    }
    WeaponAttachment {
        script: [FlashCount, FiringMode],
        unread: [bAutoFire, FiringSpeed],
    }
    ZoneInfo {
        tick: [bDistanceFog, DistanceFogColor, DistanceFogStart, DistanceFogEnd],
        // Retail rebuilds Terrains from the TerrainInfo actors when the level loads; we gather those actors then.
        load: [SkyZone, bTerrainZone, Terrains, AmbientBrightness, AmbientHue, AmbientSaturation, ZoneSounds],
        vm: [KillZ, bSoftKillZ],
        script: [ZoneTag, LocationName, bUseGlobalFog],
        // Retail's surface drawing never reads the two pan speeds: zone panning is not a retail feature.
        editor: [bFogZone, TexUPanSpeed, TexVPanSpeed],
        unread: [bClearToFogColor, EnvironmentMap, ZoneEffect],
    }
    FireTexture {
        unread: [
            SparkType, RenderHeat, bRising, FX_Heat, FX_Size, FX_AuxSize, FX_Area, FX_Frequency, FX_Phase,
            FX_HorizSpeed, FX_VertSpeed, DrawMode, SparksLimit, NumSparks, Sparks, OldRenderHeat, RenderTable,
            StarStatus, PenDownX, PenDownY,
        ],
    }
    FractalTexture {
        unread: [UMask, VMask, LightOutput, SoundOutput, GlobalPhase, DrawPhase, AuxPhase],
    }
    IceTexture {
        load: [SourceTexture, Frequency],
        unread: [
            GlassTexture, PanningStyle, TimeMethod, HorizPanSpeed, VertPanSpeed, Amplitude, MoveIce, MasterCount,
            UDisplace, VDisplace, UPosition, VPosition, TickAccu, OldUDisplace, OldVDisplace, OldGlassTex, OldSourceTex,
            LocalSource, ForceRefresh,
        ],
    }
    WaterTexture {
        load: [WaveAmp, NumDrops, Drops],
        unread: [
            DropType, FX_Frequency, FX_Phase, FX_Amplitude, FX_Speed, FX_Radius, FX_Size, FX_Depth, FX_Time,
            SourceFields, RenderTable, WaterTable, WaterParity, OldWaveAmp,
        ],
    }
    WaveTexture {
        unread: [BumpMapLight, BumpMapAngle, PhongRange, PhongSize],
    }
    WetTexture {
        load: [SourceTexture],
        unread: [OldSourceTex, LocalSourceBitmap],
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
            HealthMax,
        ],
        script: [
            bPlayerIsFriend, bPlayerIsEnemy, bIgnoresSenses, Gang, DonutLove, PawnInitialState, AttackTag,
            bCanEnterHomes, HomeTag, StartTimeTillStasis, bCanTeleportWithPlayer, SeeViewCone, bFriendWithAuthority,
            bAngryWithHomeInvaders, DamageMult, HeroTag, FriendDamageThreshold, StartAnimation, bBodyDisappears,
            bReportDeath, bIgnoresHearing, bUsePawnSlider, bKeepForMovie, bUseForErrands, bNoTriggerAttackPlayer,
            bRiotMode, CustomAnimLoop, GuitarMusicTag, CustomAnim, OneUnitInHealth, HealthPctConversion,
            bExtraFlammable, MyBodyFire, AttackRange, SafeRangeMin, MovementPct, DamageInstigator, MyLoopPoint,
            RagDollStartTime, bPlayer, NoisySpeed, StasisPartner, MyPrevDead, MyNextDead, bIsKnockedOut,
            DeathCrawlingPct, DeathCrawlRotationRate, bIsCowering, bPostLoadCalled, MyUrethra, bTravelledWithPlayer,
            OrigLevelName, bChunkedUp, MyBodyChem,
        ],
        unread: [bDupPawn, DupPawn, bSimpleBasedPhysicsAnim],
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
        script: [Coronas],
        unread: [SunDist, bActive],
    }
    InternetLink {
        script: [Port],
        unread: [LinkMode, Socket, RemoteSocket, PrivateResolveInfo, DataPending, ReceiveMode],
    }
    TcpLink {
        script: [LinkState],
        unread: [RemoteAddr, AcceptClass, SendFIFO],
    }
    UdpLink {
        script: [BroadcastAddr],
    }
    WebRequest {
        script: [URI, Username, Password, ContentLength, ContentType, RequestType],
        unread: [VariableMap],
    }
    WebResponse {
        script: [Connection, bSentText, bSentResponse],
        unread: [ReplacementMap, IncludePath, CharSet],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::classes::CLASSES;

    const UNREAD: usize = 584;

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
    fn the_unread_rows_only_fall() {
        let unread = ROWS.iter().filter(|(_, read)| *read == NativeRead::Unread).count();
        assert!(unread <= UNREAD, "{unread} unread rows, more than {UNREAD}");
        assert_eq!(unread, UNREAD, "unread rows fell to {unread}: lower UNREAD to keep the gain");
    }
}
