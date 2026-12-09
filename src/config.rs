use anyhow::{anyhow, Result};
use chrono_tz::Tz;
use std::path::PathBuf;
use std::str::FromStr;

/// The guild where `/event` is registered. When `None`, the bot auto-detects it
/// if it is a member of exactly one guild.
pub const PREFERRED_GUILD_ID: Option<u64> = None;

/// When set, only this Discord user can run `/event`.
/// `None` means anyone in the servers the bot is in.
pub const ALLOWED_USER_ID: Option<u64> = None;

/// Timezone used for all-day and floating (timezone-less) ICS values.
pub const DEFAULT_TIMEZONE: &str = "Europe/Zurich";

#[derive(Clone, Debug)]
pub struct Config {
    pub discord_token: String,
    pub default_timezone: Tz,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        load_dotenv_files();

        let discord_token = std::env::var("DISCORD_TOKEN")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                anyhow!("DISCORD_TOKEN is missing; put it in ~/.config/todobot/.env or .env")
            })?;

        let default_timezone = Tz::from_str(DEFAULT_TIMEZONE)
            .map_err(|_| anyhow!("DEFAULT_TIMEZONE is invalid: {DEFAULT_TIMEZONE}"))?;

        Ok(Self {
            discord_token,
            default_timezone,
        })
    }
}

fn load_dotenv_files() {
    if std::env::var("DISCORD_TOKEN")
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
    {
        return;
    }

    let _ = dotenvy::dotenv();
    if std::env::var("DISCORD_TOKEN")
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
    {
        return;
    }

    for path in candidate_env_paths() {
        if path.is_file()
            && dotenvy::from_path(&path).is_ok()
            && std::env::var("DISCORD_TOKEN")
                .ok()
                .is_some_and(|v| !v.trim().is_empty())
        {
            return;
        }
    }
}

fn candidate_env_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            paths.push(PathBuf::from(trimmed).join("todobot").join(".env"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            paths.push(
                PathBuf::from(trimmed)
                    .join(".config")
                    .join("todobot")
                    .join(".env"),
            );
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join(".env"));
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_timezone_is_valid() {
        assert!(Tz::from_str(DEFAULT_TIMEZONE).is_ok());
    }
}
