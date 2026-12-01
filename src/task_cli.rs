use chrono::{DateTime, Datelike, FixedOffset, Local, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    MAX_TASK_DESCRIPTION_CHARS, MAX_TASK_TITLE_CHARS, Space, Task, persistence, task_input,
};

const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum Command {
    ShowMain,
    List,
    ListRoutines,
    Create {
        title: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        date: Option<String>,
        #[serde(default = "default_time")]
        time: String,
        #[serde(default = "default_duration")]
        duration: u16,
        #[serde(default)]
        space: Space,
        #[serde(default)]
        at: Option<String>,
    },
    CreateRoutine {
        title: String,
        description: String,
        date: Option<String>,
        start: String,
        end: String,
        interval: u16,
        weekdays: Vec<u32>,
        duration: u16,
        space: Space,
    },
    Update {
        id: Uuid,
        title: Option<String>,
        description: Option<String>,
        date: Option<String>,
        #[serde(default)]
        clear_date: bool,
        time: Option<String>,
        duration: Option<u16>,
        space: Option<Space>,
        at: Option<String>,
    },
    Delete {
        id: Uuid,
    },
    DeleteRoutine {
        id: Uuid,
    },
    SetDone {
        id: Uuid,
        done: bool,
    },
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Response {
    pub(crate) ok: bool,
    pub(crate) result: Option<serde_json::Value>,
    pub(crate) error: Option<String>,
}

pub(crate) struct Pending {
    pub(crate) command: Command,
    pub(crate) reply: std::sync::mpsc::SyncSender<Response>,
}

impl Response {
    fn error(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            result: None,
            error: Some(error.into()),
        }
    }
}

fn default_time() -> String {
    "09:00".into()
}
fn default_duration() -> u16 {
    60
}

