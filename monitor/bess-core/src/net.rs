//! The Pi's network addresses, for System ("IP address") and Service
//! ("Network: IP address per interface"; D14 §3.5, §3.6): the addresses a
//! laptop can open the dashboard on.
//!
//! Read with `if-addrs` (DD-107) when a page asks; there is no task for it.
//! Kept: interfaces that are up, without loopback and without IPv6
//! link-local (`fe80::`, which every interface has and which needs a zone to
//! use). IPv4 link-local (`169.254.x.x`) stays: a laptop on a direct cable
//! without DHCP ends up there.

use std::net::IpAddr;

/// One address of one interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// The interface name, such as `eth0` or `wlan0`.
    pub interface: String,
    /// The address.
    pub ip: IpAddr,
}

/// The addresses of this computer, as [`select`] keeps them.
///
/// # Errors
///
/// The OS cannot list its interfaces.
pub fn addresses() -> std::io::Result<Vec<Address>> {
    let list = if_addrs::get_if_addrs()?;
    Ok(select(
        list.into_iter().map(|i| (i.is_oper_up(), i.ip(), i.name)),
    ))
}

/// Keeps the useful addresses of `(up, ip, interface)`, sorted by
/// interface, IPv4 before IPv6.
#[must_use]
pub fn select(list: impl IntoIterator<Item = (bool, IpAddr, String)>) -> Vec<Address> {
    let mut kept: Vec<Address> = list
        .into_iter()
        .filter(|(up, ip, _)| {
            *up && !ip.is_loopback() && !matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local())
        })
        .map(|(_, ip, interface)| Address { interface, ip })
        .collect();
    kept.sort_by(|a, b| {
        (&a.interface, a.ip.is_ipv6(), a.ip).cmp(&(&b.interface, b.ip.is_ipv6(), b.ip))
    });
    kept.dedup();
    kept
}

/// One line for System: `192.168.1.20 (eth0) · 10.0.0.5 (wlan0)`, or "no
/// network". Only the IPv4 addresses when there are any (they fit the line
/// and are what a laptop types); else the IPv6 ones.
#[must_use]
pub fn summary(addresses: &[Address]) -> String {
    if addresses.is_empty() {
        return "no network".to_owned();
    }
    let v4 = addresses.iter().any(|a| a.ip.is_ipv4());
    addresses
        .iter()
        .filter(|a| !v4 || a.ip.is_ipv4())
        .map(|a| format!("{} ({})", a.ip, a.interface))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// One row per interface for Service: the name and its addresses.
#[must_use]
pub fn per_interface(addresses: &[Address]) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Vec::new();
    for a in addresses {
        match rows.last_mut() {
            Some((name, ips)) if *name == a.interface => {
                ips.push_str(", ");
                ips.push_str(&a.ip.to_string());
            }
            _ => rows.push((a.interface.clone(), a.ip.to_string())),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn list() -> Vec<(bool, IpAddr, String)> {
        vec![
            (true, ip("fe80::1"), "wlan0".into()),
            (true, ip("10.0.0.5"), "wlan0".into()),
            (true, ip("2001:db8::5"), "wlan0".into()),
            (true, ip("127.0.0.1"), "lo".into()),
            (true, ip("::1"), "lo".into()),
            (false, ip("192.168.7.1"), "usb0".into()),
            (true, ip("169.254.10.20"), "eth0".into()),
            (true, ip("10.0.0.5"), "wlan0".into()),
        ]
    }

    #[test]
    fn keeps_what_a_laptop_can_reach() {
        let kept = select(list());
        let shown: Vec<(&str, String)> = kept
            .iter()
            .map(|a| (a.interface.as_str(), a.ip.to_string()))
            .collect();
        assert_eq!(
            shown,
            [
                ("eth0", "169.254.10.20".to_owned()),
                ("wlan0", "10.0.0.5".to_owned()),
                ("wlan0", "2001:db8::5".to_owned()),
            ],
            "no loopback, no fe80::, nothing down, no duplicate; IPv4 first"
        );
    }

    #[test]
    fn summary_and_rows_per_interface() {
        let kept = select(list());
        assert_eq!(summary(&kept), "169.254.10.20 (eth0) · 10.0.0.5 (wlan0)");
        let v6_only: Vec<Address> = kept.into_iter().filter(|a| a.ip.is_ipv6()).collect();
        assert_eq!(summary(&v6_only), "2001:db8::5 (wlan0)");
        let kept = select(list());
        assert_eq!(summary(&[]), "no network");
        assert_eq!(
            per_interface(&kept),
            [
                ("eth0".to_owned(), "169.254.10.20".to_owned()),
                ("wlan0".to_owned(), "10.0.0.5, 2001:db8::5".to_owned()),
            ]
        );
        assert!(per_interface(&[]).is_empty());
    }

    #[test]
    fn reads_this_computer() {
        let kept = addresses().unwrap();
        assert!(kept.iter().all(|a| !a.ip.is_loopback()));
    }
}
