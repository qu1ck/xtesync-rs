//! Crosspoint UDP discovery: send `hello` to port 8134, read the reply.
//!
//! Reply format (from `docs/webserver-endpoints.md`):
//! `crosspoint (on <hostname>);<websocket upload port>`
//!
//! A mock appends the [`MOCK_MARKER`] token and the HTTP port it is bound to, so a
//! non-privileged mock is reachable: `crosspoint (on host);81;mockdevice;8080`.
//!
//! The port in the reply is the websocket upload port **only**. A real device's HTTP
//! server is always on [`HTTP_PORT`] (80); nothing HTTP ever uses the reply port.

use anyhow::{Context as _, Result, bail};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use crate::config::Config;

pub const DISCOVERY_PORT: u16 = 8134;
pub const HELLO: &str = "hello";
/// The device's HTTP server always listens on this port. The port a discovery reply
/// carries is the websocket upload port; it is never an HTTP port.
pub const HTTP_PORT: u16 = 80;
/// A mock device appends this token to its reply, followed by the HTTP port its web
/// server is bound to. A real device sends neither, and is reached on [`HTTP_PORT`].
pub const MOCK_MARKER: &str = "mockdevice";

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
    /// WebSocket upload port from the reply; the device's HTTP server is on [`HTTP_PORT`] (80).
    pub ws_port: u16,
    /// The mock's bound HTTP port, reported after [`MOCK_MARKER`]. None for a real
    /// device, which is reached on [`HTTP_PORT`].
    pub http_port: Option<u16>,
    /// IP the reply came from — the HTTP host.
    pub ip: IpAddr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// Host the device HTTP server answers on: the IP the reply came from, or
    /// `manual_host`'s host.
    pub host: String,
    /// HTTP port to talk to. [`HTTP_PORT`] in production; `manual_host`'s explicit
    /// `host:port` overrides it, and tests inject the mock's ephemeral port.
    pub http_port: u16,
    /// Websocket upload port from the discovery reply, informational. None for a
    /// manual host, which carries no reply.
    pub ws_port: Option<u16>,
    pub via: Via,
}

/// Parses `crosspoint (on hostname);81` and the mock form
/// `crosspoint (on hostname);81;mockdevice;8080`. Returns None for anything else,
/// including a `mockdevice` token with no port.
pub fn parse_reply(msg: &str) -> Option<Discovered> {
    let rest = msg.strip_prefix("crosspoint (on ")?;
    let (hostname, tail) = rest.split_once(");")?;
    if hostname.is_empty() {
        return None;
    }
    let mut parts = tail.split(';');
    let ws_port = parts.next()?.trim().parse().ok()?;
    let mut http_port = None;
    match parts.next() {
        // A real device stops after the websocket port.
        None => {}
        Some(marker) if marker.trim() == MOCK_MARKER => {
            // The mock must report the port its web server is bound to.
            http_port = Some(parts.next()?.trim().parse().ok()?)
        }
        Some(_) => return None,
    }
    Some(Discovered {
        hostname: hostname.to_string(),
        ws_port,
        http_port,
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
/// A real device's web server always listens on [`HTTP_PORT`] (80), so discovery uses the
/// reply IP on 80; a mock reply reports its own bound HTTP port after [`MOCK_MARKER`] and
/// that port is used for the mock only. Production passes
/// `broadcast_targets(DISCOVERY_PORT)`; tests pass loopback targets so the broadcast never
/// reaches a real device on the LAN.
pub async fn resolve_device(
    cfg: &Config,
    targets: &[SocketAddr],
    timeout: Duration,
) -> Result<Resolved> {
    let found = discover(targets, timeout).await?;
    if let Some(d) = found.first() {
        let http_port = d.http_port.unwrap_or(HTTP_PORT);
        tracing::debug!(
            "discovery: using discovered {} http {http_port} ws {} hostname {}{}",
            d.ip,
            d.ws_port,
            d.hostname,
            if d.http_port.is_some() { " (mock)" } else { "" }
        );
        return Ok(Resolved {
            host: d.ip.to_string(),
            http_port,
            ws_port: Some(d.ws_port),
            via: Via::Discovery,
        });
    }
    if !cfg.device.manual_host.trim().is_empty() {
        let mh = cfg.device.manual_host.trim();
        // manual_host carries its own HTTP port when it is host:port
        // ("192.168.1.10:8080", "crosspoint.local:8080"); a bare host means the device
        // HTTP port, [`HTTP_PORT`]. A value with several colons is an IPv6 address with
        // no port.
        let (host, port) = match mh.rsplit_once(':') {
            Some((h, p))
                if !h.is_empty()
                    && !h.contains(':')
                    && !p.is_empty()
                    && p.parse::<u16>().is_ok() =>
            {
                (h.to_string(), p.parse::<u16>().expect("port checked"))
            }
            _ => (mh.to_string(), HTTP_PORT),
        };
        tracing::debug!("discovery: nothing answered, using device.manual_host {host}:{port}");
        return Ok(Resolved {
            host,
            http_port: port,
            ws_port: None,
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
    fn device_http_is_always_80_and_the_reply_port_is_websocket_only() {
        assert_eq!(HTTP_PORT, 80);
        assert_eq!(MOCK_MARKER, "mockdevice");
        // A reply advertising a non-80 port still means "talk HTTP to port 80".
        let r = parse_reply("crosspoint (on crosspoint.local);8135").unwrap();
        assert_eq!(r.ws_port, 8135);
        assert_eq!(r.http_port, None, "a real device reports no HTTP port");
    }

    #[test]
    fn parses_the_mock_reply_with_both_ports() {
        let r = parse_reply("crosspoint (on mockx4);8135;mockdevice;8080").unwrap();
        assert_eq!(r.hostname, "mockx4");
        assert_eq!(r.ws_port, 8135, "the websocket upload port comes first");
        assert_eq!(
            r.http_port,
            Some(8080),
            "the mock reports the port its web server is bound to"
        );
    }

    #[test]
    fn rejects_a_mock_marker_without_a_port() {
        assert!(parse_reply("crosspoint (on mockx4);81;mockdevice").is_none());
        assert!(parse_reply("crosspoint (on mockx4);81;mockdevice;port").is_none());
        assert!(parse_reply("crosspoint (on mockx4);81;extra").is_none());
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
