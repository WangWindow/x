//! Password handling for interactive terminals and scripts.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use x_archive::{
    ArchiveError, ArchiveResult, Password, PasswordProvider, PasswordReason, PasswordRequest,
};

#[derive(clap::Args, Debug)]
pub(super) struct PasswordArgs {
    /// Pass a password in plain text (visible in process lists).
    #[arg(
        short = 'p',
        long,
        value_name = "PASSWORD",
        value_parser = |text: &str| nonempty(text.to_owned()),
        conflicts_with = "password_stdin"
    )]
    password: Option<Password>,
    /// Read a password from standard input.
    #[arg(long)]
    password_stdin: bool,
}

impl PasswordArgs {
    pub(super) fn supplied(self) -> ArchiveResult<Option<Password>> {
        if !self.password_stdin {
            return Ok(self.password);
        }
        if std::io::stdin().is_terminal() {
            return nonempty(rpassword::prompt_password("Password: ")?).map(Some);
        }
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        if line.ends_with('\n') {
            line.pop();
            if line.ends_with('\r') {
                line.pop();
            }
        }
        nonempty(line).map(Some)
    }

    pub(super) fn for_creation(self, prompt: bool) -> ArchiveResult<Option<Password>> {
        let supplied = self.supplied()?;
        if supplied.is_some() || !prompt {
            return Ok(supplied);
        }
        if !std::io::stdin().is_terminal() {
            return Err(ArchiveError::invalid_input(
                "use --password-stdin for non-interactive encryption",
            ));
        }
        let password = nonempty(rpassword::prompt_password("Password: ")?)?;
        let confirmation = Password::new(rpassword::prompt_password("Confirm password: ")?);
        if password.as_bytes() != confirmation.as_bytes() {
            return Err(ArchiveError::invalid_input("passwords do not match"));
        }
        Ok(Some(password))
    }
}

fn nonempty(value: String) -> ArchiveResult<Password> {
    if value.is_empty() {
        return Err(ArchiveError::invalid_input("password cannot be empty"));
    }
    Ok(Password::new(value))
}

/// Cache only passwords entered for this particular archive.
#[derive(Debug)]
pub(super) struct PasswordSource {
    path: PathBuf,
    cached: Mutex<Option<Password>>,
}

impl PasswordSource {
    pub(super) fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            cached: Mutex::new(None),
        }
    }
}

impl PasswordProvider for PasswordSource {
    fn request(&self, request: PasswordRequest) -> ArchiveResult<Option<Password>> {
        let mut cached = self
            .cached
            .lock()
            .map_err(|_| ArchiveError::Internal("password cache is poisoned".to_owned()))?;
        if request.reason == PasswordReason::Retry {
            cached.take();
        } else if let Some(password) = cached.as_ref() {
            return Ok(Some(password.clone()));
        }
        // Serialize terminal prompts and batch progress across workers.
        let _terminal = std::io::stderr().lock();
        let prompt = format!(
            "password for {} ({:?}, attempt {}): ",
            crate::display::safe_name(&self.path.to_string_lossy()),
            request.reason,
            request.attempt
        );
        let password = rpassword::prompt_password(prompt)?;
        let password = (!password.is_empty()).then(|| Password::new(password));
        *cached = password.clone();
        Ok(password)
    }
}
