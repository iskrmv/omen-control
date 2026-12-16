//! Which boards are known to speak the fan protocol used by this app.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoardInfo {
    pub manufacturer: String,
    pub product: String,
    pub board: String,
    pub bios: String,
    pub cpu: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// The board the original macOS project was verified on.
    Reference,
    /// Linux `hp-wmi` drives the fans of this board with the same commands.
    Known,
    /// An HP machine nobody has listed. Read-only until the user opts in.
    Unverified,
    NotHp,
}

pub const REFERENCE_BOARD: &str = "8C78";

/// Board IDs whose Linux `hp-wmi` entry uses the fan-table protocol.
const KNOWN: &[&str] = &[
    "8902", "8A3D", "8A44", "8A4D", "8B2F", "8BA9", "8BAA", "8BAB", "8BB3", "8BBE", "8BC2", "8BCA", "8BCD", "8BD4",
    "8BD5", "8C76", "8C77", "8C99", "8C9C", "8D26", "8D3F", "8D40", "8D41", "8D42", "8D87", "8D88", "8DD0", "8DD6",
    "8DE1", "8E35", "8E41", "8F1C",
];

impl BoardInfo {
    pub fn support(&self) -> Support {
        let maker = self.manufacturer.trim().to_ascii_uppercase();
        if maker != "HP" && !maker.starts_with("HEWLETT") {
            return Support::NotHp;
        }
        let board = self.board.trim().to_ascii_uppercase();
        if board == REFERENCE_BOARD {
            Support::Reference
        } else if KNOWN.contains(&board.as_str()) {
            Support::Known
        } else {
            Support::Unverified
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn info(maker: &str, board: &str) -> BoardInfo {
        BoardInfo { manufacturer: maker.into(), board: board.into(), ..Default::default() }
    }
    #[test]
    fn classifies_boards() {
        assert_eq!(info("HP", "8C78").support(), Support::Reference);
        assert_eq!(info("HP", "8bd4 ").support(), Support::Known);
        assert_eq!(info("HP", "FFFF").support(), Support::Unverified);
        assert_eq!(info("Hewlett-Packard", "1234").support(), Support::Unverified);
        // A matching board ID from another vendor must never unlock writes.
        assert_eq!(info("ASUSTeK", "8C78").support(), Support::NotHp);
    }
}
