//! A custom name: the display text plus the text component vanilla stored.
//!
//! Vanilla writes `CustomName` as a plain NBT string for a bare name and as a
//! text component compound (network NBT) whenever the name carries style —
//! colour, bold, font, a translation key, and so on. Keeping only the display
//! text loses that style silently, so [`Name`] carries the whole component
//! verbatim as its network-NBT bytes. [`Name::text`] stays the plain projection
//! selectors and menus read; [`Name::to_nbt`] re-emits what vanilla wrote.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write;
use std::ops::Deref;

use mc_nbt::Tag;
use serde::{Deserialize, Serialize};

use crate::item_nbt::field;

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
    #[serde(skip)]
    translated: bool,
    component: Vec<u8>,
}

impl Name {
    #[must_use]
    pub fn plain(text: impl Into<String>) -> Self {
        Self::Plain(text.into())
    }

    /// Unformatted projection without a language table.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Plain(text) => text,
            Self::Component(component) => &component.text,
        }
    }

    /// Plain text using the server language, including translated custom names.
    #[must_use]
    pub fn localized_text(&self, language: &HashMap<String, String>) -> Cow<'_, str> {
        match self {
            Self::Component(component) if component.translated => Cow::Owned(
                component_text(&component.to_nbt(), Some(language))
                    .expect("component validated at construction"),
            ),
            _ => Cow::Borrowed(self.text()),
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

    /// Read a vanilla entity `CustomName`: a plain string, component compound,
    /// or non-empty component list. Dynamic content remains intact even when
    /// it has no server-side text projection.
    #[must_use]
    pub fn from_nbt(tag: &Tag) -> Option<Self> {
        match tag {
            Tag::String(text) => Some(Self::Plain(text.clone())),
            Tag::Compound(_) | Tag::List(_) => {
                let (text, translated) = Projection::Plain(None).project(tag)?;
                let mut component = Vec::new();
                mc_nbt::write_network_value(&mut component, tag).ok()?;
                Some(Self::Component(ComponentName {
                    text,
                    translated,
                    component,
                }))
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
            Tag::Compound(_) | Tag::List(_) => {
                let (text, translated) = Projection::Plain(None).project(&tag)?;
                Some(Self::Component(ComponentName {
                    text,
                    translated,
                    component: component.to_vec(),
                }))
            }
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

/// Project a component as plain text. Without a language table, use the embedded
/// fallback or the key itself as the template, just as for an unknown key.
#[must_use]
pub fn component_text(tag: &Tag, language: Option<&HashMap<String, String>>) -> Option<String> {
    Projection::Plain(language)
        .project(tag)
        .map(|(text, _)| text)
}

/// Debug output deliberately keeps translation keys and all arguments visible
/// instead of localizing them.
#[must_use]
pub fn debug_text(tag: &Tag) -> String {
    Projection::Debug
        .project(tag)
        .map_or_else(String::new, |(text, _)| text)
}

#[derive(Clone, Copy)]
enum Projection<'a> {
    Plain(Option<&'a HashMap<String, String>>),
    Debug,
}

struct Projector<'a> {
    mode: Projection<'a>,
    text: String,
    translated: bool,
}

impl Projection<'_> {
    fn project(self, tag: &Tag) -> Option<(String, bool)> {
        let mut projection = Projector {
            mode: self,
            text: String::new(),
            translated: false,
        };
        projection.append(tag)?;
        Some((projection.text, projection.translated))
    }
}

impl Projector<'_> {
    fn append(&mut self, tag: &Tag) -> Option<()> {
        match tag {
            Tag::String(text) => self.text.push_str(text),
            Tag::Compound(fields) => self.append_compound(fields)?,
            Tag::List(list) if !list.elements.is_empty() => {
                for child in &list.elements {
                    self.append(child)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn append_compound(&mut self, fields: &[(String, Tag)]) -> Option<()> {
        if let [(key, child)] = fields
            && key.is_empty()
        {
            return self.append(child);
        }
        let string = |key| match field(fields, key) {
            Some(Tag::String(value)) => Some(value.as_str()),
            _ => None,
        };
        if let Some(text) = string("text") {
            self.text.push_str(text);
        } else if let Some(key) = string("translate") {
            let args = field(fields, "with").and_then(|tag| match tag {
                Tag::List(list) => Some(list.elements.as_slice()),
                _ => None,
            });
            self.append_translation(key, string("fallback"), args);
        } else if let Some(key) = string("keybind") {
            self.text.push_str(key);
        } else if !has_unresolved_content(fields) {
            return None;
        }
        if let Some(extra) = field(fields, "extra") {
            self.append(extra)?;
        }
        Some(())
    }

    fn append_translation(&mut self, key: &str, fallback: Option<&str>, args: Option<&[Tag]>) {
        self.translated = true;
        match self.mode {
            Projection::Plain(language) => {
                let template = language
                    .and_then(|language| language.get(key))
                    .map(String::as_str)
                    .or(fallback)
                    .unwrap_or(key);
                let start = self.text.len();
                if self
                    .append_template(template, args.unwrap_or(&[]))
                    .is_none()
                {
                    self.text.truncate(start);
                    self.text.push_str(template);
                }
            }
            Projection::Debug => {
                self.text.push_str(key);
                if let Some(args) = args {
                    self.text.push('[');
                    for (index, arg) in args.iter().enumerate() {
                        if index != 0 {
                            self.text.push_str(", ");
                        }
                        let start = self.text.len();
                        if self.append_argument(arg).is_none() {
                            self.text.truncate(start);
                        }
                    }
                    self.text.push(']');
                }
            }
        }
    }

    fn append_template(&mut self, mut rest: &str, args: &[Tag]) -> Option<()> {
        let mut next = 0;
        while let Some((literal, token)) = rest.split_once('%') {
            self.text.push_str(literal);
            if let Some(suffix) = token.strip_prefix('%') {
                self.text.push('%');
                rest = suffix;
            } else {
                let (index, suffix) = translation_slot(token, &mut next)?;
                self.append_argument(args.get(index)?)?;
                rest = suffix;
            }
        }
        self.text.push_str(rest);
        Some(())
    }

    fn append_argument(&mut self, arg: &Tag) -> Option<()> {
        match arg {
            Tag::Compound(fields) if matches!(fields.as_slice(), [(key, _)] if key.is_empty()) => {
                return self.append_argument(&fields[0].1);
            }
            Tag::Byte(n) => write!(self.text, "{n}").ok()?,
            Tag::Short(n) => write!(self.text, "{n}").ok()?,
            Tag::Int(n) => write!(self.text, "{n}").ok()?,
            Tag::Long(n) => write!(self.text, "{n}").ok()?,
            Tag::Float(n) => append_decimal(&mut self.text, *n, f64::from(*n))?,
            Tag::Double(n) => append_decimal(&mut self.text, *n, *n)?,
            tag => self.append(tag)?,
        }
        Some(())
    }
}

fn append_decimal(
    text: &mut String,
    number: impl std::fmt::Debug + std::fmt::UpperExp,
    value: f64,
) -> Option<()> {
    if value.is_infinite() {
        text.push_str(if value.is_sign_negative() {
            "-Infinity"
        } else {
            "Infinity"
        });
    } else if value.is_finite() && value != 0.0 && !(0.001..1e7).contains(&value.abs()) {
        // Java's decimal string uses an uppercase exponent and at least one
        // fractional digit in scientific notation.
        let start = text.len();
        write!(text, "{number:E}").ok()?;
        if let Some((mantissa, _)) = text[start..].split_once('E')
            && !mantissa.contains('.')
        {
            text.truncate(start);
            write!(text, "{number:.1E}").ok()?;
        }
    } else {
        write!(text, "{number:?}").ok()?;
    }
    Some(())
}

fn translation_slot<'a>(token: &'a str, next: &mut usize) -> Option<(usize, &'a str)> {
    if let Some(suffix) = token.strip_prefix('s') {
        let index = *next;
        *next += 1;
        return Some((index, suffix));
    }
    let digits = token.bytes().take_while(u8::is_ascii_digit).count();
    let suffix = token[digits..].strip_prefix("$s")?;
    let index = token[..digits].parse::<i32>().ok()?.checked_sub(1)?;
    let index = usize::try_from(index).ok()?;
    Some((index, suffix))
}

/// Vanilla 26.3 `ObjectInfos` atlas content: fuzzy dispatch admits the bare
/// `sprite` identifier, and the explicit form names the `atlas` object. Any
/// other `object` value, or a missing/non-identifier `sprite`, is not atlas.
pub(crate) fn atlas_sprite(fields: &[(String, Tag)]) -> bool {
    match field(fields, "object") {
        None => {}
        Some(Tag::String(object)) if object == "atlas" => {}
        Some(_) => return false,
    }
    matches!(field(fields, "sprite"), Some(Tag::String(sprite)) if crate::Identifier::is_valid(sprite))
}

fn has_unresolved_content(fields: &[(String, Tag)]) -> bool {
    ["selector", "nbt", "object"]
        .iter()
        .any(|key| matches!(field(fields, key), Some(Tag::String(_))))
        || atlas_sprite(fields)
        || matches!(field(fields, "score"), Some(Tag::Compound(score))
            if matches!(field(score, "name"), Some(Tag::String(_)))
                && matches!(field(score, "objective"), Some(Tag::String(_))))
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
        let (text, translated) = Projection::Plain(None).project(&tag).ok_or_else(|| {
            serde::de::Error::custom("custom name is missing valid text component content")
        })?;
        Ok(Self {
            text,
            translated,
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
    fn a_score_component_survives_without_a_server_text_projection() {
        let tag = Tag::Compound(vec![
            (
                "score".into(),
                Tag::Compound(vec![
                    ("name".into(), Tag::String("Bessie".into())),
                    ("objective".into(), Tag::String("points".into())),
                ]),
            ),
            ("color".into(), Tag::String("red".into())),
        ]);
        let name = Name::from_nbt(&tag).expect("score component");
        assert!(name.text().is_empty());
        let read: Name = serde_json::from_str(&serde_json::to_string(&name).unwrap()).unwrap();
        assert_eq!(read.to_nbt(), tag);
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

    #[test]
    fn translation_formats_numeric_arguments_and_keeps_invalid_templates_literal() {
        let translation = |fallback: &str| {
            Tag::Compound(vec![
                ("translate".into(), Tag::String("example.missing".into())),
                ("fallback".into(), Tag::String(fallback.into())),
                (
                    "with".into(),
                    Tag::List(mc_nbt::ListTag {
                        element_type: mc_nbt::tag_type::COMPOUND,
                        elements: [
                            Tag::Byte(1),
                            Tag::Byte(2),
                            Tag::Int(19),
                            Tag::Float(2.0),
                            Tag::Double(1e12),
                        ]
                        .map(|arg| Tag::Compound(vec![(String::new(), arg)]))
                        .into(),
                    }),
                ),
            ])
        };
        let valid = translation("%s %s %s %s %s");
        assert_eq!(Name::from_nbt(&valid).unwrap().text(), "1 2 19 2.0 1.0E12");
        let invalid = translation("a%s %6$s!");
        assert_eq!(Name::from_nbt(&invalid).unwrap().text(), "a%s %6$s!");
    }
}
