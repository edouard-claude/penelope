//! Trames PCM mono de 20 ms, avec préroulage et hystérésis.
pub(super) const FRAME: usize = 640;

#[derive(Debug, PartialEq)]
pub(super) enum Signal {
    Silence,
    Start,
    End(Vec<u8>),
    TooLong,
}

pub(super) struct Detector {
    threshold: u16,
    frames: std::collections::VecDeque<u8>,
    loud: usize,
    silent: usize,
    speaking: bool,
    overflow: bool,
}

impl Detector {
    pub(super) fn new(threshold: u16) -> Self {
        Self {
            threshold,
            frames: Default::default(),
            loud: 0,
            silent: 0,
            speaking: false,
            overflow: false,
        }
    }
    pub(super) fn push(&mut self, frame: &[u8; FRAME]) -> Signal {
        let power = frame
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i64::from(i16::from_le_bytes(*p)).pow(2))
            .sum::<i64>()
            / 320;
        let level = i64::from(self.threshold);
        let loud = power
            >= if self.speaking {
                (level * level / 4).max(1)
            } else {
                level * level
            };
        self.silent = if loud { 0 } else { self.silent + 1 };
        if self.overflow {
            if self.silent >= 25 {
                *self = Self::new(self.threshold);
            }
            return Signal::Silence;
        }
        self.frames.extend(frame);
        if !self.speaking {
            if self.frames.len() > FRAME * 12 {
                self.frames.drain(..FRAME);
            }
            self.loud = if loud { self.loud + 1 } else { 0 };
            if self.loud >= 4 {
                self.speaking = true;
                return Signal::Start;
            }
        } else if self.silent >= 25 {
            let old = std::mem::replace(self, Self::new(self.threshold));
            return Signal::End(old.frames.into());
        } else if self.frames.len() >= FRAME * 1500 {
            self.frames.clear();
            self.overflow = true;
            return Signal::TooLong;
        }
        Signal::Silence
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_noise_does_not_interrupt_and_pause_delimits_one_turn() {
        let mut d = Detector::new(650);
        let loud = [8; FRAME];
        let quiet = [0; FRAME];
        for _ in 0..50 {
            assert_eq!(d.push(&quiet), Signal::Silence);
        }
        for _ in 0..3 {
            assert_eq!(d.push(&loud), Signal::Silence);
        }
        d.push(&quiet);
        for _ in 0..3 {
            assert_eq!(d.push(&loud), Signal::Silence);
        }
        assert_eq!(d.push(&loud), Signal::Start);
        for _ in 0..24 {
            assert_eq!(d.push(&quiet), Signal::Silence);
        }
        let Signal::End(audio) = d.push(&quiet) else {
            panic!()
        };
        assert_eq!(audio.len(), 37 * FRAME);
        assert_eq!(d.push(&quiet), Signal::Silence);
    }
    #[test]
    fn continuous_noise_is_discarded_until_silence() {
        let mut d = Detector::new(650);
        for _ in 0..1499 {
            d.push(&[8; FRAME]);
        }
        assert_eq!(d.push(&[8; FRAME]), Signal::TooLong);
        for _ in 0..40 {
            assert_eq!(d.push(&[8; FRAME]), Signal::Silence);
        }
        for _ in 0..25 {
            d.push(&[0; FRAME]);
        }
        for _ in 0..3 {
            d.push(&[8; FRAME]);
        }
        assert_eq!(d.push(&[8; FRAME]), Signal::Start);
    }
}
