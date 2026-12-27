<div align="center">
  <h1>gitsloth: AI-Powered Git Commit Messages</h1>
</div>

<p align="center">
  <a href="https://buymeacoffee.com/saccofrancesco">
    <img src="https://img.shields.io/badge/Buy%20Me%20a%20Coffee-ffdd00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black" />
  </a>
</p>

<h4 align="center">
A lightweight Rust CLI that generates clean, Conventional Commit messages from your staged Git changes using OpenAI, Claude, Gemini, or Groq.
</h4>

<p align="center">
  <img src="https://img.shields.io/github/contributors/saccofrancesco/gitsloth?style=for-the-badge" alt="Contributors">
  <img src="https://img.shields.io/github/forks/saccofrancesco/gitsloth?style=for-the-badge" alt="Forks">
  <img src="https://img.shields.io/github/stars/saccofrancesco/gitsloth?style=for-the-badge" alt="Stars">
  <img src="https://img.shields.io/github/v/release/saccofrancesco/gitsloth?style=for-the-badge" alt="Version">
</p>

<p align="center">
  <a href="#tldr">TL;DR</a> •
  <a href="#key-features">Key Features</a> •
  <a href="#quickstart">Quickstart</a> •
  <a href="#license">License</a>
</p>

---

## TL;DR

gitsloth reads your staged Git diff (plus branch name and status), asks your selected provider for one or more Conventional Commit messages, lets you select one, then commits it (or copies it to your clipboard).

---

## Why gitsloth

- Writing high-quality commit messages is repetitive
- Conventional Commits are useful but often tedious
- This tool automates the process while staying minimal

---

## Key Features

- Local secret detection before generation and redaction of sensitive diff context
- AI-generated Conventional Commit messages
- Multiple suggestions with interactive selection
- Git context: branch, short status, staged diff
- Optional stage-all flow (`-a`)
- Optional clipboard flow (`-c`)
- Interactive editing and AI revisions before committing or copying (`-y` skips review)
- Minimal dependency strategy (Rust stdlib + only HTTP/JSON crates)

---

## Quickstart

### Install prebuilt binary (recommended)

```bash
curl -fsSL https://raw.githubusercontent.com/saccofrancesco/gitsloth/main/install.sh | sh
```

Installer behavior:
- detects macOS/Linux and CPU architecture automatically
- downloads the matching release asset from GitHub Releases
- installs to `/usr/local/bin` when writable, otherwise `~/.local/bin`
- adds the install directory to your shell profile when needed

Optional overrides:

```bash
# Install a specific tag
GITSLOTH_VERSION=v1.4.7 curl -fsSL https://raw.githubusercontent.com/saccofrancesco/gitsloth/main/install.sh | sh

# Install to a custom directory
GITSLOTH_INSTALL_DIR="$HOME/bin" curl -fsSL https://raw.githubusercontent.com/saccofrancesco/gitsloth/main/install.sh | sh
```

### Uninstall

```bash
curl -fsSL https://raw.githubusercontent.com/saccofrancesco/gitsloth/main/uninstall.sh | sh
```

Optional override:

```bash
# Remove from a custom directory too
GITSLOTH_INSTALL_DIR="$HOME/bin" curl -fsSL https://raw.githubusercontent.com/saccofrancesco/gitsloth/main/uninstall.sh | sh
```

### Build from source

```bash
git clone https://github.com/saccofrancesco/gitsloth.git
cd gitsloth
cargo build --release
```

Binary path:

```bash
./target/release/gitsloth
```

### Setup

Run `gitsloth setup` from any directory to choose a provider by number or name.
If you built from source, use `./target/release/gitsloth` in place of `gitsloth`.
OpenAI remains the default until you choose another provider.

| Provider | Model | Environment variable |
| --- | --- | --- |
| `openai` | `gpt-6-luna` (low reasoning) | `OPENAI_API_KEY` |
| `claude` | `claude-haiku-5-5` | `ANTHROPIC_API_KEY` |
| `gemini` | `gemini-helium` | `GEMINI_API_KEY` |
| `groq` | `openai/gpt-oss-20b` | `GROQ_API_KEY` |

Set the corresponding key in your shell before generating messages. You can
keep several keys configured and switch at any time.

```bash
export ANTHROPIC_API_KEY=your_api_key_here
gitsloth provider claude   # Save Claude as the default across repositories
gitsloth provider          # Show the active provider and model
gitsloth provider openai   # Switch back to OpenAI
```

GitSloth stores only the provider name in `$XDG_CONFIG_HOME/gitsloth/provider`
(default `~/.config/gitsloth/provider`). Setup makes no API calls. Generating
messages sends your staged diff, branch and Git status to the selected provider.
If its key is missing, generation stops without trying another provider.

### Usage

```bash
# Generate a single commit message (with confirmation)
./target/release/gitsloth

# Generate multiple messages and choose one
./target/release/gitsloth -g 3

# Stage everything before generating
./target/release/gitsloth -a

# Copy selected message to clipboard instead of committing
./target/release/gitsloth -c

# Skip message review
./target/release/gitsloth -y

# Print installed version
./target/release/gitsloth -v
```

### Custom commit instructions

Use `-n` or `--note` (also `--instructions`) to explain why a change matters
or suggest wording when the diff alone is unclear.

```bash
gitsloth --note "This fixes a bug affecting Safari users"
gitsloth -g 3 -n "Mention the Safari login issue and keep the subject short"
gitsloth --split --note "The login change fixes a Safari regression"
```

