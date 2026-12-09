mod cli;
mod config;
mod discord_events;
mod discord_todos;
mod ics;
mod model;
mod recurrence;

use anyhow::{bail, Context as _};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "--help".to_string());
    if let Err(error) = cli::run(&command, &args.collect::<Vec<_>>()).await {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}

async fn resolve_guild(api: &discord_events::DiscordApi) -> anyhow::Result<u64> {
    if let Some(guild_id) = config::PREFERRED_GUILD_ID {
        return Ok(guild_id);
    }

    let guilds = api
        .list_guilds()
        .await
        .context("failed to list the bot's servers")?;

    match guilds.as_slice() {
        [guild] => guild
            .id
            .parse::<u64>()
            .context("Discord returned an invalid guild ID"),
        [] => bail!("the bot is not in any server; invite it first"),
        _ => {
            let list = guilds
                .iter()
                .map(|guild| format!("{} ({})", guild.name, guild.id))
                .collect::<Vec<_>>()
                .join(", ");
            bail!(
                "the bot is in multiple servers ({list}); set PREFERRED_GUILD_ID in src/config.rs"
            )
        }
    }
}
