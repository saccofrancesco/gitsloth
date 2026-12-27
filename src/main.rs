mod provider;
mod review;
mod secrets;
mod split;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::Duration;

#[derive(Debug)]
struct CliOptions {
    all: bool,
    clipboard: bool,
    generate: i32,
    yes: bool,
    split: bool,
    note: Option<String>,
}

#[derive(Debug)]
enum ParseOutcome {
    Continue(CliOptions),
    Exit(i32),
}

#[derive(Debug)]
struct GitContext {
    branch: String,
    status: String,
    diff: String,
}

#[derive(Debug)]
struct Spinner {
    running: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Spinner {
    fn start(message: &str) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let worker_running = Arc::clone(&running);
        let msg = message.to_string();

        let handle = thread::spawn(move || {
            let chars = ['⣷', '⣯', '⣟', '⡿', '⢿', '⣻', '⣽', '⣾'];
            let mut idx = 0usize;

            while worker_running.load(Ordering::Relaxed) {
                print!("\r{} {}", chars[idx % chars.len()], msg);
                let _ = io::stdout().flush();
                thread::sleep(Duration::from_millis(100));
                idx = idx.wrapping_add(1);
            }

            print!("\r\x1B[K");
            let _ = io::stdout().flush();
        });

        Self {
            running,
            handle: Some(handle),
        }
    }

    fn stop(mut self) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

const CONVENTIONAL_COMMIT_RULES: &str = r#"
Use Conventional Commits:

<type>(optional scope): <summary>

Types:
feat, fix, docs, style, refactor, perf, test, build, ci, chore, revert

Summary rules:
- lowercase
- no trailing period
- max 72 chars
- imperative mood
"#;
const APP_NAME: &str = env!("CARGO_PKG_NAME");
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    std::process::exit(run(&env::args().collect::<Vec<_>>(), request_completion));
}

fn run(args: &[String], mut complete: impl FnMut(&str) -> Result<String, String>) -> i32 {
    let program = args.first().map_or("gitsloth", String::as_str);

    if matches!(args.get(1).map(String::as_str), Some("setup" | "provider")) {
        return match provider::configure(&args[1..]) {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("{err}");
                1
            }
        };
    }

    if args.len() == 2 && args[1] == "--check-secrets" {
        return match secrets::scan() {
            Ok(_) => {
                println!("No recognized secrets in staged changes.");
                0
            }
            Err(err) => {
                eprintln!("{err}");
                1
            }
        };
    }

    let options = match parse_flags(&args[1..], program) {
        ParseOutcome::Continue(options) => options,
        ParseOutcome::Exit(code) => return code,
    };

    if options.generate < 1 {
        println!("generate must be >= 1");
        return 1;
    }

    if options.split && (options.generate != 1 || options.clipboard || options.yes) {
        eprintln!(
            "--split requires interactive approval and cannot be used with -y, -c or multiple alternatives"
        );
        return 2;
    }

    if !is_git_repo_here() {
        println!("Not inside a Git repository (.git not found here)");
        return 1;
    }

    if options.split
        && let Err(err) = split::check_state()
    {
        eprintln!("{err}");
        return 1;
    }

    if options.all
        && let Err(err) = stage_all_changes()
    {
        println!("Failed to stage changes: {err}");
        return 1;
    }

    let tree = match secrets::scan() {
        Ok(tree) => tree,
        Err(err) => {
            eprintln!("{err}");
            return 1;
        }
    };

    // Use the same developer context for every request in this invocation.
    let mut request = |prompt: &str| match &options.note {
        None => complete(prompt),
        Some(note) => complete(&format!(
            "Developer note: {}\nUse this context only for relevant changes. Preserve the requested response format and commit rules. Do not copy the note verbatim unless appropriate.\n\n{prompt}",
            serde_json::Value::String(note.clone())
        )),
    };

    if options.split {
        return match split::run(request, &tree) {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("Commit split stopped: {err}");
                1
            }
        };
    }

    let ctx = match build_git_context() {
        Ok(ctx) => ctx,
        Err(err) => {
            println!("Failed to build git context: {err}");
            return 1;
        }
    };

    if ctx.diff.trim().is_empty() {
        println!("No changes to commit");
        return 0;
    }

    let messages = match generate_commit_messages(&ctx, options.generate as usize, &mut request) {
        Ok(messages) => messages,
        Err(err) => {
            println!("Failed to generate commit messages: {err}");
            return 1;
        }
    };

    let Some(message) = select_message(&messages) else {
        println!("Operation aborted");
        return 0;
    };

    let message = if options.yes {
        message
    } else {
        let action = if options.clipboard { "copy" } else { "commit" };
        let context = format!(
            "Branch: {}\nStatus: {}\nDiff: {}",
            ctx.branch, ctx.status, ctx.diff
        );
        let Some(approved) = review::review(message, action, &context, request) else {
            println!("Operation aborted");
            return 0;
        };
        approved
    };

    if options.clipboard {
        if let Err(err) = copy_to_clipboard(&message) {
            println!("Failed to copy to clipboard: {err}");
            return 1;
        }
        println!("Message copied to clipboard");
        return 0;
    }

    if let Err(err) = secrets::check_tree(&tree).and_then(|_| create_commit(&message)) {
        println!("{err}");
        return 1;
    }

    0
}

