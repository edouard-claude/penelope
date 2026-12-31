//! La clé commune chiffre le journal, elle n’autorise aucune commande sur le Mac.
//! L'appareil signe le corps exact. Le Mac signe aussi l'époque et la position du journal.
use super::{
    journal::required,
    state::{Event, Host, State},
    surface,
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub const DEVICE: &str = "sync-device-v1";
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn fresh(at: u64) -> bool {
    let t = now();
    at <= t.saturating_add(30) && t.saturating_sub(at) <= 300
}
fn verify(key: &[u8], msg: &[u8], sig: &str) -> Result<()> {
    UnparsedPublicKey::new(&ED25519, key)
        .verify(msg, &B64.decode(sig)?)
        .map_err(|_| anyhow::anyhow!("signature refusée"))
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Phone {
    op: String,
    pub payload: String,
    pub at: u64,
    pub key: String,
    signature: String,
}
impl Phone {
    pub fn verify(&self, pinned: Option<&str>) -> Result<Event> {
        ensure!(
            self.op == "signed" && Some(self.key.as_str()) == pinned,
            "appareil non appairé"
        );
        let input = format!("penelope.sync.v1\n{}\n{}", self.at, self.payload);
        verify(&B64.decode(&self.key)?, input.as_bytes(), &self.signature)?;
        surface::request(&B64.decode(&self.payload)?)
    }
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "origin", rename_all = "lowercase", deny_unknown_fields)]
enum Frame {
    Mac {
        data: String,
        at: u64,
        signature: String,
    },
    Mobile {
        proof: Phone,
    },
    Vps {
        event: Event,
    },
}
pub struct Identity {
    public: Vec<u8>,
    signing: Option<Ed25519KeyPair>,
    pub legacy: u64,
}
pub struct Verified {
    pub event: Event,
    pub at: u64,
    pub phone: Option<String>,
}
pub fn generate(file: &Path) -> Result<()> {
    use std::io::Write;
    let key = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
        .map_err(|_| anyhow::anyhow!("génération impossible"))?;
    let pair = parse_key(key.as_ref())?;
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(file)?;
    out.write_all(key.as_ref())?;
    out.sync_all()?;
    println!("{}", B64.encode(pair.public_key().as_ref()));
    Ok(())
}
fn parse_key(bytes: &[u8]) -> Result<Ed25519KeyPair> {
    Ed25519KeyPair::from_pkcs8(bytes).map_err(|_| anyhow::anyhow!("clé Mac invalide"))
}
impl Identity {
    pub fn load() -> Result<Self> {
        let public = B64.decode(required("PENELOPE_MAC_PUBLIC")?)?;
        ensure!(public.len() == 32, "clé publique invalide");
        let signing = if required("PENELOPE_NATS_DEVICE")? == "mac" {
            let pair = parse_key(&fs::read(required("PENELOPE_MAC_SIGNING_KEY")?)?)?;
            ensure!(
                pair.public_key().as_ref() == public,
                "identité Mac incohérente"
            );
            Some(pair)
        } else {
            None
        };
        let legacy = env::var("PENELOPE_SYNC_LEGACY_THROUGH")
            .unwrap_or_else(|_| "0".into())
            .parse()?;
        Ok(Self {
            public,
            signing,
            legacy,
        })
    }
    pub fn local(&self) -> bool {
        self.signing.is_some()
    }
    pub fn encode(
        &self,
        event: &Event,
        proof: Option<&Phone>,
        epoch: &str,
        seq: u64,
    ) -> Result<Vec<u8>> {
        let frame = if let Some(p) = proof {
            Frame::Mobile { proof: p.clone() }
        } else if let Some(key) = &self.signing {
            let at = now();
            let data = B64.encode(serde_json::to_vec(event)?);
            let signature = B64.encode(
                key.sign(format!("penelope.mac.v1/{epoch}/{seq}/{at}/{data}").as_bytes())
                    .as_ref(),
            );
            Frame::Mac {
                data,
                at,
                signature,
            }
        } else {
            ensure!(
                !matches!(event, Event::Ask { .. } | Event::Note { .. }),
                "signature requise"
            );
            Frame::Vps {
                event: event.clone(),
            }
        };
        Ok(serde_json::to_vec(&frame)?)
    }
    pub fn read(&self, bytes: &[u8], epoch: &str, seq: u64, state: &State) -> Result<Verified> {
        if seq <= self.legacy {
            return Ok(Verified {
                event: serde_json::from_slice(bytes)?,
                at: 0,
                phone: None,
            });
        }
        match serde_json::from_slice(bytes)? {
            Frame::Mac {
                data,
                at,
                signature,
            } => {
                verify(
                    &self.public,
                    format!("penelope.mac.v1/{epoch}/{seq}/{at}/{data}").as_bytes(),
                    &signature,
                )?;
                Ok(Verified {
                    event: serde_json::from_slice(&B64.decode(data)?)?,
                    at,
                    phone: None,
                })
            }
            Frame::Mobile { proof } => {
                let event = proof.verify(state.phone.as_deref())?;
                Ok(Verified {
                    event,
                    at: proof.at,
                    phone: Some(proof.key),
                })
            }
            Frame::Vps { event } => {
                // Un secours peut solder une prise orpheline, jamais lui attribuer une réponse.
                match &event {
                    Event::Start {
                        host: Host::Vps, ..
                    }
                    | Event::End {
                        answer: None,
                        metrics: None,
                        timeout: None,
                        ..
                    } => {}
                    Event::Expired { .. } | Event::Renew { .. } | Event::End { .. }
                        if state
                            .active
                            .get(event.id())
                            .is_some_and(|a| a.host == Host::Vps) => {}
                    _ => bail!("origine refusée"),
                }
                Ok(Verified {
                    event,
                    at: 0,
                    phone: None,
                })
            }
        }
    }
}

pub fn pinned() -> Result<Option<String>> {
    let Some(dir) = super::desktop::root() else {
        return Ok(None);
    };
    if dir.join("revoke.pending").try_exists()? {
        return Ok(None);
    }
    match fs::read_to_string(dir.join("phone.pub")) {
        Ok(raw) => {
            let pin = raw.trim();
            ensure!(
                B64.decode(pin).context("clé téléphone")?.len() == 32,
                "clé téléphone invalide"
            );
            Ok(Some(pin.into()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn identity() -> Identity {
        let key = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        let k = parse_key(key.as_ref()).unwrap();
        Identity {
            public: k.public_key().as_ref().to_vec(),
            signing: Some(k),
            legacy: 0,
        }
    }
    #[test]
    fn signed_body_and_pin_are_both_required() {
        let phone = identity();
        let key = B64.encode(&phone.public);
        let payload=B64.encode(json!({"op":"ask","text":"é\n📍","session":"ui-main","model":"demo/test","id":"ui-request"}).to_string());
        let at = now();
        let signature = B64.encode(
            phone
                .signing
                .unwrap()
                .sign(format!("penelope.sync.v1\n{at}\n{payload}").as_bytes())
                .as_ref(),
        );
        let mut proof = Phone {
            op: "signed".into(),
            key: key.clone(),
            at,
            payload,
            signature,
        };
        let mut s = State {
            phone: Some(key.clone()),
            ..State::default()
        };
        let event = proof.verify(Some(&key)).unwrap();
        let mac = identity();
        let frame = mac.encode(&event, Some(&proof), "epoch", 1).unwrap();
        assert_eq!(mac.read(&frame, "epoch", 1, &s).unwrap().event, event);
        s.apply(1, event.clone()).unwrap();
        assert!(s.apply(2, event).is_err());
        assert!(proof.verify(None).is_err());
        assert!(proof.verify(Some("autre")).is_err());
        proof.at += 1;
        assert!(proof.verify(Some(&key)).is_err());
        proof.at -= 1;
        proof.payload = B64.encode(b"{}");
        assert!(proof.verify(Some(&key)).is_err());
        assert!(fresh(now()));
        assert!(!fresh(now() - 310));
        assert!(!fresh(now() + 60));
    }
    #[test]
    fn replay_keeps_a_mac_timeout_and_does_not_queue_the_draft_again() {
        use penelope_companion::chat_status::ChatTimeout;
        let mac = identity();
        for reason in [
            ChatTimeout::FirstProgress,
            ChatTimeout::Idle,
            ChatTimeout::Limit,
        ] {
            let mut s = State::default();
            let id = String::from("a");
            s.apply(
                1,
                Event::Ask {
                    id: id.clone(),
                    session: "fil".into(),
                    text: "brouillon".into(),
                    model: None,
                },
            )
            .unwrap();
            let start = Event::Start {
                id: id.clone(),
                host: Host::Mac,
            };
            s.apply(2, start.clone()).unwrap();
            let event = Event::End {
                id: id.clone(),
                fence: 2,
                answer: None,
                metrics: None,
                timeout: Some(reason),
            };
            let unsigned = serde_json::to_vec(&Frame::Vps {
                event: event.clone(),
            })
            .unwrap();
            assert!(mac.read(&unsigned, "epoch", 3, &s).is_err());
            let frame = mac.encode(&event, None, "epoch", 3).unwrap();
            let restored = mac.read(&frame, "epoch", 3, &s).unwrap();
            s.apply(3, restored.event).unwrap();
            assert_eq!(s.timeouts[&id], reason);
            assert!(matches!(&s.requests[&id], Event::Ask { text, .. } if text == "brouillon"));
            assert!(s.pending.is_empty() && s.history.is_empty() && s.active.is_empty());
            assert!(s.apply(4, start).is_err());
        }
    }

    #[test]
    fn mac_authenticates_the_sequence_and_origin() {
        let mac = identity();
        let event = Event::Start {
            id: "ui-message".into(),
            host: Host::Mac,
        };
        let s = State::default();
        let frame = mac.encode(&event, None, "epoch", 2).unwrap();
        assert_eq!(mac.read(&frame, "epoch", 2, &s).unwrap().event, event);
        assert!(mac.read(&frame, "epoch", 3, &s).is_err());
        assert!(mac.read(&frame, "autre", 2, &s).is_err());
        let unsigned = serde_json::to_vec(&Frame::Vps {
            event: event.clone(),
        })
        .unwrap();
        assert!(mac.read(&unsigned, "epoch", 2, &s).is_err());
        let mut vps = identity();
        vps.signing = None;
        let note = Event::Note {
            id: "n".into(),
            session: DEVICE.into(),
            name: "phone".into(),
            value: None,
        };
        assert!(vps.encode(&note, None, "epoch", 3).is_err());
        assert!(
            mac.read(
                &serde_json::to_vec(&Frame::Vps { event: note }).unwrap(),
                "epoch",
                3,
                &s
            )
            .is_err()
        );
        let old = serde_json::to_vec(&event).unwrap();
        assert!(vps.read(&old, "epoch", 1, &s).is_err());
        vps.legacy = 1;
        assert_eq!(vps.read(&old, "epoch", 1, &s).unwrap().at, 0);
        assert!(vps.read(&old, "epoch", 2, &s).is_err());
    }
}
