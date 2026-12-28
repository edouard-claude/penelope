//! Préparation côté téléphone. Le Mac vérifie toujours le paquet et ses droits.
use crate::device::Method;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostRoute {
    Checking,
    Unpaired,
    Offline,
    Vps,
    CatchingUp,
    Mac,
    Control,
}
impl HostRoute {
    pub fn resolve(unpaired: bool, state: &str, control: bool) -> Self {
        if unpaired {
            return Self::Unpaired;
        }
        match state {
            "mac" if control => Self::Control,
            "mac" => Self::Mac,
            "catchup" => Self::CatchingUp,
            "vps" => Self::Vps,
            _ => Self::Offline,
        }
    }

    pub fn closes_settings(self, controlling: bool, commanding: bool, consulting: bool) -> bool {
        self != Self::Control && (controlling || (commanding && !(consulting && self == Self::Mac)))
    }

    pub fn prepare(
        self,
        name: &str,
        controlling: bool,
        in_call: bool,
    ) -> Result<Method, &'static str> {
        let method = Method::parse(name).ok_or("refused")?;
        if in_call {
            return Err("voice");
        }
        match self {
            Self::Control if controlling || method.is_command() => Ok(method),
            Self::Mac if method.needs_biometry() => Ok(method),
            Self::Control | Self::Mac => Err("denied"),
            Self::Checking => Err("checking"),
            Self::Unpaired => Err("pair"),
            Self::CatchingUp => Err("catchup"),
            Self::Vps | Self::Offline => Err("offline"),
        }
    }
}
impl Method {
    pub fn is_command(self) -> bool {
        self.needs_biometry() || self == Self::Command
    }
}

/// Réserve trois secondes à WebKit pour livrer une erreur après le délai ICE.
pub fn deadline_ms(document: bool, budget: i64) -> u32 {
    if document {
        770_000
    } else {
        budget.clamp(25_000, 48_000) as u32 - 3_000
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_local_route_can_request_a_method() {
        use HostRoute::*;
        for &method in Method::ALL {
            for route in [Checking, Unpaired, Offline, Vps, CatchingUp, Mac, Control] {
                for control in [false, true] {
                    let expected =
                        (control || method.needs_biometry() || method == Method::Command)
                            && (route == Control || (method.needs_biometry() && route == Mac));
                    assert_eq!(
                        route.prepare(method.wire(), control, false).is_ok(),
                        expected
                    );
                    assert_eq!(route.prepare(method.wire(), control, true), Err("voice"));
                }
            }
        }
        assert_eq!(Control.prepare("unknown", true, false), Err("refused"));
        assert_eq!(HostRoute::resolve(true, "mac", true), Unpaired);
        assert_eq!(HostRoute::resolve(false, "unknown", true), Offline);
        assert!(Mac.closes_settings(true, false, false));
        assert!(!Mac.closes_settings(false, true, true));
        assert!(Vps.closes_settings(false, true, true));
    }
    #[test]
    fn deadline_is_bounded() {
        assert_eq!(deadline_ms(false, i64::MIN), 22_000);
        assert_eq!(deadline_ms(false, i64::MAX), 45_000);
        assert_eq!(deadline_ms(false, 30_000), 27_000);
        assert_eq!(deadline_ms(true, 0), 770_000);
    }
}
