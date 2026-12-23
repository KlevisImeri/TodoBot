# TodoBot

CLI for managing personal Discord forum todos, channel notes, and scheduled calendar events (including `.ics` imports) directly via the Discord REST API — no background bot daemon or Docker container required.

## Discord setup

1. Create an application at <https://discord.com/developers/applications>.
2. Open **Bot**, turn ON **Message Content Intent**, and copy the token.
3. Invite the bot to your personal server and grant it permissions (for a private 1-person server, giving the bot role **Administrator** covers channels, forums, threads, attachments, and scheduled events).
4. If the Events tab or Forum channels do not appear, enable Community in Server Settings.

## Configuration

Put the bot token in `.env` (or `~/.config/todobot/.env` for global use from any directory):

```env
DISCORD_TOKEN=...
```

Optional defaults live in `src/config.rs`:

```rust
pub const PREFERRED_GUILD_ID: Option<u64> = None; // auto-detect one guild
pub const DEFAULT_TIMEZONE: &str = "Europe/Zurich";
```

- **Guild:** with `PREFERRED_GUILD_ID = None`, the CLI targets whichever server the bot belongs to. If it is in more than one server, set the ID.
- **Timezone:** used for local dates/times and floating (timezone-less) `.ics` values.

## Install

### RPM (Fedora / DNF)

Install or upgrade directly from the latest GitHub Release:

```sh
sudo dnf install https://github.com/KlevisImeri/TodoBot/releases/latest/download/todobot.x86_64.rpm
```

This installs `/usr/bin/todobot` (and `/usr/share/licenses/todobot/LICENSE`). Then link your bot token so `todobot` works from any directory:

```sh
mkdir -p ~/.config/todobot
ln -sf "$(pwd)/.env" ~/.config/todobot/.env
```

To upgrade after a new release:

```sh
sudo dnf upgrade https://github.com/KlevisImeri/TodoBot/releases/latest/download/todobot.x86_64.rpm
```

### From source

```sh
cargo install --path . --locked
```

## CLI usage

Most commands support `--json` for scripts and AI agents.

```sh
todobot --help
todobot channels                                   # list text and forum channels
todobot channel delete <channel>                   # delete a text or forum channel
todobot forums                                     # list forums and their tags
todobot forum create <name> [--category "Todo's"] [--init-tags]
todobot forum rename <forum> <new-name>            # rename a forum channel
todobot forum configure <forum> --default          # set post guidelines and default reaction emoji
todobot forum delete <forum>                       # delete a forum channel
todobot tags --init-all                            # add default emoji priority/status tags to all forums
todobot list [forum] [--tag p0] [--exclude-tag blocked] [--closed|--all] [--no-body]  # list tasks with tags & body (Blocked sorted below actionable)
todobot show <thread-id>                           # inspect a task and its messages
todobot add <forum> "Title" --tag p1 --body "..." [--file img.png]
todobot update <thread-id> --add-tag "in progress" --comment "Started"
todobot done <thread-id> --comment "Finished"      # tag Done and archive thread
todobot reopen <thread-id>                         # unarchive thread
todobot delete <thread-id>                         # permanently delete a forum task
todobot read <channel> [--limit 25]                # read a text channel (e.g. general, to-call)
todobot post <channel> "Message" [--file img.png]  # post to a text channel or thread
todobot message edit <channel> <msg-id> "New text" # edit a message authored by TodoBot
todobot message delete <channel> <msg-id>          # delete a message in a channel or thread
todobot event list                                 # list scheduled events
todobot event create 'Project check-in' 2027-01-12T14:00
todobot event create 'Submission deadline' 2027-01-15 - 'Discord' 'Submit by Friday.'
todobot event import calendar.ics                  # import a local .ics file
todobot event delete <event-id>
```

`todobot create ...` remains an alias for `todobot event create ...`. A date alone runs
from local midnight to the next midnight. A time with no end defaults to one
hour. Dates and times without an offset use `Europe/Zurich`. Use `-` in the
end position to keep the default while supplying a location or description.

## Recurrence support (`.ics` import)

Mapped to Discord's recurrence rules:

- weekly on one weekday
- every other week
- daily on Discord's supported weekday sets (for example Mon–Fri)
- monthly on the 1st–5th weekday (for example the 4th Wednesday)
- yearly on a month/day

Not representable by Discord, so only the next occurrence is created:

- `COUNT` / `UNTIL`
- monthly by day-of-month
- weekly on multiple weekdays
- `RDATE` / `EXDATE` exceptions
- unsupported intervals and frequencies

## Packaging, Releases & Tests

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo xtask package                      # builds target/rpm/todobot.<arch>.rpm locally
cargo xtask install-rpm                  # builds RPM and installs/upgrades via sudo dnf
cargo xtask deploy patch                 # checks, bumps, builds RPM, tags, pushes, publishes Release
cargo xtask deploy minor                 # same, minor bump (0.1.0 -> 0.2.0)
cargo xtask deploy major                 # same, major bump
```
