//! Réception de `voice --stdio` par flux TCP, WebRTC ou tube local.
//! Les échantillons PCM remontent directement au moteur sans traverser ce décodeur.
use std::collections::VecDeque;

const MAX_BODY: usize = 1 + 16 * 1024 * 1024;
const MAX_QUEUED: usize = 32;

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Denied,
    Unavailable,
    Ready,
    Speech,
    Thinking,
    Play(Vec<u8>),
    Done,
    Failed,
    TooLong,
}

/// Une instance par connexion. La remplacer avant de reprendre sur une autre route.
#[derive(Default)]
pub struct Decoder {
    pending: Vec<u8>,
    playing: bool,
    queued: VecDeque<Vec<u8>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum InvalidStream {
    Length,
    Kind,
    Backlog,
}

impl Decoder {
    /// Décoder toutes les trames complètes, ou abandonner le flux en cas d'erreur.
    /// Seul le premier son à jouer traverse le pont natif. Les suivants attendent
    /// le rappel du lecteur et sont abandonnés en cas d'interruption.
    pub fn feed(&mut self, chunk: &[u8]) -> Result<Vec<Event>, InvalidStream> {
        let mut events = Vec::new();
        self.pending.extend_from_slice(chunk);
        let mut offset = 0;
        while let Some(header) = self.pending[offset..].first_chunk::<4>() {
            let size = u32::from_be_bytes(*header) as usize;
            if !(1..=MAX_BODY).contains(&size) {
                return Err(InvalidStream::Length);
            }
            let Some(body) = self.pending[offset + 4..].get(..size) else {
                break;
            };
            offset += 4 + size;
            let event = match body[0] {
                b'V' => Event::Denied,
                b'X' => Event::Unavailable,
                b'R' => Event::Ready,
                b'S' => Event::Speech,
                b'T' => Event::Thinking,
                b'W' if self.playing => {
                    if self.queued.len() >= MAX_QUEUED {
                        return Err(InvalidStream::Backlog);
                    }
                    self.queued.push_back(body[1..].to_vec());
                    continue;
                }
                b'W' => {
                    self.playing = true;
                    Event::Play(body[1..].to_vec())
                }
                b'D' => Event::Done,
                b'E' => Event::Failed,
                b'L' => Event::TooLong,
                _ => return Err(InvalidStream::Kind),
            };
            if matches!(event, Event::Speech | Event::Failed | Event::TooLong) {
                self.playing = false;
                self.queued.clear();
            }
            let terminal = matches!(event, Event::Denied | Event::Unavailable);
            events.push(event);
            if terminal {
                self.pending.clear();
                self.queued.clear();
                self.playing = false;
                return Ok(events);
            }
        }
        self.pending.drain(..offset);
        Ok(events)
    }

    /// Le lecteur natif filtre les rappels tardifs d'un lecteur déjà arrêté.
    pub fn finished(&mut self) -> Option<Vec<u8>> {
        let next = self.queued.pop_front();
        self.playing = next.is_some();
        next
    }
}

#[cfg(test)]
mod tests {
    use super::{Decoder, Event::*, InvalidStream, MAX_BODY, MAX_QUEUED};

    const TURN: &[u8] = b"\0\0\0\x01R\0\0\0\x01S\0\0\0\x01T\0\0\0\x05WRIFF\0\0\0\x01D";

    #[test]
    fn every_tcp_split_matches_a_web_rtc_message() {
        for split in 0..=TURN.len() {
            let mut stream = Decoder::default();
            let mut events = stream.feed(&TURN[..split]).unwrap();
            events.extend(stream.feed(&TURN[split..]).unwrap());
            assert_eq!(
                events,
                [Ready, Speech, Thinking, Play(b"RIFF".to_vec()), Done]
            );
            assert_eq!(stream.finished(), None);
        }
    }

    #[test]
    fn playback_is_fifo_and_done_does_not_interrupt_it() {
        let mut stream = Decoder::default();
        let mut events = Vec::new();
        for byte in b"\0\0\0\x02Wa\0\0\0\x02Wb\0\0\0\x02Wc\0\0\0\x01D" {
            events.extend(stream.feed(&[*byte]).unwrap());
        }
        assert_eq!(events, [Play(vec![b'a']), Done]);
        assert_eq!(stream.finished(), Some(vec![b'b']));
        assert_eq!(stream.finished(), Some(vec![b'c']));
        assert_eq!(stream.finished(), None);
        assert_eq!(stream.feed(b"\0\0\0\x02Wd").unwrap(), [Play(vec![b'd'])]);
    }

    #[test]
    fn interruption_drops_stale_audio_and_refusal_stops_the_batch() {
        for (kind, event) in [
            (b'S', Speech),
            (b'E', Failed),
            (b'L', TooLong),
            (b'V', Denied),
            (b'X', Unavailable),
        ] {
            let mut stream = Decoder::default();
            stream.feed(b"\0\0\0\x02Wa\0\0\0\x02Wb").unwrap();
            let mut chunk = vec![0, 0, 0, 1, kind];
            chunk.extend_from_slice(b"\0\0\0\x02Wc");
            let mut expected = vec![event];
            if !matches!(kind, b'V' | b'X') {
                expected.push(Play(vec![b'c']));
            }
            assert_eq!(stream.feed(&chunk).unwrap(), expected);
            assert_eq!(stream.finished(), None);
        }
    }

    #[test]
    fn limits_match_the_engine_and_the_native_player() {
        for size in [0, MAX_BODY as u32 + 1, u32::MAX] {
            assert_eq!(
                Decoder::default().feed(&size.to_be_bytes()),
                Err(InvalidStream::Length)
            );
        }
        assert!(
            Decoder::default()
                .feed(&(MAX_BODY as u32).to_be_bytes())
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            Decoder::default().feed(b"\0\0\0\x01?"),
            Err(InvalidStream::Kind)
        );
        let mut stream = Decoder::default();
        for _ in 0..=MAX_QUEUED {
            stream.feed(b"\0\0\0\x02Wa").unwrap();
        }
        assert_eq!(stream.feed(b"\0\0\0\x02Wa"), Err(InvalidStream::Backlog));
    }
}
