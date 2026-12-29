pub mod world;
pub mod lighting;
pub mod effects;
pub mod post;
pub mod hud;
pub mod gpu;
pub mod asset_churn;
pub mod modern;

#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameSteps {
    DecalBins,
    SunScreen,
    ScreenAo,
    SkyPublish,
    ScreenHeader,
    SubmitBeforeMain,
    SkyCapture,
    Bounce,
    GlassCopy,
    GpuParticles,
    Liquids,
    SubmitAfterOpaque,
    Reflections,
    Heat,
    Bloom,
    SunShafts,
    Coronas,
    Tone,
    SubmitAfterTonemap,
    Blur,
    CarriedSlots,
    HudRamp,
}

#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct RenderFollowSystems;

pub struct P2RenderPlugins;

impl bevy::app::PluginGroup for P2RenderPlugins {
    fn build(self) -> bevy::app::PluginGroupBuilder {
        bevy::app::PluginGroupBuilder::start::<Self>()
            .add(RetailRenderPlugin)
            .add(RetailLightPlugin)
            .add(world::view::MainViewPlugin)
            .add(post::gamma::GammaPlugin)
            .add(modern::ModernGraphicsPlugin)
            .add(effects::wounds::WoundsPlugin)
    }
}

pub(crate) struct RetailRenderPlugin;

impl bevy::app::Plugin for RetailRenderPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        use bevy::app::Update;
        use bevy::ecs::schedule::IntoScheduleConfigs;
        use world::view::MainViewSystems;
        app.init_resource::<world::frame_facts::FrameFacts>();
        app.configure_sets(Update, modern::ModernGraphicsSystems::Apply.after(MainViewSystems::Camera))
            .configure_sets(Update, RenderFollowSystems.after(MainViewSystems::Apply));
        gpu::stage_encoder::build(app);
        app.add_plugins((
            world::modern_view::ModernViewPlugin,
            post::reflections::ReflectionsPlugin,
            post::heat_haze::HeatHazePlugin,
            (lighting::bounce::BounceLightPlugin, post::modern_bloom::ModernBloomPlugin, post::resolution::WorldScalePlugin),
            effects::particle_material::ParticlePlugin,
            effects::particle_draw::ParticleDrawPlugin,
            world::blended::BlendedPlugin,
            world::translucent_order::TranslucentOrderPlugin,
            world::lightmapped::LightmappedPlugin,
            lighting::actor_light::ActorLightPlugin,
            world::mesh_light::MeshLightPlugin,
            world::world_pass::WorldPassPlugin,
            gpu::sampler_refresh::SamplerRefreshPlugin,
        ));
        app.add_plugins((effects::sprites::SpritePlugin, lighting::coronas::CoronaPlugin, effects::fluids::FluidPlugin, effects::gpu_particles::GpuParticlesPlugin, effects::debris::DebrisPlugin, effects::liquids::LiquidsPlugin));
        app.add_plugins((post::fade_in::FadeInPlugin, post::motion_blur::MotionBlurPlugin, post::photo::PhotoPlugin, effects::animated_images::AnimatedImagesPlugin, gpu::compiling::CompilingPipelinesPlugin, gpu::driver_cache::DriverCachePlugin, gpu::preprocess_reuse::PreprocessReusePlugin));
        app.add_plugins((effects::screen_blood::ScreenBloodPlugin, gpu::device_poll::DevicePollPlugin, hud::world_lines::WorldLinesPlugin));
    }
}

pub(crate) struct RetailLightPlugin;

impl bevy::app::Plugin for RetailLightPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        use bevy::ecs::schedule::IntoScheduleConfigs;
        app.insert_resource(bevy::light::PointLightShadowMap { size: 1 });
        app.init_resource::<lighting::glow_lights::GlowLights>().init_resource::<lighting::bsp_light::FrameLights>().add_systems(
            bevy::app::Update,
            (lighting::glow_lights::light_glows, lighting::actor_light::light_actors, lighting::actor_light::pulse_glow_tags, lighting::terrain_light::light_terrain, lighting::bsp_light::dynamic_lights)
                .chain()
                .in_set(world::view::SceneViewSystems::Light),
        );
    }
}
