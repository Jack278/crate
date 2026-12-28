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
    ];
    let known = CLASSIC.iter().find(|(start, _)| page.starts_with(start));
    known.map(|(_, panel)| *panel)
}
