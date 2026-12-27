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
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "GEMINI_API_KEY",
            "GROQ_API_KEY",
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
        self.run_captured(args, input, response, code).0
    }

    fn run_captured(
        &self,
        args: &[&str],
        input: &str,
        response: &str,
        code: i32,
    ) -> (String, String) {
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
        (stdout, String::from_utf8(out.stderr).unwrap())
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
    let response = env::var("TEST_RESPONSE").unwrap();
    let mut replies = response.split('\x1e');
    let mut first = true;
    let code = run(&args, |prompt| {
        if std::mem::take(&mut first) {
            fs::write(".git/test-initial", prompt).unwrap();
        }
        fs::write(".git/test-prompt", prompt).unwrap();
        Ok(replies
            .next()
            .expect("unexpected provider request")
            .to_owned())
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
    assert!(!repo.0.path().join(".git/test-initial").exists());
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
        !fs::read_to_string(repo.0.path().join(".git/test-initial"))
            .unwrap()
            .contains("private text")
    );
    assert!(
        fs::read_to_string(repo.0.path().join(".git/test-initial"))
            .unwrap()
            .contains("Branch:\nmain\n")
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
    let sent = fs::read_to_string(repo.0.path().join(".git/test-initial")).unwrap();
    assert!(sent.contains("... (truncated)"));
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "feat: first");
}

#[test]
fn choosing_second_alternative_commits_it() {
    let repo = Repo::new();
    repo.write("new", "hello");
    let out = repo.run(&["-a", "--generate=2"], "2\ny\n", TWO, 0);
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
    repo.run(&["-c"], "e\nfix: copied draft\ny\n", TWO, 0);
    assert_eq!(
        fs::read_to_string(repo.0.path().join(".git/test-clipboard")).unwrap(),
        "fix: copied draft"
    );
    fs::write(stub, "#!/bin/sh\ncat >/dev/null\nexit 1\n").unwrap();
    assert!(
        repo.run(&["--clipboard", "--yes"], "", TWO, 1)
            .contains("Failed to copy")
    );
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "new");
}

const PLAN: &str = r#"[
 {"message":"feat(login): refresh page","files":[3,4]},
 {"message":"fix(db): handle null values","files":[2]},
 {"message":"docs: update guide","files":[1]}
]"#;

fn split_repo() -> Repo {
    let repo = Repo::new();
    repo.write("README.md", "guide");
    repo.write("db.sql", "database");
    repo.write("login page", "staged");
    repo.write("login.test", "tests");
    repo.git(&["add", "-A"]);
    repo.write("login page", "private edit");
    repo
}

