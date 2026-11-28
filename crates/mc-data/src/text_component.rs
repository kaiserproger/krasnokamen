//! A custom name: the display text plus the text component vanilla stored.
//!
//! Vanilla writes `CustomName` as a plain NBT string for a bare name and as a
//! text component compound (network NBT) whenever the name carries style —
//! colour, bold, font, a translation key, and so on. Keeping only the display
//! text loses that style silently, so [`Name`] carries the whole component
//! verbatim as its network-NBT bytes. [`Name::text`] stays the plain projection
//! selectors and menus read; [`Name::to_nbt`] re-emits what vanilla wrote.

use std::ops::Deref;

use mc_nbt::Tag;
use serde::{Deserialize, Serialize};

/// A custom name: a bare string or a styled text component.
///
/// Serialized untagged so a previously stored plain name (`"Bessie"`) still
/// reads as [`Name::Plain`] from old journals and checkpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Name {
    Plain(String),
    Component(ComponentName),
}

/// A text component name: the text projection and the component verbatim.
///
/// Only the network-NBT bytes are persisted; [`ComponentName::deserialize`]
/// re-derives the projection and rejects bytes that are not a text component,
/// so a corrupt journal entry is reported instead of losing its style.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComponentName {
    #[serde(skip)]
    text: String,
    component: Vec<u8>,
}

impl Name {
    #[must_use]
    pub fn plain(text: impl Into<String>) -> Self {
        Self::Plain(text.into())
    }

    /// The unformatted projection used by server-side selectors and menus.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Plain(text) => text,
            Self::Component(component) => &component.text,
        }
    }

    #[must_use]
    pub fn is_styled(&self) -> bool {
        matches!(self, Self::Component(_))
    }

    /// The stored component bytes, when the name carried style.
    #[must_use]
    pub fn component(&self) -> Option<&[u8]> {
        match self {
            Self::Plain(_) => None,
            Self::Component(component) => Some(&component.component),
        }
    }

    /// Read a vanilla entity `CustomName`: a plain string or a text component
    /// (a compound, or the list form whose parts concatenate). Components with
    /// no `text`/`translate` anywhere are not names and return `None`, which is
    /// how vanilla treats an undecodable component.
    #[must_use]
    pub fn from_nbt(tag: &Tag) -> Option<Self> {
        match tag {
            Tag::String(text) => Some(Self::Plain(text.clone())),
            Tag::Compound(_) | Tag::List(_) => {
                let text = component_text(tag)?;
                let mut component = Vec::new();
                mc_nbt::write_network_value(&mut component, tag).ok()?;
                Some(Self::Component(ComponentName { text, component }))
            }
            _ => None,
        }
    }

    pub(crate) fn from_component_bytes(component: &[u8]) -> Option<Self> {
        let mut bytes = component;
        let tag = mc_nbt::read_network_value(&mut bytes).ok()?;
        if !bytes.is_empty() {
            return None;
        }
        match tag {
            Tag::String(text) => Some(Self::Plain(text)),
            Tag::Compound(_) | Tag::List(_) => Some(Self::Component(ComponentName {
                text: component_text(&tag)?,
                component: component.to_vec(),
            })),
            _ => None,
        }
    }

    /// The vanilla NBT form: a plain string or the stored component.
    #[must_use]
    pub fn to_nbt(&self) -> Tag {
        match self {
            Self::Plain(text) => Tag::String(text.clone()),
            Self::Component(component) => component.to_nbt(),
        }
    }

    /// Heap bytes this name retains, for the journal budget.
    #[must_use]
    pub fn heap_size(&self) -> usize {
        match self {
            Self::Plain(text) => text.capacity(),
            Self::Component(component) => {
                component.text.capacity() + component.component.capacity()
            }
        }
    }
}

impl ComponentName {
    fn to_nbt(&self) -> Tag {
        let mut bytes = self.component.as_slice();
        let tag = mc_nbt::read_network_value(&mut bytes).ok();
        assert!(
            bytes.is_empty(),
            "component bytes validated at construction"
        );
        tag.expect("component bytes validated at construction")
    }
}

