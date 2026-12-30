# Git hooks

Checks run before a commit. Turn them on once per clone with `git config core.hooksPath .githooks`.

- `pre-commit`: refuses unformatted Rust or page code, a workflow file that doesn't parse, a `CHANGELOG.md` that fails `scripts/changelog-check.py`, a source file that fails `scripts/citations-check.py`, and tokenizer tables that fail `scripts/unicode61.py --check`. It checks what's staged, not the working copy.
- `commit-msg`: refuses a commit message containing names kept out of the history.