#[test]
fn split_groups_related_files_and_respects_partial_staging() {
    let repo = split_repo();
    let tree = repo.git(&["write-tree"]);
    let out = repo.run(&["--split"], "y\n", PLAN, 0);
    assert!(out.contains("Proposed commits (3)"));
    assert_eq!(
        repo.git(&["log", "--reverse", "--format=%s"]),
        "feat(login): refresh page\nfix(db): handle null values\ndocs: update guide"
    );
    assert_eq!(
        repo.git(&["ls-tree", "--name-only", "HEAD~2"]),
        "login page\nlogin.test"
    );
    assert_eq!(
        repo.git(&["diff", "--name-only", "HEAD~2", "HEAD~1"]),
        "db.sql"
    );
    assert_eq!(
        repo.git(&["diff", "--name-only", "HEAD~1", "HEAD"]),
        "README.md"
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD^{tree}"]), tree);
    assert_eq!(repo.git(&["show", "HEAD:login page"]), "staged");
    assert_eq!(repo.git(&["status", "--short"]), "M \"login page\"");
    let prompt = fs::read_to_string(repo.0.path().join(".git/test-prompt")).unwrap();
    assert!(!prompt.contains("private edit"));
    assert!(prompt.contains("+database"));
}

#[test]
fn split_rejects_bad_plans_and_cancellation_preserves_index() {
    let repo = split_repo();
    let tree = repo.git(&["write-tree"]);
    for bad in [
        "invalid",
        "[]",
        r#"[{"message":"fix: x","files":[1]}]"#,
        r#"[{"message":"fix: x","files":[1,2,3,4,4]}]"#,
        r#"[{"message":"fix: x","files":[1,2,3,4,5]}]"#,
        r#"[{"message":"","files":[1,2,3,4]}]"#,
    ] {
        repo.run(&["-s"], "y\n", bad, 1);
    }
    assert!(repo.run(&["-s"], "n\n", PLAN, 0).contains("aborted"));
    assert_eq!(repo.git(&["write-tree"]), tree);
    assert!(repo.git(&["branch", "--list"]).is_empty());
}

#[test]
fn split_incompatible_flags_fail_before_staging() {
    let repo = Repo::new();
    repo.write("new", "hello");
    for flag in ["--generate=2", "-c", "-y"] {
        repo.run(&["--split", "-a", flag], "", PLAN, 2);
    }
    assert_eq!(repo.git(&["status", "--short"]), "?? new");
}

#[test]
fn split_keeps_rename_together_and_handles_deletion() {
    let repo = Repo::new();
    repo.write("old", "content");
    repo.write("obsolete", "gone");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "initial"]);
    repo.git(&["mv", "old", "new"]);
    repo.git(&["rm", "obsolete"]);
    let plan =
        r#"[{"message":"refactor: rename","files":[1]},{"message":"chore: clean up","files":[2]}]"#;
    repo.run(&["--split"], "yes\n", plan, 0);
    assert_eq!(
        repo.git(&["ls-tree", "--name-only", "HEAD~1"]),
        "new\nobsolete"
    );
    assert_eq!(repo.git(&["ls-tree", "--name-only", "HEAD"]), "new");
    assert!(repo.git(&["status", "--short"]).is_empty());
}

#[cfg(unix)]
#[test]
fn split_hook_failure_keeps_remaining_work_staged() {
    use std::os::unix::fs::PermissionsExt;
    let repo = split_repo();
    let hooks = repo.0.path().join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    fs::write(
        &hook,
        "#!/bin/sh\nif git rev-parse --verify -q HEAD >/dev/null; then exit 1; fi\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();
    repo.run(&["--split"], "y\n", PLAN, 1);
    assert_eq!(
        repo.git(&["log", "--format=%s"]),
        "feat(login): refresh page"
    );
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-only"]),
        "README.md\ndb.sql"
    );
    assert_eq!(
        fs::read_to_string(repo.0.path().join("login page")).unwrap(),
        "private edit"
    );
}

#[test]
fn split_accepts_one_task_and_skips_empty_index() {
    let repo = Repo::new();
    repo.write("app", "hello");
    repo.write("test", "hello");
    assert!(repo.run(&["-s"], "", "invalid", 0).contains("No changes"));
    let plan = r#"[{"message":"feat: add greeting","files":[1,2]}]"#;
    repo.run(&["-s", "-a"], "yes\n", plan, 0);
    assert_eq!(repo.git(&["log", "--format=%s"]), "feat: add greeting");
    assert!(repo.git(&["status", "--short"]).is_empty());
}

#[test]
fn review_revises_selected_message_and_commits_only_final_draft() {
    let repo = Repo::new();
    repo.write("app", "hello");
    let replies = [
        TWO,
        r#"["feat: greet the user","ignored"]"#,
        r#"["feat: greet"]"#,
        r#"["feat: greet\n\nShow a greeting on launch."]"#,
    ]
    .join("\x1e");
    let out = repo.run(
        &["-a", "-g", "2"],
        "2\nr\ns\nd\ne\nfeat: welcome users\ny\n",
        &replies,
        0,
    );
    assert_eq!(out.matches("Select (").count(), 1);
    assert_eq!(out.matches("Confirm?").count(), 5);
    assert!(!out.contains("ignored"));
    assert_eq!(
        repo.git(&["log", "--format=%B"]),
        "feat: welcome users\n\nShow a greeting on launch."
    );
    let prompt = fs::read_to_string(repo.0.path().join(".git/test-prompt")).unwrap();
    assert!(
        prompt.contains("Add useful detail")
            && prompt.contains("Current draft:\nfeat: greet")
            && prompt.contains("+hello")
    );
}

