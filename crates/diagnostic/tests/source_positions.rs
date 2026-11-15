use diagnostic::source_position;

fn position_by_characters(source: &str, byte: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;
    for (offset, character) in source.char_indices() {
        if offset + character.len_utf8() > byte {
            break;
        }
        if character == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

#[test]
fn byte_positions_match_scalar_positions_at_and_between_utf8_boundaries() {
    for text in ["", "a", "\n", "\r\n", "α😀e\u{301}\r\nβ\rz\n"] {
        for byte in 0..=text.len() + 3 {
            assert_eq!(
                source_position(text, byte),
                position_by_characters(text, byte)
            );
        }
        assert_eq!(
            source_position(text, usize::MAX),
            position_by_characters(text, usize::MAX)
        );
    }
}

#[test]
fn newline_counts_preserve_dense_and_sparse_tails() {
    for length in [0, 1, 7, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129] {
        for prefix in ["a", "\n", "a\n", "\r\n"] {
            let text = format!("{}😀\r\nβ\n", prefix.repeat(length));
            for byte in 0..=text.len() + 3 {
                assert_eq!(
                    source_position(&text, byte),
                    position_by_characters(&text, byte)
                );
            }
        }
    }
}
