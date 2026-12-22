//! Gives ovs.exe a name, a version and the app's icon in Windows (Task Manager, its Properties): a resource file
//! (.res) written here and handed to the linker.
use std::path::Path;

const NAME: &str = "Open VFX Studio core";
const PRODUCT: &str = "Open VFX Studio";
const ICON: &str = "../../apps/desktop/assets/icon.ico";
/// US English, Unicode.
const LANG: u16 = 0x0409;
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").expect("cargo sets the version");
    // Every .res file starts with an empty resource.
    let mut res = resource(0, 0, &[]);
    icon(
        &std::fs::read(ICON).expect("the app's icon is in the repository"),
        &mut res,
    );
    res.extend(resource(RT_VERSION, 1, &version_info(&version)));
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let file = Path::new(&out).join("ovs.res");
    // Not flushed: every build can make it again.
    std::fs::write(&file, res).expect("the build folder can be written to");
    println!("cargo:rustc-link-arg-bins={}", file.display());
}

fn pad(b: &mut Vec<u8>) {
    while !b.len().is_multiple_of(4) {
        b.push(0);
    }
}
fn u16s(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}
fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// RESOURCEHEADER and its data, padded: type and name as numbers, memory flags "moveable, pure", the language.
fn resource(kind: u16, name: u16, data: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(32u32.to_le_bytes());
    b.extend(u16s(&[0xFFFF, kind, 0xFFFF, name]));
    b.extend(0u32.to_le_bytes());
    let (flags, lang) = if kind == 0 { (0, 0) } else { (0x30, LANG) };
    b.extend(u16s(&[flags, lang]));
    b.extend([0; 8]);
    b.extend(data);
    pad(&mut b);
    b
}

/// The .ico's pictures, each a resource, and the group that lists them.
fn icon(ico: &[u8], res: &mut Vec<u8>) {
    let int =
        |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
    let mut group = ico[..6].to_vec();
    for i in 0..u16::from_le_bytes([ico[4], ico[5]]) {
        let at = 6 + usize::from(i) * 16;
        let (len, from) = (int(at + 8), int(at + 12));
        res.extend(resource(RT_ICON, i + 1, &ico[from..from + len]));
        group.extend(&ico[at..at + 12]);
        group.extend((i + 1).to_le_bytes());
    }
    res.extend(resource(RT_GROUP_ICON, 1, &group));
}

/// One block of VS_VERSIONINFO: its length, its value's length, text or not, its key, its value and its children.
fn block(key: &str, text: bool, value: &[u8], value_len: usize, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = u16s(&[0, value_len as u16, u16::from(text)]);
    b.extend(wide(key));
    pad(&mut b);
    b.extend(value);
    for c in children {
        pad(&mut b);
        b.extend(c);
    }
    let len = (b.len() as u16).to_le_bytes();
    b[..2].copy_from_slice(&len);
    b
}

fn version_info(version: &str) -> Vec<u8> {
    let mut n = version
        .split(['.', '-', '+'])
        .map(|p| p.parse::<u32>().unwrap_or(0));
    let mut next = || n.next().unwrap_or(0);
    let (high, low) = (next() << 16 | next(), next() << 16);
    // VS_FIXEDFILEINFO: signature, structure version, file and product version, flags, "for Windows NT", an app.
    let fixed: Vec<u8> = [
        0xFEEF_04BD_u32,
        0x1_0000,
        high,
        low,
        high,
        low,
        0x3F,
        0,
        0x4_0004,
        1,
        0,
        0,
        0,
    ]
    .iter()
    .flat_map(|v| v.to_le_bytes())
    .collect();
    let strings: Vec<Vec<u8>> = [
        ("FileDescription", NAME),
        ("ProductName", PRODUCT),
        ("CompanyName", "Open VFX Studio contributors"),
        (
            "LegalCopyright",
            "Copyright © 2026 Open VFX Studio contributors",
        ),
        ("InternalName", "ovs"),
        ("OriginalFilename", "ovs.exe"),
        ("FileVersion", version),
        ("ProductVersion", version),
    ]
    .iter()
    .map(|(k, v)| block(k, true, &wide(v), v.encode_utf16().count() + 1, &[]))
    .collect();
    let table = block("040904b0", true, &[], 0, &strings);
    let translation = block("Translation", false, &u16s(&[LANG, 1200]), 4, &[]);
    block(
        "VS_VERSION_INFO",
        false,
        &fixed,
        fixed.len(),
        &[
            block("StringFileInfo", true, &[], 0, &[table]),
            block("VarFileInfo", true, &[], 0, &[translation]),
        ],
    )
}
