//! The `Link` header (RFC 8288), as far as "where is the next page".

/// The address of the link whose relation is `next`.
pub fn next(header: &str) -> Option<&str> {
    let mut rest = header;
    loop {
        // `<address>; rel="next"; title="a, b"`, links apart by commas.
        let start = rest.find('<')?;
        let end = start + rest[start..].find('>')?;
        let address = &rest[start + 1..end];
        let after = &rest[end + 1..];
        // This link's parameters end at the first comma outside quotes.
        let mut quoted = false;
        let stop = after
            .find(|character| {
                quoted ^= character == '"';
                character == ',' && !quoted
            })
            .unwrap_or(after.len());
        let is_next = after[..stop].split(';').any(|parameter| {
            parameter.split_once('=').is_some_and(|(name, value)| {
                name.trim().eq_ignore_ascii_case("rel")
                    && value
                        .trim()
                        .trim_matches('"')
                        .split_whitespace()
                        .any(|relation| relation.eq_ignore_ascii_case("next"))
            })
        });
        if is_next {
            return Some(address);
        }
        rest = after.get(stop + 1..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::next;

    #[test]
    fn the_next_link_is_found_among_others() {
        let header =
            r#"<https://a/x?page=1>; rel="prev"; title="one, <two>", </x?page=3>; rel="next""#;
        assert_eq!(next(header), Some("/x?page=3"));
        assert_eq!(next("<b>; rel=next"), Some("b"));
        assert_eq!(next(r#"<a>; rel="last""#), None);
        assert_eq!(next("nonsense"), None);
        assert_eq!(next("<unclosed"), None);
    }
}
