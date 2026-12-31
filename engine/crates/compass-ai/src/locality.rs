//! The locality guard: queries stay on this computer unless the person opted
//! in to a remote endpoint.
//!
//! Two checks, because a check at configuration time alone is not a guard:
//!
//! 1. [`precheck`] runs before a request is built. A unix socket is local by
//!    construction; a literal IP must be loopback; a host name is resolved and
//!    every address it resolves to must be loopback.
//! 2. [`GuardedResolver`] is the resolver of every agent the client builds, so
//!    the same rule is applied to the addresses ureq is about to connect to,
//!    on every connection. A name that resolved to `127.0.0.1` when the
//!    setting was saved and to a public address now is refused now.
//!
//! "Loopback" is [`std::net::IpAddr::is_loopback`] after
//! [`std::net::IpAddr::to_canonical`], so `127.0.0.0/8`, `::1` and an
//! IPv4-mapped `::ffff:127.x.y.z`. Nothing else counts: not a LAN address,
//! not `0.0.0.0`, not the machine's own public address. A model server on
//! another machine in the house is remote, and the opt-in says so.

use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};

use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

use crate::endpoint::Endpoint;

/// Whether queries may leave this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reach {
    /// Only loopback addresses and unix sockets. The default.
    #[default]
    LocalOnly,
    /// Anything, because the person turned on the setting worded
    /// [`crate::REMOTE_WARNING`].
    RemoteAllowed,
}

/// Why an endpoint was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LocalityError {
    /// It is, or resolves to, an address that is not this computer.
    #[error(
        "{host} is not on this computer ({address}), so Compass will not send it your queries. \
         To use it anyway, turn on \"Allow a remote AI endpoint\" in Compass's settings: \
         this sends your queries off this computer."
    )]
    Remote {
        /// The host as configured.
        host: String,
        /// The first address that is not loopback.
        address: IpAddr,
    },
    /// The host name resolved to nothing.
    #[error("{host} could not be found: {reason}")]
    Unresolved {
        /// The host as configured.
        host: String,
        /// What the resolver said.
        reason: String,
    },
}

/// Whether `ip` is this computer's loopback, IPv4-mapped forms included.
#[must_use]
pub fn is_loopback(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback()
}

/// Checks the addresses `host` resolved to under `reach`: every one must be
/// loopback unless remote is allowed. An empty list is refused, since there
/// is nothing to say it is local.
///
/// # Errors
///
/// [`LocalityError`] naming the first address that is not loopback.
pub fn check_addresses(
    host: &str,
    addresses: impl IntoIterator<Item = IpAddr>,
    reach: Reach,
) -> Result<(), LocalityError> {
    let mut any = false;
    for address in addresses {
        any = true;
        if reach == Reach::LocalOnly && !is_loopback(address) {
            return Err(LocalityError::Remote {
                host: host.to_owned(),
                address,
            });
        }
    }
    if any {
        Ok(())
    } else {
        Err(LocalityError::Unresolved {
            host: host.to_owned(),
            reason: "it has no addresses".to_owned(),
        })
    }
}

/// The check before a request: see the module docs. Resolves a host name, so
/// it blocks; a literal address or a unix socket does not.
///
/// # Errors
///
/// [`LocalityError`] when the endpoint is not local and `reach` does not
/// allow it, or its host cannot be resolved.
pub fn precheck(endpoint: &Endpoint, reach: Reach) -> Result<(), LocalityError> {
    let Endpoint::Http { base } = endpoint else {
        return Ok(());
    };
    let host = base.host_str().unwrap_or_default();
    match base.host() {
        Some(url::Host::Ipv4(ip)) => check_addresses(host, [IpAddr::V4(ip)], reach),
        Some(url::Host::Ipv6(ip)) => check_addresses(host, [IpAddr::V6(ip)], reach),
        Some(url::Host::Domain(name)) => {
            if reach == Reach::RemoteAllowed {
                return Ok(());
            }
            let port = base.port_or_known_default().unwrap_or(80);
            let addresses =
                (name, port)
                    .to_socket_addrs()
                    .map_err(|err| LocalityError::Unresolved {
                        host: host.to_owned(),
                        reason: err.to_string(),
                    })?;
            check_addresses(host, addresses.map(|address| address.ip()), reach)
        }
        None => Err(LocalityError::Unresolved {
            host: String::new(),
            reason: "the endpoint has no host".to_owned(),
        }),
    }
}

