//! Crosspoint UDP discovery: send `hello` to port 8134, read the reply.
//!
//! Reply format (from `docs/webserver-endpoints.md`):
//! `crosspoint (on <hostname>);<websocket upload port>`

use anyhow::{Context as _, Result, bail};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use crate::config::Config;

pub const DISCOVERY_PORT: u16 = 8134;
pub const HELLO: &str = "hello";

/// How a device was located.
#[derive(Debug, Clone, PartialEq)]
pub enum Via {
    Discovery,
    Manual,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Discovered {
    /// Hostname the device reported.
    pub hostname: String,
    /// WebSocket upload port from the reply (the HTTP server is port 80).
    pub ws_port: u16,
    /// IP the reply came from — the address to talk HTTP to.
    pub ip: IpAddr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub host: String,
    pub ws_port: u16,
    pub via: Via,
}

/// Parses `crosspoint (on hostname);81`. Returns None for anything else.
pub fn parse_reply(msg: &str) -> Option<Discovered> {
    let rest = msg.strip_prefix("crosspoint (on ")?;
    let (hostname, tail) = rest.split_once(");")?;
    if hostname.is_empty() {
        return None;
    }
    let ws_port = tail.trim().parse().ok()?;
    Some(Discovered {
        hostname: hostname.to_string(),
        ws_port,
        ip: IpAddr::from([0, 0, 0, 0]),
    })
}

/// Default broadcast targets: the global broadcast address on the discovery port.
pub fn broadcast_targets(port: u16) -> Vec<SocketAddr> {
    vec![SocketAddr::from(([255, 255, 255, 255], port))]
}

/// Sends `hello` to every target and collects distinct replies until `timeout`.
pub async fn discover(targets: &[SocketAddr], timeout: Duration) -> Result<Vec<Discovered>> {
    let std_sock =
        std::net::UdpSocket::bind(("0.0.0.0", 0)).context("binding UDP discovery socket")?;
    std_sock
        .set_broadcast(true)
        .context("enabling UDP broadcast")?;
    // tokio requires a non-blocking fd when adopting a std socket.
    std_sock
        .set_nonblocking(true)
        .context("setting UDP socket non-blocking")?;
    let sock = tokio::net::UdpSocket::from_std(std_sock).context("adopting UDP socket")?;

    for target in targets {
        // A target on an interface that does not support broadcast is skipped.
        match sock.send_to(HELLO.as_bytes(), target).await {
            Ok(_) => tracing::debug!("discovery: sent hello to {target}"),
            Err(e) => tracing::debug!("discovery: send to {target} failed: {e}"),
        }
    }

    let mut found: Vec<Discovered> = Vec::new();
    let mut buf = [0u8; 256];
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
            Ok(Ok((len, from))) => {
                let msg = String::from_utf8_lossy(&buf[..len]);
                if let Some(mut reply) = parse_reply(&msg) {
                    reply.ip = from.ip();
                    tracing::debug!("discovery: reply from {from}: {msg}");
                    if !found
                        .iter()
                        .any(|f| f.ip == reply.ip && f.ws_port == reply.ws_port)
                    {
                        found.push(reply);
                    }
                } else {
                    tracing::debug!(
                        "discovery: {len} bytes from {from}, not a crosspoint reply: {msg}"
                    );
                }
            }
            Ok(Err(e)) => return Err(e).context("receiving discovery reply"),
            Err(_) => break,
        }
    }
    tracing::debug!(
        "discovery: {timeout:?} elapsed, {} device(s) answered",
        found.len()
    );
    Ok(found)
}

/// Locates a device: UDP discovery on `targets` first, then `device.manual_host` from config.
/// Production passes `broadcast_targets(DISCOVERY_PORT)`; tests pass loopback targets so the
/// broadcast never reaches a real device on the LAN.
pub async fn resolve_device(
    cfg: &Config,
    targets: &[SocketAddr],
    timeout: Duration,
) -> Result<Resolved> {
    let found = discover(targets, timeout).await?;
    if let Some(d) = found.first() {
        tracing::debug!(
            "discovery: using discovered {}:{} hostname {}",
            d.ip,
            d.ws_port,
            d.hostname
        );
        return Ok(Resolved {
            host: d.ip.to_string(),
            ws_port: d.ws_port,
            via: Via::Discovery,
        });
    }
    if !cfg.device.manual_host.trim().is_empty() {
        let mh = cfg.device.manual_host.trim();
        // manual_host carries its own port when it is host:port ("192.168.1.10:8100",
        // "crosspoint.local:8080"); the device default is 81. A value with several
        // colons is an IPv6 address without a port.
        let (host, ws_port) = match mh.rsplit_once(':') {
            Some((h, p))
                if !h.is_empty()
                    && !h.contains(':')
                    && !p.is_empty()
                    && p.parse::<u16>().is_ok() =>
            {
                (h.to_string(), p.parse::<u16>().expect("port checked"))
            }
            _ => (mh.to_string(), 81),
        };
        tracing::debug!("discovery: nothing answered, using device.manual_host {host}:{ws_port}");
        return Ok(Resolved {
            host,
            ws_port,
            via: Via::Manual,
        });
    }
    bail!(
        "no Crosspoint device answered UDP `hello` on port {DISCOVERY_PORT}; \
         set device.manual_host in the config as a fallback"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_reply() {
        let r = parse_reply("crosspoint (on crosspoint.local);81").unwrap();
        assert_eq!(r.hostname, "crosspoint.local");
        assert_eq!(r.ws_port, 81);
    }

    #[test]
    fn rejects_malformed_replies() {
        assert!(parse_reply("hello").is_none());
        assert!(parse_reply("crosspoint (on );81").is_none());
        assert!(parse_reply("crosspoint (on host);port").is_none());
        assert!(parse_reply("other (on host);81").is_none());
    }

    #[test]
    fn broadcast_target_uses_discovery_port() {
        let t = broadcast_targets(8134);
        assert_eq!(t[0], SocketAddr::from(([255, 255, 255, 255], 8134)));
    }
}
