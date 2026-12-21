//! The untrusted fence's per-request marker (epic 4 story 44, register
//! DR-128; AD-10, AD-27).
//!
//! Every untrusted fence the provider adapters render for one model request
//! carries the same marker in its opening and closing tag, and the next
//! request draws a new one, so text inside the data cannot know, and so
//! cannot forge, the closing tag of the fence it sits in. The marker is
//! never journaled, logged or part of a label: it has no `Debug`, `Display`
//! or `Serialize`.

/// One fresh, unpredictable value per model request.
#[derive(Clone, PartialEq, Eq)]
pub struct FenceMarker(String);

impl FenceMarker {
    /// 64 bits from the OS random source (a version 4 UUID's bytes 0 to 5
    /// and 9 to 10, which the version and variant bits leave untouched),
    /// written as 16 lowercase hex digits.
    pub fn fresh() -> Self {
        let id = uuid::Uuid::new_v4();
        let bytes = id.as_bytes();
        let mut hex = String::with_capacity(16);
        for byte in bytes[0..6].iter().chain(&bytes[9..11]) {
            hex.push(char::from(HEX[usize::from(byte >> 4)]));
            hex.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        FenceMarker(hex)
    }

    /// The marker as written in a fence's tags.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_is_16_lowercase_hex_and_fresh_each_time() {
        let a = FenceMarker::fresh();
        let b = FenceMarker::fresh();
        for m in [&a, &b] {
            assert_eq!(m.as_str().len(), 16);
            assert!(m.as_str().bytes().all(|c| HEX.contains(&c)));
        }
        assert!(a != b);
    }
}
