//! Gives a program the name and icon that Task Manager and Explorer show.
//!
//! Windows reads both from a resource section inside the executable. A resource
//! compiler normally writes it, but each toolchain ships a different one, so
//! this writes the object file itself. Every linker accepts that.
//!
//! Call [`embed`] from a build script.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_VERSION: u32 = 16;
const US_ENGLISH: u32 = 0x0409;
const UNICODE: u32 = 0x04B0;

/// Name the program `title` and use `images/icons/<icon>.ico`.
///
/// # Panics
///
/// Stops the build if the icon is missing or damaged.
pub fn embed(title: &str, icon: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let icon = root.join("images/icons").join(format!("{icon}.ico"));
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", icon.display());
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let arch = var("CARGO_CFG_TARGET_ARCH");
    let machine = Machine::from_arch(&arch).unwrap_or_else(|| panic!("no support for {arch}"));
    let ico = std::fs::read(&icon).unwrap_or_else(|e| panic!("{}: {e}", icon.display()));

    let mut resources =
        icon_resources(&ico).unwrap_or_else(|| panic!("{} is damaged", icon.display()));
    let version = version_info(title, &var("CARGO_PKG_NAME"), &var("CARGO_PKG_VERSION"));
    resources.push((RT_VERSION, 1, version));

    let object = PathBuf::from(var("OUT_DIR")).join("resources.obj");
    std::fs::write(&object, object_file(machine, &resources))
        .unwrap_or_else(|e| panic!("{}: {e}", object.display()));
    println!("cargo:rustc-link-arg-bins={}", object.display());
}

#[derive(Clone, Copy)]
struct Machine {
    id: u16,
    /// The relocation type for an address relative to the start of the image.
    relative_address: u16,
}

impl Machine {
    fn from_arch(arch: &str) -> Option<Machine> {
        let (id, relative_address) = match arch {
            "x86_64" => (0x8664, 3),
            "x86" => (0x014C, 7),
            "aarch64" => (0xAA64, 2),
            _ => return None,
        };
        Some(Machine {
            id,
            relative_address,
        })
    }
}

/// Type, id and contents. Must be sorted by type, then id.
type Resource = (u32, u32, Vec<u8>);

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend(value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_le_bytes());
}

fn pad4(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(4), 0);
}

/// Split an .ico file into one resource per image, plus the group listing them.
fn icon_resources(ico: &[u8]) -> Option<Vec<Resource>> {
    let u32_at = |at: usize| Some(u32::from_le_bytes(ico.get(at..at + 4)?.try_into().ok()?));
    if ico.get(..4)? != [0, 0, 1, 0] {
        return None;
    }
    let count = u16::from_le_bytes([*ico.get(4)?, *ico.get(5)?]);
    let mut group = ico[..6].to_vec();
    let mut resources = Vec::new();
    for id in 1..=count {
        let entry = 6 + 16 * (usize::from(id) - 1);
        let size = u32_at(entry + 8)? as usize;
        let start = u32_at(entry + 12)? as usize;
        // The same entry as in the file, with an id in place of the offset.
        group.extend(ico.get(entry..entry + 12)?);
        put16(&mut group, id);
        let image = ico.get(start..start.checked_add(size)?)?;
        resources.push((RT_ICON, u32::from(id), image.to_vec()));
    }
    resources.push((RT_GROUP_ICON, 1, group));
    Some(resources)
}

