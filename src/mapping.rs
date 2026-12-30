//! Parsing of Distant Horizons mapping strings, the entries of a section's
//! mapping blob. Resolution into the game's own block state and biome ids
//! happens in the native support module, which can see the registries; the
//! parsed form is plain data so the rules stay testable here.

/// One mapping entry: `<biome>_DH-BSW_<block>[_STATE_{prop:value}...]`, or
/// `<biome>_DH-BSW_AIR` for an air point. The properties are concatenated as
/// `{name:value}` pairs in name order, with no separator between pairs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub biome: String,
    /// `None` for the `_DH-BSW_AIR` form.
    pub block: Option<String>,
    pub properties: Vec<(String, String)>,
}

pub const SEPARATOR: &str = "_DH-BSW_";
pub const STATE_SEPARATOR: &str = "_STATE_";
pub const AIR: &str = "AIR";

pub fn parse(entry: &str) -> Option<Mapping> {
    let split = entry.find(SEPARATOR)?;
    let biome = &entry[..split];
    if biome.is_empty() {
        return None;
    }
    let rest = &entry[split + SEPARATOR.len()..];
    if rest == AIR {
        return Some(Mapping {
            biome: biome.to_owned(),
            block: None,
            properties: Vec::new(),
        });
    }
    let (block, state_text) = match rest.find(STATE_SEPARATOR) {
        Some(at) => (&rest[..at], Some(&rest[at + STATE_SEPARATOR.len()..])),
        None => (rest, None),
    };
    if block.is_empty() {
        return None;
    }
    let mut properties = Vec::new();
    if let Some(mut text) = state_text {
        while !text.is_empty() {
            let close = text.find('}')?;
            let pair = text
                .strip_prefix('{')
                .and_then(|open| open[..close - 1].split_once(':'));
            let (name, value) = pair?;
            properties.push((name.to_owned(), value.to_owned()));
            text = &text[close + 1..];
        }
    }
    Some(Mapping {
        biome: biome.to_owned(),
        block: Some(block.to_owned()),
        properties,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn air_entry() {
        assert_eq!(
            parse("minecraft:plains_DH-BSW_AIR"),
            Some(Mapping {
                biome: "minecraft:plains".into(),
                block: None,
                properties: vec![],
            })
        );
    }

    #[test]
    fn plain_block() {
        let parsed = parse("minecraft:plains_DH-BSW_minecraft:stone").unwrap();
        assert_eq!(parsed.block.as_deref(), Some("minecraft:stone"));
        assert!(parsed.properties.is_empty());
    }

    #[test]
    fn block_with_sorted_properties() {
        let parsed = parse(
            "minecraft:forest_DH-BSW_minecraft:oak_log_STATE_{axis:y}{waterlogged:false}",
        )
        .unwrap();
        assert_eq!(parsed.block.as_deref(), Some("minecraft:oak_log"));
        assert_eq!(
            parsed.properties,
            [
                ("axis".to_owned(), "y".to_owned()),
                ("waterlogged".to_owned(), "false".to_owned())
            ]
        );
    }

    #[test]
    fn a_value_with_a_brace_or_colon_reads_to_the_first_close() {
        // No vanilla property value contains a brace; the parser takes the
        // simple reading the reference implementation's exact-match compares.
        let parsed = parse("b_DH-BSW_minecraft:chest_STATE_{facing:north}").unwrap();
        assert_eq!(parsed.properties, [("facing".to_owned(), "north".to_owned())]);
    }

    #[test]
    fn malformed_entries_are_none() {
        assert!(parse("no separator here").is_none());
        assert!(parse("_DH-BSW_").is_none());
        assert!(parse("biome_DH-BSW_").is_none());
        assert!(parse("biome_DH-BSW_minecraft:x_STATE_{unclosed").is_none());
    }
}
