use crate::math::{Rotator, Vector};
use super::{Range, RangeVector, CollisionSound, DrawStyle, CoordinateSystem, StartLocationShape, RotationSource, VelocityDirection, DirectionUsage, EmitterKind, ShapeExtend, BeamProperties};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorKey {
    pub time: f32,
    pub color: [u8; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizeKey {
    pub time: f32,
    pub size: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSound {
    pub sound: Option<String>,
    pub radius: Range,
    pub pitch: Range,
    pub volume: Range,
    pub probability: Range,
}

#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::struct_excessive_bools, reason = "one field per script property of `ParticleEmitter`")]
pub struct EmitterProperties {
    pub acceleration: Vector,
    pub use_color_scale: bool,
    pub color_scale: Vec<ColorKey>,
    pub color_scale_repeats: f32,
    pub color_multiplier_range: RangeVector,
    pub fade_out_factor: [f32; 4],
    pub fade_out_start_time: f32,
    pub fade_out: bool,
    pub fade_in_factor: [f32; 4],
    pub fade_in_end_time: f32,
    pub fade_in: bool,
    pub coordinate_system: CoordinateSystem,
    pub max_particles: i32,
    pub effect_axis_positive_z: bool,
    pub respawn_dead_particles: bool,
    pub seconds_before_inactive: f32,
    pub use_actor_forces: bool,
    pub auto_destroy: bool,
    pub auto_reset: bool,
    pub disabled: bool,
    pub kill_pending: bool,
    pub auto_reset_time_range: Range,
    pub start_location_offset: Vector,
    pub start_location_range: RangeVector,
    pub add_location_from_other_emitter: Option<usize>,
    pub start_location_shape: StartLocationShape,
    pub sphere_radius_range: Range,
    /// X = angle around Z (degrees), Y = angle from +Z (degrees), Z = radius.
    pub start_location_polar_range: RangeVector,
    pub start_mass_range: Range,
    pub use_rotation_from: RotationSource,
    pub spin_particles: bool,
    pub rotation_offset: Rotator,
    pub spin_ccw_or_cw: Vector,
    pub spins_per_second_range: RangeVector,
    pub start_spin_range: RangeVector,
    pub rotation_normal: Vector,
    pub use_size_scale: bool,
    pub use_regular_size_scale: bool,
    pub size_scale: Vec<SizeKey>,
    pub size_scale_repeats: f32,
    pub start_size_range: RangeVector,
    pub uniform_size: bool,
    pub particles_per_second: f32,
    pub initial_particles_per_second: f32,
    pub automatic_initial_spawning: bool,
    pub draw_style: DrawStyle,
    pub texture_u_subdivisions: i32,
    pub texture_v_subdivisions: i32,
    pub blend_between_subdivisions: bool,
    pub use_subdivision_scale: bool,
    pub subdivision_scale: Vec<f32>,
    pub subdivision_start: i32,
    pub subdivision_end: i32,
    pub use_random_subdivision: bool,
    pub initial_time_range: Range,
    pub lifetime_range: Range,
    pub initial_delay_range: Range,
    pub start_velocity_range: RangeVector,
    pub start_velocity_radial_range: Range,
    pub max_abs_velocity: Vector,
    pub velocity_loss_range: RangeVector,
    pub add_velocity_from_other_emitter: Option<usize>,
    pub add_velocity_multiplier_range: RangeVector,
    pub get_velocity_direction_from: VelocityDirection,
    pub warmup_ticks_per_second: f32,
    pub relative_warmup_time: f32,
    pub use_direction_as: DirectionUsage,
    pub projection_normal: Vector,
    pub real_projection_normal: Vector,
    pub use_collision: bool,
    pub use_collision_planes: bool,
    pub collision_planes: Vec<[f32; 4]>,
    pub damping_factor_range: RangeVector,
    pub use_max_collisions: bool,
    pub max_collisions: Range,
    pub spawn_from_other_emitter: Option<usize>,
    pub spawn_amount: i32,
    pub use_spawned_velocity_scale: bool,
    pub spawned_velocity_scale_range: RangeVector,
    pub collision_sound: CollisionSound,
    pub collision_sound_index: Range,
    pub collision_sound_probability: Range,
    pub sounds: Vec<ParticleSound>,
    pub damp_rotation: bool,
    pub rotation_damping_factor_range: RangeVector,
    pub min_squared_velocity: f32,
    pub alpha_test: bool,
    pub alpha_ref: i32,
    pub z_test: bool,
    pub z_write: bool,
    pub disable_fogging: bool,
    pub accepts_projectors: bool,
    pub kind: EmitterKind,
    pub location_shape_extend: ShapeExtend,
    pub line_start: Vector,
    pub line_end: Vector,
    pub allow_particle_spawn: bool,
    pub use_mesh_blend_mode: bool,
    pub render_two_sided: bool,
    pub use_particle_color: bool,
    pub beam: BeamProperties,
    pub spark: super::SparkProperties,
}

impl EmitterProperties {
    pub fn flow_rate(&self) -> f32 {
        if self.disabled {
            0.0
        } else if self.particles_per_second > 0.0 {
            self.particles_per_second
        } else if self.respawn_dead_particles && self.lifetime_range.center() > 0.0 {
            self.max_particles.max(0) as f32 / self.lifetime_range.center()
        } else {
            0.0
        }
    }
}

impl Default for EmitterProperties {
    fn default() -> Self {
        let zero = RangeVector::splat(0.0, 0.0);
        let one = RangeVector::splat(1.0, 1.0);
        Self {
            acceleration: Vector::ZERO,
            use_color_scale: false,
            color_scale: Vec::new(),
            color_scale_repeats: 0.0,
            color_multiplier_range: one,
            fade_out_factor: [1.0; 4],
            fade_out_start_time: 0.0,
            fade_out: false,
            fade_in_factor: [1.0; 4],
            fade_in_end_time: 0.0,
            fade_in: false,
            coordinate_system: CoordinateSystem::Independent,
            max_particles: 10,
            effect_axis_positive_z: false,
            respawn_dead_particles: true,
            seconds_before_inactive: 1.0,
            use_actor_forces: false,
            auto_destroy: false,
            auto_reset: false,
            disabled: false,
            kill_pending: false,
            auto_reset_time_range: Range::new(0.0, 0.0),
            start_location_offset: Vector::ZERO,
            start_location_range: zero,
            add_location_from_other_emitter: None,
            start_location_shape: StartLocationShape::Box,
            sphere_radius_range: Range::new(0.0, 0.0),
            start_location_polar_range: zero,
            start_mass_range: Range::new(1.0, 1.0),
            use_rotation_from: RotationSource::None,
            spin_particles: false,
            rotation_offset: Rotator::ZERO,
            spin_ccw_or_cw: [0.5; 3].into(),
            spins_per_second_range: zero,
            start_spin_range: zero,
            rotation_normal: Vector::ZERO,
            use_size_scale: false,
            use_regular_size_scale: true,
            size_scale: Vec::new(),
            size_scale_repeats: 0.0,
            start_size_range: RangeVector::splat(100.0, 100.0),
            uniform_size: false,
            particles_per_second: 0.0,
            initial_particles_per_second: 0.0,
            automatic_initial_spawning: true,
            draw_style: DrawStyle::Translucent,
            texture_u_subdivisions: 0,
            texture_v_subdivisions: 0,
            blend_between_subdivisions: false,
            use_subdivision_scale: false,
            subdivision_scale: Vec::new(),
            subdivision_start: 0,
            subdivision_end: 0,
            use_random_subdivision: false,
            initial_time_range: Range::new(0.0, 0.0),
            lifetime_range: Range::new(4.0, 4.0),
            initial_delay_range: Range::new(0.0, 0.0),
            start_velocity_range: zero,
            start_velocity_radial_range: Range::new(0.0, 0.0),
            max_abs_velocity: Vector::ZERO,
            velocity_loss_range: zero,
            add_velocity_from_other_emitter: None,
            add_velocity_multiplier_range: one,
            get_velocity_direction_from: VelocityDirection::None,
            warmup_ticks_per_second: 0.0,
            relative_warmup_time: 0.0,
            use_direction_as: DirectionUsage::None,
            projection_normal: [0.0, 0.0, 1.0].into(),
            real_projection_normal: Vector::ZERO,
            use_collision: false,
            use_collision_planes: false,
            collision_planes: Vec::new(),
            damping_factor_range: one,
            use_max_collisions: false,
            max_collisions: Range::new(0.0, 0.0),
            spawn_from_other_emitter: None,
            spawn_amount: 0,
            use_spawned_velocity_scale: false,
            spawned_velocity_scale_range: zero,
            collision_sound: CollisionSound::None,
            collision_sound_index: Range::new(0.0, 0.0),
            collision_sound_probability: Range::new(0.0, 0.0),
            sounds: Vec::new(),
            damp_rotation: false,
            rotation_damping_factor_range: zero,
            min_squared_velocity: 0.0,
            alpha_test: true,
            alpha_ref: 0,
            z_test: true,
            z_write: false,
            disable_fogging: false,
            accepts_projectors: false,
            kind: EmitterKind::Sprite,
            location_shape_extend: ShapeExtend::None,
            line_start: Vector::ZERO,
            line_end: Vector::ZERO,
            allow_particle_spawn: true,
            use_mesh_blend_mode: true,
            render_two_sided: false,
            use_particle_color: false,
            beam: BeamProperties::default(),
            spark: super::SparkProperties::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flow_rate_follows_the_simulations_spawn_rule() {
        let mut props = EmitterProperties { max_particles: 13, respawn_dead_particles: true, lifetime_range: Range { min: 0.5, max: 0.5 }, ..EmitterProperties::default() };
        assert_eq!(props.flow_rate(), 26.0);
        props.particles_per_second = 40.0;
        assert_eq!(props.flow_rate(), 40.0);
        props.disabled = true;
        assert_eq!(props.flow_rate(), 0.0);
        props = EmitterProperties { max_particles: 13, respawn_dead_particles: false, lifetime_range: Range { min: 0.5, max: 0.5 }, ..EmitterProperties::default() };
        assert_eq!(props.flow_rate(), 0.0);
    }
}
