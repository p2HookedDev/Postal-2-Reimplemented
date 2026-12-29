use super::*;
use bevy::asset::{AssetApp, AssetPlugin};
use bevy::ecs::message::Messages;
use bevy::image::{ImageAddressMode, ImageSampler};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

fn image(sampler: ImageSampler, mips: u32) -> Image {
    let size = Extent3d { width: 4, height: 4, depth_or_array_layers: 1 };
    let mut image = Image::new_uninit(size, TextureDimension::D2, TextureFormat::Rgba8Unorm, bevy::asset::RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.mip_level_count = mips;
    image.sampler = sampler;
    image
}

fn sampler_app() -> App {
    let mut app = App::new();
    app.add_plugins((bevy::app::TaskPoolPlugin::default(), AssetPlugin::default()));
    app.init_asset::<Image>().init_asset::<StandardMaterial>().add_plugins(SamplerRefreshPlugin);
    app
}

fn filtered(modern: bool, level: &str) -> Settings {
    Settings::read(|key| match key {
        p2_host::settings::MODERN_GRAPHICS => modern.to_string(),
        p2_host::settings::MODERN_FILTERING => level.to_owned(),
        key if key.ends_with("UseTrilinear") => "False".to_owned(),
        _ => String::new(),
    })
}

#[test]
fn a_late_image_takes_the_active_filter_and_retail_restores_the_original_mip_rule() {
    let mut app = sampler_app();
    app.insert_resource(filtered(true, "3"));
    app.update();
    let made = TextureQuality::default().sampler(1, 0, 3, [ImageAddressMode::Repeat; 2]);
    let texture = app.world_mut().resource_mut::<Assets<Image>>().add(image(made.clone(), 3));
    let check = |app: &App, anisotropy, filter| {
        let images = app.world().resource::<Assets<Image>>();
        let ImageSampler::Descriptor(desc) = &images.get(texture.id()).unwrap().sampler else { panic!("tagged sampler") };
        assert_eq!((desc.anisotropy_clamp, desc.mipmap_filter), (anisotropy, filter));
    };
    use bevy::image::ImageFilterMode::{Linear, Nearest};
    app.update();
    check(&app, 8, Linear);
    assert!(app.world().resource::<ChangedSamplers>().images.is_empty());
    app.world_mut().resource_mut::<Assets<Image>>().get_mut(texture.id()).unwrap().sampler = made;
    app.update();
    check(&app, 8, Linear);
    app.insert_resource(filtered(true, "4"));
    app.update();
    check(&app, 16, Linear);
    app.insert_resource(filtered(false, "4"));
    app.update();
    check(&app, 1, Nearest);
    app.update();
    assert!(app.world().resource::<ChangedSamplers>().images.is_empty());
}

#[test]
fn identical_filters_share_a_sampler_but_different_wrap_modes_do_not() {
    let mut app = sampler_app();
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let mut add = |wrap| images.add(image(TextureQuality::default().sampler(1, 0, 3, [wrap; 2]), 3));
    let textures = [add(ImageAddressMode::Repeat), add(ImageAddressMode::Repeat), add(ImageAddressMode::ClampToEdge)];
    app.update();
    app.insert_resource(filtered(true, "2"));
    app.update();
    let changed = app.world().resource::<ChangedSamplers>();
    assert_eq!((changed.images.len(), changed.descriptors.len()), (3, 2));
    let slots = textures.map(|texture| changed.images.iter().find(|pair| pair.0 == texture.id()).unwrap().1);
    assert_eq!(slots[0], slots[1]);
    assert_ne!(slots[0], slots[2]);
}

#[test]
fn unrelated_quality_edits_and_mip_limits_with_no_effect_leave_materials_alone() {
    let mut app = sampler_app();
    let sampler = TextureQuality::default().sampler(1, 0, 1, [ImageAddressMode::Repeat; 2]);
    let texture = app.world_mut().resource_mut::<Assets<Image>>().add(image(sampler, 1));
    let material = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
    let lit = app.world_mut().spawn((Mesh3d::default(), Lightmap { image: texture, ..Default::default() })).id();
    app.update();
    app.world_mut().resource_mut::<Messages<AssetEvent<StandardMaterial>>>().clear();
    for setting in ["NoFractalAnim", "TextureDetailWorld", "DetailTextures"] {
        app.insert_resource(Settings::read(|key| if key.ends_with(setting) {
            match setting { "TextureDetailWorld" => "Low", "NoFractalAnim" => "True", _ => "False" }.to_owned()
        } else { String::new() }));
        app.update();
        assert!(app.world().resource::<ChangedSamplers>().images.is_empty());
        assert!(app.world().entity(lit).contains::<Lightmap>());
        let events = app.world().resource::<Messages<AssetEvent<StandardMaterial>>>();
        assert!(!events.iter_current_update_messages().any(|event| event.is_modified(material.id())));
    }
}

#[test]
fn the_detail_bias_follows_the_device_without_changing_the_sampler_or_glow() {
    use bevy::math::Vec4;
    let mut app = sampler_app();
    app.init_asset::<MeshLitMaterial>();
    let sampler = TextureQuality::default().sampler(1, 0, 3, [ImageAddressMode::Repeat; 2]);
    let bitmap = app.world_mut().resource_mut::<Assets<Image>>().add(image(sampler, 3));
    let mut materials = app.world_mut().resource_mut::<Assets<MeshLitMaterial>>();
    let mut layer = MeshLitMaterial::default();
    layer.extension.layers.detail = Vec4::new(8.0, -0.5, 2.0, 1.0);
    layer.extension.detail = Some(bitmap.clone());
    let bound = materials.add(layer);
    let bare = materials.add(MeshLitMaterial::default());
    app.update();
    for (bias, on, expected) in [("1.25", "True", 1.25), ("-1", "False", -1.0), ("bad", "True", -0.5)] {
        app.insert_resource(Settings::read(|key| match key {
            "ini:Engine.Engine.RenderDevice DetailTexMipBias" => bias,
            "ini:Engine.Engine.RenderDevice DetailTextures" => on,
            _ => "",
        }.to_owned()));
        app.update();
        let layers = app.world().resource::<Assets<MeshLitMaterial>>();
        let mat = layers.get(&bound).unwrap();
        assert_eq!(mat.extension.detail.as_ref(), Some(&bitmap));
        assert_eq!(mat.extension.layers.detail, Vec4::new(8.0, expected, 2.0, f32::from(u8::from(on == "True"))));
        let events = app.world().resource::<Messages<AssetEvent<MeshLitMaterial>>>();
        assert!(events.iter_current_update_messages().any(|e| e.is_modified(bound.id())));
        assert!(!events.iter_current_update_messages().any(|e| e.is_modified(bare.id())));
        assert!(app.world().resource::<ChangedSamplers>().images.is_empty());
    }
}

#[test]
fn a_detail_change_refreshes_samplers_and_materials() {
    let mut app = App::new();
    app.add_plugins((bevy::app::TaskPoolPlugin::default(), AssetPlugin::default()));
    app.init_asset::<Image>().init_asset::<StandardMaterial>();
    app.init_resource::<Settings>().init_resource::<ChangedSamplers>();
    app.add_systems(Update, refresh_samplers);

    let wrap = [ImageAddressMode::ClampToEdge, ImageAddressMode::Repeat];
    let made = TextureQuality::default().sampler(1, 0, 4, wrap);
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let world_image = images.add(image(made, 4));
    let other = images.add(image(ImageSampler::Descriptor(ImageSamplerDescriptor::linear()), 1));
    let material = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
    app.update();
    app.world_mut().resource_mut::<Messages<AssetEvent<Image>>>().clear();
    app.world_mut().resource_mut::<Messages<AssetEvent<StandardMaterial>>>().clear();

    *app.world_mut().resource_mut::<Settings>() =
        Settings::read(|query| if query.ends_with("TextureDetailWorld") { "Low".to_owned() } else { String::new() });
    app.update();

    let changed = app.world().resource::<ChangedSamplers>();
    assert_eq!(changed.images, [(world_image.id(), 0)]);
    let descriptor = &changed.descriptors[0];
    assert_eq!(descriptor.lod_min_clamp, 2.0);
    assert_eq!((descriptor.address_mode_u, descriptor.address_mode_v), (wrap[0], wrap[1]));
    let images = app.world().resource::<Assets<Image>>();
    let Some(ImageSampler::Descriptor(kept)) = images.get(other.id()).map(|image| &image.sampler) else { panic!("no image") };
    assert_eq!(kept.lod_min_clamp, 0.0);
    let events = app.world().resource::<Messages<AssetEvent<StandardMaterial>>>();
    assert!(events.iter_current_update_messages().any(|event| event.is_modified(material.id())));
    assert!(!app.world().resource::<Messages<AssetEvent<Image>>>().iter_current_update_messages().any(|event| event.is_modified(world_image.id())));

    app.update();
    assert!(app.world().resource::<ChangedSamplers>().images.is_empty());
}

#[test]
fn a_filter_change_keeps_the_lightmap_attached_and_never_undoes_a_new_assignment() {
    let mut app = sampler_app();
    let sampler = TextureQuality::default().sampler(1, 0, 3, [ImageAddressMode::Repeat; 2]);
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let original = images.add(image(sampler, 3));
    let replacement = images.add(image(ImageSampler::Default, 1));
    let lit = app.world_mut().spawn((Mesh3d::default(), Lightmap { image: original, ..Default::default() })).id();
    app.update();
    app.insert_resource(filtered(true, "2"));
    app.update();
    assert!(app.world().entity(lit).contains::<Lightmap>());
    assert!(app.world().resource::<ChangedSamplers>().reset_lightmaps);
    app.world_mut().entity_mut(lit).insert(Lightmap { image: replacement.clone(), ..Default::default() });
    app.update();
    assert_eq!(app.world().get::<Lightmap>(lit).unwrap().image.id(), replacement.id());
    assert!(!app.world().resource::<ChangedSamplers>().reset_lightmaps);
}

#[test]
fn a_texture_only_change_leaves_the_lightmap_cache_intact() {
    let mut app = sampler_app();
    let sampler = TextureQuality::default().sampler(1, 0, 3, [ImageAddressMode::Repeat; 2]);
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let edited = images.add(image(sampler, 3));
    let other = images.add(image(ImageSampler::Default, 1));
    app.world_mut().spawn((Mesh3d::default(), Lightmap { image: other, ..Default::default() }));
    app.update();
    app.insert_resource(filtered(true, "2"));
    app.update();
    let changed = app.world().resource::<ChangedSamplers>();
    assert_eq!(changed.images, [(edited.id(), 0)]);
    assert!(!changed.reset_lightmaps);
}

#[test]
fn a_changed_lightmap_invalidates_all_slab_indices_without_a_frame_of_missing_light() {
    #[derive(Resource, Default)]
    struct ChangedMeshes(usize);
    fn count(changed: bevy::ecs::prelude::Query<(), bevy::ecs::prelude::Changed<Mesh3d>>, mut count: ResMut<ChangedMeshes>) {
        count.0 = changed.iter().count();
    }
    let mut app = App::new();
    app.add_plugins((bevy::app::TaskPoolPlugin::default(), AssetPlugin::default()));
    app.init_asset::<Image>();
    app.init_resource::<Settings>().init_resource::<ChangedSamplers>().init_resource::<ChangedMeshes>();
    app.add_systems(Update, (refresh_samplers, count).chain());
    let tagged = TextureQuality::default().sampler(1, 0, 4, [ImageAddressMode::Repeat; 2]);
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let edited = images.add(image(tagged, 4));
    let kept = images.add(image(ImageSampler::Default, 1));
    let lit = app.world_mut().spawn((Mesh3d::default(), Lightmap { image: edited, ..Default::default() })).id();
    let other = app.world_mut().spawn((Mesh3d::default(), Lightmap { image: kept, ..Default::default() })).id();
    app.update();
    app.update();
    assert_eq!(app.world().resource::<ChangedMeshes>().0, 0);

    *app.world_mut().resource_mut::<Settings>() =
        Settings::read(|query| if query.ends_with("TextureDetailWorld") { "Low".to_owned() } else { String::new() });
    app.update();
    assert!(app.world().entity(lit).contains::<Lightmap>());
    assert!(app.world().entity(other).contains::<Lightmap>());
    assert!(app.world().resource::<ChangedSamplers>().reset_lightmaps);
    assert_eq!(app.world().resource::<ChangedMeshes>().0, 2);

    app.update();
    assert!(!app.world().resource::<ChangedSamplers>().reset_lightmaps);
    assert_eq!(app.world().resource::<ChangedMeshes>().0, 0);
}
