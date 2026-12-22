//! Turns detections into camera angles. All positions are ONVIF pan and tilt units, so a moving
//! camera does not disturb the estimate of where the person is and how fast they walk.
use super::*;
/// Picture widths and heights per pan and tilt unit, measured on a Tapo C211.
const GAIN: Point = (1.9, 0.75);
/// Time from the real scene to a decoded picture.
pub const VIDEO_LAG: Duration = Duration::from_millis(130);
/// A command shows its effect after about this long.
const MOTOR_LAG: f32 = 0.09;
/// Below this speed the person counts as standing still.
const STILL: f32 = 0.04;
/// The largest vertical distance from the center, in picture heights, that starts no turn.
const TILT_START: f32 = 0.28;
/// How far the search goes past the place where the person was last seen.
const SWEEP: f32 = 0.9;
/// Command values and the speeds they give in units per second, measured on a Tapo C211.
/// Values between two steps give the speed of the lower one.
const PAN: [(f32, f32); 5] = [
    (0., 0.),
    (0.3, 0.056),
    (0.4, 0.113),
    (0.5, 0.18),
    (0.75, 0.235),
];
const TILT: [(f32, f32); 4] = [(0., 0.), (0.3, 0.14), (0.4, 0.29), (0.5, 0.45)];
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
/// Turns an aim into motor speeds with a soft start and a soft stop.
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
    /// The speed the motor has now, in position units per second.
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
        let ahead = since + MOTOR_LAG;
        let mut want = [0f32; 2];
        let mut miss = [0f32; 2];
        if let Some(a) = aim {
            let at = [a.at.0, a.at.1];
            let v = [a.speed.0, a.speed.1];
            let here = [pose.0 + own.0 * ahead, pose.1 + own.1 * ahead];
            // Tilt units cover less of the picture, so they get a wider rest zone and brake.
            let (rest, brake) = ([0.012, 0.035], [0.09, 0.25]);
            let top = [if a.search { 0.18 } else { 0.235 }, 0.29];
            for i in 0..2 {
                if a.active[i] {
                    let e = at[i].clamp(-1., 1.) + v[i] * MOTOR_LAG - here[i];
                    miss[i] = e;
                    // The speed from which the camera can still brake softly before the target.
                    let free = if v[i] == 0. { rest[i] } else { 0.03 };
                    let glide = (2. * brake[i] * (e.abs() - free).max(0.)).sqrt();
                    want[i] = (v[i] + glide * e.signum()).clamp(-top[i], top[i]);
                }
            }
        }
        // The camera turns only one axis at a time in this mode.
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
        let edge = ((far[self.axis] - 0.12) / 0.25).clamp(0., 1.);
        let rate = if goal.abs() > self.pace.abs() && goal * self.pace >= 0. {
            0.17 + 0.36 * edge
        } else {
            0.4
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
                // A margin keeps the motor from switching between two speeds.
                if off(g) + 0.014 * scale < off(gear) {
                    gear = g;
                }
            }
            // One speed step at a time, each held for a moment. Together they feel like a ramp.
            gear = gear.clamp(self.gear.saturating_sub(1), self.gear + 1);
            let hold = if gear < self.gear {
                0.12
            } else {
                0.4 - 0.25 * edge
            };
            if self.gear != 0 && self.shifted.is_some_and(|t| age(now, t) < hold) {
                gear = self.gear;
            }
        }
        if goal == 0. && self.pace.abs() < table[1].1 * 0.6 {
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
        if new || self.sent.is_none_or(|t| age(now, t) > 0.45) {
            self.sent = Some(now);
            // Positions grow to the left and up, velocities to the right and up.
            let c = table[gear].0 * if self.back { -1. } else { 1. };
            return Order::Move(if self.axis == 0 { (-c, 0.) } else { (0., c) });
        }
        Order::Keep
    }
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
        let k = signs(flip);
        let at = (
            0.5 + (w.0 + self.speed.0 * dt - pose.0) * k.0 * GAIN.0,
            0.5 - (w.1 - pose.1) * k.1 * GAIN.1,
        );
        Some((at.0.clamp(0., 1.), at.1.clamp(0., 1.)))
    }
    /// Takes a detection in picture coordinates from a picture taken at `t` with the camera at `pose`.
    pub fn saw(&mut self, t: Instant, at: Point, pose: Point, flip: (bool, bool)) {
        let k = signs(flip);
        let z = (
            pose.0 + (at.0 - 0.5) / GAIN.0 * k.0,
            pose.1 + (0.5 - at.1) / GAIN.1 * k.1,
        );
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
            *v = (*v + (0.2 * r / dt).clamp(-0.1, 0.1)).clamp(-0.45, 0.45);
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
    /// Where the person is now and whether the camera should turn.
    pub fn aim(&mut self, now: Instant, pose: Point, threshold: f32) -> Option<Aim> {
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
        let done = [0.022, 0.05];
        let err = [at.0 - pose.0, at.1 - pose.1];
        // Rest only after several pictures agree, so the person really ends up in the center.
        for i in 0..2 {
            let centered = err[i].abs() < done[i] && (i == 1 || v == 0.);
            self.calm[i] = if centered {
                self.calm[i].saturating_add(1)
            } else {
                0
            };
            // Start late and finish at the center. This keeps small movements from
            // turning the camera back and forth.
            // A walking person counts as already a little further, so the start can be slow.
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
        run_with(path, seconds, 0)
    }
    /// `miss` is the share of pictures in percent where the detector finds nothing.
    /// Returns time, picture position, pan, visibility and motor speed.
    fn run_with(
        path: impl Fn(f32) -> f32,
        seconds: f32,
        miss: usize,
    ) -> Vec<(f32, f32, f32, bool, f32)> {
        let t0 = Instant::now();
        let at = |t: f32| t0 + Duration::from_secs_f32(t);
        let (mut pan, mut speed, mut goal) = (0f32, 0f32, 0f32);
        let mut poses = VecDeque::new();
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
                poses.push_back((at(t), (pan, 0.)));
            }
            let person = path(t - 1.);
            if n % 13 == 0 && n > 40 {
                // Picture from 130 ms ago plus 190 ms of detection.
                let back = 32;
                let shot = t - 0.32;
                let x = 0.5 - (path(shot - 1.) - real[n - back]) * GAIN.0;
                let noise = ((n * 7919) % 100) as f32 / 100. - 0.5;
                if (0.03..0.97).contains(&x) && (n * 7919 / 13) % 100 >= miss {
                    let pose = pose_at(&poses, at(shot)).unwrap();
                    f.saw(at(shot), (x + noise * 0.03, 0.5), pose, (false, false));
                }
                aim = f.aim(at(t), poses.back().unwrap().1, 0.135);
            }
            if n % 3 == 0 {
                let p = poses.back().unwrap();
                match d.step(at(t), p.1, age(at(t), p.0), aim) {
                    Order::Keep => {}
                    Order::Stop => orders.push_back((t + 0.07, 0.)),
                    Order::Move(c) => {
                        let v = PAN
                            .iter()
                            .rev()
                            .find(|g| g.0 <= c.0.abs() + 0.001)
                            .unwrap()
                            .1;
                        orders.push_back((t + 0.07, -c.0.signum() * v));
                    }
                }
            }
            let x = 0.5 - (person - pan) * GAIN.0;
            log.push((t - 1., x, pan, (0.0..1.).contains(&x), goal));
        }
        log
    }
    /// The largest change between two motor speeds and how often the speed changed.
    fn jumps(log: &[(f32, f32, f32, bool, f32)]) -> (f32, usize) {
        log.windows(2).fold((0., 0), |m, w| {
            let j = (w[1].4 - w[0].4).abs();
            (m.0.max(j), m.1 + (j > 0.) as usize)
        })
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
    fn small_corrections_are_gentle() {
        // A shift just outside the rest zone. Only the two slowest speeds may be used.
        let log = run(
            |t| {
                if t < 2. {
                    0.
                } else {
                    ((t - 2.) * 0.2).min(0.09)
                }
            },
            9.,
        );
        let top = log.iter().map(|l| l.4.abs()).fold(0., f32::max);
        let (step, count) = jumps(&log);
        eprintln!(
            "kucuk: tepe {top} adim {step} degisim {count} son {:?}",
            log.last()
        );
        assert!(top < 0.12, "{top}");
        assert!(step < 0.07 && count <= 6, "{step} {count}");
        assert!((log.last().unwrap().1 - 0.5).abs() < 0.08);
    }
    #[test]
    fn large_turns_start_and_stop_softly() {
        let log = run(|t| if t < 2. { 0. } else { 0.24 }, 9.);
        let (step, count) = jumps(&log);
        eprintln!("buyuk: adim {step} degisim {count} son {:?}", log.last());
        assert!(step < 0.075, "{step}");
        assert!(count <= 10, "{count}");
        let past = log.iter().map(|l| l.2).fold(0., f32::max);
        assert!(past < 0.26, "overshoot {past}");
    }
    #[test]
    fn a_slow_walk_is_not_stop_and_go() {
        let log = run(|t| (t * 0.08).min(0.9), 10.);
        let (_, count) = jumps(&log);
        let stops = log
            .windows(2)
            .filter(|w| w[0].4 != 0. && w[1].4 == 0.)
            .count();
        eprintln!("yavas yuruyus: degisim {count} durma {stops}");
        assert!(stops <= 1 && count <= 24, "{stops} {count}");
        assert!(log.iter().skip(300).all(|l| (l.1 - 0.5).abs() < 0.2));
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
                active = f.aim(t + ms(i * 125), (0., 0.), threshold).unwrap().active;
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
            f.aim(t + ms(i * 150), (0.1, 0.), 0.135);
        }
        let end = t + ms(1350);
        for late in [100, 900, 2000] {
            let a = f.aim(end + ms(late), (0.1, 0.), 0.135).unwrap();
            assert_eq!(a.active, [false; 2], "{late}: {a:?}");
        }
        // Then it looks around once and comes back.
        assert!(f.aim(end + ms(5000), (0.1, 0.), 0.135).unwrap().active[0]);
        let a = f.aim(end + ms(14000), (0.1, 0.), 0.135).unwrap();
        assert!((a.at.0 - 0.1).abs() < 0.02, "{a:?}");
    }
    #[test]
    fn diagonal_walks_do_not_flip_between_axes() {
        // Pan and tilt both need a turn. Count how often the motor changes the axis.
        let t0 = Instant::now();
        let at = |t: f32| t0 + Duration::from_secs_f32(t);
        let (mut d, mut pan, mut tilt) = (Drive::default(), 0f32, 0f32);
        let (mut axis, mut swaps, mut hard) = (9, 0, 0f32);
        let mut before = (0f32, 0f32);
        for n in 0..600 {
            let t = n as f32 * 0.02;
            let aim = Aim {
                at: ((t * 0.1).min(0.5), (t * 0.12).min(0.6)),
                speed: (if t < 5. { 0.1 } else { 0. }, 0.),
                active: [true; 2],
                search: false,
            };
            d.step(at(t), (pan, tilt), 0., Some(aim));
            let v = d.speed();
            hard = hard
                .max((v.0 - before.0).abs() * GAIN.0)
                .max((v.1 - before.1).abs() * GAIN.1);
            before = v;
            pan += v.0 * 0.02;
            tilt += v.1 * 0.02;
            let now = if v.0 != 0. {
                0
            } else if v.1 != 0. {
                1
            } else {
                axis
            };
            if now != axis {
                swaps += 1;
                axis = now;
            }
        }
        eprintln!("capraz: eksen degisimi {swaps}, en sert adim {hard} kare/sn, son {pan} {tilt}");
        assert!(swaps <= 10, "{swaps}");
        assert!(hard < 0.15, "{hard}");
        assert!(
            (pan - 0.5).abs() < 0.05 && (tilt - 0.6).abs() < 0.1,
            "{pan} {tilt}"
        );
    }
}
