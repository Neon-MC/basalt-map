//! Dimensões suportadas do Minecraft Bedrock e mapeamento de identificadores.

use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Dimensões principais do Minecraft Bedrock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Dimension {
    /// Mundo principal (`minecraft:overworld`).
    #[default]
    #[serde(rename = "minecraft:overworld")]
    Overworld,
    /// Nether (`minecraft:nether`).
    #[serde(rename = "minecraft:nether")]
    Nether,
    /// The End (`minecraft:the_end`).
    #[serde(rename = "minecraft:the_end")]
    TheEnd,
}

impl Dimension {
    /// Identificador canônico do Bedrock/Basalt.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Overworld => "minecraft:overworld",
            Self::Nether => "minecraft:nether",
            Self::TheEnd => "minecraft:the_end",
        }
    }

    /// Nome amigável para exibição na interface.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Overworld => "Overworld",
            Self::Nether => "Nether",
            Self::TheEnd => "The End",
        }
    }

    /// Limite vertical `(min_y, max_y)` padrão da dimensão.
    pub const fn height_range(self) -> (i32, i32) {
        match self {
            Self::Overworld => (-64, 319),
            Self::Nether => (0, 127),
            Self::TheEnd => (0, 255),
        }
    }
}

impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl FromStr for Dimension {
    type Err = CoreError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "minecraft:overworld" | "overworld" => Ok(Self::Overworld),
            "minecraft:nether" | "nether" => Ok(Self::Nether),
            "minecraft:the_end" | "the_end" | "theend" | "end" => Ok(Self::TheEnd),
            other => Err(CoreError::InvalidDimension(other.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bedrock_and_short_dimension_names() {
        assert_eq!(
            "minecraft:overworld".parse::<Dimension>().unwrap(),
            Dimension::Overworld
        );
        assert_eq!(
            "Overworld".parse::<Dimension>().unwrap(),
            Dimension::Overworld
        );
        assert_eq!("nether".parse::<Dimension>().unwrap(), Dimension::Nether);
        assert_eq!("TheEnd".parse::<Dimension>().unwrap(), Dimension::TheEnd);
        assert!("custom:void".parse::<Dimension>().is_err());
    }
}