/// The display-text projection of a text component: its `text`/`translate`
/// string, or the concatenation of a list's parts.
fn component_text(tag: &Tag) -> Option<String> {
    match tag {
        Tag::String(text) => Some(text.clone()),
        Tag::Compound(fields) => {
            let field = |wanted: &str| {
                fields
                    .iter()
                    .find_map(|(key, value)| match (key.as_str(), value) {
                        (key, Tag::String(text)) if key == wanted => Some(text.clone()),
                        _ => None,
                    })
            };
            field("text").or_else(|| field("translate"))
        }
        Tag::List(list) => {
            let mut text = String::new();
            for element in &list.elements {
                text.push_str(&component_text(element)?);
            }
            Some(text)
        }
        _ => None,
    }
}

impl<'de> Deserialize<'de> for ComponentName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            component: Vec<u8>,
        }
        let raw = Raw::deserialize(deserializer)?;
        let mut bytes = raw.component.as_slice();
        let tag = mc_nbt::read_network_value(&mut bytes).map_err(serde::de::Error::custom)?;
        if !bytes.is_empty() {
            return Err(serde::de::Error::custom(
                "custom name component has trailing bytes",
            ));
        }
        if !matches!(tag, Tag::Compound(_) | Tag::List(_)) {
            return Err(serde::de::Error::custom(
                "custom name component must be a compound or list",
            ));
        }
        let text = component_text(&tag).ok_or_else(|| {
            serde::de::Error::custom("custom name component needs a text or translate string")
        })?;
        Ok(Self {
            text,
            component: raw.component,
        })
    }
}

impl Deref for Name {
    type Target = str;

    fn deref(&self) -> &str {
        self.text()
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text())
    }
}

impl From<&str> for Name {
    fn from(text: &str) -> Self {
        Self::plain(text)
    }
}

impl From<String> for Name {
    fn from(text: String) -> Self {
        Self::Plain(text)
    }
}

impl From<&String> for Name {
    fn from(text: &String) -> Self {
        Self::plain(text.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styled() -> Tag {
        Tag::Compound(vec![
            ("text".into(), Tag::String("Bessie".into())),
            ("color".into(), Tag::String("red".into())),
        ])
    }

    #[test]
    fn plain_names_keep_the_old_string_form() {
        assert_eq!(
            serde_json::to_string(&Name::plain("Bessie")).unwrap(),
            "\"Bessie\""
        );
        let read: Name = serde_json::from_str("\"Bessie\"").unwrap();
        assert_eq!(read, Name::plain("Bessie"));
    }

    #[test]
    fn styled_names_round_trip_the_component() {
        let name = Name::from_nbt(&styled()).expect("styled name");
        assert_eq!(name.text(), "Bessie");
        assert!(name.is_styled());
        let json = serde_json::to_string(&name).unwrap();
        let read: Name = serde_json::from_str(&json).unwrap();
        assert_eq!(read, name);
        assert_eq!(read.to_nbt(), styled());
    }

    #[test]
    fn corrupt_component_bytes_are_reported() {
        assert!(serde_json::from_str::<Name>(r#"{"component":[1]}"#).is_err());
    }

    #[test]
    fn component_without_text_or_translate_is_not_a_name() {
        let colour_only = Tag::Compound(vec![("color".into(), Tag::String("red".into()))]);
        assert!(Name::from_nbt(&colour_only).is_none());
        let mut bytes = Vec::new();
        mc_nbt::write_network_value(&mut bytes, &colour_only).unwrap();
        let json = format!(r#"{{"component":{bytes:?}}}"#);
        assert!(serde_json::from_str::<Name>(&json).is_err());
    }

    #[test]
    fn list_components_project_their_parts() {
        let list = Tag::List(mc_nbt::ListTag {
            element_type: mc_nbt::tag_type::COMPOUND,
            elements: vec![
                Tag::Compound(vec![("text".into(), Tag::String("a".into()))]),
                Tag::Compound(vec![("text".into(), Tag::String("b".into()))]),
            ],
        });
        let name = Name::from_nbt(&list).expect("list component");
        assert_eq!(name.text(), "ab");
        assert_eq!(name.to_nbt(), list);
    }
}
