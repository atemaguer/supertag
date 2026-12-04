//! The `Authentication-Results` header (RFC 8601), reduced to what admission needs: who wrote
//! the header, and what it says about DMARC.
//!
//! A `From` address is only a claim. The mailbox provider checks it when the message arrives
//! and records the outcome in this header under its own name, the authserv-id. A provider that
//! conforms to RFC 8601 section 5 removes any such header that arrives already carrying its
//! name, so a header with the configured name is the provider's own word.

/// What one header says, as far as admission cares.
#[derive(Debug, PartialEq)]
pub(super) enum Header {
    /// Written under another name. It proves nothing and vetoes nothing.
    Other,
    /// It names the provider, or something a lenient reader would take for the provider, and
    /// does not follow the grammar exactly. The message fails closed.
    Unreadable,
    /// Written under the provider's name: its DMARC results.
    Results(Vec<Dmarc>),
}

#[derive(Debug, PartialEq)]
pub(super) struct Dmarc {
    /// Lowercase result, such as `pass` or `fail`.
    pub(super) result: String,
    /// Lowercase `header.from` domain the result is about.
    pub(super) from: Option<String>,
}

#[derive(Debug, PartialEq)]
enum Token {
    Word(String),
    Equals,
    Semicolon,
}

/// The only whitespace a header value holds: space, tab, and the line breaks of folding.
fn blank(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\r' | '\n')
}

/// Splits a header value into words, `=` and `;`. Comments are dropped and quoted strings
/// become one word. `None` when a comment or quote never closes, or when the value holds
/// anything but printable ASCII and blanks.
fn tokens(value: &str) -> Option<Vec<Token>> {
    if !value.chars().all(|c| c.is_ascii_graphic() || blank(c)) {
        return None;
    }
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut characters = value.chars();
    let flush = |word: &mut String, tokens: &mut Vec<Token>| {
        if !word.is_empty() {
            tokens.push(Token::Word(std::mem::take(word)));
        }
    };
    while let Some(character) = characters.next() {
        match character {
            '(' => {
                flush(&mut word, &mut tokens);
                let mut depth = 1;
                while depth > 0 {
                    match characters.next()? {
                        '\\' => {
                            characters.next()?;
                        }
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                }
            }
            '"' => loop {
                match characters.next()? {
                    '\\' => word.push(characters.next()?),
                    '"' => break,
                    other => word.push(other),
                }
            },
            ';' => {
                flush(&mut word, &mut tokens);
                tokens.push(Token::Semicolon);
            }
            '=' => {
                flush(&mut word, &mut tokens);
                tokens.push(Token::Equals);
            }
            other if blank(other) => flush(&mut word, &mut tokens),
            other => word.push(other),
        }
    }
    flush(&mut word, &mut tokens);
    Some(tokens)
}

/// A character of a bare authserv-id: a host name's letters, digits, dots and hyphens, and
/// the underscore some providers use.
fn id_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
}

/// Whether a lenient reader could take the header for one written under `authserv_id`: after
/// dropping comments, quotes and escapes, and treating every character that is not printable ASCII as
/// either a separator or nothing. A provider removes forged headers that carry its name, and
/// may not recognise its name in these forms, so they are never trusted and never ignored.
fn resembles(value: &str, authserv_id: &str) -> bool {
    let mut depth = 0u32;
    let unquoted: String = value
        .split(';')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|character| {
            match character {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                '"' | '\\' => {}
                _ => return depth == 0,
            }
            false
        })
        .collect();
    let first_word = unquoted
        .split(|c: char| !c.is_ascii_graphic())
        .find(|word| !word.is_empty())
        .unwrap_or_default();
    let squeezed: String = unquoted.chars().filter(char::is_ascii_graphic).collect();
    let named = |text: &str| {
        text.get(..authserv_id.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(authserv_id))
            && !text[authserv_id.len()..].starts_with(id_character)
    };
    named(first_word) || named(&squeezed)
}

