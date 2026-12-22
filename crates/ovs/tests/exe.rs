//! What Windows shows of ovs.exe (Task Manager, its Properties): our name, version and icon (build.rs).
#![cfg(windows)]

fn holds(exe: &[u8], text: &str) -> bool {
    let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    exe.windows(wide.len()).any(|w| w == wide)
}

#[test]
fn the_exe_says_who_it_is() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_ovs")).unwrap();
    assert!(holds(&exe, "FileDescription\0"));
    assert!(holds(&exe, "Open VFX Studio core\0"));
    assert!(holds(&exe, concat!(env!("CARGO_PKG_VERSION"), "\0")));
    // The icon's largest picture (a PNG), as in the .ico.
    let ico = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../apps/desktop/assets/icon.ico"
    ))
    .unwrap();
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let last = 6 + (count - 1) * 16;
    let at = u32::from_le_bytes(ico[last + 12..last + 16].try_into().unwrap()) as usize;
    let picture = &ico[at..at + 64];
    assert!(exe.windows(64).any(|w| w == picture));
}
