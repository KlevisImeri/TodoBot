use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use reqwest::{multipart, Method};
use serde::{Deserialize, Serialize};

use crate::discord_events::DiscordApi;

pub const CHANNEL_TYPE_TEXT: u8 = 0;
pub const CHANNEL_TYPE_CATEGORY: u8 = 4;
pub const CHANNEL_TYPE_ANNOUNCEMENT: u8 = 5;
pub const CHANNEL_TYPE_PUBLIC_THREAD: u8 = 11;
pub const CHANNEL_TYPE_PRIVATE_THREAD: u8 = 12;
pub const CHANNEL_TYPE_FORUM: u8 = 15;
pub const CHANNEL_TYPE_MEDIA: u8 = 16;

pub const MAX_THREAD_NAME_LEN: usize = 100;
pub const MAX_MESSAGE_LEN: usize = 2000;
pub const MAX_APPLIED_TAGS: usize = 5;
pub const MAX_AVAILABLE_TAGS: usize = 20;

pub const DEFAULT_FORUM_TAGS: &[(&str, &str)] = &[
    ("P0 Urgent", "🔴"),
    ("P1 High", "🟠"),
    ("P2 Normal", "🟡"),
    ("P3 Low", "⚪"),
    ("In Progress", "🔵"),
    ("Blocked", "⏸️"),
    ("Done", "✅"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForumTag {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub moderated: bool,
    #[serde(default)]
    pub emoji_id: Option<String>,
    #[serde(default)]
    pub emoji_name: Option<String>,
}

impl ForumTag {
    pub fn display_label(&self) -> String {
        match self.emoji_name.as_deref().filter(|s| !s.is_empty()) {
            Some(emoji) => format!("{emoji} {}", self.name),
            None => self.name.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ThreadMetadata {
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub archive_timestamp: Option<String>,
    #[serde(default)]
    pub create_timestamp: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuildChannel {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: u8,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub available_tags: Vec<ForumTag>,
    #[serde(default)]
    pub applied_tags: Vec<String>,
    #[serde(default)]
    pub thread_metadata: Option<ThreadMetadata>,
    #[serde(default)]
    pub message_count: Option<u32>,
}

impl GuildChannel {
    pub fn is_forum(&self) -> bool {
        self.kind == CHANNEL_TYPE_FORUM || self.kind == CHANNEL_TYPE_MEDIA
    }

    pub fn is_text_like(&self) -> bool {
        self.kind == CHANNEL_TYPE_TEXT || self.kind == CHANNEL_TYPE_ANNOUNCEMENT
    }

    pub fn is_archived(&self) -> bool {
        self.thread_metadata
            .as_ref()
            .is_some_and(|meta| meta.archived)
    }

    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            CHANNEL_TYPE_TEXT => "text",
            CHANNEL_TYPE_CATEGORY => "category",
            CHANNEL_TYPE_ANNOUNCEMENT => "announcement",
            CHANNEL_TYPE_PUBLIC_THREAD => "public_thread",
            CHANNEL_TYPE_PRIVATE_THREAD => "private_thread",
            CHANNEL_TYPE_FORUM => "forum",
            CHANNEL_TYPE_MEDIA => "media",
            _ => "other",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ActiveThreadsResponse {
    #[serde(default)]
    pub threads: Vec<GuildChannel>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ArchivedThreadsResponse {
    #[serde(default)]
    pub threads: Vec<GuildChannel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordAuthor {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub global_name: Option<String>,
    #[serde(default)]
    pub bot: bool,
}

impl DiscordAuthor {
    pub fn display_name(&self) -> &str {
        self.global_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.username)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordAttachment {
    pub id: String,
    pub filename: String,
    pub url: String,
    #[serde(default)]
    pub content_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordMessage {
    pub id: String,
    pub channel_id: String,
    pub author: DiscordAuthor,
    #[serde(default)]
    pub content: String,
    pub timestamp: String,
    #[serde(default)]
    pub edited_timestamp: Option<String>,
    #[serde(default)]
    pub attachments: Vec<DiscordAttachment>,
}

#[derive(Debug, Serialize)]
pub struct CreateMessagePayload<'a> {
    pub content: &'a str,
}

#[derive(Debug, Serialize)]
struct ForumStarterMessage<'a> {
    content: &'a str,
}

#[derive(Debug, Serialize)]
struct CreateForumThreadPayload<'a> {
    name: &'a str,
    message: ForumStarterMessage<'a>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    applied_tags: Vec<String>,
}

#[derive(Debug, Serialize, Default)]
pub struct ModifyThreadPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpsertForumTag {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub moderated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji_name: Option<String>,
}

impl From<&ForumTag> for UpsertForumTag {
    fn from(tag: &ForumTag) -> Self {
        Self {
            id: Some(tag.id.clone()),
            name: tag.name.clone(),
            moderated: tag.moderated,
            emoji_id: tag.emoji_id.clone(),
            emoji_name: tag.emoji_name.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
struct ModifyForumTagsPayload {
    available_tags: Vec<UpsertForumTag>,
}

#[derive(Debug, Serialize)]
struct RenameChannelPayload<'a> {
    name: &'a str,
}

pub const DEFAULT_FORUM_GUIDELINES: &str = "\
One post = one task.\n\
• Set a priority tag: 🔴 P0 Urgent, 🟠 P1 High, 🟡 P2 Normal, ⚪ P3 Low.\n\
• Track state with 🔵 In Progress / ⏸️ Blocked, and tag ✅ Done + archive when finished.\n\
• Keep screenshots, links, and progress updates inside the task thread.\n\
• If a task has a deadline, create a Discord Scheduled Event and link it in the thread.";

pub const DEFAULT_FORUM_REACTION: &str = "✅";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DefaultReactionEmoji {
    #[serde(default)]
    pub emoji_id: Option<String>,
    #[serde(default)]
    pub emoji_name: Option<String>,
}

#[derive(Debug, Serialize, Default)]
pub struct ConfigureForumPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_reaction_emoji: Option<DefaultReactionEmoji>,
}

#[derive(Debug, Serialize)]
struct CreateGuildChannelPayload<'a> {
    name: &'a str,
    #[serde(rename = "type")]
    kind: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    topic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default_reaction_emoji: Option<DefaultReactionEmoji>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    available_tags: Vec<UpsertForumTag>,
}

impl DiscordApi {
    pub async fn list_channels(&self, guild_id: u64) -> Result<Vec<GuildChannel>> {
        self.request(
            Method::GET,
            &format!("/guilds/{guild_id}/channels"),
            None::<&()>,
        )
        .await
    }

    pub async fn get_channel(&self, channel_id: &str) -> Result<GuildChannel> {
        self.request(Method::GET, &format!("/channels/{channel_id}"), None::<&()>)
            .await
    }

    pub async fn list_active_threads(&self, guild_id: u64) -> Result<Vec<GuildChannel>> {
        let response: ActiveThreadsResponse = self
            .request(
                Method::GET,
                &format!("/guilds/{guild_id}/threads/active"),
                None::<&()>,
            )
            .await?;
        Ok(response.threads)
    }

    pub async fn list_archived_public_threads(
        &self,
        channel_id: &str,
        limit: usize,
    ) -> Result<Vec<GuildChannel>> {
        let clamped = limit.clamp(1, 100);
        let response: ArchivedThreadsResponse = self
            .request(
                Method::GET,
                &format!("/channels/{channel_id}/threads/archived/public?limit={clamped}"),
                None::<&()>,
            )
            .await?;
        Ok(response.threads)
    }

    pub async fn get_messages(
        &self,
        channel_id: &str,
        limit: usize,
    ) -> Result<Vec<DiscordMessage>> {
        let clamped = limit.clamp(1, 100);
        self.request(
            Method::GET,
            &format!("/channels/{channel_id}/messages?limit={clamped}"),
            None::<&()>,
        )
        .await
    }

    pub async fn create_message(&self, channel_id: &str, content: &str) -> Result<DiscordMessage> {
        self.create_message_with_files(channel_id, content, &[])
            .await
    }

    pub async fn create_message_with_files(
        &self,
        channel_id: &str,
        content: &str,
        files: &[String],
    ) -> Result<DiscordMessage> {
        let trimmed = content.trim();
        if trimmed.is_empty() && files.is_empty() {
            bail!("Message content or --file is required");
        }
        if trimmed.chars().count() > MAX_MESSAGE_LEN {
            bail!("Message content must be at most {MAX_MESSAGE_LEN} characters");
        }
        let path = format!("/channels/{channel_id}/messages");
        if files.is_empty() {
            return self
                .request(
                    Method::POST,
                    &path,
                    Some(&CreateMessagePayload { content: trimmed }),
                )
                .await;
        }
        let loaded = load_files(files)?;
        let payload_json = serde_json::to_string(&CreateMessagePayload { content: trimmed })?;
        self.request_multipart(Method::POST, &path, || {
            build_multipart_form(&payload_json, &loaded)
        })
        .await
    }

    pub async fn edit_message(
        &self,
        channel_id: &str,
        message_id: &str,
        content: &str,
    ) -> Result<DiscordMessage> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            bail!("Message content cannot be empty");
        }
        if trimmed.chars().count() > MAX_MESSAGE_LEN {
            bail!("Message content must be at most {MAX_MESSAGE_LEN} characters");
        }
        self.request(
            Method::PATCH,
            &format!("/channels/{channel_id}/messages/{message_id}"),
            Some(&CreateMessagePayload { content: trimmed }),
        )
        .await
    }

    pub async fn delete_message(&self, channel_id: &str, message_id: &str) -> Result<()> {
        self.request_empty(
            Method::DELETE,
            &format!("/channels/{channel_id}/messages/{message_id}"),
            None::<&()>,
        )
        .await
    }

    pub async fn create_forum_thread_with_files(
        &self,
        forum_id: &str,
        name: &str,
        content: &str,
        applied_tags: Vec<String>,
        files: &[String],
    ) -> Result<GuildChannel> {
        let title = name.trim();
        let body = content.trim();
        if title.is_empty() || title.chars().count() > MAX_THREAD_NAME_LEN {
            bail!("Task title must contain 1 to {MAX_THREAD_NAME_LEN} characters");
        }
        if (body.is_empty() && files.is_empty()) || body.chars().count() > MAX_MESSAGE_LEN {
            bail!("Task body must contain 1 to {MAX_MESSAGE_LEN} characters");
        }
        if applied_tags.len() > MAX_APPLIED_TAGS {
            bail!("Discord allows at most {MAX_APPLIED_TAGS} tags per task");
        }
        let payload = CreateForumThreadPayload {
            name: title,
            message: ForumStarterMessage { content: body },
            applied_tags,
        };
        let path = format!("/channels/{forum_id}/threads");
        if files.is_empty() {
            return self.request(Method::POST, &path, Some(&payload)).await;
        }
        let loaded = load_files(files)?;
        let payload_json = serde_json::to_string(&payload)?;
        self.request_multipart(Method::POST, &path, || {
            build_multipart_form(&payload_json, &loaded)
        })
        .await
    }

    pub async fn rename_channel(&self, channel_id: &str, new_name: &str) -> Result<GuildChannel> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 100 {
            bail!("Channel name must contain 1 to 100 characters");
        }
        self.request(
            Method::PATCH,
            &format!("/channels/{channel_id}"),
            Some(&RenameChannelPayload { name: trimmed }),
        )
        .await
    }

    pub async fn delete_channel(&self, channel_id: &str) -> Result<()> {
        self.request_empty(
            Method::DELETE,
            &format!("/channels/{channel_id}"),
            None::<&()>,
        )
        .await
    }

    pub async fn delete_forum_thread(
        &self,
        guild_id: u64,
        thread_id: &str,
    ) -> Result<GuildChannel> {
        if thread_id.is_empty() || !thread_id.bytes().all(|byte| byte.is_ascii_digit()) {
            bail!("Expected a numeric forum thread ID, got {thread_id:?}");
        }

        let thread = self.get_channel(thread_id).await?;
        let (CHANNEL_TYPE_PUBLIC_THREAD, Some(parent_id)) =
            (thread.kind, thread.parent_id.as_deref())
        else {
            bail!("{thread_id} is not a forum task in this server");
        };
        let channels = self.list_channels(guild_id).await?;
        if !channels
            .iter()
            .any(|channel| channel.id == parent_id && channel.is_forum())
        {
            bail!("{thread_id} is not a forum task in this server");
        }

        self.delete_channel(&thread.id).await?;
        Ok(thread)
    }

    pub async fn modify_thread(
        &self,
        thread_id: &str,
        payload: &ModifyThreadPayload,
    ) -> Result<GuildChannel> {
        if let Some(name) = &payload.name {
            let trimmed = name.trim();
            if trimmed.is_empty() || trimmed.chars().count() > MAX_THREAD_NAME_LEN {
                bail!("Task title must contain 1 to {MAX_THREAD_NAME_LEN} characters");
            }
        }
        if let Some(tags) = &payload.applied_tags {
            if tags.len() > MAX_APPLIED_TAGS {
                bail!("Discord allows at most {MAX_APPLIED_TAGS} tags per task");
            }
        }
        self.request(
            Method::PATCH,
            &format!("/channels/{thread_id}"),
            Some(payload),
        )
        .await
    }

    pub async fn set_forum_tags(
        &self,
        forum_id: &str,
        available_tags: Vec<UpsertForumTag>,
    ) -> Result<GuildChannel> {
        if available_tags.len() > MAX_AVAILABLE_TAGS {
            bail!("Discord allows at most {MAX_AVAILABLE_TAGS} tags per forum channel");
        }
        self.request(
            Method::PATCH,
            &format!("/channels/{forum_id}"),
            Some(&ModifyForumTagsPayload { available_tags }),
        )
        .await
    }

    pub async fn configure_forum(
        &self,
        forum_id: &str,
        payload: &ConfigureForumPayload,
    ) -> Result<GuildChannel> {
        if let Some(topic) = &payload.topic {
            if topic.chars().count() > 4096 {
                bail!("Forum post guidelines must be at most 4096 characters");
            }
        }
        self.request(
            Method::PATCH,
            &format!("/channels/{forum_id}"),
            Some(payload),
        )
        .await
    }

    pub async fn create_forum_channel(
        &self,
        name: &str,
        guild_id: u64,
        parent_id: Option<String>,
        available_tags: Vec<UpsertForumTag>,
        with_defaults: bool,
    ) -> Result<GuildChannel> {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 100 {
            bail!("Forum name must contain 1 to 100 characters");
        }
        let (topic, default_reaction_emoji) = if with_defaults {
            (
                Some(DEFAULT_FORUM_GUIDELINES.to_string()),
                Some(DefaultReactionEmoji {
                    emoji_id: None,
                    emoji_name: Some(DEFAULT_FORUM_REACTION.to_string()),
                }),
            )
        } else {
            (None, None)
        };
        self.request(
            Method::POST,
            &format!("/guilds/{guild_id}/channels"),
            Some(&CreateGuildChannelPayload {
                name: trimmed,
                kind: CHANNEL_TYPE_FORUM,
                parent_id,
                topic,
                default_reaction_emoji,
                available_tags,
            }),
        )
        .await
    }
}

fn load_files(paths: &[String]) -> Result<Vec<(String, Vec<u8>)>> {
    let mut loaded = Vec::with_capacity(paths.len());
    for raw in paths {
        let path = Path::new(raw);
        let bytes = std::fs::read(path)
            .with_context(|| format!("Failed to read attachment file {raw:?}"))?;
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("attachment.bin")
            .to_string();
        loaded.push((filename, bytes));
    }
    Ok(loaded)
}

fn build_multipart_form(
    payload_json: &str,
    files: &[(String, Vec<u8>)],
) -> Result<multipart::Form> {
    let mut form = multipart::Form::new().part(
        "payload_json",
        multipart::Part::text(payload_json.to_string())
            .mime_str("application/json")
            .context("invalid json mime")?,
    );
    for (idx, (filename, bytes)) in files.iter().enumerate() {
        let part = multipart::Part::bytes(bytes.clone()).file_name(filename.clone());
        form = form.part(format!("files[{idx}]"), part);
    }
    Ok(form)
}

pub fn channel_url(guild_id: u64, channel_id: &str) -> String {
    format!("https://discord.com/channels/{guild_id}/{channel_id}")
}

pub fn normalize_label(input: &str) -> String {
    input
        .chars()
        .filter(|ch| ch.is_alphanumeric() || ch.is_whitespace() || *ch == '-' || *ch == '_')
        .map(|ch| {
            if ch == '-' || ch == '_' {
                ' '
            } else {
                ch.to_ascii_lowercase()
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn resolve_forum<'a>(channels: &'a [GuildChannel], query: &str) -> Result<&'a GuildChannel> {
    let trimmed = query.trim().trim_start_matches('#');
    let forums: Vec<&GuildChannel> = channels.iter().filter(|ch| ch.is_forum()).collect();
    if forums.is_empty() {
        bail!("No forum channels found in this server");
    }

    if let Some(found) = forums.iter().find(|ch| ch.id == trimmed) {
        return Ok(*found);
    }

    let needle = trimmed.to_ascii_lowercase();
    let exact: Vec<&GuildChannel> = forums
        .iter()
        .copied()
        .filter(|ch| ch.name.to_ascii_lowercase() == needle)
        .collect();
    if exact.len() == 1 {
        return Ok(exact[0]);
    }

    let norm_needle = normalize_label(trimmed);
    let normalized: Vec<&GuildChannel> = forums
        .iter()
        .copied()
        .filter(|ch| normalize_label(&ch.name) == norm_needle)
        .collect();
    if normalized.len() == 1 {
        return Ok(normalized[0]);
    }

    let names = forums
        .iter()
        .map(|ch| format!("{} ({})", ch.name, ch.id))
        .collect::<Vec<_>>()
        .join(", ");
    Err(anyhow!(
        "Forum {query:?} not found. Available forums: {names}"
    ))
}

pub fn resolve_channel<'a>(channels: &'a [GuildChannel], query: &str) -> Result<&'a GuildChannel> {
    let trimmed = query.trim().trim_start_matches('#');
    let candidates: Vec<&GuildChannel> = channels
        .iter()
        .filter(|ch| ch.is_text_like() || ch.is_forum())
        .collect();

    if let Some(found) = candidates.iter().find(|ch| ch.id == trimmed) {
        return Ok(*found);
    }

    let needle = trimmed.to_ascii_lowercase();
    let exact_text: Vec<&GuildChannel> = candidates
        .iter()
        .copied()
        .filter(|ch| ch.is_text_like() && ch.name.to_ascii_lowercase() == needle)
        .collect();
    if exact_text.len() == 1 {
        return Ok(exact_text[0]);
    }

    let exact: Vec<&GuildChannel> = candidates
        .iter()
        .copied()
        .filter(|ch| ch.name.to_ascii_lowercase() == needle)
        .collect();
    if exact.len() == 1 {
        return Ok(exact[0]);
    }

    let names = candidates
        .iter()
        .map(|ch| format!("#{} ({}, {})", ch.name, ch.kind_label(), ch.id))
        .collect::<Vec<_>>()
        .join(", ");
    Err(anyhow!(
        "Channel {query:?} not found. Available channels: {names}"
    ))
}

pub fn resolve_category<'a>(channels: &'a [GuildChannel], query: &str) -> Result<&'a GuildChannel> {
    let trimmed = query.trim();
    let categories: Vec<&GuildChannel> = channels
        .iter()
        .filter(|ch| ch.kind == CHANNEL_TYPE_CATEGORY)
        .collect();

    if let Some(found) = categories.iter().find(|ch| ch.id == trimmed) {
        return Ok(*found);
    }

    let needle = normalize_label(trimmed);
    let exact: Vec<&GuildChannel> = categories
        .iter()
        .copied()
        .filter(|ch| normalize_label(&ch.name) == needle)
        .collect();
    if exact.len() == 1 {
        return Ok(exact[0]);
    }

    let names = categories
        .iter()
        .map(|ch| format!("{} ({})", ch.name, ch.id))
        .collect::<Vec<_>>()
        .join(", ");
    Err(anyhow!(
        "Category {query:?} not found. Available categories: {names}"
    ))
}

pub fn resolve_tag<'a>(tags: &'a [ForumTag], query: &str) -> Result<&'a ForumTag> {
    let trimmed = query.trim();
    if tags.is_empty() {
        bail!("This forum has no tags configured. Run `todobot tags <forum> --init` to create default tags.");
    }

    if let Some(tag) = tags.iter().find(|t| t.id == trimmed) {
        return Ok(tag);
    }

    let lower = trimmed.to_ascii_lowercase();
    if let Some(tag) = tags.iter().find(|t| {
        t.name.to_ascii_lowercase() == lower || t.display_label().to_ascii_lowercase() == lower
    }) {
        return Ok(tag);
    }

    let norm = normalize_label(trimmed);
    if !norm.is_empty() {
        let exact_norm: Vec<&ForumTag> = tags
            .iter()
            .filter(|t| normalize_label(&t.name) == norm)
            .collect();
        if exact_norm.len() == 1 {
            return Ok(exact_norm[0]);
        }

        let token_matches: Vec<&ForumTag> = tags
            .iter()
            .filter(|t| {
                let tn = normalize_label(&t.name);
                tn.split_whitespace().any(|word| word == norm) || tn.starts_with(&norm)
            })
            .collect();
        if token_matches.len() == 1 {
            return Ok(token_matches[0]);
        }
        if token_matches.len() > 1 {
            let names = token_matches
                .iter()
                .map(|t| t.display_label())
                .collect::<Vec<_>>()
                .join(", ");
            bail!("Tag {query:?} is ambiguous; matches: {names}");
        }
    }

    let available = tags
        .iter()
        .map(|t| t.display_label())
        .collect::<Vec<_>>()
        .join(", ");
    Err(anyhow!(
        "Tag {query:?} not found. Available tags: {available}"
    ))
}

pub fn merge_default_tags(existing: &[ForumTag]) -> Vec<UpsertForumTag> {
    let mut merged: Vec<UpsertForumTag> = existing.iter().map(UpsertForumTag::from).collect();
    for (name, emoji) in DEFAULT_FORUM_TAGS {
        let target_norm = normalize_label(name);
        let exists = existing
            .iter()
            .any(|tag| normalize_label(&tag.name) == target_norm);
        if !exists && merged.len() < MAX_AVAILABLE_TAGS {
            merged.push(UpsertForumTag {
                id: None,
                name: (*name).to_string(),
                moderated: false,
                emoji_id: None,
                emoji_name: Some((*emoji).to_string()),
            });
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn sample_tags() -> Vec<ForumTag> {
        vec![
            ForumTag {
                id: "1".into(),
                name: "P0 Urgent".into(),
                moderated: false,
                emoji_id: None,
                emoji_name: Some("🔴".into()),
            },
            ForumTag {
                id: "2".into(),
                name: "In Progress".into(),
                moderated: false,
                emoji_id: None,
                emoji_name: Some("🔵".into()),
            },
            ForumTag {
                id: "3".into(),
                name: "Done".into(),
                moderated: false,
                emoji_id: None,
                emoji_name: Some("✅".into()),
            },
        ]
    }

    #[test]
    fn resolves_tags_flexibly() {
        let tags = sample_tags();
        assert_eq!(resolve_tag(&tags, "1").unwrap().id, "1");
        assert_eq!(resolve_tag(&tags, "p0").unwrap().id, "1");
        assert_eq!(resolve_tag(&tags, "urgent").unwrap().id, "1");
        assert_eq!(resolve_tag(&tags, "🔴 P0 Urgent").unwrap().id, "1");
        assert_eq!(resolve_tag(&tags, "in-progress").unwrap().id, "2");
        assert_eq!(resolve_tag(&tags, "done").unwrap().id, "3");
        assert!(resolve_tag(&tags, "nonexistent").is_err());
    }

    #[test]
    fn merges_default_tags_without_duplicating_existing() {
        let existing = sample_tags();
        let merged = merge_default_tags(&existing);
        assert_eq!(merged.len(), DEFAULT_FORUM_TAGS.len());
        assert_eq!(merged[0].id.as_deref(), Some("1"));
        assert!(merged.iter().any(|t| t.name == "P1 High" && t.id.is_none()));
    }

    #[tokio::test]
    async fn creates_and_updates_forum_thread() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/channels/900/threads"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "id": "901",
                "type": 11,
                "name": "Fix iOS cookie",
                "parent_id": "900",
                "applied_tags": ["1"]
            })))
            .mount(&server)
            .await;

        Mock::given(method("PATCH"))
            .and(path("/channels/901"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "901",
                "type": 11,
                "name": "Fix iOS cookie",
                "parent_id": "900",
                "applied_tags": ["3"],
                "thread_metadata": { "archived": true, "locked": false }
            })))
            .mount(&server)
            .await;

        let api = DiscordApi::with_base_url("token", server.uri());
        let created = api
            .create_forum_thread_with_files(
                "900",
                "Fix iOS cookie",
                "Details",
                vec!["1".into()],
                &[],
            )
            .await
            .unwrap();
        assert_eq!(created.id, "901");

        let updated = api
            .modify_thread(
                "901",
                &ModifyThreadPayload {
                    name: None,
                    applied_tags: Some(vec!["3".into()]),
                    archived: Some(true),
                },
            )
            .await
            .unwrap();
        assert!(updated.is_archived());
    }
}
