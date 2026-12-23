//! The normalized name of ADR-025 §6.3: the identity rule for names, shared by
//! the vault (pantry IDs) and by grocery lines.

/// Trim characters with the Unicode `White_Space` property from both ends,
/// then apply the default full lowercase mapping (including final sigma). No
/// other normalization (no NFC).
pub fn normalized_name(name: &str) -> String {
    name.trim_matches(char::is_whitespace).to_lowercase()
}
