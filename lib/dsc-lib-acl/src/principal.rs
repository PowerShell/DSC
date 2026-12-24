// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::AclError;
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt::{Display, Formatter};
use std::hash::{Hash, Hasher};
use std::str::FromStr;
use std::sync::OnceLock;

/// A validated Windows security principal.
///
/// Principals deserialize from either a SID or an account/group name. On Windows, construction
/// resolves the input immediately and stores its canonical SID. The optional account/group
/// display name is resolved lazily on first request. Serialization and display always emit the SID.
#[derive(Debug, Clone)]
pub struct Principal {
    sid: String,
    display_name: OnceLock<Option<String>>,
}

impl Principal {
    /// Creates a principal from a SID string.
    ///
    /// # Errors
    ///
    /// Returns [`AclError::InvalidSid`] when `text` is not a valid SID.
    #[cfg(windows)]
    pub fn from_sid(text: &str) -> Result<Self, AclError> {
        Self::reject_nul(text)?;
        let sid = crate::win32::sid::parse_sid(text)?;
        Self::from_owned_sid(&sid)
    }

    /// Returns an error because SID validation requires Windows.
    #[cfg(not(windows))]
    pub fn from_sid(text: &str) -> Result<Self, AclError> {
        Err(Self::windows_only_error(text))
    }

    /// Creates a principal from an account or group name.
    ///
    /// # Errors
    ///
    /// Returns [`AclError::UnresolvablePrincipal`] when `text` cannot be resolved.
    #[cfg(windows)]
    pub fn from_name(text: &str) -> Result<Self, AclError> {
        Self::reject_nul(text)?;
        let sid = crate::win32::sid::lookup_account_name(text)?;
        Self::from_owned_sid(&sid)
    }

    /// Returns an error because account and group lookup requires Windows.
    #[cfg(not(windows))]
    pub fn from_name(text: &str) -> Result<Self, AclError> {
        Err(Self::windows_only_error(text))
    }

    /// Returns the resolved account or group name when Windows can provide one.
    #[must_use]
    pub fn display_name(&self) -> Option<String> {
        self.display_name
            .get_or_init(|| {
                #[cfg(windows)]
                {
                    let sid = crate::win32::sid::parse_sid(&self.sid).ok()?;
                    // SAFETY: `sid` owns a valid SID buffer for the duration of this call.
                    unsafe { crate::win32::sid::sid_to_account_name(sid.as_psid()) }
                }
                #[cfg(not(windows))]
                {
                    None
                }
            })
            .clone()
    }

    /// Returns the canonical SID string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.sid
    }

    #[cfg(windows)]
    fn reject_nul(text: &str) -> Result<(), AclError> {
        if text.contains('\0') {
            Err(AclError::UnresolvablePrincipal {
                principal: text.to_string(),
                reason: rust_i18n::t!("principal.nulCharacter").to_string(),
            })
        } else {
            Ok(())
        }
    }

    #[cfg(not(windows))]
    fn windows_only_error(text: &str) -> AclError {
        AclError::UnresolvablePrincipal {
            principal: text.to_string(),
            reason: rust_i18n::t!("principal.windowsOnly").to_string(),
        }
    }

    #[cfg(windows)]
    fn from_owned_sid(sid: &crate::win32::sid::OwnedSid) -> Result<Self, AclError> {
        // SAFETY: `sid` owns a valid SID buffer for the duration of this call.
        let sid_text = unsafe { crate::win32::sid::sid_to_string(sid.as_psid()) }?;
        Ok(Self {
            sid: sid_text,
            display_name: OnceLock::new(),
        })
    }

    /// Creates a principal from a SID pointer supplied by a Windows security descriptor.
    ///
    /// # Safety
    ///
    /// `sid` must point to a valid SID for the duration of this call.
    #[cfg(windows)]
    pub(crate) unsafe fn from_psid(sid: windows::Win32::Security::PSID) -> Result<Self, AclError> {
        // SAFETY: upheld by the caller.
        let sid_text = unsafe { crate::win32::sid::sid_to_string(sid) }?;
        Ok(Self {
            sid: sid_text,
            display_name: OnceLock::new(),
        })
    }
}

#[cfg(windows)]
impl FromStr for Principal {
    type Err = AclError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if crate::win32::sid::looks_like_sid(value) {
            Self::from_sid(value)
        } else {
            Self::from_name(value)
        }
    }
}

#[cfg(not(windows))]
impl FromStr for Principal {
    type Err = AclError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Err(Self::windows_only_error(value))
    }
}

impl TryFrom<&str> for Principal {
    type Error = AclError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl TryFrom<String> for Principal {
    type Error = AclError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl Display for Principal {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.sid)
    }
}

impl PartialEq for Principal {
    fn eq(&self, other: &Self) -> bool {
        self.sid == other.sid
    }
}

impl Eq for Principal {}

impl Hash for Principal {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.sid.hash(state);
    }
}

impl PartialEq<str> for Principal {
    fn eq(&self, other: &str) -> bool {
        self.sid.eq_ignore_ascii_case(other)
            || self
                .display_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(other))
    }
}

impl PartialEq<&str> for Principal {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

impl PartialEq<String> for Principal {
    fn eq(&self, other: &String) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<Principal> for str {
    fn eq(&self, other: &Principal) -> bool {
        other == self
    }
}

impl PartialEq<Principal> for &str {
    fn eq(&self, other: &Principal) -> bool {
        other == *self
    }
}

impl PartialEq<Principal> for String {
    fn eq(&self, other: &Principal) -> bool {
        other == self
    }
}

impl Serialize for Principal {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.sid)
    }
}

impl<'de> Deserialize<'de> for Principal {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::try_from(value).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for Principal {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Principal".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        String::json_schema(generator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn parsing_and_string_conversions_resolve_names_and_sids() {
        for value in ["s-1-5-18", "SYSTEM"] {
            assert_eq!(value.parse::<Principal>().unwrap().as_str(), "S-1-5-18");
            assert_eq!(Principal::try_from(value).unwrap().as_str(), "S-1-5-18");
            assert_eq!(
                Principal::try_from(value.to_owned()).unwrap().as_str(),
                "S-1-5-18"
            );
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn parsing_and_string_conversions_require_windows() {
        let value = "S-1-5-18";
        for result in [
            value.parse::<Principal>(),
            Principal::try_from(value),
            Principal::try_from(value.to_owned()),
        ] {
            assert!(matches!(
                result,
                Err(AclError::UnresolvablePrincipal { principal, .. }) if principal == value
            ));
        }
    }

    #[cfg(windows)]
    #[test]
    fn sid_construction_is_canonical_and_serializes_as_a_string() {
        let principal = Principal::from_sid("s-1-5-18").unwrap();

        assert_eq!(principal.as_str(), "S-1-5-18");
        assert_eq!(serde_json::to_string(&principal).unwrap(), "\"S-1-5-18\"");
    }

    #[cfg(windows)]
    #[test]
    fn name_construction_resolves_display_name_lazily_and_compares_by_name_or_sid() {
        let principal = Principal::from_name("SYSTEM").unwrap();
        assert!(principal.display_name.get().is_none());

        let display_name = principal.display_name().unwrap();

        assert_eq!(principal.display_name.get(), Some(&Some(display_name.clone())));
        assert_eq!(principal, "S-1-5-18");
        assert_eq!(display_name, principal);
    }

    #[cfg(windows)]
    #[test]
    fn deserialization_rejects_embedded_nul() {
        let error = serde_json::from_str::<Principal>("\"Everyone\\u0000DSC-Invalid\"").unwrap_err();

        assert!(error.to_string().contains("must not contain NUL"));
    }
}
