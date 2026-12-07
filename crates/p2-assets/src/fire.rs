use p2_script::{Objects, Resolve, Source};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spark {
    pub kind: u8,
    pub heat: u8,
    pub x: u8,
    pub y: u8,
    pub a: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FireParams {
    pub render_heat: u8,
    pub rising: bool,
    pub sparks_limit: i32,
    pub num_sparks: i32,
    pub sparks: Vec<Spark>,
}

pub fn read_fire_params<'a, R: Resolve + ?Sized>(objects: &mut Objects<'a, R>, src: Source<'a>, export: usize) -> Result<FireParams, crate::Error> {
    let object = objects.read(src, export)?;
    // Sparks is a transient array: the texture writes it natively right after its mips.
    let mut r = crate::texture::after_mips(objects, src, export)?;
    let count = r.count()?;
    let sparks = (0..count)
        .map(|_| {
            let [kind, heat, x, y, a, b, c, d] = r.array::<8>()?;
            Ok(Spark { kind, heat, x, y, a, b, c, d })
        })
        .collect::<Result<_, p2_package::Error>>()?;
    Ok(FireParams {
        render_heat: object.byte("RenderHeat"),
        rising: object.bool("bRising"),
        sparks_limit: object.int("SparksLimit"),
        num_sparks: object.int("NumSparks"),
        sparks,
    })
}
