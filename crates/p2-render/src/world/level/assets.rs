use std::sync::{Arc, Mutex, PoisonError};

use bevy::asset::{AssetHandleProvider, AssetId, Assets, Handle};
use bevy::image::Image;
use bevy::math::UVec2;
use bevy::mesh::Mesh;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use p2_assets::MaterialClass;
use crate::effects::particle_material::SpriteSource;
use p2_bevy_assets::library::{Game, ImageAnimation, Picture, export_reference};
use rustc_hash::FxHashMap;

use crate::effects::animated_images::AnimatedImages;

pub trait SceneAssets {
    fn add_mesh(&mut self, mesh: Mesh) -> Handle<Mesh>;
    fn add_image(&mut self, image: Image) -> Handle<Image>;
    fn add_picture(&mut self, picture: Picture) -> Handle<Image>;
    fn add_bindposes(&mut self, bindposes: SkinnedMeshInverseBindposes) -> Handle<SkinnedMeshInverseBindposes>;
    fn image_size(&self, image: &Handle<Image>) -> Option<UVec2>;
}

pub struct PendingAssets {
    mesh_ids: AssetHandleProvider,
    image_ids: AssetHandleProvider,
    bindpose_ids: AssetHandleProvider,
    pub(super) meshes: Vec<(Handle<Mesh>, Mesh)>,
    pub(super) images: Vec<(Handle<Image>, Image)>,
    image_sizes: Arc<Mutex<FxHashMap<AssetId<Image>, UVec2>>>,
    bindposes: Vec<(Handle<SkinnedMeshInverseBindposes>, SkinnedMeshInverseBindposes)>,
    animations: Vec<(AssetId<Image>, ImageAnimation)>,
}

impl PendingAssets {
    pub fn new(meshes: &Assets<Mesh>, images: &Assets<Image>, bindposes: &Assets<SkinnedMeshInverseBindposes>) -> Self {
        Self {
            mesh_ids: meshes.get_handle_provider(),
            image_ids: images.get_handle_provider(),
            bindpose_ids: bindposes.get_handle_provider(),
            meshes: Vec::new(),
            images: Vec::new(),
            image_sizes: Arc::default(),
            bindposes: Vec::new(),
            animations: Vec::new(),
        }
    }

    pub fn fork(&self) -> Self {
        Self {
            mesh_ids: self.mesh_ids.clone(),
            image_ids: self.image_ids.clone(),
            bindpose_ids: self.bindpose_ids.clone(),
            meshes: Vec::new(),
            images: Vec::new(),
            image_sizes: Arc::clone(&self.image_sizes),
            bindposes: Vec::new(),
            animations: Vec::new(),
        }
    }

    pub fn merge(&mut self, fork: Self) {
        self.meshes.extend(fork.meshes);
        self.images.extend(fork.images);
        self.bindposes.extend(fork.bindposes);
        self.animations.extend(fork.animations);
    }

    pub fn add_picture_as(&mut self, handle: Handle<Image>, picture: Picture) -> Handle<Image> {
        let (image, animation) = picture.into_parts();
        if let Some(animation) = animation {
            self.animations.push((handle.id(), animation));
        }
        self.add_image_as(handle, image)
    }

    pub fn add_image_as(&mut self, handle: Handle<Image>, image: Image) -> Handle<Image> {
        self.image_sizes.lock().unwrap_or_else(PoisonError::into_inner).insert(handle.id(), image.size());
        self.images.push((handle.clone(), image));
        handle
    }

    pub(crate) fn reserve_image(&self) -> Handle<Image> {
        self.image_ids.reserve_handle().typed::<Image>()
    }

    pub fn insert(
        self,
        meshes: &mut Assets<Mesh>,
        images: &mut Assets<Image>,
        bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
        animated: &mut AnimatedImages,
    ) {
        for (image, animation) in self.animations {
            animated.add(image, animation);
        }
        let failed = self.meshes.into_iter().map(|(handle, mesh)| meshes.insert(handle.id(), mesh).is_err())
            .chain(self.images.into_iter().map(|(handle, image)| images.insert(handle.id(), image).is_err()))
            .chain(self.bindposes.into_iter().map(|(handle, pose)| bindposes.insert(handle.id(), pose).is_err()))
            .filter(|&failed| failed)
            .count();
        if failed > 0 {
            bevy::log::warn!("{failed} scene assets lost their handles");
        }
    }
}

impl SceneAssets for PendingAssets {
    fn add_mesh(&mut self, mesh: Mesh) -> Handle<Mesh> {
        let handle = self.mesh_ids.reserve_handle().typed::<Mesh>();
        self.meshes.push((handle.clone(), mesh));
        handle
    }

    fn add_image(&mut self, image: Image) -> Handle<Image> {
        let handle = self.image_ids.reserve_handle().typed::<Image>();
        self.add_image_as(handle, image)
    }

    fn add_picture(&mut self, picture: Picture) -> Handle<Image> {
        let handle = self.image_ids.reserve_handle().typed::<Image>();
        self.add_picture_as(handle, picture)
    }

    fn add_bindposes(&mut self, bindposes: SkinnedMeshInverseBindposes) -> Handle<SkinnedMeshInverseBindposes> {
        let handle = self.bindpose_ids.reserve_handle().typed::<SkinnedMeshInverseBindposes>();
        self.bindposes.push((handle.clone(), bindposes));
        handle
    }

    fn image_size(&self, image: &Handle<Image>) -> Option<UVec2> {
        self.image_sizes.lock().unwrap_or_else(PoisonError::into_inner).get(&image.id()).copied()
    }
}

#[derive(Clone)]
pub struct ActorTexture {
    pub image: Handle<Image>,
    pub texels: f32,
    pub source: SpriteSource,
}

impl ActorTexture {
    pub fn read(game: &mut Game, path: &str, add: impl FnOnce(Picture) -> Handle<Image>) -> Option<Self> {
        let (package, export) = game.export_by_path(path)?;
        let material = export_reference(export);
        let texture = game.unlit_picture(package, material)?;
        let texels = game.material_size(package, material).map_or_else(|| texture.picture.image().width(), |[width, _]| width) as f32;
        let source = if game.material_class((package, export)).is_some_and(|class| class.is_a(MaterialClass::Texture)) {
            SpriteSource::Texture(texture.state.blending)
        } else {
            SpriteSource::material(&texture.state)?
        };
        Some(Self { image: add(texture.picture), texels, source })
    }
}
