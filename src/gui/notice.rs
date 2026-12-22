//! The toast that reports what just happened. News fades after a few seconds; a problem
//! stays until it is dismissed or replaced.

use rune::machine::{Attempt, Effects, Seq};

/// Seconds a piece of news stays up.
const NEWS_SECS: f64 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    News,
    Problem,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    Hidden,
    Shown {
        message: String,
        tone: Tone,
        attempt: Attempt,
        /// When news hides itself. Problems don't.
        until: Option<f64>,
    },
}

#[derive(Debug)]
pub enum Event {
    Show {
        message: String,
        tone: Tone,
        now: f64,
    },
    Tick {
        now: f64,
    },
    Dismiss,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    WakeAt(f64),
}

#[derive(Debug)]
pub struct Notice {
    pub phase: Phase,
    seq: Seq,
}

impl Default for Notice {
    fn default() -> Self {
        Self {
            phase: Phase::Hidden,
            seq: Seq::default(),
        }
    }
}

impl Notice {
    /// A problem found before the window had a clock (while loading saved data).
    pub fn set_pending_error(&mut self, message: String) {
        self.phase = Phase::Shown {
            message,
            tone: Tone::Problem,
            attempt: self.seq.next(),
            until: None,
        };
    }

    /// The attempt of the notice on screen, which keys its toast so a new one animates in.
    pub fn attempt(&self) -> Option<Attempt> {
        match self.phase {
            Phase::Shown { attempt, .. } => Some(attempt),
            Phase::Hidden => None,
        }
    }

    pub fn step(&mut self, event: Event) -> Effects<Effect> {
        match event {
            Event::Show { message, tone, now } => {
                let until = (tone == Tone::News).then_some(now + NEWS_SECS);
                self.phase = Phase::Shown {
                    message,
                    tone,
                    attempt: self.seq.next(),
                    until,
                };
                until.map_or_else(Effects::none, |due| Effects::one(Effect::WakeAt(due)))
            }
            Event::Tick { now } => {
                if let Phase::Shown {
                    until: Some(until), ..
                } = self.phase
                    && now >= until
                {
                    self.phase = Phase::Hidden;
                }
                Effects::none()
            }
            Event::Dismiss => {
                self.phase = Phase::Hidden;
                Effects::none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(notice: &mut Notice, tone: Tone, now: f64) -> Vec<Effect> {
        notice
            .step(Event::Show {
                message: "hi".into(),
                tone,
                now,
            })
            .into_iter()
            .collect()
    }

    #[test]
    fn news_fades_and_problems_stay() {
        let mut notice = Notice::default();
        assert_eq!(
            show(&mut notice, Tone::News, 1.0),
            [Effect::WakeAt(1.0 + NEWS_SECS)]
        );
        notice.step(Event::Tick { now: 2.0 });
        assert!(matches!(notice.phase, Phase::Shown { .. }));
        notice.step(Event::Tick { now: 9.0 });
        assert_eq!(notice.phase, Phase::Hidden);

        assert!(show(&mut notice, Tone::Problem, 10.0).is_empty());
        notice.step(Event::Tick { now: 100.0 });
        assert!(matches!(notice.phase, Phase::Shown { .. }));
        notice.step(Event::Dismiss);
        assert_eq!(notice.phase, Phase::Hidden);
    }

    #[test]
    fn a_replaced_notice_keeps_its_own_deadline() {
        let mut notice = Notice::default();
        show(&mut notice, Tone::News, 0.0);
        show(&mut notice, Tone::News, 3.0);
        notice.step(Event::Tick { now: NEWS_SECS });
        assert!(matches!(notice.phase, Phase::Shown { .. }));
    }
}