fn parse_flags(args: &[String], program: &str) -> ParseOutcome {
    let mut options = CliOptions {
        all: false,
        clipboard: false,
        generate: 1,
        yes: false,
        split: false,
        note: None,
    };

    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];

        if arg == "--" {
            break;
        }

        if arg == "-h" || arg == "--h" || arg == "-help" || arg == "--help" {
            let mut out = io::stdout();
            print_usage(program, &mut out);
            return ParseOutcome::Exit(0);
        }

        if arg == "-v" || arg == "--v" || arg == "-version" || arg == "--version" {
            println!("{APP_NAME} version: {APP_VERSION}");
            return ParseOutcome::Exit(0);
        }

        if !arg.starts_with('-') || arg == "-" {
            eprintln!("Unexpected argument: {arg}. Run gitsloth --help for usage.");
            return ParseOutcome::Exit(2);
        }

        let trimmed = if let Some(rest) = arg.strip_prefix("--") {
            rest
        } else {
            &arg[1..]
        };

        let (name, inline_value) = match trimmed.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (trimmed, None),
        };

        match name {
            "n" | "note" | "instructions" => {
                let value = inline_value.or_else(|| {
                    i += 1;
                    args.get(i).filter(|v| !v.starts_with('-')).cloned()
                });
                let Some(note) = value.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                    eprintln!("Pass a nonempty note with --note \"context\".");
                    return ParseOutcome::Exit(2);
                };
                if options.note.is_some() {
                    eprintln!("Provide one --note per invocation.");
                    return ParseOutcome::Exit(2);
                }
                if secrets::check_message(note).is_err() {
                    eprintln!(
                        "Possible secret in developer note [REDACTED]. Remove it before continuing."
                    );
                    return ParseOutcome::Exit(1);
                }
                options.note = Some(note.to_owned());
            }
            "s" | "split" if inline_value.is_none() => options.split = true,
            "a" | "all" => {
                let value = inline_value.as_deref().unwrap_or("true");
                match parse_go_bool(value) {
                    Ok(parsed) => options.all = parsed,
                    Err(err) => {
                        eprintln!("invalid boolean value {value:?} for -{name}: {err}");
                        let mut out = io::stderr();
                        print_usage(program, &mut out);
                        return ParseOutcome::Exit(2);
                    }
                }
            }
            "c" | "clipboard" => {
                let value = inline_value.as_deref().unwrap_or("true");
                match parse_go_bool(value) {
                    Ok(parsed) => options.clipboard = parsed,
                    Err(err) => {
                        eprintln!("invalid boolean value {value:?} for -{name}: {err}");
                        let mut out = io::stderr();
                        print_usage(program, &mut out);
                        return ParseOutcome::Exit(2);
                    }
                }
            }
            "y" | "yes" => {
                let value = inline_value.as_deref().unwrap_or("true");
                match parse_go_bool(value) {
                    Ok(parsed) => options.yes = parsed,
                    Err(err) => {
                        eprintln!("invalid boolean value {value:?} for -{name}: {err}");
                        let mut out = io::stderr();
                        print_usage(program, &mut out);
                        return ParseOutcome::Exit(2);
                    }
                }
            }
            "g" | "generate" => {
                let raw_value = if let Some(value) = inline_value {
                    value
                } else {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("flag needs an argument: -{name}");
                        let mut out = io::stderr();
                        print_usage(program, &mut out);
                        return ParseOutcome::Exit(2);
                    }
                    args[i].clone()
                };

                match raw_value.parse::<i32>() {
                    Ok(parsed) => options.generate = parsed,
                    Err(_) => {
                        eprintln!("invalid value {raw_value:?} for flag -{name}: parse error");
                        let mut out = io::stderr();
                        print_usage(program, &mut out);
                        return ParseOutcome::Exit(2);
                    }
                }
            }
            _ => {
                eprintln!("flag provided but not defined: -{name}");
                let mut out = io::stderr();
                print_usage(program, &mut out);
                return ParseOutcome::Exit(2);
            }
        }

        i += 1;
    }

    ParseOutcome::Continue(options)
}

