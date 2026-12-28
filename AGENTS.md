# Universal Scripting Standards
## Self-Enforcing Agent Protocol

Protocol Version: 2

This document is the project-local operating contract for agents working in this
directory or its subdirectories. Agents must verify the filesystem and dependency state
before making changes, must keep generated caches outside Dropbox, and must use the
project wrapper script for commands that execute project tooling.

---

# 1. Session Initialization

Before implementation work, output this handshake after read-only verification with
`pwd`, `ls`, `git status`, and dependency/config inspection:

```
AGENT_PROTOCOL_HANDSHAKE

Project Root:
Detected Language(s):
Execution Mode: (Script | Project)
Git Repository Present: (Yes/No)
Cache Root: /tmp/{project_dir}
Protocol Version:
Command Wrapper: ./run.sh

Confirmed Policies:
[ ] Top-down planning
[ ] Bottom-up TDD
[ ] Cache isolation
[ ] Verified filesystem state
[ ] Verified dependency state
[ ] Verified run wrapper

STATUS: READY
```

If any field cannot be confirmed, pause and resolve it before implementation.

Do NOT modify upstream packages. Only change project files.

---

# 2. Project Root Enforcement

By default, generated projects are created next to the `project_template` directory.
Projects may also be created in a custom parent directory when the bootstrap is invoked
with an explicit `--parent-dir <path>` option.

Agents must verify the root with filesystem inspection. Never reference files that have
not been confirmed through filesystem inspection.

---

# 3. Execution Mode Detection

Agents must classify the task as Script Mode or Project Mode.

## Script Mode

Use for a single-file utility with minimal dependencies and no reusable modules.

Characteristics:

```
PEP 723 script metadata
uv run script.py
no pyproject.toml required
```

## Project Mode

Use for reusable modules, multiple files, automated tests, or packaging.

Characteristics:

```
pyproject.toml
uv.lock
backend/
src/
tests/
uv dependency management
```

A repository with `pyproject.toml`, `uv.lock`, `backend/`, `src/`, and `tests/` is Project Mode.

---

# 4. Expected Project Structure

Generated projects use this structure:

```
AGENTS.md
DEVELOPMENT.md
.protocol
.envrc
.python-version
pyproject.toml
uv.lock
run.sh
backend/
src/
tests/
scripts/check_tdd.sh
docs/releases/
.github/workflows/
```

Directory purposes:

- `backend/`: Rust Decky backend source and pinned toolchain; the packaged binary is `bin/backend`.
- `main.py`: stock Decky compatibility shim; the native Decky fork starts the binary directly.
- `src/`: TypeScript frontend source.
- `tests/`: automated tests.
- `scripts/`: local enforcement and maintenance scripts.
- `docs/releases/`: authored user-facing release notes; durable technical specifications live in `DEVELOPMENT.md`.
- `.github/workflows/`: CI workflow definitions when present.

`AGENTS.md` is the only generated agent instruction file. Do not create
Gemini-specific instruction or ignore files.

---

# 5. Command and Cache Policy

Python tooling caches and virtual environments live under:

```
/tmp/{project_dir}/
```

Disposable copies, scratch files, and Rust build output live under:

```
/var/tmp/sdh_ludusavi/
```

The virtual environment must be:

```
/tmp/{project_dir}/.venv
```

Run project commands through the wrapper so environment variables are applied:

```
./run.sh <command>
```

Rust build output is the exception to the `/tmp` cache rule. `./run.sh` sets
`CARGO_TARGET_DIR=/var/tmp/sdh_ludusavi/cargo-target` and creates
`/var/tmp/sdh_ludusavi` with mode 0700 if missing. Keep Rust target artifacts out of
Dropbox and the quota-limited `/tmp`.

The wrapper exports:

```
UV_PROJECT_ENVIRONMENT=/tmp/{project_dir}/.venv
XDG_CACHE_HOME=/tmp/{project_dir}/.cache
PYTHONPYCACHEPREFIX=/tmp/{project_dir}/__pycache__
TMPDIR=/var/tmp/sdh_ludusavi
CARGO_TARGET_DIR=/var/tmp/sdh_ludusavi/cargo-target
```

Required tool cache redirections:

```
uv -> /tmp/{project_dir}/.uv_cache
ruff -> /tmp/{project_dir}/.ruff_cache
pytest -> /tmp/{project_dir}/.pytest_cache
coverage -> /tmp/{project_dir}/.coverage
Rust build output -> /var/tmp/sdh_ludusavi/cargo-target
```

No generated caches may exist inside the repository.

---

# 6. Python Environment Policy

Python projects must use `uv`.

