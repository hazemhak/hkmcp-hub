# Notes for coding agents

Read [ARCHITECTURE.md](ARCHITECTURE.md) first. Commands are in [BUILD.md](BUILD.md).

## Rules

- No made-up data, results or claims. A feature that is not finished does not get a button.
- Never commit passwords, keys or tokens. Tests make their own.
- Never publish a repository, release or image without the owner's permission.
- Update [TASKS.md](TASKS.md) and [CHANGELOG.md](CHANGELOG.md) with what you changed and what you really tested.

## Code

- Writes to the database go through `crate::db::write(&pool)`. Reads use the pool directly.
- In API handlers use `ApiError::bad("...")` for a message the person should see. `bail!` becomes a general error 500 and only its cause is logged.
- Never build a shell command. Pass arguments as a list, and check commands with `gateway/config.rs`.
- Outgoing requests use the client from `net/ssrf.rs`, which checks every address after name resolution.
- Values that may hold credentials go through the redaction in `logs.rs` before they are logged.
- Read-only access is the list of tools an administrator confirmed. Never decide it from a description or annotation.
- A new setting needs: the field and its check in `settings.rs`, the form in `web/src/pages`, a line in `CONFIGURATION.md`.
- Never change `0001_init.sql` after a release. Add a new migration.

## Dashboard

- Write text as `t("English text")` and add the Arabic to `web/src/locales/ar.ts`. The build fails when one is missing.
- Use `ms-`, `pe-`, `text-start` and similar, never left or right. Wrap commands, addresses and code in the `ltr` class.
- Look at every change in light and dark, English and Arabic, and at phone width.
