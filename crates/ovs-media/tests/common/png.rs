/// What a PNG says of its colours: the names of those chunks. A browser converts a picture that says something.
pub fn colour_words(png: &[u8]) -> Vec<String> {
    let mut at = 8;
    let mut words = vec![];
    while at + 8 <= png.len() {
        let size = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
        let name = String::from_utf8_lossy(&png[at + 4..at + 8]).into_owned();
        if ["cICP", "gAMA", "cHRM", "sRGB", "iCCP"].contains(&name.as_str()) {
            words.push(name);
        }
        at += 12 + size;
    }
    words
}
