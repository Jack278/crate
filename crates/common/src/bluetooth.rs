//! Tidying the list of Bluetooth devices.

use crate::files::sort::natural;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub connected: bool,
}

/// One list for people to read: connected devices first, then by name. Many
/// devices are in both lists, because they speak both kinds of Bluetooth.
pub fn tidy(classic: Vec<Device>, low_energy: Vec<Device>) -> Vec<Device> {
    let mut all = classic;
    let both = all.len();
    for device in low_energy {
        let known = all[..both].iter_mut().find(|d| d.name == device.name);
        match known {
            Some(known) => known.connected |= device.connected,
            None => all.push(device),
        }
    }
    all.retain(|d| !d.name.trim().is_empty());
    all.sort_by(|a, b| {
        let by_name = || natural(&a.name, &b.name);
        b.connected.cmp(&a.connected).then_with(by_name)
    });
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, connected: bool) -> Device {
        Device {
            name: name.into(),
            connected,
        }
    }

    #[test]
    fn a_device_with_both_kinds_is_listed_once() {
        let classic = vec![device("Speaker", false), device("Headphones", false)];
        let low = vec![device("Headphones", true), device("Mouse", false)];
        let all = tidy(classic, low);
        let expected = [
            device("Headphones", true),
            device("Mouse", false),
            device("Speaker", false),
        ];
        assert_eq!(all, expected);
    }

    #[test]
    fn two_of_the_same_model_both_stay_and_nameless_ones_go() {
        let pads = || vec![device("Controller", true), device("Controller", false)];
        assert_eq!(tidy(pads(), Vec::new()), pads());
        assert_eq!(tidy(Vec::new(), pads()), pads());
        assert!(tidy(vec![device(" ", true)], Vec::new()).is_empty());
    }
}
