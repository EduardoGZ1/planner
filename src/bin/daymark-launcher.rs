#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::Command;

fn main() {
    let Ok(launcher) = std::env::current_exe() else {
        return;
    };
    let Some(directory) = launcher.parent() else {
        return;
    };
    let executable = directory.join(if cfg!(windows) {
        "daymark.exe"
    } else {
        "daymark"
    });
    let mut command = Command::new(executable);
    if let Some(project) = directory.parent().and_then(|target| target.parent()) {
        command.current_dir(project);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = command.spawn();
}