#[test]
fn review_keeps_draft_after_blank_edit_or_invalid_revision() {
    let repo = Repo::new();
    repo.write("file", "data");
    let out = repo.run(
        &["-a"],
        "e\nfix: manual edit\ne\n\ns\ny\n",
        &format!("{TWO}\x1e[]"),
        0,
    );
    assert_eq!(out.matches("fix: manual edit").count(), 4);
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "fix: manual edit");
    let prompt = fs::read_to_string(repo.0.path().join(".git/test-prompt")).unwrap();
    assert!(prompt.contains("Make the message shorter") && prompt.contains("fix: manual edit"));
}

#[test]
fn revision_never_implicitly_approves_a_commit() {
    let repo = Repo::new();
    repo.write("file", "data");
    for input in ["r\nn\n", "r\n", "e\n", "e\nfix: manual\nn\n"] {
        repo.run(&["-a"], input, &format!("{TWO}\x1e{TWO}"), 0);
        assert!(repo.git(&["branch", "--list"]).is_empty());
        if input.starts_with('r') {
            let prompt = fs::read_to_string(repo.0.path().join(".git/test-prompt")).unwrap();
            assert!(prompt.contains("different suggestion"));
        }
    }
    repo.run(&["-g", "2", "-y"], "2\n", TWO, 0);
    assert_eq!(repo.git(&["log", "--format=%s"]), "fix: second");
}

#[test]
fn split_review_scopes_revisions_to_one_group_and_requires_plan_approval() {
    let repo = split_repo();
    let replies = format!("{PLAN}\x1e[\"fix(db): handle nulls\"]");
    repo.run(&["-s"], "2\ns\ny\nn\n", &replies, 0);
    assert!(repo.git(&["branch", "--list"]).is_empty());
    repo.run(&["-s"], "2\ns\ny\ny\n", &replies, 0);
    let prompt = fs::read_to_string(repo.0.path().join(".git/test-prompt")).unwrap();
    assert!(
        prompt.contains("+database") && !prompt.contains("+guide") && !prompt.contains("+staged")
    );
    assert_eq!(
        repo.git(&["log", "--reverse", "--format=%s"]),
        "feat(login): refresh page\nfix(db): handle nulls\ndocs: update guide"
    );
}

fn fake_key() -> String {
    format!("sk-proj-{}", "xyz123".repeat(6))
}

#[test]
fn secrets_block_every_mode_without_calling_provider_or_printing_values() {
    let repo = Repo::new();
    let key = fake_key();
    repo.write(
        "config",
        &format!("{}\nOPENAI_API_KEY={key}", "a".repeat(40000)),
    );
    for args in [
        &["-a", "-y"][..],
        &["--split"],
        &["--check-secrets"],
        &["-c"],
        &["-g", "2"],
        &[],
    ] {
        let (out, err) = repo.run_captured(args, "y\n", TWO, 1);
        assert!(err.contains("config") && err.contains("[REDACTED]"));
        assert!(!err.contains(&key) && !out.contains(&key));
        assert!(!repo.0.path().join(".git/test-initial").exists());
        assert!(!repo.0.path().join(".git/test-prompt").exists());
    }
    assert!(repo.git(&["branch", "--list"]).is_empty());
    assert!(repo.git(&["show", ":config"]).contains(&key));
}

#[test]
fn local_scan_checks_staged_blob_even_when_git_hides_diff() {
    let repo = Repo::new();
    repo.write(".gitattributes", "config -diff\n");
    repo.write("config", &format!("binary\0{}", fake_key()));
    repo.git(&["add", "-A"]);
    repo.write("config", "safe");
    repo.run(&["--check-secrets"], "", "", 1);
    repo.git(&["add", "config"]);
    repo.write("config", &fake_key());
    repo.run(&["--check-secrets"], "", "", 0);
    assert!(!repo.0.path().join(".git/test-initial").exists());
}

#[test]
fn removing_a_secret_redacts_old_lines_in_normal_and_split_prompts() {
    let repo = Repo::new();
    let key = fake_key();
    repo.write("config", &key);
    repo.git(&["add", "config"]);
    repo.git(&["commit", "-m", "fixture"]);
    repo.write("config", "read from environment");
    for (args, reply) in [
        ("-a", TWO),
        (
            "-s",
            r#"[{"message":"fix: remove credential","files":[1]}]"#,
        ),
    ] {
        repo.run(&[args], "n\n", reply, 0);
        let text = fs::read_to_string(repo.0.path().join(".git/test-initial")).unwrap();
        assert!(!text.contains(&key));
        assert!(text.contains("[REDACTED]"));
    }
}