fn wide(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

/// One block of a version resource. Blocks nest and start on 4-byte boundaries.
/// `value_len` counts characters for text and bytes for anything else.
fn block(
    key: &str,
    is_text: bool,
    value_len: usize,
    value: &[u8],
    children: &[Vec<u8>],
) -> Vec<u8> {
    let mut out = vec![0, 0];
    put16(&mut out, value_len as u16);
    put16(&mut out, u16::from(is_text));
    out.extend(wide(key));
    pad4(&mut out);
    out.extend(value);
    for child in children {
        pad4(&mut out);
        out.extend(child);
    }
    let len = out.len() as u16;
    out[..2].copy_from_slice(&len.to_le_bytes());
    out
}

fn version_info(title: &str, name: &str, version: &str) -> Vec<u8> {
    let mut parts = version
        .split(['.', '-', '+'])
        .map(|part| part.parse::<u16>().unwrap_or(0));
    let mut next = || u32::from(parts.next().unwrap_or(0));
    let high = next() << 16 | next();
    let low = next() << 16;

    let mut fixed = Vec::new();
    for value in [
        0xFEEF_04BD, // signature
        0x0001_0000, // structure version
        high,
        low,
        high,
        low,
        0x3F,        // which flags are valid
        0,           // flags
        0x0004_0004, // Windows NT
        1,           // an application
        0,
        0,
        0,
    ] {
        put32(&mut fixed, value);
    }

    let strings: Vec<_> = [
        ("FileDescription", title),
        ("FileVersion", version),
        ("InternalName", name),
        ("OriginalFilename", &format!("{name}.exe")),
        ("ProductName", "Crate"),
        ("ProductVersion", version),
    ]
    .into_iter()
    .map(|(key, value)| {
        let value = wide(value);
        block(key, true, value.len() / 2, &value, &[])
    })
    .collect();
    let table = block(
        &format!("{US_ENGLISH:04X}{UNICODE:04X}"),
        true,
        0,
        &[],
        &strings,
    );
    let mut language = Vec::new();
    put32(&mut language, UNICODE << 16 | US_ENGLISH);
    let translation = block("Translation", false, language.len(), &language, &[]);
    block(
        "VS_VERSION_INFO",
        false,
        fixed.len(),
        &fixed,
        &[
            block("StringFileInfo", true, 0, &[], &[table]),
            block("VarFileInfo", true, 0, &[], &[translation]),
        ],
    )
}

/// The section contents, and where it holds addresses the linker must fill in.
///
/// Windows looks resources up in three steps: type, id, then language. Each
/// step is a table whose entries point at the next one.
fn section(resources: &[Resource]) -> (Vec<u8>, Vec<u32>) {
    const TABLE: usize = 16;
    const ENTRY: usize = 8;
    const LEAF: usize = 16;
    const IS_TABLE: u32 = 0x8000_0000;

    let groups: Vec<&[Resource]> = resources.chunk_by(|a, b| a.0 == b.0).collect();
    let ids_at = TABLE + ENTRY * groups.len();
    let languages_at = ids_at + TABLE * groups.len() + ENTRY * resources.len();
    let leaves_at = languages_at + (TABLE + ENTRY) * resources.len();
    let data_at = leaves_at + LEAF * resources.len();

    let table = |out: &mut Vec<u8>, entries: usize| {
        out.extend([0; 14]);
        put16(out, entries as u16);
    };

    let mut out = Vec::new();
    table(&mut out, groups.len());
    let mut at = ids_at;
    for group in &groups {
        put32(&mut out, group[0].0);
        put32(&mut out, at as u32 | IS_TABLE);
        at += TABLE + ENTRY * group.len();
    }
    let mut at = languages_at;
    for group in &groups {
        table(&mut out, group.len());
        for (_, id, _) in *group {
            put32(&mut out, *id);
            put32(&mut out, at as u32 | IS_TABLE);
            at += TABLE + ENTRY;
        }
    }
    for index in 0..resources.len() {
        table(&mut out, 1);
        put32(&mut out, US_ENGLISH);
        put32(&mut out, (leaves_at + LEAF * index) as u32);
    }
    let mut addresses = Vec::new();
    let mut at = data_at;
    for (_, _, data) in resources {
        addresses.push(out.len() as u32);
        put32(&mut out, at as u32);
        put32(&mut out, data.len() as u32);
        put32(&mut out, 0);
        put32(&mut out, 0);
        at += data.len().next_multiple_of(4);
    }
    for (_, _, data) in resources {
        out.extend(data);
        pad4(&mut out);
    }
    (out, addresses)
}

/// A COFF object file holding a single `.rsrc` section.
fn object_file(machine: Machine, resources: &[Resource]) -> Vec<u8> {
    const HEADERS: usize = 20 + 40;
    const RELOCATION: usize = 10;
    const READABLE_DATA_ALIGNED_TO_4: u32 = 0x4030_0040;

    let (data, addresses) = section(resources);
    let relocations_at = HEADERS + data.len();
    let symbols_at = relocations_at + RELOCATION * addresses.len();

    let mut out = Vec::new();
    // File header.
    put16(&mut out, machine.id);
    put16(&mut out, 1); // sections
    put32(&mut out, 0); // no timestamp, so builds are repeatable
    put32(&mut out, symbols_at as u32);
    put32(&mut out, 1); // symbols
    put32(&mut out, 0); // no optional header, no flags
                        // Section header.
    out.extend(b".rsrc\0\0\0");
    put32(&mut out, 0);
    put32(&mut out, 0);
    put32(&mut out, data.len() as u32);
    put32(&mut out, HEADERS as u32);
    put32(&mut out, relocations_at as u32);
    put32(&mut out, 0);
    put16(&mut out, addresses.len() as u16);
    put16(&mut out, 0);
    put32(&mut out, READABLE_DATA_ALIGNED_TO_4);

    out.extend(data);
    for address in addresses {
        put32(&mut out, address);
        put32(&mut out, 0); // the symbol below
        put16(&mut out, machine.relative_address);
    }
    // One symbol: the start of the section.
    out.extend(b".rsrc\0\0\0");
    put32(&mut out, 0);
    put16(&mut out, 1); // in section 1
    put16(&mut out, 0);
    out.extend([3, 0]); // static, nothing extra
    put32(&mut out, 4); // an empty string table
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(data: &[u8], at: usize) -> usize {
        u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize
    }

    #[test]
    fn every_address_points_at_its_data() {
        let resources = vec![
            (RT_ICON, 1, vec![1; 5]),
            (RT_ICON, 2, vec![2; 8]),
            (RT_VERSION, 1, vec![3; 3]),
        ];
        let (data, addresses) = section(&resources);
        assert_eq!(addresses.len(), resources.len());
        for (address, (_, _, expected)) in addresses.iter().zip(&resources) {
            let at = u32_at(&data, *address as usize);
            let len = u32_at(&data, *address as usize + 4);
            assert_eq!(at % 4, 0);
            assert_eq!(&data[at..at + len], &expected[..]);
        }
    }

    #[test]
    fn damaged_icons_are_refused() {
        assert!(icon_resources(b"").is_none());
        assert!(icon_resources(b"not an icon file").is_none());
        // Claims one image but ends before describing it.
        assert!(icon_resources(&[0, 0, 1, 0, 1, 0, 16, 16]).is_none());
    }

    #[test]
    fn version_blocks_record_their_own_length() {
        let info = version_info("Crate Taskbar", "crate-taskbar", "1.2.3");
        assert_eq!(
            usize::from(u16::from_le_bytes([info[0], info[1]])),
            info.len()
        );
        let title = wide("Crate Taskbar");
        assert!(info.windows(title.len()).any(|w| w == title));
    }
}
