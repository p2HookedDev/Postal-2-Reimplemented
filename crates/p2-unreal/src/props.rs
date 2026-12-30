use std::cell::{Cell, RefCell};
use std::sync::Arc;

use crate::memory::{Field, Shape};
use crate::native::DRAWN;
use crate::object::{Span, Stamp};
use crate::{ClassId, NameId, ObjectStore};

macro_rules! properties {
    ($($name:ident),* $(,)?) => {
        #[allow(non_camel_case_types, reason = "named as the scripts declare them")]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Prop { $($name),* }

        const PROPERTY_NAMES: &[&str] = &[$(stringify!($name)),*];
    };
}

properties!(
    bAllowZThrow, bMeleeDamage, BobTime, bValue, bWindowVisible, ExplosionMag, ExplosionRadius, FadeInTimePercent, FadeOutTimePercent, MaxAlpha,
    MinAlpha, MyBody, MyHead, MyMarker, OverlaySizeFactor, OverlayStyle, OverlayXPos, OverlayYPos, Prop, QuantityPerHit, UseLife,
);

macro_rules! kinds {
    ($($name:ident),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Kind { $($name),* }

        const KIND_NAMES: &[&str] = &[$(stringify!($name)),*];
    };
}

kinds!(
    Actor, Pawn, Controller, PlayerController, Brush, Mover, Projectile, KConstraint, Volume, BlockingVolume,
    SceneManager, FPSPawn, AnimalPawn, NavigationPoint, AIController, ScriptedController, Decoration, LevelInfo, KarmaParamsSkel, KarmaParamsRBFull, PhysicsVolume,
    FluidPuddle, FluidTrail, FluidFlowTrail, FluidDripTrail, FluidFeeder, FluidDripFeeder, FluidSplashEmitter, Emitter, Projector, Movie, CameraTitle, CameraOverlay, MotionBlur, FireEmitter, XMuzzleFlashEmitter, MuzzleFlashAttachment,
    ActionMoveCamera, SubActionOrientation, SubActionFade, SubActionFOV, SubActionSceneSpeed, SubActionGameSpeed, SubActionCameraShake, SubActionTrigger, SubActionCameraEffect, SubActionTitle, SubActionSceneProps, Door, Pickup,
    PersonController, BloodPuddle, Modifier, Shader, Combiner, MaterialSwitch, FluidSurfaceInfo,
    Light, HUD, StripEmitter, SuperSpriteEmitter, MeshEmitter, BeamEmitter, SparkEmitter, ParticleEmitter, ZoneInfo, WarpZoneInfo,
    TexRotator, TerrainInfo, Note, LineOfSightTrigger, KActor, Player, Ladder, Interaction, InventorySpot, WarpZoneMarker,
    StaticMeshActor, FluidSurfaceOscillator, SkyZoneInfo, KarmaParams, Vehicle, SunCorona, ColorModifier, ConstantColor, BulletHitPack,
    InternetLink, TcpLink, UdpLink, Viewport,
);

#[derive(Debug, Default)]
pub(crate) struct Resolved {
    slots: Box<[u32]>,
    words: Box<[(u32, Shape)]>,
    kinds: u128,
    drawn_words: Box<[Stamp]>,
    drawn_heaps: Box<[bool]>,
}

impl Resolved {
    pub(crate) fn new(slot_of: impl Fn(&str) -> Option<usize>, fields: &[Field], (name, natives): (&str, &[u16]), super_kinds: u128) -> Self {
        let slots: Box<[u32]> = PROPERTY_NAMES.iter().map(|&p| slot_of(p).map_or(u32::MAX, |i| i as u32)).collect();
        let words = slots
            .iter()
            .map(|&slot| match fields.get(slot as usize) {
                Some(field) if field.dim == 1 => (field.word, field.shape),
                _ => (0, Shape::Map),
            })
            .collect();
        let own = KIND_NAMES.iter().position(|k| k.eq_ignore_ascii_case(name)).map_or(0, |bit| 1 << bit);
        let kinds = super_kinds | own;
        let (drawn_words, drawn_heaps) = drawn_flags(&slot_of, fields, natives, kinds);
        Self { slots, words, kinds, drawn_words, drawn_heaps }
    }

    pub(crate) fn kinds(&self) -> u128 {
        self.kinds
    }

    pub(crate) fn stamp(&self, span: Span) -> Stamp {
        if span.words == 0 && span.heaps == 0 {
            return Stamp::Drawn;
        }
        if span.words > 0 {
            match self.drawn_words.get(span.word as usize) {
                Some(Stamp::Written) => {}
                Some(&kind) if span.words == 1 && span.heaps == 0 => return kind,
                _ => return Stamp::Drawn,
            }
        }
        if span.heaps > 0 && self.drawn_heaps.get(span.heap as usize) != Some(&false) { Stamp::Drawn } else { Stamp::Written }
    }
}

