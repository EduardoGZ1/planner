use std::{
    env, fs,
    fs::OpenOptions,
    io::{self, Write},
    path::PathBuf,
};

use serde::{Deserialize, Serialize};

use crate::Task;

const FORMAT_VERSION: u32 = 2;

#[derive(Serialize, Deserialize)]
struct TaskFile {
    version: u32,
    tasks: Vec<Task>,
}

pub(crate) enum LoadResult {
    Loaded(Vec<Task>),
    Missing,
    Failed(String),
}

fn data_file() -> io::Result<PathBuf> {
    #[cfg(windows)]
    let root = env::var_os("LOCALAPPDATA").map(PathBuf::from);

    #[cfg(not(windows))]
    let root = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));

    root.map(|root| root.join("Daymark").join("tasks.json"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "local data directory unavailable"))
}

pub(crate) fn load_tasks() -> LoadResult {
    let path = match data_file() {
        Ok(path) => path,
        Err(error) => return LoadResult::Failed(error.to_string()),
    };
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return LoadResult::Missing,
        Err(error) => return LoadResult::Failed(error.to_string()),
    };
    let document: TaskFile = match serde_json::from_str(&contents) {
        Ok(document) => document,
        Err(error) => return LoadResult::Failed(format!("invalid task file: {error}")),
    };
    if document.version != 1 && document.version != FORMAT_VERSION {
        return LoadResult::Failed(format!(
            "unsupported task file version {}",
            document.version
        ));
    }
    if document.version == 1 {
        let backup = data_file()
            .ok()
            .map(|path| path.with_extension("json.v1.bak"));
        if let Some(backup) = backup {
            if !backup.exists() {
                if let Ok(source) = data_file() {
                    if let Err(error) = fs::copy(&source, &backup) {
                        return LoadResult::Failed(format!(
                            "could not back up version 1 task file: {error}"
                        ));
                    }
                }
            }
        }
        if let Err(error) = save_tasks(&document.tasks) {
            return LoadResult::Failed(format!("could not migrate task file: {error}"));
        }
    }
    LoadResult::Loaded(document.tasks)
}

pub(crate) fn save_tasks(tasks: &[Task]) -> io::Result<()> {
    let path = data_file()?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid task file path"))?;
    fs::create_dir_all(parent)?;
    let contents = serde_json::to_vec_pretty(&TaskFile {
        version: FORMAT_VERSION,
        tasks: tasks.to_vec(),
    })
    .map_err(io::Error::other)?;

    let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&temporary)?;
    file.write_all(&contents)?;
    file.sync_all()?;
    drop(file);

    if let Err(error) = fs::rename(&temporary, &path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}
