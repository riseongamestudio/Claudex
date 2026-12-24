//! How heads move: each is drawn to its place by a spring, and one that is
//! carried draws the next after it, so that they trail behind.

pub type Spot = (f32, f32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Body {
    pub at: Spot,
    pub speed: Spot,
    pub goal: Spot,
}

/// How hard a spring pulls, and how much of the swing it lets through.
#[derive(Clone, Copy)]
pub struct Spring {
    pull: f32,
    drag: f32,
}
impl Spring {
    const fn new(pull: f32, drag: f32) -> Self {
        Self { pull, drag }
    }
}
/// Coming to rest at the edge: a little past it, then back.
pub const REST: Spring = Spring::new(260., 24.);
/// Going to a place in the row.
pub const ROW: Spring = Spring::new(420., 33.);
/// Following the head in front. Drag over pull is how long it lags behind.
pub const TRAIL: Spring = Spring::new(2000., 74.);

impl Body {
    pub fn still(at: Spot) -> Self {
        Self {
            at,
            goal: at,
            speed: (0., 0.),
        }
    }
    /// Moves on by `dt` seconds. False once it has come to rest.
    pub fn step(&mut self, spring: Spring, dt: f32) -> bool {
        // Short steps, or a late frame would throw it off the screen.
        let steps = (dt / 0.004).ceil().max(1.);
        let h = dt / steps;
        let one = |at: &mut f32, speed: &mut f32, goal: f32| {
            for _ in 0..steps as u32 {
                *speed += ((goal - *at) * spring.pull - *speed * spring.drag) * h;
                *at += *speed * h;
            }
            if (goal - *at).abs() < 0.4 && speed.abs() < 12. {
                (*at, *speed) = (goal, 0.);
                return false;
            }
            true
        };
        let x = one(&mut self.at.0, &mut self.speed.0, self.goal.0);
        let y = one(&mut self.at.1, &mut self.speed.1, self.goal.1);
        x || y
    }
}

/// A head in the hand. It is where the pointer is, unless the bin has caught
/// it; what is left of the way between the two is `gap`, which closes fast.
#[derive(Clone, Copy, Debug, Default)]
pub struct Held {
    gap: Spot,
    base: Option<Spot>,
    pub caught: bool,
}
impl Held {
    pub fn step(&mut self, body: &mut Body, hand: Spot, bin: Option<Spot>, dt: f32) -> bool {
        let base = bin.unwrap_or(hand);
        if self.caught != bin.is_some() {
            let last = self.base.unwrap_or(base);
            self.gap.0 += last.0 - base.0;
            self.gap.1 += last.1 - base.1;
            self.caught = bin.is_some();
        }
        self.base = Some(base);
        let left = (-dt * 20.).exp();
        self.gap = (self.gap.0 * left, self.gap.1 * left);
        let next = (base.0 + self.gap.0, base.1 + self.gap.1);
        if dt > 0. {
            // Evened out: single readings of a pointer jump about.
            let blend = 1. - (-dt * 30.).exp();
            let now = ((next.0 - body.at.0) / dt, (next.1 - body.at.1) / dt);
            body.speed.0 += (now.0 - body.speed.0) * blend;
            body.speed.1 += (now.1 - body.speed.1) * blend;
        }
        let moved = next != body.at;
        (body.at, body.goal) = (next, next);
        moved
    }
}

/// How large and how solid a window is on its way out of its head, or back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unfold {
    pub scale: f32,
    pub alpha: f32,
}
pub fn unfold(part: f32) -> Unfold {
    let part = part.clamp(0., 1.);
    Unfold {
        scale: 0.12 + 0.88 * part,
        alpha: (part * 1.7).min(1.),
    }
}
/// Fast away, then settling.
pub fn ease(part: f32) -> f32 {
    1. - (1. - part.clamp(0., 1.)).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_spring_comes_to_rest_where_it_was_sent() {
        for spring in [REST, ROW, TRAIL] {
            for frame in [0.004, 0.016, 0.12] {
                let mut body = Body::still((0., 0.));
                body.goal = (900., -300.);
                let mut time = 0.;
                while body.step(spring, frame) {
                    time += frame;
                    assert!(body.at.0 < 1000. && time < 1.5, "{time} {body:?}");
                }
                assert_eq!(body.at, (900., -300.));
            }
        }
    }
    #[test]
    fn those_behind_a_carried_head_trail_it() {
        let mut row = [Body::still((0., 0.)); 3];
        let mut held = Held::default();
        for n in 1..=20 {
            held.step(&mut row[0], (n as f32 * 20., 0.), None, 0.016);
            for i in 1..3 {
                row[i].goal = row[i - 1].at;
                row[i].step(TRAIL, 0.016);
            }
        }
        assert_eq!(row[0].at.0, 400., "the hand's own head does not lag");
        assert!(row[0].at.0 - row[1].at.0 > 25.);
        assert!(row[1].at.0 - row[2].at.0 > 12.);
    }
    #[test]
    fn the_bin_draws_a_head_in_and_lets_it_go_without_a_jump() {
        let mut body = Body::still((0., 0.));
        let mut held = Held::default();
        held.step(&mut body, (100., 0.), None, 0.016);
        held.step(&mut body, (100., 0.), Some((160., 0.)), 0.016);
        assert!(held.caught && body.at.0 > 100. && body.at.0 < 140.);
        for _ in 0..40 {
            held.step(&mut body, (110., 0.), Some((160., 0.)), 0.016);
        }
        assert!((body.at.0 - 160.).abs() < 1.);
        held.step(&mut body, (60., 0.), None, 0.016);
        assert!(!held.caught && body.at.0 > 100.);
    }
}
