//! Two fingers swiped sideways on a trackpad: back and forward, as in the Finder or a browser
//! (issue #7). winit does not report such gestures, so they are recognised from the scroll
//! events. Only macOS says that fingers (not a wheel, not momentum) are scrolling; elsewhere
//! nothing is ever recognised.

use egui::{Event, Modifiers, MouseWheelSource, TouchPhase, Vec2};

/// Sideways travel that makes a swipe, in points.
const DISTANCE: f32 = 70.0;
/// Vertical travel after which the gesture is scrolling, if it is not clearly sideways.
const SCROLLING: f32 = 12.0;
/// A swipe goes at least this many times further sideways than up or down.
const RATIO: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swiped {
    Back,
    Forward,
}

#[derive(Debug, Default)]
pub struct Swipe {
    travel: Vec2,
    /// Decided (swiped, or it is scrolling): nothing more until the fingers are lifted.
    decided: bool,
}

impl Swipe {
    /// Feed the events of a frame. Each gesture answers at most once, while the fingers move.
    pub fn update(&mut self, events: &[Event]) -> Option<Swiped> {
        let mut swiped = None;
        for e in events {
            if let Event::MouseWheel {
                delta,
                phase,
                source: MouseWheelSource::Trackpad,
                modifiers,
                ..
            } = e
            {
                swiped = self.step(*delta, *phase, *modifiers).or(swiped);
            }
        }
        swiped
    }

    fn step(&mut self, delta: Vec2, phase: TouchPhase, modifiers: Modifiers) -> Option<Swiped> {
        if phase == TouchPhase::Start {
            *self = Self::default();
        }
        // With a key held, scrolling means something else (zoom, sideways scrolling).
        self.decided |= modifiers.any();
        if !self.decided {
            self.travel += delta;
        }
        let (x, y) = (self.travel.x.abs(), self.travel.y.abs());
        let sideways = x >= y * RATIO;
        let mut swiped = None;
        if !self.decided && y >= SCROLLING && !sideways {
            self.decided = true;
        } else if !self.decided && x >= DISTANCE && sideways {
            self.decided = true;
            // The content follows the fingers: to the right brings back what was on the left.
            swiped = Some(if self.travel.x > 0.0 {
                Swiped::Back
            } else {
                Swiped::Forward
            });
        }
        if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
            *self = Self::default();
        }
        swiped
    }
}

#[cfg(test)]
mod tests {
    use egui::vec2;

    use super::*;

    /// One gesture: `n` equal movements between putting the fingers down and lifting them.
    pub(crate) fn gesture(total: Vec2, n: usize, source: MouseWheelSource) -> Vec<Event> {
        let event = |delta, phase| Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase,
            source,
            modifiers: Modifiers::NONE,
        };
        let mut v = vec![event(Vec2::ZERO, TouchPhase::Start)];
        v.extend((0..n).map(|_| event(total / n as f32, TouchPhase::Move)));
        v.push(event(Vec2::ZERO, TouchPhase::End));
        v
    }

    /// Everything recognised when each event arrives in its own frame.
    fn feed(s: &mut Swipe, events: &[Event]) -> Vec<Swiped> {
        events.iter().filter_map(|e| s.update(std::slice::from_ref(e))).collect()
    }

    #[test]
    fn sideways_is_back_or_forward_once_per_gesture() {
        let mut s = Swipe::default();
        let right = gesture(vec2(400.0, 20.0), 40, MouseWheelSource::Trackpad);
        let left = gesture(vec2(-90.0, -5.0), 9, MouseWheelSource::Trackpad);
        assert_eq!(feed(&mut s, &right), [Swiped::Back]);
        assert_eq!(feed(&mut s, &left), [Swiped::Forward]);
        assert_eq!(s.update(&right), Some(Swiped::Back), "all in one frame");
    }

    #[test]
    fn scrolling_momentum_and_wheels_are_no_swipe() {
        let mut s = Swipe::default();
        for (total, source) in [
            (vec2(30.0, 0.0), MouseWheelSource::Trackpad),
            (vec2(0.0, 600.0), MouseWheelSource::Trackpad),
            (vec2(200.0, 200.0), MouseWheelSource::Trackpad),
            (vec2(500.0, 0.0), MouseWheelSource::Momentum),
            (vec2(500.0, 0.0), MouseWheelSource::Wheel),
            (vec2(500.0, 0.0), MouseWheelSource::Unknown),
        ] {
            assert_eq!(feed(&mut s, &gesture(total, 20, source)), [], "{total:?} {source:?}");
        }
        // Scrolling that drifts sideways later stays scrolling until the fingers are lifted.
        let mut drift = gesture(vec2(0.0, 60.0), 6, MouseWheelSource::Trackpad);
        drift.pop();
        drift.extend(gesture(vec2(300.0, 0.0), 10, MouseWheelSource::Trackpad).into_iter().skip(1));
        assert_eq!(feed(&mut s, &drift), []);
        // Several short nudges do not add up.
        for _ in 0..5 {
            assert_eq!(feed(&mut s, &gesture(vec2(40.0, 0.0), 4, MouseWheelSource::Trackpad)), []);
        }
    }
}
