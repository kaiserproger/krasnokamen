//! Protocol-independent gameplay value types shared across Krasnokamen domains.
//!
//! This crate must not depend on transport, persistence, runtime, or generated
//! vanilla-data loaders. Wire codecs adapt to these values at the boundary.

/// Network entity id as sent on the wire. Players and mobs share one id space.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct EntityId(pub i32);

/// Player identity for the lifetime of one connection, assigned by the edge.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct ConnectionId(pub u64);

/// The client's chat setting: which text the server may send it (vanilla
/// `ChatVisiblity`). `System` is "commands only": no player chat, but command
/// feedback and other system messages; `Hidden` receives neither.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ChatVisibility {
    #[default]
    Full,
    System,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Hand {
    Main,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DigAction {
    Start,
    Cancel,
    Finish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwingKind {
    None,
    Whack,
    Stab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

impl GameMode {
    #[must_use]
    pub const fn id(self) -> i32 {
        match self {
            Self::Survival => 0,
            Self::Creative => 1,
            Self::Adventure => 2,
            Self::Spectator => 3,
        }
    }

    #[must_use]
    pub const fn from_id(id: i32) -> Self {
        match id {
            1 => Self::Creative,
            2 => Self::Adventure,
            3 => Self::Spectator,
            _ => Self::Survival,
        }
    }
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Down = 0,
    Up = 1,
    North = 2,
    South = 3,
    West = 4,
    East = 5,
}

impl Direction {
    #[must_use]
    pub const fn from_ordinal(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Down),
            1 => Some(Self::Up),
            2 => Some(Self::North),
            3 => Some(Self::South),
            4 => Some(Self::West),
            5 => Some(Self::East),
            _ => None,
        }
    }

    #[must_use]
    pub const fn normal(self) -> (i32, i32, i32) {
        match self {
            Self::Down => (0, -1, 0),
            Self::Up => (0, 1, 0),
            Self::North => (0, 0, -1),
            Self::South => (0, 0, 1),
            Self::West => (-1, 0, 0),
            Self::East => (1, 0, 0),
        }
    }
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractionHand {
    MainHand = 0,
    OffHand = 1,
}

impl InteractionHand {
    #[must_use]
    pub const fn from_ordinal(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::MainHand),
            1 => Some(Self::OffHand),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gameplay_value_ordinals_match_java_contract() {
        for (id, mode) in [
            (0, GameMode::Survival),
            (1, GameMode::Creative),
            (2, GameMode::Adventure),
            (3, GameMode::Spectator),
        ] {
            assert_eq!(mode.id(), id);
            assert_eq!(GameMode::from_id(id), mode);
        }

        for (ordinal, direction, normal) in [
            (0, Direction::Down, (0, -1, 0)),
            (1, Direction::Up, (0, 1, 0)),
            (2, Direction::North, (0, 0, -1)),
            (3, Direction::South, (0, 0, 1)),
            (4, Direction::West, (-1, 0, 0)),
            (5, Direction::East, (1, 0, 0)),
        ] {
            assert_eq!(Direction::from_ordinal(ordinal), Some(direction));
            assert_eq!(direction.normal(), normal);
        }
        for invalid in [i32::MIN, -1, 6, i32::MAX] {
            assert_eq!(Direction::from_ordinal(invalid), None);
        }

        assert_eq!(
            InteractionHand::from_ordinal(0),
            Some(InteractionHand::MainHand)
        );
        assert_eq!(
            InteractionHand::from_ordinal(1),
            Some(InteractionHand::OffHand)
        );
        for invalid in [-1, 2] {
            assert_eq!(InteractionHand::from_ordinal(invalid), None);
        }
    }
}
