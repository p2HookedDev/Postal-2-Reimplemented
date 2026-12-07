use p2_script::{Objects, Resolve, Source};

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PanningType or None {
        Linear = 0,
        Circular = 1,
        Gestation = 2,
        WavyX = 3,
        WavyY = 4,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum TimingType or Self::RealTimeScroll {
        FrameRateSync = 0,
        RealTimeScroll = 1,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct IceParams {
    pub glass_texture: Option<i32>,
    pub source_texture: Option<i32>,
    pub panning_style: Option<PanningType>,
    pub time_method: TimingType,
    pub horiz_pan_speed: u8,
    pub vert_pan_speed: u8,
    pub frequency: u8,
    pub amplitude: u8,
    pub move_ice: bool,
    pub master_count: f32,
    pub u_displace: f32,
    pub v_displace: f32,
    pub u_position: f32,
    pub v_position: f32,
}

pub fn read_ice_params<'a, R: Resolve + ?Sized>(objects: &mut Objects<'a, R>, src: Source<'a>, export: usize) -> Result<IceParams, crate::Error> {
    let object = objects.read(src, export)?;
    Ok(IceParams {
        glass_texture: object.object_in("GlassTexture", src.package),
        source_texture: object.object_in("SourceTexture", src.package),
        panning_style: PanningType::from_byte(object.byte("PanningStyle")),
        time_method: TimingType::from_byte(object.byte("TimeMethod")),
        horiz_pan_speed: object.byte("HorizPanSpeed"),
        vert_pan_speed: object.byte("VertPanSpeed"),
        frequency: object.byte("Frequency"),
        amplitude: object.byte("Amplitude"),
        move_ice: object.bool("MoveIce"),
        master_count: object.float("MasterCount"),
        u_displace: object.float("UDisplace"),
        v_displace: object.float("VDisplace"),
        u_position: object.float("UPosition"),
        v_position: object.float("VPosition"),
    })
}
