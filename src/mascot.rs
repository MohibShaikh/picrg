//! Magpic, the magpie who collects your pictures and remembers where each one is.

/// One letter per dot; see `color`. Two rows of dots make one row of text.
const ART: [&str; 14] = [
    "...........BBBB.........",
    "..........BBBBBB........",
    ".........BBBGGGB........",
    ".........BBGWkkGB.......",
    ".........BBGWkkGBNNN....",
    "........BBBBGGGB..PPPPPP",
    ".......BBBBBBBB...PSSSGP",
    ".....1122BBWWWW...PSSHSP",
    "...112233BBWWWWW..PSHHHP",
    "..11223344BWWWW...PHHHHP",
    ".11223344BWWWW....PPPPPP",
    "11223344BWWW............",
    "1223344..N.N............",
    "223....NN.NN............",
];

/// Colours from the 256-colour set, which nearly every terminal has.
fn color(dot: u8) -> Option<u8> {
    Some(match dot {
        b'B' => 240, // charcoal, light enough to show on a black terminal
        b'W' => 255, // belly
        b'G' => 220, // monocle
        b'N' => 214, // beak and feet
        b'k' => 232, // eye
        b'1' => 154, // tail, light to dark
        b'2' => 112,
        b'3' => 70,
        b'4' => 28,
        b'P' => 254, // photo: frame, sky, hill
        b'S' => 117,
        b'H' => 71,
        _ => return None,
    })
}

/// Draws the magpie with a line of text beside each of its seven rows.
pub fn beside(text: [&str; 7]) -> String {
    let mut out = String::from("\n");
    for (rows, text) in ART.chunks_exact(2).zip(text) {
        out.push_str("  ");
        for (top, bottom) in rows[0].bytes().zip(rows[1].bytes()) {
            // "▀" fills the top half of a cell; the background colours the bottom half.
            out.push_str(&match (color(top), color(bottom)) {
                (Some(t), Some(b)) => format!("\x1b[38;5;{t};48;5;{b}m▀\x1b[0m"),
                (Some(t), None) => format!("\x1b[38;5;{t}m▀\x1b[0m"),
                (None, Some(b)) => format!("\x1b[38;5;{b}m▄\x1b[0m"),
                (None, None) => " ".to_string(),
            });
        }
        out.push_str("   ");
        out.push_str(text);
        out.push('\n');
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_the_same_width() {
        assert!(ART.iter().all(|row| row.len() == ART[0].len()));
        assert_eq!(beside(["hi"; 7]).matches("hi").count(), 7);
    }
}
