//! What an HDR picture says about itself in XMP, without everything else in there.
//!
//! Viewers need some of it to show the picture as it was taken.
//! The same packet can tell who took it, where, and with what.

use std::fmt::{self, Write as _};

use anyhow::{Context as _, Result};
use roxmltree::{Document, Node, ParsingOptions};

pub(super) const HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const META: &str = "adobe:ns:meta/";
const ADOBE_HDR: &str = "http://ns.adobe.com/hdr-gain-map/1.0/";
const APPLE_HDR: &str = "http://ns.apple.com/HDRGainMap/1.0/";
const APPLE_PIXEL: &str = "http://ns.apple.com/pixeldatainfo/1.0/";
const CONTAINER: &str = "http://ns.google.com/photos/1.0/container/";
const ITEM: &str = "http://ns.google.com/photos/1.0/container/item/";
/// Real packets have less than ten levels.
const DEEPEST: usize = 32;
const UNKNOWN: &str = "its HDR XMP says something unknown about the gain map";
/// The names under which a clean packet knows the few things that it is about.
const PREFIXES: [(&str, &str); 7] = [
    ("x", META),
    ("rdf", RDF),
    ("hdrgm", ADOBE_HDR),
    ("HDRGainMap", APPLE_HDR),
    ("apdi", APPLE_PIXEL),
    ("Container", CONTAINER),
    ("Item", ITEM),
];

/// What a packet says about the length of the other images in the file.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Lengths {
    pub gain_map: Option<u64>,
    /// It counts bytes in a way that would be wrong afterwards.
    pub is_unknown: bool,
}

/// What stays of a packet.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Rest {
    /// The picture looks the same without it.
    Nothing,
    /// There is nothing in it but the gain map.
    All(Lengths),
    /// The gain map alone. This is shorter than the packet was.
    Part(String, Lengths),
}

/// Which of the two images of an HDR photo something belongs to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Role {
    /// It only says that there is a gain map, and where.
    Picture,
    GainMap,
}

/// Take a packet apart.
///
/// Nothing is written down again that is not known and of the expected form.
/// An unknown word about the gain map is an error, because the picture could need it.
pub(super) fn rest(packet: &[u8]) -> Result<Rest> {
    let (text, document) = parsed(packet)?;

    if !is_about_gain_map(document.root()) {
        return Ok(Rest::Nothing);
    }

    let mut extract = Extract::default();

    for node in document.root().children() {
        extract.add(node)?;
    }

    let Extract {
        xml,
        lengths,
        is_part,
    } = extract;

    if !is_part {
        return Ok(Rest::All(lengths));
    }

    let clean = with_namespaces(&xml);

    anyhow::ensure!(
        clean.len() <= text.len(),
        "its HDR XMP is written in an unusual way"
    );

    Ok(Rest::Part(clean, lengths))
}

/// Which image of an HDR photo has such a packet. Most packets are of any other photo.
///
/// That of a gain map describes it. That of the picture before it lists the images in the file.
pub(super) fn role(packet: &[u8]) -> Result<Option<Role>> {
    let (_, document) = parsed(packet)?;
    let has = |is_meant: fn(Option<&str>, &str) -> bool| {
        document.descendants().any(|node| {
            is_meant(node.tag_name().namespace(), node.tag_name().name())
                || node
                    .attributes()
                    .any(|attribute| is_meant(attribute.namespace(), attribute.name()))
        })
    };

    let is_gain_map = !has(|namespace, _| namespace == Some(CONTAINER))
        && has(|namespace, name| {
            is_hdr(namespace) && (namespace, name) != (Some(ADOBE_HDR), "Version")
        });

    Ok(if is_gain_map {
        Some(Role::GainMap)
    } else if is_about_gain_map(document.root()) {
        Some(Role::Picture)
    } else {
        None
    })
}

/// The text of a packet, and what is in it.
fn parsed(packet: &[u8]) -> Result<(&str, Document<'_>)> {
    let text = std::str::from_utf8(packet).context("its XMP is not UTF-8")?;

    // The parser goes into every level by calling itself, which ends the process at some depth.
    anyhow::ensure!(!is_too_deep(text), "its XMP has too many levels");

    let options = ParsingOptions {
        nodes_limit: 4096,
        ..ParsingOptions::default()
    };
    let document = Document::parse_with_options(text, options).context("its XMP cannot be read")?;

    Ok((text, document))
}