/// Reads one header value for the provider named `authserv_id`.
///
/// The header is the provider's only when its authserv-id is a bare, unquoted token that
/// equals the configured one, ignoring letter case, and ends at a blank, a `;`, or the end.
pub(super) fn read(value: &str, authserv_id: &str) -> Header {
    let value = value.trim_matches(blank);
    let id_end = value
        .find(|c: char| blank(c) || c == ';')
        .unwrap_or(value.len());
    let id = &value[..id_end];
    if !(id.chars().all(id_character) && id.eq_ignore_ascii_case(authserv_id)) {
        return if resembles(value, authserv_id) {
            Header::Unreadable
        } else {
            Header::Other
        };
    }
    let Some(tokens) = tokens(&value[id_end..]) else {
        return Header::Unreadable;
    };
    let mut segments = tokens.split(|token| *token == Token::Semicolon);
    // An optional version follows the author. Only version 1 exists.
    match segments.next() {
        Some([]) => {}
        Some([Token::Word(version)]) if version == "1" => {}
        _ => return Header::Unreadable,
    }
    let mut results = Vec::new();
    for segment in segments {
        match segment {
            [] => {}
            [Token::Word(none)] if none.eq_ignore_ascii_case("none") => {}
            [
                Token::Word(method),
                Token::Equals,
                Token::Word(result),
                properties @ ..,
            ] => {
                let method = method.split('/').next().unwrap_or_default();
                if method.eq_ignore_ascii_case("dmarc") {
                    let from = properties.windows(3).find_map(|window| match window {
                        [Token::Word(key), Token::Equals, Token::Word(value)]
                            if key.eq_ignore_ascii_case("header.from") =>
                        {
                            Some(value.to_ascii_lowercase())
                        }
                        _ => None,
                    });
                    results.push(Dmarc {
                        result: result.to_ascii_lowercase(),
                        from,
                    });
                }
            }
            _ => return Header::Unreadable,
        }
    }
    Header::Results(results)
}

