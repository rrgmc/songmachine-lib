//! Advertising and finding a service on the local network over mDNS.
//!
//! Moved out of KaraokeMachine's `km_api::discover` so that its library server and PianoMachine's
//! share one policy. It enters under the two-applications rule because PianoMachine adopts it in
//! milestone 8 of KaraokeMachine's library-server plan. Nothing here knows what the service is: the DNS-SD service type, the default
//! port, the fallback instance name and the environment variable that declines mDNS are all in the
//! [`Service`] the application passes in. So are the TXT records it publishes, past the three this
//! crate reads back: `id`, `name` and `url`.
//!
//! - [`Advert`] publishes a service and withdraws it on drop; [`advert_action`] decides when a
//!   change of address or name is worth re-publishing for.
//! - [`browse`] is a one-shot look, and [`watch::Watcher`] keeps a browse open for the life of the
//!   process. Both merge announcements in [`watch::Registry`], one row per instance id.
//! - [`sighting_url`] picks the address to use, trusting a shape-checked `url` TXT record over the
//!   announced addresses.
//! - [`known`] remembers the one service this device talks to, and [`known::choose`] decides where
//!   it is now: the id is the identity and the address is a cache.
//!
//! **One function opens every mDNS daemon**, and it answers `None` when the [`Service`]'s opt-out
//! variable is set. `mdns_sd::ServiceDaemon::new` binds UDP `0.0.0.0:5353` and `[::]:5353`, which
//! Windows answers with a firewall dialog keyed on the image path, so a checkout that relinks
//! constantly is asked again for every build. The browse, the watcher and the advert all go through
//! it, so a program inherits the switch without a flag of its own.
//!
//! **No test may open a daemon**, for the same reason: every test here drives the pure halves.

pub mod known;
pub mod watch;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Mutex;

/// What an application advertises itself as, and how it is reached.
///
/// Every function that touches the network takes one, so the service type and the opt-out live in
/// one constant in the application rather than in each call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Service {
    /// The DNS-SD service type, fully qualified: `_example._tcp.local.`.
    pub service_type: &'static str,
    /// The port a typed address without one is given. See [`known::normalize`].
    pub default_port: u16,
    /// The instance name advertised when the configured one is blank. See [`instance_label`].
    pub fallback_name: &'static str,
    /// The environment variable that declines the multicast socket, or `None` for no opt-out.
    ///
    /// Any value but `0` counts as yes, so `NAME=1` declines and `NAME=0` is an explicit no. See
    /// [`declined_by`].
    pub opt_out_var: Option<&'static str>,
}

impl Service {
    /// Whether this process was told to open no mDNS daemon.
    ///
    /// **Read once per variable and held.** [`watch::Watcher::poke`] opens a daemon again on every
    /// rescan and an advertiser retries on a timer, so the question is asked repeatedly and one run
    /// has to answer it the same way throughout.
    #[must_use]
    pub fn mdns_declined(&self) -> bool {
        let Some(variable) = self.opt_out_var else {
            return false;
        };
        static READ: Mutex<Vec<(&'static str, bool)>> = Mutex::new(Vec::new());
        let mut read = READ.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((_, declined)) = read.iter().find(|(name, _)| *name == variable) {
            return *declined;
        }
        let declined = declined_by(std::env::var_os(variable).as_deref());
        read.push((variable, declined));
        declined
    }
}

/// What an opt-out variable's value means, apart from the process it is read from.
///
/// Set and not `0` is yes; absent or `0` is no. Set and empty is set: this is a switch, not a value.
/// Separate from [`Service::mdns_declined`] so the rule is a unit test rather than a mutation of the
/// environment, which this edition makes `unsafe` and a threaded test harness makes a race.
#[must_use]
pub fn declined_by(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|value| value != "0")
}

