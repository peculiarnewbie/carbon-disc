//! Which frame the preview shows, and the request for the next one.
//!
//! Scrubbing asks for many frames a second; FFmpeg can make a few. A seek therefore waits a
//! moment for the pointer to settle (shorter while dragging, when a fast keyframe seek is
//! good enough), then asks once. A newer seek replaces the request in flight: its answer
//! still arrives, but the state no longer holds its attempt, so it is dropped.

use rune::machine::{Attempt, Effects, Seq};

/// Seconds a seek waits before asking for its frame.
const SETTLE: f64 = 0.08;
/// Seconds a seek waits while the pointer is still dragging.
const SETTLE_DRAGGING: f64 = 0.035;

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// The shown frame is the latest one asked for.
    Idle,
    /// A frame at `at` will be asked for once the clock reaches `due`.
    Waiting { at: f64, fast: bool, due: f64 },
    /// A frame at `at` was asked for and hasn't arrived.
    Fetching { attempt: Attempt, at: f64 },
}

/// What the preview area shows underneath any spinner.
#[derive(Debug, Clone, PartialEq)]
pub enum Picture {
    Blank,
    Frame,
    Failed(String),
}

#[derive(Debug)]
pub enum Event {
    /// Show the frame at `at` seconds; `dragging` while the pointer is still moving.
    Seek { at: f64, dragging: bool, now: f64 },
    /// The clock reached a wake this machine asked for.
    Tick { now: f64 },
    Finished {
        attempt: Attempt,
        result: Result<crate::PreviewFrame, String>,
    },
    /// A new source replaced the old one: forget everything.
    Reset,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    WakeAt(f64),
    Fetch {
        attempt: Attempt,
        at: f64,
        fast: bool,
    },
    Show(crate::PreviewFrame),
}

#[derive(Debug)]
pub struct Preview {
    pub request: Request,
    pub picture: Picture,
    seq: Seq,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            request: Request::Idle,
            picture: Picture::Blank,
            seq: Seq::default(),
        }
    }
}

impl Preview {
    /// True while a frame is on its way.
    pub fn loading(&self) -> bool {
        !matches!(self.request, Request::Idle)
    }

    pub fn step(&mut self, event: Event) -> Effects<Effect> {
        match event {
            Event::Seek { at, dragging, now } => {
                let due = now + if dragging { SETTLE_DRAGGING } else { SETTLE };
                self.request = Request::Waiting {
                    at,
                    fast: dragging,
                    due,
                };
                Effects::one(Effect::WakeAt(due))
            }
            Event::Tick { now } => match self.request {
                Request::Waiting { at, fast, due } if now >= due => {
                    let attempt = self.seq.next();
                    self.request = Request::Fetching { attempt, at };
                    Effects::one(Effect::Fetch { attempt, at, fast })
                }
                Request::Waiting { due, .. } => Effects::one(Effect::WakeAt(due)),
                _ => Effects::none(),
            },
            Event::Finished { attempt, result } => match &self.request {
                Request::Fetching {
                    attempt: current, ..
                } if *current == attempt => {
                    self.request = Request::Idle;
                    match result {
                        Ok(frame) => {
                            self.picture = Picture::Frame;
                            Effects::one(Effect::Show(frame))
                        }
                        Err(error) => {
                            self.picture = Picture::Failed(error);
                            Effects::none()
                        }
                    }
                }
                _ => Effects::none(),
            },
            Event::Reset => {
                self.request = Request::Idle;
                self.picture = Picture::Blank;
                Effects::none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> crate::PreviewFrame {
        crate::PreviewFrame {
            width: 2,
            height: 2,
            rgba: vec![0; 16],
        }
    }

    fn fetched(effects: Effects<Effect>) -> Attempt {
        match effects.into_iter().next() {
            Some(Effect::Fetch { attempt, .. }) => attempt,
            other => panic!("expected a fetch, got {other:?}"),
        }
    }

    #[test]
    fn a_seek_settles_before_it_fetches() {
        let mut preview = Preview::default();
        let wake: Vec<_> = preview
            .step(Event::Seek {
                at: 4.0,
                dragging: false,
                now: 1.0,
            })
            .into_iter()
            .collect();
        assert_eq!(wake, [Effect::WakeAt(1.0 + SETTLE)]);
        assert!(
            preview
                .step(Event::Tick { now: 1.01 })
                .into_iter()
                .all(|effect| matches!(effect, Effect::WakeAt(_)))
        );
        let attempt = fetched(preview.step(Event::Tick { now: 1.5 }));
        assert!(preview.loading());
        let shown: Vec<_> = preview
            .step(Event::Finished {
                attempt,
                result: Ok(frame()),
            })
            .into_iter()
            .collect();
        assert_eq!(shown, [Effect::Show(frame())]);
        assert_eq!(preview.picture, Picture::Frame);
        assert!(!preview.loading());
    }

    #[test]
    fn an_answer_to_a_replaced_request_changes_nothing() {
        let mut preview = Preview::default();
        preview.step(Event::Seek {
            at: 1.0,
            dragging: true,
            now: 0.0,
        });
        let stale = fetched(preview.step(Event::Tick { now: 1.0 }));
        preview.step(Event::Seek {
            at: 2.0,
            dragging: true,
            now: 1.0,
        });
        let effects = preview.step(Event::Finished {
            attempt: stale,
            result: Ok(frame()),
        });
        assert_eq!(effects.into_iter().count(), 0);
        assert_eq!(preview.picture, Picture::Blank);
        assert!(preview.loading());
    }

    #[test]
    fn a_failed_frame_is_reported_until_the_next_one() {
        let mut preview = Preview::default();
        preview.step(Event::Seek {
            at: 1.0,
            dragging: false,
            now: 0.0,
        });
        let attempt = fetched(preview.step(Event::Tick { now: 1.0 }));
        preview.step(Event::Finished {
            attempt,
            result: Err("no frame".into()),
        });
        assert_eq!(preview.picture, Picture::Failed("no frame".into()));
    }
}
