use crate::look::{MAX_PIXMAPS, Pixmap, fits};
use serde::de::{Deserialize, Deserializer, Error, IgnoredAny, SeqAccess, Visitor};
use zbus::{Signature, Type};

type WirePixmap<'m> = (i32, i32, &'m [u8]);

#[derive(Debug, PartialEq)]
pub enum Property {
    Flag(bool),
    Text(String),
    Path(String),
    Pixmaps(Vec<Pixmap>),
    Other,
}

impl Type for Property {
    const SIGNATURE: &'static Signature = &Signature::Variant;
}

impl<'m> Deserialize<'m> for Property {
    fn deserialize<D: Deserializer<'m>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_seq(PropertyVisitor)
    }
}

struct PropertyVisitor;

impl<'m> Visitor<'m> for PropertyVisitor {
    type Value = Property;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a property's signature and value")
    }

    fn visit_seq<A: SeqAccess<'m>>(self, mut seq: A) -> Result<Property, A::Error> {
        let signature: Signature = seq.next_element()?.ok_or_else(|| A::Error::invalid_length(0, &self))?;
        let property = match &signature {
            Signature::Bool => seq.next_element()?.map(Property::Flag),
            Signature::Str => seq.next_element()?.map(Property::Text),
            Signature::ObjectPath => seq.next_element()?.map(Property::Path),
            other if other == Vec::<WirePixmap<'_>>::SIGNATURE => {
                seq.next_element()?.map(|FittingPixmaps(pixmaps)| Property::Pixmaps(pixmaps))
            }
            _ => seq.next_element()?.map(|IgnoredAny| Property::Other),
        };
        property.ok_or_else(|| A::Error::invalid_length(1, &self))
    }
}

struct FittingPixmaps(Vec<Pixmap>);

impl<'m> Deserialize<'m> for FittingPixmaps {
    fn deserialize<D: Deserializer<'m>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_seq(PixmapsVisitor)
    }
}

struct PixmapsVisitor;

impl<'m> Visitor<'m> for PixmapsVisitor {
    type Value = FittingPixmaps;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("an icon's pixmaps")
    }

    fn visit_seq<A: SeqAccess<'m>>(self, mut seq: A) -> Result<FittingPixmaps, A::Error> {
        let mut kept = Vec::new();
        while let Some((width, height, pixels)) = seq.next_element::<WirePixmap<'m>>()? {
            if kept.len() < MAX_PIXMAPS && fits(width, height, pixels) {
                kept.push((width, height, pixels.to_vec()));
            }
        }
        Ok(FittingPixmaps(kept))
    }
}
