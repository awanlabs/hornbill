//! Serde helpers for TypeScript's `field?: T | null`, where "absent" and
//! `null` are different values that must both survive a round trip.

pub(crate) mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    /// Only called for `Some(_)`; pair with
    /// `skip_serializing_if = "Option::is_none"` so absent stays absent.
    pub(crate) fn serialize<S, T>(
        value: &Option<Option<T>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: Serialize,
    {
        match value {
            Some(inner) => inner.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }

    /// Present (`null` or a value) becomes `Some(_)`. Pair with
    /// `#[serde(default)]` so an absent key becomes `None`.
    pub(crate) fn deserialize<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        Option::<T>::deserialize(deserializer).map(Some)
    }
}
