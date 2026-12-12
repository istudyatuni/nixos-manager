/// The editor retains the literal value, including any quotes and expansions.
pub fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b == b'_' || b.is_ascii_alphabetic())
        && bytes.all(|b| b == b'_' || b.is_ascii_alphanumeric())
}

pub fn single_line(value: &str) -> bool {
    if value.contains(['\0', '\r', '\n']) {
        return false;
    }
    let mut chars = value.chars().peekable();
    let mut quote = None;
    let mut groups = Vec::new();
    while let Some(ch) = chars.next() {
        if ch == '\\' && quote != Some('\'') {
            if chars.next().is_none() {
                return false;
            }
        } else if Some(ch) == quote {
            quote = None;
        } else if quote.is_none() && matches!(ch, '\'' | '"') {
            quote = Some(ch);
        } else if quote != Some('\'') && ch == '$' && matches!(chars.peek(), Some('(' | '{')) {
            let close = if chars.next() == Some('(') { ')' } else { '}' };
            groups.push((close, quote.take()));
        } else if quote.is_none() && groups.last().is_some_and(|(close, _)| *close == ch) {
            quote = groups.pop().unwrap().1;
        } else if ch == '`' && quote != Some('\'') {
            groups.push(('`', quote.take()));
        } else if quote.is_none()
            && ch == '('
            && groups.last().is_some_and(|(close, _)| *close == ')')
        {
            groups.push((')', None));
        }
    }
    groups.is_empty() && quote.is_none()
}

pub enum Line<'a> {
    Verbatim,
    Assignment {
        indent: &'a str,
        name: &'a str,
        value: &'a str,
        ending: &'a str,
    },
}

pub fn parse_line(raw: &str) -> Option<Line<'_>> {
    let body = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(raw);
    if body.contains(['\0', '\r']) {
        return None;
    }
    let trimmed = body.trim_start_matches([' ', '\t']);
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Some(Line::Verbatim);
    }
    let (name, value) = trimmed.split_once('=')?;
    (valid_name(name) && single_line(value)).then(|| Line::Assignment {
        indent: &body[..body.len() - trimmed.len()],
        name,
        value,
        ending: &raw[body.len()..],
    })
}

pub(super) fn supported(contents: &str) -> bool {
    contents.lines().all(|line| parse_line(line).is_some())
}

#[cfg(test)]
mod tests {
    use super::single_line;

    #[test]
    fn recognizes_complete_single_line_values() {
        let cases = [
            ("", true),
            ("a=b # текст", true),
            ("$HOME/bin", true),
            (r#""a 'b' \"c\"""#, true),
            (r#"'literal $( ` " \' "#, true),
            (r"escaped\ space\\", true),
            (r"escaped\${", true),
            (r#""${ROOT:-$(echo "(a)")}/bin""#, true),
            ("$( (echo x) )", true),
            ("`hostname`", true),
            ("abc\0def", false),
            ("abc\r", false),
            ("abc\ndef", false),
            ("abc\\\nnext", false),
            ("abc\\", false),
            ("'abc", false),
            ("\"abc", false),
            (r#""abc\""#, false),
            ("${HOME", false),
            ("$(echo (x)", false),
            ("`hostname", false),
            (r#""$(echo ok)"#, false),
        ];
        for (value, expected) in cases {
            assert_eq!(single_line(value), expected, "value {value:?}");
        }
    }
}
