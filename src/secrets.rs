//! Local checks on staged blobs, independent of diff attributes and prompt limits.
use crate::run_git_output;
use regex::Regex;
use std::{process::Command, sync::LazyLock};

static RULES: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        ("private key", r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----"),
        ("API token", r"\b(?:sk-(?:proj-|ant-)?[a-zA-Z0-9_-]{16,}|(?:gh[pousr]_|github_pat_|gsk_|glpat-|xox[baprs]-|sk_live_|rk_live_)[a-zA-Z0-9_-]{12,}|AIza[a-zA-Z0-9_-]{30,}|(?:AKIA|ASIA)[A-Z0-9]{16})"),
        ("bearer token", r"(?i)\bbearer[ \t]+[a-z0-9._~+/-]{12,}"),
        ("credential in URL", r#"(?i)[a-z][a-z0-9+.-]*://[^/\s:@]+:[^/\s@]+@"#),
        ("credential assignment", r#"(?i)\b(?:[a-z0-9]+[_-])*(?:api[_-]?key|access[_-]?key|secret(?:[_-]?key)?|password|passwd|token|auth[_-]?token|client[_-]?secret)["']?\s*[:=]\s*["']?([^\s"'\x60,;{}()<>]{8,})"#),
    ].into_iter().map(|(name,rule)|(name,Regex::new(rule).unwrap())).collect()
});

fn detect(text: &str) -> Option<&'static str> {
    for key in [
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "GEMINI_API_KEY",
        "GROQ_API_KEY",
    ] {
        if let Ok(value) = std::env::var(key)
            && value.len() >= 8
            && text.contains(&value)
        {
            return Some("configured provider key");
        }
    }
    for (name, rule) in RULES.iter() {
        for found in rule.captures_iter(text) {
            if let Some(value) = found.get(1) {
                let value = value.as_str().to_ascii_lowercase();
                if value.starts_with('$')
                    || value.starts_with("process.env.")
                    || value.starts_with("os.environ")
                    || value.starts_with("env::")
                    || value.starts_with("std::env::")
                    || matches!(
                        value.as_str(),
                        "your_api_key_here" | "changeme" | "placeholder" | "redacted" | "undefined"
                    )
                {
                    continue;
                }
            }
            return Some(name);
        }
    }
    None
}

pub fn redact(text: &str) -> String {
    if detect(text).is_none() {
        return text.to_owned();
    }
    // A PEM body spans many lines. Never send a partial block.
    if text.contains("PRIVATE KEY-----") {
        return "[REDACTED private key]".into();
    }
    let masked = text
        .split('\n')
        .map(|line| {
            if detect(line).is_some() {
                "[REDACTED]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if detect(&masked).is_some() {
        "[REDACTED]".into()
    } else {
        masked
    }
}

pub fn check_message(message: &str) -> Result<(), String> {
    match detect(message) {
        Some(kind) => Err(format!(
            "Possible {kind} in commit message [REDACTED]. Remove it before continuing."
        )),
        None => Ok(()),
    }
}

fn output(args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("git")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Could not inspect staged content. Operation blocked.".into());
    }
    Ok(out.stdout)
}

pub fn check_tree(tree: &str) -> Result<(), String> {
    if run_git_output(&["write-tree"])? != tree {
        return Err("Staged changes changed during review. Run GitSloth again.".into());
    }
    Ok(())
}

pub fn scan() -> Result<String, String> {
    let tree = run_git_output(&["write-tree"])?;
    let raw = output(&[
        "diff",
        "--cached",
        "--raw",
        "--no-renames",
        "--no-abbrev",
        "--no-ext-diff",
        "-z",
    ])?;
    let mut fields = raw.split(|&b| b == 0).filter(|field| !field.is_empty());
    while let Some(header) = fields.next() {
        let path = fields.next().ok_or("Missing staged path")?;
        let path = String::from_utf8_lossy(path);
        let header = std::str::from_utf8(header).map_err(|_| "Invalid staged metadata")?;
        let parts: Vec<_> = header.split_ascii_whitespace().collect();
        let [_, mode, _, oid, status] = parts.as_slice() else {
            return Err("Invalid staged metadata".into());
        };
        if *status == "D" {
            continue;
        }
        if detect(&path).is_some() {
            return Err(
                "Possible secret in staged filename [REDACTED]. Rename it and stage again.".into(),
            );
        }
        // Gitlinks point to commits in another repository.
        if *mode == "160000" {
            continue;
        }
        let blob = output(&["cat-file", "blob", oid])?;
        let text = String::from_utf8_lossy(&blob);
        if let Some(kind) = detect(&text) {
            return Err(format!(
                "Possible {kind} in staged file {path:?} [REDACTED]. Remove the credential and re-stage, or unstage the file. No AI request or commit was made."
            ));
        }
    }
    check_tree(&tree)?;
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_common_credentials_and_masks_entire_private_keys() {
        for value in [
            format!("ghp_{}", "z".repeat(36)),
            format!("AIza{}", "a".repeat(35)),
            format!("AKIA{}", "B".repeat(16)),
            format!("sk-ant-{}", "a".repeat(28)),
            format!("apiKey: '{}'", "abcdef".repeat(4)),
            format!("DATABASE_PASSWORD={}", "x".repeat(16)),
            format!("Bearer {}", "z".repeat(24)),
            format!("{}admin:{}@localhost", "postgres://", "x".repeat(16)),
            format!(
                "-----BEGIN {}-----\nbody\n-----END PRIVATE KEY-----",
                "RSA PRIVATE KEY"
            ),
        ] {
            assert!(check_message(&value).is_err());
            assert!(redact(&value).starts_with("[REDACTED"));
        }
    }

    #[test]
    fn references_and_example_placeholders_are_safe() {
        for text in [
            "OPENAI_API_KEY=your_api_key_here",
            "apiKey: process.env.OPENAI_API_KEY",
            "password=${DB_PASSWORD}",
            "token = env::var(\"TOKEN\")",
            "feat: task-management-improvements",
        ] {
            assert_eq!(redact(text), text);
        }
    }
}
