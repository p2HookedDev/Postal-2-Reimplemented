use super::*;

impl PlayWorld {
    /// A frame without particle presentation must never resubmit stale VM state.
    pub(crate) fn recycle_emitter_reports(&mut self) {
        if self.emitter_reports.is_empty() {
            std::mem::swap(&mut self.emitter_reports, &mut self.frame.particles.retired_reports);
        }
    }

    pub fn take_spawned(&mut self) -> Vec<Spawned> {
        std::mem::take(&mut self.frame.kept.spawned)
    }

    pub fn is_gone(&self, actor: ObjectId) -> bool {
        self.actor(actor).is_some_and(|a| a.gone)
    }

    pub fn watch(&mut self, actor: ObjectId) {
        self.watched.insert(actor);
    }

    pub fn unwatch(&mut self, actor: ObjectId) {
        self.watched.remove(&actor);
    }

    pub fn watched(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.watched.iter().copied()
    }

    pub fn arriving_emitters(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.frame.kept.spawned.iter().filter(|spawned| spawned.emitter.is_some()).map(|spawned| spawned.actor)
    }

    pub fn dynamic_lights(&self) -> impl Iterator<Item = p2_render_cpu::MeshLight> + '_ {
        self.frame.lights.dynamic_lights.iter().map(|&(actor, light)| match self.place(actor) {
            Some((location, rotation)) => p2_render_cpu::MeshLight { location, rotation, ..light },
            None => light,
        })
    }

    pub fn glows(&self) -> &[p2_render::world::frame_facts::GlowSource] {
        &self.frame.lights.glows
    }

    pub fn filtered_antiportals(&self) -> &p2_render::world::frame_facts::FilteredAntiportals {
        &self.frame.scene.filtered_antiportals
    }

    pub fn level_time(&self) -> f32 {
        self.frame.level_time
    }

    pub fn actor_forces(&self, emitter: ObjectId) -> Arc<[ActorForce]> {
        self.frame.particles.forces.iter().find(|(actor, _)| *actor == emitter).map_or_else(Arc::default, |(_, forces)| Arc::clone(forces))
    }

    pub fn show_flags(&self) -> Option<u32> {
        self.frame.render.show_flags
    }

    pub fn render_mode(&self) -> Option<p2_unreal::RenderMode> {
        self.frame.render.render_mode
    }

    pub fn beam_ends(&self) -> &[BeamTargets] {
        &self.frame.particles.beam_ends
    }

    pub fn take_particle_commands(&mut self) -> Vec<ParticleCommand<EmitterProperties>> {
        std::mem::take(&mut self.frame.particles.commands)
    }

    pub fn fresh_tick(&self) -> bool {
        self.fresh
    }

    pub fn step(&self) -> f32 {
        if self.fresh { self.frame.step } else { 0.0 }
    }

    pub fn game_step(&self) -> f32 {
        self.step() * self.frame.time_dilation
    }

    pub fn game_seconds(&self, real: f32) -> f32 {
        if self.frame.paused { 0.0 } else { real * self.frame.time_dilation }
    }

    pub(crate) fn weapon_shot(&self) -> Option<(ObjectId, f32)> {
        self.frame.render.shot.filter(|_| self.fresh && !self.game_paused() && !self.cutscene())
    }

    pub fn person_hits(&self) -> &[p2_unreal::PersonHit] {
        if self.fresh { &self.frame.render.person_hits } else { &[] }
    }

    pub fn heads_lost(&self) -> &[p2_unreal::HeadLoss] {
        if self.fresh { &self.frame.render.heads_lost } else { &[] }
    }

    pub fn severed_limbs(&self) -> &[p2_unreal::SeveredLimb] {
        &self.frame.render.severed_limbs
    }

    pub fn fluid_hits(&self) -> &[p2_unreal::FluidHit] {
        if self.fresh { &self.frame.render.fluid_hits } else { &[] }
    }

    pub fn take_plings(&mut self) -> Vec<p2_unreal::FluidPling> {
        std::mem::take(&mut self.frame.particles.plings)
    }

    pub(crate) fn take_fluid_inits(&mut self) -> Vec<crate::actors::FluidActor> {
        std::mem::take(&mut self.frame.particles.fluid_inits)
    }

    pub fn fluid_touchers(&self, surface: ObjectId) -> &[p2_particles::FluidToucher] {
        self.frame.particles.fluid_touchers.iter().find(|(s, _)| *s == surface).map_or(&[][..], |(_, touchers)| touchers.as_slice())
    }

    pub fn corona_shown(&self, light: ObjectId) -> Option<(Vector, Rotator)> {
        let shown = &self.frame.lights.corona_shown;
        shown.binary_search_by_key(&light, |&(id, ..)| id).ok().map(|index| (shown[index].1, shown[index].2))
    }

    pub fn take_material_switches(&mut self) -> Vec<(String, Option<String>)> {
        std::mem::take(&mut self.frame.scene.material_switches)
    }

    pub fn take_emitter_changes(&mut self) -> Vec<crate::emitter_changes::EmitterBatch> {
        std::mem::take(&mut self.frame.particles.emitter_changes)
    }

    pub fn take_emitter_settings(&mut self) -> Vec<(ObjectId, p2_particles::EmitterSettings)> {
        std::mem::take(&mut self.frame.particles.emitter_settings)
    }

    pub fn level_lines(&self) -> Arc<p2_collision::LineOverlay> {
        Arc::clone(&self.level_lines)
    }

    pub fn screen_effects(&self) -> Option<&p2_unreal::ScreenEffects> {
        self.frame.render.screen.as_ref()
    }

    pub fn take_set_mouse(&mut self) -> Option<[f32; 2]> {
        self.frame.kept.set_mouse.take()
    }

    pub fn take_screenshot(&mut self) -> bool {
        std::mem::take(&mut self.frame.kept.screenshot)
    }

    pub fn wants_quit(&self) -> bool {
        self.frame.quit
    }

    pub fn volume_fog(&self) -> Option<p2_render::world::scene::ZoneFog> {
        self.frame.scene.volume_fog
    }

    pub fn take_zone_fogs(&mut self) -> Option<Vec<Option<p2_render::world::scene::ZoneFog>>> {
        self.frame.scene.zone_fogs.take()
    }

    pub fn take_scene_links(&mut self) -> (Option<p2_render::world::scene::SkyPlace>, Option<Vec<p2_render::world::scene::WarpLink>>) {
        (self.frame.scene.sky_place.take(), self.frame.scene.warp_links.take())
    }

    pub fn take_display(&mut self) -> (Option<p2_unreal::WindowRequest>, Option<p2_host::settings::Settings>) {
        (self.frame.kept.window.take(), self.frame.kept.settings.take())
    }

    pub fn shows_mouse(&self) -> bool {
        self.frame.hud.pointer != Pointer::Captured
    }

    pub fn pointer(&self) -> Pointer {
        self.frame.hud.pointer
    }

    pub fn take_frame_time(&mut self) -> f32 {
        let step = std::mem::take(&mut self.frame_time);
        if self.frame.paused { 0.0 } else { step }
    }

    pub fn take_projections(&mut self) -> Vec<(ProjectorEvent, Option<ProjectorActor>)> {
        std::mem::take(&mut self.frame.render.projections)
    }

    pub fn take_projector_actors(&mut self) -> Option<FxHashSet<ObjectId>> {
        self.frame.render.projector_actors.take()
    }

    pub fn take_travel(&mut self) -> Option<String> {
        self.frame.kept.travel.take()
    }

    pub(crate) fn report_timing(&self) -> Option<ReportTiming> {
        self.frame.diagnostics.timing.filter(|_| self.presented() && self.frame.kept.travel.is_none())
    }

    pub fn presented(&self) -> bool {
        self.presented && self.reveal.is_none()
    }

    pub fn hud_items(&self) -> Arc<[CanvasItem]> {
        Arc::clone(&self.frame.hud.items)
    }

    pub fn hud_view(&self) -> Option<p2_unreal::PlayerView> {
        self.frame.hud.view.or(self.frame.view)
    }

    pub fn movies(&self) -> &[(String, ObjectId, p2_unreal::MovieState)] {
        &self.frame.render.movies
    }

    pub fn game_paused(&self) -> bool {
        self.frame.paused
    }

    pub fn hud(&mut self, canvas: HudCanvas) -> Vec<CanvasItem> {
        self.sim_mut().map(|sim| sim.render_hud(canvas)).unwrap_or_default()
    }

    pub fn seconds(&self) -> f32 {
        self.seconds
    }
}
