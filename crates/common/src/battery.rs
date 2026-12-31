//! The batteries of wireless devices: what they are called, when to warn, and
//! the formats that Logitech and Apple use to report them.

use crate::files::sort::natural;

/// Below this many percent a battery is low.
pub const LOW: u8 = 20;
/// A battery that was low has to get above this before there is another
/// warning, so that one that hovers around the limit does not warn again.
const RECOVERED: u8 = 25;
/// More would push the apps off the taskbar. The panel lists all of them.
pub const MOST_SHOWN: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    Mouse,
    Keyboard,
    Headphones,
    Gamepad,
    #[default]
    Other,
}

impl Kind {
    /// From the class that every classic Bluetooth device has.
    pub fn from_class(class: u32) -> Self {
        let minor = (class >> 2) & 0x3f;
        match (class >> 8) & 0x1f {
            4 => Kind::Headphones,
            5 if minor & 0x20 != 0 => Kind::Mouse,
            5 if minor & 0x10 != 0 => Kind::Keyboard,
            5 if matches!(minor & 0x0f, 1 | 2) => Kind::Gamepad,
            _ => Kind::Other,
        }
    }

    /// For devices that do not say what they are.
    pub fn from_name(name: &str) -> Self {
        let name = name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        if has(&["mouse", "superlight", "mx master", "mx anywhere"]) {
            Kind::Mouse
        } else if has(&["keyboard", "mx keys"]) {
            Kind::Keyboard
        } else if has(&["controller", "gamepad"]) {
            Kind::Gamepad
        } else if has(&[
            "airpods",
            "buds",
            "headphone",
            "headset",
            "wh-1000",
            "wf-1000",
        ]) {
            Kind::Headphones
        } else {
            Kind::Other
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Battery {
    pub name: String,
    pub kind: Kind,
    /// From 0 to 100.
    pub percent: u8,
    pub charging: bool,
}

impl Battery {
    pub fn is_low(&self) -> bool {
        self.percent < LOW && !self.charging
    }

    /// Such as "15%, low".
    pub fn detail(&self) -> String {
        let more = match (self.charging, self.is_low()) {
            (true, _) => ", charging",
            (_, true) => ", low",
            _ => "",
        };
        format!("{}%{more}", self.percent)
    }
}

/// One list for people to read, by name. If a device was found in two ways, the
/// first one counts.
pub fn tidy(found: Vec<Battery>) -> Vec<Battery> {
    let mut all: Vec<Battery> = Vec::new();
    for mut battery in found {
        battery.percent = battery.percent.min(100);
        let known = all.iter().any(|b| b.name == battery.name);
        if !known && !battery.name.trim().is_empty() {
            all.push(battery);
        }
    }
    all.sort_by(|a, b| natural(&a.name, &b.name));
    all
}

/// The ones to show on the taskbar. Low ones are never left out.
pub fn shown(all: &[Battery]) -> Vec<&Battery> {
    let (low, fine): (Vec<_>, Vec<_>) = all.iter().partition(|b| b.is_low());
    low.into_iter().chain(fine).take(MOST_SHOWN).collect()
}

/// Remembers which devices there was a warning about.
#[derive(Debug, Default)]
pub struct Warnings(Vec<String>);

impl Warnings {
    /// The devices that have become low since the last time. One that is gone
    /// for a while is not forgotten.
    pub fn check(&mut self, all: &[Battery]) -> Vec<Battery> {
        self.0.retain(|name| {
            let now = all.iter().find(|b| b.name == *name);
            now.is_none_or(|b| !b.charging && b.percent <= RECOVERED)
        });
        let new = all
            .iter()
            .filter(|b| b.is_low() && !self.0.contains(&b.name));
        let new: Vec<Battery> = new.cloned().collect();
        self.0.extend(new.iter().map(|b| b.name.clone()));
        new
    }
}

/// HID++ 2.0, which Logitech's receivers, mice, keyboards and headsets speak.
/// Every request and answer is one report of 20 bytes.
pub mod hidpp {
    use super::Kind;

    pub const LENGTH: usize = 20;
    const LONG: u8 = 0x11;
    /// Requests carry a mark from 8 to 15, because other programs talk to the
    /// device too. Each one gets another mark than the one before, so that a
    /// late answer is not taken for that of the next request.
    pub fn next_mark(mark: u8) -> u8 {
        8 | (mark + 1) & 7
    }

    pub const NAME: u16 = 0x0005;
    /// The ways to report a battery, the best one first.
    pub const BATTERIES: [u16; 3] = [0x1004, 0x1001, 0x1000];

    pub type Report = [u8; LENGTH];

    /// Call a function of the feature at `index` in the device's own list.
    pub fn request(mark: u8, device: u8, index: u8, function: u8, values: &[u8]) -> Report {
        let mut report = [0; LENGTH];
        report[..4].copy_from_slice(&[LONG, device, index, function << 4 | mark]);
        for (to, from) in report[4..].iter_mut().zip(values) {
            *to = *from;
        }
        report
    }

    /// Ask where a feature is in the list. Zero means that it has none.
    pub fn find(mark: u8, device: u8, feature: u16) -> Report {
        request(mark, device, 0, 0, &feature.to_be_bytes())
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum Answer<'a> {
        Values(&'a [u8]),
        Refused,
    }

    /// What `report` answers to `request`. `None` if it is about something
    /// else, such as a request of another program.
    pub fn answer<'a>(request: &Report, report: &'a [u8]) -> Option<Answer<'a>> {
        if report.len() < LENGTH || report[..2] != request[..2] {
            return None;
        }
        if report[2] == 0xff && report[3..5] == request[2..4] {
            return Some(Answer::Refused);
        }
        (report[2..4] == request[2..4]).then(|| Answer::Values(&report[4..LENGTH]))
    }

    pub fn kind(number: u8) -> Kind {
        match number {
            0 | 2 => Kind::Keyboard,
            3..=5 => Kind::Mouse,
            8 => Kind::Headphones,
            11 | 12 => Kind::Gamepad,
            _ => Kind::Other,
        }
    }

    /// The function that reads the battery.
    pub fn battery_function(feature: u16) -> u8 {
        u8::from(feature == 0x1004)
    }

    /// The percentage, and whether it is charging.
    pub fn battery(feature: u16, values: &[u8]) -> Option<(u8, bool)> {
        let &[a, b, c, ..] = values else { return None };
        match feature {
            0x1004 => {
                // Some only know roughly how full they are.
                let percent = match (a, b) {
                    (1..=100, _) => a,
                    (_, b) if b & 8 != 0 => 90,
                    (_, b) if b & 4 != 0 => 50,
                    (_, b) if b & 2 != 0 => 15,
                    (_, b) if b & 1 != 0 => 5,
                    _ => return None,
                };
                Some((percent, matches!(c, 1..=3)))
            }
            0x1001 => {
                let millivolts = u16::from_be_bytes([a, b]);
                Some((from_voltage(millivolts)?, c & 0x80 != 0))
            }
            // Zero means that it does not know, which it does not while charging.
            0x1000 => (1..=100).contains(&a).then_some((a, matches!(c, 1..=4))),
            _ => None,
        }
    }

    /// How full a lithium battery with this voltage is.
    fn from_voltage(millivolts: u16) -> Option<u8> {
        const CURVE: [(u16, u8); 13] = [
            (3500, 0),
            (3579, 2),
            (3646, 5),
            (3671, 10),
            (3717, 20),
            (3751, 30),
            (3778, 40),
            (3811, 50),
            (3859, 60),
            (3922, 70),
            (3989, 80),
            (4067, 90),
            (4186, 100),
        ];
        if !(2500..=5000).contains(&millivolts) {
            return None;
        }
        let Some(above) = CURVE.iter().position(|p| p.0 >= millivolts) else {
            return Some(100);
        };
        if above == 0 {
            return Some(0);
        }
        let (low, high) = (CURVE[above - 1], CURVE[above]);
        let part = u32::from(millivolts - low.0) * u32::from(high.1 - low.1);
        Some(low.1 + (part / u32::from(high.0 - low.0)) as u8)
    }
}

/// What AirPods and Beats broadcast to everything around them.
pub mod apple {
    /// Apple's number among Bluetooth companies.
    pub const COMPANY: u16 = 0x004c;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Pods {
        /// The same product number that they have when they are paired.
        pub model: u16,
        /// Of the emptier one. Apple only sends steps of ten.
        pub percent: u8,
        pub charging: bool,
    }

    /// Reads the data after the company number.
    pub fn parse(data: &[u8]) -> Option<Pods> {
        let &[0x07, length, 0x01, low, high, _, levels, flags, ..] = data else {
            return None;
        };
        if usize::from(length) + 2 > data.len() {
            return None;
        }
        // Two buds, or one pair of headphones in either half. 15 is unknown.
        let buds = [(levels & 15, flags >> 4 & 1), (levels >> 4, flags >> 5 & 1)];
        let known = || buds.iter().filter(|b| b.0 <= 10);
        Some(Pods {
            model: u16::from_le_bytes([low, high]),
            percent: known().map(|b| b.0).min()? * 10,
            charging: known().all(|b| b.1 == 1),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery(name: &str, percent: u8, charging: bool) -> Battery {
        Battery {
            name: name.into(),
            kind: Kind::Other,
            percent,
            charging,
        }
    }

    #[test]
    fn low_is_below_twenty_and_not_charging() {
        assert!(!battery("Mouse", 20, false).is_low());
        assert!(battery("Mouse", 19, false).is_low());
        assert!(!battery("Mouse", 5, true).is_low());
        assert_eq!(battery("Mouse", 19, false).detail(), "19%, low");
        assert_eq!(battery("Mouse", 19, true).detail(), "19%, charging");
        assert_eq!(battery("Mouse", 80, false).detail(), "80%");
    }

    #[test]
    fn one_warning_until_it_has_been_charged() {
        let mut w = Warnings::default();
        let mut warns = |percent, charging| {
            let new = w.check(&[battery("Mouse", percent, charging)]);
            !new.is_empty()
        };
        assert!(!warns(20, false));
        assert!(warns(19, false));
        assert!(!warns(18, false));
        // Around the limit.
        assert!(!warns(21, false));
        assert!(!warns(19, false));
        assert!(!warns(19, true));
        assert!(warns(19, false));
        assert!(!warns(90, false));
        assert!(warns(10, false));
    }

    #[test]
    fn a_device_that_was_away_does_not_warn_again() {
        let mut w = Warnings::default();
        let low = [battery("Mouse", 10, false)];
        assert_eq!(w.check(&low), low);
        assert!(w.check(&[]).is_empty());
        assert!(w.check(&low).is_empty());
    }

    #[test]
    fn devices_are_listed_once_and_low_ones_are_always_shown() {
        let all = tidy(vec![
            battery("E", 5, false),
            battery("B", 50, false),
            battery("B", 40, false),
            battery(" ", 40, false),
            battery("A", 200, false),
            battery("C", 50, false),
            battery("D", 50, false),
        ]);
        let names: Vec<_> = all.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["A", "B", "C", "D", "E"]);
        assert_eq!((all[0].percent, all[1].percent), (100, 50));
        let names: Vec<_> = shown(&all).iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["E", "A", "B", "C"]);
    }

    #[test]
    fn kinds_come_from_the_class_or_the_name() {
        // A headset, a mouse, a keyboard, a gamepad and a phone.
        let classes = [0x240404, 0x002580, 0x002540, 0x002508, 0x5a020c];
        let kinds = [
            Kind::Headphones,
            Kind::Mouse,
            Kind::Keyboard,
            Kind::Gamepad,
            Kind::Other,
        ];
        assert_eq!(classes.map(Kind::from_class), kinds);
        assert_eq!(Kind::from_name("Jack's AirPods Pro"), Kind::Headphones);
        assert_eq!(Kind::from_name("PRO X SUPERLIGHT 2"), Kind::Mouse);
        assert_eq!(Kind::from_name("Thing"), Kind::Other);
    }

    #[test]
    fn only_our_own_answers_count() {
        use hidpp::{answer, find, next_mark, request, Answer};
        let ask = find(11, 1, 0x1004);
        assert_eq!(ask[..6], [0x11, 1, 0, 0x0b, 0x10, 0x04]);
        let mut reply = request(11, 1, 0, 0, &[6, 0, 3]);
        assert!(matches!(
            answer(&ask, &reply),
            Some(Answer::Values([6, 0, 3, ..]))
        ));
        assert_eq!(answer(&ask, &reply[..7]), None);
        // The same question by another program, and by another device.
        reply[3] = 0x01;
        assert_eq!(answer(&ask, &reply), None);
        assert_eq!(answer(&ask, &find(11, 2, 0x1004)), None);
        // A late answer to the question before.
        assert_eq!(answer(&ask, &find(10, 1, 0x1004)), None);
        assert_eq!([8, 11, 15].map(next_mark), [9, 12, 8]);
        let mut refused = [0; hidpp::LENGTH];
        refused[..6].copy_from_slice(&[0x11, 1, 0xff, 0, 0x0b, 2]);
        assert_eq!(answer(&ask, &refused), Some(Answer::Refused));
    }

    #[test]
    fn logitech_has_three_ways_to_report_a_battery() {
        use hidpp::battery;
        assert_eq!(battery(0x1004, &[85, 8, 0, 0]), Some((85, false)));
        assert_eq!(battery(0x1004, &[85, 8, 1, 1]), Some((85, true)));
        assert_eq!(battery(0x1004, &[0, 2, 0, 0]), Some((15, false)));
        assert_eq!(battery(0x1004, &[0, 0, 0, 0]), None);
        assert_eq!(battery(0x1000, &[40, 30, 0]), Some((40, false)));
        assert_eq!(battery(0x1000, &[0, 0, 1]), None);
        let voltage = |mv: u16, flags| {
            let [a, b] = mv.to_be_bytes();
            battery(0x1001, &[a, b, flags])
        };
        assert_eq!(voltage(3811, 0), Some((50, false)));
        assert_eq!(voltage(3835, 0x80), Some((55, true)));
        assert_eq!(voltage(4200, 0), Some((100, false)));
        assert_eq!(voltage(3400, 0), Some((0, false)));
        assert_eq!(voltage(0, 0), None);
        assert_eq!(battery(0x1004, &[85]), None);
    }

    #[test]
    fn airpods_count_as_empty_as_the_emptier_bud() {
        let mut data = vec![0x07, 25, 0x01, 0x0e, 0x20, 0x2b, 0x91, 0x8f, 0x01];
        data.resize(27, 0);
        let pods = |data: &[u8]| apple::parse(data).map(|p| (p.model, p.percent, p.charging));
        assert_eq!(pods(&data), Some((0x200e, 10, false)));
        // One bud is unknown, and the other one is in its case.
        (data[6], data[7]) = (0xf7, 0x1f);
        assert_eq!(pods(&data), Some((0x200e, 70, true)));
        data[6] = 0xff;
        assert_eq!(pods(&data), None);
        // Cut off, or another kind of message.
        for length in 0..27 {
            assert_eq!(pods(&data[..length]), None);
        }
        data[0] = 0x10;
        assert_eq!(pods(&data), None);
    }
}
