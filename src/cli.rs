use std::collections::{HashMap, HashSet};

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc};
use chrono_tz::Tz;
use serde::Serialize;

use crate::config::Config;
use crate::discord_events::{event_url, DiscordApi};
use crate::discord_todos::{
    channel_url, merge_default_tags, normalize_label, resolve_category, resolve_channel,
    resolve_forum, resolve_tag, ConfigureForumPayload, DefaultReactionEmoji, DiscordMessage,
    ForumTag, GuildChannel, ModifyThreadPayload, CHANNEL_TYPE_CATEGORY, DEFAULT_FORUM_GUIDELINES,
    DEFAULT_FORUM_REACTION, MAX_APPLIED_TAGS,
};
use crate::ics::{parse_calendar, ParseOptions};
use crate::model::{EventDraft, ScheduledEvent};

const USAGE: &str = concat!(
    "TodoBot — Discord forum todos, channel notes, and calendar events\n",
    "GitHub: ",
    env!("CARGO_PKG_REPOSITORY"),
    "\n\n",
    "USAGE:\n",
    "  todobot channels [--json]                      List channels and forums in the server\n",
    "  todobot channel delete <CHANNEL>               Delete a text or forum channel\n",
    "  todobot forums [--json]                        List forum channels and their tags\n",
    "  todobot forum create <NAME> [--category CAT] [--init-tags] [--json]\n",
    "                                                 Create a new forum channel\n",
    "  todobot forum rename <FORUM> <NEW_NAME> [--json]\n",
    "                                                 Rename a forum channel\n",
    "  todobot forum configure <FORUM> [--guidelines TEXT] [--reaction EMOJI] [--default] [--json]\n",
    "                                                 Set forum post guidelines and default reaction emoji\n",
    "  todobot forum delete <FORUM>                   Delete a forum channel\n",
    "  todobot tags <FORUM> [--init] [--json]         List tags on a forum, or --init default emoji tags\n",
    "  todobot tags --init-all [--json]               Ensure default emoji tags exist on every forum\n",
    "  todobot list [FORUM] [--tag TAG]... [--exclude-tag TAG]... [--closed] [--all] [--no-body] [--json]\n",
    "                                                 List forum tasks with tags & body (open first, Blocked below, sorted by priority)\n",
    "  todobot show <THREAD_ID> [--limit N] [--json]  Show a task thread, tags, and messages\n",
    "  todobot add <FORUM> <TITLE> [--body TEXT] [--tag TAG]... [--file PATH]... [--json]\n",
    "                                                 Create a new task post in a forum\n",
    "  todobot update <THREAD_ID> [--title T] [--tag TAG]... [--add-tag TAG]...\n",
    "                 [--remove-tag TAG]... [--comment TEXT] [--open|--close] [--json]\n",
    "                                                 Update a task's title, tags, state, or add a comment\n",
    "  todobot done <THREAD_ID> [--comment TEXT] [--json]\n",
    "                                                 Mark a task Done and archive the thread\n",
    "  todobot reopen <THREAD_ID> [--comment TEXT] [--json]\n",
    "                                                 Reopen an archived task and remove Done tag\n",
    "  todobot delete <THREAD_ID>                     Permanently delete a forum task\n",
    "  todobot read <CHANNEL> [--limit N] [--json]    Read recent messages from a text channel or thread\n",
    "  todobot post <CHANNEL> <MESSAGE> [--file PATH]... [--json]\n",
    "                                                 Post a message to a text channel or thread\n",
    "  todobot message edit <CHANNEL> <MSG_ID> <MESSAGE> [--json]\n",
    "                                                 Edit a message authored by TodoBot\n",
    "  todobot message delete <CHANNEL> <MSG_ID>      Delete a message in a channel or thread\n",
    "  todobot event list [--json]                    List scheduled Discord events\n",
    "  todobot event create <TITLE> <START> [END|-] [LOCATION] [DESCRIPTION]\n",
    "                                                 Create a scheduled event (alias: `todobot create ...`)\n",
    "  todobot event import <FILE.ics>                Import scheduled events from a local .ics file\n",
    "  todobot event delete <EVENT_ID>                Delete a scheduled event\n\n",
    "NOTES:\n",
    "  - FORUM / CHANNEL accept a channel name (case-insensitive, with or without #) or ID.\n",
    "  - TAG accepts an ID, full name, emoji+name, or unique prefix/word (e.g. p0, urgent, done).\n",
    "  - START/END accept YYYY-MM-DD or YYYY-MM-DDTHH:MM (Europe/Zurich default) or RFC 3339.\n",
    "  - Reads DISCORD_TOKEN from env, ./.env, or ~/.config/todobot/.env."
);

const DATE_FORMAT: &str = "%Y-%m-%d";

#[derive(Debug, Default)]
struct ParsedArgs {
    positionals: Vec<String>,
    flags: HashSet<String>,
    values: HashMap<String, Vec<String>>,
}

impl ParsedArgs {
    fn parse(args: &[String], value_flags: &[&str], bool_flags: &[&str]) -> Result<Self> {
        let mut parsed = Self::default();
        let mut i = 0;
        let mut raw_only = false;
        while i < args.len() {
            let arg = &args[i];
            if !raw_only && arg == "--" {
                raw_only = true;
                i += 1;
                continue;
            }
            if !raw_only && arg.starts_with('-') && arg != "-" {
                if let Some((flag, inline_val)) = arg.split_once('=') {
                    if value_flags.contains(&flag) {
                        parsed
                            .values
                            .entry(flag.to_string())
                            .or_default()
                            .push(inline_val.to_string());
                        i += 1;
                        continue;
                    }
                    bail!("Unknown option {flag:?}. Run `todobot --help` for usage.");
                }
                if bool_flags.contains(&arg.as_str()) {
                    parsed.flags.insert(arg.clone());
                    i += 1;
                    continue;
                }
                if value_flags.contains(&arg.as_str()) {
                    let Some(val) = args.get(i + 1) else {
                        bail!("Option {arg} requires a value");
                    };
                    parsed
                        .values
                        .entry(arg.clone())
                        .or_default()
                        .push(val.clone());
                    i += 2;
                    continue;
                }
                bail!("Unknown option {arg:?}. Run `todobot --help` for usage.");
            }
            parsed.positionals.push(arg.clone());
            i += 1;
        }
        Ok(parsed)
    }

    fn has(&self, flag: &str) -> bool {
        self.flags.contains(flag)
    }

    fn one(&self, flag: &str) -> Option<&str> {
        self.values
            .get(flag)
            .and_then(|vals| vals.last())
            .map(String::as_str)
    }

    fn many(&self, flag: &str) -> &[String] {
        self.values.get(flag).map_or(&[], Vec::as_slice)
    }
}