Allowed commands:

```
uv init
uv add
uv sync
uv run
```

For existing projects, run them through the wrapper:

```
./run.sh uv sync
./run.sh uv run pytest
```

Do not use `pip install` or `python -m venv` unless explicitly required. If a virtual
environment is unavoidable, it must be created under `/tmp/{project_dir}/.venv`.

---

# 7. Agent Execution Protocol

Mandatory lifecycle:

```
ANALYZE
PLAN
TEST (RED)
IMPLEMENT (GREEN)
REFACTOR
VALIDATE
COMMIT
DOCUMENT
```

Requirements:

- Keep plans in task state or private local orchestration state, not tracked process files.
- Tests must exist before implementation.
- Caches and virtual environments must be redirected to `/tmp/{project_dir}`.
- Commits must follow the Conventional Commits specification.
- Pre-commit hooks must run before commits.

For review-only tasks that do not modify files or execute project tooling, the handshake is not required unless the user explicitly requests protocol verification.

---

# 8. Planning Requirement

Define the plan in task state before implementation. For an orchestration run, edit
the private path returned by `scripts/orchestration/new-plan <slug> <title>` and run
`scripts/orchestration/validate-plan <slug>`. Do not create tracked plan files.

The plan must include:

```
Problem Definition
Architecture Overview
Core Data Structures
Public Interfaces
Dependency Requirements
Testing Strategy
```

---

# 9. Strict TDD Enforcement

Agents must follow Red-Green-Refactor.

## Red

Write a failing test describing desired behavior:

```
tests/test_<feature>.py
```

Verify failure:

```
./run.sh uv run pytest
```

## Green

Implement the minimal code required to pass the test.

## Refactor

Improve structure while maintaining passing tests.

## Enforcement Rule

Strict TDD applies to behavior-changing implementation code. It does not apply to documentation-only changes, formatting-only changes, test refactors, or project metadata changes that do not alter runtime behavior.

If an agent creates implementation code in the current session without a corresponding
failing test created earlier in the same session, that agent's implementation is invalid.
Do not roll back unrelated user work; add missing tests or ask for direction if existing
changes make compliance impossible.

---

# 10. Git Enforcement

If a repository does not exist:

```
git init -b main
```

The bootstrap script may create the initial scaffold commit on `main`. Subsequent work
must occur in feature branches:

```
feat/<feature>
fix/<bug>
refactor/<component>
docs/<topic>
```

Commits must use Conventional Commits:

```
feat(dataset): add validation layer
fix(driver): initialize selenium service
refactor(logging): simplify handler setup
docs(protocol): update agent bootstrap contract
```

## Atomic Commit Policy

Prefer small, atomic commits that each contain one coherent behavior change, fix,
refactor, or documentation update. Small commits run pre-commit checks sooner and make
failures cheaper to diagnose.

Before starting a new unrelated change, commit the passing current change. Do not batch
large unrelated edits into a single commit unless the user explicitly requests it or the
changes cannot be separated safely.

## Mandatory `.gitignore`

If `.gitignore` does not exist, create one including:

```
__pycache__/
**/__pycache__/
*.pyc
.ruff_cache/
.pytest_cache/
.cache/
.venv/
.venv
dist/
build/
coverage.xml
.coverage
*.parquet
/tmp/
```

Generated artifacts must never be committed.

---

# 11. Dependency and API Verification

Never assume dependencies exist. Verify dependencies through:

```
pyproject.toml
uv.lock
```

If API behavior is uncertain:

1. Read project source or installed package source.
2. Read official documentation.
3. Use web search only when local and official source inspection is insufficient.

Speculative code is forbidden.

---

# 12. Quality Control

Before any commit, agents must execute:

```bash
./run.sh bash scripts/quality_gates.sh check
./run.sh bash scripts/check_tdd.sh
```

The quality gate checks Ruff, Rust formatting, Clippy and unit tests, builds the
locked static musl backend, type-checks Python tooling, runs pytest including the
native contract suite, and verifies the frontend. The TDD check requires a
changed Rust unit-test region or contract test alongside production Rust changes.

All checks must pass. The generated pre-commit hook runs both gates.

---

# 13. Documentation Requirements

Every project must include:

```
README.md
DEVELOPMENT.md
docs/
docs/releases/
```

README must contain:

```
project description
installation instructions
usage examples
dependency requirements
```

When creating a new release tag for a GitHub project, increment the `cacheBuster`
parameter in README image URLs so images refresh immediately.

## Release Notes Voice

Release notes in `docs/releases/` are read by plugin users, not by contributors. Write them
for someone who plays games on a Steam Deck and has never seen the source.

