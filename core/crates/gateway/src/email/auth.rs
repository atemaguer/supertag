//! The `Authentication-Results` header (RFC 8601), reduced to what admission needs: who wrote
//! the header, and what it says about DMARC.
//!
//! A `From` address is only a claim. The mailbox provider checks it when the message arrives
//! and records the outcome in this header under its own name, the authserv-id. A provider that
//! conforms to RFC 8601 section 5 removes any such header that arrives already carrying its
//! name, so a header with the configured name is the provider's own word.

/// One header's author and its DMARC results.
#[derive(Debug, PartialEq)]
pub(super) struct Results {
    pub(super) authserv_id: String,
    pub(super) dmarc: Vec<Dmarc>,
    /// The header names its author but the rest does not follow the grammar.
    pub(super) malformed: bool,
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

/// Splits a header value into words, `=` and `;`. Comments are dropped, quoted strings become
/// one word, and folding is plain whitespace. `None` when a comment or quote never closes.
fn tokens(value: &str) -> Option<Vec<Token>> {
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
            other if other.is_whitespace() => flush(&mut word, &mut tokens),
            other => word.push(other),
        }
    }
    flush(&mut word, &mut tokens);
    Some(tokens)
}

/// Parses one header value. `None` when it names no author at all.
pub(super) fn parse(value: &str) -> Option<Results> {
    let Some(tokens) = tokens(value) else {
        // The author still decides whether this header counts, so read it from the raw text.
        let authserv_id = value
            .trim_start()
            .split(|c: char| c.is_whitespace() || matches!(c, ';' | '(' | '=' | '"'))
            .next()
            .filter(|id| !id.is_empty())?;
        return Some(Results {
            authserv_id: authserv_id.to_owned(),
            dmarc: Vec::new(),
            malformed: true,
        });
    };
    let mut segments = tokens.split(|token| *token == Token::Semicolon);
    let mut results = match segments.next()? {
        [Token::Word(id)] => Results {
            authserv_id: id.clone(),
            dmarc: Vec::new(),
            malformed: false,
        },
        // An optional version follows the author. Only version 1 exists.
        [Token::Word(id), rest @ ..] => Results {
            authserv_id: id.clone(),
            dmarc: Vec::new(),
            malformed: !matches!(rest, [Token::Word(version)] if version == "1"),
        },
        _ => return None,
    };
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
                    results.dmarc.push(Dmarc {
                        result: result.to_ascii_lowercase(),
                        from,
                    });
                }
            }
            _ => results.malformed = true,
        }
    }
    Some(results)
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
    for results in headers.filter_map(parse) {
        if !results.authserv_id.eq_ignore_ascii_case(authserv_id) {
            continue;
        }
        if results.malformed {
            return Err("the provider's Authentication-Results header is unreadable");
        }
        for dmarc in results.dmarc {
            if dmarc.result != "pass" {
                return Err("DMARC did not pass");
            }
            if dmarc.from.as_deref() != Some(&from_domain.to_ascii_lowercase()) {
                return Err("the DMARC result is for another domain");
            }
            passed = true;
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
        let results = parse(GMAIL).unwrap();
        assert_eq!(results.authserv_id, "mx.google.com");
        assert!(!results.malformed);
        assert_eq!(
            results.dmarc,
            [Dmarc {
                result: "pass".into(),
                from: Some("example.com".into())
            }]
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
        assert_eq!(parse(""), None);
        assert_eq!(parse("; dmarc=pass"), None);
    }
}
