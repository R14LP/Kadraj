//! Turns detections into camera angles. All positions are ONVIF pan and tilt units, so a moving
//! camera does not disturb the estimate of where the person is and how fast they walk.
use super::*;
/// Picture widths and heights per pan and tilt unit, measured on a Tapo C211.
const GAIN: Point = (1.9, 0.75);
/// Time from the real scene to a decoded picture.
pub const VIDEO_LAG: Duration = Duration::from_millis(130);
/// A motor speed command shows its effect after about this long.
const MOTOR_LAG: f32 = 0.09;
/// Below this speed the person counts as standing still.
const STILL: f32 = 0.035;
/// The largest vertical distance from the center, in picture heights, that starts no turn.
const TILT_START: f32 = 0.24;
/// How far the search goes past the place where the person was last seen.
const SWEEP: f32 = 0.9;
/// Speeds of a position move in units per second, measured on a Tapo C211 (used by arrow steering).
pub const PACE: Point = (0.22, 0.7);
/// Command values and the speeds they give in units per second, measured on a Tapo C211.
/// Slow resonance gears (0.3 pan, 0.3/0.4 tilt) are omitted so neither motor whines.
const PAN: [(f32, f32); 4] = [
    (0., 0.),
    (0.4, 0.113),
    (0.5, 0.18),
    (0.75, 0.235),
];
const TILT: [(f32, f32); 2] = [(0., 0.), (0.75, 0.68)];
/// Where the person is now, how fast they move, and which axes should turn.
#[derive(Clone, Copy, Debug)]
pub struct Aim {
    pub at: Point,
    pub speed: Point,
    pub active: [bool; 2],
    /// While searching, a slower turn gives sharper pictures.
    pub search: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    Keep,
    Move(Point),
    Stop,
}
/// Turns an aim into smooth proportional motor speeds with soft acceleration and deceleration,
/// matching the person's walking pace continuously instead of stepping and stopping.
#[derive(Debug, Default)]
pub struct Drive {
    axis: usize,
    gear: usize,
    back: bool,
    pace: f32,
    sent: Option<Instant>,
    shifted: Option<Instant>,
    last: Option<Instant>,
}
impl Drive {
    fn table(axis: usize) -> &'static [(f32, f32)] {
        if axis == 0 {
            &PAN
        } else {
            &TILT
        }
    }
    /// The speed the motor has now, in ONVIF position units per second.
    pub fn speed(&self) -> Point {
        let v = Self::table(self.axis)[self.gear].1 * if self.back { -1. } else { 1. };
        if self.axis == 0 {
            (v, 0.)
        } else {
            (0., v)
        }
    }
    /// `pose` is the last reported angle and `since` its age in seconds.
    pub fn step(&mut self, now: Instant, pose: Point, since: f32, aim: Option<Aim>) -> Order {
        let dt = self.last.map_or(0.02, |t| age(now, t)).min(0.2);
        self.last = Some(now);
        let own = self.speed();
        let ahead = since.min(0.35) + MOTOR_LAG;
        let mut want = [0f32; 2];
        let mut miss = [0f32; 2];
        if let Some(a) = aim {
            let at = [a.at.0, a.at.1];
            let v = [a.speed.0, a.speed.1];
            let here = [pose.0 + own.0 * ahead, pose.1 + own.1 * ahead];
            // Tilt units cover less of the picture, so they get a wider rest zone and brake.
            let (rest, brake) = ([0.018, 0.05], [0.13, 0.65]);
            let top = [if a.search { 0.18 } else { 0.235 }, 0.68];
            for i in 0..2 {
                if a.active[i] {
                    let e = at[i].clamp(-1., 1.) + v[i] * MOTOR_LAG - here[i];
                    miss[i] = e;
                    // The speed from which the camera can still brake softly before the target.
                    let free = if v[i] == 0. { rest[i] } else { 0.028 };
                    let glide = (2. * brake[i] * (e.abs() - free).max(0.)).sqrt();
                    want[i] = (v[i] + glide * e.signum()).clamp(-top[i], top[i]);
                }
            }
        }
        // The camera turns smoothly along one axis at a time in continuous velocity mode.
        let far = [miss[0].abs() * GAIN.0, miss[1].abs() * GAIN.1];
        let other = 1 - self.axis;
        let idle = self.gear == 0 && want[self.axis].abs() < Self::table(self.axis)[1].1 * 0.65;
        // Changing the axis first slows the current one down, and only for a clear reason.
        let swap = want[other] != 0. && (idle || far[other] > far[self.axis] * 1.6 + 0.16);
        if swap && self.gear == 0 {
            self.axis = other;
            self.pace = 0.;
        }
        let goal = if swap && self.axis != other {
            0.
        } else {
            want[self.axis]
        };
        let scale = if self.axis == 0 { 1. } else { 2.2 };
        // Gentle near the center, quicker when the person is about to leave the picture.
        let edge = ((far[self.axis] - 0.10) / 0.25).clamp(0., 1.);
        let rate = if goal.abs() > self.pace.abs() && goal * self.pace >= 0. {
            0.22 + 0.40 * edge
        } else {
            0.55
        } * scale;
        self.pace += (goal - self.pace).clamp(-rate * dt, rate * dt);
        let table = Self::table(self.axis);
        let off = |g: usize| (table[g].1 - self.pace.abs()).abs();
        let turned = self.gear != 0 && self.pace * if self.back { -1. } else { 1. } < 0.;
        let mut gear = self.gear;
        if turned {
            gear = 0;
        } else {
            for g in 0..table.len() {
                // Wider margin avoids pitch-shifting back and forth between adjacent gears.
                if off(g) + 0.022 * scale < off(gear) {
                    gear = g;
                }
            }
            // One speed step at a time, each held steadily so the motor sounds calm.
            gear = gear.clamp(self.gear.saturating_sub(1), self.gear + 1);
            let hold = if gear < self.gear {
                0.16
            } else {
                0.42 - 0.22 * edge
            };
            if self.gear != 0 && self.shifted.is_some_and(|t| age(now, t) < hold) {
                gear = self.gear;
            }
        }
        if goal == 0. && self.pace.abs() < table[1].1 * 0.65 {
            gear = 0;
        }
        let new = gear != self.gear;
        if new {
            self.shifted = Some(now);
        }
        if new && self.gear == 0 {
            self.back = self.pace < 0.;
        }
        self.gear = gear;
        if gear == 0 {
            return if new {
                self.sent = None;
                Order::Stop
            } else {
                Order::Keep
            };
        }
        // Renew well before the 2-second ONVIF timeout to minimize mid-turn command hiccups.
        if new || self.sent.is_none_or(|t| age(now, t) > 1.25) {
            self.sent = Some(now);
            // Positions grow to the left and up, velocities to the right and up.
            let c = table[gear].0 * if self.back { -1. } else { 1. };
            return Order::Move(if self.axis == 0 { (-c, 0.) } else { (0., c) });
        }
        Order::Keep
    }
}
/// Completes the angle reports. The camera sometimes gives none for half a second while it
/// turns. An old angle would put the person in a wrong place and turn the camera back, so the
/// gap is filled from the motor's current commanded speed.
#[derive(Debug, Default)]
pub struct Guide {
    speed: Point,
    real: Option<Instant>,
}
impl Guide {
    pub fn report(&mut self, list: &mut VecDeque<(Instant, Point)>, t: Instant, p: Point) {
        if self.real.is_some_and(|r| r >= t) {
            return;
        }
        // The report replaces everything that was only calculated since then.
        while list.back().is_some_and(|l| l.0 >= t) {
            list.pop_back();
        }
        list.push_back((t, p));
        self.real = Some(t);
        while list.len() > 80 {
            list.pop_front();
        }
    }
    pub fn fill(&self, list: &mut VecDeque<(Instant, Point)>, now: Instant) {
        let Some(&(t, p)) = list.back() else { return };
        let wait = if self.real == Some(t) { 0.08 } else { 0.03 };
        if age(now, t) < wait {
            return;
        }
        let dt = age(now, t).min(0.25);
        let next = (
            (p.0 + self.speed.0 * dt).clamp(-1., 1.),
            (p.1 + self.speed.1 * dt).clamp(-1., 1.),
        );
        list.push_back((now, next));
    }
    pub fn velocity(&mut self, speed: Point) {
        self.speed = speed;
    }
    #[cfg(test)]
    pub fn age_real(&self, now: Instant) -> f32 {
        self.real.map_or(0., |r| age(now, r))
    }
}
/// The camera angle at which a picture point would be in the center, and back.
fn place(p: Point, pose: Point, flip: (bool, bool)) -> Point {
    let k = signs(flip);
    (
        pose.0 + (p.0 - 0.5) / GAIN.0 * k.0,
        pose.1 + (0.5 - p.1) / GAIN.1 * k.1,
    )
}
fn picture(w: Point, pose: Point, flip: (bool, bool)) -> Point {
    let k = signs(flip);
    (
        0.5 + (w.0 - pose.0) * k.0 * GAIN.0,
        0.5 - (w.1 - pose.1) * k.1 * GAIN.1,
    )
}
/// How fast the scene can move in the picture around a moment, from the reported angles, in
/// picture sizes per second: lowest, highest and average. The reports are late and uneven, so
/// this is only a range.
pub fn drift(list: &VecDeque<(Instant, Point)>, t: Instant, flip: (bool, bool)) -> Option<[Point; 3]> {
    let k = signs(flip);
    let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    let (mut sum, mut n) = ((0., 0.), 0.);
    let first = list.front()?.0;
    for back in [350, 250, 150, 50] {
        let Some(from) = t.checked_sub(ms(back)).filter(|f| *f >= first) else {
            continue;
        };
        let (a, b) = (pose_at(list, from)?, pose_at(list, from + ms(200))?);
        // The picture moves against the camera.
        let v = (
            (a.0 - b.0) / 0.2 * k.0 * GAIN.0,
            (b.1 - a.1) / 0.2 * k.1 * GAIN.1,
        );
        lo = (lo.0.min(v.0), lo.1.min(v.1));
        hi = (hi.0.max(v.0), hi.1.max(v.1));
        sum = (sum.0 + v.0, sum.1 + v.1);
        n += 1.;
    }
    (n > 0.).then(|| [lo, hi, (sum.0 / n, sum.1 / n)])
}
/// Keeps the zoomed part of the picture on the person while the camera turns below it. All
/// positions are kept relative to the scene: when the scene moves by some pixels from one frame
/// to the next, the visible part moves with exactly that frame.
#[derive(Default)]
pub struct Crop {
    small: Option<motion::Small>,
    guess: Point,
    /// How far the scene has moved in the picture so far, for each recent frame.
    moved: Point,
    log: VecDeque<(Instant, Point)>,
    at: Option<Point>,
    /// Critically-damped gimbal velocity in scene-relative picture units per second.
    vel: Point,
    person: Option<(Instant, Point)>,
}
impl Crop {
    /// A new frame that arrived at `t`. `range` is the possible speed of the scene.
    pub fn frame(&mut self, now: motion::Small, t: Instant, range: Option<[Point; 3]>) {
        let dt = self.log.back().map_or(0., |l| age(t, l.0)).min(0.3);
        let fast = |v: f32| v.abs() > 0.02;
        let still = range.is_some_and(|r| !r.iter().any(|v| fast(v.0) || fast(v.1)));
        let mean = range.map_or((0., 0.), |[_, _, m]| (m.0 * dt, m.1 * dt));
        let step = if still {
            (0., 0.)
        } else {
            let seen = self.small.as_ref().and_then(|p| p.shift(&now, self.guess));
            // A dark wall or a person right in front of the camera can fool the comparison.
            let fits = |v: f32, a: f32, b: f32| v > a * dt - 0.01 && v < b * dt + 0.01;
            seen.filter(|s| {
                range.is_none_or(|[a, b, _]| fits(s.0, a.0, b.0) && fits(s.1, a.1, b.1))
            })
            .unwrap_or(mean)
        };
        self.guess = step;
        self.moved = (self.moved.0 + step.0, self.moved.1 + step.1);
        self.small = Some(now);
        self.log.push_back((t, self.moved));
        while self.log.len() > 60 {
            self.log.pop_front();
        }
    }
    /// The center of the visible part. `sight` is the last detection, `walk` the speed of the
    /// person in picture widths per second, `dt` seconds since last frame, `rate` gimbal spring stiffness.
    pub fn step(
        &mut self,
        center: Point,
        sight: Option<(Instant, Point)>,
        walk: f32,
        zoom: f32,
        dt: f32,
        rate: f32,
    ) -> Point {
        let m = self.moved;
        let now = self.log.back().map(|l| l.0);
        if let Some((t, p)) = sight.filter(|s| self.person.is_none_or(|o| o.0 != s.0)) {
            let then = self.log.iter().rev().find(|l| l.0 <= t).map_or(m, |l| l.1);
            self.person = Some((t, (p.0 - then.0, p.1 - then.1)));
        }
        let at = self.at.get_or_insert((center.0 - m.0, center.1 - m.1));
        let gone = |t: Instant| now.map_or(0., |n| age(n, t));
        let to = match self.person {
            Some((t, p)) if gone(t) < 1.5 => (p.0 + walk * gone(t).min(0.45), p.1),
            // While searching, the center of the camera is the best place to look.
            _ => (0.5 - m.0, 0.5 - m.1),
        };
        // Critically-damped 2nd-order gimbal spring: smooth C1 acceleration and zero overshoot.
        let soft = |d: f32, gap: f32| d - d.clamp(-gap, gap);
        let dt = dt.clamp(0.001, 0.08);
        let decay = (-rate * dt).exp();
        let glide = |pos: &mut f32, vel: &mut f32, err: f32| {
            let d = -err;
            let q = *vel + rate * d;
            *pos = (*pos + err) + (d + q * dt) * decay;
            *vel = (*vel - rate * q * dt) * decay;
        };
        let (ex, ey) = (soft(to.0 - at.0, 0.018 / zoom), soft(to.1 - at.1, 0.022 / zoom));
        glide(&mut at.0, &mut self.vel.0, ex);
        glide(&mut at.1, &mut self.vel.1, ey);
        (at.0 + m.0, at.1 + m.1)
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}
/// A speed in pan units as a speed in the picture.
pub fn across(v: f32, flip: (bool, bool)) -> f32 {
    v * signs(flip).0 * GAIN.0
}
#[derive(Debug, Default)]
pub struct Follow {
    place: Option<Point>,
    speed: Point,
    seen: Option<Instant>,
    edge: f32,
    /// The usual tilt of the person, averaged over many pictures.
    level: f32,
    moving: [bool; 2],
    calm: [u8; 2],
    search: Option<(Instant, f32)>,
    born: Option<Instant>,
}
fn signs(flip: (bool, bool)) -> Point {
    // Pan grows to the left on this camera, tilt grows upward.
    (if flip.0 { 1. } else { -1. }, if flip.1 { -1. } else { 1. })
}
fn age(now: Instant, t: Instant) -> f32 {
    now.saturating_duration_since(t).as_secs_f32()
}
/// The camera angle at a past moment, from the recorded reports.
pub fn pose_at(list: &VecDeque<(Instant, Point)>, t: Instant) -> Option<Point> {
    let i = list.iter().position(|p| p.0 >= t);
    match i {
        None => list.back().map(|p| p.1),
        Some(0) => list.front().map(|p| p.1),
        Some(i) => {
            let (a, b) = (list[i - 1], list[i]);
            let k = age(t, a.0) / age(b.0, a.0).max(0.001);
            Some((
                a.1 .0 + (b.1 .0 - a.1 .0) * k,
                a.1 .1 + (b.1 .1 - a.1 .1) * k,
            ))
        }
    }
}
impl Follow {
    /// Where the person should appear in a picture taken at `t` from `pose`.
    pub fn expect(&self, t: Instant, pose: Point, flip: (bool, bool)) -> Option<Point> {
        let (w, seen) = (self.place?, self.seen?);
        let dt = age(t, seen);
        if dt > 1.5 {
            return None;
        }
        let at = picture((w.0 + self.speed.0 * dt, w.1), pose, flip);
        Some((at.0.clamp(0., 1.), at.1.clamp(0., 1.)))
    }
    /// Takes a detection in picture coordinates from a picture taken at `t` with the camera at `pose`.
    pub fn saw(&mut self, t: Instant, at: Point, pose: Point, flip: (bool, bool)) {
        let k = signs(flip);
        let z = place(at, pose, flip);
        // Which way the person would leave the picture, in pan direction.
        self.edge = if (0.2..=0.8).contains(&at.0) {
            0.
        } else {
            (at.0 - 0.5).signum() * k.0
        };
        let dt = self.seen.map_or(9., |s| age(t, s));
        let known = self.place.filter(|_| dt < 1.5);
        let Some(w) = known else {
            if self.place.is_none() {
                self.level = z.1;
            }
            self.place = Some(z);
            self.speed = (0., 0.);
            self.seen = Some(t);
            self.search = None;
            self.moving = [true; 2];
            return;
        };
        let dt = dt.max(0.02);
        let track = |w: f32, v: &mut f32, z: f32, limit: f32| {
            let guess = w + *v * dt;
            let r = z - guess;
            if r.abs() > limit {
                *v = 0.;
                return z;
            }
            *v = (*v + (0.22 * r / dt).clamp(-0.1, 0.1)).clamp(-0.45, 0.45);
            guess + 0.6 * r
        };
        self.level += (z.1 - self.level) * 0.01;
        let mut v = self.speed;
        self.place = Some((
            track(w.0, &mut v.0, z.0, 0.3),
            track(w.1, &mut v.1, z.1, 0.6),
        ));
        self.speed = v;
        self.seen = Some(t);
        self.search = None;
    }
    /// Where the person is now and whether the camera should turn. `rest` is the waiting
    /// position and the seconds without a person after which the camera goes there.
    pub fn aim(
        &mut self,
        now: Instant,
        pose: Point,
        threshold: f32,
        rest: Option<(Point, f32)>,
    ) -> Option<Aim> {
        let lost = self.seen.unwrap_or(*self.born.get_or_insert(now));
        if let Some((at, _)) = rest.filter(|r| age(now, lost) > r.1) {
            return Some(Aim {
                at,
                speed: (0., 0.),
                active: [true; 2],
                search: true,
            });
        }
        let (w, seen) = (self.place?, self.seen?);
        let gone = age(now, seen);
        if gone > 0.8 {
            return Some(self.look_for(now, w));
        }
        let v = if self.speed.0.abs() < STILL {
            0.
        } else {
            self.speed.0
        };
        let at = (w.0 + v * gone, w.1);
        // Tilt starts later than pan, but always well before the person leaves the picture.
        let limits = [
            threshold / GAIN.0,
            (threshold.max(0.12) * 1.5).min(TILT_START) / GAIN.1,
        ];
        let done = [0.02, 0.045];
        let err = [at.0 - pose.0, at.1 - pose.1];
        // Rest only after several pictures agree and the person has stopped walking, so the
        // proportional motor glides continuously instead of starting and stopping mid-walk.
        for i in 0..2 {
            let centered = err[i].abs() < done[i] && (i == 1 || v == 0.);
            self.calm[i] = if centered {
                self.calm[i].saturating_add(1)
            } else {
                0
            };
            let soon = if i == 0 { err[0] + v * 0.45 } else { err[1] };
            if soon.abs() > limits[i] {
                self.moving[i] = true;
            } else if self.calm[i] >= 3 {
                self.moving[i] = false;
            }
        }
        Some(Aim {
            at,
            speed: (v, 0.),
            active: self.moving,
            search: false,
        })
    }
    /// Goes on in the direction the person left, then returns to the last known place.
    fn look_for(&mut self, now: Instant, w: Point) -> Aim {
        let (since, dir) = *self.search.get_or_insert_with(|| {
            let v = self.speed.0;
            let dir = if v.abs() > STILL * 1.5 {
                v.signum()
            } else {
                self.edge
            };
            (now, dir)
        });
        let t = age(now, since);
        let x = if dir != 0. {
            // Two sweeps with a stop between them, because a still picture is easier to search.
            match t {
                t if t < 3.4 => w.0 + dir * SWEEP / 2.,
                t if t < 8. => w.0 + dir * SWEEP,
                _ => w.0,
            }
        } else {
            // Neither walking nor near an edge: most likely only missed. Wait, then look
            // to both sides once.
            match t {
                t if t < 2.5 => w.0,
                t if t < 6. => w.0 + 0.35,
                t if t < 11. => w.0 - 0.35,
                _ => w.0,
            }
        };
        let turn = dir != 0. || t >= 2.5;
        Aim {
            // Up close the camera may point far up or down. Search at the usual height.
            at: (x.clamp(-1., 1.), self.level),
            speed: (0., 0.),
            active: [turn, t > 1.5 && (self.level - w.1).abs() > 0.15],
            search: true,
        }
    }
}
#[cfg(test)]
mod sim {
    use super::*;
    /// A camera with the measured speed and delays, watching a person on a given path.
    fn run(path: impl Fn(f32) -> f32, seconds: f32) -> Vec<(f32, f32, f32, bool, f32)> {
        run_with(path, seconds, 0, (0.135, false, true))
    }
    /// `miss` is the share of pictures in percent where the detector finds nothing.
    /// Returns time, picture position, pan, visibility and motor speed.
    fn run_with(
        path: impl Fn(f32) -> f32,
        seconds: f32,
        miss: usize,
        // Threshold, half-second gaps in the angle reports, and whether they are filled.
        (threshold, gaps, fill): (f32, bool, bool),
    ) -> Vec<(f32, f32, f32, bool, f32)> {
        let t0 = Instant::now();
        let at = |t: f32| t0 + Duration::from_secs_f32(t);
        let (mut pan, mut speed, mut goal) = (0f32, 0f32, 0f32);
        let mut poses = VecDeque::new();
        let mut guide = Guide::default();
        let mut real = Vec::new();
        let mut orders: VecDeque<(f32, f32)> = VecDeque::new();
        let (mut f, mut d) = (Follow::default(), Drive::default());
        let mut aim = None;
        let mut log = Vec::new();
        let dt = 0.01;
        for n in 0..(seconds / dt) as usize {
            let t = 1. + n as f32 * dt;
            while orders.front().is_some_and(|o| o.0 <= t) {
                goal = orders.pop_front().unwrap().1;
            }
            speed += (goal - speed).clamp(-0.02, 0.02);
            pan += speed * dt;
            real.push(pan);
            if n % 9 == 0 {
                if !gaps || t % 1.3 > 0.5 {
                    guide.report(&mut poses, at(t), (pan, 0.));
                }
            }
            let person = path(t - 1.);
            if n % 13 == 0 && n > 40 {
                // Picture from 130 ms ago plus detection time.
                let back = 22;
                let shot = t - 0.22;
                let x = 0.5 - (path(shot - 1.) - real[n - back]) * GAIN.0;
                let noise = ((n * 7919) % 100) as f32 / 100. - 0.5;
                if (0.03..0.97).contains(&x) && (n * 7919 / 13) % 100 >= miss {
                    let pose = pose_at(&poses, at(shot)).unwrap();
                    f.saw(at(shot), (x + noise * 0.03, 0.5), pose, (false, false));
                }
                aim = f.aim(at(t), poses.back().unwrap().1, threshold, None);
            }
            if n % 3 == 0 {
                if fill {
                    guide.fill(&mut poses, at(t));
                }
                let Some(p) = poses.back() else { continue };
                let since = if fill { 0. } else { guide.age_real(at(t)) };
                let order = d.step(at(t), p.1, since, aim);
                guide.velocity(d.speed());
                let cmd_speed = |c: f32| {
                    PAN.iter()
                        .rev()
                        .find(|s| s.0 <= c.abs() + 0.001)
                        .map_or(0., |s| s.1)
                        * -c.signum()
                };
                match order {
                    Order::Keep => {}
                    Order::Stop => orders.push_back((t + 0.07, 0.)),
                    Order::Move((x, _)) => orders.push_back((t + 0.07, cmd_speed(x))),
                }
            }
            let x = 0.5 - (person - pan) * GAIN.0;
            log.push((t - 1., x, pan, (0.0..1.).contains(&x), speed));
        }
        log
    }
    /// How often the motor starts.
    fn starts(log: &[(f32, f32, f32, bool, f32)]) -> usize {
        log.windows(2)
            .filter(|w| w[0].4.abs() < 0.005 && w[1].4.abs() >= 0.005)
            .count()
    }
    #[test]
    fn centers_once_and_stays() {
        // The person steps aside and then stands still.
        let log = run(|t| if t < 2. { 0. } else { 0.2 }, 10.);
        let end: Vec<_> = log.iter().filter(|l| l.0 > 5.).collect();
        assert!(end.iter().all(|l| (l.1 - 0.5).abs() < 0.08));
        let (a, b) = end
            .iter()
            .fold((9f32, -9f32), |m, l| (m.0.min(l.2), m.1.max(l.2)));
        assert!(b - a < 0.005, "camera must rest, moved {}", b - a);
    }
    #[test]
    fn walks_along() {
        // About 25 degrees per second, back and forth.
        let log = run(
            |t| {
                let k = (t * 0.14) % 1.2;
                if k < 0.6 {
                    k
                } else {
                    1.2 - k
                }
            },
            16.,
        );
        let seen = log.iter().filter(|l| l.3).count() as f32 / log.len() as f32;
        assert!(seen > 0.99, "{seen}");
        let far = log
            .iter()
            .skip(200)
            .map(|l| (l.1 - 0.5).abs())
            .fold(0., f32::max);
        eprintln!("yuruyus: en uzak {far}");
        assert!(far < 0.47, "{far}");
    }
    #[test]
    fn finds_a_fast_person_again() {
        // Leaves the picture faster than the motor can turn, then stops 80 degrees away.
        let log = run(
            |t| {
                if t < 2. {
                    0.
                } else {
                    ((t - 2.) * 0.45).min(0.45)
                }
            },
            9.,
        );
        assert!(log.iter().any(|l| !l.3), "the test must lose the person");
        let l = log.last().unwrap();
        assert!((l.1 - 0.5).abs() < 0.1, "{l:?}");
    }
    #[test]
    fn turns_once_and_never_past_the_person() {
        for far in [0.1, 0.24] {
            let log = run(|t| if t < 2. { 0. } else { far }, 9.);
            let past = log.iter().map(|l| l.2).fold(0., f32::max);
            eprintln!("donus {far}: en ileri {past} baslama {}", starts(&log));
            assert!(past < far + 0.015, "{past}");
            assert!((log.last().unwrap().1 - 0.5).abs() < 0.06);
            assert!(starts(&log) <= 2, "{}", starts(&log));
        }
    }
    #[test]
    fn gaps_in_the_reports_do_not_turn_the_camera_back() {
        // Fast mode: the person moves aside, waits and goes back.
        let path = |t: f32| match t % 6. {
            t if t < 1. => 0.,
            t if t < 1.8 => (t - 1.) * 0.2,
            t if t < 4. => 0.16,
            t if t < 4.8 => 0.16 - (t - 4.) * 0.2,
            _ => 0.,
        };
        let turns = |fill: bool| {
            let log = run_with(path, 18., 0, (0.12, true, fill));
            let mut last = 0f32;
            let mut n = 0;
            for l in log.iter().filter(|l| l.4.abs() > 0.03) {
                n += (last * l.4 < 0.) as usize;
                last = l.4;
            }
            n
        };
        let (with, without) = (turns(true), turns(false));
        eprintln!("bosluklu aci: yon degisimi {with}, onceki yontem {without}");
        // The path itself has five changes of direction.
        assert!(with <= 6 && without >= with, "{with} {without}");
    }
    #[test]
    fn a_slow_walk_needs_few_moves() {
        let log = run(|t| (t * 0.08).min(0.9), 10.);
        eprintln!("yavas yuruyus: baslama {}", starts(&log));
        assert!(starts(&log) <= 9, "{}", starts(&log));
        assert!(log.iter().skip(300).all(|l| (l.1 - 0.5).abs() < 0.25));
    }
    /// A photo-like scene seen by a turning camera whose angle reports are late and uneven.
    fn zoomed(dark: bool, old_way: bool) -> (f32, f32, f32) {
        let t0 = Instant::now();
        let at = |t: f32| t0 + Duration::from_secs_f32(t);
        let (flip, zoom) = ((false, false), 4f32);
        let person = 0.13f32; // pan units to the left of the first view
        let pan = |t: f32| ((t - 1.) * PACE.0).clamp(0., person);
        let hash = |x: i32, y: i32| {
            let v = (x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263)) as u32;
            (v ^ (v >> 13)).wrapping_mul(1274126177) >> 24
        };
        let photo = |t: f32| {
            let (w, h) = (288usize, 162usize);
            let off = pan(t) * GAIN.0 * w as f32;
            let mut data = vec![128u8; w * h * 3 / 2];
            for y in 0..h {
                for x in 0..w {
                    let (u, v) = ((x as f32 - off + 900.) / 9., y as f32 / 9.);
                    let (i, j, a, b) = (u as i32, v as i32, u.fract(), v.fract());
                    let p = |i, j| hash(i, j) as f32;
                    let top = p(i, j) * (1. - a) + p(i + 1, j) * a;
                    let low = p(i, j + 1) * (1. - a) + p(i + 1, j + 1) * a;
                    let g = top * (1. - b) + low * b;
                    data[y * w + x] = if dark { 30 } else { 40 + (g * 0.5) as u8 };
                }
            }
            motion::Small::new(&video::Pic::new(w, h, data))
        };
        let seen = |t: f32| 0.5 - (person - pan(t)) * GAIN.0;
        let mut poses = VecDeque::new();
        let (mut c, mut center) = (Crop::default(), (0.5, 0.5));
        let mut sight = None;
        let mut views = Vec::new();
        let mut former = 0.5;
        for n in 0..240 {
            let t = n as f32 / 60.;
            if n % 5 == 0 {
                // Every second report repeats the old value, as the real camera does.
                let old = poses.back().map_or((0., 0.), |p: &(Instant, Point)| p.1);
                let new = if n % 10 == 0 { (pan(t - 0.03), 0.) } else { old };
                poses.push_back((at(t), new));
            }
            if n % 4 == 0 {
                let range = drift(&poses, at(t) - VIDEO_LAG, flip);
                c.frame(photo((t - 0.13).max(0.)), at(t), range);
            }
            if n % 8 == 4 && n > 20 {
                // Found in the picture that arrived 200 ms ago, with a small error.
                let shot = ((n - 12) / 4 * 4) as f32 / 60.;
                let error = ((n * 7919) % 100) as f32 / 100. - 0.5;
                sight = Some((at(shot), (seen((shot - 0.13).max(0.)) + error * 0.012, 0.5)));
            }
            center = c.step(center, sight, 0., zoom, 1. / 60., 9.);
            if old_way {
                // The former method: follow the reported angle of the person.
                let pose = pose_at(&poses, at((n / 4 * 4) as f32 / 60.) - VIDEO_LAG).unwrap();
                let p = picture((person, 0.), pose, flip);
                former += (p.0 - former) * 0.26;
                center.0 = former;
            }
            let shown = (n / 4 * 4) as f32 / 60.;
            // Where the person appears in the zoomed picture, in its widths.
            views.push((seen((shown - 0.13).max(0.)) - center.0) * zoom);
        }
        let turn = &views[75..150];
        let shake = turn.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
        let far = turn.iter().map(|v| v.abs()).fold(0., f32::max);
        (shake, far, views.last().unwrap().abs())
    }
    #[test]
    fn zoomed_picture_does_not_shake_while_the_camera_turns() {
        let (shake, far, end) = zoomed(false, false);
        eprintln!("zoom kilidi: titreme {shake:.3} en uzak {far:.3} son {end:.3}");
        assert!(shake < 0.02, "{shake}");
        assert!(far < 0.12 && end < 0.08, "{far} {end}");
        let (old, ..) = zoomed(false, true);
        eprintln!("zoom kilidi eski yontem: titreme {old:.3}");
        assert!(old > shake * 5., "{old}");
        // In the dark there is nothing to compare, but also nothing whose shaking could be seen.
        // The person must still stay in view.
        let (shake, far, end) = zoomed(true, false);
        eprintln!("zoom kilidi karanlik: titreme {shake:.3} en uzak {far:.3} son {end:.3}");
        assert!(shake < 0.1 && far < 0.35 && end < 0.1, "{shake} {far} {end}");
    }
    #[test]
    fn waits_at_the_chosen_position() {
        let mut f = Follow::default();
        let t = Instant::now();
        let rest = Some(((0.4, 0.1), 60.));
        assert!(f.aim(t, (0., 0.), 0.135, rest).is_none());
        let a = f.aim(t + ms(61_000), (0., 0.), 0.135, rest).unwrap();
        assert_eq!((a.at, a.active), ((0.4, 0.1), [true; 2]));
        f.saw(t + ms(62_000), (0.5, 0.5), (0., 0.), (false, false));
        let a = f.aim(t + ms(62_100), (0., 0.), 0.135, rest).unwrap();
        assert!(!a.search && a.at.0.abs() < 0.01);
    }
    #[test]
    fn copes_with_missed_pictures() {
        // Half of the pictures give nothing. The camera must stop at the person, not go on
        // to the end of the search.
        let log = run_with(
            |t| {
                if t < 1.5 {
                    0.
                } else {
                    ((t - 1.5) * 0.5).min(0.4)
                }
            },
            12.,
            50,
            (0.135, false, true),
        );
        let end: Vec<_> = log.iter().filter(|l| l.0 > 8.).collect();
        assert!(end.iter().all(|l| (l.1 - 0.5).abs() < 0.1), "{:?}", end[0]);
        let top = log.iter().map(|l| l.2).fold(0., f32::max);
        assert!(top < 0.55, "went past the person to {top}");
    }
    #[test]
    fn tilt_starts_before_the_edge() {
        for threshold in [0.06, 0.135, 0.26, 0.35] {
            let mut f = Follow::default();
            let t = Instant::now();
            let mut active = [true; 2];
            for i in 0..40 {
                let y = if i < 20 { 0.5 } else { 0.2 };
                f.saw(t + ms(i * 125), (0.5, y), (0., 0.), (false, false));
                active = f.aim(t + ms(i * 125), (0., 0.), threshold, None).unwrap().active;
                assert!(i != 19 || active == [false; 2]);
            }
            assert_eq!(active, [false, true], "{threshold}");
        }
    }
    #[test]
    fn stays_when_a_still_person_is_missed() {
        let mut f = Follow::default();
        let t = Instant::now();
        for i in 0..10 {
            f.saw(t + ms(i * 150), (0.5, 0.5), (0.1, 0.), (false, false));
            f.aim(t + ms(i * 150), (0.1, 0.), 0.135, None);
        }
        let end = t + ms(1350);
        for late in [100, 900, 2000] {
            let a = f.aim(end + ms(late), (0.1, 0.), 0.135, None).unwrap();
            assert_eq!(a.active, [false; 2], "{late}: {a:?}");
        }
        // Then it looks around once and comes back.
        assert!(f.aim(end + ms(5000), (0.1, 0.), 0.135, None).unwrap().active[0]);
        let a = f.aim(end + ms(14000), (0.1, 0.), 0.135, None).unwrap();
        assert!((a.at.0 - 0.1).abs() < 0.02, "{a:?}");
    }
}