#[test]
fn secrets_in_generated_and_edited_messages_do_not_reach_history_or_revisions() {
    let repo = Repo::new();
    let key = fake_key();
    repo.write("file", "safe");
    let response = serde_json::json!([format!("fix: {key}")]).to_string();
    let (out, err) = repo.run_captured(&["-a", "-y"], "", &response, 1);
    assert!(!out.contains(&key) && !err.contains(&key));
    let (out, err) = repo.run_captured(
        &[],
        &format!("e\nfix: {key}\nr\nn\n"),
        &format!("{TWO}\x1e{TWO}"),
        0,
    );
    assert!(!out.contains(&key) && !err.contains(&key));
    let prompt = fs::read_to_string(repo.0.path().join(".git/test-prompt")).unwrap();
    assert!(!prompt.contains(&key));
    assert!(repo.git(&["branch", "--list"]).is_empty());
}

#[test]
fn branch_and_untracked_paths_are_masked_in_context() {
    let repo = Repo::new();
    let key = fake_key();
    repo.git(&["symbolic-ref", "HEAD", &format!("refs/heads/feature/{key}")]);
    repo.write("app", "hello");
    repo.git(&["add", "app"]);
    repo.write(&key, "untracked");
    repo.run(&[], "r\nn\n", &format!("{TWO}\x1e{TWO}"), 0);
    for name in [".git/test-prompt", ".git/test-initial"] {
        let text = fs::read_to_string(repo.0.path().join(name)).unwrap();
        assert!(!text.contains(&key));
        assert!(text.contains("[REDACTED]"));
    }
}

#[test]
fn note_reaches_alternatives_and_revisions_for_one_run_only() {
    let repo = Repo::new();
    repo.write("login", "fix");
    let note = "This fixes a bug affecting Safari users";
    repo.run(
        &["-a", "--note", note, "-g", "2"],
        "1\nr\nn\n",
        &format!("{TWO}\x1e{TWO}"),
        0,
    );
    for name in [".git/test-initial", ".git/test-prompt"] {
        let text = fs::read_to_string(repo.0.path().join(name)).unwrap();
        assert_eq!(text.matches(note).count(), 1);
        assert!(text.contains("+fix"));
    }
    repo.run(&["-y"], "", TWO, 0);
    let next = fs::read_to_string(repo.0.path().join(".git/test-initial")).unwrap();
    assert!(!next.contains(note));
    assert_eq!(repo.git(&["log", "--format=%B"]), "feat: first");
}

#[test]
fn note_applies_to_split_plan_and_scoped_revision() {
    let repo = split_repo();
    repo.run(
        &["-s", "-n=Safari login regression"],
        "1\ns\ny\nn\n",
        &format!("{PLAN}\x1e{TWO}"),
        0,
    );
    for name in [".git/test-initial", ".git/test-prompt"] {
        let text = fs::read_to_string(repo.0.path().join(name)).unwrap();
        assert!(text.contains("Safari login regression") && text.contains("+staged"));
        if name.ends_with("prompt") {
            assert!(!text.contains("+database"));
        }
    }
}

#[test]
fn invalid_notes_fail_before_staging_or_requesting() {
    let repo = Repo::new();
    repo.write("login", "fix");
    for args in [
        vec!["-a", "-n"],
        vec!["-a", "--note", "  "],
        vec!["-a", "--note", "-y"],
        vec!["-a", "-n", "one", "--note=two"],
    ] {
        repo.run(&args, "", TWO, 2);
    }
    let key = fake_key();
    let (out, err) = repo.run_captured(&["-a", "--instructions", &key], "", TWO, 1);
    assert!(err.contains("REDACTED") && !err.contains(&key) && !out.contains(&key));
    assert_eq!(repo.git(&["status", "--short"]), "?? login");
    assert!(!repo.0.path().join(".git/test-initial").exists());
}