fn parse_go_bool(input: &str) -> Result<bool, &'static str> {
    match input {
        "1" | "t" | "T" | "true" | "TRUE" | "True" => Ok(true),
        "0" | "f" | "F" | "false" | "FALSE" | "False" => Ok(false),
        _ => Err("parse error"),
    }
}

fn print_usage(program: &str, out: &mut dyn Write) {
    let _ = writeln!(out, "Usage of {program}:");
    let _ = writeln!(
        out,
        "  -n, --note <text>\tadd developer context for this run (alias --instructions)"
    );
    let _ = writeln!(
        out,
        "  --check-secrets\tscan staged content locally and exit"
    );
    let _ = writeln!(
        out,
        "  {program} setup\tchoose an AI provider\n  {program} provider [name]\tshow or change the saved provider"
    );
    let _ = writeln!(
        out,
        "  -s, --split\tpropose and review separate commits by task"
    );
    let _ = writeln!(out, "  -a\tshorthand for --all");
    let _ = writeln!(out, "  -all");
    let _ = writeln!(out, "    \tstage all changes before committing");
    let _ = writeln!(out, "  -c\tshorthand for --clipboard");
    let _ = writeln!(out, "  -clipboard");
    let _ = writeln!(out, "    \tcopy selected message to clipboard");
    let _ = writeln!(out, "  -g int");
    let _ = writeln!(out, "    \tshorthand for --generate (default 1)");
    let _ = writeln!(out, "  -generate int");
    let _ = writeln!(
        out,
        "    \tnumber of commit messages to generate (default 1)"
    );
    let _ = writeln!(out, "  -y\tshorthand for --yes");
    let _ = writeln!(out, "  -yes");
    let _ = writeln!(out, "    \tskip message review");
    let _ = writeln!(out, "  -v\tshorthand for --version");
    let _ = writeln!(out, "  -version");
    let _ = writeln!(out, "    \tprint version");
}

fn is_git_repo_here() -> bool {
    let cwd = match env::current_dir() {
        Ok(path) => path,
        Err(_) => return false,
    };

    fs::metadata(cwd.join(".git")).is_ok()
}

fn stage_all_changes() -> Result<(), String> {
    let out = Command::new("git")
        .args(["add", "-A"])
        .output()
        .map_err(|err| err.to_string())?;

    if out.status.success() {
        Ok(())
    } else {
        let mut combined = String::new();
        combined.push_str(&String::from_utf8_lossy(&out.stdout));
        combined.push_str(&String::from_utf8_lossy(&out.stderr));
        Err(format!("git add failed: {combined}"))
    }
}

fn is_command_available(name: &str) -> bool {
    let path_var = match env::var_os("PATH") {
        Some(path_var) => path_var,
        None => return false,
    };

    let paths = env::split_paths(&path_var);
    #[cfg(windows)]
    let exts = env::var_os("PATHEXT")
        .map(|v| {
            v.to_string_lossy()
                .split(';')
                .map(|s| s.trim_matches('.').to_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_else(|| vec!["EXE".to_string(), "BAT".to_string(), "CMD".to_string()]);

    for dir in paths {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return true;
        }

        #[cfg(windows)]
        {
            for ext in &exts {
                let with_ext = dir.join(format!("{name}.{}", ext.to_ascii_lowercase()));
                let with_upper_ext = dir.join(format!("{name}.{}", ext.to_ascii_uppercase()));
                if with_ext.is_file() || with_upper_ext.is_file() {
                    return true;
                }
            }
        }
    }

    false
}

fn copy_to_clipboard(text: &str) -> Result<(), String> {
    let mut cmd = if is_command_available("pbcopy") {
        Command::new("pbcopy")
    } else if is_command_available("xclip") {
        let mut c = Command::new("xclip");
        c.args(["-selection", "clipboard"]);
        c
    } else if is_command_available("wl-copy") {
        Command::new("wl-copy")
    } else if is_command_available("clip") {
        let mut c = Command::new("cmd");
        c.args(["/c", "clip"]);
        c
    } else {
        return Err("no clipboard utility found".to_string());
    };

    let mut child = cmd
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|err| err.to_string())?;

    if let Some(stdin) = child.stdin.as_mut() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|err| err.to_string())?;
    }

    let status = child.wait().map_err(|err| err.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("clipboard command exited with status {status}"))
    }
}

