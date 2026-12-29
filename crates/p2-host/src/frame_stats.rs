use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stat {
    AtlasDraws,
    AtlasCpuMicros,
    AtlasPlanMicros,
    AtlasListMicros,
    AtlasSubmitMicros,
    SquarePropHits,
    SquarePropMisses,
    SunMoverKTexels,
    GiantMoverKTexels,
    LampFacesForMovers,
    LampFacesForProps,
    LampFacesNew,
    LampFacesRetried,
    SunStillTiles,
    SunMoverTiles,
    TilesCleared,
    KiloTexelsCleared,
    AtlasDrawCalls,
    KiloAtlasVertices,
    MoverCasts,
    PropCasts,
    MoversChanged,
    MoverCasters,
    LitMoverLamps,
    BounceViews,
    BounceKiloPixels,
    BounceMips,
    AoViews,
    AoDispatches,
    AoKiloPixels,
    SunScreenViews,
    SunScreenKiloPixels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    LampShadows,
    ScreenPasses,
}

impl Group {
    pub const ALL: [Self; 2] = [Self::LampShadows, Self::ScreenPasses];

    pub fn name(self) -> &'static str {
        match self {
            Self::LampShadows => "lamp shadows",
            Self::ScreenPasses => "screen passes",
        }
    }
}

impl Stat {
    pub const ALL: [Self; 32] = [
        Self::AtlasDraws,
        Self::AtlasCpuMicros,
        Self::AtlasPlanMicros,
        Self::AtlasListMicros,
        Self::AtlasSubmitMicros,
        Self::SquarePropHits,
        Self::SquarePropMisses,
        Self::SunMoverKTexels,
        Self::GiantMoverKTexels,
        Self::LampFacesForMovers,
        Self::LampFacesForProps,
        Self::LampFacesNew,
        Self::LampFacesRetried,
        Self::SunStillTiles,
        Self::SunMoverTiles,
        Self::TilesCleared,
        Self::KiloTexelsCleared,
        Self::AtlasDrawCalls,
        Self::KiloAtlasVertices,
        Self::MoverCasts,
        Self::PropCasts,
        Self::MoversChanged,
        Self::MoverCasters,
        Self::LitMoverLamps,
        Self::BounceViews,
        Self::BounceKiloPixels,
        Self::BounceMips,
        Self::AoViews,
        Self::AoDispatches,
        Self::AoKiloPixels,
        Self::SunScreenViews,
        Self::SunScreenKiloPixels,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::AtlasDraws => "atlas draws",
            Self::AtlasCpuMicros => "atlas cpu us",
            Self::AtlasPlanMicros => "atlas planning us",
            Self::AtlasListMicros => "atlas draw lists us",
            Self::AtlasSubmitMicros => "atlas upload and encode us",
            Self::SquarePropHits => "prop lists reused",
            Self::SquarePropMisses => "prop lists rebuilt",
            Self::SunMoverKTexels => "sun mover k texels",
            Self::GiantMoverKTexels => "giant mover k texels",
            Self::LampFacesForMovers => "faces for movers",
            Self::LampFacesForProps => "faces for props",
            Self::LampFacesNew => "faces of new lamps",
            Self::LampFacesRetried => "faces retried",
            Self::SunStillTiles => "sun still tiles",
            Self::SunMoverTiles => "sun mover tiles",
            Self::TilesCleared => "tiles cleared",
            Self::KiloTexelsCleared => "k texels cleared",
            Self::AtlasDrawCalls => "draw calls",
            Self::KiloAtlasVertices => "k vertices drawn",
            Self::MoverCasts => "mover casts",
            Self::PropCasts => "prop casts",
            Self::MoversChanged => "movers changed",
            Self::MoverCasters => "mover casters",
            Self::LitMoverLamps => "lamp and mover pairs",
            Self::BounceViews => "bounce views",
            Self::BounceKiloPixels => "bounce k pixels gathered",
            Self::BounceMips => "bounce mips",
            Self::AoViews => "ao views",
            Self::AoDispatches => "ao dispatches",
            Self::AoKiloPixels => "ao k pixels shaded",
            Self::SunScreenViews => "screen sun views",
            Self::SunScreenKiloPixels => "screen sun k pixels",
        }
    }

    pub fn group(self) -> Group {
        match self {
            Self::BounceViews | Self::BounceKiloPixels | Self::BounceMips | Self::AoViews | Self::AoDispatches | Self::AoKiloPixels | Self::SunScreenViews | Self::SunScreenKiloPixels => Group::ScreenPasses,
            _ => Group::LampShadows,
        }
    }
}

const COUNT: usize = Stat::ALL.len();
static FRAME: [AtomicU64; COUNT] = [const { AtomicU64::new(0) }; COUNT];
static SUM: [AtomicU64; COUNT] = [const { AtomicU64::new(0) }; COUNT];
static MOST: [AtomicU64; COUNT] = [const { AtomicU64::new(0) }; COUNT];
static FRAMES: AtomicU64 = AtomicU64::new(0);

fn stat_index(stat: Stat) -> usize {
    Stat::ALL.iter().position(|&known| known == stat).unwrap_or(0)
}

pub fn add(stat: Stat, value: u64) {
    FRAME[stat_index(stat)].fetch_add(value, Ordering::Relaxed);
}

pub struct Timed {
    stat: Stat,
    started: std::time::Instant,
}

impl Drop for Timed {
    fn drop(&mut self) {
        add(self.stat, self.started.elapsed().as_micros() as u64);
    }
}

pub fn timed(stat: Stat) -> Timed {
    Timed { stat, started: std::time::Instant::now() }
}

pub fn close_frame() {
    for at in 0..COUNT {
        let value = FRAME[at].swap(0, Ordering::Relaxed);
        SUM[at].fetch_add(value, Ordering::Relaxed);
        MOST[at].fetch_max(value, Ordering::Relaxed);
    }
    FRAMES.fetch_add(1, Ordering::Relaxed);
}

pub fn take() -> (u64, Vec<(Stat, f64, u64)>) {
    let frames = FRAMES.swap(0, Ordering::Relaxed);
    let stats = Stat::ALL.iter().enumerate().map(|(at, &stat)| (stat, SUM[at].swap(0, Ordering::Relaxed) as f64 / frames.max(1) as f64, MOST[at].swap(0, Ordering::Relaxed))).collect();
    (frames, stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_holds_the_average_and_the_most_a_frame() {
        let _ = take();
        add(Stat::MoverCasts, 2);
        close_frame();
        add(Stat::MoverCasts, 6);
        close_frame();
        let (frames, stats) = take();
        let casts = stats.iter().find(|(stat, ..)| *stat == Stat::MoverCasts).map(|&(_, average, most)| (average, most));
        assert_eq!((frames, casts), (2, Some((4.0, 6))));
        assert_eq!(Stat::ALL.map(stat_index), std::array::from_fn(|at| at));
    }
}