/// Whether the elements of a packet lie deeper in each other than [`DEEPEST`].
fn is_too_deep(xml: &str) -> bool {
    let mut level = 0_usize;
    let mut rest = xml;

    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];

        let foreign = [("!--", "-->"), ("![CDATA[", "]]>"), ("?", "?>")]
            .into_iter()
            .find_map(|(open, close)| rest.strip_prefix(open).map(|inside| (inside, close)));

        if let Some((inside, close)) = foreign {
            rest = inside.find(close).map_or("", |end| &inside[end..]);

            continue;
        }

        let mut quote = None;
        let end = rest.find(|character| {
            match quote {
                Some(open) if open == character => quote = None,
                None if matches!(character, '"' | '\'') => quote = Some(character),
                _ => {}
            }

            character == '>' && quote.is_none()
        });
        let tag = &rest[..end.unwrap_or(rest.len())];

        rest = &rest[tag.len()..];

        if tag.starts_with('/') {
            level = level.saturating_sub(1);
        } else if !tag.ends_with('/') {
            level += 1;
        }

        if level > DEEPEST {
            return true;
        }
    }

    false
}

/// Tell what the prefixes in a packet mean, in its first element.
fn with_namespaces(xml: &str) -> String {
    let (name, rest) = xml.split_at(xml.find([' ', '/', '>']).unwrap_or(xml.len()));
    let mut clean = name.to_owned();

    for (prefix, namespace) in PREFIXES {
        if xml.contains(&format!("<{prefix}:")) || xml.contains(&format!(" {prefix}:")) {
            clean.extend([" xmlns:", prefix, "=\"", namespace, "\""]);
        }
    }

    clean + rest
}

/// Whether viewers need something in here to show the picture as it was taken.
fn is_about_gain_map(node: Node<'_, '_>) -> bool {
    node.descendants().any(|node| {
        is_hdr(node.tag_name().namespace())
            || node.attribute((ITEM, "Semantic")) == Some("GainMap")
            || node
                .attributes()
                .any(|attribute| is_hdr(attribute.namespace()))
    })
}

/// Whether the words with this namespace are about gain maps.
fn is_hdr(namespace: Option<&str>) -> bool {
    matches!(namespace, Some(ADOBE_HDR | APPLE_HDR | APPLE_PIXEL))
}

/// A clean packet while it is written.
#[derive(Default)]
struct Extract {
    xml: String,
    lengths: Lengths,
    /// Whether something was left out.
    is_part: bool,
}

impl Extract {
    fn add(&mut self, node: Node<'_, '_>) -> Result<()> {
        if node.is_element() {
            return self.add_element(node);
        }

        let text = node.text().unwrap_or_default();

        if !node.is_text() {
            // Comments, and instructions for programs that write XMP.
            self.is_part = true;
        } else if !text.trim().is_empty() {
            self.add_text(node, text)?;
        }

        Ok(())
    }

    fn add_element(&mut self, node: Node<'_, '_>) -> Result<()> {
        let name = node.tag_name();
        let is_frame = matches!(
            (name.namespace(), name.name()),
            (Some(META), "xmpmeta")
                | (Some(RDF), "RDF" | "Description" | "Seq" | "Bag" | "li")
                | (Some(CONTAINER), "Directory" | "Item")
                | (Some(ITEM), "Item")
        );
        let is_known = is_frame
            || is_known_value(
                name.namespace(),
                name.name(),
                node.text().unwrap_or_default(),
            );

        // The film of a motion photo is not part of the picture.
        if !is_known || is_another_item(node) {
            anyhow::ensure!(
                name.namespace() != Some(ITEM) && !is_about_gain_map(node),
                UNKNOWN
            );
            self.is_part = true;

            return Ok(());
        }

        // Even an unused name for a namespace can tell something.
        self.is_part |= node.namespaces().any(|namespace| {
            !PREFIXES
                .iter()
                .any(|(prefix, uri)| Some(*prefix) == namespace.name() && *uri == namespace.uri())
        });

        let name = Name(name.namespace(), name.name());

        write!(self.xml, "<{name}")?;
        self.add_attributes(node)?;

        let start = self.xml.len();

        for child in node.children() {
            self.add(child)?;
        }

        if self.xml.len() == start {
            self.xml.push_str("/>");
        } else {
            self.xml.insert(start, '>');
            write!(self.xml, "</{name}>")?;
        }

        Ok(())
    }