fn apply(tasks: &mut Vec<Task>, command: Command) -> Result<serde_json::Value, String> {
    match command {
        Command::ShowMain => Err("O aplicativo não está aberto".into()),
        Command::List => serde_json::to_value(
            tasks
                .iter()
                .filter(|task| task.routine.is_none())
                .collect::<Vec<_>>(),
        )
        .map_err(|e| e.to_string()),
        Command::ListRoutines => serde_json::to_value(
            tasks
                .iter()
                .filter(|task| task.routine.is_some())
                .collect::<Vec<_>>(),
        )
        .map_err(|e| e.to_string()),
        Command::CreateRoutine {
            title,
            description,
            date,
            start,
            end,
            interval,
            weekdays,
            duration,
            space,
        } => {
            let title = validate_title(title)?;
            let description = validate_description(description)?;
            let date = date
                .as_deref()
                .map(parse_date)
                .transpose()?
                .unwrap_or_else(|| Local::now().date_naive());
            let start = task_input::normalize_time(&start)?;
            let end = task_input::normalize_time(&end)?;
            validate_duration(interval)?;
            validate_duration(duration)?;
            let start_minutes = crate::time_minutes(&start);
            let end_minutes = crate::time_minutes(&end);
            if end_minutes < start_minutes {
                return Err("O horário final deve ser igual ou posterior ao inicial".into());
            }
            if weekdays.is_empty() || weekdays.iter().any(|day| *day > 6) {
                return Err("Selecione ao menos um dia da semana válido".into());
            }
            let routine = Task {
                id: Uuid::new_v4(),
                title,
                description,
                date: Some(date),
                time: start,
                duration,
                space,
                done: false,
                routine_id: None,
                routine: Some(crate::Routine {
                    end,
                    interval,
                    weekdays,
                    last_generated: None,
                }),
            };
            let result = routine.clone();
            let now = Local::now().naive_local();
            tasks.push(routine);
            generate_routines(tasks, now.date(), Some((result.id, now)));
            sort_tasks(tasks);
            serde_json::to_value(result).map_err(|e| e.to_string())
        }
        Command::Create {
            title,
            description,
            date,
            time,
            duration,
            space,
            at,
        } => {
            let (date, time) = resolve_datetime(date, time, at)?;
            let task = Task {
                id: Uuid::new_v4(),
                title: validate_title(title)?,
                description: validate_description(description)?,
                date,
                time,
                duration: validate_duration(duration)?,
                space,
                done: false,
                routine: None,
                routine_id: None,
            };
            tasks.push(task.clone());
            sort_tasks(tasks);
            serde_json::to_value(task).map_err(|e| e.to_string())
        }
        Command::Update {
            id,
            title,
            description,
            date,
            clear_date,
            time,
            duration,
            space,
            at,
        } => {
            let index = find_task(tasks, id)?;
            let (at_date, at_time) = match at {
                Some(at) => {
                    let (d, t) = resolve_datetime(None, String::new(), Some(at))?;
                    (d, Some(t))
                }
                None => (None, None),
            };
            let task = &mut tasks[index];
            if let Some(title) = title {
                task.title = validate_title(title)?;
            }
            if let Some(description) = description {
                task.description = validate_description(description)?;
            }
            if clear_date {
                task.date = None;
            }
            if let Some(date) = date {
                task.date = Some(parse_date(&date)?);
            }
            if let Some(date) = at_date {
                task.date = Some(date);
            }
            if let Some(time) = time {
                task.time = task_input::normalize_time(&time)?;
            }
            if let Some(time) = at_time {
                task.time = time;
            }
            if let Some(duration) = duration {
                task.duration = validate_duration(duration)?;
            }
            if let Some(space) = space {
                task.space = space;
            }
            let updated = task.clone();
            sort_tasks(tasks);
            serde_json::to_value(updated).map_err(|e| e.to_string())
        }
        Command::Delete { id } => {
            let index = find_task(tasks, id)?;
            if tasks[index].routine.is_some() {
                return Err(
                    "Use task delete-routine para excluir uma rotina e suas tarefas".into(),
                );
            }
            let deleted = tasks.remove(index);
            serde_json::to_value(deleted).map_err(|e| e.to_string())
        }
        Command::DeleteRoutine { id } => {
            let index = find_task(tasks, id)?;
            if tasks[index].routine.is_none() {
                return Err("O ID informado não é de uma rotina".into());
            }
            let removed = tasks
                .iter()
                .filter(|task| task.routine_id == Some(id))
                .count();
            tasks.retain(|task| task.id != id && task.routine_id != Some(id));
            Ok(serde_json::json!({"routine_id": id, "deleted_tasks": removed}))
        }
        Command::SetDone { id, done } => {
            let index = find_task(tasks, id)?;
            tasks[index].done = done;
            serde_json::to_value(&tasks[index]).map_err(|e| e.to_string())
        }
    }
}

pub(crate) fn generate_routines(
    tasks: &mut Vec<Task>,
    today: NaiveDate,
    creation_cutoff: Option<(Uuid, NaiveDateTime)>,
) -> bool {
    let mut generated = Vec::new();
    let mut changed = false;
    for task in tasks.iter_mut() {
        let Some(routine) = task.routine.as_mut() else {
            continue;
        };
        if task.date.is_some_and(|start| today < start)
            || routine.last_generated.is_some_and(|last| last >= today)
        {
            continue;
        }
        routine.last_generated = Some(today);
        changed = true;
        if !routine
            .weekdays
            .contains(&today.weekday().num_days_from_monday())
        {
            continue;
        }
        let start = crate::time_minutes(&task.time);
        let end = crate::time_minutes(&routine.end);
        if routine.interval == 0 || end < start {
            continue;
        }
        for minute in (start..=end).step_by(usize::from(routine.interval)) {
            if creation_cutoff.is_some_and(|(id, cutoff)| {
                id == task.id
                    && today
                        .and_hms_opt(minute / 60, minute % 60, 0)
                        .is_some_and(|scheduled| scheduled < cutoff)
            }) {
                continue;
            }
            generated.push(Task {
                id: Uuid::new_v4(),
                title: task.title.clone(),
                description: task.description.clone(),
                date: Some(today),
                time: format!("{:02}:{:02}", minute / 60, minute % 60),
                duration: task.duration,
                space: task.space,
                done: false,
                routine: None,
                routine_id: Some(task.id),
            });
        }
    }
    tasks.extend(generated);
    if changed {
        sort_tasks(tasks);
    }
    changed
}