pub async fn run(command: &str, args: &[String]) -> Result<()> {
    match command {
        "--help" | "-h" | "help" => {
            println!("{USAGE}");
            Ok(())
        }
        "--version" | "-V" => {
            println!("todobot {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ if args.iter().any(|arg| arg == "--help" || arg == "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        "create" => run_event_create(args).await,
        "event" | "events" => run_event(args).await,
        "channels" => run_channels(args).await,
        "channel" => run_channel_subcommand(args).await,
        "forums" => run_forums(args).await,
        "forum" => run_forum_subcommand(args).await,
        "tags" => run_tags(args).await,
        "list" | "ls" => run_list(args).await,
        "show" | "view" => run_show(args).await,
        "add" | "new" => run_add(args).await,
        "update" | "edit" => run_update(args).await,
        "done" | "close" => run_done(args).await,
        "reopen" => run_reopen(args).await,
        "delete" => run_delete(args).await,
        "read" => run_read(args).await,
        "post" | "send" => run_post(args).await,
        "message" | "msg" => run_message(args).await,
        _ => bail!("Unknown command {command:?}.\n\n{USAGE}"),
    }
}

async fn connect() -> Result<(Config, DiscordApi, u64)> {
    let config = Config::from_env()?;
    let api = DiscordApi::new(config.discord_token.clone());
    let guild = crate::resolve_guild(&api).await?;
    Ok((config, api, guild))
}

async fn run_event(args: &[String]) -> Result<()> {
    let Some((sub, rest)) = args.split_first() else {
        bail!("Usage: todobot event <list|create|delete> ...");
    };
    match sub.as_str() {
        "list" | "ls" => run_event_list(rest).await,
        "create" | "add" => run_event_create(rest).await,
        "import" => run_event_import(rest).await,
        "delete" | "rm" => run_event_delete(rest).await,
        _ => bail!("Unknown event subcommand {sub:?}. Expected list, create, import, or delete."),
    }
}

#[derive(Serialize)]
struct EventOutput {
    id: String,
    name: String,
    start: String,
    end: Option<String>,
    location: String,
    description: Option<String>,
    status: u8,
    url: String,
}

async fn run_event_list(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(args, &[], &["--json"])?;
    if !parsed.positionals.is_empty() {
        bail!("Usage: todobot event list [--json]");
    }
    let (config, api, guild) = connect().await?;
    let mut events = api.list_scheduled_events(guild).await?;
    events.sort_by(|a, b| a.scheduled_start_time.cmp(&b.scheduled_start_time));

    if parsed.has("--json") {
        let out: Vec<EventOutput> = events.iter().map(|e| event_to_output(guild, e)).collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    if events.is_empty() {
        println!("No scheduled events.");
        return Ok(());
    }

    for event in &events {
        let start = format_local_time(&event.scheduled_start_time, config.default_timezone);
        let location = event
            .entity_metadata
            .as_ref()
            .map(|m| m.location.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Discord");
        println!(
            "{}  {}  {}  [{}]  {}",
            event.id,
            start,
            event.name,
            location,
            event_url(guild, &event.id)
        );
        if let Some(desc) = event
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            println!("    {desc}");
        }
    }
    Ok(())
}

fn event_to_output(guild: u64, e: &ScheduledEvent) -> EventOutput {
    EventOutput {
        id: e.id.clone(),
        name: e.name.clone(),
        start: e.scheduled_start_time.clone(),
        end: e.scheduled_end_time.clone(),
        location: e
            .entity_metadata
            .as_ref()
            .map(|m| m.location.clone())
            .unwrap_or_default(),
        description: e.description.clone(),
        status: e.status,
        url: event_url(guild, &e.id),
    }
}

async fn run_event_create(args: &[String]) -> Result<()> {
    let (title, start, optional) = match args {
        [title, start, optional @ ..] if optional.len() <= 3 => (title.trim(), start, optional),
        _ => bail!(
            "Usage: todobot event create TITLE START [END|-] [LOCATION] [DESCRIPTION]\n\
             START and END accept YYYY-MM-DD or YYYY-MM-DDTHH:MM, optionally with a time zone offset."
        ),
    };
    let (config, api, guild) = connect().await?;
    let draft = build_event(title, start, optional, config.default_timezone, Utc::now())?;
    if api.count_active_events(guild).await? >= 100 {
        bail!("This server already has 100 active or scheduled events");
    }
    let event = api.create_scheduled_event(guild, &draft.payload()).await?;
    println!("{}", event_url(guild, &event.id));
    Ok(())
}

async fn run_event_import(args: &[String]) -> Result<()> {
    let [file_path] = args else {
        bail!("Usage: todobot event import <FILE.ics>");
    };
    let content = std::fs::read_to_string(file_path)
        .with_context(|| format!("Failed to read .ics file {file_path:?}"))?;
    let (config, api, guild) = connect().await?;
    let parsed = parse_calendar(
        &content,
        &ParseOptions {
            default_timezone: config.default_timezone,
            now: Utc::now(),
        },
    )?;

    for note in &parsed.skipped {
        eprintln!("skipped: {note}");
    }
    for warn in &parsed.warnings {
        eprintln!("warning: {warn}");
    }
    if parsed.events.is_empty() {
        println!("No upcoming events found in {file_path}.");
        return Ok(());
    }

    let current = api.count_active_events(guild).await?;
    if current + parsed.events.len() > 100 {
        bail!(
            "This would exceed Discord's limit of 100 active/scheduled events (currently {current})"
        );
    }

    for draft in parsed.events {
        let created = api.create_scheduled_event(guild, &draft.payload()).await?;
        let mut meta = Vec::new();
        if draft.all_day {
            meta.push("all-day".to_string());
        }
        if let Some(rec) = &draft.recurrence_label {
            meta.push(rec.clone());
        }
        let suffix = if meta.is_empty() {
            String::new()
        } else {
            format!(" [{}]", meta.join(", "))
        };
        println!(
            "{}{}  {}",
            draft.name,
            suffix,
            event_url(guild, &created.id)
        );
    }
    Ok(())
}

async fn run_event_delete(args: &[String]) -> Result<()> {
    let [event_id] = args else {
        bail!("Usage: todobot event delete <EVENT_ID>");
    };
    let (_, api, guild) = connect().await?;
    api.delete_scheduled_event(guild, event_id.trim()).await?;
    println!("Deleted event {event_id}");
    Ok(())
}

#[derive(Serialize)]
struct ChannelSummary {
    id: String,
    name: String,
    kind: &'static str,
    category: Option<String>,
    tags: Vec<TagOutput>,
    url: String,
}

#[derive(Serialize)]
struct TagOutput {
    id: String,
    name: String,
    emoji: Option<String>,
    label: String,
}

impl From<&ForumTag> for TagOutput {
    fn from(tag: &ForumTag) -> Self {
        Self {
            id: tag.id.clone(),
            name: tag.name.clone(),
            emoji: tag.emoji_name.clone(),
            label: tag.display_label(),
        }
    }
}

async fn run_channel_subcommand(args: &[String]) -> Result<()> {
    let Some((sub, rest)) = args.split_first() else {
        bail!("Usage: todobot channel delete <CHANNEL>");
    };
    match sub.as_str() {
        "delete" | "rm" => {
            let parsed = ParsedArgs::parse(rest, &[], &[])?;
            let [channel_query] = parsed.positionals.as_slice() else {
                bail!("Usage: todobot channel delete <CHANNEL>");
            };
            let (_, api, guild) = connect().await?;
            let channels = api.list_channels(guild).await?;
            let channel = resolve_channel(&channels, channel_query)?;
            api.delete_channel(&channel.id).await?;
            println!(
                "Deleted {} channel #{} ({})",
                channel.kind_label(),
                channel.name,
                channel.id
            );
            Ok(())
        }
        _ => bail!("Unknown channel subcommand {sub:?}. Expected delete."),
    }
}

async fn run_channels(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(args, &[], &["--json"])?;
    if !parsed.positionals.is_empty() {
        bail!("Usage: todobot channels [--json]");
    }
    let (_, api, guild) = connect().await?;
    let mut channels = api.list_channels(guild).await?;
    channels.sort_by_key(|c| (c.position, c.id.clone()));

    let categories: HashMap<&str, &str> = channels
        .iter()
        .filter(|c| c.kind == CHANNEL_TYPE_CATEGORY)
        .map(|c| (c.id.as_str(), c.name.as_str()))
        .collect();

    let items: Vec<ChannelSummary> = channels
        .iter()
        .filter(|c| c.is_text_like() || c.is_forum())
        .map(|c| ChannelSummary {
            id: c.id.clone(),
            name: c.name.clone(),
            kind: c.kind_label(),
            category: c
                .parent_id
                .as_deref()
                .and_then(|pid| categories.get(pid).copied())
                .map(str::to_string),
            tags: c.available_tags.iter().map(TagOutput::from).collect(),
            url: channel_url(guild, &c.id),
        })
        .collect();

    if parsed.has("--json") {
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }

    for item in &items {
        let cat = item
            .category
            .as_deref()
            .map(|c| format!("[{c}] "))
            .unwrap_or_default();
        println!("{cat}{} #{:<18} {}", item.kind, item.name, item.id);
        if !item.tags.is_empty() {
            let labels = item
                .tags
                .iter()
                .map(|t| t.label.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            println!("    tags: {labels}");
        }
    }
    Ok(())
}

async fn run_forums(args: &[String]) -> Result<()> {
    if matches!(
        args.first().map(String::as_str),
        Some("create" | "rename" | "configure" | "delete" | "rm")
    ) {
        return run_forum_subcommand(args).await;
    }
    let parsed = ParsedArgs::parse(args, &[], &["--json"])?;
    if !parsed.positionals.is_empty() {
        bail!("Usage: todobot forums [--json]");
    }
    let (_, api, guild) = connect().await?;
    let mut channels = api.list_channels(guild).await?;
    channels.sort_by_key(|c| (c.position, c.id.clone()));

    let categories: HashMap<&str, &str> = channels
        .iter()
        .filter(|c| c.kind == CHANNEL_TYPE_CATEGORY)
        .map(|c| (c.id.as_str(), c.name.as_str()))
        .collect();

    let items: Vec<ChannelSummary> = channels
        .iter()
        .filter(|c| c.is_forum())
        .map(|c| ChannelSummary {
            id: c.id.clone(),
            name: c.name.clone(),
            kind: c.kind_label(),
            category: c
                .parent_id
                .as_deref()
                .and_then(|pid| categories.get(pid).copied())
                .map(str::to_string),
            tags: c.available_tags.iter().map(TagOutput::from).collect(),
            url: channel_url(guild, &c.id),
        })
        .collect();

    if parsed.has("--json") {
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }

    if items.is_empty() {
        println!("No forum channels found.");
        return Ok(());
    }

    for item in &items {
        let cat = item
            .category
            .as_deref()
            .map(|c| format!(" ({c})"))
            .unwrap_or_default();
        println!("{}  {}{}", item.id, item.name, cat);
        if item.tags.is_empty() {
            println!("    tags: (none — run `todobot tags {} --init`)", item.name);
        } else {
            let labels = item
                .tags
                .iter()
                .map(|t| format!("{} [{}]", t.label, t.id))
                .collect::<Vec<_>>()
                .join(", ");
            println!("    tags: {labels}");
        }
    }
    Ok(())
}

async fn run_forum_subcommand(args: &[String]) -> Result<()> {
    let Some((sub, rest)) = args.split_first() else {
        bail!("Usage: todobot forum <create|rename|delete> ...");
    };
    match sub.as_str() {
        "create" => {
            let parsed = ParsedArgs::parse(rest, &["--category"], &["--init-tags", "--json"])?;
            let [name] = parsed.positionals.as_slice() else {
                bail!("Usage: todobot forum create <NAME> [--category CAT] [--init-tags] [--json]");
            };
            let (_, api, guild) = connect().await?;
            let parent_id = if let Some(cat_query) = parsed.one("--category") {
                let channels = api.list_channels(guild).await?;
                Some(resolve_category(&channels, cat_query)?.id.clone())
            } else {
                None
            };
            let tags = if parsed.has("--init-tags") {
                merge_default_tags(&[])
            } else {
                Vec::new()
            };
            let created = api
                .create_forum_channel(name, guild, parent_id, tags, parsed.has("--init-tags"))
                .await?;

            if parsed.has("--json") {
                println!("{}", serde_json::to_string_pretty(&created)?);
            } else {
                println!(
                    "Created forum {} ({}) — {}",
                    created.name,
                    created.id,
                    channel_url(guild, &created.id)
                );
            }
            Ok(())
        }
        "rename" => {
            let parsed = ParsedArgs::parse(rest, &[], &["--json"])?;
            let [forum_query, new_name] = parsed.positionals.as_slice() else {
                bail!("Usage: todobot forum rename <FORUM> <NEW_NAME> [--json]");
            };
            let (_, api, guild) = connect().await?;
            let channels = api.list_channels(guild).await?;
            let forum = resolve_forum(&channels, forum_query)?;
            let updated = api.rename_channel(&forum.id, new_name).await?;
            if parsed.has("--json") {
                println!("{}", serde_json::to_string_pretty(&updated)?);
            } else {
                println!(
                    "Renamed forum {} -> {} ({}) — {}",
                    forum.name,
                    updated.name,
                    updated.id,
                    channel_url(guild, &updated.id)
                );
            }
            Ok(())
        }
        "configure" => {
            let parsed = ParsedArgs::parse(
                rest,
                &["--guidelines", "--reaction"],
                &["--default", "--json"],
            )?;
            let [forum_query] = parsed.positionals.as_slice() else {
                bail!(
                    "Usage: todobot forum configure <FORUM> [--guidelines TEXT] [--reaction EMOJI] [--default] [--json]"
                );
            };
            let topic = parsed.one("--guidelines").map(str::to_string).or_else(|| {
                parsed
                    .has("--default")
                    .then(|| DEFAULT_FORUM_GUIDELINES.to_string())
            });
            let reaction = parsed.one("--reaction").map(str::to_string).or_else(|| {
                parsed
                    .has("--default")
                    .then(|| DEFAULT_FORUM_REACTION.to_string())
            });
            if topic.is_none() && reaction.is_none() {
                bail!("Pass --default, --guidelines, and/or --reaction");
            }
            let (_, api, guild) = connect().await?;
            let channels = api.list_channels(guild).await?;
            let forum = resolve_forum(&channels, forum_query)?;
            let payload = ConfigureForumPayload {
                topic,
                default_reaction_emoji: reaction.map(|emoji| DefaultReactionEmoji {
                    emoji_id: None,
                    emoji_name: Some(emoji),
                }),
            };
            let updated = api.configure_forum(&forum.id, &payload).await?;
            if parsed.has("--json") {
                println!("{}", serde_json::to_string_pretty(&updated)?);
            } else {
                println!(
                    "Configured forum {} ({}) — {}",
                    updated.name,
                    updated.id,
                    channel_url(guild, &updated.id)
                );
            }
            Ok(())
        }
        "delete" | "rm" => {
            let parsed = ParsedArgs::parse(rest, &[], &[])?;
            let [forum_query] = parsed.positionals.as_slice() else {
                bail!("Usage: todobot forum delete <FORUM>");
            };
            let (_, api, guild) = connect().await?;
            let channels = api.list_channels(guild).await?;
            let forum = resolve_forum(&channels, forum_query)?;
            api.delete_channel(&forum.id).await?;
            println!("Deleted forum {} ({})", forum.name, forum.id);
            Ok(())
        }
        _ => bail!("Unknown forum subcommand {sub:?}. Expected create, rename, or delete."),
    }
}

async fn run_tags(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(args, &[], &["--init", "--init-all", "--json"])?;
    let (_, api, guild) = connect().await?;
    let channels = api.list_channels(guild).await?;

    if parsed.has("--init-all") {
        let forums: Vec<&GuildChannel> = channels.iter().filter(|c| c.is_forum()).collect();
        if forums.is_empty() {
            bail!("No forum channels found in this server");
        }
        let mut updated = Vec::new();
        for forum in forums {
            let merged = merge_default_tags(&forum.available_tags);
            let result = api.set_forum_tags(&forum.id, merged).await?;
            updated.push(result);
        }
        if parsed.has("--json") {
            println!("{}", serde_json::to_string_pretty(&updated)?);
        } else {
            for forum in &updated {
                let labels = forum
                    .available_tags
                    .iter()
                    .map(ForumTag::display_label)
                    .collect::<Vec<_>>()
                    .join(", ");
                println!("{}: {}", forum.name, labels);
            }
        }
        return Ok(());
    }

    let [forum_query] = parsed.positionals.as_slice() else {
        bail!(
            "Usage: todobot tags <FORUM> [--init] [--json]  or  todobot tags --init-all [--json]"
        );
    };
    let forum = resolve_forum(&channels, forum_query)?;
    let forum = if parsed.has("--init") {
        let merged = merge_default_tags(&forum.available_tags);
        api.set_forum_tags(&forum.id, merged).await?
    } else {
        forum.clone()
    };

    if parsed.has("--json") {
        let out: Vec<TagOutput> = forum.available_tags.iter().map(TagOutput::from).collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    if forum.available_tags.is_empty() {
        println!(
            "Forum {} has no tags. Run `todobot tags {} --init` to add default priority/status tags.",
            forum.name, forum.name
        );
        return Ok(());
    }
    println!("Tags in {} ({}):", forum.name, forum.id);
    for tag in &forum.available_tags {
        println!("  {}  {}", tag.id, tag.display_label());
    }
    Ok(())
}

#[derive(Serialize)]
struct TaskSummary {
    id: String,
    forum: String,
    forum_id: String,
    title: String,
    status: &'static str,
    tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_comment: Option<String>,
    message_count: Option<u32>,
    url: String,
}

async fn run_list(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(
        args,
        &["--tag", "--exclude-tag"],
        &["--closed", "--all", "--no-body", "--json"],
    )?;
    if parsed.positionals.len() > 1 {
        bail!("Usage: todobot list [FORUM] [--tag TAG]... [--exclude-tag TAG]... [--closed] [--all] [--no-body] [--json]");
    }
    let (_, api, guild) = connect().await?;
    let channels = api.list_channels(guild).await?;
    let forums: Vec<&GuildChannel> = if let Some(query) = parsed.positionals.first() {
        vec![resolve_forum(&channels, query)?]
    } else {
        channels.iter().filter(|c| c.is_forum()).collect()
    };

    if forums.is_empty() {
        if parsed.has("--json") {
            println!("[]");
        } else {
            println!("No forum channels found.");
        }
        return Ok(());
    }

    let forum_map: HashMap<&str, &GuildChannel> =
        forums.iter().map(|f| (f.id.as_str(), *f)).collect();

    let include_open = !parsed.has("--closed") || parsed.has("--all");
    let include_closed = parsed.has("--closed") || parsed.has("--all");
    let include_body = !parsed.has("--no-body");

    let mut threads: Vec<GuildChannel> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    if include_open {
        for thread in api.list_active_threads(guild).await? {
            if thread
                .parent_id
                .as_deref()
                .is_some_and(|pid| forum_map.contains_key(pid))
                && seen_ids.insert(thread.id.clone())
            {
                threads.push(thread);
            }
        }
    }

    if include_closed {
        for forum in &forums {
            for thread in api.list_archived_public_threads(&forum.id, 100).await? {
                if seen_ids.insert(thread.id.clone()) {
                    threads.push(thread);
                }
            }
        }
    }

    let filter_tags = parsed.many("--tag");
    let exclude_tags = parsed.many("--exclude-tag");
    let mut items: Vec<((bool, bool, u8), TaskSummary)> = Vec::new();
    for thread in &threads {
        let Some(parent_id) = thread.parent_id.as_deref() else {
            continue;
        };
        let Some(forum) = forum_map.get(parent_id).copied() else {
            continue;
        };

        if !filter_tags.is_empty() {
            let mut matched_all = true;
            for query in filter_tags {
                let matched = resolve_tag(&forum.available_tags, query)
                    .ok()
                    .is_some_and(|tag| thread.applied_tags.contains(&tag.id));
                if !matched {
                    matched_all = false;
                    break;
                }
            }
            if !matched_all {
                continue;
            }
        }

        if !exclude_tags.is_empty() {
            let excluded = exclude_tags.iter().any(|query| {
                resolve_tag(&forum.available_tags, query)
                    .ok()
                    .is_some_and(|tag| thread.applied_tags.contains(&tag.id))
            });
            if excluded {
                continue;
            }
        }

        let tag_labels: Vec<String> = thread
            .applied_tags
            .iter()
            .filter_map(|tid| forum.available_tags.iter().find(|t| &t.id == tid))
            .map(ForumTag::display_label)
            .collect();

        let sort_key = task_sort_key(&tag_labels, thread.is_archived());

        items.push((
            sort_key,
            TaskSummary {
                id: thread.id.clone(),
                forum: forum.name.clone(),
                forum_id: forum.id.clone(),
                title: thread.name.clone(),
                status: if thread.is_archived() {
                    "closed"
                } else {
                    "open"
                },
                tags: tag_labels,
                body: None,
                last_comment: None,
                message_count: thread.message_count,
                url: channel_url(guild, &thread.id),
            },
        ));
    }

    items.sort_by(|(key_a, a), (key_b, b)| {
        key_a
            .cmp(key_b)
            .then_with(|| a.forum.cmp(&b.forum))
            .then_with(|| b.id.cmp(&a.id))
    });

    let mut summaries: Vec<TaskSummary> = items.into_iter().map(|(_, s)| s).collect();

    if include_body && !summaries.is_empty() {
        let mut details: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
        for chunk in summaries.chunks(5) {
            let mut set = tokio::task::JoinSet::new();
            for item in chunk {
                let api_clone = api.clone();
                let tid = item.id.clone();
                set.spawn(async move {
                    let msgs = api_clone.get_messages(&tid, 20).await.unwrap_or_default();
                    let extracted = extract_body_and_last_comment(&tid, &msgs);
                    (tid, extracted)
                });
            }
            while let Some(res) = set.join_next().await {
                if let Ok((tid, extracted)) = res {
                    details.insert(tid, extracted);
                }
            }
        }
        for item in &mut summaries {
            if let Some((body, last_comment)) = details.remove(&item.id) {
                item.body = body;
                item.last_comment = last_comment;
            }
        }
    }

    if parsed.has("--json") {
        println!("{}", serde_json::to_string_pretty(&summaries)?);
        return Ok(());
    }

    if summaries.is_empty() {
        println!("No matching tasks.");
        return Ok(());
    }

    for item in &summaries {
        let tags_str = if item.tags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", item.tags.join(", "))
        };
        let state = if item.status == "closed" {
            " (closed)"
        } else {
            ""
        };
        println!(
            "{}  #{:<12} {}{}{}",
            item.id, item.forum, item.title, tags_str, state
        );
        if let Some(body) = item.body.as_deref() {
            let preview = single_line_preview(body, 140);
            if !preview.is_empty() {
                println!("    {preview}");
            }
        }
        if let Some(comment) = item.last_comment.as_deref() {
            let preview = single_line_preview(comment, 140);
            if !preview.is_empty() {
                println!("    ↳ {preview}");
            }
        }
    }
    Ok(())
}

fn single_line_preview(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::model::truncate(&collapsed, max)
}

fn extract_body_and_last_comment(
    thread_id: &str,
    newest_first: &[DiscordMessage],
) -> (Option<String>, Option<String>) {
    let non_empty: Vec<&DiscordMessage> = newest_first
        .iter()
        .filter(|m| !m.content.trim().is_empty())
        .collect();
    if non_empty.is_empty() {
        return (None, None);
    }

    let starter = non_empty
        .iter()
        .copied()
        .find(|m| m.id == thread_id)
        .or_else(|| non_empty.last().copied());
    let newest = non_empty.first().copied();

    let body = starter.map(|m| m.content.trim().to_string());
    let last_comment = match (starter, newest) {
        (Some(s), Some(n)) if s.id != n.id => Some(n.content.trim().to_string()),
        _ => None,
    };
    (body, last_comment)
}

fn is_blocked_tag(labels: &[String]) -> bool {
    labels
        .iter()
        .any(|l| normalize_label(l).contains("blocked"))
}

fn task_sort_key(labels: &[String], archived: bool) -> (bool, bool, u8) {
    let priority = priority_rank_for_tags(labels, archived);
    (archived, !archived && is_blocked_tag(labels), priority)
}

fn priority_rank_for_tags(labels: &[String], archived: bool) -> u8 {
    if archived {
        return 99;
    }
    let mut best = 50u8;
    for label in labels {
        let norm = normalize_label(label);
        let rank = if norm.contains("p0") || norm.contains("urgent") {
            0
        } else if norm.contains("p1") || norm.contains("high") {
            1
        } else if norm.contains("p2") || norm.contains("normal") {
            2
        } else if norm.contains("p3") || norm.contains("low") {
            3
        } else if norm.contains("in progress") {
            10
        } else if norm.contains("done") {
            90
        } else {
            50
        };
        best = best.min(rank);
    }
    best
}

#[derive(Serialize)]
struct MessageOutput {
    id: String,
    author: String,
    bot: bool,
    timestamp: String,
    content: String,
    attachments: Vec<String>,
}

impl From<&DiscordMessage> for MessageOutput {
    fn from(msg: &DiscordMessage) -> Self {
        Self {
            id: msg.id.clone(),
            author: msg.author.display_name().to_string(),
            bot: msg.author.bot,
            timestamp: msg.timestamp.clone(),
            content: msg.content.clone(),
            attachments: msg.attachments.iter().map(|a| a.url.clone()).collect(),
        }
    }
}

#[derive(Serialize)]
struct TaskDetail {
    id: String,
    forum: Option<String>,
    forum_id: Option<String>,
    title: String,
    status: &'static str,
    tags: Vec<String>,
    url: String,
    messages: Vec<MessageOutput>,
}

async fn run_show(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(args, &["--limit"], &["--json"])?;
    let [thread_id] = parsed.positionals.as_slice() else {
        bail!("Usage: todobot show <THREAD_ID> [--limit N] [--json]");
    };
    let limit = parse_limit(parsed.one("--limit"), 50)?;

    let (config, api, guild) = connect().await?;
    let thread = api.get_channel(thread_id.trim()).await?;
    let parent_forum = match thread.parent_id.as_deref() {
        Some(pid) => api.get_channel(pid).await.ok(),
        None => None,
    };

    let tags: Vec<String> = match &parent_forum {
        Some(forum) => thread
            .applied_tags
            .iter()
            .filter_map(|tid| forum.available_tags.iter().find(|t| &t.id == tid))
            .map(ForumTag::display_label)
            .collect(),
        None => thread.applied_tags.clone(),
    };

    let mut messages = api.get_messages(&thread.id, limit).await?;
    messages.reverse();

    let detail = TaskDetail {
        id: thread.id.clone(),
        forum: parent_forum.as_ref().map(|f| f.name.clone()),
        forum_id: thread.parent_id.clone(),
        title: thread.name.clone(),
        status: if thread.is_archived() {
            "closed"
        } else {
            "open"
        },
        tags,
        url: channel_url(guild, &thread.id),
        messages: messages.iter().map(MessageOutput::from).collect(),
    };

    if parsed.has("--json") {
        println!("{}", serde_json::to_string_pretty(&detail)?);
        return Ok(());
    }

    println!("{}  ({})", detail.title, detail.status);
    println!(
        "id: {}  forum: {}  url: {}",
        detail.id,
        detail.forum.as_deref().unwrap_or("-"),
        detail.url
    );
    if !detail.tags.is_empty() {
        println!("tags: {}", detail.tags.join(", "));
    }
    println!();
    print_messages(&detail.messages, config.default_timezone);
    Ok(())
}

async fn run_add(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(args, &["--body", "--tag", "--file"], &["--json"])?;
    let [forum_query, title] = parsed.positionals.as_slice() else {
        bail!("Usage: todobot add <FORUM> <TITLE> [--body TEXT] [--tag TAG]... [--file PATH]... [--json]");
    };
    let (_, api, guild) = connect().await?;
    let channels = api.list_channels(guild).await?;
    let forum = resolve_forum(&channels, forum_query)?;

    let mut applied_tags = Vec::new();
    for query in parsed.many("--tag") {
        let tag = resolve_tag(&forum.available_tags, query)?;
        if !applied_tags.contains(&tag.id) {
            applied_tags.push(tag.id.clone());
        }
    }

    let body = parsed
        .one("--body")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(title.trim());

    let created = api
        .create_forum_thread_with_files(&forum.id, title, body, applied_tags, parsed.many("--file"))
        .await?;

    let tag_labels: Vec<String> = created
        .applied_tags
        .iter()
        .filter_map(|tid| forum.available_tags.iter().find(|t| &t.id == tid))
        .map(ForumTag::display_label)
        .collect();

    let summary = TaskSummary {
        id: created.id.clone(),
        forum: forum.name.clone(),
        forum_id: forum.id.clone(),
        title: created.name.clone(),
        status: "open",
        tags: tag_labels,
        body: parsed.one("--body").map(str::to_string),
        last_comment: None,
        message_count: created.message_count,
        url: channel_url(guild, &created.id),
    };

    if parsed.has("--json") {
        println!("{}", serde_json::to_string_pretty(&summary)?);
    } else {
        let tags_str = if summary.tags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", summary.tags.join(", "))
        };
        println!(
            "Added {} in #{}: {}{}\n{}",
            summary.id, summary.forum, summary.title, tags_str, summary.url
        );
    }
    Ok(())
}

async fn run_update(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(
        args,
        &["--title", "--tag", "--add-tag", "--remove-tag", "--comment"],
        &["--open", "--close", "--json"],
    )?;
    let [thread_id] = parsed.positionals.as_slice() else {
        bail!(
            "Usage: todobot update <THREAD_ID> [--title TITLE] [--tag TAG]... [--add-tag TAG]... \
             [--remove-tag TAG]... [--comment TEXT] [--open|--close] [--json]"
        );
    };
    if parsed.has("--open") && parsed.has("--close") {
        bail!("Cannot pass both --open and --close");
    }
    let replace_tags = parsed.many("--tag");
    let add_tags = parsed.many("--add-tag");
    let remove_tags = parsed.many("--remove-tag");
    if !replace_tags.is_empty() && (!add_tags.is_empty() || !remove_tags.is_empty()) {
        bail!("Cannot combine --tag (replace) with --add-tag or --remove-tag");
    }

    let title = parsed.one("--title").map(str::to_string);
    let comment = parsed.one("--comment");
    let desired_archived = if parsed.has("--close") {
        Some(true)
    } else if parsed.has("--open") {
        Some(false)
    } else {
        None
    };

    if title.is_none()
        && replace_tags.is_empty()
        && add_tags.is_empty()
        && remove_tags.is_empty()
        && comment.is_none()
        && desired_archived.is_none()
    {
        bail!("Nothing to update; pass at least one of --title, --tag, --add-tag, --remove-tag, --comment, --open, or --close");
    }

    let (_, api, guild) = connect().await?;
    let thread = api.get_channel(thread_id.trim()).await?;
    let parent_forum = match thread.parent_id.as_deref() {
        Some(pid) => Some(api.get_channel(pid).await?),
        None => None,
    };

    let new_tags = if !replace_tags.is_empty() || !add_tags.is_empty() || !remove_tags.is_empty() {
        let forum = parent_forum
            .as_ref()
            .ok_or_else(|| anyhow!("Thread {} does not belong to a forum channel", thread.id))?;
        let mut tags = if !replace_tags.is_empty() {
            Vec::new()
        } else {
            thread.applied_tags.clone()
        };
        for query in replace_tags.iter().chain(add_tags.iter()) {
            let resolved = resolve_tag(&forum.available_tags, query)?;
            if !tags.contains(&resolved.id) {
                tags.push(resolved.id.clone());
            }
        }
        for query in remove_tags {
            let resolved = resolve_tag(&forum.available_tags, query)?;
            tags.retain(|id| id != &resolved.id);
        }
        if tags.len() > MAX_APPLIED_TAGS {
            bail!("Discord allows at most {MAX_APPLIED_TAGS} tags per task");
        }
        Some(tags)
    } else {
        None
    };

    // Discord rejects posting messages or editing metadata while archived.
    let was_archived = thread.is_archived();
    let needs_unarchive =
        was_archived && (comment.is_some() || title.is_some() || new_tags.is_some());
    if needs_unarchive {
        api.modify_thread(
            &thread.id,
            &ModifyThreadPayload {
                archived: Some(false),
                ..Default::default()
            },
        )
        .await?;
    }

    if let Some(text) = comment {
        api.create_message(&thread.id, text).await?;
    }

    let final_archived = match desired_archived {
        Some(flag) => Some(flag),
        None if needs_unarchive => Some(true),
        None => None,
    };

    let updated = if title.is_some() || new_tags.is_some() || final_archived.is_some() {
        api.modify_thread(
            &thread.id,
            &ModifyThreadPayload {
                name: title,
                applied_tags: new_tags,
                archived: final_archived,
            },
        )
        .await?
    } else {
        api.get_channel(&thread.id).await?
    };

    print_updated_task(guild, &updated, parent_forum.as_ref(), parsed.has("--json"))
}

async fn run_done(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(args, &["--comment"], &["--json"])?;
    let [thread_id] = parsed.positionals.as_slice() else {
        bail!("Usage: todobot done <THREAD_ID> [--comment TEXT] [--json]");
    };
    let comment = parsed.one("--comment");

    let (_, api, guild) = connect().await?;
    let thread = api.get_channel(thread_id.trim()).await?;
    let parent_forum = match thread.parent_id.as_deref() {
        Some(pid) => api.get_channel(pid).await.ok(),
        None => None,
    };

    if thread.is_archived() && comment.is_some() {
        api.modify_thread(
            &thread.id,
            &ModifyThreadPayload {
                archived: Some(false),
                ..Default::default()
            },
        )
        .await?;
    }

    if let Some(text) = comment {
        api.create_message(&thread.id, text).await?;
    }

    let updated_tags = parent_forum.as_ref().map(|forum| {
        let mut tags = thread.applied_tags.clone();
        // Remove active status tags when marking Done.
        for status_name in ["in progress", "blocked"] {
            if let Some(tag) = forum
                .available_tags
                .iter()
                .find(|t| normalize_label(&t.name) == status_name)
            {
                tags.retain(|id| id != &tag.id);
            }
        }
        if let Some(done_tag) = forum
            .available_tags
            .iter()
            .find(|t| normalize_label(&t.name) == "done")
        {
            if !tags.contains(&done_tag.id) && tags.len() < MAX_APPLIED_TAGS {
                tags.push(done_tag.id.clone());
            }
        }
        tags
    });

    let updated = api
        .modify_thread(
            &thread.id,
            &ModifyThreadPayload {
                name: None,
                applied_tags: updated_tags,
                archived: Some(true),
            },
        )
        .await?;

    print_updated_task(guild, &updated, parent_forum.as_ref(), parsed.has("--json"))
}

async fn run_reopen(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(args, &["--comment"], &["--json"])?;
    let [thread_id] = parsed.positionals.as_slice() else {
        bail!("Usage: todobot reopen <THREAD_ID> [--comment TEXT] [--json]");
    };
    let comment = parsed.one("--comment");

    let (_, api, guild) = connect().await?;
    let thread = api.get_channel(thread_id.trim()).await?;
    let parent_forum = match thread.parent_id.as_deref() {
        Some(pid) => api.get_channel(pid).await.ok(),
        None => None,
    };

    let updated_tags = parent_forum.as_ref().map(|forum| {
        let mut tags = thread.applied_tags.clone();
        if let Some(done_tag) = forum
            .available_tags
            .iter()
            .find(|t| normalize_label(&t.name) == "done")
        {
            tags.retain(|id| id != &done_tag.id);
        }
        tags
    });

    let updated = api
        .modify_thread(
            &thread.id,
            &ModifyThreadPayload {
                name: None,
                applied_tags: updated_tags,
                archived: Some(false),
            },
        )
        .await?;

    if let Some(text) = comment {
        api.create_message(&thread.id, text).await?;
    }

    print_updated_task(guild, &updated, parent_forum.as_ref(), parsed.has("--json"))
}

async fn run_delete(args: &[String]) -> Result<()> {
    let [thread_id] = args else {
        bail!("Usage: todobot delete <THREAD_ID>");
    };
    let (_, api, guild) = connect().await?;
    let thread = api.delete_forum_thread(guild, thread_id.trim()).await?;
    println!("Deleted task {} ({})", thread.name, thread.id);
    Ok(())
}

fn print_updated_task(
    guild: u64,
    thread: &GuildChannel,
    forum: Option<&GuildChannel>,
    json: bool,
) -> Result<()> {
    let tag_labels: Vec<String> = match forum {
        Some(f) => thread
            .applied_tags
            .iter()
            .filter_map(|tid| f.available_tags.iter().find(|t| &t.id == tid))
            .map(ForumTag::display_label)
            .collect(),
        None => thread.applied_tags.clone(),
    };
    let summary = TaskSummary {
        id: thread.id.clone(),
        forum: forum.map_or_else(String::new, |f| f.name.clone()),
        forum_id: thread.parent_id.clone().unwrap_or_default(),
        title: thread.name.clone(),
        status: if thread.is_archived() {
            "closed"
        } else {
            "open"
        },
        tags: tag_labels,
        body: None,
        last_comment: None,
        message_count: thread.message_count,
        url: channel_url(guild, &thread.id),
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&summary)?);
    } else {
        let tags_str = if summary.tags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", summary.tags.join(", "))
        };
        println!(
            "Updated {} ({}): {}{}\n{}",
            summary.id, summary.status, summary.title, tags_str, summary.url
        );
    }
    Ok(())
}