fn drawn_flags(slot_of: &impl Fn(&str) -> Option<usize>, fields: &[Field], natives: &[u16], kinds: u128) -> (Box<[Stamp]>, Box<[bool]>) {
    let spans = || fields.iter().map(Span::of);
    let mut words = vec![Stamp::Written; spans().map(|s| s.word + s.words).max().unwrap_or(0) as usize];
    let mut heaps = vec![false; spans().map(|s| s.heap + s.heaps).max().unwrap_or(0) as usize];
    let slot = |drawn: crate::native::Field<crate::native::Untyped>| match natives {
        [] => slot_of(drawn.declared().name),
        _ => drawn.slot_among(natives, fields.len()),
    };
    let emitter = kinds & (1 << Kind::ParticleEmitter as u32) != 0;
    for &drawn in DRAWN.iter() {
        let Some(field) = slot(drawn).and_then(|i| fields.get(i)) else { continue };
        let span = Span::of(field);
        if let Some(flags) = words.get_mut(span.word as usize..(span.word + span.words) as usize) {
            let particle_disabled = drawn.id() == crate::classes::ParticleEmitter::Disabled.id()
                && emitter && field.shape == Shape::Bool && field.dim == 1;
            flags.fill(if particle_disabled { Stamp::ParticleDisabled } else { Stamp::Drawn });
        }
        if let Some(flags) = heaps.get_mut(span.heap as usize..(span.heap + span.heaps) as usize) {
            flags.fill(true);
        }
    }
    if emitter {
        use crate::classes::ParticleEmitter as P;
        for count in [P::ActiveParticles, P::ParticleIndex] {
            if let Some(field) = slot(count.erase()).and_then(|i| fields.get(i))
                && field.shape == Shape::Int && field.dim == 1
            {
                words[field.word as usize] = Stamp::ParticleCounts;
            }
        }
    }
    (words.into(), heaps.into())
}

pub trait PropertyName: Copy {
    fn slot_in(self, store: &ObjectStore, class: ClassId) -> Option<usize>;

    #[doc(hidden)]
    fn field_in(self, store: &ObjectStore, class: ClassId) -> Option<Field> {
        store.memory.get(store.class(class).mem).fields.get(self.slot_in(store, class)?).copied()
    }

    #[doc(hidden)]
    fn is_resolved(self) -> bool {
        false
    }

    #[doc(hidden)]
    fn script_name(self) -> Option<&'static str> {
        None
    }

    #[doc(hidden)]
    #[inline]
    fn word_in(self, store: &ObjectStore, class: ClassId) -> Option<(u32, Shape)> {
        self.field_in(store, class).filter(|f| f.dim == 1).map(|f| (f.word, f.shape))
    }
}

impl<T: AsRef<str> + ?Sized> PropertyName for &T {
    fn slot_in(self, store: &ObjectStore, class: ClassId) -> Option<usize> {
        store.property_index(class, self.as_ref())
    }
}

impl PropertyName for Prop {
    fn slot_in(self, store: &ObjectStore, class: ClassId) -> Option<usize> {
        match store.class(class).resolved.slots[self as usize] {
            u32::MAX => None,
            slot => Some(slot as usize),
        }
    }

    fn is_resolved(self) -> bool {
        true
    }

    fn script_name(self) -> Option<&'static str> {
        Some(PROPERTY_NAMES[self as usize])
    }

    #[inline]
    fn word_in(self, store: &ObjectStore, class: ClassId) -> Option<(u32, Shape)> {
        match store.class(class).resolved.words[self as usize] {
            (_, Shape::Map) => None,
            found => Some(found),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot(pub(crate) usize);

impl PropertyName for Slot {
    fn slot_in(self, _store: &ObjectStore, _class: ClassId) -> Option<usize> {
        Some(self.0)
    }
}

pub(crate) type SlotList = Arc<[(Box<str>, Option<Slot>)]>;

pub(crate) struct Ordered<'a> {
    recorded: Option<&'a [(Box<str>, Option<Slot>)]>,
    next: Cell<usize>,
    recording: RefCell<Vec<(Box<str>, Option<Slot>)>>,
}

impl<'a> Ordered<'a> {
    pub(crate) fn new(recorded: Option<&'a [(Box<str>, Option<Slot>)]>) -> Self {
        Self { recorded, next: Cell::new(0), recording: RefCell::new(Vec::new()) }
    }

    pub(crate) fn slot(&self, name: &str, resolve: impl FnOnce(&str) -> Option<Slot>) -> Option<Slot> {
        let i = self.next.get();
        self.next.set(i + 1);
        match self.recorded {
            Some(list) => match list.get(i) {
                Some((recorded, slot)) if **recorded == *name => *slot,
                _ => resolve(name),
            },
            None => {
                let slot = resolve(name);
                self.recording.borrow_mut().push((name.into(), slot));
                slot
            }
        }
    }

    pub(crate) fn into_recorded(self) -> Option<SlotList> {
        self.recorded.is_none().then(|| self.recording.into_inner().into())
    }
}

pub trait ClassName: Copy {
    fn is_base_of(self, store: &ObjectStore, class: ClassId) -> bool;
}

impl<T: AsRef<str> + ?Sized> ClassName for &T {
    fn is_base_of(self, store: &ObjectStore, class: ClassId) -> bool {
        store.class_is_named(class, self.as_ref())
    }
}

impl ClassName for NameId {
    fn is_base_of(self, store: &ObjectStore, class: ClassId) -> bool {
        store.class_has_name(class, self)
    }
}

impl ClassName for Kind {
    fn is_base_of(self, store: &ObjectStore, class: ClassId) -> bool {
        store.class(class).resolved.kinds & (1 << self as u32) != 0
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/props.rs"]
mod tests;
