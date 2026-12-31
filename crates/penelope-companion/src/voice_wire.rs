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
    Select,
    Session(String),
    Rate(u16),
    Generation(u64),
    Partial(String),
    Final(String),
    Answer(String),
    Generating,
    Token,
    Fallback,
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
    generation: u64,
    framed: bool,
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
        if chunk.len() > MAX_BODY + 4 {
            return Err(InvalidStream::Length);
        }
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
            let body = if body[0] == b'G' {
                if body.len() < 10 {
                    return Err(InvalidStream::Length);
                }
                let id = u64::from_be_bytes(body[1..9].try_into().unwrap());
                if id < self.generation {
                    continue;
                }
                if id > self.generation {
                    if body[9] != b'S' {
                        return Err(InvalidStream::Kind);
                    }
                    self.generation = id;
                    events.push(Event::Generation(id));
                }
                self.framed = true;
                &body[9..]
            } else {
                if self.framed {
                    return Err(InvalidStream::Kind);
                }
                body
            };
            let text = || {
                if body.len() > 65537 {
                    return Err(InvalidStream::Length);
                }
                String::from_utf8(body[1..].to_vec()).map_err(|_| InvalidStream::Kind)
            };
            let event = match body[0] {
                b'Q' => Event::Select,
                b'I' => Event::Session(text()?),
                b'Z' if body.len() == 3 => {
                    Event::Rate(u16::from_be_bytes([body[1], body[2]]).clamp(50, 200))
                }
                b'P' => Event::Partial(text()?),
                b'F' => Event::Final(text()?),
                b'Y' => Event::Answer(text()?),
                b'B' => Event::Generating,
                b'K' => Event::Token,
                b'H' => Event::Fallback,
                b'V' => Event::Denied,
                b'X' => Event::Unavailable,
                b'R' => Event::Ready,
                b'S' => Event::Speech,
                b'T' => Event::Thinking,
                b'W' if self.playing => {
                    if self.queued.len() >= MAX_QUEUED
                        || self.queued.iter().map(Vec::len).sum::<usize>() + body.len() > MAX_BODY
                    {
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

    pub fn cut(&mut self) {
        self.playing = false;
        self.queued.clear();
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

#[test]
fn generation_rejects_late_segments_after_a_cut() {
    fn frame(id: u64, kind: u8) -> Vec<u8> {
        let mut data = b"\0\0\0\x0bG".to_vec();
        data.extend(id.to_be_bytes());
        data.extend([kind, 1]);
        data
    }
    let mut d = Decoder::default();
    d.feed(&frame(1, b'S')).unwrap();
    d.feed(&frame(1, b'W')).unwrap();
    d.feed(&frame(1, b'W')).unwrap();
    d.feed(&frame(2, b'S')).unwrap();
    assert_eq!(d.finished(), None);
    assert!(d.feed(&frame(1, b'W')).unwrap().is_empty());
    assert!(matches!(
        d.feed(&frame(2, b'W')).unwrap()[..],
        [Event::Play(_)]
    ));
    assert!(d.feed(&frame(3, b'W')).is_err());
}
