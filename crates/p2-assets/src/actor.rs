use p2_math::{Rotator, Vector};
use p2_package::Package;
use p2_script::{Objects, Resolve, Source};

use crate::Error;

const LOCATION: &str = "Location";
const ROTATION: &str = "Rotation";

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum EDrawType or None {
        Sprite = 1,
        Mesh = 2,
        StaticMesh = 8,
        Particle = 10,
        AntiPortal = 11,
    }
}

#[derive(Debug, Clone)]
pub struct MeshActor<'a> {
    pub static_mesh: i32,
    pub mesh_package: &'a Package,
    pub location: Vector,
    pub rotation: Rotator,
    pub scale: Vector,
    pub pre_pivot: Vector,
    pub instance: i32,
    pub unlit: bool,
}

pub fn read_mesh_actor<'a, R: Resolve + ?Sized>(
    objects: &mut Objects<'a, R>,
    src: Source<'a>,
    export: usize,
) -> Result<Option<MeshActor<'a>>, Error> {
    let object = objects.read(src, export)?;
    let Some((mesh_package, static_mesh)) = object.object("StaticMesh") else { return Ok(None) };
    if object.bool("bHidden") || EDrawType::from_byte(object.byte("DrawType")) != Some(EDrawType::StaticMesh) {
        return Ok(None);
    }
    let draw_scale = object.float("DrawScale");
    let instance = object.reference_in("StaticMeshInstance", src.package);
    Ok(Some(MeshActor {
        static_mesh,
        mesh_package,
        location: object.vector(LOCATION).into(),
        rotation: object.rotator(ROTATION).into(),
        scale: Vector::from(object.vector("DrawScale3D")) * draw_scale,
        pre_pivot: object.vector("PrePivot").into(),
        instance,
        unlit: object.bool("bUnlit"),
    }))
}

pub fn read_actor_location<'a, R: Resolve + ?Sized>(objects: &mut Objects<'a, R>, src: Source<'a>, export: usize) -> Result<Vector, Error> {
    Ok(objects.read(src, export)?.vector(LOCATION).into())
}

pub fn read_actor_rotation<'a, R: Resolve + ?Sized>(objects: &mut Objects<'a, R>, src: Source<'a>, export: usize) -> Result<Rotator, Error> {
    Ok(objects.read(src, export)?.rotator(ROTATION).into())
}
