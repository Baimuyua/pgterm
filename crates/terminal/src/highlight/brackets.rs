/// Follow the bracket under the cursor or the closing bracket immediately
/// before it. Bound scanning to the original editor's 1,000-character window.
pub(super) fn matching_pair(line: &str, cursor: usize) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let active = match bytes.get(cursor) {
        Some(b'(' | b')' | b'[' | b']' | b'{' | b'}') => cursor,
        _ if matches!(bytes.get(cursor.checked_sub(1)?), Some(b')' | b']' | b'}')) => cursor - 1,
        _ => return None,
    };
    let current = bytes[active] as char;
    let (other, forward) = match current {
        '(' => (')', true),
        '[' => (']', true),
        '{' => ('}', true),
        ')' => ('(', false),
        ']' => ('[', false),
        '}' => ('{', false),
        _ => return None,
    };
    let mut depth = 1;
    let mut closes = |(_, ch): &(usize, char)| {
        if *ch == current {
            depth += 1;
        } else if *ch == other {
            depth -= 1;
        }
        depth == 0
    };
    let partner = if forward {
        let suffix = &line[active + 1..];
        let (offset, _) = suffix.char_indices().take(1000).find(&mut closes)?;
        active + 1 + offset
    } else {
        line[..active]
            .char_indices()
            .rev()
            .take(1000)
            .find(&mut closes)?
            .0
    };
    Some((active, partner))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_nested_multiline_pairs_using_utf8_offsets() {
        for (left, right) in [('(', ')'), ('[', ']'), ('{', '}')] {
            let sql = format!("表{left}\n{left}值{right}{right}");
            assert_eq!(matching_pair(&sql, 3), Some((3, sql.len() - 1)));
            assert_eq!(matching_pair(&sql, sql.len()), Some((sql.len() - 1, 3)));
            assert_eq!(matching_pair(&sql, sql.len() - 2), Some((sql.len() - 2, 5)));
        }
        assert_eq!(matching_pair("((x)", 0), None);
        assert_eq!(matching_pair("()", 0), Some((0, 1)));
        assert_eq!(matching_pair("(x)", 1), None);
        assert_eq!(matching_pair(&format!("({})", "表".repeat(1000)), 0), None);
    }
}
