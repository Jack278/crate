//! A best-effort guess at whether this is a virtual machine, so that setup can
//! refuse to replace the shell on someone's real computer by accident.

const MARKERS: [&str; 8] = [
    "virtual machine",
    "virtualbox",
    "vmware",
    "qemu",
    "kvm",
    "standard pc",
    "parallels",
    "xen",
];

/// `manufacturer` and `product` come from the firmware.
pub fn looks_virtual(manufacturer: &str, product: &str) -> bool {
    let text = format!("{manufacturer} {product}").to_ascii_lowercase();
    MARKERS.iter().any(|m| text.contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_common_hypervisors() {
        assert!(looks_virtual("Microsoft Corporation", "Virtual Machine"));
        assert!(looks_virtual("innotek GmbH", "VirtualBox"));
        assert!(looks_virtual("VMware, Inc.", "VMware20,1"));
        assert!(looks_virtual("QEMU", "Standard PC (Q35 + ICH9, 2009)"));
    }

    #[test]
    fn real_hardware_is_not_a_vm() {
        assert!(!looks_virtual("Microsoft Corporation", "Surface Laptop 7"));
        assert!(!looks_virtual("LENOVO", "21HM0045UK"));
        assert!(!looks_virtual("", ""));
    }
}