/// The one place that opens an mDNS daemon.
///
/// `None` where there will be no mDNS, and the two reasons are deliberately one state: a network
/// with multicast blocked answers an empty list, and so does a run that declined the socket. A
/// caller that needs to tell them apart asks [`Service::mdns_declined`].
fn daemon(service: &Service) -> Option<mdns_sd::ServiceDaemon> {
    if service.mdns_declined() {
        tracing::debug!(variable = service.opt_out_var, "not opening an mDNS daemon");
        return None;
    }
    match mdns_sd::ServiceDaemon::new() {
        Ok(daemon) => Some(daemon),
        Err(error) => {
            tracing::debug!(%error, "cannot open an mDNS daemon on this network");
            None
        }
    }
}

/// A fresh instance id: eight random bytes as sixteen hex digits.
///
/// Random rather than derived from the hostname or a MAC address: two hosts on one LAN can share a
/// hostname, and a MAC is an identifier the owner did not agree to broadcast. The application
/// persists whatever this returns, so it is generated once in the host's life.
///
/// # Panics
///
/// If the operating system will not produce entropy. A host that cannot name itself has nothing to
/// advertise, so there is no degraded answer to return.
#[must_use]
pub fn new_instance_id() -> String {
    let mut bytes = [0_u8; 8];
    getrandom::fill(&mut bytes).expect("the OS must be able to produce entropy for an instance id");
    let mut hex = String::with_capacity(16);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

// -------------------------------------------------------------------------------------------------
// Names.
// -------------------------------------------------------------------------------------------------

/// The longest name that can be advertised.
///
/// **63 bytes, the DNS label limit.** A DNS-SD instance name is one label, and [`Advert::start`]
/// makes the name into exactly that. Bytes and not characters, because that is what the limit
/// counts.
pub const MAX_NAME_BYTES: usize = 63;

/// Reduces a typed name to something that can be advertised, or `None` for nothing usable.
///
/// The **writer's** half of the naming rules. Trimmed, cut to [`MAX_NAME_BYTES`] on a character
/// boundary so a multi-byte name is never cut into invalid UTF-8, and `None` for a name that is
/// only whitespace, which is a refusal worth making at the point somebody types it.
#[must_use]
pub fn tidy_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut end = trimmed.len().min(MAX_NAME_BYTES);
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    // Trimmed again: cutting mid-name can leave a trailing space.
    let cut = trimmed[..end].trim_end();
    (!cut.is_empty()).then(|| cut.to_owned())
}

