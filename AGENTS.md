# AGENTS.md

Guidance for coding agents working on **spool**. Keep changes scoped and preserve unrelated worktree edits.

## Project

- Rust 2024 HTTP file upload/download service using Tako, Compio, SQLite, and local disk storage.
- Workspace crates: `spool-core` (database interface), `spool-sqlite` (SQLite implementation and migrations), `complite` (pool/config support), and `tempiofile` (temporary-file support).
- `src/download/` handles `POST /upload`; `src/serve/` handles `GET /{file_hash}`. Keep these established names.
- Runtime settings are in `spool.toml`; setup guidance is in `docs/getting-started.md`.
- PostgreSQL is planned/stubbed. Do not partially wire it or assume SQLite-only internals at shared API boundaries.

## Core behavior and invariants

- Uploads stream multipart file bytes to a temporary file in the configured storage directory while enforcing the size limit and computing SHA-256. Final blob names are the lowercase content hash.
- Preserve atomic storage: incomplete or oversized uploads must not leave a blob or metadata row. Identical content must not overwrite existing blob data or metadata.
- The first multipart field must be named `file`. Preserve MIME detection precedence and existing response behavior unless the task asks to change them.
- Validate a requested hash as exactly 64 ASCII hex characters before using it in a filesystem path.
- Keep downloads optimized: validate, fetch metadata, open/stream the file, and support current range and conditional request behavior. Do not add write-side work to the serve path.
- Never expose internal error details to clients. Use `ErrorStatus` public and log messages appropriately.
- No request-path panics: avoid `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!`, and `unreachable!` outside tests.
- If implementing deletion, remove the file before its DB row and preserve the row if filesystem deletion fails.

## Database and filesystem

- Keep database operations behind the `spool-core` API and backend implementation crates; keep handler DB access thin.
- Add migrations under `crates/spool-sqlite/migrations/`; never edit an applied migration. New versions must sort after `20261209_init_schema.sql`.
- Tests must use isolated temporary storage and in-memory SQLite with real migrations. Never touch the configured runtime storage path in tests.

## Code style

- Follow nearby code, chain simple method calls, and keep handlers thin.
- Use `tracing` instead of `println!` or `dbg!`. Comments should explain why, not what.
- Clippy pedantic and panic-related lints are enabled.
- Do not add dependencies without explaining why.

## Validation

Before reporting completion, run the relevant checks. For broad changes, use:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test
```

Do not claim checks passed unless they were run.

## Working agreements

- Keep edits limited to the requested scope; do not reformat unrelated files.
- If instructions conflict with a core invariant or the requested scope is unclear, report the conflict and ask before making dependent changes.
- Mention unrelated bugs you notice without silently fixing them.
- Do not commit unless asked. If asked to commit, include a `Co-authored-by` trailer naming the agent/model you are and use your vendor's email address (e.g., `codex@openai.com`, `noreply@anthropic.com`); include any relevant issue number.