fn run_git_output(args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .output()
        .map_err(|err| err.to_string())?;

    if !out.status.success() {
        return Err(format!("git command failed with status {}", out.status));
    }

    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn get_branch_name() -> Result<String, String> {
    run_git_output(&["symbolic-ref", "--short", "HEAD"])
        .or_else(|_| run_git_output(&["rev-parse", "--abbrev-ref", "HEAD"]))
}

fn get_short_git_status() -> Result<String, String> {
    run_git_output(&["status", "--short"])
}

fn get_truncated_diff(max: usize) -> Result<String, String> {
    let out = Command::new("git")
        .args(["diff", "--cached", "--no-ext-diff", "--no-textconv"])
        .output()
        .map_err(|err| err.to_string())?;

    if !out.status.success() {
        return Err(format!("git command failed with status {}", out.status));
    }

    let mut diff = secrets::redact(&String::from_utf8_lossy(&out.stdout));
    if diff.len() > max {
        diff.truncate(diff.floor_char_boundary(max));
        diff.push_str("\n... (truncated)");
    }
    Ok(diff)
}

fn build_git_context() -> Result<GitContext, String> {
    let branch = secrets::redact(&get_branch_name()?);
    let status = secrets::redact(&get_short_git_status()?);
    let diff = get_truncated_diff(8000)?;

    Ok(GitContext {
        branch,
        status,
        diff,
    })
}

fn generate_commit_messages(
    ctx: &GitContext,
    count: usize,
    request: impl FnOnce(&str) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let prompt = format!(
        "\n{}\n\nBranch:\n{}\n\nStatus:\n{}\n\nDiff:\n{}\n\nReturn exactly {} alternative commit message(s) as a JSON array of strings. Each must summarize the entire staged diff as one commit.",
        CONVENTIONAL_COMMIT_RULES, ctx.branch, ctx.status, ctx.diff, count
    );

    parse_commit_messages(&request(&prompt)?, count)
}

fn request_completion(prompt: &str) -> Result<String, String> {
    let provider = provider::current()?;
    let spinner = Spinner::start("Generating commit messages...");
    let result = provider.generate(&secrets::redact(prompt));
    spinner.stop();
    result
}

fn parse_commit_messages(content: &str, count: usize) -> Result<Vec<String>, String> {
    let cleaned = content.trim().replace("```json", "").replace("```", "");

    let mut messages: Vec<String> =
        serde_json::from_str(&cleaned).map_err(|err| err.to_string())?;

    // Extra suggestions must never activate the picker in single-message mode.
    messages.truncate(count);
    if messages.is_empty() || messages.iter().any(|m| m.trim().is_empty()) {
        return Err("Provider returned missing or blank commit messages".to_string());
    }
    for message in &messages {
        secrets::check_message(message)?;
    }
    Ok(messages)
}

fn select_message(messages: &[String]) -> Option<String> {
    if messages.len() == 1 {
        return messages.first().cloned();
    }

    println!("Generated messages:");
    for (idx, message) in messages.iter().enumerate() {
        println!("{}) {}", idx + 1, message);
    }
    print!("Select (0 to abort): ");
    let _ = io::stdout().flush();

    let mut input = String::new();
    if io::stdin().read_line(&mut input).is_err() {
        return None;
    }

    let choice = input.trim().parse::<usize>().unwrap_or(0);
    if choice == 0 || choice > messages.len() {
        None
    } else {
        Some(messages[choice - 1].clone())
    }
}

fn create_commit(message: &str) -> Result<(), String> {
    let out = Command::new("git")
        .args(["commit", "-m", message])
        .output()
        .map_err(|err| err.to_string())?;

    if out.status.success() {
        print!("{}", String::from_utf8_lossy(&out.stdout));
        Ok(())
    } else {
        let mut combined = String::new();
        combined.push_str(&String::from_utf8_lossy(&out.stdout));
        combined.push_str(&String::from_utf8_lossy(&out.stderr));
        Err(format!("commit failed: {combined}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_suggestions_respect_generate_flag() {
        let response = r#"["fix: first", "fix: second", "fix: third"]"#;
        for args in [
            vec![],
            vec!["-g", "1"],
            vec!["--generate", "1"],
            vec!["-g", "2"],
            vec!["--generate", "2"],
        ] {
            let args: Vec<String> = args.into_iter().map(String::from).collect();
            let ParseOutcome::Continue(options) = parse_flags(&args, "gitsloth") else {
                panic!("unexpected exit for {args:?}");
            };
            let messages = parse_commit_messages(response, options.generate as usize).unwrap();
            if args.last().is_some_and(|arg| arg == "2") {
                assert_eq!(messages, ["fix: first", "fix: second"]);
            } else {
                assert_eq!(messages, ["fix: first"]);
                assert_eq!(select_message(&messages).as_deref(), Some("fix: first"));
            }
        }
    }

    #[test]
    fn empty_response_cannot_open_picker() {
        assert!(parse_commit_messages("[]", 1).is_err());
    }
}

#[cfg(test)]
mod workflow_tests;