fn find_task(tasks: &[Task], id: Uuid) -> Result<usize, String> {
    tasks
        .iter()
        .position(|task| task.id == id)
        .ok_or_else(|| format!("Tarefa não encontrada: {id}"))
}

pub(crate) fn validate_title(title: String) -> Result<String, String> {
    let title = title.trim().to_string();
    if title.is_empty() {
        return Err("Informe um título".into());
    }
    if title.chars().count() > MAX_TASK_TITLE_CHARS {
        return Err(format!(
            "Título pode ter no máximo {MAX_TASK_TITLE_CHARS} caracteres"
        ));
    }
    Ok(title)
}

pub(crate) fn validate_description(description: String) -> Result<String, String> {
    let description = description.trim().to_string();
    if description.chars().count() > MAX_TASK_DESCRIPTION_CHARS {
        return Err(format!(
            "Descrição pode ter no máximo {MAX_TASK_DESCRIPTION_CHARS} caracteres"
        ));
    }
    Ok(description)
}

pub(crate) fn validate_duration(duration: u16) -> Result<u16, String> {
    if duration == 0 {
        return Err("Duração deve ser maior que zero".into());
    }
    Ok(duration)
}

fn parse_date(value: &str) -> Result<NaiveDate, String> {
    task_input::parse_date(value, Local::now().date_naive())
}

fn resolve_datetime(
    date: Option<String>,
    time: String,
    at: Option<String>,
) -> Result<(Option<NaiveDate>, String), String> {
    if let Some(at) = at {
        let instant = DateTime::<FixedOffset>::parse_from_rfc3339(&at).map_err(|_| {
            "--at deve usar ISO 8601 com fuso, por exemplo 2026-11-29T15:00:00-03:00".to_string()
        })?;
        let local = instant.with_timezone(&Local);
        return Ok((Some(local.date_naive()), local.format("%H:%M").to_string()));
    }
    let time = task_input::normalize_time(&time)?;
    Ok((date.as_deref().map(parse_date).transpose()?, time))
}

fn sort_tasks(tasks: &mut [Task]) {
    tasks.sort_by(|a, b| a.date.cmp(&b.date).then(a.time.cmp(&b.time)));
}

pub(crate) fn handle(tasks: &mut Vec<Task>, command: Command) -> Response {
    let mut candidate = tasks.clone();
    match apply(&mut candidate, command) {
        Ok(result) => {
            *tasks = candidate;
            Response {
                ok: true,
                result: Some(result),
                error: None,
            }
        }
        Err(error) => Response::error(error),
    }
}

pub(crate) fn run_cli(args: &[String]) -> i32 {
    if (args.len() == 1 && args[0] == "--help")
        || (args.len() == 2 && args[0] == "task" && matches!(args[1].as_str(), "--help" | "help"))
    {
        print_help();
        return 0;
    }
    match parse_args(args) {
        Ok(command) => {
            #[cfg(windows)]
            let response = match crate::task_ipc::send(&command) {
                Ok(response) => response,
                Err(error) if crate::task_ipc::app_running() => Response::error(format!(
                    "App está aberto, mas o canal CLI não respondeu: {error}"
                )),
                Err(_) => run_local(command),
            };
            #[cfg(not(windows))]
            let response = run_local(command);
            match serde_json::to_string_pretty(&response) {
                Ok(json) => println!("{json}"),
                Err(error) => {
                    eprintln!("Falha ao formatar resposta: {error}");
                    return 1;
                }
            }
            if response.ok { 0 } else { 1 }
        }
        Err(error) => {
            eprintln!(
                "{error}\n\nUso: daymark task <list|create|routine|routines|delete-routine|update|delete|complete|reopen> [opções]"
            );
            2
        }
    }
}

