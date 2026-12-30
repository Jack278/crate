//! Windows Settings pages that the launcher can open. The addresses are
//! Microsoft's documented `ms-settings:` links.

pub const PAGES: &[(&str, &str)] = &[
    ("Settings", "ms-settings:"),
    ("Display settings", "ms-settings:display"),
    ("Night light", "ms-settings:nightlight"),
    ("Sound settings", "ms-settings:sound"),
    ("Notification settings", "ms-settings:notifications"),
    ("Power and battery", "ms-settings:powersleep"),
    ("Storage", "ms-settings:storagesense"),
    ("Clipboard settings", "ms-settings:clipboard"),
    ("About this PC", "ms-settings:about"),
    ("Bluetooth settings", "ms-settings:bluetooth"),
    ("Printers and scanners", "ms-settings:printers"),
    ("Mouse settings", "ms-settings:mousetouchpad"),
    ("Touchpad settings", "ms-settings:devices-touchpad"),
    ("Typing settings", "ms-settings:typing"),
    ("Wi-Fi settings", "ms-settings:network-wifi"),
    ("Ethernet settings", "ms-settings:network-ethernet"),
    ("VPN settings", "ms-settings:network-vpn"),
    ("Mobile hotspot", "ms-settings:network-mobilehotspot"),
    ("Proxy settings", "ms-settings:network-proxy"),
    ("Background", "ms-settings:personalization-background"),
    ("Colours", "ms-settings:colors"),
    ("Lock screen", "ms-settings:lockscreen"),
    ("Themes", "ms-settings:themes"),
    ("Installed apps", "ms-settings:appsfeatures"),
    ("Default apps", "ms-settings:defaultapps"),
    ("Startup apps", "ms-settings:startupapps"),
    ("Your account", "ms-settings:yourinfo"),
    ("Sign-in options", "ms-settings:signinoptions"),
    ("Date and time", "ms-settings:dateandtime"),
    ("Language and region", "ms-settings:regionlanguage"),
    (
        "Accessibility: text size",
        "ms-settings:easeofaccess-display",
    ),
    ("Location privacy", "ms-settings:privacy-location"),
    ("Microphone privacy", "ms-settings:privacy-microphone"),
    ("Camera privacy", "ms-settings:privacy-webcam"),
    ("Windows Update", "ms-settings:windowsupdate"),
    ("Troubleshoot", "ms-settings:troubleshoot"),
    ("Recovery options", "ms-settings:recovery"),
    ("For developers", "ms-settings:developers"),
];

/// The main sections of the Settings app, in its own order. Not every section
/// has an address: `ms-settings:apps`, `:time` and `:gaming` open nothing, so
/// those lead to the first useful page inside.
pub const SECTIONS: &[(&str, &str, &str)] = &[
    ("Windows settings", "The front page", "ms-settings:"),
    ("System", "Display, sound, power", "ms-settings:system"),
    (
        "Bluetooth and devices",
        "Printers, mouse, phone",
        "ms-settings:devices",
    ),
    (
        "Network and internet",
        "Wi-Fi, Ethernet, VPN",
        "ms-settings:network",
    ),
    (
        "Personalisation",
        "Background, colours, themes",
        "ms-settings:personalization",
    ),
    ("Apps", "Remove or change apps", "ms-settings:appsfeatures"),
    ("Accounts", "Sign-in, email, family", "ms-settings:accounts"),
    (
        "Time and language",
        "Clock, region, typing",
        "ms-settings:dateandtime",
    ),
    (
        "Gaming",
        "Game Bar and captures",
        "ms-settings:gaming-gamebar",
    ),
    (
        "Accessibility",
        "Vision, hearing, keyboard",
        "ms-settings:easeofaccess",
    ),
    (
        "Privacy and security",
        "Permissions, encryption",
        "ms-settings:privacy",
    ),
    (
        "Windows Update",
        "Updates and restart times",
        "ms-settings:windowsupdate",
    ),
];

/// The Control Panel page closest to a settings address, for when the Settings
/// app cannot start. `None` means the Control Panel's front page.
pub fn classic_page(address: &str) -> Option<&'static str> {
    let page = address.strip_prefix("ms-settings:")?;
    const CLASSIC: &[(&str, &str)] = &[
        ("sound", "mmsys.cpl"),
        ("network", "ncpa.cpl"),
        ("about", "sysdm.cpl"),
        ("display", "desk.cpl"),
        ("powersleep", "powercfg.cpl"),
        ("mousetouchpad", "main.cpl"),
        ("appsfeatures", "appwiz.cpl"),
        ("dateandtime", "timedate.cpl"),
        ("system", "sysdm.cpl"),
        ("devices", "main.cpl"),
        ("accounts", "userpasswords2"),
        ("yourinfo", "userpasswords2"),
        ("signinoptions", "userpasswords2"),
        ("regionlanguage", "intl.cpl"),
        ("easeofaccess", "access.cpl"),
        ("gaming", "joy.cpl"),
    ];
    let known = CLASSIC.iter().find(|(start, _)| page.starts_with(start));
    known.map(|(_, panel)| *panel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_section_has_its_own_address() {
        let mut addresses: Vec<_> = SECTIONS.iter().map(|s| s.2).collect();
        assert!(addresses.iter().all(|a| a.starts_with("ms-settings:")));
        // These look right but leave Settings where it was.
        for dead in ["ms-settings:apps", "ms-settings:time", "ms-settings:gaming"] {
            assert!(!addresses.contains(&dead));
        }
        addresses.sort_unstable();
        addresses.dedup();
        assert_eq!(addresses.len(), 12);
    }

    #[test]
    fn the_account_pages_have_a_classic_relative() {
        for page in ["accounts", "yourinfo"] {
            let address = format!("ms-settings:{page}");
            assert_eq!(classic_page(&address), Some("userpasswords2"));
        }
        assert_eq!(classic_page("ms-settings:"), None);
        assert_eq!(classic_page("notepad.exe"), None);
    }
}