GitSloth sends the note to your selected provider for this run, including
revisions. In split mode, the AI is asked to use the note only for relevant
commits. GitSloth does not save the note in settings or append it to the
commit automatically. Keep sensitive information out of command arguments,
which may be recorded in shell history.

### Secret detection and redaction

GitSloth checks the full staged versions of added or changed files locally
before generating messages. This includes changes beyond the AI diff limit.
A likely credential blocks generation and committing, including with `-y`,
`-c`, and `--split`. The warning identifies the file and credential type
without printing the matched value. Remove the secret and stage the corrected
file, or unstage it. With `-a`, files remain staged after a blocked run.

GitSloth masks detected credentials in context such as deleted diff lines
and branch names before sending a prompt. It also checks generated and
edited messages. It never rewrites your files to remove credentials.

Run a local check without AI, a provider key, or a commit.

```bash
gitsloth --check-secrets
```

The check exits with zero on success and a nonzero status on a finding or
scan error. To cover ordinary `git commit` commands, add the following line
to an executable [pre-commit hook](https://git-scm.com/docs/githooks#_pre_commit)
with GitSloth on its PATH. Preserve any existing hook checks.

```sh
gitsloth --check-secrets || exit 1
```

GitSloth does not install hooks or intercept pushes. Local hooks can be
bypassed. The scanner recognizes common API tokens, credential assignments,
private key headers, bearer tokens and credentials in URLs. Pattern matching
can miss secrets or flag harmless examples. The check does not inspect prior
history, unpack archives, or scan inside submodules. If a credential was
already exposed, [revoke or rotate it](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/removing-sensitive-data-from-a-repository).

### Review a message

After generation or selection with `-g`, choose an action. Repeat as needed.

| Key | Action |
| --- | --- |
| `y` | Commit the draft, or copy it with `-c` |
| `e` | Edit locally |
| `r` | Request another suggestion |
| `s` | Shorten the current message |
| `d` | Add detail in the commit body |
| `n` or Enter | Cancel |

On interactive macOS and Linux terminals, `e` opens the full draft in your Git
editor. Save and close to return to review. On Windows, with piped input, or
if the editor fails, enter a replacement subject and keep the existing body.
An empty edit keeps the draft.

Each AI revision sends the checked draft, including manual edits, and change
context to your configured provider. A failed request keeps the previous draft.
Use `-y` to skip review. With multiple alternatives you still select one.

### Smart commit splitting

Run `gitsloth --split` (or `gitsloth -s`) to ask your selected provider to group
staged changes by task. Review the proposed messages, order and files before
approving the whole plan. For example, GitSloth might propose these commits.

```text
Proposed commits (3)
1. feat(login): refresh the login page
   M "src/login.tsx"
   M "tests/login.test.tsx"
2. fix(db): handle null values
   M "src/database.ts"
3. docs: update the setup guide
   M "README.md"
Create the commits shown above? [y] create  [number] revise  [n] cancel
```

Enter a commit number to review its message using only that group's changes.
Press `y` to keep the revision or `n` to discard it and return to the plan.
Approve the full plan with `y` to create the commits.

Each staged file belongs to one commit. Detected renames stay together. For
unrelated edits within one file, use `git add -p` to stage the intended hunks
first. The provider receives staged paths and diff excerpts and may propose
one commit when all changes belong together.

- Press Enter or answer `n` to cancel. With `-a`, GitSloth stages everything
  before planning and leaves those changes staged on cancellation.
- GitSloth checks that every staged change appears exactly once. It uses
  the staged versions, preserving any unstaged edits.
- Commits run in order with normal Git hooks. If a hook rejects a commit,
  earlier commits remain and the remaining changes stay staged. Check
  `git status` and `git log` before retrying.
- Split mode requires approval. It cannot be combined with `-y`, `-c`, or
  `-g` values above one. Plain `gitsloth` still proposes a single message.

---

## Flags

| Flag          | Shorthand | Description                                     |
| ------------- | --------- | ----------------------------------------------- |
| `--note <text>` | `-n` | Give the AI context for this run |
| `--check-secrets` |         | Scan staged changes locally and exit            |
| `--split`     | `-s`      | Review and create separate commits by task      |
| `--generate`  | `-g`      | Number of commit messages to generate           |
| `--all`       | `-a`      | Stage all changes before generating             |
| `--clipboard` | `-c`      | Copy the selected message instead of committing |
| `--yes`       | `-y`      | Skip review after generating or selecting a message     |
| `--version`   | `-v`      | Print gitsloth version                          |

---

## Examples

### Single message (default)

```bash
$ ./target/release/gitsloth
⣾ Generating commit messages...
```

```bash
Proposed message:
 feat: add clipboard support and structured git context

Confirm? (y/n):
```

### Multiple messages

```bash
$ ./target/release/gitsloth -g 3
⣾ Generating commit messages...
```

```bash
Generated messages:
1) feat: add clipboard support
2) feat: improve commit generation prompt context
3) refactor: simplify commit selection flow

Select (0 to abort):
```

---

## Development

```bash
cargo fmt
cargo clippy -- -D warnings
cargo test
```

---

## Emailware

gitsloth is [emailware](mailto:francescosacco.github@gmail.com).
If you find it useful, I would like to hear from you.

---

## License

This project is licensed under the MIT License.

---

> GitHub @saccofrancesco
