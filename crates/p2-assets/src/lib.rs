#![forbid(unsafe_code)]

mod actor;
pub mod combiner;
mod convex_volume;
mod fire;
mod font;
mod ice;
mod karma;
mod karma_asset;
mod level;
mod material;
mod material_class;
mod mesh_animation;
mod procedural;
mod model;
pub mod pose;
mod read;
mod skeletal_mesh;
mod sound;
mod static_mesh;
mod surface_class;
mod terrain;
mod terrain_deco;
mod texture;
mod vert_mesh;

pub use actor::{EDrawType, MeshActor,read_actor_location, read_actor_rotation, read_mesh_actor};
pub use convex_volume::{ConvexEdge, ConvexFace, ConvexVolume, read_convex_volume};
pub use fire::{FireParams, Spark, read_fire_params};
pub use font::{Font, FontCharacter, read_font};
pub use ice::{IceParams, PanningType, TimingType, read_ice_params};
pub use karma::{AggGeom, BoxElem, ConvexElem, CylinderElem, ElemTm, KMeshProps, SphereElem, read_kmesh_props};
pub use karma_asset::{KaConeType, KaGeometry, KaJoint, KaJointKind, KaMatrix, KaModel, KaPart, KaPrimitive, KaShape, KaTwistType, KarmaAsset, read_karma_assets};
pub use level::{Level, Url, read_level};
pub use material::{BaseTexture, MAX_MATERIAL_DEPTH, Depth, Fade, FadeKind, FadeLayer, MaterialWalk, StopKind, Blending, AlphaOperation, ColorOperation, CombineOps, DetailLayer, FrameBufferBlending, GlowLayer, GlowMask, OpacityLayer, OpacityOverride, OscillationType, SpecularLayer, Combiner, FinalBlend, MaterialSize, RenderState, SwitchTrace, TexCoordCount, UvMatrix, UvModifier, base_texture, material_segment, read_combiner, read_cubemap_faces, read_material_size, uv_matrix};
pub use material_class::{MaterialClass, walked_material_class};
pub use model::{
    RUNTIME_LIGHT_MAP_SIZE,
    Aabb, BspNode, BspSection, BspSurface, BspVertex, Leaf, LightBitmap, LightMap, LightMapTexture, Model, ModelPolygon, Poly, Vert,
    Zone, fan_triangles, poly_flags, read_model, read_polys,
};
pub use mesh_animation::{AnalogTrack, AnimNotify, AnimSequence, MeshAnimation, PoseAt, NamedBone, read_mesh_animation};
pub use procedural::{WaterDrop, WetParams, read_wet_params};
pub use skeletal_mesh::{AttachAlias, Bone, Influence, SKELETAL_MESH_CLASS, SkelMeshSection, SkeletalMesh, Wedge, read_primitive_sphere, read_skeletal_mesh};
pub use static_mesh::{
    MeshSection, StaticMesh, StaticMeshInstance, StaticMeshLight, read_static_mesh, read_static_mesh_instance, read_static_mesh_materials,
};
pub use surface_class::SurfaceClass;
pub use sound::{Sound, read_sound, read_sound_duration, riff_chunks, wave_duration_by};
pub use terrain::{Terrain, TerrainLayer, read_terrain};
pub use terrain_deco::{DecoLayer, DecoMaps, Decoration};
pub use texture::{LOD_SET_LIGHT_MAP, Mip, TexelMap, Texture, TextureAnimation, TextureFormat, TextureTiming, read_palette, read_texture, read_texture_size, mip_rgba, layer_alpha, sample_nearest, texture_bgra, texture_heights};
pub use vert_mesh::{VERT_MESH_CLASS, VertFace, VertMesh, VertSequence, VertWedge, read_vert_mesh};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Package(#[from] p2_package::Error),
    #[error(transparent)]
    Script(#[from] p2_script::Error),
    #[error("unknown texture format {0}")]
    UnknownTextureFormat(u8),
    #[error("object reference {0} is out of range")]
    BadReference(i32),
    #[error("material chain from object {0} is longer than {MAX_MATERIAL_DEPTH} steps (cycle?)")]
    MaterialChain(i32),
    #[error("Karma asset: {0}")]
    KarmaAsset(String),
}