async fn run_read(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(args, &["--limit"], &["--json"])?;
    let [channel_query] = parsed.positionals.as_slice() else {
        bail!("Usage: todobot read <CHANNEL> [--limit N] [--json]");
    };
    let limit = parse_limit(parsed.one("--limit"), 25)?;
    let (config, api, guild) = connect().await?;

    let target = resolve_text_or_thread(&api, guild, channel_query).await?;
    if target.is_forum() {
        bail!(
            "{} is a forum channel; use `todobot list {}` to list its tasks.",
            target.name,
            target.name
        );
    }

    let mut messages = api.get_messages(&target.id, limit).await?;
    messages.reverse();
    let out: Vec<MessageOutput> = messages.iter().map(MessageOutput::from).collect();

    if parsed.has("--json") {
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    println!(
        "#{} ({}) — {}",
        target.name,
        target.id,
        channel_url(guild, &target.id)
    );
    println!();
    print_messages(&out, config.default_timezone);
    Ok(())
}

async fn run_post(args: &[String]) -> Result<()> {
    let parsed = ParsedArgs::parse(args, &["--file"], &["--json"])?;
    let [channel_query, message] = parsed.positionals.as_slice() else {
        bail!("Usage: todobot post <CHANNEL> <MESSAGE> [--file PATH]... [--json]");
    };
    let (_, api, guild) = connect().await?;
    let target = resolve_text_or_thread(&api, guild, channel_query).await?;
    if target.is_forum() {
        bail!(
            "{} is a forum channel; use `todobot add {} <TITLE>` to create a task post.",
            target.name,
            target.name
        );
    }
    let created = api
        .create_message_with_files(&target.id, message, parsed.many("--file"))
        .await?;
    if parsed.has("--json") {
        let out = MessageOutput::from(&created);
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!(
            "Posted to #{} ({}) — https://discord.com/channels/{}/{}/{}",
            target.name, target.id, guild, target.id, created.id
        );
    }
    Ok(())
}

async fn run_message(args: &[String]) -> Result<()> {
    let Some((sub, rest)) = args.split_first() else {
        bail!("Usage: todobot message <edit|delete> ...");
    };
    match sub.as_str() {
        "edit" => {
            let parsed = ParsedArgs::parse(rest, &[], &["--json"])?;
            let [channel_query, message_id, content] = parsed.positionals.as_slice() else {
                bail!("Usage: todobot message edit <CHANNEL> <MSG_ID> <MESSAGE> [--json]");
            };
            let (_, api, guild) = connect().await?;
            let target = resolve_text_or_thread(&api, guild, channel_query).await?;
            let updated = api
                .edit_message(&target.id, message_id.trim(), content)
                .await?;
            if parsed.has("--json") {
                let out = MessageOutput::from(&updated);
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!(
                    "Edited message {} in #{} — https://discord.com/channels/{}/{}/{}",
                    updated.id, target.name, guild, target.id, updated.id
                );
            }
            Ok(())
        }
        "delete" | "rm" => {
            let parsed = ParsedArgs::parse(rest, &[], &[])?;
            let [channel_query, message_id] = parsed.positionals.as_slice() else {
                bail!("Usage: todobot message delete <CHANNEL> <MSG_ID>");
            };
            let (_, api, guild) = connect().await?;
            let target = resolve_text_or_thread(&api, guild, channel_query).await?;
            api.delete_message(&target.id, message_id.trim()).await?;
            println!("Deleted message {} in #{}", message_id.trim(), target.name);
            Ok(())
        }
        _ => bail!("Unknown message subcommand {sub:?}. Expected edit or delete."),
    }
}

async fn resolve_text_or_thread(api: &DiscordApi, guild: u64, query: &str) -> Result<GuildChannel> {
    let trimmed = query.trim().trim_start_matches('#');
    if trimmed.chars().all(|c| c.is_ascii_digit()) && !trimmed.is_empty() {
        return api.get_channel(trimmed).await;
    }
    let channels = api.list_channels(guild).await?;
    resolve_channel(&channels, trimmed).cloned()
}

fn parse_limit(value: Option<&str>, default: usize) -> Result<usize> {
    match value {
        None => Ok(default),
        Some(raw) => {
            let n: usize = raw
                .parse()
                .with_context(|| format!("Invalid --limit {raw:?}; expected 1..=100"))?;
            if !(1..=100).contains(&n) {
                bail!("--limit must be between 1 and 100");
            }
            Ok(n)
        }
    }
}

fn print_messages(messages: &[MessageOutput], tz: Tz) {
    if messages.is_empty() {
        println!("(no messages)");
        return;
    }
    for msg in messages {
        let ts = format_local_time(&msg.timestamp, tz);
        println!("[{ts}] {} (id:{})", msg.author, msg.id);
        if !msg.content.trim().is_empty() {
            println!("{}", msg.content);
        }
        for url in &msg.attachments {
            println!("  attachment: {url}");
        }
        println!();
    }
}

fn format_local_time(raw: &str, tz: Tz) -> String {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&tz).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| raw.to_string())
}