fn print_help() {
    println!(
        r#"Daymark task CLI
Usage: daymark task <list|create|routine|routines|delete-routine|update|delete|complete|reopen> [options]

list
  Outputs every task as JSON, including its stable id.
create --title TEXT [--description TEXT] [--date YYYY-MM-DD] [--time HH:MM]
       [--at RFC3339] [--duration MINUTES] [--space work|personal]
routine --title TEXT --start HH:MM [--end HH:MM --interval MINUTES]
        [--days mon,tue,wed,thu,fri,sat,sun] [--date YYYY-MM-DD] [--description TEXT] [--duration MINUTES] [--space work|personal]
routines
delete-routine --id UUID
update --id UUID [--title TEXT] [--description TEXT] [--date YYYY-MM-DD|none]
       [--time HH:MM] [--at RFC3339] [--duration MINUTES] [--space work|personal]
delete --id UUID
complete --id UUID
reopen --id UUID

--at accepts an ISO 8601 timestamp with offset; app converts it to system local time.
Example: daymark task create --title "Arrumar note da Lucimara" --at 2026-11-29T15:00:00-03:00 --duration 60 --space personal"#
    );
}

fn run_local(command: Command) -> Response {
    let mut tasks = match persistence::load_tasks() {
        persistence::LoadResult::Loaded(tasks) => tasks,
        persistence::LoadResult::Missing => Vec::new(),
        persistence::LoadResult::Failed(error) => return Response::error(error),
    };
    let is_read_only = matches!(&command, Command::List | Command::ListRoutines);
    let response = handle(&mut tasks, command);
    if response.ok && !is_read_only {
        if let Err(error) = persistence::save_tasks(&tasks) {
            return Response::error(format!("Não foi possível salvar tarefas: {error}"));
        }
    }
    response
}

