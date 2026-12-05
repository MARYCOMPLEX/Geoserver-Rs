//! Zeroizing, log-redacted secret wrapper types (`KRN-16`, `SEC-11`, `SEC-12`).

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use subtle::ConstantTimeEq;
use zeroize::Zeroize;

/// Redaction placeholder emitted by `Debug`, `Display`, and default serialization.
pub const REDACTED_MARKER: &str = "[REDACTED]";

/// Wrapper that redacts secret values in `Debug`/`Display` and zeroes memory on drop.
#[derive(Clone)]
pub struct Secret<T: Zeroize> {
    inner: T,
}

impl<T: Zeroize> Secret<T> {
    /// Wrap a sensitive value.
    #[must_use]
    pub fn new(value: T) -> Self {
        Self { inner: value }
    }

    /// Explicitly borrow the underlying secret value.
    #[must_use]
    pub fn expose_secret(&self) -> &T {
        &self.inner
    }
}

impl<T: Zeroize> Drop for Secret<T> {
    fn drop(&mut self) {
        self.inner.zeroize();
    }
}

impl<T: Zeroize> fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_MARKER)
    }
}

impl<T: Zeroize> fmt::Display for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_MARKER)
    }
}

impl<T: Zeroize> Serialize for Secret<T> {
    /// Always serializes as `[REDACTED]` so API responses and structured logs
    /// never leak credentials (`SEC-12`).
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(REDACTED_MARKER)
    }
}

impl<'de, T: Zeroize + Deserialize<'de>> Deserialize<'de> for Secret<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(Self::new)
    }
}

impl<T: Zeroize + AsRef<[u8]>> PartialEq for Secret<T> {
    /// Constant-time equality to avoid timing side channels on tokens/passwords.
    fn eq(&self, other: &Self) -> bool {
        self.inner.as_ref().ct_eq(other.inner.as_ref()).into()
    }
}

impl<T: Zeroize + AsRef<[u8]>> Eq for Secret<T> {}

/// Convenience alias for redacted secret strings.
pub type SecretString = Secret<String>;

/// Convenience alias for redacted secret byte buffers.
pub type SecretBytes = Secret<Vec<u8>>;

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self::new(value.to_owned())
    }
}

impl From<Vec<u8>> for SecretBytes {
    fn from(value: Vec<u8>) -> Self {
        Self::new(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_redacts_debug_display_and_json() {
        let s = SecretString::from("super-secret-password");
        assert_eq!(format!("{s:?}"), REDACTED_MARKER);
        assert_eq!(format!("{s}"), REDACTED_MARKER);
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            format!("\"{REDACTED_MARKER}\"")
        );
        assert_eq!(s.expose_secret(), "super-secret-password");
    }

    #[test]
    fn secret_constant_time_eq_and_deserialize() {
        let a: SecretString = serde_json::from_str("\"token-abc\"").unwrap();
        let b = SecretString::from("token-abc");
        let c = SecretString::from("token-xyz");
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