fn build_event(
    title: &str,
    start: &str,
    optional: &[String],
    tz: Tz,
    now: DateTime<Utc>,
) -> Result<EventDraft> {
    let location = optional.get(1).map_or("Discord", |value| value.trim());
    let description = optional
        .get(2)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty());
    if !(1..=100).contains(&title.chars().count()) || !(1..=100).contains(&location.chars().count())
    {
        bail!("The title and location must each contain 1 to 100 characters");
    }
    if description.is_some_and(|value| value.chars().count() > 1000) {
        bail!("The description must contain at most 1000 characters");
    }

    let date = NaiveDate::parse_from_str(start, DATE_FORMAT).ok();
    let start = parse_time(start, tz).context("Invalid start")?;
    let end = match (optional.first().filter(|value| *value != "-"), date) {
        (Some(value), _) => parse_time(value, tz).context("Invalid end")?,
        (None, Some(day)) => {
            let next_day = day
                .succ_opt()
                .context("Date is outside the supported range")?;
            local_time(next_day.and_hms_opt(0, 0, 0).unwrap(), tz)?
        }
        (None, None) => start
            .checked_add_signed(TimeDelta::hours(1))
            .context("End is outside the supported range")?,
    };
    if start <= now || end <= start {
        bail!("The start must be in the future and the end must be after the start");
    }
    Ok(EventDraft {
        name: title.to_string(),
        description: description.map(str::to_string),
        location: location.to_string(),
        start,
        end,
        all_day: date.is_some(),
        recurrence: None,
        recurrence_label: None,
    })
}

