# Daymark task CLI

When the user asks to create, find, edit, delete, complete, or reopen a task, use this project's CLI. Do not edit `tasks.json` directly.

Run commands from the project root:

```powershell
cargo run -- task help
cargo run -- task list
cargo run -- task create --title "Arrumar note da Lucimara" --description "..." --at "2026-11-29T15:00:00-03:00" --duration 60 --space personal
cargo run -- task routine --title "Pausa" --date "2026-11-29" --start "08:00" --end "18:00" --interval 10 --days "seg,ter,qua,qui,sex" --duration 10 --space work
cargo run -- task routine --title "Beber água" --start "09:00" --days "seg,ter,qua,qui,sex"
cargo run -- task routines
cargo run -- task delete-routine --id <UUID>
cargo run -- task update --id <UUID> --at "2026-11-29T16:00:00-03:00"
cargo run -- task update --id <UUID> --date none
cargo run -- task complete --id <UUID>
cargo run -- task reopen --id <UUID>
cargo run -- task delete --id <UUID>
```

`list` returns JSON for all tasks, including stable `id` values. Use the ID for edits, completion changes, and deletion. If a title could match multiple tasks, do not guess; ask which task the user means.

`routine` saves a recurring schedule and generates independent tasks for the current date if it matches the selected weekdays, starting no earlier than `--date` (today by default). Omit both `--end` and `--interval` for one occurrence per selected day. On the day of creation, only scheduled times at or after the creation instant are generated. The app generates the current day's tasks on startup and at each date change; it does not generate missed days while closed. Each occurrence has its own ID and a `routine_id`, and can be edited, completed, or deleted separately. `--days` accepts comma-separated seg,ter,qua,qui,sex,sab,dom and defaults to every day. Use `task routines` to list schedules and `task delete-routine --id <UUID>` to remove a schedule and all its linked tasks, including completed tasks. Tasks generated before routine IDs were added cannot be reliably linked retroactively. The duration defaults to 60 minutes.

For relative dates such as “daqui 1h”, resolve the requested time before calling the CLI. Pass `--at` as an ISO 8601 timestamp with its UTC offset. For “horário de Brasília”, use the offset for `America/Sao_Paulo` on that date. The CLI converts the instant to the computer's local time, which is what Daymark displays.

Task fields: `title` (max. 48 characters), `description` (max. 500), `date`, `time`, `duration` in minutes, `space` (`work` or `personal`), and `done` through `complete` or `reopen`.

Create defaults: time `09:00`, duration `60`, space `work`, no date, incomplete. Update accepts only changed fields. Use `--date none` to remove a task date.

When Daymark is open, CLI commands update the running app. If the task editor is open, close it before any CLI mutation; the app rejects mutations to protect unsaved edits. With Daymark closed, the CLI updates the saved task file directly.