/// ureq's resolver with the locality rule applied to its answer.
#[derive(Debug, Default)]
pub struct GuardedResolver {
    reach: Reach,
    inner: DefaultResolver,
}

impl GuardedResolver {
    /// A resolver that enforces `reach`.
    #[must_use]
    pub fn new(reach: Reach) -> Self {
        Self {
            reach,
            inner: DefaultResolver::default(),
        }
    }
}

impl Resolver for GuardedResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addresses = self.inner.resolve(uri, config, timeout)?;
        let host = uri.host().unwrap_or_default();
        check_addresses(host, addresses.iter().map(SocketAddr::ip), self.reach)
            .map_err(|refused| refusal(&refused))?;
        Ok(addresses)
    }
}

/// The ureq error a refusal travels as. `PermissionDenied`, which the client
/// turns back into [`crate::AiError::NotLocal`]'s sentence.
fn refusal(refused: &LocalityError) -> ureq::Error {
    ureq::Error::Io(io::Error::new(
        io::ErrorKind::PermissionDenied,
        refused.to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn loopback_in_every_spelling_is_local() {
        assert!(is_loopback(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(is_loopback(IpAddr::V4(Ipv4Addr::new(127, 8, 9, 10))));
        assert!(is_loopback(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(is_loopback("::ffff:127.0.0.1".parse().unwrap()));
        assert!(!is_loopback("::ffff:192.168.1.2".parse().unwrap()));
        assert!(!is_loopback(IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
        assert!(!is_loopback(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 2))));
    }

    #[test]
    fn a_non_loopback_endpoint_is_refused_without_the_opt_in() {
        let remote = Endpoint::parse("http://192.0.2.7:8080").unwrap();
        assert!(matches!(
            precheck(&remote, Reach::LocalOnly),
            Err(LocalityError::Remote { .. })
        ));
        assert_eq!(precheck(&remote, Reach::RemoteAllowed), Ok(()));
        let v6 = Endpoint::parse("http://[2001:db8::1]:8080").unwrap();
        assert!(precheck(&v6, Reach::LocalOnly).is_err());
    }

    #[test]
    fn localhost_and_sockets_pass_without_the_opt_in() {
        for local in [
            "http://127.0.0.1:8080",
            "http://[::1]:8080",
            "http://localhost:11434",
            "unix:/run/llama.sock",
        ] {
            let endpoint = Endpoint::parse(local).unwrap();
            assert_eq!(precheck(&endpoint, Reach::LocalOnly), Ok(()), "{local}");
        }
    }

    /// The backstop: whatever passed the precheck, a connection to an
    /// address that is not loopback is refused by the resolver itself.
    #[test]
    fn the_resolver_refuses_a_remote_address_at_connect_time() {
        use ureq::unversioned::transport::time::Duration;
        let timeout = NextTimeout {
            after: Duration::NotHappening,
            reason: ureq::Timeout::Global,
        };
        let config = ureq::config::Config::default();
        let guard = GuardedResolver::new(Reach::LocalOnly);
        let remote: ureq::http::Uri = "http://192.0.2.1:8080/v1/models".parse().unwrap();
        let err = guard.resolve(&remote, &config, timeout).unwrap_err();
        assert!(
            matches!(&err, ureq::Error::Io(io) if io.kind() == io::ErrorKind::PermissionDenied)
        );
        let local: ureq::http::Uri = "http://127.0.0.1:8080/v1/models".parse().unwrap();
        assert!(guard.resolve(&local, &config, timeout).is_ok());
        let open = GuardedResolver::new(Reach::RemoteAllowed);
        assert!(open.resolve(&remote, &config, timeout).is_ok());
    }

    #[test]
    fn one_remote_address_among_loopback_ones_is_enough_to_refuse() {
        let mixed = [
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 1)),
        ];
        assert!(check_addresses("mixed.example", mixed, Reach::LocalOnly).is_err());
        assert!(check_addresses("nothing.example", [], Reach::RemoteAllowed).is_err());
    }
}