fn parse_time(value: &str, tz: Tz) -> Result<DateTime<Utc>> {
    if let Ok(time) = DateTime::parse_from_rfc3339(value) {
        return Ok(time.with_timezone(&Utc));
    }
    let naive = NaiveDate::parse_from_str(value, DATE_FORMAT)
        .map(|date| date.and_hms_opt(0, 0, 0).unwrap())
        .or_else(|_| NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M"))
        .with_context(|| {
            format!("Expected a date, local date and time, or RFC 3339 timestamp, got {value:?}")
        })?;
    local_time(naive, tz)
}

fn local_time(time: NaiveDateTime, tz: Tz) -> Result<DateTime<Utc>> {
    tz.from_local_datetime(&time)
        .single()
        .map(|value| value.with_timezone(&Utc))
        .ok_or_else(|| anyhow!("{time} is ambiguous or does not exist in {tz}; supply a timestamp with an explicit offset"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flags_and_positionals() {
        let args: Vec<String> = vec![
            "dentalb",
            "Fix iOS banner",
            "--tag",
            "p0",
            "--tag=in-progress",
            "--body",
            "Check Safari layout",
            "--json",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let parsed = ParsedArgs::parse(&args, &["--body", "--tag"], &["--json"]).unwrap();
        assert_eq!(parsed.positionals, vec!["dentalb", "Fix iOS banner"]);
        assert_eq!(parsed.many("--tag"), &["p0", "in-progress"]);
        assert_eq!(parsed.one("--body"), Some("Check Safari layout"));
        assert!(parsed.has("--json"));
    }

    #[test]
    fn sorts_priorities_sensibly() {
        assert!(
            priority_rank_for_tags(&["🔴 P0 Urgent".into()], false)
                < priority_rank_for_tags(&["🟠 P1 High".into()], false)
        );
        assert!(
            priority_rank_for_tags(&["🟠 P1 High".into()], false)
                < priority_rank_for_tags(&["🟡 P2 Normal".into()], false)
        );
        assert!(
            priority_rank_for_tags(&["🟡 P2 Normal".into()], false)
                < priority_rank_for_tags(&[], false)
        );
        assert!(
            priority_rank_for_tags(&[], false)
                < priority_rank_for_tags(&["🔴 P0 Urgent".into()], true)
        );
    }

    #[test]
    fn sorts_blocked_below_actionable_and_above_closed() {
        let p2_open = task_sort_key(&["🟡 P2 Normal".into()], false);
        let p3_open = task_sort_key(&["⚪ P3 Low".into()], false);
        let p0_blocked = task_sort_key(&["🔴 P0 Urgent".into(), "⏸️ Blocked".into()], false);
        let p2_blocked = task_sort_key(&["🟡 P2 Normal".into(), "⏸️ Blocked".into()], false);
        let p0_closed = task_sort_key(&["🔴 P0 Urgent".into()], true);

        assert!(p2_open < p3_open);
        assert!(p3_open < p0_blocked);
        assert!(p0_blocked < p2_blocked);
        assert!(p2_blocked < p0_closed);
    }

    #[test]
    fn extracts_body_and_last_comment_from_newest_first_messages() {
        let author = crate::discord_todos::DiscordAuthor {
            id: "1".into(),
            username: "klevis".into(),
            global_name: None,
            bot: false,
        };
        let make = |id: &str, content: &str| DiscordMessage {
            id: id.into(),
            channel_id: "100".into(),
            author: author.clone(),
            content: content.into(),
            timestamp: "2026-12-22T00:00:00Z".into(),
            edited_timestamp: None,
            attachments: vec![],
        };

        // Starter post only
        let single = vec![make("100", "Initial body")];
        assert_eq!(
            extract_body_and_last_comment("100", &single),
            (Some("Initial body".into()), None)
        );

        // Starter post + replies (Discord returns newest first)
        let thread = vec![
            make("102", "Latest update"),
            make("101", "Middle note"),
            make("100", "Initial body"),
        ];
        assert_eq!(
            extract_body_and_last_comment("100", &thread),
            (Some("Initial body".into()), Some("Latest update".into()))
        );
    }

    #[test]
    fn default_forum_tags_fit_discord_limit() {
        assert!(crate::discord_todos::DEFAULT_FORUM_TAGS.len() <= 20);
    }
}
