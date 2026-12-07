use p2_assets::{FireParams, Spark};

use crate::procedural::sine_table;

const MIN_SPARKS: i32 = 4;
const MAX_SPARKS: i32 = 0x2000;
const FIRST_CHILD_KIND: u8 = 0x1f;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum SparkKind {
    Burn = 0,
    Sparkle = 1,
    Pulse = 2,
    Signal = 3,
    Blaze = 4,
    OzHasSpoken = 5,
    Cone = 6,
    BlazeRight = 7,
    BlazeLeft = 8,
    Cylinder = 9,
    Cylinder3D = 0xa,
    Lissajous = 0xb,
    Jugglers = 0xc,
    Emit = 0xd,
    Fountain = 0xe,
    Flocks = 0xf,
    Eels = 0x10,
    Organic = 0x11,
    WanderOrganic = 0x12,
    RandomCloud = 0x13,
    CustomCloud = 0x14,
    LocalCloud = 0x15,
    Stars = 0x16,
    LineLightning = 0x17,
    RampLightning = 0x18,
    SphereLightning = 0x19,
    Wheel = 0x1a,
    Gametes = 0x1b,
    Sprinkler = 0x1c,
    // A Lissajous painted with no vertical or no horizontal speed.
    LissajousX = 0x1d,
    LissajousY = 0x1e,
    BlazeChild = 0x20,
    EmitChild = 0x21,
    ConeChild = 0x22,
    OrganicChild = 0x23,
    CloudChild = 0x24,
    CustomCloudChild = 0x25,
    EelChild = 0x26,
    WheelChild = 0x27,
    SprinklerChild = 0x28,
    FadeChild = 0x29,
    FountainChild = 0x2a,
    GameteChild = 0x2b,
}

const SAVED_KINDS: [SparkKind; 0x1f] = {
    use SparkKind::*;
    [
        Burn, Sparkle, Pulse, Signal, Blaze, OzHasSpoken, Cone, BlazeRight, BlazeLeft, Cylinder, Cylinder3D, Lissajous, Jugglers, Emit, Fountain, Flocks, Eels,
        Organic, WanderOrganic, RandomCloud, CustomCloud, LocalCloud, Stars, LineLightning, RampLightning, SphereLightning, Wheel, Gametes, Sprinkler,
        LissajousX, LissajousY,
    ]
};

const CHILD_KINDS: [SparkKind; 12] = {
    use SparkKind::*;
    [BlazeChild, EmitChild, ConeChild, OrganicChild, CloudChild, CustomCloudChild, EelChild, WheelChild, SprinklerChild, FadeChild, FountainChild, GameteChild]
};

impl SparkKind {
    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0..=0x1e => Some(SAVED_KINDS[usize::from(byte)]),
            0x20..=0x2b => Some(CHILD_KINDS[usize::from(byte - 0x20)]),
            _ => None,
        }
    }
}

fn render_table(render_heat: u8) -> [u8; 1024] {
    std::array::from_fn(|i| (i as f64 * 0.25 + 1.0 - f64::from(255 - render_heat) * 0.0625).clamp(0.0, 255.0) as u8)
}

fn loaded_sparks(params: &FireParams) -> (Vec<Spark>, usize) {
    let mut sparks = params.sparks.clone();
    let wanted = usize::try_from(params.sparks_limit).ok();
    if let Some(wanted) = wanted
        && wanted > sparks.len()
    {
        sparks.resize(wanted, Spark::default());
    }
    let mut num = usize::try_from(params.num_sparks).unwrap_or(0).min(sparks.len());
    if wanted != Some(sparks.len()) {
        let limit = params.sparks_limit.clamp(MIN_SPARKS, MAX_SPARKS) as usize;
        if sparks.len() <= limit {
            sparks.resize(limit, Spark::default());
        } else {
            let mut scan = num;
            while num > limit {
                let Some(found) = (0..scan).rev().find(|&i| sparks[i].kind >= FIRST_CHILD_KIND) else {
                    break;
                };
                scan = found;
                num -= 1;
                sparks[found] = sparks[num];
            }
            num = num.min(limit);
            sparks.truncate(limit);
        }
    }
    (sparks, num)
}