    fn add_attributes(&mut self, node: Node<'_, '_>) -> Result<()> {
        for attribute in node.attributes() {
            let (namespace, name) = (attribute.namespace(), attribute.name());
            let value = attribute.value();
            let kept = match (namespace, name, value) {
                // Every description has to say what it is about. Nothing means this file.
                (Some(RDF), "about", _) => Some(""),

                (Some(RDF), "parseType", "Resource")
                | (Some(META), "xmptk", "XMP Core 6.0.0" | "Adobe XMP Core 5.1.2") => Some(value),

                // Without a length it is as long as it is.
                (Some(ITEM), "Length" | "Padding", "0") => None,

                (Some(ITEM), "Length" | "Padding", _) => {
                    self.note_length(node, name, value)?;

                    Some(value)
                }

                _ if is_known_value(namespace, name, value) => Some(value),

                _ => {
                    anyhow::ensure!(
                        !matches!(
                            (namespace, name),
                            (Some(ADOBE_HDR | APPLE_HDR | APPLE_PIXEL), _)
                                | (Some(ITEM), "Mime" | "Semantic")
                        ),
                        UNKNOWN
                    );

                    None
                }
            };

            self.is_part |= kept != Some(value);

            if let Some(value) = kept {
                write!(self.xml, " {}=\"{value}\"", Name(namespace, name))?;
            }
        }

        Ok(())
    }

    fn add_text(&mut self, node: Node<'_, '_>, text: &str) -> Result<()> {
        let is_kept = node.parent_element().is_some_and(|parent| {
            let name = parent.tag_name();

            is_known_value(name.namespace(), name.name(), text)
                || (name.namespace() == Some(RDF) && name.name() == "li" && is_number(text))
        });

        if is_kept {
            self.xml.push_str(text);
        } else {
            let is_about_gain_map = node.ancestors().any(|node| {
                matches!(
                    node.tag_name().namespace(),
                    Some(ADOBE_HDR | APPLE_HDR | APPLE_PIXEL)
                )
            });

            anyhow::ensure!(!is_about_gain_map, UNKNOWN);
            self.is_part = true;
        }

        Ok(())
    }

    /// Remember how long the gain map is said to be. Nobody could correct any other length.
    fn note_length(&mut self, node: Node<'_, '_>, name: &str, value: &str) -> Result<()> {
        let length = value
            .parse()
            .context("its HDR XMP has a length that is no number")?;
        let is_gain_map = name == "Length"
            && node.tag_name().namespace() == Some(CONTAINER)
            && node.tag_name().name() == "Item"
            && node.attribute((ITEM, "Semantic")) == Some("GainMap")
            && node.attribute((ITEM, "Mime")) == Some("image/jpeg");

        if is_gain_map && self.lengths.gain_map.is_none() {
            self.lengths.gain_map = Some(length);
        } else {
            self.lengths.is_unknown = true;
        }

        Ok(())
    }
}

/// A name in a clean packet, with the usual prefix.
#[derive(Clone, Copy)]
struct Name<'a>(Option<&'a str>, &'a str);

impl fmt::Display for Name<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = PREFIXES
            .iter()
            .find(|(_, namespace)| self.0 == Some(namespace));

        if let Some((prefix, _)) = prefix {
            write!(formatter, "{prefix}:")?;
        }

        formatter.write_str(self.1)
    }
}

/// Whether an entry in the list of files means neither of the two images.
fn is_another_item(node: Node<'_, '_>) -> bool {
    node.tag_name().name() == "li"
        && node.descendants().any(|node| {
            node.attribute((ITEM, "Semantic"))
                .is_some_and(|semantic| !matches!(semantic, "Primary" | "GainMap"))
        })
}

fn is_number(value: &str) -> bool {
    value.trim().parse::<f64>().is_ok_and(f64::is_finite)
}

/// Whether a field about the gain map has a value that tells nothing else.
fn is_known_value(namespace: Option<&str>, name: &str, value: &str) -> bool {
    match (namespace, name) {
        (Some(APPLE_PIXEL), "AuxiliaryImageType") => {
            value == "urn:com:apple:photo:2020:aux:hdrgainmap"
        }

        (Some(APPLE_PIXEL), "NativeFormat" | "StoredFormat")
        | (Some(APPLE_HDR), "HDRGainMapVersion" | "HDRGainMapHeadroom") => is_number(value),

        (Some(ADOBE_HDR), "BaseRenditionIsHDR") => matches!(value, "True" | "False"),

        (
            Some(ADOBE_HDR),
            "Version" | "GainMapMin" | "GainMapMax" | "Gamma" | "OffsetSDR" | "OffsetHDR"
            | "HDRCapacityMin" | "HDRCapacityMax",
        ) => value.trim().is_empty() || is_number(value),

        (Some(ITEM), "Mime") => value == "image/jpeg",

        (Some(ITEM), "Semantic") => matches!(value, "Primary" | "GainMap"),

        _ => false,
    }
}

#[cfg(test)]
mod tests;
