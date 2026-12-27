//! Politique commune à la découverte sans secret et aux connexions ultérieures.
//! La résolution et la création du client sont indissociables, sans redirection ni proxy.
use reqwest::{Client, ClientBuilder, Url};
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

pub const INVALID: &str = "Le serveur MCP doit être accessible sur Internet en HTTPS.";

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !v.is_private()
                && !v.is_loopback()
                && !v.is_link_local()
                && !v.is_documentation()
                && a != 0
                && a < 224
                && !matches!(
                    (a, b, c),
                    (100, 64..=127, _) | (192, 0, 0) | (192, 88, 99) | (198, 18..=19, _)
                )
        }
        // Espace global unicast, hors documentation, tunnels et plages spéciales.
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!(
                    (a, b),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

fn checked(host: &str, addrs: &[SocketAddr]) -> Result<ClientBuilder, &'static str> {
    if addrs.is_empty() || addrs.iter().any(|addr| !public(addr.ip())) {
        return Err(INVALID);
    }
    Ok(Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, addrs))
}

pub async fn pinned(url: &Url) -> Result<ClientBuilder, &'static str> {
    let host = url.host_str().ok_or(INVALID)?;
    let dns = host.trim_end_matches('.');
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
        || dns == "localhost"
        || dns.ends_with(".localhost")
        || dns.ends_with(".local")
        || dns.ends_with(".internal")
    {
        return Err(INVALID);
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let port = url.port_or_known_default().ok_or(INVALID)?;
    let addresses = if let Ok(ip) = bare.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        tokio::time::timeout(
            Duration::from_secs(4),
            tokio::net::lookup_host((bare, port)),
        )
        .await
        .map_err(|_| INVALID)?
        .map_err(|_| INVALID)?
        .collect()
    };
    checked(host, &addresses)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_address_must_be_public() {
        let public: SocketAddr = "8.8.8.8:443".parse().unwrap();
        assert!(checked("example.test", &[public]).is_ok());
        assert!(checked("example.test", &[]).is_err());
        for ip in [
            "127.0.0.1",
            "169.254.0.1",
            "192.168.0.32",
            "10.0.0.1",
            "172.31.0.1",
            "100.65.4.2",
            "::1",
            "::ffff:192.168.0.1",
            "fe80::4",
            "fd00::123",
            "64:ff9b::7f00:1",
            "2001:db8::1",
        ] {
            let address = SocketAddr::new(ip.parse().unwrap(), 443);
            assert!(checked("example.test", &[public, address]).is_err());
        }
    }
}
