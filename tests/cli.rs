use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn cli(dir: &std::path::Path, args: &[&str], input: &str, code: i32) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gitsloth"))
        .current_dir(dir)
        .args(args)
        .env("XDG_CONFIG_HOME", dir)
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("GROQ_API_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn setup_and_switch_persist_only_provider_name() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    assert!(cli(dir, &["provider"], "", 0).contains("openai"));
    assert!(cli(dir, &["setup"], "2\n", 0).contains("ANTHROPIC_API_KEY"));
    let file = dir.join("gitsloth/provider");
    assert_eq!(fs::read_to_string(&file).unwrap(), "claude");
    for (name, key) in [
        ("gemini", "GEMINI_API_KEY"),
        ("groq", "GROQ_API_KEY"),
        ("openai", "OPENAI_API_KEY"),
        ("claude", "ANTHROPIC_API_KEY"),
    ] {
        cli(dir, &["provider", name], "", 0);
        assert!(cli(dir, &["provider"], "", 0).contains(key));
        assert_eq!(fs::read_to_string(&file).unwrap(), name);
    }
}

#[test]
fn invalid_selection_preserves_settings() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    cli(dir, &["setup"], "Gemini\n", 0);
    for input in ["0\n", "999\n", "unknown\n", ""] {
        cli(dir, &["setup"], input, 1);
    }
    cli(dir, &["provider", "unknown"], "", 1);
    assert!(cli(dir, &["provider"], "", 0).contains("gemini"));
}

#[test]
fn broken_settings_do_not_silently_switch_to_openai() {
    let tmp = tempdir().unwrap();
    fs::create_dir(tmp.path().join("gitsloth")).unwrap();
    fs::write(tmp.path().join("gitsloth/provider"), "unknown").unwrap();
    cli(tmp.path(), &["provider"], "", 1);
    cli(tmp.path(), &["provider", "claude"], "", 0);
}

#[test]
fn help_version_and_argument_errors_work_outside_git() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    assert!(cli(dir, &["--help"], "", 0).contains("setup"));
    assert!(cli(dir, &["-v"], "", 0).contains(env!("CARGO_PKG_VERSION")));
    for flag in ["--unknown", "--yes=maybe", "-g", "--generate=x", "typo"] {
        cli(dir, &[flag], "", 2);
    }
    for value in ["0", "-1"] {
        assert!(cli(dir, &["-g", value], "", 1).contains(">= 1"));
    }
    assert!(cli(dir, &[], "", 1).contains("Not inside a Git repository"));
}
