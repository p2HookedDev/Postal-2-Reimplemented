mod common;

use common::{DT, Dude, game_dir, load_suburbs, object_of};

use p2_math::{Rotator, Vector};
use p2_unreal::{ObjectId, Value};

const PISTOL_HIT: i32 = 20;
const PHYS_WALKING: u8 = 1;

impl Dude<'_> {
    fn modern(&mut self, key: &str, value: &str) {
        self.console(&format!("set ini:Engine.Engine.RenderDevice {key} {value}"));
    }

    fn person(&mut self, package: &str, class: &str) -> ObjectId {
        let me = self.vector(self.pawn, "Location");
        let class = self.vm.find_class(package, class).expect("the class");
        let at = Vector::new(me[0] + 200.0, me[1], me[2] + 40.0);
        let person = self.vm.spawn(class, None, [Some(Value::Vector(at)), Some(Value::Rotator(Rotator::ZERO))]).unwrap().expect("spawned");
        self.vm.event(person, "SetupController", Vec::new()).unwrap();
        self.frames(15, &[]);
        person
    }

    fn walker(&mut self) -> ObjectId {
        self.frames(30, &[]);
        let me = self.vector(self.pawn, "Location");
        let far = |at: [f32; 3]| (0..3).map(|i| (at[i] - me[i]).powi(2)).sum::<f32>();
        let walking = self
            .vm
            .actors()
            .filter(|&a| a != self.pawn && !self.vm.store.is_deleted(a) && self.vm.store.is_a(a, "PersonPawn"))
            .filter(|&a| self.vm.store.get(a, "Physics") == Some(Value::Byte(PHYS_WALKING)) && self.float(a, "Health") > 0.0)
            .filter(|&a| object_of(&self.vm, a, "Controller").is_some_and(|c| self.vm.store.is_a(c, "PersonController")))
            .filter(|&a| !self.flag(a, "bPersistent") && !self.flag(a, "bNoDismemberment"));
        walking.min_by(|&a, &b| far(self.vector(a, "Location")).total_cmp(&far(self.vector(b, "Location")))).expect("someone walking")
    }

    fn hurt_to(&mut self, person: ObjectId, share: f32) {
        let health = (self.float(person, "HealthMax") * share).round() as i32;
        self.vm.store.set(person, "Health", Value::Int(health));
    }

    fn joint(&mut self, person: ObjectId, index: usize) -> Vector {
        let Some(Value::Array(bones)) = self.vm.store.get(person, "SeverBone") else { panic!("no SeverBone") };
        let Value::Name(bone) = bones[index] else { panic!("SeverBone {index} {:?}", bones[index]) };
        match self.vm.call_native("GetBoneCoords", Some(person), &mut [Value::Name(bone)]).unwrap() {
            Some(Value::Struct(fields)) => match fields[0] {
                Value::Vector(at) => at,
                ref other => panic!("{other:?}"),
            },
            other => panic!("GetBoneCoords {other:?}"),
        }
    }

    fn shoot(&mut self, person: ObjectId, damage: i32, at: Vector) {
        self.vm.find_class("BaseFX", "BulletDamage").expect("the bullet's damage");
        let bullet = Value::Object(Some(self.vm.stub("BaseFX.BulletDamage", "Class")));
        let args = [Value::Int(damage), Value::Object(Some(self.pawn)), Value::Vector(at), Value::Vector(Vector::new(0.0, 0.0, 1000.0)), bullet];
        self.vm.event(person, "TakeDamage", args).unwrap();
    }

    fn flag(&self, object: ObjectId, name: &str) -> bool {
        matches!(self.vm.store.get(object, name), Some(Value::Bool(true)))
    }

    fn health(&self, person: ObjectId) -> i32 {
        self.float(person, "Health") as i32
    }
}

fn injured_dude<'a>(loader: &'a p2_package::Loader, dir: &std::path::Path, injuries: &str) -> Dude<'a> {
    let mut dude = Dude::playing(loader, dir);
    dude.frames(10, &[]);
    dude.modern("ModernGraphics", "True");
    dude.modern("ModernInjuries", injuries);
    dude
}

