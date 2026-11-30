//! Windows per-user startup registration.
//!
//! Call `register()` after the user enables startup in settings, and `unregister()`
//! when they disable it. This module does not change startup state by itself.

#[cfg(windows)]
mod platform {
    use std::{env, error::Error, io};
    use winreg::{RegKey, enums::*};

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "Daymark";

    type StartupResult<T> = Result<T, Box<dyn Error>>;

    fn command() -> StartupResult<String> {
        let exe = env::current_exe()?;
        let path = exe.to_string_lossy();
        let value = format!("\"{path}\" --tray");
        // Microsoft documents a 260-character maximum for Run value commands.
        if value.encode_utf16().count() >= 260 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "startup command exceeds Windows Run key limit",
            )
            .into());
        }
        Ok(value)
    }

    /// Add Daymark to the current user's Windows logon startup entries.
    pub fn register() -> StartupResult<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu.create_subkey(RUN_KEY)?;
        key.set_value(VALUE_NAME, &command()?)?;
        Ok(())
    }

    /// Remove Daymark from the current user's Windows logon startup entries.
    pub fn unregister() -> StartupResult<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let key = hkcu.open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)?;
        match key.delete_value(VALUE_NAME) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Return whether the current user's startup entry points to this executable.
    pub fn is_registered() -> StartupResult<bool> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let key = match hkcu.open_subkey_with_flags(RUN_KEY, KEY_READ) {
            Ok(key) => key,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let saved: String = match key.get_value(VALUE_NAME) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        Ok(saved.eq_ignore_ascii_case(&command()?))
    }
}

#[cfg(windows)]
pub use platform::{is_registered, register, unregister};

#[cfg(not(windows))]
mod platform {
    use std::{error::Error, io};

    type StartupResult<T> = Result<T, Box<dyn Error>>;

    fn unsupported<T>() -> StartupResult<T> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Windows startup is only available on Windows",
        )
        .into())
    }

    pub fn register() -> StartupResult<()> {
        unsupported()
    }
    pub fn unregister() -> StartupResult<()> {
        unsupported()
    }
    pub fn is_registered() -> StartupResult<bool> {
        unsupported()
    }
}

#[cfg(not(windows))]
pub use platform::{is_registered, register, unregister};

/// Return true when Windows startup launched the app in the system tray.
///
/// `register()` stores this argument in the current user's Run entry.
pub fn starts_in_tray() -> bool {
    std::env::args_os().any(|arg| arg == "--tray")
}