fn parse_args(args: &[String]) -> Result<Command, String> {
    if args.first().map(String::as_str) != Some("task") {
        return Err("Comando esperado: task".into());
    }
    let verb = args.get(1).map(String::as_str).ok_or("Informe uma ação")?;
    let mut values = std::collections::HashMap::<String, String>::new();
    let mut i = 2;
    while i < args.len() {
        let key = args[i]
            .strip_prefix("--")
            .ok_or_else(|| format!("Opção inválida: {}", args[i]))?
            .to_string();
        if i + 1 >= args.len() || args[i + 1].starts_with("--") {
            return Err(format!("Informe valor para --{key}"));
        }
        values.insert(key, args[i + 1].clone());
        i += 2;
    }
    let take = |name: &str| values.get(name).cloned();
    let id = || {
        take("id")
            .ok_or("Informe --id")?
            .parse::<Uuid>()
            .map_err(|_| "ID inválido".to_string())
    };
    match verb {
        "list" => {
            reject_unknown(&values, &[])?;
            Ok(Command::List)
        }
        "routines" => {
            reject_unknown(&values, &[])?;
            Ok(Command::ListRoutines)
        }
        "create" => {
            reject_unknown(
                &values,
                &[
                    "title",
                    "description",
                    "date",
                    "time",
                    "duration",
                    "space",
                    "at",
                ],
            )?;
            Ok(Command::Create {
                title: take("title").ok_or("Informe --title")?,
                description: take("description").unwrap_or_default(),
                date: take("date"),
                time: take("time").unwrap_or_else(default_time),
                duration: take("duration")
                    .map(|v| v.parse().map_err(|_| "Duração inválida".to_string()))
                    .transpose()?
                    .unwrap_or_else(default_duration),
                space: parse_space(take("space").as_deref().unwrap_or("work"))?,
                at: take("at"),
            })
        }
        "routine" => {
            reject_unknown(
                &values,
                &[
                    "title",
                    "description",
                    "date",
                    "start",
                    "end",
                    "interval",
                    "days",
                    "duration",
                    "space",
                ],
            )?;
            let start = take("start").ok_or("Informe --start")?;
            let (end, interval) = match (take("end"), take("interval")) {
                (None, None) => (start.clone(), 1),
                (Some(end), Some(interval)) => {
                    (end, interval.parse().map_err(|_| "Intervalo inválido")?)
                }
                _ => {
                    return Err(
                        "Informe --end e --interval juntos, ou omita ambos para uma vez ao dia"
                            .into(),
                    );
                }
            };
            Ok(Command::CreateRoutine {
                title: take("title").ok_or("Informe --title")?,
                description: take("description").unwrap_or_default(),
                date: take("date"),
                start,
                end,
                interval,
                weekdays: parse_weekdays(
                    &take("days").unwrap_or_else(|| "mon,tue,wed,thu,fri,sat,sun".into()),
                )?,
                duration: take("duration")
                    .map(|v| v.parse().map_err(|_| "Duração inválida".to_string()))
                    .transpose()?
                    .unwrap_or_else(default_duration),
                space: parse_space(take("space").as_deref().unwrap_or("work"))?,
            })
        }
        "update" => {
            reject_unknown(
                &values,
                &[
                    "id",
                    "title",
                    "description",
                    "date",
                    "time",
                    "duration",
                    "space",
                    "at",
                ],
            )?;
            Ok(Command::Update {
                id: id()?,
                title: take("title"),
                description: take("description"),
                clear_date: take("date").as_deref() == Some("none"),
                date: take("date").filter(|v| v != "none"),
                time: take("time"),
                duration: take("duration")
                    .map(|v| v.parse().map_err(|_| "Duração inválida".to_string()))
                    .transpose()?,
                space: take("space").map(|v| parse_space(&v)).transpose()?,
                at: take("at"),
            })
        }
        "delete" | "delete-routine" | "complete" | "reopen" => {
            reject_unknown(&values, &["id"])?;
            let id = id()?;
            match verb {
                "delete" => Ok(Command::Delete { id }),
                "delete-routine" => Ok(Command::DeleteRoutine { id }),
                "complete" => Ok(Command::SetDone { id, done: true }),
                _ => Ok(Command::SetDone { id, done: false }),
            }
        }
        _ => Err(format!("Ação desconhecida: {verb}")),
    }
}

fn parse_weekdays(value: &str) -> Result<Vec<u32>, String> {
    let mut days = Vec::new();
    for day in value.split(',') {
        let day = match day.trim().to_lowercase().as_str() {
            "mon" | "seg" => 0,
            "tue" | "ter" => 1,
            "wed" | "qua" => 2,
            "thu" | "qui" => 3,
            "fri" | "sex" => 4,
            "sat" | "sab" => 5,
            "sun" | "dom" => 6,
            _ => return Err("Dias inválidos: use mon,tue,wed,thu,fri,sat,sun".into()),
        };
        if !days.contains(&day) {
            days.push(day);
        }
    }
    Ok(days)
}

fn reject_unknown(
    values: &std::collections::HashMap<String, String>,
    allowed: &[&str],
) -> Result<(), String> {
    if let Some(name) = values.keys().find(|name| !allowed.contains(&name.as_str())) {
        Err(format!("Opção desconhecida: --{name}"))
    } else {
        Ok(())
    }
}

fn parse_space(value: &str) -> Result<Space, String> {
    match value.to_lowercase().as_str() {
        "work" | "trabalho" => Ok(Space::Work),
        "personal" | "pessoal" => Ok(Space::Personal),
        _ => Err("--space deve ser work ou personal".into()),
    }
}

pub(crate) fn max_message_bytes() -> usize {
    MAX_MESSAGE_BYTES
}