/// Whether the mailbox provider vouches that the message came from `from_domain`. Only headers
/// written under `authserv_id` count. Every DMARC result in them must be `pass` for exactly
/// that domain, and there must be at least one. The error says what was missing.
pub(super) fn vouches<'a>(
    headers: impl Iterator<Item = &'a str>,
    authserv_id: &str,
    from_domain: &str,
) -> Result<(), &'static str> {
    let mut passed = false;
    for header in headers {
        match read(header, authserv_id) {
            Header::Other => {}
            Header::Unreadable => {
                return Err("the provider's Authentication-Results header is unreadable");
            }
            Header::Results(results) => {
                for dmarc in results {
                    if dmarc.result != "pass" {
                        return Err("DMARC did not pass");
                    }
                    if dmarc.from.as_deref() != Some(&from_domain.to_ascii_lowercase()) {
                        return Err("the DMARC result is for another domain");
                    }
                    passed = true;
                }
            }
        }
    }
    if passed {
        Ok(())
    } else {
        Err("the provider reported no DMARC result")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GMAIL: &str = "mx.google.com;\r\n       dkim=pass header.i=@example.com header.s=s1 header.b=AbC=;\r\n       spf=pass (google.com: domain of alice@example.com designates 192.0.2.1 as permitted sender) smtp.mailfrom=alice@example.com;\r\n       dmarc=pass (p=REJECT sp=REJECT dis=NONE) header.from=example.com";

    fn check(headers: &[&str]) -> Result<(), &'static str> {
        vouches(headers.iter().copied(), "mx.google.com", "example.com")
    }

    #[test]
    fn reads_a_folded_header_with_comments_and_several_methods() {
        assert_eq!(
            read(GMAIL, "mx.google.com"),
            Header::Results(vec![Dmarc {
                result: "pass".into(),
                from: Some("example.com".into())
            }])
        );
        assert_eq!(check(&[GMAIL]), Ok(()));
    }

    #[test]
    fn ignores_case_versions_quotes_and_nested_comments() {
        for header in [
            "MX.Google.Com; DMARC=PASS header.from=Example.COM",
            "mx.google.com 1; dmarc/1 = pass header.from = example.com",
            "mx.google.com (a (nested \\) comment)); dmarc=pass reason=\"a; b = c\" header.from=\"example.com\";",
            "mx.google.com;dmarc=pass(x)header.from=example.com",
        ] {
            assert_eq!(check(&[header]), Ok(()), "{header}");
        }
    }

    #[test]
    fn refuses_anything_but_a_pass_for_the_from_domain() {
        for (header, reason) in [
            (
                "mx.google.com; dmarc=fail header.from=example.com",
                "DMARC did not pass",
            ),
            (
                "mx.google.com; dmarc=none header.from=example.com",
                "DMARC did not pass",
            ),
            (
                "mx.google.com; dmarc=temperror header.from=example.com",
                "DMARC did not pass",
            ),
            (
                "mx.google.com; dmarc=pass header.from=attacker.example",
                "the DMARC result is for another domain",
            ),
            (
                "mx.google.com; dmarc=pass",
                "the DMARC result is for another domain",
            ),
            (
                "mx.google.com; dmarc=pass header.from=sub.example.com",
                "the DMARC result is for another domain",
            ),
            (
                "mx.google.com; none",
                "the provider reported no DMARC result",
            ),
            (
                "mx.google.com; spf=pass smtp.mailfrom=alice@example.com; dkim=pass header.i=@example.com",
                "the provider reported no DMARC result",
            ),
        ] {
            assert_eq!(check(&[header]), Err(reason), "{header}");
        }
        assert_eq!(check(&[]), Err("the provider reported no DMARC result"));
    }

    #[test]
    fn counts_only_the_configured_provider() {
        // Anyone can add a header under another name, and it proves nothing.
        assert_eq!(
            check(&["attacker.example; dmarc=pass header.from=example.com"]),
            Err("the provider reported no DMARC result")
        );
        assert_eq!(
            check(&["mx.google.com.attacker.example; dmarc=pass header.from=example.com"]),
            Err("the provider reported no DMARC result")
        );
        // Nor can another author's failure, or its garbage, veto the provider's pass.
        assert_eq!(
            check(&[
                "attacker.example; dmarc=fail header.from=example.com",
                "other.example; (never closed",
                GMAIL
            ]),
            Ok(())
        );
    }

    #[test]
    fn every_header_from_the_provider_must_pass() {
        assert_eq!(
            check(&[GMAIL, "mx.google.com; dmarc=fail header.from=example.com"]),
            Err("DMARC did not pass")
        );
        assert_eq!(
            check(&[
                "mx.google.com; dmarc=pass header.from=example.com; dmarc=fail header.from=example.com"
            ]),
            Err("DMARC did not pass")
        );
        // A provider may split its results over several headers.
        assert_eq!(
            check(&[
                "mx.google.com; spf=pass smtp.mailfrom=alice@example.com",
                "mx.google.com; dmarc=pass header.from=example.com"
            ]),
            Ok(())
        );
    }

    #[test]
    fn an_unreadable_header_from_the_provider_fails_closed() {
        for header in [
            "mx.google.com; dmarc=pass header.from=example.com (never closed",
            "mx.google.com; dmarc=pass header.from=\"example.com",
            "mx.google.com; dmarc pass header.from=example.com",
            "mx.google.com 2; dmarc=pass header.from=example.com",
            "mx.google.com extra words; dmarc=pass header.from=example.com",
        ] {
            assert_eq!(
                check(&[GMAIL, header]),
                Err("the provider's Authentication-Results header is unreadable"),
                "{header}"
            );
        }
        assert_eq!(read("", "mx.google.com"), Header::Other);
        assert_eq!(read("; dmarc=pass", "mx.google.com"), Header::Other);
    }

    #[test]
    fn a_name_the_provider_might_not_recognise_as_its_own_is_never_trusted() {
        // Each of these would pass if read leniently. A provider strips forged headers that
        // carry its name, and may not see its name in them, so none may count as its word.
        for forged in [
            "mx.google.\"com\"; dmarc=pass header.from=example.com",
            "\"mx.google.com\"; dmarc=pass header.from=example.com",
            "mx.goo\\gle.com; dmarc=pass header.from=example.com",
            "mx.google.com\u{b}; dmarc=pass header.from=example.com",
            "mx.google.com\u{c}1; dmarc=pass header.from=example.com",
            "mx.google.com\u{85}; dmarc=pass header.from=example.com",
            "mx.google.com\u{a0}; dmarc=pass header.from=example.com",
            "\u{a0}mx.google.com; dmarc=pass header.from=example.com",
            "mx.google\u{200b}.com; dmarc=pass header.from=example.com",
            "mx.google.com(comment); dmarc=pass header.from=example.com",
            "(comment) mx.google.com; dmarc=pass header.from=example.com",
        ] {
            assert_eq!(
                read(forged, "mx.google.com"),
                Header::Unreadable,
                "{forged:?}"
            );
            assert_eq!(
                check(&[forged]),
                Err("the provider's Authentication-Results header is unreadable"),
                "{forged:?}"
            );
            // It also spoils the provider's genuine pass: the message fails closed.
            assert!(check(&[GMAIL, forged]).is_err(), "{forged:?}");
        }
        // Whitespace other than blanks anywhere in the provider's own header is unreadable too.
        for odd in [
            "mx.google.com; dmarc=pass\u{a0}header.from=example.com",
            "mx.google.com; dmarc=pass header.from=example.com\u{b}",
            "mx.google.com; dmarc=pass header.from=exämple.com",
        ] {
            assert_eq!(read(odd, "mx.google.com"), Header::Unreadable, "{odd:?}");
        }
        // The exact bare token ends at a space, a tab, a line break, a semicolon, or the end.
        for genuine in [
            "mx.google.com; dmarc=pass header.from=example.com",
            "mx.google.com\t; dmarc=pass header.from=example.com",
            "mx.google.com\r\n ; dmarc=pass header.from=example.com",
            " mx.google.com (comment) 1 ; dmarc=pass header.from=example.com",
        ] {
            assert_eq!(check(&[genuine]), Ok(()), "{genuine:?}");
        }
        assert_eq!(
            read("mx.google.com", "mx.google.com"),
            Header::Results(vec![])
        );
        // A different name stays a different name.
        for other in [
            "mx.google.community; none",
            "smx.google.com; none",
            "x; none",
        ] {
            assert_eq!(read(other, "mx.google.com"), Header::Other, "{other}");
        }
    }
}
