use bevy::math::{Mat4, Vec3};
use p2_unreal::ObjectId;

#[derive(Default)]
pub(super) struct WeaponMotion {
    weapon: Option<ObjectId>,
    amount: f32,
    decay: f32,
    age: f32,
}

impl WeaponMotion {
    pub(super) fn step(&mut self, seconds: f32, level: u8, shot: Option<(ObjectId, f32)>, drawn: impl Fn(ObjectId) -> bool) {
        if level == 0 || !shot.map(|(actor, _)| actor).or(self.weapon).is_some_and(drawn) {
            *self = Self::default();
            return;
        }
        if self.weapon.is_some() {
            self.age += seconds;
            self.amount *= (-seconds / self.decay).exp();
            if self.amount < 0.001 {
                *self = Self::default();
            }
        }
        if let Some((weapon, shake)) = shot {
            if !shake.is_finite() || shake <= 0.0 {
                *self = Self::default();
                return;
            }
            if self.weapon != Some(weapon) {
                self.amount = 0.0;
            }
            let weight = (shake / 400.0).min(1.0).sqrt();
            let gain = f32::from(level.min(10)) / 5.0;
            self.weapon = Some(weapon);
            self.age = 0.0;
            self.decay = 0.05 + 0.065 * weight;
            self.amount = (self.amount + gain * weight).min(1.25 * gain);
        }
    }

    pub(super) fn offset(&self, actor: ObjectId) -> Option<Mat4> {
        (self.weapon == Some(actor)).then(|| {
            let pull = (2.65 * self.amount).min(4.0);
            let lift = self.amount * (0.038 + 0.046 * (1.0 - (-self.age * 44.0).exp()));
            Mat4::from_translation(Vec3::Z * pull) * Mat4::from_rotation_x(lift.min(0.095))
        })
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/map/hud/weapon_motion.rs"]
mod tests;
