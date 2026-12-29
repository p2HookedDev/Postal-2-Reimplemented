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
mod tests {
    use super::*;

    #[test]
    fn muzzle_lift_peaks_after_the_initial_pull_and_eases_back() {
        let weapon = ObjectId::from_index(1);
        let mut motion = WeaponMotion::default();
        motion.step(0.0, 5, Some((weapon, 400.0)), |_| true);
        let first = motion.offset(weapon).unwrap();
        motion.step(0.025, 5, None, |_| true);
        let next = motion.offset(weapon).unwrap();
        assert!(first.w_axis.z > next.w_axis.z && next.w_axis.z > 2.0);
        assert!(next.transform_vector3(Vec3::NEG_Z).y > first.transform_vector3(Vec3::NEG_Z).y);
    }

    #[test]
    fn recovery_tracks_game_time_and_stops_at_rest() {
        let weapon = ObjectId::from_index(1);
        let after = |rate: u32, shake| {
            let mut motion = WeaponMotion::default();
            motion.step(0.01, 5, Some((weapon, shake)), |_| true);
            for _ in 0..rate / 5 {
                motion.step(1.0 / rate as f32, 5, None, |_| true);
            }
            let at = motion.amount;
            motion.step(0.0, 5, None, |_| true);
            assert_eq!(motion.amount, at);
            motion.step(1.0, 5, None, |_| true);
            assert!(motion.offset(weapon).is_none());
            at
        };
        assert!((after(30, 220.0) - after(165, 220.0)).abs() < 1e-5);
        assert!(after(60, 400.0) > after(60, 220.0) && after(60, 220.0) > after(60, 50.0));
    }

    #[test]
    fn rapid_shots_are_bounded_and_never_transfer_to_a_new_weapon() {
        let (one, two) = (ObjectId::from_index(1), ObjectId::from_index(2));
        let mut motion = WeaponMotion::default();
        for _ in 0..100 {
            motion.step(0.01, 5, Some((one, 50.0)), |_| true);
        }
        assert!(motion.amount > 0.4 && motion.amount <= 1.25);
        assert!(motion.offset(two).is_none());
        motion.step(0.01, 5, Some((two, 100.0)), |_| true);
        assert_eq!(motion.amount, 0.5);
        assert!(motion.offset(one).is_none());
        motion.step(0.01, 5, None, |_| false);
        assert!(motion.offset(two).is_none());
        for (level, shake) in [(0, 50.0), (5, 0.0), (5, f32::NAN)] {
            motion.step(0.01, level, Some((one, shake)), |_| true);
            assert!(motion.offset(one).is_none());
        }
    }
}
