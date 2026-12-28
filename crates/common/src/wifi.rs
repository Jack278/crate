//! Wi-Fi details that need no Windows calls.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub ssid: Vec<u8>,
    /// Set when Windows already knows how to join.
    pub profile: Option<String>,
    pub signal: u32,
    pub secured: bool,
    /// Set if joining only takes a password. Work and school networks need
    /// more than that, so they are left to Windows Settings.
    pub password_kind: Option<PasswordKind>,
    pub connected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordKind {
    Wpa2,
    Wpa3,
}

impl Network {
    pub fn name(&self) -> String {
        String::from_utf8_lossy(&self.ssid).into_owned()
    }
}

/// One entry per network: connected first, then known, then strongest.
pub fn tidy(mut list: Vec<Network>) -> Vec<Network> {
    list.retain(|n| !n.ssid.is_empty());
    list.sort_by_key(|n| {
        (
            !n.connected,
            n.profile.is_none(),
            std::cmp::Reverse(n.signal),
        )
    });
    let mut out: Vec<Network> = Vec::new();
    for n in list {
        if !out.iter().any(|o| o.ssid == n.ssid) {
            out.push(n);
        }
    }
    out
}

fn escape(text: &str) -> String {
    text.chars().fold(String::new(), |mut out, c| {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
        out
    })
}

/// Passwords are 8 to 63 characters, or 64 hexadecimal digits.
pub fn password_ok(password: &str) -> bool {
    match password.len() {
        8..=63 => password.bytes().all(|b| (0x20..0x7f).contains(&b)),
        64 => password.bytes().all(|b| b.is_ascii_hexdigit()),
        _ => false,
    }
}

/// The profile Windows wants before it can join a new network.
/// `password` is `None` for an open network.
pub fn profile_xml(ssid: &[u8], password: Option<(PasswordKind, &str)>) -> String {
    let hex: String = ssid.iter().map(|b| format!("{b:02X}")).collect();
    let name = escape(&String::from_utf8_lossy(ssid));
    let security = match password {
        None => {
            "<authEncryption><authentication>open</authentication><encryption>none</encryption>\
                 <useOneX>false</useOneX></authEncryption>"
                .to_string()
        }
        Some((kind, password)) => {
            let authentication = match kind {
                PasswordKind::Wpa2 => "WPA2PSK",
                PasswordKind::Wpa3 => "WPA3SAE",
            };
            let key_type = if password.len() == 64 {
                "networkKey"
            } else {
                "passPhrase"
            };
            format!(
                "<authEncryption><authentication>{authentication}</authentication>\
                 <encryption>AES</encryption><useOneX>false</useOneX></authEncryption>\
                 <sharedKey><keyType>{key_type}</keyType><protected>false</protected>\
                 <keyMaterial>{}</keyMaterial></sharedKey>",
                escape(password)
            )
        }
    };
    format!(
        "<?xml version=\"1.0\"?>\
         <WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\">\
         <name>{name}</name><SSIDConfig><SSID><hex>{hex}</hex><name>{name}</name></SSID></SSIDConfig>\
         <connectionType>ESS</connectionType><connectionMode>auto</connectionMode>\
         <MSM><security>{security}</security></MSM></WLANProfile>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(ssid: &str, signal: u32, known: bool, connected: bool) -> Network {
        Network {
            ssid: ssid.into(),
            profile: known.then(|| ssid.to_string()),
            signal,
            secured: true,
            password_kind: None,
            connected,
        }
    }

    #[test]
    fn lists_each_network_once_in_a_useful_order() {
        let list = tidy(vec![
            net("Cafe", 90, false, false),
            net("Home", 40, true, false),
            net("", 99, false, false),
            net("Home", 60, true, true),
            net("Office", 70, true, false),
        ]);
        let names: Vec<String> = list.iter().map(Network::name).collect();
        assert_eq!(names, ["Home", "Office", "Cafe"]);
        assert!(list[0].connected);
    }

    #[test]
    fn names_and_passwords_cannot_break_out_of_the_xml() {
        let xml = profile_xml(b"</name><x>", Some((PasswordKind::Wpa2, "a<b>&\"'cd")));
        assert!(!xml.contains("<x>") && !xml.contains("a<b>"));
        assert!(xml.contains("a&lt;b&gt;&amp;&quot;&apos;cd"));
        assert!(xml.contains("<hex>3C2F6E616D653E3C783E</hex>"));
    }

    #[test]
    fn password_lengths() {
        assert!(password_ok("12345678") && password_ok(&"a".repeat(64)));
        assert!(
            !password_ok("1234567") && !password_ok(&"z".repeat(64)) && !password_ok("pässwörd")
        );
    }
}
