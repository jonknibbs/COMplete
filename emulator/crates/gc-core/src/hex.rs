//! Hex formatting shared by the core and both frontends.

/// Bytes as upper-case hex separated by spaces, such as `1B E4 03`.
pub fn spaced(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    #[test]
    fn spaced_formats_upper_case_with_spaces() {
        assert_eq!(super::spaced(&[0x1B, 0xE4, 0x03]), "1B E4 03");
        assert_eq!(super::spaced(&[]), "");
    }
}
