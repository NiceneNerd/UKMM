//! YAML input and output with `serde_yaml` 0.9 compatibility semantics.
//!
//! Use these helpers instead of calling `serde_ryml` directly: its default Core
//! profile has different scalar behavior from the YAML files UKMM has
//! historically read and written.

use serde::{Serialize, de::DeserializeOwned};

/// Deserializes one value from a YAML string.
pub fn from_str<T: DeserializeOwned>(input: &str) -> Result<T, serde_ryml::Error> {
    serde_ryml::from_str_with(input, serde_ryml::ReadOptions::serde_yaml())
}

/// Deserializes one value from YAML bytes.
pub fn from_slice<T: DeserializeOwned>(input: &[u8]) -> Result<T, serde_ryml::Error> {
    serde_ryml::from_slice_with(input, serde_ryml::ReadOptions::serde_yaml())
}

/// Serializes a value as a YAML string.
pub fn to_string<T: ?Sized + Serialize>(value: &T) -> Result<String, serde_ryml::Error> {
    serde_ryml::to_string_with(value, serde_ryml::WriteOptions::serde_yaml())
}

#[cfg(test)]
mod tests {
    use serde::{Deserialize, Serialize};

    use super::*;

    #[derive(Debug, PartialEq, Deserialize, Serialize)]
    struct Fixture {
        name:    String,
        enabled: bool,
        entries: Vec<Entry>,
    }

    #[derive(Debug, PartialEq, Deserialize, Serialize)]
    enum Entry {
        Number(u32),
        Text(String),
    }

    #[test]
    fn serde_yaml_semantics_are_preserved() {
        let input = "name: '123'\nenabled: true\nentries:\n  - !Number 4\n  - !Text hello\n";
        let fixture: Fixture = from_str(input).expect("read serde_yaml-compatible input");
        assert_eq!(fixture.name, "123");
        assert!(fixture.enabled);
        assert_eq!(
            from_str::<Fixture>(&to_string(&fixture).expect("write the fixture"))
                .expect("read the fixture back"),
            fixture
        );
    }
}
