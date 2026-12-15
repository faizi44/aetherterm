const MASK: &str = "[redacted]";

const PREFIXES: &[&str] = &[
    "sk-",
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "xoxs-",
    "AKIA",
    "ASIA",
    "AIza",
    "ya29.",
    "npm_",
    "pypi-",
    "hf_",
    "eyJ",
    "SG.",
];

const NAMES: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "access_key",
    "private_key",
    "credential",
    "authorization",
];

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '+' | '=' | '~')
}

/// Long strings mixing cases and digits are almost always keys or hashes.
fn looks_random(token: &str) -> bool {
    let core = token.trim_end_matches('=');
    core.len() >= 32
        && !core.contains('/')
        && core.bytes().any(|b| b.is_ascii_digit())
        && core.bytes().any(|b| b.is_ascii_uppercase())
        && core.bytes().any(|b| b.is_ascii_lowercase())
}

fn redact_tokens(line: &str, out: &mut String) -> usize {
    let mut count = 0;
    let mut rest = line;
    while let Some(start) = rest.find(is_token_char) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(|c| !is_token_char(c)).unwrap_or(rest.len());
        let token = &rest[..end];
        // `NAME=value` is one run of token characters; look at the value alone.
        let (head, tail) = match token.split_once('=') {
            Some((h, t)) if !t.is_empty() => (&token[..h.len() + 1], t),
            _ => ("", token),
        };
        let secret = tail.len() >= 12 && PREFIXES.iter().any(|p| tail.starts_with(p));
        if secret || looks_random(tail) {
            out.push_str(head);
            out.push_str(MASK);
            count += 1;
        } else {
            out.push_str(token);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    count
}

/// Byte offset where a secret value starts, for lines like `DB_PASSWORD=...`.
fn named_secret(line: &str) -> Option<usize> {
    let lower = line.to_ascii_lowercase();
    let name_end = NAMES.iter().filter_map(|n| lower.find(n).map(|i| i + n.len())).min()?;
    let sep = line[name_end..].find(['=', ':'])? + name_end;
    // The separator must belong to the name, not to unrelated later text.
    if !line[name_end..sep].chars().all(|c| c.is_ascii_alphanumeric() || "_-\"' ".contains(c)) {
        return None;
    }
    let value = sep + 1 + line[sep + 1..].find(|c: char| !c.is_whitespace())?;
    Some(value)
}

/// Masks likely credentials before text leaves the machine. Returns the text
/// and how many values were masked. Best effort: the user still sees and
/// approves exactly what is sent.
pub fn redact(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut count = 0;
    let mut in_key = false;
    for line in text.split_inclusive('\n') {
        if line.contains("-----BEGIN") && line.contains("PRIVATE KEY") {
            in_key = true;
            count += 1;
            out.push_str(MASK);
            out.push('\n');
        }
        if in_key {
            in_key = !line.contains("-----END");
            continue;
        }
        if let Some(at) = named_secret(line) {
            out.push_str(&line[..at]);
            out.push_str(MASK);
            if line.ends_with('\n') {
                out.push('\n');
            }
            count += 1;
            continue;
        }
        count += redact_tokens(line, &mut out);
    }
    (out, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_secrets_and_keeps_the_rest() {
        let text = "export DB_PASSWORD=hunter2 x\n\
                    Authorization: Bearer abc.def\n\
                    key is ghp_abcdefghijklmnop ok\n\
                    AWS=AKIAIOSFODNN7EXAMPLE\n\
                    -----BEGIN RSA PRIVATE KEY-----\nMIIabc\n-----END RSA PRIVATE KEY-----\n\
                    error[E0308]: mismatched types in src/main.rs:10\n";
        let (out, n) = redact(text);
        for leak in ["hunter2", "abc.def", "ghp_", "AKIA", "MIIabc"] {
            assert!(!out.contains(leak), "{leak} leaked: {out}");
        }
        assert!(out.contains("error[E0308]: mismatched types in src/main.rs:10"));
        assert!(out.contains("key is [redacted] ok"));
        assert_eq!(n, 5);
    }

    #[test]
    fn leaves_ordinary_output_alone() {
        let text = "total 8\ndrwxr-xr-x 2 me staff 64 Dec 15 11:35 src\nerror: token expected\n\
                    commit 5f94df4782c1b0a9e8d7c6b5a4f3e2d1c0b9a897\n";
        assert_eq!(redact(text), (text.to_owned(), 0));
    }
}
