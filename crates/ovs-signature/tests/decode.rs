//! Windows' own reader of old code pages.
use ovs_signature::decode;

#[cfg(windows)]
#[test]
fn old_code_pages_are_read_strictly() {
    let is = |page: u32, bytes: &[u8], text: &str| {
        assert_eq!(decode(page, bytes).as_deref(), Some(text))
    };
    is(949, b"\xbe\xc8\xb3\xe7 OK", "안녕 OK");
    is(932, b"\x82\xb1\x82\xf1", "こん");
    is(936, b"\xc4\xe3\xba\xc3", "你好");
    is(950, b"\xa7\x41\xa6\x6e", "你好");
    is(1252, b"caf\xe9 \x93x\x94", "café “x”");
    is(949, b"", "");
    // Not letters of that code page, cut short, and a code page there is not.
    assert_eq!(decode(949, b"caf\xe9 x"), None);
    assert_eq!(decode(932, b"\x82"), None);
    assert_eq!(decode(99_999, b"x"), None);
}

#[cfg(not(windows))]
#[test]
fn elsewhere_nothing_is_read() {
    assert_eq!(decode(949, b"x"), None);
}
