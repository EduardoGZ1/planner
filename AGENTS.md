# Daymark task CLI

When the user asks to create, find, edit, delete, complete, or reopen a task, use this project's CLI. Do not edit `tasks.json` directly.

Run commands from the project root:

```powershell
cargo run -- task help
cargo run -- task list
cargo run -- task create --title "Arrumar note da Lucimara" --description "..." --at "2026-11-29T15:00:00-03:00" --duration 60 --space personal
cargo run -- task update --id <UUID> --at "2026-11-29T16:00:00-03:00"
cargo run -- task update --id <UUID> --date none
cargo run -- task complete --id <UUID>
cargo run -- task reopen --id <UUID>
cargo run -- task delete --id <UUID>
```

`list` returns JSON for all tasks, including stable `id` values. Use the ID for edits, completion changes, and deletion. If a title could match multiple tasks, do not guess; ask which task the user means.

For relative dates such as “daqui 1h”, resolve the requested time before calling the CLI. Pass `--at` as an ISO 8601 timestamp with its UTC offset. For “horário de Brasília”, use the offset for `America/Sao_Paulo` on that date. The CLI converts the instant to the computer's local time, which is what Daymark displays.

Task fields: `title` (max. 48 characters), `description` (max. 500), `date`, `time`, `duration` in minutes, `space` (`work` or `personal`), and `done` through `complete` or `reopen`.

Create defaults: time `09:00`, duration `60`, space `work`, no date, incomplete. Update accepts only changed fields. Use `--date none` to remove a task date.

When Daymark is open, CLI commands update the running app. If the task editor is open, close it before any CLI mutation; the app rejects mutations to protect unsaved edits. With Daymark closed, the CLI updates the saved task file directly.
