//! Password handling for interactive terminals and scripts.

use std::io::IsTerminal;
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
    fn supplied(self) -> ArchiveResult<Option<Password>> {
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

    pub(super) fn for_reading(self) -> ArchiveResult<PasswordSource> {
        let password = self.supplied()?;
        Ok(PasswordSource {
            prompt: password.is_none() && std::io::stdin().is_terminal(),
            password,
            cached: Mutex::new(None),
        })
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

/// A password supplied on the command line, or a terminal prompt when allowed.
#[derive(Debug, Default)]
pub(super) struct PasswordSource {
    password: Option<Password>,
    prompt: bool,
    cached: Mutex<Option<Password>>,
}

impl PasswordProvider for PasswordSource {
    fn request(&self, request: PasswordRequest) -> ArchiveResult<Option<Password>> {
        if let Some(password) = &self.password {
            return Ok(Some(password.clone()));
        }
        if !self.prompt {
            return Ok(None);
        }
        let mut cached = self
            .cached
            .lock()
            .map_err(|_| ArchiveError::Internal("password cache is poisoned".to_owned()))?;
        if request.reason == PasswordReason::Retry {
            cached.take();
        } else if let Some(password) = cached.as_ref() {
            return Ok(Some(password.clone()));
        }
        drop(cached);

        let prompt = format!(
            "password ({:?}, attempt {}): ",
            request.reason, request.attempt
        );
        let password = rpassword::prompt_password(prompt)?;
        let password = (!password.is_empty()).then(|| Password::new(password));
        if let Some(password) = password.as_ref() {
            let mut cached = self
                .cached
                .lock()
                .map_err(|_| ArchiveError::Internal("password cache is poisoned".to_owned()))?;
            *cached = Some(password.clone());
        }
        Ok(password)
    }
}