#[test]
fn a_person_left_hurt_by_a_bullet_drips_blood_without_losing_health_only_with_injury_reactions() {
    let Some(dir) = game_dir() else { return };
    let loader = load_suburbs(&dir);
    let bled = |injuries: &str| {
        let mut dude = injured_dude(&loader, &dir, injuries);
        let person = dude.walker();
        dude.hurt_to(person, 0.35);
        let at = dude.vector(person, "Location");
        dude.shoot(person, 1, at.into());
        let hit = dude.health(person);
        let mut drips: Vec<ObjectId> = Vec::new();
        for _ in 0..(6.0 / DT) as usize {
            dude.frames(1, &[]);
            let new: Vec<ObjectId> = dude.vm.actors().filter(|&a| dude.vm.store.is_a(a, "BloodDripSplatMaker") && !drips.contains(&a)).collect();
            drips.extend(new);
        }
        (hit - dude.health(person), drips.len())
    };
    let ((lost_with, drips_with), (lost_without, drips_without)) = (bled("True"), bled("False"));
    assert_eq!((lost_with, lost_without), (0, 0), "bleeding takes no health");
    assert!(drips_with > drips_without, "bleeding drips blood with the box on: {drips_with}, off: {drips_without}");
}

#[test]
fn a_heavy_leg_hit_at_low_health_brings_a_person_down() {
    let Some(dir) = game_dir() else { return };
    let loader = load_suburbs(&dir);
    let mut dude = injured_dude(&loader, &dir, "True");
    let person = dude.walker();
    dude.hurt_to(person, 0.6);
    let knee = dude.joint(person, 5);
    dude.shoot(person, PISTOL_HIT, knee);
    dude.frames(5, &[]);
    assert!(dude.health(person) > 0, "the hit should leave the person alive");
    let controller = object_of(&dude.vm, person, "Controller").expect("a controller");
    let state = dude.vm.store.name(dude.vm.state_name(controller)).to_owned();
    assert!(["PrepDeathCrawl", "PerformBegForLifeOnKnees", "DeathCrawlFromAttacker"].contains(&state.as_str()), "not brought down: controller state {state}");
}

#[test]
fn a_pistol_hit_on_an_armed_cops_arm_knocks_his_weapon_away() {
    let Some(dir) = game_dir() else { return };
    let loader = load_suburbs(&dir);
    let mut dude = injured_dude(&loader, &dir, "True");
    let cop = dude.person("BasePeople", "CopBlue");
    let pistol = dude.vm.find_class("Inventory", "PistolWeapon").expect("the pistol");
    if !dude.flag(cop, "bHasViolentWeapon") {
        let controller = object_of(&dude.vm, cop, "Controller").expect("a controller");
        let _ = dude.vm.event(controller, "SwitchToBestWeapon", Vec::new());
        dude.frames(30, &[]);
    }
    assert!(dude.flag(cop, "bHasViolentWeapon"), "the cop never armed: weapon {:?}", object_of(&dude.vm, cop, "Weapon").map(|w| dude.vm.store.object(w).path.clone()));
    let held = object_of(&dude.vm, cop, "Weapon");
    let elbow = dude.joint(cop, 1);
    dude.shoot(cop, PISTOL_HIT, elbow);
    dude.frames(5, &[]);
    let now = object_of(&dude.vm, cop, "Weapon");
    assert!(now != held || !dude.flag(cop, "bHasViolentWeapon"), "still holding {:?} (pistol class {pistol:?})", held.map(|w| dude.vm.store.object(w).path.clone()));
}

#[test]
fn the_dude_loses_his_grip_in_a_fresh_blood_puddle() {
    let Some(dir) = game_dir() else { return };
    let loader = load_suburbs(&dir);
    let mut dude = injured_dude(&loader, &dir, "True");
    let grip = |dude: &mut Dude| {
        dude.vm.event(dude.pawn, "SetGroundSpeedOn", [Value::Byte(0)]).unwrap();
        dude.float(dude.pawn, "WalkFriction")
    };
    let dry = grip(&mut dude);
    let feet = dude.vector(dude.pawn, "Location");
    let puddle = dude.vm.find_class("FX", "BloodPuddle").expect("the puddle");
    let floor = Vector::new(feet[0], feet[1], feet[2] - dude.float(dude.pawn, "CollisionHeight") + 1.0);
    dude.vm.spawn(puddle, None, [Some(Value::Vector(floor)), Some(Value::Rotator(Rotator::ZERO))]).unwrap().expect("a puddle");
    dude.frames(2, &[]);
    let wet = grip(&mut dude);
    assert!(dry > 4.0 && wet <= 1.0, "grip dry {dry}, in fresh blood {wet}");
}

