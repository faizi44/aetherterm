use crate::text::is_deceptive;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlError {
    TooLong,
    ForbiddenCharacter,
    ForbiddenScheme,
    MissingHost,
}

/// A URL that may be opened, plus the reason to ask first, if there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlReview {
    pub url: String,
    pub warning: Option<&'static str>,
}

/// Accepts only `http`, `https` and `mailto`.
///
/// `file:` is refused on purpose: on Windows a UNC path in a link can leak
/// credentials, and elsewhere it can launch local programs.
pub fn review_url(url: &str, max_bytes: usize) -> Result<UrlReview, UrlError> {
    if url.len() > max_bytes {
        return Err(UrlError::TooLong);
    }
    if url
        .chars()
        .any(|c| is_deceptive(c) || c.is_whitespace() || matches!(c, '"' | '<' | '>' | '\\' | '`'))
    {
        return Err(UrlError::ForbiddenCharacter);
    }
    let (scheme, rest) = url.split_once(':').ok_or(UrlError::ForbiddenScheme)?;
    let mut warning = None;
    match scheme.to_ascii_lowercase().as_str() {
        "mailto" if !rest.is_empty() => {}
        "http" | "https" => {
            let rest = rest.strip_prefix("//").ok_or(UrlError::MissingHost)?;
            let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
            let host = authority.rsplit('@').next().unwrap_or("").to_ascii_lowercase();
            if host.is_empty() || host.starts_with(':') {
                return Err(UrlError::MissingHost);
            }
            if authority.contains('@') {
                warning =
                    Some("The address contains a user name, which can disguise the real site.");
            } else if !host.is_ascii()
                // Browsers decode these to other characters.
                || host.contains('%')
                || host.split('.').any(|l| l.starts_with("xn--"))
            {
                warning =
                    Some("The site name uses international characters that can look like others.");
            }
        }
        _ => return Err(UrlError::ForbiddenScheme),
    }
    Ok(UrlReview { url: url.to_owned(), warning })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        let check = |u| review_url(u, 100);
        assert_eq!(check("https://example.com/a?b=c").map(|r| r.warning), Ok(None));
        assert!(check("mailto:a@b.c").is_ok());
        assert!(check("https://google.com@evil.test/").is_ok_and(|r| r.warning.is_some()));
        assert!(check("https://аpple.com").is_ok_and(|r| r.warning.is_some()));
        for hidden in ["xn--pple-43d.com", "www.XN--pple-43d.com", "%D0%B0pple.com"] {
            let review = review_url(&format!("https://{hidden}/"), 100);
            assert!(review.is_ok_and(|r| r.warning.is_some()), "{hidden}");
        }
        for bad in [
            "file:///etc/passwd",
            "file://server/share",
            "javascript:alert(1)",
            "ssh://x",
            "x",
            "ms-msdt:/id",
        ] {
            assert_eq!(check(bad), Err(UrlError::ForbiddenScheme), "{bad}");
        }
        assert_eq!(check("https://a b"), Err(UrlError::ForbiddenCharacter));
        assert_eq!(check("https://a\u{202e}b"), Err(UrlError::ForbiddenCharacter));
        assert_eq!(check("https://\\\\x"), Err(UrlError::ForbiddenCharacter));
        assert_eq!(check("https:///x"), Err(UrlError::MissingHost));
        assert_eq!(check(&format!("https://{}", "a".repeat(100))), Err(UrlError::TooLong));
    }
}
