//! Run each Git workflow in its own process so cwd, stdin and Git settings
//! never leak across parallel tests. Model responses and clipboard commands are simulated.
use super::*;
use tempfile::{TempDir, tempdir};

struct Repo(TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(tempdir().unwrap());
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "user.name", "GitSloth Test"]);
        repo.git(&["config", "user.email", "test@example.invalid"]);
        repo
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut cmd = Command::new(program);
        cmd.current_dir(self.0.path())
            .env("HOME", self.0.path())
            .env("XDG_CONFIG_HOME", self.0.path().join(".git/config-home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.0.path().join(".git/no-global"))
            .env("GIT_CONFIG_COUNT", "0");
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
            "GIT_CONFIG_PARAMETERS",
            "GIT_TEMPLATE_DIR",
        ] {
            cmd.env_remove(key);
        }
        cmd
    }

    fn git(&self, args: &[&str]) -> String {
        let out = self.command("git").args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn write(&self, file: &str, data: &str) {
        fs::write(self.0.path().join(file), data).unwrap();
    }

    fn run(&self, args: &[&str], input: &str, response: &str, code: i32) -> String {
        let mut child = self
            .command(env::current_exe().unwrap())
            .env(
                "PATH",
                env::join_paths(
                    std::iter::once(self.0.path().join(".git/test-bin"))
                        .chain(env::split_paths(&env::var_os("PATH").unwrap())),
                )
                .unwrap(),
            )
            .args([
                "--ignored",
                "--exact",
                "workflow_tests::child_cli",
                "--nocapture",
            ])
            .env("TEST_ARGS", serde_json::to_string(args).unwrap())
            .env("TEST_RESPONSE", response)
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
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.contains("workflow complete"), "{stdout}");
        stdout
    }
}

#[test]
#[ignore = "child process entry point invoked by Repo::run"]
fn child_cli() {
    if env::var_os("TEST_ARGS").is_none() {
        return;
    }
    let mut args = vec!["gitsloth".to_string()];
    args.extend(serde_json::from_str::<Vec<String>>(&env::var("TEST_ARGS").unwrap()).unwrap());
    let code = run(&args, |ctx, count| {
        fs::write(".git/test-diff", &ctx.diff).unwrap();
        fs::write(".git/test-branch", &ctx.branch).unwrap();
        parse_commit_messages(&env::var("TEST_RESPONSE").unwrap(), count)
    });
    println!("workflow complete");
    std::process::exit(code);
}

const TWO: &str = r#"["feat: first","fix: second"]"#;

#[test]
fn unstaged_changes_skip_generation_even_before_first_commit() {
    let repo = Repo::new();
    repo.write("new", "hello");
    assert!(repo.run(&[], "", "invalid", 0).contains("No changes"));
    assert!(!repo.0.path().join(".git/test-diff").exists());
    assert_eq!(repo.git(&["status", "--short"]), "?? new");
}

#[test]
fn single_message_confirms_and_commits_only_staged_changes() {
    let repo = Repo::new();
    repo.write("staged", "hello");
    repo.git(&["add", "staged"]);
    repo.write("other", "private text");
    let output = repo.run(&[], "YES\n", TWO, 0);
    assert!(output.contains("Confirm?"));
    assert!(!output.contains("Select ("));
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "feat: first");
    assert_eq!(repo.git(&["status", "--short"]), "?? other");
    assert!(
        !fs::read_to_string(repo.0.path().join(".git/test-diff"))
            .unwrap()
            .contains("private text")
    );
    assert_eq!(
        fs::read_to_string(repo.0.path().join(".git/test-branch")).unwrap(),
        "main"
    );
}

#[test]
fn large_unicode_diff_is_truncated_without_opening_picker() {
    let repo = Repo::new();
    repo.write("large", &"x".repeat(9000));
    repo.git(&["add", "large"]);
    let diff = repo.git(&["diff", "--cached"]);
    let padding = 7999 - diff.find("xxxx").unwrap();
    repo.write("large", &format!("{}🦥more", "x".repeat(padding)));
    let out = repo.run(&["--all", "--yes", "-g", "1"], "", TWO, 0);
    assert!(!out.contains("Confirm?") && !out.contains("Select ("));
    let sent = fs::read_to_string(repo.0.path().join(".git/test-diff")).unwrap();
    assert!(sent.ends_with("... (truncated)"));
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "feat: first");
}

#[test]
fn choosing_second_alternative_commits_it() {
    let repo = Repo::new();
    repo.write("new", "hello");
    let out = repo.run(&["-a", "--generate=2"], "2\n", TWO, 0);
    assert!(out.contains("Select ("));
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "fix: second");
}

#[test]
fn invalid_choices_and_declined_confirmation_preserve_index() {
    let repo = Repo::new();
    repo.write("new", "hello");
    for choice in ["0\n", "3\n", "invalid\n", ""] {
        assert!(
            repo.run(&["-a", "-g", "2"], choice, TWO, 0)
                .contains("aborted")
        );
    }
    assert!(repo.run(&[], "n\n", TWO, 0).contains("aborted"));
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "new");
}

#[test]
fn fewer_suggestions_than_requested_cannot_bypass_confirmation() {
    let repo = Repo::new();
    repo.write("new", "hello");
    let out = repo.run(&["-a", "-g", "3"], "n\n", r#"["fix: only"]"#, 0);
    assert!(out.contains("Confirm?"));
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "new");
}

#[test]
fn bad_responses_never_commit_even_with_yes() {
    let repo = Repo::new();
    repo.write("new", "hello");
    for bad in ["invalid", "[]", r#"["  "]"#, "[123]"] {
        assert!(
            repo.run(&["-a", "-y"], "", bad, 1)
                .contains("Failed to generate")
        );
    }
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "new");
}

#[test]
fn fenced_json_preserves_multiline_message() {
    let response = "```json\n[\"fix: subject\\n\\nBody\"]\n```";
    assert_eq!(
        parse_commit_messages(response, 1).unwrap(),
        ["fix: subject\n\nBody"]
    );
}

#[cfg(unix)]
#[test]
fn clipboard_mode_copies_without_committing_and_reports_errors() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new();
    let bin = repo.0.path().join(".git/test-bin");
    fs::create_dir(&bin).unwrap();
    let stub = bin.join("pbcopy");
    fs::write(&stub, "#!/bin/sh\ncat > .git/test-clipboard\n").unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    repo.write("new", "hello");
    repo.run(&["-a", "-c", "-y"], "", TWO, 0);
    assert_eq!(
        fs::read_to_string(repo.0.path().join(".git/test-clipboard")).unwrap(),
        "feat: first"
    );
    fs::write(stub, "#!/bin/sh\ncat >/dev/null\nexit 1\n").unwrap();
    assert!(
        repo.run(&["--clipboard", "--yes"], "", TWO, 1)
            .contains("Failed to copy")
    );
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "new");
}