/// What to show for a name that came off the wire, or `None` when there is nothing worth showing.
///
/// The **reader's** half. A hand-edited settings file can still put a blank name on the wire, and
/// every client needs one answer for that: fall back to the address rather than draw an empty
/// heading.
#[must_use]
pub fn display_name(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Makes a name safe for a DNS-SD instance label.
///
/// UTF-8 is allowed, but a dot would split the name into two labels and an empty label is invalid.
/// Everything else is left alone, so "Sala de Estar" stays readable on a phone. A name with nothing
/// left in it becomes `fallback`.
#[must_use]
pub fn instance_label(name: &str, fallback: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| match character {
            '.' => '-',
            other if other.is_control() => '-',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

// -------------------------------------------------------------------------------------------------
// Advertising.
// -------------------------------------------------------------------------------------------------

/// Why advertising failed.
#[derive(Debug, Clone, thiserror::Error)]
pub enum AdvertError {
    /// The mDNS daemon could not start or could not register the service.
    #[error("mDNS advertisement failed: {0}")]
    Mdns(String),
    /// There is no address to advertise.
    #[error("no reachable address to advertise")]
    NoAddress,
    /// This process was told to open no mDNS daemon. See [`Service::opt_out_var`].
    #[error("mDNS declined by the environment")]
    Declined,
}

/// A live mDNS advertisement.
///
/// Withdrawn on drop, so a host that shuts down cleanly stops appearing in a list instead of
/// lingering until the record's TTL runs out.
pub struct Advert {
    daemon: mdns_sd::ServiceDaemon,
    fullname: String,
}

impl std::fmt::Debug for Advert {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Advert")
            .field("fullname", &self.fullname)
            .finish_non_exhaustive()
    }
}

impl Advert {
    /// Starts advertising.
    ///
    /// `name` is the instance label a list shows, `id` the instance id, which also names the host
    /// record. `txt` is published as given: put `id`, `name` and `url` in it for [`browse`] and
    /// [`watch::Watcher`] to read back, and keep the set small enough for one packet. `addresses`
    /// are the ones to publish, best first.
    ///
    /// # Errors
    ///
    /// [`AdvertError::NoAddress`] for an empty `addresses`, checked before any socket is opened,
    /// [`AdvertError::Declined`] where the opt-out variable is set, and [`AdvertError::Mdns`] where
    /// the daemon would not open or register.
    pub fn start(
        service: &Service,
        name: &str,
        id: &str,
        txt: &[(String, String)],
        addresses: &[IpAddr],
        port: u16,
    ) -> Result<Self, AdvertError> {
        if addresses.is_empty() {
            return Err(AdvertError::NoAddress);
        }
        if service.mdns_declined() {
            return Err(AdvertError::Declined);
        }
        let daemon = daemon(service)
            .ok_or_else(|| AdvertError::Mdns("the daemon would not open".to_owned()))?;

        // The instance name is what a list shows, so it is the name and not the id. The id goes in
        // TXT, where a client can recognize the host after somebody renames it.
        let instance = instance_label(name, service.fallback_name);
        let host = format!("{}.local.", instance_label(id, service.fallback_name));

        let info =
            mdns_sd::ServiceInfo::new(service.service_type, &instance, &host, addresses, port, txt)
                .map_err(|error| AdvertError::Mdns(error.to_string()))?;
        let fullname = info.get_fullname().to_owned();
        daemon
            .register(info)
            .map_err(|error| AdvertError::Mdns(error.to_string()))?;
        tracing::info!(service = %fullname, "advertising over mDNS");
        Ok(Self { daemon, fullname })
    }

    /// The service's full DNS-SD name.
    #[must_use]
    pub fn fullname(&self) -> &str {
        &self.fullname
    }
}

impl Drop for Advert {
    fn drop(&mut self) {
        // Best effort, and not waited on: blocking a shutdown on a multicast round trip to announce
        // our own departure is not a trade worth making.
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

/// The addresses to advertise, from base URLs of the form `http://<address>:<port>[/...]`.
///
/// Order is kept, so the first stays the best. Loopback and anything that is not a socket address
/// are dropped.
#[must_use]
pub fn advertisable_addresses(urls: &[String]) -> Vec<IpAddr> {
    urls.iter()
        .filter_map(|url| {
            let rest = url.strip_prefix("http://")?;
            let authority = rest.split('/').next()?;
            authority.parse::<SocketAddr>().ok().map(|addr| addr.ip())
        })
        .filter(|ip| !ip.is_loopback())
        .collect()
}

/// What an advertiser should do about the addresses it has just been handed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdvertAction {
    /// Nothing has changed. Leave whatever is up alone.
    Keep,
    /// Take the advertisement down: there is no longer anything reachable to point it at.
    Withdraw,
    /// Take down whatever is up, and publish this name and these addresses instead.
    Publish(String, Vec<IpAddr>),
}

/// Decides what to do, given what is published and what should be.
///
/// **The tail is compared as a set and the head in place.** A second interface coming up can
/// reorder the ranked list without changing anything anybody can reach, and re-registering for that
/// would send a goodbye and a fresh announcement every time interfaces flap. The first address is
/// exempt because it is what the `url` TXT record publishes, so moving it is a change of published
/// fact. **The name is compared in place** for the same reason: it is published as the `name`
/// record and the instance label, so a rename must re-publish.
#[must_use]
pub fn advert_action(
    published: Option<(&str, &[IpAddr])>,
    wanted: (&str, &[IpAddr]),
) -> AdvertAction {
    let (wanted_name, wanted) = wanted;
    let republish = || AdvertAction::Publish(wanted_name.to_owned(), wanted.to_vec());
    match published {
        // Not advertising. Start, unless there is still nothing to say.
        None if wanted.is_empty() => AdvertAction::Keep,
        None => republish(),
        // Advertising, but the address has gone: better to vanish than to keep answering for an
        // address nobody can reach.
        Some(_) if wanted.is_empty() => AdvertAction::Withdraw,
        Some((current_name, current)) => {
            if current_name != wanted_name || current.first() != wanted.first() {
                return republish();
            }
            let mut current: Vec<IpAddr> = current.to_vec();
            let mut next = wanted.to_vec();
            current.sort_unstable();
            next.sort_unstable();
            if current == next {
                AdvertAction::Keep
            } else {
                republish()
            }
        }
    }
}

// -------------------------------------------------------------------------------------------------
// Finding.
// -------------------------------------------------------------------------------------------------

/// How good an IPv4 address is as the one to reach a host on, judged by the number alone. Lower is
/// better.
///
/// Home ranges first (`192.168/16`, then `10/8`, then `172.16/12`, where Docker and Hyper-V tend to
/// sit), and anything else last. An application that knows interface names can rank better; a
/// client holding an mDNS answer has only the number.
#[must_use]
pub fn rank_of_address(ip: Ipv4Addr) -> u32 {
    match ip.octets() {
        [192, 168, _, _] => 0,
        [10, _, _, _] => 1,
        [172, second, _, _] if (16..=31).contains(&second) => 2,
        _ => 3,
    }
}

/// A service seen advertising itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sighting {
    /// Its name, what a list shows.
    pub name: String,
    /// Its instance id, from TXT. Stable across a rename, which the name is not.
    pub id: Option<String>,
    /// The base URL to talk to it on: `http://192.168.1.5:8177`.
    pub url: String,
}

/// The address to talk to a sighted service on.
///
/// **The `url` TXT record wins when there is one**, because it is the host's own answer, reached
/// with the interface names an A record does not carry. Failing one, the best-ranked announced
/// address by [`rank_of_address`], ties broken by octets so that repeated looks agree.
///
/// **A TXT record is shape-checked before it is trusted, and only shape-checked.** It has to be
/// `http://<IPv4>:<port>`, not loopback: a hostname would send a client wherever DNS decides, and
/// another scheme would let an advertisement redirect it elsewhere. It is deliberately not required
/// to be one of the announced addresses: `mdns-sd` sends only the addresses on the subnet a packet
/// leaves by, so a client legitimately never sees the A record for the address the host picked.
#[must_use]
pub fn sighting_url(txt_url: Option<&str>, addresses: &[Ipv4Addr], port: u16) -> Option<String> {
    if let Some(url) = txt_url {
        if let Some(rest) = url.strip_prefix("http://")
            && let Ok(socket) = rest.parse::<SocketAddr>()
            && socket.is_ipv4()
            && !socket.ip().is_loopback()
        {
            return Some(url.to_owned());
        }
        tracing::debug!(%url, "ignoring an advertised url that is not http://<IPv4>:<port>");
    }
    let best = addresses
        .iter()
        .min_by_key(|ip| (rank_of_address(**ip), ip.octets()))?;
    Some(format!("http://{best}:{port}"))
}

/// One resolved announcement, reduced to what a sighting is built from.
///
/// A plain struct rather than an `mdns_sd` type so the merge in [`watch::Registry`] is testable
/// against awkward announcement orders with no network.
#[derive(Debug, Clone, Default)]
pub struct Announcement {
    /// What identifies the service across its announcements: the `id` TXT record, or the DNS-SD
    /// fullname when there is none.
    pub key: String,
    /// The DNS-SD fullname this one arrived under. Kept even when it is not the key, because a
    /// removal carries nothing else.
    pub fullname: String,
    /// Its name.
    pub name: Option<String>,
    /// Its instance id, from the `id` TXT record.
    pub id: Option<String>,
    /// The `url` TXT record, unchecked. [`sighting_url`] decides whether to believe it.
    pub url: Option<String>,
    /// The addresses this announcement carried: only the ones on the interface it left by.
    pub addresses: Vec<Ipv4Addr>,
    /// The port from the SRV record.
    pub port: u16,
}

impl Announcement {
    /// Reads one off the wire.
    fn from_resolved(info: &mdns_sd::ResolvedService) -> Self {
        let property = |key: &str| {
            info.get_property_val_str(key)
                .map(std::borrow::ToOwned::to_owned)
        };
        let id = property("id");
        Self {
            key: id.clone().unwrap_or_else(|| info.get_fullname().to_owned()),
            fullname: info.get_fullname().to_owned(),
            // TXT carries the name too, and is preferred because DNS-SD escaping mangles a name with
            // a dot or a space in it.
            name: property("name").or_else(|| {
                Some(info.get_fullname().split_once('.').map_or_else(
                    || info.get_fullname().to_owned(),
                    |(first, _)| first.to_owned(),
                ))
            }),
            id,
            url: property("url"),
            // IPv4 only, matching what a home network routes without anybody having thought about it.
            addresses: info.get_addresses_v4().into_iter().collect(),
            port: info.get_port(),
        }
    }
}

/// Every instance of `service` advertising itself on this network right now.
///
/// **It waits the whole timeout and collects**: a person being shown a list wants it complete.
/// **Blocking**, because `mdns-sd` is a `recv_timeout` loop; call it under `spawn_blocking` from an
/// async context. One row per instance id, every announcement folded in, sorted by name. The merge
/// is [`watch::Registry`]'s; this owns only the waiting.
///
/// No mDNS (a locked-down network, a container, a declined socket) answers an empty list.
#[must_use]
pub fn browse(service: &Service, timeout: std::time::Duration) -> Vec<Sighting> {
    let Some(daemon) = daemon(service) else {
        return Vec::new();
    };
    let Ok(receiver) = daemon.browse(service.service_type) else {
        let _ = daemon.shutdown();
        return Vec::new();
    };

    let mut registry = watch::Registry::new();
    let deadline = std::time::Instant::now() + timeout;
    while let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) {
        let Ok(event) = receiver.recv_timeout(remaining) else {
            break;
        };
        match event {
            mdns_sd::ServiceEvent::ServiceResolved(info) => {
                registry.observe_at(
                    Announcement::from_resolved(&info),
                    std::time::Instant::now(),
                );
            }
            mdns_sd::ServiceEvent::ServiceRemoved(_, fullname) => {
                registry.removed_at(&fullname, std::time::Instant::now());
            }
            _ => {}
        }
    }
    let _ = daemon.shutdown();
    registry.sightings()
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    const PORT: u16 = 8177;

    const SERVICE: Service = Service {
        service_type: "_example._tcp.local.",
        default_port: PORT,
        fallback_name: "example",
        opt_out_var: None,
    };

    /// The variable's rule, read off values rather than off this process.
    #[test]
    fn any_value_but_zero_declines_the_multicast_socket() {
        assert!(!declined_by(None), "unset asks for mDNS");
        assert!(!declined_by(Some(OsStr::new("0"))), "0 is an explicit no");
        assert!(declined_by(Some(OsStr::new("1"))));
        assert!(declined_by(Some(OsStr::new("yes"))));
        assert!(
            declined_by(Some(OsStr::new(""))),
            "set and empty is set: this is a switch rather than a value"
        );
    }

    #[test]
    fn a_service_with_no_opt_out_variable_is_never_declined() {
        assert!(!SERVICE.mdns_declined());
    }

    #[test]
    fn instance_ids_are_random_and_hex() {
        let first = new_instance_id();
        let second = new_instance_id();
        assert_ne!(first, second);
        assert_eq!(first.len(), 16);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn a_name_with_dots_does_not_split_into_dns_labels() {
        assert_eq!(instance_label("Sala.de.Estar", "example"), "Sala-de-Estar");
    }

    #[test]
    fn accented_names_survive_because_dns_sd_allows_them() {
        assert_eq!(
            instance_label("Música da Sala", "example"),
            "Música da Sala"
        );
    }

    #[test]
    fn an_empty_name_falls_back_to_something_findable() {
        assert_eq!(instance_label("   ", "example"), "example");
        assert_eq!(instance_label("", "example"), "example");
    }

    #[test]
    fn a_typed_name_is_trimmed_and_a_blank_one_is_refused() {
        assert_eq!(tidy_name("  Living Room  ").as_deref(), Some("Living Room"));
        assert_eq!(tidy_name("   "), None);
        assert_eq!(tidy_name(""), None);
    }

    #[test]
    fn cutting_a_long_name_never_splits_a_character() {
        // 63 is odd, so a string of two-byte characters lands mid-character at the limit, and
        // slicing there would panic rather than produce a short name.
        let long = "ê".repeat(100);
        let tidied = tidy_name(&long).expect("usable");
        assert!(tidied.len() <= MAX_NAME_BYTES);
        assert!(tidied.chars().all(|c| c == 'ê'));
    }

    #[test]
    fn a_service_that_advertises_no_name_is_shown_by_its_address_instead() {
        assert_eq!(display_name(""), None);
        assert_eq!(display_name("   "), None);
        assert_eq!(display_name(" Living Room "), Some("Living Room"));
    }

    /// The four transitions, and they are the whole of the advertiser's policy.
    #[test]
    fn the_advertiser_publishes_withdraws_and_otherwise_leaves_well_alone() {
        let one: IpAddr = Ipv4Addr::new(192, 168, 1, 5).into();
        let two: IpAddr = Ipv4Addr::new(10, 0, 0, 9).into();
        let name = "Living Room";

        // Nothing advertised and nothing to advertise: a network that has not come up yet.
        assert_eq!(advert_action(None, (name, &[])), AdvertAction::Keep);
        // ...and the moment it does come up.
        assert_eq!(
            advert_action(None, (name, &[one])),
            AdvertAction::Publish(name.to_owned(), vec![one])
        );
        // Steady state.
        assert_eq!(
            advert_action(Some((name, &[one])), (name, &[one])),
            AdvertAction::Keep
        );
        // A lease that moved the host.
        assert_eq!(
            advert_action(Some((name, &[one])), (name, &[two])),
            AdvertAction::Publish(name.to_owned(), vec![two])
        );
        // The cable came out.
        assert_eq!(
            advert_action(Some((name, &[one])), (name, &[])),
            AdvertAction::Withdraw
        );
    }

    /// A rename is published twice, as the `name` record and the instance label, so it re-publishes
    /// even though no address moved.
    #[test]
    fn renaming_republishes_even_though_the_addresses_did_not_move() {
        let one: IpAddr = Ipv4Addr::new(192, 168, 1, 5).into();
        assert_eq!(
            advert_action(Some(("Living Room", &[one])), ("Kitchen", &[one])),
            AdvertAction::Publish("Kitchen".to_owned(), vec![one])
        );
        assert_eq!(advert_action(None, ("Kitchen", &[])), AdvertAction::Keep);
    }

    /// Reordering the tail is not a change. Moving the head is.
    #[test]
    fn reordering_the_tail_is_not_a_change_but_moving_the_head_is() {
        let one: IpAddr = Ipv4Addr::new(192, 168, 1, 5).into();
        let two: IpAddr = Ipv4Addr::new(10, 0, 0, 9).into();
        let three: IpAddr = Ipv4Addr::new(172, 17, 0, 1).into();
        let name = "Living Room";

        assert_eq!(
            advert_action(Some((name, &[one, two, three])), (name, &[one, three, two])),
            AdvertAction::Keep
        );
        assert_eq!(
            advert_action(Some((name, &[one, two])), (name, &[two, one])),
            AdvertAction::Publish(name.to_owned(), vec![two, one])
        );
        assert_eq!(
            advert_action(Some((name, &[one, two])), (name, &[one])),
            AdvertAction::Publish(name.to_owned(), vec![one])
        );
    }

    #[test]
    fn advertisable_addresses_come_from_the_urls_in_order() {
        let urls = [
            "http://192.168.1.42:8177".to_owned(),
            "http://10.0.0.7:8177/".to_owned(),
            "http://127.0.0.1:8177".to_owned(),
            "http://example.test:8177".to_owned(),
        ];
        assert_eq!(
            advertisable_addresses(&urls),
            [
                IpAddr::V4(Ipv4Addr::new(192, 168, 1, 42)),
                IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7)),
            ]
        );
    }

    /// Refusing is better than registering a service pointing at 127.0.0.1, and the refusal comes
    /// before any socket is opened, so this test binds nothing.
    #[test]
    fn nothing_to_advertise_is_refused_before_a_socket_is_opened() {
        assert!(advertisable_addresses(&["http://127.0.0.1:8177".to_owned()]).is_empty());
        assert!(matches!(
            Advert::start(&SERVICE, "Living Room", "abc", &[], &[], PORT),
            Err(AdvertError::NoAddress)
        ));
    }

    #[test]
    fn a_lan_address_outranks_a_virtual_range() {
        let lan = rank_of_address(Ipv4Addr::new(192, 168, 1, 42));
        assert!(lan < rank_of_address(Ipv4Addr::new(10, 0, 0, 7)));
        assert!(
            rank_of_address(Ipv4Addr::new(10, 0, 0, 7))
                < rank_of_address(Ipv4Addr::new(172, 17, 0, 1))
        );
        assert!(
            rank_of_address(Ipv4Addr::new(172, 17, 0, 1))
                < rank_of_address(Ipv4Addr::new(203, 0, 113, 9))
        );
        assert_eq!(
            rank_of_address(Ipv4Addr::new(172, 32, 0, 1)),
            3,
            "outside 172.16/12"
        );
    }

    /// The case a client cannot get right on its own, and the reason `url` is advertised at all.
    #[test]
    fn the_advertised_url_beats_an_address_that_only_looks_better() {
        // A VirtualBox host-only adapter and a Wi-Fi card on a phone hotspot. On numbers alone the
        // VirtualBox one wins.
        let addresses = [
            Ipv4Addr::new(192, 168, 56, 1),
            Ipv4Addr::new(172, 20, 10, 3),
        ];
        assert_eq!(
            sighting_url(Some("http://172.20.10.3:8177"), &addresses, PORT),
            Some("http://172.20.10.3:8177".to_owned())
        );
        // Without the record the numbers decide, and they are wrong: the cost of not advertising one.
        assert_eq!(
            sighting_url(None, &addresses, PORT),
            Some("http://192.168.56.1:8177".to_owned())
        );
    }

    #[test]
    fn without_an_advertised_url_the_best_ranked_address_is_used() {
        let addresses = [
            Ipv4Addr::new(172, 17, 0, 1),
            Ipv4Addr::new(192, 168, 1, 42),
            Ipv4Addr::new(10, 0, 0, 7),
        ];
        assert_eq!(
            sighting_url(None, &addresses, PORT),
            Some("http://192.168.1.42:8177".to_owned())
        );
        assert_eq!(sighting_url(None, &[], PORT), None);
    }

    /// A TXT record is written by whoever is on the network, so it is shape-checked before it is
    /// believed. Every one of these falls back to the addresses rather than being followed.
    #[test]
    fn an_advertised_url_that_is_not_a_plain_http_address_is_not_followed() {
        let addresses = [Ipv4Addr::new(192, 168, 1, 42)];
        let fallback = Some("http://192.168.1.42:8177".to_owned());
        for bad in [
            "https://evil.example.com/",
            "http://evil.example.com:8177",
            "http://192.168.1.9",
            "http://127.0.0.1:8177",
            "http://[::1]:8177",
            "",
            "not a url at all",
        ] {
            assert_eq!(
                sighting_url(Some(bad), &addresses, PORT),
                fallback,
                "{bad} should not have been followed"
            );
        }
    }
}
