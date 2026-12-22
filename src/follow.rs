//! Turns detections into camera angles. All positions are ONVIF pan and tilt units, so a moving
//! camera does not disturb the estimate of where the person is and how fast they walk.
use super::*;
/// Picture widths and heights per pan and tilt unit, measured on a Tapo C211.
const GAIN: Point = (1.9, 0.75);
/// Time from the real scene to a decoded picture.
pub const VIDEO_LAG: Duration = Duration::from_millis(130);
/// Below this speed the person counts as standing still.
const STILL: f32 = 0.04;
/// The largest vertical distance from the center, in picture heights, that starts no turn.
const TILT_START: f32 = 0.28;
/// How far the search goes past the place where the person was last seen.
const SWEEP: f32 = 0.9;
/// Speeds of a position move in units per second, measured on a Tapo C211.
pub const PACE: Point = (0.22, 0.7);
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
    Go(Point),
    Stop,
}
/// Turns an aim into position moves. The camera itself starts and brakes them softly at one
/// steady speed, as with the Tapo app. Changing speeds and short pulses made the motor loud.
#[derive(Debug, Default)]
pub struct Drive {
    pub goal: Option<Point>,
    sent: Option<Instant>,
    mark: Option<(Instant, Point)>,
}
fn near(a: Point, b: Point) -> bool {
    (a.0 - b.0).abs() < 0.015 && (a.1 - b.1).abs() < 0.03
}
impl Drive {
    /// `pose` is the last reported angle.
    pub fn step(&mut self, now: Instant, pose: Point, aim: Option<Aim>) -> Order {
        let Some(a) = aim.filter(|a| a.active != [false; 2]) else {
            // The person is centered. The rest of an older move would only go past them.
            return match self.goal.take() {
                Some(g) if !near(g, pose) => Order::Stop,
                _ => Order::Keep,
            };
        };
        let mut to = self.goal.unwrap_or(pose);
        if a.active[0] {
            // Meet a walking person where they will be when the camera arrives.
            let time = ((a.at.0 - pose.0).abs() / PACE.0 + 0.1).min(0.8);
            to.0 = a.at.0 + a.speed.0 * time;
        }
        if a.active[1] {
            to.1 = a.at.1;
        }
        to = (to.0.clamp(-1., 1.), to.1.clamp(-1., 1.));
        // A lost command shows as an angle that does not change.
        let (since, old) = *self.mark.get_or_insert((now, pose));
        if (pose.0 - old.0).abs() + (pose.1 - old.1).abs() > 0.01 {
            self.mark = Some((now, pose));
        }
        let stuck = age(now, since) > 0.8 && self.goal.is_some_and(|g| !near(g, pose));
        // A turn on the way is adjusted freely. From rest, a tiny correction is not worth a start.
        let known = match self.goal {
            Some(g) if !near(g, pose) => near(g, to),
            _ => (to.0 - pose.0).abs() < 0.03 && (to.1 - pose.1).abs() < 0.05,
        };
        if (known && !stuck) || self.sent.is_some_and(|t| age(now, t) < 0.15) {
            return Order::Keep;
        }
        self.goal = Some(to);
        self.sent = Some(now);
        self.mark = Some((now, pose));
        Order::Go(to)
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
/// Keeps the zoomed part of the picture on the person while the camera turns below it. It works
/// in camera angles: following the picture position instead would move twice, first with the
/// zoom and then with the motor, and come back afterwards.
#[derive(Debug, Default)]
pub struct Crop {
    at: Option<Point>,
}
impl Crop {
    /// `pose` is the angle at which this picture was taken, `k` the share of the way to go.
    pub fn step(
        &mut self,
        center: Point,
        pose: Point,
        aim: Option<Aim>,
        flip: (bool, bool),
        zoom: f32,
        k: f32,
    ) -> Point {
        let at = self.at.get_or_insert(place(center, pose, flip));
        // While searching, the center of the camera is the best place to look.
        let to = aim.filter(|a| !a.search).map_or(pose, |a| a.at);
        // Small detection errors must not shake a strongly zoomed picture.
        let soft = |d: f32, gap: f32| d - d.clamp(-gap, gap);
        at.0 += soft(to.0 - at.0, 0.03 / zoom / GAIN.0) * k;
        at.1 += soft(to.1 - at.1, 0.04 / zoom / GAIN.1) * k;
        picture(*at, pose, flip)
    }
    pub fn reset(&mut self) {
        self.at = None;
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
    born: Option<Instant>,
    /// Where the person was during the last moments, in pan units.
    path: VecDeque<(Instant, f32)>,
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
        self.path.push_back((t, z.0));
        while self.path.front().is_some_and(|p| age(t, p.0) > 1.) {
            self.path.pop_front();
        }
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
    /// The walking speed, but only if two stretches of time in a row agree. A single step aside
    /// looks like fast walking for a moment, and the camera would turn past the person.
    fn walk(&self) -> f32 {
        let Some(&(now, z)) = self.path.back() else {
            return 0.;
        };
        let before = |s: f32| self.path.iter().rev().find(|p| age(now, p.0) >= s);
        let (Some(a), Some(b)) = (before(0.3), before(0.6)) else {
            return 0.;
        };
        let late = (z - a.1) / age(now, a.0);
        let early = (a.1 - b.1) / age(a.0, b.0).max(0.01);
        let v = late.abs().min(early.abs());
        if late * early <= 0. || v < STILL {
            0.
        } else {
            v.min(0.45) * late.signum()
        }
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
        let v = self.walk();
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
            let walks = i == 0 && v != 0.;
            let centered = err[i].abs() < done[i];
            self.calm[i] = if centered {
                self.calm[i].saturating_add(1)
            } else {
                0
            };
            // Start late and finish at the center. This keeps small movements from
            // turning the camera back and forth.
            // A walking person counts as already a little further, so the start can be slow.
            let soon = if i == 0 { err[0] + v * 0.15 } else { err[1] };
            if soon.abs() > limits[i] {
                self.moving[i] = true;
            } else if self.calm[i] >= if walks { 1 } else { 3 } {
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
        let (mut pan, mut speed, mut goal) = (0f32, 0f32, None::<f32>);
        let mut poses = VecDeque::new();
        let mut real = Vec::new();
        let mut orders: VecDeque<(f32, Option<f32>)> = VecDeque::new();
        let (mut f, mut d) = (Follow::default(), Drive::default());
        let mut aim = None;
        let mut log = Vec::new();
        let dt = 0.01;
        for n in 0..(seconds / dt) as usize {
            let t = 1. + n as f32 * dt;
            while orders.front().is_some_and(|o| o.0 <= t) {
                goal = orders.pop_front().unwrap().1;
            }
            let left: f32 = goal.map_or(0., |g| g - pan);
            let want = left.signum() * PACE.0.min((4. * left.abs()).sqrt()).min(left.abs() / dt);
            speed += (if goal.is_some() { want } else { 0. } - speed).clamp(-0.02, 0.02);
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
                aim = f.aim(at(t), poses.back().unwrap().1, 0.135, None);
            }
            if n % 3 == 0 {
                let p = poses.back().unwrap();
                match d.step(at(t), p.1, aim) {
                    Order::Keep => {}
                    Order::Stop => orders.push_back((t + 0.07, None)),
                    Order::Go(p) => orders.push_back((t + 0.07, Some(p.0))),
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
    fn a_slow_walk_needs_few_moves() {
        let log = run(|t| (t * 0.08).min(0.9), 10.);
        eprintln!("yavas yuruyus: baslama {}", starts(&log));
        assert!(starts(&log) <= 9, "{}", starts(&log));
        assert!(log.iter().skip(300).all(|l| (l.1 - 0.5).abs() < 0.25));
    }
    #[test]
    fn zoomed_picture_stays_on_the_person_while_the_camera_turns() {
        let t0 = Instant::now();
        let at = |t: f32| t0 + Duration::from_secs_f32(t);
        let (flip, zoom, person) = ((false, false), 3., (0.15, 0.05));
        let (mut c, mut center, mut pose) = (Crop::default(), (0.5, 0.5), (0f32, 0f32));
        let aim = Aim {
            at: person,
            speed: (0., 0.),
            active: [true; 2],
            search: false,
        };
        let (mut d, mut goal, mut back) = (Drive::default(), None, 0f32);
        let mut closest = 9f32;
        for n in 0..300 {
            if let Order::Go(g) = d.step(at(n as f32 * 0.016), pose, Some(aim)) {
                goal = Some(g);
            }
            if let Some(g) = goal {
                pose.0 += (g.0 - pose.0).clamp(-0.0035, 0.0035);
                pose.1 += (g.1 - pose.1).clamp(-0.011, 0.011);
            }
            center = c.step(center, pose, Some(aim), flip, zoom, 0.11);
            let p = picture(person, pose, flip);
            // Distance from the middle of the visible part, in visible widths.
            let off = (p.0 - center.0).abs().max((p.1 - center.1).abs()) * zoom;
            back = back.max(off - closest);
            closest = closest.min(off);
        }
        assert!(closest < 0.05, "{closest}");
        assert!(back < 0.01, "the picture moved away from the person again: {back}");
        assert!((center.0 - 0.5).abs() < 0.03, "{center:?}");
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