#[derive(Debug, Clone)]
pub struct FireSim {
    width: usize,
    height: usize,
    u_bits: u32,
    u_mask: usize,
    v_mask: usize,
    heat: Vec<u8>,
    table: [u8; 1024],
    sine: [u8; 256],
    /// Fixed length: the spark limit. Slots past `num` keep old bytes, which children partly overwrite, as retail.
    sparks: Vec<Spark>,
    num: usize,
    rising: bool,
    stars: bool,
    phase: u32,
    // Each picture seeds its own generator; retail seeds one from rand() for all fire pictures.
    random: [u32; 64],
    random_index: usize,
}

impl FireSim {
    pub fn new(params: &FireParams, width: u32, height: u32) -> Option<Self> {
        if !crate::procedural::drawable(width, height) {
            return None;
        }
        let (sparks, num) = loaded_sparks(params);
        let mut seed = 0x9e37_79b9_u32;
        let random = std::array::from_fn(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        });
        let (u, v) = (width as usize, height as usize);
        Some(Self {
            width: u,
            height: v,
            u_bits: width.trailing_zeros(),
            u_mask: u - 1,
            v_mask: v - 1,
            heat: vec![0; u * v],
            table: render_table(params.render_heat),
            sine: sine_table(),
            sparks,
            num,
            rising: params.rising,
            stars: true,
            phase: 0,
            random,
            random_index: 0,
        })
    }

    pub fn indices(&self) -> &[u8] {
        &self.heat
    }

    pub fn step(&mut self) {
        self.redraw_sparks();
        if self.rising {
            self.rise();
        } else {
            self.spread();
        }
        self.post_draw_sparks();
    }

    fn rand(&mut self) -> u8 {
        let value = self.random[(self.random_index + 32) & 63];
        self.random_index = (self.random_index + 1) & 63;
        self.random[self.random_index] ^= value;
        value as u8
    }

    fn sin(&self, angle: u8) -> u8 {
        self.sine[usize::from(angle)]
    }

    fn glow(&self, angle: u8) -> u8 {
        self.sin(angle).saturating_add(0x20)
    }

    fn wave(&self, angle: u8) -> i8 {
        self.sin(angle).wrapping_add(0x80) as i8
    }

    fn swing(&self, angle: u8, radius: u8) -> u8 {
        ((u32::from(self.sin(angle)) * u32::from(radius)) >> 8) as u8
    }

    fn masks(&self) -> (u8, u8) {
        (self.u_mask as u8, self.v_mask as u8)
    }

    // Retail writes unmasked spark positions straight into the picture; a write past its end is skipped.
    fn plot(&mut self, x: usize, y: usize, value: u8) {
        if let Some(texel) = self.heat.get_mut((y << self.u_bits) + x) {
            *texel = value;
        }
    }

    fn plot_at(&mut self, s: Spark, value: u8) {
        self.plot(s.x.into(), s.y.into(), value);
    }

    fn has_room(&self) -> bool {
        self.num < self.sparks.len()
    }

    fn push(&mut self) -> &mut Spark {
        self.num += 1;
        &mut self.sparks[self.num - 1]
    }

    fn scatter(&mut self, s: Spark, spread: impl Fn(u8) -> u8) -> (u8, u8) {
        let (mu, mv) = self.masks();
        let x = spread(self.rand()).wrapping_add(s.x) & mu;
        let y = spread(self.rand()).wrapping_add(s.y) & mv;
        (x, y)
    }

    fn nudge(&mut self, at: u8, speed: i8, mask: u8) -> u8 {
        if (self.rand() & 0x7f) >= speed.unsigned_abs() {
            return at;
        }
        if speed < 0 { at.wrapping_sub(1) & mask } else { at.wrapping_add(1) & mask }
    }

    fn move_xy(&mut self, s: &mut Spark, dx: i8, dy: i8) {
        let (mu, mv) = self.masks();
        s.x = self.nudge(s.x, dx, mu);
        s.y = self.nudge(s.y, dy, mv);
    }

    fn trail(&mut self, value: u8, s: &mut Spark) {
        self.plot_at(*s, value);
        let (dx, dy) = (s.a as i8, s.b as i8);
        self.move_xy(s, dx, dy);
    }

    fn wander(&mut self, s: &mut Spark) {
        let (mu, mv) = self.masks();
        if self.rand() & 0xf == 0xf {
            s.x = (self.rand() & 0xf).wrapping_sub(7).wrapping_add(s.x) & mu;
        }
        if self.rand() & 0xf == 0xf {
            s.y = (self.rand() & 0xf).wrapping_sub(7).wrapping_add(s.y) & mv;
        }
    }

    fn jitter(&mut self, s: &mut Spark) {
        let (mu, mv) = self.masks();
        let (back, ahead) = (self.rand() & 7, self.rand() & 7);
        s.x = s.x.wrapping_sub(back).wrapping_add(ahead) & mu;
        let (back, ahead) = (self.rand() & 7, self.rand() & 7);
        s.y = s.y.wrapping_sub(back).wrapping_add(ahead) & mv;
    }

    fn redraw_sparks(&mut self) {
        self.phase = self.phase.wrapping_add(1);
        let mut i = 0;
        while i < self.num {
            let mut s = self.sparks[i];
            if self.update(&mut s) {
                self.sparks[i] = s;
            } else {
                self.num -= 1;
                self.sparks[i] = self.sparks[self.num];
            }
            i += 1;
        }
    }

    fn update(&mut self, s: &mut Spark) -> bool {
        use SparkKind::*;
        let Some(kind) = SparkKind::from_byte(s.kind) else {
            return true;
        };
        match kind {
            _ if s.kind >= FIRST_CHILD_KIND => return self.fade(kind, s),
            Blaze | OzHasSpoken | Cone | BlazeRight | BlazeLeft | Emit | Fountain | Flocks | Wheel | Sprinkler => self.emit(kind, s),
            Eels | Gametes | Organic | WanderOrganic | RandomCloud | CustomCloud | LocalCloud => self.seed(kind, s),
            LineLightning | RampLightning | SphereLightning => self.strike(kind, s),
            _ => self.draw(kind, s),
        }
        true
    }

    fn draw(&mut self, kind: SparkKind, s: &mut Spark) {
        use SparkKind::*;
        match kind {
            Burn => {
                let value = self.rand();
                self.plot_at(*s, value);
            }
            Sparkle => {
                let (rx, ry) = (self.rand(), self.rand());
                let x = (((usize::from(rx) * usize::from(s.a)) >> 8) + usize::from(s.x)) & self.u_mask;
                let y = (((usize::from(ry) * usize::from(s.b)) >> 8) + usize::from(s.y)) & self.v_mask;
                self.plot(x, y, s.heat);
            }
            Pulse => {
                self.plot_at(*s, s.heat);
                s.heat = s.heat.wrapping_add(s.d);
            }
            Signal => {
                if s.c < s.heat {
                    self.plot_at(*s, s.heat);
                }
                s.heat = s.d.wrapping_add(s.heat);
                if s.heat < s.d {
                    s.heat = self.rand();
                }
            }
            Cylinder | Cylinder3D => {
                let front = s.a.wrapping_add(0x40);
                if kind == Cylinder || front < 0x80 {
                    let value = self.sin(front).saturating_add(s.heat);
                    let x = usize::from(self.swing(s.a, s.b).wrapping_add(s.x)) & self.u_mask;
                    self.plot(x, s.y.into(), value);
                }
                s.a = s.a.wrapping_add(s.d);
            }
            Lissajous => {
                let x = usize::from(self.swing(s.a, s.heat).wrapping_add(s.x)) & self.u_mask;
                let y = usize::from(self.swing(s.b, s.heat).wrapping_add(s.y)) & self.v_mask;
                let value = self.glow(s.a.wrapping_add(0x40));
                self.plot(x, y, value);
                s.a = s.a.wrapping_add(s.c);
                s.b = s.b.wrapping_add(s.d);
            }
            LissajousX => {
                let x = usize::from(self.swing(s.a, s.heat).wrapping_add(s.x)) & self.u_mask;
                let value = self.glow(s.a.wrapping_add(0x40));
                self.plot(x, s.y.into(), value);
                s.a = s.a.wrapping_add(s.c);
            }
            LissajousY => {
                let y = usize::from(self.swing(s.b, s.heat).wrapping_add(s.y)) & self.v_mask;
                let value = self.glow(s.b.wrapping_add(0x40));
                self.plot(s.x.into(), y, value);
                s.b = s.b.wrapping_add(s.d);
            }
            Jugglers => {
                let value = self.sin(s.a.wrapping_add(0x40)).saturating_add(s.heat);
                let y = usize::from(self.swing(s.a, s.b).wrapping_add(s.y)) & self.v_mask;
                self.plot(s.x.into(), y, value);
                s.a = s.a.wrapping_add(s.d);
            }
            Stars => self.plot_at(*s, s.b),
            _ => {}
        }
    }

    fn emit(&mut self, kind: SparkKind, s: &mut Spark) {
        use SparkKind::*;
        match kind {
            Blaze => {
                if self.has_room() && self.rand() < 0x80 {
                    let (a, b) = (self.rand(), self.rand());
                    *self.push() = Spark { kind: BlazeChild as u8, a, b, ..*s };
                }
            }
            OzHasSpoken => {
                if self.has_room() && self.rand() < 0x80 {
                    let a = (self.rand() & 0x7f).wrapping_sub(0x3f);
                    let child = self.push();
                    *child = Spark { kind: EmitChild as u8, a, b: 0x81, c: child.c, d: 2, ..*s };
                }
            }
            Cone => {
                if self.has_room() && self.rand() < 0x40 {
                    let a = (self.rand() & 0x7f).wrapping_sub(0x3f);
                    let child = self.push();
                    *child = Spark { kind: ConeChild as u8, a, b: 0, c: 0x32, d: child.d, ..*s };
                }
            }
            BlazeRight | BlazeLeft => {
                if self.has_room() && self.rand() < 0x40 {
                    let a = (self.rand() & 0x3f).wrapping_add(if kind == BlazeRight { 0x3f } else { 0x80 });
                    let child = self.push();
                    *child = Spark { kind: ConeChild as u8, a, b: 0xe3, d: child.d, ..*s };
                }
            }
            Emit | Fountain => {
                if self.has_room() && self.rand() < 0x40 {
                    let child_kind = if kind == Emit { EmitChild } else { FountainChild };
                    let child = self.push();
                    *child = Spark { kind: child_kind as u8, c: child.c, ..*s };
                }
            }
            Flocks => {
                if self.has_room() {
                    let (x, y) = self.scatter(*s, |r| r & 0x1f);
                    *self.push() = Spark { kind: WheelChild as u8, heat: s.heat, x, y, a: 0, b: s.a, c: s.b, d: s.d };
                    s.a = s.a.wrapping_add(s.c);
                }
                self.jitter(s);
            }
            Wheel => {
                if self.has_room() {
                    *self.push() = Spark { kind: WheelChild as u8, a: 0, b: s.a, c: s.b, ..*s };
                }
                s.a = s.a.wrapping_add(s.c);
            }
            Sprinkler => {
                if self.has_room() {
                    *self.push() = Spark { kind: SprinklerChild as u8, d: 2, ..*s };
                }
                s.a = s.a.wrapping_add(s.d);
            }
            _ => {}
        }
    }

    fn seed(&mut self, kind: SparkKind, s: &mut Spark) {
        use SparkKind::*;
        let near = |r: u8| r & 0x1f;
        let range = s.c;
        let within = |r: u8| ((u32::from(r) * u32::from(range)) >> 8) as u8;
        match kind {
            Eels | Gametes => {
                if self.rand() < 0x14 && self.has_room() {
                    let (x, y) = self.scatter(*s, near);
                    let (a, second) = (self.rand(), self.rand());
                    let child = self.push();
                    *child = if kind == Eels {
                        Spark { kind: EelChild as u8, x, y, a, b: second, d: child.d, ..*s }
                    } else {
                        Spark { kind: GameteChild as u8, x, y, a, b: child.b, d: second, ..*s }
                    };
                }
                self.wander(s);
            }
            Organic => {
                if self.has_room() && self.rand() < 0x80 {
                    let (x, y) = self.scatter(*s, within);
                    let a = self.rand().wrapping_sub(0x7f);
                    let child = self.push();
                    *child = Spark { kind: OrganicChild as u8, x, y, a, b: 0x81, c: 0xff, ..*child };
                }
            }
            WanderOrganic | RandomCloud => {
                if self.has_room() {
                    let (x, y) = self.scatter(*s, near);
                    let r = self.rand();
                    let (child_kind, a, c) =
                        if kind == WanderOrganic { (OrganicChild, r.wrapping_sub(0x7f), 0xff) } else { (CloudChild, (r & 0x1f).wrapping_sub(0xf), 0) };
                    let child = self.push();
                    *child = Spark { kind: child_kind as u8, x, y, a, b: 0x81, c, ..*child };
                }
                self.wander(s);
            }
            CustomCloud | LocalCloud => {
                if self.has_room() {
                    let (x, y) = if kind == CustomCloud { self.scatter(*s, near) } else { self.scatter(*s, within) };
                    let child = self.push();
                    *child = Spark { kind: CustomCloudChild as u8, x, y, a: s.a, b: s.b, c: s.d, ..*child };
                }
                if kind == CustomCloud {
                    self.jitter(s);
                }
            }
            _ => {}
        }
    }

    fn strike(&mut self, kind: SparkKind, s: &mut Spark) {
        if kind == SparkKind::SphereLightning {
            if self.rand() >= s.d {
                let r = self.rand();
                let (sx, sy) = (self.sin(r), self.sin(r.wrapping_add(0x40)));
                let size = i32::from(s.c);
                let reach = |sine: u8| {
                    let v = ((i32::from(sine) * size) >> 8) - size / 2;
                    if v < 1 { (v as u8).wrapping_neg() | 1 } else { v as u8 & 0xfe }
                };
                self.flash([s.x, s.y, reach(sx), reach(sy)], s.heat, s.heat >> 2);
            }
        } else if s.heat != 0 {
            if s.c == 0 {
                if self.rand() >= s.d {
                    s.c = self.rand().wrapping_add(1) & 5;
                }
            } else {
                s.c -= 1;
                let end = if kind == SparkKind::LineLightning { s.heat } else { s.heat >> 3 };
                self.flash([s.x, s.y, s.a, s.b], s.heat, end);
            }
        }
    }

    fn fade(&mut self, kind: SparkKind, s: &mut Spark) -> bool {
        use SparkKind::*;
        let (mu, mv) = self.masks();
        match kind {
            BlazeChild => {
                s.heat = s.heat.wrapping_sub(5);
                if s.heat >= 0xfb {
                    return false;
                }
                self.trail(s.heat, s);
            }
            EmitChild => {
                s.heat = s.heat.wrapping_sub(s.d);
                if s.heat <= s.d {
                    return false;
                }
                self.trail(s.heat, s);
            }
            ConeChild => {
                s.c = s.c.wrapping_sub(1);
                if s.c == 0 {
                    return false;
                }
                self.trail(s.heat, s);
                if (s.b as i8) < 0x7a {
                    s.b = s.b.wrapping_add(3);
                }
            }
            OrganicChild | CloudChild => {
                s.c = if kind == OrganicChild { s.c.wrapping_sub(3) } else { s.c.wrapping_add(4) };
                if (kind == OrganicChild && s.c < 0xbf) || (kind == CloudChild && s.c >= 0xfa) {
                    return false;
                }
                self.plot_at(*s, s.c);
                s.x = self.nudge(s.x, s.a as i8, mu);
                s.y = s.y.wrapping_sub(2) & mv;
            }
            CustomCloudChild => {
                s.c = s.c.wrapping_add(4);
                if s.c >= 0xfa {
                    return false;
                }
                self.trail(s.c, s);
            }
            FadeChild => {
                s.heat = s.heat.wrapping_sub(s.c);
                if s.heat >= 0xfa {
                    return false;
                }
                self.trail(s.heat, s);
            }
            FountainChild => {
                s.heat = s.heat.wrapping_sub(s.d);
                if s.heat < 0x33 {
                    return false;
                }
                self.trail(s.heat, s);
                if self.phase & 1 != 0 && (s.b as i8) < 0x7c {
                    s.b = s.b.wrapping_add(3);
                }
            }
            _ => {
                s.c = s.c.wrapping_sub(1);
                if s.c == 0xff {
                    return false;
                }
                self.plot_at(*s, s.heat);
                let (dx, dy) = match kind {
                    WheelChild => {
                        let turn = (self.wave(s.b.wrapping_add(0x40)), self.wave(s.b));
                        [s.a, s.b] = u16::from_le_bytes([s.a, s.b]).wrapping_add(u16::from(s.d) * 0x10).to_le_bytes();
                        turn
                    }
                    SprinklerChild => {
                        let dx = self.wave(s.a.wrapping_add(0x40));
                        s.a = s.a.wrapping_add(s.d);
                        (dx, s.b as i8)
                    }
                    GameteChild => {
                        s.a = s.a.wrapping_add(7);
                        let swing = s.a & 0x7f;
                        let angle = s.d.wrapping_add(if swing > 0x3f { 0x7f - swing } else { swing });
                        (self.sin(angle).wrapping_sub(0x7f) as i8, self.sin(angle.wrapping_add(0x40)).wrapping_sub(0x7f) as i8)
                    }
                    _ => (s.a as i8, s.b as i8),
                };
                self.move_xy(s, dx, dy);
            }
        }
        true
    }

    /// Bit 0 of each of `dx` and `dy` is its sign.
    fn flash(&mut self, [mut x, mut y, mut dx, mut dy]: [u8; 4], from: u8, to: u8) {
        let (mut start, mut end) = (from, to);
        let (ax, ay) = (u32::from(dx), u32::from(dy));
        if (dy & 1 != 0 && 2 * ay >= ax) || (dx & 1 != 0 && ax > 2 * ay) {
            let signed = |v: u8| if v & 1 != 0 { v.wrapping_neg() } else { v };
            x = x.wrapping_add(signed(dx));
            y = y.wrapping_add(signed(dy));
            (dx, dy) = (dx ^ 1, dy ^ 1);
            (start, end) = (to, from);
        }
        let steps = dx.max(dy) | 1;
        let jitter: Vec<u8> = (0..steps).map(|_| self.rand()).collect();
        let total: i32 = jitter.iter().map(|&r| i32::from(r)).sum();
        let n = i32::from(steps);
        let heat_step = ((i32::from(end) - i32::from(start)) * 0x80_0000) / n;
        let mut heat = i32::from(start) << 23;
        let signed = |v: u8| if v & 1 == 0 { i32::from(v) } else { -i32::from(v) };
        let unit = |v: u8| if v & 1 == 0 { 1u8 } else { 0xff };
        if dx < dy {
            let slope = (signed(dx) * 0x40 - total) / n;
            let mut along = i32::from(x) << 6;
            for &r in jitter.iter().take(usize::from(dy)) {
                heat += heat_step;
                along = along.wrapping_add(i32::from(r) + slope);
                self.plot((along >> 6) as usize & self.u_mask, usize::from(y) & self.v_mask, (heat >> 23) as u8);
                y = y.wrapping_add(unit(dy));
            }
        } else {
            let slope = (signed(dy) * 0x40 - total) / n;
            let mut along = i32::from(y) << 6;
            for &r in jitter.iter().take(usize::from(dx)) {
                heat += heat_step;
                along = along.wrapping_add(i32::from(r) + slope);
                self.plot(usize::from(x) & self.u_mask, (along >> 6) as usize & self.v_mask, (heat >> 23) as u8);
                x = x.wrapping_add(unit(dx));
            }
        }
    }

    fn spread(&mut self) {
        let (w, h, mask) = (self.width, self.height, self.u_mask);
        let first = self.heat[..w].to_vec();
        for y in 0..h {
            let row = y * w;
            for (x, &wrapped) in first.iter().enumerate() {
                let below = if y + 1 < h { self.heat[row + w + x] } else { wrapped };
                let sum = usize::from(self.heat[row + x])
                    + usize::from(self.heat[row + ((x + 1) & mask)])
                    + usize::from(below)
                    + usize::from(self.heat[row + ((x + w - 1) & mask)]);
                self.heat[row + x] = self.table[sum];
            }
        }
    }

    fn rise(&mut self) {
        let (w, h, mask) = (self.width, self.height, self.u_mask);
        for y in 0..h {
            let (next, after) = (((y + 1) % h) * w, ((y + 2) % h) * w);
            for x in 0..w {
                let sum = usize::from(self.heat[next + ((x + w - 1) & mask)])
                    + usize::from(self.heat[next + x])
                    + usize::from(self.heat[next + ((x + 1) & mask)])
                    + usize::from(self.heat[after + x]);
                self.heat[y * w + x] = self.table[sum];
            }
        }
    }

    fn post_draw_sparks(&mut self) {
        if !self.stars {
            return;
        }
        let mut found = false;
        for i in 0..self.num {
            let s = self.sparks[i];
            if s.kind != SparkKind::Stars as u8 {
                continue;
            }
            found = true;
            let index = (usize::from(s.y) << self.u_bits) + usize::from(s.x);
            let Some(&value) = self.heat.get(index) else {
                continue;
            };
            self.sparks[i].b = value;
            if value < 0x26 {
                self.heat[index] = s.a;
            }
        }
        self.stars = found;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(render_heat: u8, rising: bool, sparks: Vec<Spark>) -> FireParams {
        FireParams { render_heat, rising, sparks_limit: 64, num_sparks: sparks.len() as i32, sparks }
    }

    fn at(sim: &FireSim, x: usize, y: usize) -> u8 {
        sim.indices()[y * sim.width + x]
    }

    #[test]
    fn render_table_follows_render_heat() {
        let hot = render_table(255);
        assert_eq!([hot[0], hot[4], hot[1020]], [1, 2, 255]);
        let cold = render_table(0);
        assert_eq!([cold[0], cold[1020]], [0, 240]);
        assert_eq!(render_table(239)[255], 63);
    }

    #[test]
    fn a_cold_fire_without_sparks_stays_black() {
        for rising in [false, true] {
            let mut sim = FireSim::new(&params(200, rising, Vec::new()), 16, 16).unwrap();
            for _ in 0..8 {
                sim.step();
            }
            assert!(sim.indices().iter().all(|&t| t == 0));
        }
    }

    #[test]
    fn rising_heat_climbs_two_rows_a_step_and_still_heat_spreads_in_place() {
        let pulse = Spark { kind: SparkKind::Pulse as u8, heat: 255, x: 8, y: 8, ..Spark::default() };
        let mut still = FireSim::new(&params(239, false, vec![pulse]), 16, 16).unwrap();
        still.step();
        assert_eq!([at(&still, 8, 7), at(&still, 8, 8), at(&still, 8, 6)], [63, 79, 0]);
        let mut rising = FireSim::new(&params(239, true, vec![pulse]), 16, 16).unwrap();
        rising.step();
        assert_eq!([at(&rising, 8, 6), at(&rising, 8, 7), at(&rising, 8, 8)], [63, 63, 0]);
        assert!((9..16).all(|y| (0..16).all(|x| at(&rising, x, y) == 0)));
    }

    #[test]
    fn children_stay_within_the_spark_limit() {
        let blaze = Spark { kind: SparkKind::Blaze as u8, heat: 200, x: 4, y: 12, c: 0, d: 0, ..Spark::default() };
        let mut sim = FireSim::new(&FireParams { sparks_limit: 8, ..params(239, true, vec![blaze]) }, 16, 16).unwrap();
        for _ in 0..64 {
            sim.step();
            assert!(sim.num <= sim.sparks.len());
        }
        assert_eq!(sim.sparks.len(), 8);
        assert!(sim.num > 1);
    }

    #[test]
    fn sphere_lightning_draws() {
        let ball = Spark { kind: SparkKind::SphereLightning as u8, heat: 200, x: 16, y: 16, c: 40, d: 0, ..Spark::default() };
        let mut sim = FireSim::new(&params(239, false, vec![ball]), 32, 32).unwrap();
        for _ in 0..4 {
            sim.step();
        }
        assert!(sim.indices().iter().any(|&t| t != 0));
    }

    #[test]
    fn a_small_spark_limit_is_raised_to_four() {
        let sim = FireSim::new(&FireParams { sparks_limit: 1, ..params(0, false, vec![Spark::default(); 2]) }, 8, 8).unwrap();
        assert_eq!((sim.sparks.len(), sim.num), (4, 2));
    }

    #[test]
    fn small_or_uneven_sizes_never_draw() {
        let p = params(0, false, Vec::new());
        assert!(FireSim::new(&p, 4, 16).is_none());
        assert!(FireSim::new(&p, 16, 12).is_none());
        assert!(FireSim::new(&p, 8, 8).is_some());
    }
}
