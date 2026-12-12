//! Ids (I5): plain tokens that are safe as file names (`sequences/<id>.json`) and URL segments.

/// The TS `ID_PATTERN`, for messages and docs. [`validate_id`] implements it.
pub const ID_PATTERN: &str = "^[A-Za-z0-9_-]{1,64}$";

/// The zod message for an id that does not match [`ID_PATTERN`].
pub const ID_MESSAGE: &str = "ids must be 1-64 characters of A-Z a-z 0-9 _ -";

/// True when `id` matches `^[A-Za-z0-9_-]{1,64}$`.
pub fn validate_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

const BASE36: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

/// `prefix` + 8 random base-36 characters, like the TS `newId(prefix)` (not cryptographic, like `Math.random`).
pub fn new_id(prefix: &str) -> String {
    let mut s = String::with_capacity(prefix.len() + 8);
    s.push_str(prefix);
    for _ in 0..8 {
        s.push(BASE36[fastrand::usize(..BASE36.len())] as char);
    }
    s
}