- Lead with what changed for the person using the plugin, not with the mechanism.
- Describe symptoms and outcomes in plain language: what they saw before, what they see now,
  how long it takes.
- Keep identifiers out of the prose. No function names, event type names, field names,
  constants, commit hashes, or advisory IDs. If a cause genuinely needs explaining, explain
  it in words a non-programmer follows.
- Numbers are welcome when they are user-visible — seconds waited, versions, counts of
  devices. Internal measurements are not.
- State weakened guarantees and unproven areas plainly rather than omitting them. Honesty
  about limits is part of the voice, not an exception to it.
- Technical detail belongs in `DEVELOPMENT.md` and commit history. Do not
  duplicate it in user-facing release notes.

The published GitHub release body is generated from this file, so a rewrite after publishing
must also update the release on GitHub or the two will disagree.

---

# 14. Release & Packaging Protocol

For local development and testing, the packaging script (`scripts/package_plugin.py`) will automatically append the current git commit hash to the version string to distinguish local builds. This local post-commit packaging behavior must be preserved.

For official releases:
- Agents must NOT publish releases, push tags, or run release dispatch commands unless explicitly instructed by the user. GitHub Actions is the only publisher.
- Never upload mutable public ZIP aliases.
- Always use `./run.sh` for project tooling.

Stable Releases:
- Run `./run.sh uv run python scripts/set_release_version.py X.Y.Z` to update versions in both `package.json` and `plugin.json`.
- Run all quality gate validations, commit the changes with Conventional Commits, tag the release (`vX.Y.Z`), and push the tag.
- GitHub Actions `release.yml` workflow builds, validates, and uploads versioned-only assets: `SDH-Ludusavi-vX.Y.Z.zip`, `SDH-Ludusavi-vX.Y.Z.zip.sha256`, and `SDH-Ludusavi-vX.Y.Z.manifest.json`.

Development Releases:
- Run `./scripts/request_dev_release.sh <base_version> [commit]` to trigger a dev release via workflow dispatch.
- This creates prereleases versioned as `vX.Y.Z-dev.SHORTSHA`.

## GitHub Issue Closing & PR Hygiene

- **Carry `Closes #N` into `dev -> main` PRs:** GitHub only auto-closes issues via `Closes #N` / `Fixes #N` when a PR is merged directly into the repository's default branch (`main`). PRs merged into `dev` do **not** auto-close issues. Before opening a `dev -> main` release PR, collect every issue closed by PRs merged into `dev` since `main` and include explicit `Closes #N` lines in the `dev -> main` PR description.
- **Verify issue closure after merging to `main`:** Immediately after merging a `dev -> main` PR, run `gh issue list --state open` and confirm every issue shipped in that release actually closed; manually close any stragglers with `--reason completed` and a link to the release/PR.
- **Preserve fork PRs:** Never close an external contributor's fork PR unless explicitly requested; GitHub cannot reopen a closed cross-repo PR if the contributor's fork is detached or deleted.

---

# 15. Progress Reporting

Report concise progress, decisions, and verification in chat. Do not create or commit
process plans, review files, conversation exports, session logs, or verification reports.
Keep active plans, findings, and recovery data in private local orchestration state.
Preserve maintained product documentation, fixtures, and unique research.

---

# 16. Definition of Done

A modifying task is complete only if:

```
[ ] ruff check passed
[ ] ruff format applied
[ ] ty check passed
[ ] tests pass via ./run.sh uv run pytest
[ ] README updated when behavior or usage changed
[ ] dependencies documented when dependencies changed
[ ] Python caches and environments redirected to /tmp; scratch and Rust output to /var/tmp/sdh_ludusavi
[ ] progress and verification reported in chat
```

---

# 17. Failure Recovery Protocol

If execution fails:

1. Capture the error output.
2. Identify the failing component.
3. Write or update a reproduction test.
4. Fix the root cause.
5. Re-run the validation suite.

Blind retries are forbidden.

---

# 18. User Work Protection

Agents must preserve unrelated user work.

Before modifying files, inspect `git status --short`.

If uncommitted changes exist:

- treat them as user-owned unless created during the current session
- do not overwrite, stage, commit, revert, or format unrelated files
- avoid broad formatting commands if they would touch unrelated modified files
- prefer targeted formatting on files changed in the current session
- report any overlap before proceeding

---

# 19. Required Confirmation

After reviewing this file, confirm:

- Python caches and environments are under `/tmp/{project_dir}`; scratch and Rust output are under `/var/tmp/sdh_ludusavi`.
- The shell wrapper to run before project commands is `./run.sh`.
- `ty` is the official type checker.
