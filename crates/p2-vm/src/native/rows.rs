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
    /// Retail's C++ working state (a pointer, cache, counter or handle) that our engine keeps its own way.
    Internal,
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
            Self::Internal => "internal",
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
        $(internal: [$($internal:ident),* $(,)?],)?
        $(gap: [$($gap:ident => $reader:expr),* $(,)?],)?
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
            $($((classes::$class::$internal.erase(), NativeRead::Internal),)*)?
            $($((classes::$class::$gap.erase(), NativeRead::Gap($reader)),)*)?
            $($((classes::$class::$unread.erase(), NativeRead::Unread),)*)?
        )*];
    };
}

const SPARK_SEGMENTS: &str = "Engine: USparkEmitter spawns and updates spark line segments";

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
        internal: [OrderedIndices],
        gap: [
            RealActiveParticles => "BaseFX: UStripEmitter SpawnParticle/RenderParticles keep the newest-first point order and draw the ribbon through it",
        ],
    }
    SuperSpriteEmitter {
        written: [LineStart, LineEnd, LocationShapeExtend, AllowParticleSpawn],
        unread: [CoordinateSystemExtend],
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
            ActorID, bOrientOnSlope,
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
            bDirectional, bSelected, bEdShouldSnap, bPathColliding, RepSkin, bNetTemporary, bNetOptional,
            bOnlyDirtyReplication, bAlwaysZeroBoneOffset, NetTag, DrawLineActors, NetUpdateFrequency, bNetRelevant,
            bEdSnap, bTempEditor, bObsolete, bPathTemp, bLockLocation,
        ],
        internal: [bTicked, MeshInstance, CollisionTag, Projectors],
        gap: [
            JoinedTag => "Engine: base-chain test treats actors with the same non-zero JoinedTag (Karma-joined) as one",
        ],
        unread: [DeletedOnTick, Leaves, Deleted, LightingTag, ActorTag, SpawnPropertyText, SpawnPropertyValue],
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
        gap: [markedScript => "Engine: IsIdentifiedAs also answers to its AIScript's name"],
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
            MaxAmmo, AmmoAmount, bRecommendSplashDamage, bTossed, bTrySplash, bLeadTarget, bInstantHit, bSplashDamage,
            ProjectileClass, WarnTargetPct, RefireRate,
        ],
        unread: [PickupAmmo, MyDamageType, FireSound],
    }
    AnimNotify {
        editor: [Revision],
    }
    AnimNotify_DestroyEffect {
        vm: [DestroyTag, bExpireParticles],
    }
    AnimNotify_Effect {
        vm: [EffectClass, Bone, OffsetLocation, OffsetRotation, Attach, Tag, DrawScale, DrawScale3D],
        unread: [LastSpawnedEffect],
    }
    AnimNotify_MatSubAction {
        gap: [SubAction => "Engine: Notify starts its SubAction in the owner's running Matinee scene"],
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
        internal: [HFPoints, LFPoints],
        gap: [
            SheetsUsed => "Engine: UBeamEmitter Initialize/RenderParticles size and draw the beam sheets from these counts",
            VerticesPerParticle => "Engine: UBeamEmitter Initialize/RenderParticles size and draw the beam sheets from these counts",
            IndicesPerParticle => "Engine: UBeamEmitter Initialize/RenderParticles size and draw the beam sheets from these counts",
            PrimitivesPerParticle => "Engine: UBeamEmitter Initialize/RenderParticles size and draw the beam sheets from these counts",
            BeamValueSum => "Engine: UBeamEmitter picks a BeamEndPoints entry by weight against this sum",
            HitActors => "Engine: UBeamEmitter UpdateActorHitList finds the actor per end point ActorTag and PTEP_Actor beams end at it",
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
        unread: [UnusedLightMesh],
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
        internal: [pCanvasUtil],
        unread: [MedFont, BigFont, HugeFont],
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
        gap: [CubemapRenderInterface => "Engine: GetRenderInterface hands the render device the cube texture"],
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
        vm: [bPushable, Health, numLandings],
        script: [
            bDamageable, bPushSoundPlaying, bSplash, PushSound, EndPushSound, contents, NumFrags, FragSkin, FragType,
            FragMomentum, SplashTime,
        ],
        unread: [EffectWhenDestroyed],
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
        load: [AutoReset, AutoDestroy, GlobalOffsetRange, TimeTillResetRange, DisableFogging],
        gap: [
            Initialized => "Engine: Tick initializes on the first tick (GlobalOffset, TimeTillReset, ParticleMaterial)",
            BoundingBox => "Engine: Tick sums the emitters' boxes for culling and projector checks",
            EmitterRadius => "Engine: Tick sizes the actor collision cylinder over the particles while an emitter uses actor forces",
            EmitterHeight => "Engine: Tick sizes the actor collision cylinder over the particles while an emitter uses actor forces",
            ActorForcesEnabled => "Engine: Tick sizes the actor collision cylinder over the particles while an emitter uses actor forces",
            GlobalOffset => "Engine: Tick draws GlobalOffset/TimeTillReset and resets the system when the time runs out",
            TimeTillReset => "Engine: Tick draws GlobalOffset/TimeTillReset and resets the system when the time runs out",
            UseParticleProjectors => "Engine: Render gathers projectors into the ParticleMaterial when any emitter AcceptsProjectors",
            ParticleMaterial => "Engine: emitters fill the actor ParticleMaterial each draw and pass it to the render device",
            DeleteParticleEmitters => "Engine: PostScriptDestroyed frees the emitter objects of a spawned emitter",
        ],
    }
    Engine {
        editor: [
            C_WorldBox, C_GroundPlane, C_GroundHighlight, C_BrushWire, C_Pivot, C_Select, C_Current, C_AddWire,
            C_SubtractWire, C_GreyWire, C_BrushVertex, C_BrushSnap, C_Invalid, C_ActorWire, C_ActorHiWire, C_Black,
            C_White, C_Mask, C_SemiSolidWire, C_NonSolidWire, C_WireBackground, C_WireGridAxis, C_ActorArrow,
            C_ScaleBox, C_ScaleBoxHi, C_ZoneWire, C_Mover, C_OrthoBackground, C_StaticMesh, C_VolumeBrush,
            C_ConstraintLine, C_AnimMesh, C_TerrainWire, C_KActor, C_ExplodableActor, C_DayBlocker,
        ],
        internal: [Cylinder, Client, Audio, GRenDev, GSteam, TickCycles, GameCycles, ClientCycles],
        gap: [
            bShowFrameRate => "Engine: STAT FPS toggles it; Render draws the frame-rate readout",
            bShowRenderStats => "Engine: STAT RENDER toggles it; Render draws render stats",
            bShowHardwareStats => "Engine: STAT HARDWARE toggles it; Render draws hardware stats",
            bShowGameStats => "Engine: STAT GAME toggles it; Render draws game stats",
            bShowAnimStats => "Engine: a STAT command toggles it; Render draws its stats block",
            UseSound => "Engine: InitAudio creates no audio device when UseSound is off",
        ],
        unread: [
            bShowNetStats, bShowHistograph, bShowXboxMemStats, bShowMatineeStats, bShowAudioStats, CacheSizeMegs,
            CurrentTickRate,
        ],
    }
    FadeColor {
        gap: [
            Color1 => "Engine: GetColor fades between Color1 and Color2 by period and phase",
            Color2 => "Engine: GetColor fades between Color1 and Color2 by period and phase",
            FadePeriod => "Engine: GetColor fades between Color1 and Color2 by period and phase",
            FadePhase => "Engine: GetColor fades between Color1 and Color2 by period and phase",
            ColorFadeType => "Engine: GetColor fades between Color1 and Color2 by period and phase",
        ],
    }
    FileLog {
        internal: [LogAr, LogFileName],
    }
    FinalBlend {
        load: [FrameBufferBlending, AlphaTest, TwoSided, AlphaRef],
        gap: [
            ZWrite => "D3DDrv: the material walk copies FinalBlend ZWrite/ZTest into the pass depth state",
            ZTest => "D3DDrv: the material walk copies FinalBlend ZWrite/ZTest into the pass depth state",
        ],
    }
    FluidSurfaceInfo {
        load: [
            FluidHeightScale, FluidSpeed, FluidDamping, FluidNoiseFrequency, FluidNoiseStrength, UTiles, UOffset,
            VTiles, VOffset, AlphaCurveScale, AlphaHeightScale, AlphaMax, RippleVelocityFactor, ClampBitmap, WarmUpTime,
            UpdateRate,
        ],
        vm: [FluidGridType, FluidGridSpacing, FluidXSize, FluidYSize],
        script: [ShootStrength, TouchStrength, ShootEffect, OrientShootEffect, TouchEffect, OrientTouchEffect],
        editor: [TestRipple, TestRippleSpeed, TestRippleStrength, TestRippleRadius, ClampTerrain, TestRippleAng],
        gap: [
            bShowBoundingBox => "Engine: AFluidSurfaceInfo render draws a debug box around the surface when set",
            Verts0 => "Engine: AFluidSurfaceInfo simulation and render keep the two height buffers, alpha and grid origin",
            Verts1 => "Engine: AFluidSurfaceInfo simulation and render keep the two height buffers, alpha and grid origin",
            VertAlpha => "Engine: AFluidSurfaceInfo simulation and render keep the two height buffers, alpha and grid origin",
            LatestVerts => "Engine: AFluidSurfaceInfo simulation and render keep the two height buffers, alpha and grid origin",
            FluidBoundingBox => "Engine: AFluidSurfaceInfo simulation and render keep the two height buffers, alpha and grid origin",
            FluidOrigin => "Engine: AFluidSurfaceInfo simulation and render keep the two height buffers, alpha and grid origin",
            TimeRollover => "Engine: UpdateSimulation warms up once and steps at UpdateRate, carrying the remainder",
            Primitive => "Engine: the fluid surface primitive serves its traces and rendering",
            Oscillators => "Engine: AFluidSurfaceInfo update plings each linked FluidSurfaceOscillator",
            bHasWarmedUp => "Engine: UpdateSimulation warms up once and steps at UpdateRate, carrying the remainder",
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
        unread: [GameUMenuType, MultiplayerUMenuType, GameOptionsMenuType, OtherMesgGroup, bUseDynamicShadows],
    }
    GameReplicationInfo {
        vm: [bTeamGame],
        script: [
            GameName, GameClass, bStopCountDown, bMatchHasBegun, RemainingTime, ElapsedTime, RemainingMinute,
            SecondCount, GoalScore, TimeLimit, MaxLives, Teams, ServerName, AdminName, AdminEmail, MOTDLine1, MOTDLine2,
            MOTDLine3, MOTDLine4, Winner, PRIArray, FlagPos, FlagState, FlagHolder,
        ],
        editor: [ShortName, ServerRegion],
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
        editor: [ConnectingMessage],
        unread: [HUDConfigWindowType, LoadingMessage, SavingMessage],
    }
    I3DL2Listener {
        gap: [
            EnvironmentSize => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            EnvironmentDiffusion => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            Room => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            RoomHF => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            RoomLF => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            DecayTime => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            DecayHFRatio => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            DecayLFRatio => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            Reflections => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            ReflectionsDelay => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            ReflectionsPan => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            Reverb => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            ReverbDelay => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            ReverbPan => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            EchoTime => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            EchoDepth => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            ModulationTime => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            ModulationDepth => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            RoomRolloffFactor => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            AirAbsorptionHF => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            HFReference => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            LFReference => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            bDecayTimeScale => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            bReflectionsScale => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            bReflectionsDelayScale => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            bReverbScale => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            bReverbDelayScale => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            bEchoTimeScale => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            bModulationTimeScale => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            bDecayHFLimit => "ALAudio: SetI3DL2Listener sends the listener zone's ZoneEffect reverb to EAX when UseEAX is on",
            Updated => "ALAudio: SetI3DL2Listener resends the same ZoneEffect when Updated is set, then clears it",
        ],
        unread: [Environment],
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
        unread: [StatusIcon],
    }
    InventorySpot {
        vm: [markedItem],
    }
    JumpDest {
        script: [UpstreamPaths, NeededJump],
        editor: [NumUpstreamPaths],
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
        internal: [KConstraintData],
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
        editor: [TopAnimation],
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
            SinglePlayerTeamSize, SelectedGroups, HideFromMenus, bLonePlayer, WireframeTexture, WhiteSquareTexture,
            LargeVertex,
        ],
        internal: [bPhysicsVolumesInitialized, DefaultGameType],
        gap: [
            bBegunPlay => "Engine: LoadMap skips BeginPlay and restores the clock for a level that already began (a loaded save)",
            DefaultTexture => "Engine: RenderDecorations uses it for a decoration mesh section without a material",
            HubStackLevel => "Engine: LoadMap carries the hub travel depth across loads",
        ],
        unread: [bGrabBagCompatible, LocalizedPkg, bAggressiveLOD, PlayerDoppler, bNeverPrecache],
    }
    LevelSummary {
        script: [Title, Author, Description, Screenshot, DecoTextName, IdealPlayerCountMin, IdealPlayerCountMax],
        editor: [bGrabBagCompatible, HideFromMenus, SinglePlayerTeamSize, LevelEnterText],
    }
    LiftCenter {
        script: [MyLift, LiftTrigger, RecommendedTrigger, MaxDist2D, LiftOffset],
        editor: [LiftTag],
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
        editor: [Comment, bSmoothCorner],
    }
    Material {
        script: [FallbackMaterial, SurfaceType],
        gap: [
            DefaultMaterial => "D3DDrv: SetMaterial draws the Material class default DefaultMaterial for a missing material or one that failed with no fallback",
            UseFallback => "D3DDrv: SetMaterial marks a material that cannot be drawn and the walk then draws its FallbackMaterial",
            Validated => "D3DDrv: SetMaterial validates a material once and remembers it",
        ],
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
        gap: [MeshExtent => "Engine: UMeshEmitter Initialize takes the mesh box for bounds and the collision extent"],
    }
    Modifier {
        vm: [Material],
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
            ClosedSound, MoveAmbientSound, myMarker, bOpening, bDelaying, bClientPause, bClosed, SimOldPos,
            SimOldRotPitch, SimOldRotYaw, SimOldRotRoll, SimInterpolate, RealPosition, RealRotation, ClientUpdate,
        ],
        // Retail turns a rotating mover whether or not it was drawn; only the editor's path review reads bNoAIRelevance.
        editor: [WorldRaytraceKey, BrushRaytraceKey, bDynamicLightMover, SavedPos, SavedRot, bAutoDoor, bNoAIRelevance],
        unread: [OldPrePivot, bPlayerOnly],
    }
    Movie {
        internal: [FMovie],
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
        editor: [
            ProscribedPaths, ForcedPaths, bPathsChanged, bAutoBuilt, bNoAutoConnect, bNotBased, bDestinationOnly,
            bSourceOnly, bMustBeReachable,
        ],
        internal: [visitedWeight, previousPath],
        unread: [bestPathWeight],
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
            RelativeWarmupTime,
        ],
        load: [Texture],
        vm: [Owner, ActiveParticles],
        editor: [ResetAfterChange, Name],
        gap: [
            ExtentMultiplier => "Engine: UParticleEmitter UpdateParticles scales a collision direction by RealExtentMultiplier but P2 never uses the result",
            UseCollisionPlanes => "Engine: UParticleEmitter UpdateParticles tests collision planes when the trace misses",
            CollisionPlanes => "Engine: UParticleEmitter UpdateParticles tests collision planes when the trace misses",
            Initialized => "Engine: Tick and UParticleEmitter state (init, delay, warm-up, inactivity, auto reset, kill)",
            Inactive => "Engine: Tick and UParticleEmitter state (init, delay, warm-up, inactivity, auto reset, kill)",
            InactiveTime => "Engine: Tick and UParticleEmitter state (init, delay, warm-up, inactivity, auto reset, kill)",
            Particles => "Engine: UParticleEmitter UpdateParticles/SpawnParticles slot array, spawn index, rate fraction and bounds scale",
            ParticleIndex => "Engine: UParticleEmitter UpdateParticles/SpawnParticles slot array, spawn index, rate fraction and bounds scale",
            PPSFraction => "Engine: UParticleEmitter UpdateParticles/SpawnParticles slot array, spawn index, rate fraction and bounds scale",
            BoundingBox => "Engine: UParticleEmitter UpdateParticles grows the emitter box for culling",
            RealExtentMultiplier => "Engine: UParticleEmitter UpdateParticles scales a collision direction by RealExtentMultiplier but P2 never uses the result",
            RealDisableFogging => "Engine: Tick ORs the actor and emitter DisableFogging for drawing",
            AllParticlesDead => "Engine: Tick and UParticleEmitter state (init, delay, warm-up, inactivity, auto reset, kill)",
            WarmedUp => "Engine: Tick and UParticleEmitter state (init, delay, warm-up, inactivity, auto reset, kill)",
            OtherIndex => "Engine: UParticleEmitter UpdateParticles/SpawnParticles slot array, spawn index, rate fraction and bounds scale",
            InitialDelay => "Engine: Tick and UParticleEmitter state (init, delay, warm-up, inactivity, auto reset, kill)",
            GlobalOffset => "Engine: Tick and UParticleEmitter state (init, delay, warm-up, inactivity, auto reset, kill)",
            TimeTillReset => "Engine: Tick and UParticleEmitter state (init, delay, warm-up, inactivity, auto reset, kill)",
            MaxActiveParticles => "Engine: UParticleEmitter UpdateParticles/SpawnParticles slot array, spawn index, rate fraction and bounds scale",
            CurrentCollisionSoundIndex => "Engine: UParticleEmitter UpdateParticles PTSC_LinearGlobal takes and advances it",
            MaxSizeScale => "Engine: UParticleEmitter UpdateParticles/SpawnParticles slot array, spawn index, rate fraction and bounds scale",
            KillPending => "Engine: Tick and UParticleEmitter state (init, delay, warm-up, inactivity, auto reset, kill)",
        ],
        unread: [PS2Data],
    }
    ParticleMaterial {
        load: [RenderTwoSided, AlphaTest, AlphaRef],
        gap: [
            ParticleBlending => "D3DDrv: SetParticleMaterial sets blending, texture stages and depth state from the ParticleMaterial",
            BlendBetweenSubdivisions => "D3DDrv: SetParticleMaterial sets blending, texture stages and depth state from the ParticleMaterial",
            UseTFactor => "D3DDrv: SetParticleMaterial sets blending, texture stages and depth state from the ParticleMaterial",
            BitmapMaterial => "D3DDrv: SetParticleMaterial sets blending, texture stages and depth state from the ParticleMaterial",
            ZTest => "D3DDrv: SetParticleMaterial sets blending, texture stages and depth state from the ParticleMaterial",
            ZWrite => "D3DDrv: SetParticleMaterial sets blending, texture stages and depth state from the ParticleMaterial",
            Wireframe => "D3DDrv: SetParticleMaterial draws wireframe when the viewport is in wire mode",
            AcceptsProjectors => "D3DDrv: SetParticleMaterial adds one stage per projector slot so projectors land on particles",
            NumProjectors => "D3DDrv: SetParticleMaterial adds one stage per projector slot so projectors land on particles",
            Projectors => "D3DDrv: SetParticleMaterial adds one stage per projector slot so projectors land on particles",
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
        editor: [CrouchedPct, bSimulateGravity, bAutoFire, RepMovementAnim],
        gap: [
            bRollToDesired => "Engine: physicsRotation turns roll toward DesiredRotation.Roll and keeps desired pitch",
        ],
        unread: [noise1other, noise2other, LastPainSound, RootBone],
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
        editor: [ConfiguredLanSpeed],
        unread: [vfOut, vfExec],
    }
    PlayerController {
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
            TargetViewRotation, TargetEyeHeight, TargetWeaponViewOffset, LastPlaySound, Song, Transition, SavedMoves,
            FreeMoves, PendingMove, CurrentTimeStamp, LastUpdateTime, ServerTimeStamp, TimeMargin, ClientUpdateTime,
            MaxTimeMargin, ProgressMessage, ProgressColor, ProgressTimeOut, QuickSaveString, ViewingFrom, OwnCamera,
            TravelFailTitle, TravelFailText, GameReplicationInfo, ngWorldSecret, ShakeOffsetRate, ShakeOffset,
            ShakeOffsetTime, ShakeOffsetMax, ShakeRotRate, ShakeRotMax, ShakeRot, ShakeRotTime, TurnTarget, GroundPitch,
            TurnRot180, OldFloor, CheatClass, InputClass, LastPingUpdate, ExactPing, OldPing, OldMouseX, OldMouseY,
            UseMouseX, UseMouseY, LastMouseTimeX, LastMouseTimeY, SubtitleLangIndex, HackedFOV,
        ],
        editor: [ngSecretSet, Misc1, Misc2, OrthoZoom, OldClientWeapon, WeaponUpdate, DemoViewPitch, DemoViewYaw],
        gap: [
            ShowFlags => "Engine: viewport and render code test the show flags (realtime, actors, particles...; 'show' console command)",
            RendMap => "Engine: UViewport mode tests (IsWire, IsOrtho, IsLit...) pick the render mode ('rmode' console command)",
        ],
        unread: [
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
            Score, Deaths, HasFlag, Ping, PlayerVolume, PlayerZone, NumLives, PlayerName, OldName, PlayerID, TeamID,
            VoiceType, bAdmin, bIsFemale, bIsSpectator, bOnlySpectator, bWaitingPlayer, bReadyToPlay, bOutOfLives, bBot,
            bReceivedPing, StartTime, StringDead, StringSpectating, StringUnknown, GoalsScored, Kills,
        ],
        editor: [PreviousName],
    }
    PlayerStart {
        vm: [bEnabled],
        script: [TeamNumber, bSinglePlayerStart, bPrimaryStart, LastSpawnCampTime],
        editor: [bCoopStart],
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
        unread: [DollyOffset],
    }
    Scout {
        vm: [MaxLandingVelocity],
    }
    Shader {
        load: [Opacity, Specular, SpecularityMask, SelfIlluminationMask, Detail, DetailScale, OutputBlending, TwoSided],
        vm: [Diffuse, SelfIllumination],
        gap: [
            Wireframe => "D3DDrv: SetShaderMaterial sets wire fill mode for a Wireframe shader",
            ModulateStaticLighting2X => "D3DDrv: SetShaderMaterial uses a 2x modulate with grey for static lighting when set",
        ],
        unread: [PerformLightingOnSpecularPass],
    }
    ShadowBitmapMaterial {
        vm: [CullDistance],
        script: [ShadowActor, LightDirection, LightDistance, LightFOV, Dirty, Invalid],
        gap: [
            TextureInterfaces => "Engine: Get renders the shadow actor into its render targets and blurs one into the other",
        ],
        unread: [bBlobShadow, ShadowDarkness, BlobShadow],
    }
    SparkEmitter {
        internal: [VertexBuffer, IndexBuffer, VerticesPerParticle, IndicesPerParticle, PrimitivesPerParticle],
        gap: [
            LineSegmentsRange => SPARK_SEGMENTS, TimeBeforeVisibleRange => SPARK_SEGMENTS,
            TimeBetweenSegmentsRange => SPARK_SEGMENTS, SparkData => SPARK_SEGMENTS, NumSegments => SPARK_SEGMENTS,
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
        unread: [bIgnoreTeammates],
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
        unread: [ProductRequired],
    }
    TerrainInfo {
        load: [
            TerrainMap, TerrainScale, Layers, DecoLayers, QuadVisibilityBitmap, EdgeTurnBitmap, TerrainSectorSize,
            Inverted, Vertices, HeightmapX, HeightmapY, VertexColors,
        ],
        editor: [ShowGrid, PaintedColor, OldTerrainMap],
        gap: [
            JustLoaded => "Engine: ATerrainInfo CheckComputeDataOnLoad rebuilds vertex buffers and triangles once after load",
            DecoLayerData => "Engine: ATerrainInfo UpdateDecorations/RenderDecorations keep and draw the deco instances per sector",
            Sectors => "Engine: SetupSectors splits the heightmap into sectors and builds their vertex streams and layer combinations",
            SectorsX => "Engine: SetupSectors splits the heightmap into sectors and builds their vertex streams and layer combinations",
            SectorsY => "Engine: SetupSectors splits the heightmap into sectors and builds their vertex streams and layer combinations",
            Primitive => "Engine: the terrain primitive serves line checks and drawing",
            FaceNormals => "Engine: ATerrainInfo Update computes per-quad face normals for lighting and collision",
            ToWorld => "Engine: CalcCoords transforms between heightmap and world for drawing, traces and Karma",
            ToHeightmap => "Engine: CalcCoords transforms between heightmap and world for drawing, traces and Karma",
            RenderCombinations => "Engine: SetupSectors splits the heightmap into sectors and builds their vertex streams and layer combinations",
            VertexStreams => "Engine: SetupSectors splits the heightmap into sectors and builds their vertex streams and layer combinations",
            OldHeightmap => "Engine: ATerrainInfo PostLoad converts an old-version heightmap array into a TerrainMap texture",
        ],
        unread: [SelectedVertices],
    }
    TerrainMaterial {
        gap: [
            Layers => "D3DDrv: SetTerrainMaterial draws a sector pass from the layers and render method the terrain renderer fills",
            RenderMethod => "D3DDrv: SetTerrainMaterial draws a sector pass from the layers and render method the terrain renderer fills",
            FirstPass => "D3DDrv: SetTerrainMaterial draws a sector pass from the layers and render method the terrain renderer fills",
        ],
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
        load: [TexCoordSource],
        internal: [TexCoordCount],
        gap: [
            TexCoordProjected => "D3DDrv: the material walk copies TexCoordCount and TexCoordProjected into the stage texture transform",
        ],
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
        gap: [
            M => "Engine: TexPanner::GetMatrix builds the UV matrix in M each frame and D3DDrv multiplies it into the stage",
        ],
    }
    TexRotator {
        load: [TexRotationType, UOffset, VOffset, OscillationRate, OscillationAmplitude, OscillationPhase],
        vm: [Rotation],
        gap: [
            M => "Engine: TexRotator::GetMatrix builds the UV matrix in M each frame and D3DDrv multiplies it into the stage",
            ConstantRotation => "Engine: PostLoad turns a saved ConstantRotation into TR_ConstantlyRotating",
        ],
    }
    TexScaler {
        load: [UScale, VScale, UOffset, VOffset],
        gap: [
            M => "Engine: TexScaler::GetMatrix builds the UV matrix in M each frame and D3DDrv multiplies it into the stage",
        ],
    }
    Texture {
        load: [
            Palette, Detail, DetailScale, Specular, bMasked, bAlphaTexture, bTwoSided, LODSet, AnimNext, MinFrameRate,
            MaxFrameRate, Mips,
        ],
        editor: [bHasComp, CompFormat],
        internal: [__LastUpdateTime],
        gap: [
            bRealtime => "Engine: Update marks a realtime texture changed so the render device uploads it again",
            bParametric => "Engine: Serialize and the render device skip stored mips for parametric (procedural) textures",
            bRealtimeChanged => "Engine: Update marks a realtime texture changed so the render device uploads it again",
            NormalLOD => "Engine: DefaultLOD clamps NormalLOD plus the client detail bias between MinLOD and MaxLOD to pick the first mip",
            MinLOD => "Engine: DefaultLOD clamps NormalLOD plus the client detail bias between MinLOD and MaxLOD to pick the first mip",
            MaxLOD => "Engine: DefaultLOD clamps NormalLOD plus the client detail bias between MinLOD and MaxLOD to pick the first mip",
            AnimCurrent => "Engine: Tick/ConstantTimeTick steps the AnimNext flipbook at the MinFrameRate/MaxFrameRate pace",
            PrimeCount => "Fire: Prime runs max(PrimeCount, 48) simulation steps before a procedural texture is first shown",
            PrimeCurrent => "Fire: Prime runs max(PrimeCount, 48) simulation steps before a procedural texture is first shown",
            Accumulator => "Engine: Tick/ConstantTimeTick steps the AnimNext flipbook at the MinFrameRate/MaxFrameRate pace",
            RenderInterface => "Engine: GetRenderInterface hands the render device its FStaticTexture",
        ],
        unread: [
            MipZero, MaxColor, InternalTime, DetailTexture, EnvironmentMap, EnvMapTransformType, bHighColorQuality,
            bHighTextureQuality,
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
        gap: [bActivated => "Engine: performPhysics runs vehicle physics only while bActivated"],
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
        editor: [TriggerActor2],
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
        editor: [bAutoFire],
        unread: [
            WeaponDescription, NameColor, bSteadyToggle, bMuzzleFlashParticles, MuzzleFlashMesh, MuzzleFlashScale,
            MuzzleFlashStyle, MuzzleFlashTexture, FireAdjust,
        ],
    }
    WeaponAttachment {
        script: [FlashCount, FiringMode],
        editor: [bAutoFire],
        unread: [FiringSpeed],
    }
    ZoneInfo {
        tick: [bDistanceFog, DistanceFogColor, DistanceFogStart, DistanceFogEnd],
        // Retail rebuilds Terrains from the TerrainInfo actors when the level loads; we gather those actors then.
        load: [
            SkyZone, bTerrainZone, Terrains, AmbientBrightness, AmbientHue, AmbientSaturation, ZoneSounds,
            bClearToFogColor,
        ],
        vm: [KillZ, bSoftKillZ],
        script: [ZoneTag, LocationName, bUseGlobalFog],
        // Retail's surface drawing never reads the two pan speeds: zone panning is not a retail feature.
        editor: [bFogZone, TexUPanSpeed, TexVPanSpeed],
        gap: [
            EnvironmentMap => "Engine: Render takes the zone's (else the level's) EnvironmentMap for an environment-mapped vertex mesh",
        ],
        unread: [ZoneEffect],
    }
    FireTexture {
        editor: [
            SparkType, FX_Heat, FX_Size, FX_AuxSize, FX_Area, FX_Phase, FX_HorizSpeed, FX_VertSpeed, DrawMode, PenDownX,
            PenDownY,
        ],
        gap: [
            RenderHeat => "Fire: PostLoad rebuilds the heat render table when RenderHeat changed",
            bRising => "Fire: ConstantTimeTick runs the flame step through the render table",
            FX_Frequency => "Fire: RedrawSparks (from ConstantTimeTick) draws and moves the saved sparks",
            SparksLimit => "Fire: RedrawSparks (from ConstantTimeTick) draws and moves the saved sparks",
            NumSparks => "Fire: RedrawSparks (from ConstantTimeTick) draws and moves the saved sparks",
            Sparks => "Fire: RedrawSparks (from ConstantTimeTick) draws and moves the saved sparks",
            OldRenderHeat => "Fire: PostLoad rebuilds the heat render table when RenderHeat changed",
            RenderTable => "Fire: ConstantTimeTick runs the flame step through the render table",
            StarStatus => "Fire: ConstantTimeTick runs the flame step through the render table",
        ],
    }
    FractalTexture {
        editor: [DrawPhase],
        gap: [
            UMask => "Fire: procedural textures wrap coordinates with UMask/VMask (WetTexture drop movers, fire sparks)",
            VMask => "Fire: procedural textures wrap coordinates with UMask/VMask (WetTexture drop movers, fire sparks)",
            GlobalPhase => "Fire: WaterRedrawDrops and RedrawSparks advance and use the global phase counter",
            AuxPhase => "Fire: RedrawSparks reads the auxiliary phase",
        ],
        unread: [LightOutput, SoundOutput],
    }
    IceTexture {
        load: [SourceTexture, Frequency],
        gap: [
            GlassTexture => "Fire: UIceTexture RenderIce/BlitIceTex/BlitTexIce blit the glass over the source at the pan position",
            PanningStyle => "Fire: MoveIcePosition (from RenderIce) moves the ice by style, speeds and amplitude",
            TimeMethod => "Fire: Tick picks per-frame or constant-time stepping",
            HorizPanSpeed => "Fire: MoveIcePosition (from RenderIce) moves the ice by style, speeds and amplitude",
            VertPanSpeed => "Fire: MoveIcePosition (from RenderIce) moves the ice by style, speeds and amplitude",
            Amplitude => "Fire: MoveIcePosition (from RenderIce) moves the ice by style, speeds and amplitude",
            MoveIce => "Fire: RenderIce moves the ice only when MoveIce is set",
            MasterCount => "Fire: MoveIcePosition (from RenderIce) moves the ice by style, speeds and amplitude",
            UDisplace => "Fire: MoveIcePosition (from RenderIce) moves the ice by style, speeds and amplitude",
            VDisplace => "Fire: MoveIcePosition (from RenderIce) moves the ice by style, speeds and amplitude",
            UPosition => "Fire: UIceTexture RenderIce/BlitIceTex/BlitTexIce blit the glass over the source at the pan position",
            VPosition => "Fire: UIceTexture RenderIce/BlitIceTex/BlitTexIce blit the glass over the source at the pan position",
            OldUDisplace => "Fire: RenderIce skips the redraw while the position is unchanged and no refresh is forced",
            OldVDisplace => "Fire: RenderIce skips the redraw while the position is unchanged and no refresh is forced",
            OldGlassTex => "Fire: PostLoad rebuilds the local copy when the glass or source texture changed",
            OldSourceTex => "Fire: PostLoad rebuilds the local copy when the glass or source texture changed",
            LocalSource => "Fire: UIceTexture RenderIce/BlitIceTex/BlitTexIce blit the glass over the source at the pan position",
            ForceRefresh => "Fire: RenderIce skips the redraw while the position is unchanged and no refresh is forced",
        ],
        unread: [TickAccu],
    }
    WaterTexture {
        load: [WaveAmp, NumDrops, Drops],
        editor: [DropType, FX_Frequency, FX_Phase, FX_Size, FX_Depth],
        gap: [
            SourceFields => "Fire: CalculateWater/WaterRedrawDrops step the two wave fields",
            RenderTable => "Fire: SetRefractionTable builds the gradient-to-shift table from WaveAmp",
            WaterParity => "Fire: CalculateWater alternates which field is rewritten each step",
            OldWaveAmp => "Fire: PostLoad rebuilds the refraction table when WaveAmp changed",
        ],
        unread: [FX_Amplitude, FX_Speed, FX_Radius, FX_Time, WaterTable],
    }
    WaveTexture {
        unread: [BumpMapLight, BumpMapAngle, PhongRange, PhongSize],
    }
    WetTexture {
        load: [SourceTexture],
        internal: [OldSourceTex],
        gap: [
            LocalSourceBitmap => "Fire: UWetTexture PostLoad/ApplyWetTexture keep a local copy of the source bitmap and refresh it when the source changes",
        ],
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
        gap: [
            bSimpleBasedPhysicsAnim => "FPSGame: UpdateMovementAnimation plays PhysPlayRunning/Walking/Standing with channels 2-11 off",
        ],
        unread: [bDupPawn, DupPawn],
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
        gap: [
            SunDist => "FPSGame: TickSpecial places each sun corona SunDist x Dist along the sun direction from the view target",
            bActive => "FPSGame: TickSpecial runs the sun visibility trace only when bActive; else the coronas go off",
        ],
    }
    InternetLink {
        script: [Port],
        editor: [LinkMode, Socket, RemoteSocket, PrivateResolveInfo, DataPending, ReceiveMode],
    }
    TcpLink {
        script: [LinkState],
        editor: [RemoteAddr, AcceptClass, SendFIFO],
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

    const UNREAD: usize = 145;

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
