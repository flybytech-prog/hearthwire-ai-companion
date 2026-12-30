# Privacy

Hearthwire reads existing local sign-in state only for providers the user tracks
and that are detected as installed. Credentials are sent only to the matching
provider's first-party OAuth and usage endpoints. The helper never follows
HTTP redirects: a 3xx from a provider is reported as a failed request
(`invalid-response`), so a token is never sent on to the redirect's address.
The widget always starts the helper as `python3 -P -m hearthwire`, so
Python doesn't load modules from Plasma's working folder.

The helper does not print or log access tokens, refresh tokens, API keys,
credential fingerprints, or raw provider responses. Its JSON output contains
only display metadata, quota percentages, billing summaries, plan names, and
timestamps.

Provider names, plan names, captions, error messages and billing amounts in
the Usage tab, the panel tooltip and the settings page are shown as plain
text only. Text such as `<img src="...">` in a provider's reply appears
literally and can't make the widget load an image or a link.

In the widget, usage snapshots, stale readings, and rate-limit cooldowns live
in the Plasma widget process and disappear when Plasma restarts. The helper
also keeps Claude Code's read pace in a file, usually in your runtime folder,
which is cleared at log-out (see below). The 2.0 helper keeps Antigravity's pace there
too, and each account's last good numbers on disk, where they stay after
log-out (see [Files the 2.0 helper keeps](#files-the-20-helper-keeps)).
Hearthwire does not read local chat transcripts. The widget keeps no usage
history unless you turn on **Usage history** (off by default; see
[Usage history](#usage-history)). The one other exception is the Omarchy
app's opt-in "usage written to disk" (off by default; see
[Usage written to disk](#usage-written-to-disk-opt-in)).

Usage notifications (**Settings → General → Usage → Notifications**, off by
default) are sent to Plasma's notification server through KDE's notification
library as the `hearthwire` application. Each one names a provider, a plan
(for example "Claude Code" and "Weekly") and a whole percentage left, nothing
else: no account, plan name from the provider, error text or link, and no
buttons. Plasma may keep it in its notification history like any other
notification. They can be muted or changed under **System Settings →
Notifications → Hearthwire**, which saves that choice in
`~/.config/hearthwire.notifyrc`. Which plans already notified is kept only
in the widget's memory, so after a Plasma restart the first reading counts
as a starting point again and never notifies. `scripts/install.sh` installs
`hearthwire.notifyrc` to `${XDG_DATA_HOME:-~/.local/share}/knotifications6/`
so the two events appear in System Settings; it holds names and settings
only.

The usage settings are stored like every other widget setting: in plain
text in `~/.config/plasma-org.kde.plasma.desktop-appletsrc`, which is often
readable by other users (mode `0644`). They hold provider and reading ids
from the built-in catalog, choices and percentages only; never a credential,
an account, a plan name, a reading or an error from a provider.

| Setting | Where it is set | What it contains |
| --- | --- | --- |
| `trackedProviders` | AI Provider Settings → Track | The tracked provider ids, for example `["claude","codex"]` |
| `providerMetrics` | AI Provider Settings → reading boxes | The readings the Usage tab shows per provider, for example `{"claude":["session","weekly"]}`; a provider left out (the default, `{}`) shows all its readings |
| `providerOrder` | AI Provider Settings → Move up / Move down | The provider order, for example `["codex","claude"]`; empty (the default) is the built-in order |
| `usageCompact` | AI Provider Settings → Layout: Compact | `true` or `false` (the default) |
| `usageWarnPercent`, `usageCriticalPercent` | AI Provider Settings → Warning / Critical color from | Percent used in steps of 5: warning 50 to 90 (60 by default), critical 55 to 95 (85 by default); the page shows them as left or used, like General → Display |
| `usageNormalColor`, `usageWarnColor`, `usageCriticalColor` | AI Provider Settings → the color boxes | A color such as `#e07b1a`, or empty (the default) for the default color (an empty Critical box uses a custom Warning color if there is one); anything else is read as empty |
| `configSchemaVersion` | Written by the widget | The settings format, now `3`; it makes the upgrade step above run once |
| `tooltipShowsUsage` | AI Provider Settings → Hover popup | `true` (the default) or `false`. (An older `tooltipShowsReset` entry is no longer read.) |
| `tooltipMetrics` | AI Provider Settings → Hover popup → Readings | The hover popup's own readings, for example `{"claude":["session","weekly"]}`, or empty (the default) for Same as the Usage tab. On the first start after the upgrade that made the reading boxes filter the Usage tab, a saved `providerMetrics` choice moves here (unless this already had one), and `providerMetrics` becomes `{}` |
| `usageMode` | General → Display, or the popup's Left / Used | `remaining` (the default) or `used` |
| `refreshInterval` | General → Refresh every | Seconds: 60, 300 (the default), 900, 1800 or 3600 |
| `alertLowEnabled`, `alertLowPercent`, `alertResetEnabled` | General → Notifications | On/off and a percentage left (20 by default) |
| `panelRing` | AI Provider Settings → Hover popup → Usage ring | `auto` (the default), `off`, or a catalog provider and reading id such as `claude.weekly` (never `extra_usage`); anything else is read as `auto` |
| `middleClickOpens` | General → Popup → Middle-click opens | `refresh` (the default), `usage`, `ollama`, or a web chat site id such as `claude`; anything else is read as `refresh` |
| `usageHistoryEnabled` | General → Privacy → Usage history | `true` or `false` (the default) |
| `usageHistoryClearOwed` | Written by the widget | `true` while turning Usage history off still has to delete the stored history, else `false` (the default) |
| `chatProfileLayout` | Written by the widget | `0` (the default: the old shared chat profile, or a new install), `1` (moved to one profile per site; the Chat tab's one-time notice still shows), or `2` (done). It makes the [move to one profile per site](#one-profile-per-site-the-one-time-move) run once |
| `chatPendingSiteClears` | Written by the widget | Which chat sites still owe the delete of a **Clear <site> data** with saved sign-ins, so a failed delete is retried and the site stays closed even after a Plasma restart: chat site ids separated by commas, for example `claude,gemini`, never a path, an address or a sign-in; empty (the default) when none. Anything in it that isn't a site id is ignored |
| `chatUserSites` | Chat → Add site…, Edit, Remove | The sites you added: for each one an id (`user-` and 8 random hex digits, never made from the name or address), the name and the address you typed, for example `[{"id":"user-3fa9c01b","name":"Le Chat","url":"https://chat.example.org/"}]`; `[]` (the default) when none. Nothing else is stored for a site: its hosts and whether it is local are worked out from the address each time. A value the widget can't read whole is shown as far as it is valid, and never deletes anything |
| `chatSiteOrder` | Chat → ↑ ↓ | The order of the chat sites (built-in and added ids and `ollama`), for example `["user-3fa9c01b","claude","ollama"]`; empty (the default) is the built-in order with added sites after the built-ins and Ollama last |

In the 1.x helper, Antigravity is the one provider that requires a derived
access-token cache because its Secret Service entry can contain only a refresh
token. That cache is written to
`$XDG_CACHE_HOME/hearthwire/antigravity-auth.json` (falling back to
`~/.cache`) with mode `0600`. It contains a short-lived access token, expiry,
and a SHA-256 refresh-token fingerprint. It never contains the refresh token.
When upgrading from the previous release, `scripts/install.sh` deletes the old
cache files in `$XDG_CACHE_HOME/ai-usage-kde/`; a manual `pip` install leaves
them in place until you remove that directory yourself.

The 2.0 helper keeps no Antigravity cache. It reads Antigravity only through
the official `agy` CLI, and every 2.0 usage run deletes `antigravity-auth.json`
and its temporary files (`.antigravity-auth.json.<32 hex>.tmp`) from
`$XDG_CACHE_HOME/hearthwire/`, by those exact names only. While `agy` runs,
its HOME is a private scratch folder in `$XDG_RUNTIME_DIR/hearthwire/`
(mode `0700`, named `agy-<pid>-<n>`). The helper puts only this in it: a
link to agy's own `~/.gemini/antigravity-cli`, do-nothing stand-ins for the
programs that open a web page (`xdg-open`, `gio`, `kde-open`, `kde-open5`,
`sensible-browser`, `x-www-browser`, `www-browser`) and, only with the
session-bus setting below and only when you have agy's (empty) marker
`~/.gemini/antigravity-unified-session`, an empty private (`0600`) stand-in
file of that name, made new by the helper (never a link to your marker).
agy's own temporary, cache and settings files land in that folder too, since
its HOME, TMPDIR and XDG folders point there. The folder, with all of it, is
deleted after the run (or by a later run, when the helper was killed); the
link is removed as a link, and agy's own folder is never entered. The
helper reads no file in agy's folder and never opens, links or writes your
marker; it only looks whether it is there. agy's own output (stdout and stderr) is
read into memory only, never printed or stored.

agy writes into its own folder through that link on every run, as it does
when you run it yourself: a lab check of agy 1.6.0 saw one new file of about
270 bytes per run (`implicit/<id>.pb`, its record of the `/usage` turn), plus
writes to its conversation database (`conversation_summaries.db`) and its
state files. Hearthwire never removes or prunes them (it never opens that
folder). So that this does not grow with the widget's refresh interval, the
helper runs agy at most once every 5 minutes; in between it returns the last
reading. At that pace the folder gains at most about 290 small files a day
while the widget runs; agy's own tools are the way to clear them.

The session bus ("Let Antigravity use the session bus", off by default; for
now the helper option `--session-bus=antigravity`, the widget and the app get
the setting with the 2.0 frontends): a sign-in made on a desktop is kept in
your keyring, and agy can read it only over the session bus. With the setting
on, agy gets the helper's own session bus address (only a socket of yours in
your runtime folder) and so can reach desktop services on the bus as any
program you run can, among them the keyring item agy keeps for itself
(`service=gemini`). With it off (the default), agy gets no bus, and a keyring
sign-in reads as "Not logged in" with a hint to this setting. With it on but a
bus address the helper does not accept, agy also runs without a bus, and a
keyring sign-in reads as "Antigravity could not use the session bus."

The 2.0 helper also reads Omarchy's account registry,
`$XDG_STATE_HOME/omarchy/agents/accounts/<claude|codex|grok>.json`
(read only): it takes only each account's folder paths and label, never a
token, an email or a plan. While it reads a registry it holds a shared lock
on Omarchy's registry lock next to it (`accounts/.claude.lock`, `.codex.lock`,
`.grok.lock`; opened read-only, never created), as Omarchy's own Claude usage
collector does; for Claude it keeps that lock while it reads the local
sign-in files of the run, and lets it go before any request. While another
process (an account switch, for example) holds the lock exclusively for more
than 5 seconds, or when the lock file is not a regular file of yours, those
accounts are not read in that run and nothing is sent for them: their last
good numbers are shown, marked stale, and one with no saved numbers is left
out (unless it would be the provider's only card). A registry of fewer than 2
usable accounts is ignored, as Omarchy does. To find it and Grok's own
folder, the login-shell capture also reads `XDG_STATE_HOME` and `GROK_HOME`.

The 2.0 helper writes no other tool's credential file or keyring item (it
refreshes nothing, see
[Provider contracts](provider-contracts.md#read-only-by-default)). In the 1.x
helper, when a credential file is a symlink, refreshed credentials are written
to the file it points to with mode `0600`, and only if that file already
exists, is a regular file, and is owned by the current user.

To keep two helper runs from refreshing the same token, the 1.x helper creates
empty lock files named `<provider>.lock` in `$XDG_RUNTIME_DIR/hearthwire/`
(falling back to `<temp dir>/hearthwire-<uid>/` when `XDG_RUNTIME_DIR` is
unset, relative, or not a folder owned by you and closed to everyone else).
The directory is mode
`0700` and each file is mode `0600`. The files hold no data; only their
advisory lock is used. Claude Code's paced reads (task 030) take turns under
`claude.read.lock` in the same directory. The 2.0 helper makes no refresh
lock files (it refreshes nothing) and has no temp-folder fallback; its read
locks and pace files are listed in
[Files the 2.0 helper keeps](#files-the-20-helper-keeps).

Antigravity's pace (at most one `agy` run every 5 minutes) is kept the same
way, in `antigravity-<key>-pacing.json` with `antigravity-<key>.read.lock` in
that directory: the last reading, when the next run may happen, how many
`429`s came in a row, whether the session-bus setting was on and agy got the
bus and, with the bus, whether agy's marker
`~/.gemini/antigravity-unified-session` was there (so a sign-in or sign-out
ends the wait). It never holds a token, agy's output, a file path or an
account name.

Claude Code's read pace is kept in `claude-pacing.json` in that directory
(mode `0600`; the 2.0 helper keeps one per account, `claude-<key>-pacing.json`
with `claude-<key>.read.lock`, with the same contents plus the account key and
no fallback folder), so the widget, the app and manual refreshes together read
Claude at most once per 15 minutes. It holds the last Claude reading field by
field (plan, windows with their percent and reset time, the extra-usage
amount), when the next read may happen, how many `429`s came in a row, and the
credentials file's inode, modification time and size (to notice a new
sign-in). It never holds a token, a raw response, a file path or an account
name. It is usually in the runtime folder, which is cleared at log-out; in the
temp-folder fallback it stays until that folder is cleaned. Deleting it only
allows the next read at once. In 1.x it is written as a new file that
replaces whatever is at its name, never through a link; the 2.0 helper leaves
a link at that name alone and keeps no pace until it is gone. Both ignore a
non-file there (a link, a pipe, a folder) when reading.

To find CLIs and profile directories, the 1.x helper may start the user's
login shell once per run. That shell prints only the allow-listed variables
`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `XDG_CACHE_HOME`, `XDG_CONFIG_HOME`,
`XDG_DATA_HOME`, and `PATH`. In 1.x the values stay in memory and are never
cached to disk. The 2.0 helper captures 8 names: those 6 plus `GROK_HOME` and
`XDG_STATE_HOME`. It keeps what the shell printed for 10 minutes in
`$XDG_RUNTIME_DIR/hearthwire/login-env.json` (mode `0600`, in the runtime
folder, which is cleared at log-out; without a private runtime folder nothing
is kept), so it does not start the shell on every run. That file holds no
secrets: the values of those 8 names (folders and the search path), when they
were captured, and what they are checked against: your shell's path, your home
folder, and the names, modification times and sizes of the shell's start files.
It is used again only while those are unchanged; delete it to make the next run
ask the shell again. The login shell runs your own profile, so tools it starts may update
their own caches as they do in any new terminal (a lab check saw zoxide's
`~/.cache/omarchy/bash/zoxide.bash` and mise's `~/.local/state/mise/` being
written); Hearthwire itself writes nothing there.

Hearthwire makes no network requests other than to the tracked providers'
endpoints and the chat websites you open, plus whatever those sites load, and,
if you use the built-in Ollama chat, requests over loopback to the Ollama
server on this computer. No analytics or telemetry are collected. In 2.0 the
Antigravity requests are agy's own (it talks to Google as when you run it);
the helper sends nothing for Antigravity.

The project's `.claude/` folder (local development notes and settings) is never
part of the repository or of the packages.

## Files the 2.0 helper keeps

Every folder the 2.0 helper makes is mode `0700` and every file it writes
`0600`, except the do-nothing stand-ins in agy's scratch folder (`0700`, so
they can run). It writes a file as a new file that replaces the old name,
never through a link, and ignores (never follows or uses) a link, a file of
another user, or a file others can write at one of these names. None of the
helper's own files holds a token, a refresh-token fingerprint, a raw provider
response, an email or an account name; of them, only `login-env.json` holds
paths (the captured folders and search path, and your shell and home folder,
see above), and the scratch folder's link points at agy's folder. What agy
itself writes into the scratch folder is agy's; it is deleted with the
folder. `<key>` is the account key:
12 hex digits of a SHA-256 over the account's folder path, not the path
itself.

| File | Where | What it holds | How long |
| --- | --- | --- | --- |
| `<provider>-<key>.json` | `$XDG_CACHE_HOME/hearthwire/limits/` (else `~/.cache/hearthwire/limits/`) | The last good reading of one account: the plan name, each window's id, caption, percent used and reset time, the billing figure, and when it was measured. It is written only after a good reading newer than the stored one. Within 15 seconds a run uses it in place of a new request, and a v3 reading after a failed check shows these numbers marked stale (a rate limit within 15 minutes of the reading shows them as current) | Until you delete it; the cache folder stays after log-out. Deleting it only loses the stale numbers |
| `claude-<key>-pacing.json`, `antigravity-<key>-pacing.json` | `$XDG_RUNTIME_DIR/hearthwire/` | The read pace of one account (see above): the last reading field by field, when the next read may happen, how many `429`s came in a row, and the sign-in stamp (Claude: the credentials file's inode, modification time and size; Antigravity: the session-bus setting and marker state) | Cleared at log-out with the runtime folder. Deleting it only allows the next read at once |
| `claude-<key>.read.lock`, `antigravity-<key>.read.lock` | `$XDG_RUNTIME_DIR/hearthwire/` | Nothing; only its advisory lock is used, so two runs take turns | Cleared at log-out |
| `login-env.json` | `$XDG_RUNTIME_DIR/hearthwire/` | The login-shell capture (see above): the values of 8 names, when they were captured, and what they are checked against | Used for 10 minutes; cleared at log-out |
| `agy-<pid>-<n>/` | `$XDG_RUNTIME_DIR/hearthwire/` | agy's scratch folder during one run (see above): `home/` (agy's HOME), `tmp/` (its TMPDIR), `bin/` with the seven `0700` do-nothing stand-ins, the link `home/.gemini/antigravity-cli` to agy's own folder and, only when agy gets the session bus and you have agy's marker, the empty `0600` stand-in `home/.gemini/antigravity-unified-session`; plus whatever agy writes there itself | Deleted after the run, or by the next agy run when the helper was killed |

The runtime folder is used only when `$XDG_RUNTIME_DIR` is a real folder of
yours with mode `0700`. Without one there is no pace, no capture cache and
no agy run (Antigravity reports that its sign-in data could not be read);
nothing goes to the temp folder instead. Omarchy's registry lock files are
only opened read-only, never created. Every 2.0 usage run also deletes 1.x's
`antigravity-auth.json` and its temporary files (see above).

## Usage history

**Usage history** (Settings → General → Privacy) is off by default. Nothing
is recorded and no file is made until you turn it on and apply.

What is stored, while it is on:

- For each hour, the percent used (a whole number from 0 to 100) of each
  reading of each tracked provider, by its catalog ids, for example
  `claude` and `weekly`. All of a provider's readings are recorded, not only
  the ones the Usage tab shows. Extra usage (money) is never recorded.
- The time is the start of the hour (UTC). There is one value per hour; a
  later reading in the same hour replaces it.
- Nothing else: no account, plan name, amount, caption, error or reset time
  from a provider.
- Only fresh readings count: a provider that failed, or shows an older
  reading kept from before an error, is left out. The widget records after a
  successful refresh, at most once every 15 minutes, and only while the Usage
  tab is shown in settings.

Where and how:

- `$XDG_DATA_HOME/hearthwire/usage-history/` (usually
  `~/.local/share/hearthwire/usage-history/`), with one file per widget,
  `applet-<N>.json`, where N is the widget's Plasma id, and `history.lock`
  (empty; only its lock is used, by every widget).
- The folders are mode `0700` and the files mode `0600`, so only you can read
  them. Symlinks and other users' files are refused. The file is replaced
  atomically and is never larger than 256 KiB.
- The helper writes it (`--usage-history`; see
  [Provider contracts](provider-contracts.md#usage-history-helper)). Its
  command line holds the widget's id and, when recording, the sample: the
  provider and reading ids with their percentages, for example
  `claude.weekly=38`. That sample is the only history data in a command line,
  so for a moment other local users can see those percentages in the process
  list, unless `/proc` is mounted with `hidepid` (see
  [Recommended system settings](#recommended-system-settings)).
- History is per widget: each Hearthwire widget has its own on/off setting
  and its own file, and never reads another widget's. The widget keeps its
  own copy of what the helper last returned in Plasma's memory, only while
  history is on, and reads the file again each time the popup opens.

How long: each record and each read drops everything older than 7 days (the
current hour and the 168 before it); a file with nothing left is deleted.

How to delete it:

- Turn **Usage history** off and apply: the widget forgets what it showed and
  deletes its own file. Other widgets' history stays.
- **Delete usage history** (next to the setting) deletes this widget's file at
  once and leaves the setting as it is. While history stays on, recording
  starts again at the next refresh.
- Either also deletes the shared `history.json` an earlier build may have
  left, and the `usage-history` folder once no widget's file is left in it.
- `scripts/install.sh --uninstall-web-data` deletes the history of every
  widget (the whole `usage-history` folder), after the chat sign-in data, and
  the list of http sites whose "not secure" warning you confirmed (the
  `chat-http-warned` folder). If it can't, it says so and asks you to delete
  the folder by hand. It doesn't
  change the setting: a widget that still has history on starts recording
  again.
- Removing the widget from the panel does not delete it.

If a delete fails: when the helper is busy the widget tries again up to three
times, three seconds apart. If it still fails, the Usage tab says "The usage
history couldn't be deleted. Use Delete usage history in Settings → General →
Privacy." The widget remembers that a delete is owed
(`usageHistoryClearOwed`) and tries again at the next Plasma start and each
time the popup opens; until a delete succeeds the Privacy section says "The
usage history hasn't been deleted yet." Turning history on again cancels the
owed delete and keeps the existing file. A delete removes the files normally;
on copy-on-write file systems and SSDs old blocks may stay on the disk for a
while.

## Settings backup

**Export** and **Import** (Settings → General → Backup), the panel menu's
**Back up settings** and **Restore settings…**, and **Automatic backup** use
one fixed file; there is no file dialog.

- Where: `$XDG_CONFIG_HOME/hearthwire/settings-backup.json` (usually
  `~/.config/hearthwire/settings-backup.json`). The folder is mode `0700`
  (made, or tightened, by Export) and the file mode `0600`, so only you can
  read it. It is replaced atomically. A symlink, another user's file, or a
  folder or file other users may write to is refused and left alone.
- What is in it: a format name, a version (`2`), the settings format (`3`),
  the time of the export (UTC), two checksums (see
  [Backup identity](#backup-identity)), and these settings: `trackedProviders`,
  `providerMetrics`, `providerOrder`, `usageMode`, `refreshInterval`,
  `tooltipShowsUsage`, `tooltipMetrics`, `usageCompact`, `usageWarnPercent`,
  `usageCriticalPercent`, `usageNormalColor`, `usageWarnColor`,
  `usageCriticalColor`, `alertLowEnabled`, `alertResetEnabled`,
  `alertLowPercent`, `chatSites`, `chatDefaultSite`, `chatOllamaUrl`,
  `chatKeepOpen`, `showUsageTab`, `showChatTab`, `popupDefaultTab`,
  `popupSize`, `shortcutOpens`, `panelRing`, `middleClickOpens`,
  `chatCustomUrls`, `chatUserSites` and `chatSiteOrder`. So it names the
  providers and chat sites you use and holds your custom chat addresses and
  the names and addresses of the sites you added in plain text, like the
  Plasma configuration file does. The file is at most 512 KiB (enough for
  200 added sites with long addresses); a bigger file is refused.
- What is never in it: sign-ins, cookies, passphrases, the KDE Wallet key,
  prompts, personalities, chat text or model names; and the settings
  `chatSignInStorage`, `chatProfileGeneration`, `chatAutoLockMinutes`,
  `chatVaultUnlock`, `chatSiteZoom`, `configSchemaVersion`,
  `initialSetupComplete`, `usageHistoryEnabled`, `usageHistoryClearOwed`,
  `chatProfileLayout`, `chatPendingSiteClears`, `backupAutoExport` and
  `backupRestoreAt`. An import never turns on Usage history or Stay signed
  in, and never changes Automatic backup. The backup key is never in it.
- Export saves the widget's applied settings only: the helper reads them
  itself from Plasma's configuration file
  (`~/.config/plasma-org.kde.plasma.desktop-appletsrc`, or
  `plasmawindowedrc` when the first file has no Hearthwire widget with that
  id) by the widget's id, read-only, and refuses a symlinked file or another
  user's. It reads only a widget whose plugin is Hearthwire, never another
  widget's settings. A setting the file doesn't have counts as its
  default. Changes not yet applied on any settings page are not exported, so
  press **Apply** first. The Export button asks before it replaces an
  existing backup; the menu's **Back up settings** and Automatic backup
  replace it without asking. None of them replaces a backup with an empty
  one.
- **Automatic backup** (off by default; Settings → General → Backup, "Back
  up automatically when settings are applied"): about 3 seconds after you
  press Apply with a changed backed-up setting, and once when you turn it on,
  the widget exports the same way as the button, to the same file. Starting
  Plasma exports nothing, and applying with nothing changed exports nothing.
  A success is silent; a failure shows one notification with a fixed reason
  (once per reason, until an export works again). There is one file per
  user and no older copies: with several Hearthwire widgets that have it on,
  the last one to apply wins. After **Restore settings…** it waits up to a
  minute, while an import's Replace question is open, and after Replace
  until you apply, so the backup you are restoring from is never replaced
  while you look at it. If you cancel the import or close Settings without
  applying, the next automatic backup saves your current settings over that
  file.
- **Back up settings** in the panel menu exports at once and shows a
  notification ("Settings backed up" or a fixed reason). **Restore
  settings…** opens Settings on General at the Backup section and starts an
  Import there, with the same checks and confirmation as the Import button;
  nothing changes until you press Replace and then Apply. Notifications
  never contain a path, a setting or helper text.
- No setting you entered is passed on a command line: the helper's command
  holds only fixed words, the step (status, export or import) and two whole
  numbers (a run number and the widget's id). Other local users can't see
  your settings in the process list.
- Import reads the file; the helper and then the widget check every value,
  and a value the widget would not store is left out ("Settings left out:
  N"). An added site is kept only when every added site in the file is
  valid (exactly an id, a name and an address the widget accepts, nothing
  else; see [Custom and added addresses](#custom-and-added-addresses)), and
  `chatSites`, `chatSiteOrder`, `chatDefaultSite` and `middleClickOpens` may
  name only the added sites the same file keeps. Before **Replace**, the
  confirmation lists each chat address the import would change, each site it
  adds, and each added site it removes, as plain text and shortened when
  long; a site it adds over plain `http://` is marked "not encrypted". A new
  name of an added site has its own line, and a new address on another host
  is shown by its host. An added site the backup moves to another host is
  listed as removed and added. **A site the backup doesn't have, or moves to
  another host, is
  removed when you apply, and its data is deleted** (as for Remove, see
  [One profile per chat site](#one-profile-per-chat-site)); a red warning
  says so before you apply. After
  **Replace** the values fill in the settings pages; nothing is saved until
  you press **Apply** on the General page.
- The file stays until you delete it. `scripts/install.sh
  --uninstall-web-data` leaves it in place and says where it is, and
  removing the widget leaves it too. Both also leave the backup key.

### Backup identity

Each backup made by Hearthwire 1.1 or later (format version 2) carries a
plain SHA-256 of its content (`sha256`) and an HMAC-SHA256 of it
(`signature`) made with a key that only this install has. Both cover the
format, version, settings format, export time and settings, as the helper
reads them (whitespace and key order don't count).

- The key: `$XDG_DATA_HOME/hearthwire/backup-key` (usually
  `~/.local/share/hearthwire/backup-key`), 32 random bytes, mode `0600` in a
  `0700` folder, so only you can read it. The first export makes it; it is
  never changed after that and has no rotation. It is deliberately not next
  to the backup in `~/.config` (copying or syncing that folder would carry
  the key along), not in the encrypted folder (export must work while it is
  locked, or with Off) and not in KDE Wallet (reading it can wait on a
  prompt, and the wallet would not keep it from programs running as you
  either). The key is never shown, logged, written into the backup, put in
  a reply, the environment or a command line. A key file that is a symlink,
  another user's, readable or writable by others or unreadable, not exactly
  32 bytes, hard-linked elsewhere, or in a folder others may write to is
  never used or replaced: Export then
  stops with "The backup key … isn't safe to use", and you delete it to
  make a new one. Status never reads it; Import only reads it.
- What Import shows, before you can press Replace:
  - checksum and signature match: "Made by Hearthwire on this computer.";
  - checksum doesn't match (the file was damaged or edited): **refused**,
    "The backup file is damaged", and nothing changes;
  - checksum matches but the signature doesn't (another computer, user or
    key, or a deleted key): "Not made by this Hearthwire: check every change
    below before you press Replace." The import still works;
  - a version 1 file (Hearthwire 1.0.x and 1.1 pre-release builds) has no
    checksums: the same warning, and the import still works. Every new
    export writes version 2.
- The result is for your information only: the same settings are checked
  and kept, with the same preview, whatever it says.
- **After you restore another computer's backup, the next backup signs it
  as this computer's.** Once you press Replace and Apply, those settings are
  this widget's own, so the next export (the button, the menu or Automatic
  backup, which runs about 3 seconds after that Apply, or up to a minute
  after a menu Restore, see above) writes them signed
  with this install's key, and a later import says "Made by Hearthwire on
  this computer." The warning you saw before Replace is not kept anywhere.
- If the computer crashes or loses power at the moment the first export
  makes the key, the key may be left with a second file name next to it.
  Until the next export cleans that up, Import shows the warning even for
  this computer's backups (the key is then not used); nothing else changes.
- Deleting the key makes every earlier backup show the warning. Hearthwire
  1.0.1 can't read a version 2 file ("made by a different version") and
  ignores the key.
- What it protects against and what it doesn't: see the
  [Threat model](#threat-model).

## Chat tab

The Chat tab shows a provider's own website (Claude, ChatGPT, Grok, Gemini,
GitHub Copilot, or Microsoft Copilot), or a chat web interface on your own
computer (Local web UI, for example Open WebUI on top of Ollama), in Qt
WebEngine inside the Plasma process. You sign in on each site as you would in
a browser. The built-in Ollama chat is different: it is not a web page and
does not use Qt WebEngine (see [Ollama](#ollama-built-in-chat) below).

Google's sign-in page (accounts.google.com) refuses embedded browsers
("This browser or app may not be secure"). While a chat page or sign-in
window is on that page, Hearthwire identifies itself as Firefox on Linux and
sends no browser brand in its client hints, so Google allows the sign-in;
everywhere else it reports its real Chromium-based engine. Google may change
this check at any time, and sign-in with Google could stop working.

Each chat site signs in on its own (see
[One profile per chat site](#one-profile-per-chat-site)). Signing in to Google
in Gemini no longer signs you in on other sites, and "Sign in with Google" on
Claude, ChatGPT, Grok or Copilot asks for your Google account separately.

**Stay signed in** (Settings → General → Privacy) has two choices:

- **Off** (the default): everything you enter (accounts, passwords, prompts,
  uploaded files, cookies) stays in Plasma's memory and is gone when Plasma
  restarts or you choose **Clear chat data**. Nothing is written to disk.
- **Encrypted**: sign-ins and site data are kept in a passphrase-protected
  folder made with gocryptfs, so you stay signed in across Plasma restarts.

**Split view** (the Chat toolbar's Split button, not saved in the settings)
shows a second site in a second page. Two different sites use their own
two profiles; the same site in both panes shares that site's one profile and
sign-in. The rules are the same (Off or Encrypted, permissions, external-link prompts, sign-in
windows over the pane that opened them, plain-text notices), and Hearthwire
never scripts either page. The notices and toolbar act on the pane you last
clicked into. Two sites use about twice the memory of one (each page has
its own web engine process); turning Split off closes the second page. When
the popup is too narrow for two pages, only the first is shown: the second
page (and a sign-in window it opened) stays open but hidden, like a site you
switched away from, until the popup is wide enough again or Split is turned
off. A download prompt names the site whose page asked.

There is no plain "save to disk" choice. Qt WebEngine never encrypts cookies
or site storage itself (it does not use KDE Wallet for them), so a saved
sign-in would sit on disk as readable text. Hearthwire therefore saves
sign-ins only inside the encrypted folder.

### One profile per chat site

Every chat site (Claude, ChatGPT, Grok, Gemini, GitHub Copilot, Microsoft
Copilot and Local web UI, and every site you add in Settings → Chat) has its
own Qt WebEngine profile; no profile is shared between sites. A site's profile is made the first time that site is
opened, so memory grows only with the sites you actually open (each one adds
its own network context and in-memory cache on top of the page itself). A site's sign-in windows use that site's profile.

What this guarantees:

- Each chat site has its own cookies, local storage, IndexedDB, cache,
  service workers, permissions, history and favicons, and with saved sign-ins
  its own folder (including its GPU caches) in the encrypted folder.
- A compromised or hostile page on one site can't send requests that carry
  another site's sign-in, and can't read another site's data. Another site
  framed inside it shows as signed out.

Its limits:

- The pages themselves run in separate, sandboxed renderer processes, one
  per page. What all profiles share is Chromium's browser process, which is
  Plasma itself, and its network and GPU processes. A page that exploits a
  bug in its renderer and also escapes Chromium's sandbox runs as you, inside
  Plasma, and could read every site's data in memory and, while it is
  unlocked, the encrypted folder.
- The clipboard, your Downloads folder, your system browser and your network
  are shared by all sites.

Sites you add:

- An added site gets its profile exactly as a built-in one does (with saved
  sign-ins, its own `site-user-<8 hex>` folder in the encrypted folder). Its
  sign-in windows use its profile; a page it frames from another site shows
  as signed out.
- Its address is an `https://` address with a public name, a server on this
  computer (`localhost`, `127.0.0.1` or `[::1]`), or a home-network IP
  address (`10.x`, `172.16–31.x`, `192.168.x`, IPv6 `fc00::/7`); the last two
  over `http://` or `https://` (see
  [Custom and added addresses](#custom-and-added-addresses) and
  [Local web UI and sites on this computer](#local-web-ui-and-sites-on-this-computer)).
  Its kind is worked out from the address each time and never stored, so a
  hand edit or a backup can't make a public host count as this computer.
  A public added site's pages, frames and windows can't open this computer
  or a private, link-local or loopback IP address. One on this computer or
  the network opens only its own exact address (scheme, host and port)
  there, never another one, and no window to this computer or the network,
  its own address included. Like any browser, it may follow redirects and sign-in pages to other public
  `https://` hosts; a link you click to another host opens in your browser.
- Changing an added site's address to **another host** makes it a new site
  (the editor says so): the old site is signed out and its data deleted on
  Apply, so no sign-in carries over to a different host. A new address on the
  same host keeps the sign-in. (A built-in site's custom address keeps that
  site's profile, as before.)
- **Removing an added site deletes its data.** Settings → Chat warns you
  before Apply; Cancel keeps everything. On Apply its pages and profile
  close, and with saved sign-ins its folder is deleted, through the same
  path as Clear <site> data: the delete is stored as owed first, so if the
  encrypted folder is locked (or another widget holds it) the folder is
  deleted at the next unlock, also after a Plasma restart. The first prepare
  after each unlock also deletes the folder of any site that no longer
  exists. A value of
  `chatUserSites` the widget can't read whole never deletes an entry it
  can't read or that is missing from it: no site is removed and nothing is
  pruned, and Settings → Chat refuses to add, edit, remove or reorder added
  sites until the list is readable again (its warning counts every site id
  in the applied value, readable or not). The one exception is the host
  change below: an entry that is readable both before and after and now
  points at another host is removed even when other entries are damaged. Ids of
  removed sites are never reused while their delete is owed. A backup import
  without a site, and a **Defaults** button on the Chat page if your Plasma
  version shows one, remove it in the same way.
- **A host change is a new site, however it arrives.** A backup import that
  gives an added site an address on another host gives it a new id, so the
  import confirmation lists it as removed and added, and on Apply the old
  site's data is deleted as above. A hand edit of the settings file (or any
  other writer) that keeps the id but changes the host is caught while the
  widget runs: the site is removed the same way, its page never loads the
  new host with the old profile (Home refuses too), and it opens again on a
  new, signed-out profile. Limit: an edit made while the widget isn't
  running can't be noticed, because the old host isn't stored; the site's
  saved sign-in folder then stays with it. Don't edit added sites' addresses
  by hand.
- **A damaged entry that comes back starts fresh.** If an added site's entry
  can't be read (the rest of the list may be fine) and later becomes
  readable again, for example on another host, its old host is unknown, so
  it is treated as a new site: signed out, its data deleted, a new profile.
  A backup import gives such an entry a new id, listed as removed and
  added.

### Off: private in-memory profiles

Every site's profile, including the sign-in windows that use it, is off the
record, with an in-memory HTTP cache and no persistent cookies. Qt WebEngine
creates no profile directory for them. Cookies, sessions, local storage,
IndexedDB, service workers, history, and favicons exist only in memory.
Spell checking is off. You are signed out on every Plasma restart.

**Clear <site> data…** (a Chat toolbar button for the site of the pane you
are using, after a confirmation) closes that site's pages and sign-in window
and destroys its profile, which signs you out of that site only; the other
sites stay signed in. A new, empty profile is made when you open the site
again.

**Clear chat data** (in the Chat tab, after a confirmation) destroys every
chat page together with every site's profile, which signs you out of all
chat sites at once. Chat is the first tab, so Qt WebEngine starts the first time you open
the popup on a web site; it doesn't start while no web chat sites are enabled
or while only the Ollama chat is shown, and it is never started just because
the widget is on the panel.

### Encrypted: saved sign-ins

Turning on **Encrypted** installs nothing and asks for nothing by itself. The
Chat tab shows a card instead: **Create encrypted folder…** the first time,
**Unlock…** after that. Each card also offers **Use a private session this
time**, which opens the sites in the Off profile above. If gocryptfs is not
installed, the card shows the install command; until then you can use a
private session.

How it works:

- The encrypted files are in `$XDG_DATA_HOME/hearthwire/vault/` (usually
  `~/.local/share/hearthwire/vault/`). While unlocked, gocryptfs shows their
  readable view at `$XDG_RUNTIME_DIR/hearthwire/vault/` (usually
  `/run/user/<uid>/hearthwire/vault/`), which lives in memory. Each widget
  keeps its saved sign-ins in its own folder there,
  `web/applet-<N>-g<G>/` (N is the widget's Plasma id, G a counter that
  Clear chat data raises), and each chat site in its own `site-<id>/` folder
  inside that one, for example `web/applet-42-g3/site-claude/`. A site's
  folder is made only when the site is first opened while the folder is
  unlocked, and a site never opens with saved sign-ins before its folder is
  ready: until then its page waits, it never silently opens privately
  instead.
- What is encrypted: cookies, local storage, IndexedDB, session storage and
  every other file the sites write, including the file names. The HTTP cache
  stays in memory.
- What is not encrypted: metadata such as the number of files, their
  approximate sizes, timestamps, and the folder layout. gocryptfs detects a
  changed file, but not an older copy of the whole folder put back in its
  place (no rollback protection).
- The folder is mounted only for you (no `allow_other`). Before using it, the
  helper checks that it looks like your gocryptfs mount of your encrypted
  folder; if not, the Chat tab falls back to the card and saves nothing. This
  check guards against mistakes and against other users. It does not protect
  against programs running as you: those can already read your files, and
  could mount a look-alike FUSE folder that passes the same check.
- One encrypted folder with one passphrase is shared by all Hearthwire widgets
  on your account. Unlocking it in one widget unlocks it for all of them.

Your passphrase:

- You type it only into a KDE dialog (kdialog) that gocryptfs itself starts;
  kdialog hands it straight to gocryptfs. It never passes through Hearthwire
  and is never in process arguments, environment variables, logs, or the
  widget's configuration.
- When a passphrase window's job is stopped, the window closes with it and
  nothing gets unlocked or created halfway. In the Hyprland app that is its
  time limit, or you close the window or quit the app. In the Plasma widget
  it is closing the settings window, removing the widget or Plasma quitting,
  which ends the helper with SIGKILL: the helper runs these jobs in a second
  process that the system tells to stop when the first one is killed. The
  same happens when you log out. A folder that already unlocked stays
  unlocked, and a change that already has both passphrases is let finish.
  The same goes for the text window of the prompt library: what was typed is
  discarded. If the system can't do this, the old behaviour applies: a
  passphrase window can stay open after the widget dropped it, so close it
  with Cancel.
- Creating the folder asks twice: once to choose the passphrase, then once
  more to unlock it. Hearthwire cannot enforce a strong passphrase; the
  dialog shows a strength meter.
- There is no recovery key. If you forget the passphrase, the saved sign-ins
  are lost: delete the folder and start again.
- **Change passphrase…** and **Delete encrypted folder…** are under Settings →
  General → Privacy → Show folder actions, and work only while the folder is
  locked.

The folder stays unlocked until you press the lock button (**Lock saved
sign-ins**) in the Chat tab, it is locked automatically (below), you choose
**Clear chat data**, turn Stay signed in Off, Plasma restarts, you log out, or
the computer restarts. Lock closes the chat pages first, then
locks the folder; if another Hearthwire widget is still using it, the folder
is not locked and the Chat tab says so. It is never forced.

**Lock automatically** (Settings → General → Privacy; only with
Encrypted) locks the folder after Never (the default), 1, 5, 15 or 30 minutes,
1, 8 or 24 hours of not using Chat. Not using means the Chat tab with a chat
site hasn't been shown: the popup is closed, or Usage or Ollama is shown.
Every time Chat is shown again the time starts over, and it never locks while
Chat is shown. It counts clock time, so time the computer was asleep counts
too. It works like the lock button, but it waits while a passphrase window or
another folder step is running, and if another Hearthwire widget is using the
folder it quietly keeps it open and tries again after the next idle period.
Afterwards the Chat tab says "Locked automatically".

When your sign-ins reach the folder: the web engine writes new cookies to disk
about 30 seconds after a site sets them (site storage after about 5 seconds),
and everything at once when the chat pages close: on Lock, Lock automatically,
Clear chat data, or when Plasma quits normally. If Plasma is stopped abruptly
(a crash, or killed) within those seconds after you signed in, that newest
sign-in is lost and you sign in again. To be sure, lock the folder or wait half
a minute after signing in before restarting Plasma or logging out.

**Clear chat data** in Encrypted mode signs you out of all chat sites,
deletes this widget's saved sign-ins inside the folder (every site's), and
locks the folder.

**Clear <site> data…** in Encrypted mode is offered only while the folder is
unlocked and its saved sign-ins are open (not in a private session).
Clear <site> data first records the site in the widget's settings, then deletes its saved sign-in; if the delete fails, the site stays closed and is deleted at the next unlock (also after a restart) before it can open again, and Clear chat data, once its delete succeeds, settles every such pending delete.

In detail: the site is noted in the setting `chatPendingSiteClears`, and
Plasma is asked to save the settings at once; if the note can't be saved,
nothing is cleared. Then the site's pages and profile close, the widget waits
about a second for them to finish writing, and deletes only that site's
`site-<id>/` folder; the other sites stay signed in. While any of your
programs still has a file in that folder open (Qt WebEngine can keep its site
storage open for a while after the profile closed), the helper answers
`busy` and deletes nothing. To find out it reads only the open-file and
mapped-file lists of your own processes under `/proc` (ones it isn't allowed
to read, and ones running as root through sudo, are skipped), and it tries,
without waiting, to lock each of the site's own `LOCK` files (the lock Qt
WebEngine's site storage holds while it is open, whichever program that is)
and lets go at once. It changes nothing there, and its answer holds
no path or name. The note goes only once
the delete worked, and the site gets a new, empty folder the next time it is
opened. If the delete fails, the Chat tab says so. Clear chat data clears the
note only after its own delete worked; if that fails, the note stays.

At each unlock the widget first runs every delete still owed, then prepares
the shown sites' folders, and then tidies its own folder: older counters of
this widget's folder are deleted (as before), and so is anything in the
current one that isn't a chat site's `site-<id>/` folder. Turning a site off
in settings keeps its saved sign-in.

#### One profile per site: the one-time move

Versions up to 1.0.1 kept every site in one shared profile. The first time a
newer version starts, it moves to one profile per site once
(`chatProfileLayout`):

- It switches to a new, empty profile counter, so nothing of the old shared
  profile is ever opened again. Every site asks you to sign in once more.
- After the next unlock, the old shared profile's folder is deleted inside the
  encrypted folder, with the same safe delete as Clear chat data. Until then
  it stays encrypted and unused.
- With saved sign-ins on a widget you had already set up, the Chat tab shows
  a one-time notice saying so (and the Google sign-in note above), until you
  click **Got it**.

Going back to 1.0.1 is harmless: its sign-ins start empty, and its Clear chat
data still deletes everything, including the per-site folders. Upgrading
again shows no second notice. At the next unlock, before any site opens, the
widget sees what 1.0.1 left in its folder and deletes everything in that
folder: 1.0.1's files and every site's saved sign-in from before you went
back. So no account you used before the downgrade comes back on its own; you
sign in to each site once more.

Turning Stay signed in **Off** (after a confirmation in settings) deletes the
whole encrypted folder, with every sign-in saved in it, for all Hearthwire
widgets. If another widget still has it open, it is not deleted and the Chat
tab tells you; delete it later under Settings → General → Privacy → Show
folder actions.

Hiding the Chat tab (Settings → General → Show tabs) closes the chat pages
and, if saved sign-ins are open, locks the folder as the lock button does.
While Chat is hidden no chat page, web engine or Ollama chat starts.

#### Unlock with KDE Wallet

Settings → General → Privacy → **Unlock with** chooses **Passphrase** (the
default) or **KDE Wallet**. Choosing KDE Wallet sets it up at once: the helper
makes a second key slot (a copy of the folder's `gocryptfs.conf`, in
`~/.local/share/hearthwire/vault-keys/wallet.conf`) that opens with a random
256-bit key, stores that key in your KDE Wallet (folder `Hearthwire`, entry
`encrypted-chat-folder`), and asks for the passphrase once to do it. The key
moves only between KDE's and gocryptfs's own programs through pipes; it never
passes through Hearthwire, process arguments, the environment, logs or the
widget's configuration (only the word `wallet` is saved, as
`chatVaultUnlock`).

- At Plasma start, if the wallet is already open, the folder is unlocked
  silently. If the wallet is closed nothing is asked; the Chat tab shows the
  locked card, whose **Unlock with KDE Wallet** may show KDE Wallet's own
  password window. After Lock or Lock automatically it takes that one click
  again; it never re-opens by itself.
- The locked card always offers **Use passphrase instead…**: the passphrase
  slot is never changed and stays the way back in. If the wallet's key no
  longer fits (for example after the folder was re-created), the card offers
  **Set up KDE Wallet again…**. Setting it up again first stages the new key
  (wallet entry `encrypted-chat-folder.new`) and a new slot, and swaps them in
  only once gocryptfs accepted your passphrase; if you cancel or it fails, the
  slot and wallet key you had keep working, and the staged ones are removed.
- Choosing **Passphrase** again removes the wallet's key slot and its wallet
  entry (after a confirmation). Deleting the folder, turning Stay signed in
  Off, and `scripts/install.sh --uninstall-web-data` remove both too.
- **Change passphrase…** changes only the passphrase slot; the wallet slot
  keeps working.

| | Passphrase | KDE Wallet (widget) | Keyring, Secret Service (hearthwire-hyprland app) |
| --- | --- | --- | --- |
| What opens the folder | The passphrase you type | The key in your KDE Wallet, so whatever opens the wallet (usually your login password) | The key in your session keyring (gnome-keyring on Omarchy), so whatever opens the keyring |
| While it is open | Programs running as you can read the folder | Same, and they can also read the key from the open wallet: KDE Wallet trusts every program's own claim of who it is | Same, and they can also read the key from the unlocked keyring: the Secret Service has no per-program access control |
| At start | Locked until you unlock | Unlocked at Plasma start if the wallet is open; with autologin, or a wallet password different from your login password, the wallet usually starts closed | Unlocked silently at app start with a plain keyring; with an encrypted keyring silently if it is already unlocked (for example by your login), otherwise it stays locked until you unlock it (the keyring's own password window may appear then) |
| Stolen, powered-off computer | Protected by the passphrase | Protected by the wallet's password; the weakest slot wins | With a plain keyring the key is in a readable file, so the folder is not protected beyond your disk encryption; with an encrypted keyring, by its password. The weakest slot wins |

A key slot is a file: an old copy of `wallet.conf` in a backup still opens the
folder with the wallet key that was valid then, even after you removed it
here. The same holds for `secret-service.conf` and the keyring.

The app's keyring unlock is described under
[The hearthwire-hyprland app](#the-hearthwire-hyprland-app).

#### Prompt library

The **Prompts** button in the Chat toolbar opens your saved prompts and
personalities. They are saved only inside the unlocked encrypted folder, in
`library/` (one text file per item and `personas.json`, which maps model names
to a saved personality), so they exist only with Stay signed in → Encrypted.
Otherwise, or while the folder is locked, prompts and personalities you add
are kept in Plasma's memory for this session only. Nothing of them is ever in
the widget's configuration (that file is readable by other users here).

- New and replaced items are typed into a KDE text window (kdialog) that the
  helper starts; kdialog writes the text straight into the folder, and it
  never passes through process arguments. If the 2.0 helper is killed
  (SIGKILL) while that window is open, the window's file
  (`library/pending-….tmp`) can stay in the encrypted folder until you next
  add or replace an item.
- To show them, the helper reads the files and hands the text to the widget
  (`--prompts list`): this is the one place where your text passes through the
  helper process, in memory only, never to disk or logs. Meanwhile other
  programs of yours can't attach to that process or read its memory (with the
  2.0 helper this holds for every run, also those that hold sign-in tokens; it
  does not protect the sign-in files themselves). The widget keeps
  that copy in Plasma's memory and drops it as soon as the folder is locked.
- With Ollama, a prompt is put into the message box (nothing is sent until
  Send), and a saved personality can be made a model's default. On a web site
  a click copies the prompt to the clipboard ("Copied — paste with Ctrl+V");
  the page is never scripted. A clipboard manager such as Klipper may keep
  what you copy (see below).

Small files in `$XDG_RUNTIME_DIR/hearthwire/` (in memory, mode `0600`):
`vault.lock`, an empty lock file, and briefly `passwd.status`, which holds only
the exit status of the first passphrase dialog while you change the
passphrase.

What Encrypted mode does not protect against:

- While the folder is unlocked, any program running as you, and root, can
  read your saved sign-ins, just like the Plasma memory in Off mode.
  Keyloggers can capture the passphrase as you type it.
- A program running as you could show a fake passphrase window. Only type the
  passphrase right after you clicked Create, Unlock, or Change passphrase.
- Hibernation can write the folder's key, which is in memory while unlocked,
  to disk. Lock the folder before hibernating, or use encrypted swap.
- If gocryptfs is killed while a site is writing (for example when Plasma
  crashes), saved sign-ins can be damaged. This fails safe: you are signed
  out and sign in again. The helper cleans up the dead mount the next time the
  Chat tab checks the folder.
- Deleting the folder (Clear, turning Off, Delete encrypted folder, or
  `scripts/install.sh --uninstall-web-data`) removes the files normally. On
  btrfs or other copy-on-write file systems, and on SSDs (TRIM), old blocks
  may stay on the disk for a while; this is not a secure erase. They hold only
  encrypted data, so the risk is low.

### What is stored where

| Data | Off | Encrypted |
| --- | --- | --- |
| Cookies, sessions, site storage | Memory only, one profile per site; dropped on Clear <site> data (that site), removing an added site, Clear chat data or Plasma restart | Encrypted folder, one `site-<id>` folder per site (with that site's history, favicons and GPU caches); deleted on Clear <site> data (that site), removing an added site (that site, at the next unlock if locked), Clear chat data (this widget) or when you turn it Off (all widgets) |
| HTTP cache | Memory only | Memory only |
| Page titles, addresses, history, icons | Memory only; the widget never shows, stores, or logs them | Same; Qt WebEngine's own history files, if any, are inside the encrypted folder |
| Passphrase | Not used | Never stored; typed into kdialog, read by gocryptfs |
| Passwords and form autofill | Not supported by Qt WebEngine; nothing is saved | Same |
| Widget settings | The enabled sites (`chatSites`), the first site (`chatDefaultSite`), any custom addresses you enter (`chatCustomUrls`), the names and addresses of the sites you add (`chatUserSites`) and the site order (`chatSiteOrder`), the Stay signed in choice (`chatSignInStorage`), a profile counter (`chatProfileGeneration`), the one-time profile move's state (`chatProfileLayout`), the sites still owing a Clear <site> data delete (`chatPendingSiteClears`), the Ollama address (`chatOllamaUrl`), the zoom of each site and of the Ollama chat, set with the zoom keys or Ctrl+scroll (`chatSiteZoom`, for example `{"claude":1.25}`; sites at 100% are left out), the General page's popup choices (`popupDefaultTab`, `showUsageTab`, `showChatTab`, `popupSize`, `chatKeepOpen`, `chatAutoLockMinutes`, `shortcutOpens`, `middleClickOpens`, and
`chatVaultUnlock`, Passphrase or KDE Wallet), and the usage settings in the table near the top of this page, in plain text in `~/.config/plasma-org.kde.plasma.desktop-appletsrc`; never the last page you visited, a passphrase, a path, a model name, or anything you typed into a chat | Same |
| Ollama conversation | Plasma memory only (and the Ollama server, see below); dropped on Clear conversation, when you turn Ollama off in settings, or on Plasma restart; kept while the popup is closed or another site is shown | Same; never in the encrypted folder |
| Prompt library | This session's prompts and personalities in Plasma memory only | Saved in the encrypted folder (`library/`); in Plasma memory only while unlocked; never in the configuration |
| KDE Wallet key | Not used | With Unlock with KDE Wallet: a random key in your KDE Wallet and a key slot file `vault-keys/wallet.conf` next to the encrypted folder |
| Keyring key (app) | Not used | With the app's Keyring unlock: a random key in your session keyring (item `application hearthwire`, `item encrypted-chat-folder`) and a key slot file `vault-keys/secret-service.conf` next to the encrypted folder |
| Ollama address | `chatOllamaUrl` in the Plasma configuration file, plain text; only a loopback `http://` address with a port is ever saved | Same |
| Downloads | Only files you approve, saved to your Downloads folder | Same |
| Uploads | Read-only, from files you pick in the file dialog | Same |
| Page console messages | Discarded; never written to the journal | Same |
| Links opened in your browser | Only after you confirm: `https://`, or `http://` after a once-per-site "not secure" warning. The sites you confirmed are kept by the helper as origins such as `http://host:port` (at most 200, the newest) in `~/.local/share/hearthwire/chat-http-warned/sites.json` (folder `0700`, file `0600`: only you can read it), never in Plasma's configuration file or a settings backup; a widget that kept them in `chatHttpWarnedSites` before moves them there once and empties that key. When you confirm one, its origin is in the helper's command line for a moment, as the whole address then is in the browser's. Handed to your default browser, which may keep them in its history; the address briefly appears in that browser's process arguments | Same, through the desktop portal; the confirmed sites are `chatHttpWarnedSites` in the app's `settings.json` (`0600`) |

The configuration file is readable by other users on many systems (mode
`0644`), so the enabled sites and their zoom levels can be seen by anyone who
can log in to this computer.

Apart from your settings and approved downloads, Hearthwire writes to disk
only in these places: with the 1.x helper, the Antigravity token cache
described above; with the 2.0 helper, each account's last good numbers (see
[Files the 2.0 helper keeps](#files-the-20-helper-keeps)); only if
you choose Encrypted, the encrypted folder (written by Qt WebEngine through
gocryptfs) and, with Unlock with KDE Wallet, its key slot next to it; only if
you turn on Usage history, the [usage history](#usage-history) folder; only
after you confirm an http link's warning, the list of confirmed sites
(`~/.local/share/hearthwire/chat-http-warned/`, see the table above); only
when you export (button, menu or Automatic backup), the
[settings backup](#settings-backup) file and, the first time, its
[backup key](#backup-identity) (`~/.local/share/hearthwire/backup-key`); and, only
after the one-time upgrade from the previous name, a backup of Plasma's panel
layout (see the last section of this page).

Installing or removing a release package (pacman, dnf, apt) changes only
files under `/usr`. A package runs nothing as you and never reads, moves or
deletes anything in your home folder, so removing it keeps the usage history,
the settings backup and its key, the encrypted folder with its key slots, the KDE Wallet
key, the Antigravity token cache, the 2.0 helper's last good numbers
(`$XDG_CACHE_HOME/hearthwire/limits/`) and the widget settings. To delete the
chat sign-ins and the usage history, use the helper commands in the
README's "Install from a package" section before you remove the package.

On Arch each computer has one Hearthwire package: the widget
(`hearthwire`), with the helper inside, or the Hyprland/Omarchy app
(`hearthwire-hyprland`), which carries the same helper and widget files and
takes the place of `hearthwire` (since 1.3.0; 1.2 had the helper as a
package of its own, `hearthwire-helper`, which both replace). Neither has
an install script or a hook, neither writes outside
`/usr`, and neither touches your home folder, when installed or removed. The
app's passphrase window, `hearthwire-askpass`, is installed under
`/usr/lib/hearthwire-hyprland/` with root as owner, which is what lets the
helper trust it (see [the app](#the-hearthwire-hyprland-app)). Remove the app's
[Omarchy extras](#omarchy-extras-hearthwire-hyprland) before you uninstall it;
the README's "Hyprland / Omarchy app" section lists what stays in your home
folder.

The widget never runs scripts in, reads from, or injects anything into the
pages, sets no `QTWEBENGINE_*` variables or Chromium flags, and does not pass
chat data to the Python helper, process arguments, or the environment. For
Stay signed in the widget runs the helper with fixed words and numbers only
(see [Provider contracts](provider-contracts.md#stay-signed-in-helper)); its
replies are short codes, never paths. For the Ollama chat, Local web UI and
the sites you added on this computer it runs the helper with the port number
only, and for a site you added by a home-network IP address also with that IP
address ([port owner helper](provider-contracts.md#port-owner-helper)). A settings export passes
only the widget's id; the helper reads the applied settings itself (see
[Settings backup](#settings-backup)). Load errors show generic text and are
not logged. The system file dialog may remember recently used folders, as it
does for any application.

### Custom and added addresses

With a built-in site's **Edit** button in **Settings → Chat** you can change
the address it opens, and with **Add site…** you add a site by name and
address. Only a valid address is saved, when you press Save. Custom and added
addresses are saved in plain text in your Plasma
configuration file (`~/.config/plasma-org.kde.plasma.desktop-appletsrc`; in the
hearthwire-hyprland app: its own settings file, see
[The hearthwire-hyprland app](#the-hearthwire-hyprland-app)), which
other programs running as your user and your backups can read. Don't put
passwords, tokens, or other secrets in them. Addresses with a user name or
password (`https://user:pass@host/`) are refused, and text that isn't a valid
address is never saved. A custom address adds only its exact host to the site;
an added site's address is its own host, and nothing else is stored with it.

An added site's address may be:

- `https://` with a public name;
- this computer, written `localhost`, `127.0.0.1` or `[::1]`, over `http://`
  or `https://`, any port;
- a home-network IP address in `10.0.0.0/8`, `172.16.0.0/12`,
  `192.168.0.0/16` or IPv6 `fc00::/7`, over `http://` or `https://`, any
  port.

Everything else is refused, the same way by the widget and by the backup
helper (one set of rules, tested against each other):

- `http://` with a name, `.local` and `.lan` included: the widget can't check
  names, and any device on the network can answer for one (mDNS, DNS);
- other spellings of this computer (`127.0.0.2`, `localhost.`, names
  without a dot);
- IP addresses not in their usual form (`192.168.1.020`, `0xc0.168.1.1`,
  `3232235777`, `[fd00:0:0:0:0:0:0:1]`; IPv6 is written short, `[fd00::1]`),
  because pages are matched against the exact address the engine reports;
- IPv6 zone ids (`fe80::1%eth0`) and IPv4 inside IPv6 (`[::ffff:192.168.1.1]`);
- link-local addresses (`169.254.0.0/16`, `fe80::/10`): they aren't stable,
  and `169.254.169.254` is the cloud metadata address; `fd00:ec2::/32`, the
  cloud (AWS) IPv6 metadata range, is refused the same way, although it is
  inside `fc00::/7`;
- every other IP address: public ones, and `100.64.0.0/10` (carrier-grade
  NAT, which on many providers is their side of the line; Tailscale's IPv4
  range). Tailscale's IPv6 addresses are inside `fc00::/7` and are accepted.

### Local web UI and sites on this computer

Local web UI is off by default. It and the sites you added on this computer
or your home network are the only sites whose pages may use plain `http:`,
and only for the exact address and port configured (for Local web UI and the
sites on this computer: `localhost`, `127.0.0.1`, or `[::1]`); traffic over
loopback never leaves the computer, but it is not encrypted. That rule covers
the pages and embedded frames the widget controls; the page's own background
requests (fetch, WebSocket, images, scripts) are not filtered by the widget.

For every other site, and for an added site anywhere but its own address,
the widget never opens or navigates to this computer:
not as the page, not in a new window, and not in an embedded frame. Like in
any browser, though, a page can still make background requests (fetch,
WebSocket, images and similar) to this computer or to names that resolve to it
(for example `*.nip.io`); the widget can't filter those. Keep in mind:

- Open WebUI (or whatever server you run) keeps its own accounts and chat
  history on its side. Clear chat data signs you out of it in the widget but
  does not delete anything stored by the server.
- **The port's owner is checked.** On a shared computer, another user could
  start their own server on the port before yours does. Before the Local page,
  or the page of a site you added on this computer, is created, and before
  each of its main-frame navigations to this computer, the widget asks the helper who owns the listening socket (the same
  check as for Ollama; the helper sees only the port number). It loads
  nothing unless it belongs to you, root, or the system `ollama` account.
  Otherwise it shows "Another user's program is using port …" (or "Couldn't
  check which program is using port …", or "Nothing is using port …") with a
  Retry button, and every page on that port that was already open (Local
  web UI or an added site) is replaced by an empty page, so it can't keep
  talking to the new listener; pages on other ports stay. A form sent to
  the Local page is checked too; it can't be replayed, so after the check you
  send it again within 10 seconds. That one-time pass ends after 10 seconds,
  on Dismiss and on any problem; later the form is checked again. Windows
  such a page opens on this computer are dropped,
  since they would skip the check. The check cannot tell your own programs
  apart, and a listener could change in the milliseconds between the check
  and the load. Requests the page makes by itself (fetch, WebSocket) after it
  loaded, and embedded frames, are not checked again. The port's owner is
  checked again each time the popup is shown again (not for each request); a
  failed check blanks the pages on that port like a failed load.
- **A server elsewhere on your home network** can be added with Add site… by
  its IP address (see
  [Custom and added addresses](#custom-and-added-addresses)). Before its
  page is created, and before each main-frame navigation to that address,
  the widget asks the helper whether the address is one of **this
  computer's own**. The helper reads only the kernel's address and route
  tables, not a test connection, which another program could fool.
  - If it is this computer's address, another local user could listen on it,
    and the page would load from them. So the same owner check as above
    applies, counting the listeners on that address and on all addresses
    (`0.0.0.0`, `::`).
  - If it isn't, the connection leaves this computer, no local program can
    answer it, and the page loads. The widget can't ask another machine who
    is listening there.
  - The check reads only the address and route tables. Firewall rules an
    administrator set up, such as NAT, port forwarding or a transparent proxy
    (`iptables`/`nftables` DNAT or REDIRECT), can still send that traffic to
    a program on this computer, and the check doesn't see them. That is
    accepted because only root can set up such rules, and root is trusted
    anyway: it owns the system's programs and can read everything the widget
    stores.
  - For a server on this computer, use `localhost` rather than its network
    address.

  Over plain `http://`:
  - anyone on the network can read and change the traffic, including the
    site's cookies;
  - a device that takes that address (by spoofing on your network, or simply
    because another network such as a café or hotel uses the same address)
    gets that site's cookies, and its pages run as that site: they can read
    that site's saved data (Local Storage, IndexedDB, for example a web UI's
    saved token or cached chats). It can't reach any other site's sign-in or
    data, the encrypted folder's other sites or the widget, and it can't open
    or frame this computer or other addresses on the network;
  - the page isn't a "secure context" for the engine (unlike `http://` on
    this computer), so service workers, the async clipboard, `crypto.subtle`
    and `crypto.randomUUID` are unavailable and some web UIs work only
    partly.

  Use `https:` with a certificate your system trusts to rule this out; pages
  with self-signed or otherwise invalid certificates are not loaded. An
  `https:` page can't load or frame an `http:` one (mixed content).
- **DNS rebinding.** An added site's own address can't be rebound: this
  computer is fixed to `localhost`, `127.0.0.1` or `[::1]` (the engine
  resolves `localhost` itself), home-network sites are IP addresses, and
  `http://` names are refused. Any page in any site can still point a name
  it controls at a server on this computer or your network and read its
  unauthenticated replies, as in any browser; such a request never carries
  the added site's cookies, which live in that site's own profile. Have local
  model servers check the `Host` header and require a sign-in (Open WebUI
  accounts; Ollama's `OLLAMA_ORIGINS`).
- For Local web UI, address another machine by a full name such as
  `nas.lan`: a short name without a dot counts as this computer.
  Alternatively, reach it through an SSH tunnel to a local port.

### Ollama (built-in chat)

The Ollama entry (off by default; Settings → Chat) is a small chat written in
QML that talks to the Ollama API directly. It does not use Qt WebEngine, so
none of the web profile rules above apply to it; these do:

- **Where your messages go.** Each message, with the conversation so far, is
  sent in the body of a `POST /api/chat` request over plain `http://` on
  loopback to the address you set (default `http://127.0.0.1:11434`; only
  `127.0.0.1`, `localhost`, or `[::1]` with a port is accepted). Hearthwire
  itself sends it nowhere else, and it is readable by the program that
  answers on that port. With the packaged `ollama.service` that is a process
  of the system `ollama` account, so the `ollama` account's processes, and
  root, can read your prompts and the replies. That program decides where
  the message goes next: Ollama keeps it on this computer for local models,
  but a program on that port could pass it on, and if it answers with an
  HTTP redirect, Qt sends the message again to the redirect's address (which
  may be another computer) before the widget can notice. The widget then
  drops the request and shows none of that reply, but cannot take the
  message back.
- **Personalities.** A personality (the toolbar's Personality button) is
  your instruction for one model, at most 8000 characters. It is sent as the
  first message (`role: "system"`) in every request to that model, the same
  way as the conversation. In this version it lives in Plasma's memory only:
  **Clear conversation** keeps it, turning Ollama off in settings or a Plasma
  restart drops it. It is never saved to a file or a setting. Only the first
  line is shown above the conversation ("Personality: …"). While one is
  active, the newest message in each request also starts with a short fixed
  reminder, "(Stay in character as described in your instructions.)", which
  helps small models keep to it; the conversation shown keeps your own text.
- **Compare.** With **Compare two models** on, each message goes to model A
  and then, once A is done, to model B: two requests, each with its own port
  owner check and its own conversation and personality. Both models then
  hold the message in their context cache (RAM, or GPU memory) until they
  are unloaded, so it sits in two places, and the memory needed is about the
  sum of both models (around 2 × 5 GB for two 8B models at 4-bit; on this
  kind of computer without a GPU that is RAM). **Stop** ends the running
  request and B is not asked. **Clear conversation** clears both panes and
  unloads both models.
- **Drag and drop.** Text dragged from another program onto the chat, or onto
  the panel icon (which opens the Ollama chat), goes into the message box
  after what you typed; nothing is sent until you press Send. The dragged
  text passes through the compositor like any drag and drop, as plain text
  only (no HTML is read); control characters other than tab and line feed
  are removed. Nothing is written anywhere. Text that would make the message
  longer than 32000 characters is refused. Dropping is off while Ollama is
  off.
- **Dropped files.** One local text file (at most 128 KB, UTF-8) can be
  dropped too: the helper reads it (`--read-dropped`) and hands back only its
  text, which goes into the message box the same way. Its path is passed to
  the helper as hexadecimal digits, which anyone can decode. While the helper
  runs, that path is visible in the process list to programs running as you
  and, because `/proc` is usually not mounted with `hidepid`, to other local
  users too. Only the path is exposed, never the file's contents (see
  [Recommended system settings](#recommended-system-settings)). Symlinks, pipes, devices,
  `/proc` and `/sys` files, empty or larger files and anything that isn't
  text are refused, as are several files at once and links ("Drop text, not
  files.").
- **What Ollama keeps.** Ollama holds the conversation in its memory (the
  model's context cache, also in GPU memory) until the model is unloaded,
  5 minutes after the last message by default. **Clear conversation** asks
  Ollama to unload every model this conversation used (a request with no
  prompt and `keep_alive: 0`), so the next message loads the model again,
  which takes a few seconds. This also affects a model you are using with
  `ollama run` in a terminal at the same time.
- **Logs.** Ollama's service log records each request's method, path, status
  and timing (for example `POST /api/chat`), not its content. Don't set
  `OLLAMA_DEBUG` for the service: debug logging can write more.
- **Ollama's own history.** Prompts you type into `ollama run` in a terminal
  are saved by Ollama's command line tool in `~/.ollama/history`. That is not
  Hearthwire, and the widget never writes there, but it is a place your
  prompts may end up on disk.
- **Cloud models are hidden.** Ollama can list cloud models (names ending in
  `:cloud` or `-cloud`, or with a remote host) that forward your messages to
  ollama.com. Hearthwire drops them from the model list and never sends to
  them. Embedding-only models are hidden too.
- **The port's owner is checked.** If Ollama is stopped, another program can
  take its port. Before each model-list load and each send or unload, the
  widget asks the helper who owns the listening socket (read from
  `/proc/net/tcp`; the helper sees only the port number, never a prompt) and
  sends nothing unless it belongs to you, root, or the system `ollama`
  account. Another user's program gets nothing: "Another user's program is
  using port …". If the check can't be done, nothing is sent either. The
  check cannot tell your own programs apart, so a program running as you can
  still pose as Ollama, and a listener could change in the milliseconds
  between the check and the request. Hearthwire never starts Ollama.
- **Nothing on disk from Hearthwire.** The conversation lives only in Plasma's
  memory: no file, log, journal message, process argument, environment
  variable, helper call, or setting holds it. Nothing is in the request
  address either; only the body carries text. The model you pick is not saved.
  It stays while the popup is closed or another site is shown, and is gone on
  Clear conversation, when you turn Ollama off in settings, or on Plasma
  restart.
- **What is shown.** Replies and server error messages are shown as plain
  text only, so a reply containing HTML, Markdown images or links can't make
  the widget load anything. A small set of formatting is shown: headings
  (`#`, `##`, `###`), bullet and numbered lists, bold, italic and inline
  code, each as separate plain text items (never as rich text). Links,
  images, HTML tags and entities and tables stay literal text; nothing in a
  reply can be clicked or opened. Copy copies the reply's text as it came,
  markers included. Fenced code blocks are shown in a monospace font.
  Hidden and control characters in a reply are shown as visible markers such
  as `⟦U+202E⟧`, with the note "This text contains hidden or control
  characters": control characters (U+0000–U+001F except tab and line feed, so
  carriage return and escape too; U+007F; U+0080–U+009F including U+0085),
  line and paragraph separators (U+2028, U+2029), the soft hyphen (U+00AD),
  U+034F, direction controls (U+061C, U+200E, U+200F, U+202A–U+202E,
  U+2066–U+206F), zero-width and invisible characters (U+200B–U+200D,
  U+2060–U+2064, U+FEFF, U+180E, U+17B4, U+17B5, the Hangul fillers U+115F,
  U+1160, U+3164, U+FFA0), variation selectors (U+FE00–U+FE0F,
  U+E0100–U+E01EF), interlinear annotation (U+FFF9–U+FFFB), shorthand and
  musical format controls (U+1BCA0–U+1BCA3, U+1D173–U+1D17A) and tag
  characters (U+E0000–U+E007F). Such characters can make a command look
  different from what it really is ("Trojan Source"), and a carriage return
  or escape can make a terminal act on it. One U+FE0F right after an emoji
  (it only asks for the color form) is left alone; emoji sequences joined
  with U+200D and right-to-left text that use these characters show the
  markers.
- **Typing.** Spell checking is off in the message and personality fields, and they ask input
  methods not to learn or predict what you type (`ImhSensitiveData`,
  `ImhNoPredictiveText`); some input methods (for example CJK prediction) may
  offer fewer suggestions there.
- **Regenerate and Edit.** Regenerate (on the last reply) sends the same
  conversation again, after a new owner check, and replaces that reply; Edit
  (on your last message) puts it back into the message box and removes it and
  its reply from the conversation, sending nothing until Send.
- **Copying.** The Copy buttons and Ctrl+C put text on the clipboard, where a
  clipboard manager such as Klipper may keep it (see below). They copy the
  text as shown, with the markers, never the characters listed above, so none
  of them can hide in what you paste into a terminal. Characters that are
  visible but look alike (such as Cyrillic `а` for Latin `a`) and combining
  marks are not marked: read a command before you run it.

### Permissions and prompts

Every site permission request is denied: microphone, camera, screen sharing,
notifications, location, clipboard reading, mouse lock, and local fonts. There
is no per-site allow. Full-screen requests, HTTP authentication prompts, client
certificate requests, file-system access, and protocol-handler registration
are refused. Pages with certificate errors are not loaded. Passkey (WebAuthn)
sign-in is cancelled with the message "Passkeys aren't supported here; choose
another sign-in method."

Downloads ask each time: **Save "name" to Downloads?** Save writes the file to
your XDG Downloads folder; Cancel, or no answer within 60 seconds, discards it.
"Save page" downloads are always refused. The name is shown as plain text,
shortened, with hidden direction and zero-width characters as markers, so
`invoice⟦U+202E⟧fdp.exe` can't pass for `invoiceexe.pdf`. Long names are
shortened in the middle, so the end with the real (last) extension always
stays visible.

A page never opens your browser by itself. When you click a link (or a
window) that leaves the chat site, a prompt above the page asks **Open
example.net in your browser?** with **Open** and **Cancel**; the host is plain
ASCII text as in the off-site notice below. Only Open hands the address over.
Only one prompt is shown at a time: further requests while it is shown, and
for 3 seconds after it was shown or answered, are dropped, so a page can't
pile up prompts. Windows a page opens by itself are dropped without a
prompt. A prompt a page asks for appears only right after your own click or
key press on that page: scripts can't make one, and after you cancel, none
appears until your next click or key press. Sites other than Local never
get a prompt for an address on this computer or in your home network (for
example `localhost`, `192.168.x.x` or the `169.254.169.254` metadata
address); Local may ask only for its own exact address. **Open in browser**
in the toolbar, your own click, opens the current site's page directly.
An `http://` address is not secure, so the first time you open one from a
site the prompt says so (**Cancel** is the default). Once you confirm, that
site (`http://host:port`) is remembered, as plain text in the widget's
settings, and later opens from it go straight through; `https://` is
unchanged, and no other kind of address is ever opened. Your browser may
keep an opened address in its history, and the address briefly appears in
the browser's process arguments. A clipboard manager may keep an address you
copy from a page.
Sign-in popups open only after a click; one a page tries to open by itself is
dropped. They stay inside the widget, in a sign-in overlay that uses the
profile of the site that opened it (private in Off, that site's saved one in
Encrypted). Its
title always names a host: "Sign-in window: accounts.google.com", or while
the window is still blank (`about:blank`, or text a page wrote into it)
"Window opened by claude.ai", the host of the page that opened it. See [Provider contracts](provider-contracts.md#chat-tab) for the exact
navigation rules.

The widget has no address bar, and a page's scripts, redirects and forms may
still take it to other `https:` sites (sign-in flows need this). While the
page is on a host outside the site's own, sign-in and custom hosts, a notice
stays above it: **You are on example.net — not Claude**, with **Back to
Claude**. The host is shown as plain ASCII: international names appear in
their `xn--` form, so look-alike letters can't pass for the real name, and
long names are shortened from the front so the real domain at the end stays
visible. Don't type a password into a page while that notice is shown unless
you expected to be there.

### Threat model

The Chat tab protects against:

- other local users, who cannot read Plasma's memory or the unlocked
  encrypted folder;
- the developer: there is no telemetry, the widget makes no requests of its
  own (apart from the Ollama chat's requests to Ollama on this computer), and
  it never reads or changes the pages;
- with the Ollama chat: other users' programs on the Ollama port, cloud
  models, and leftovers of the conversation on disk from Hearthwire;
- with Local web UI and sites you added on this computer: other users'
  programs on their port; with a site you added by a home-network address
  that is this computer's own, the same;
- one chat site's page using or reading another chat site's sign-in or data
  (each site has its own profile; see the limits under
  [One profile per chat site](#one-profile-per-chat-site));
- provider replies or pages that try to slip markup into the widget's own
  text, hide direction characters in replies or download names, or move a
  chat page to another site unnoticed;
- with Off: leftovers on disk after a Plasma restart or Clear chat data;
- with Encrypted: someone who reads your disk while the folder is locked
  (for example a stolen, powered-off laptop), apart from the metadata listed
  above; with Unlock with KDE Wallet, only as well as your wallet's password
  protects it;
- chat content in logs.

It does not protect against:

- root, or malware running as your user, which can read Plasma's memory and,
  while it is unlocked, the encrypted folder, log your keystrokes, or show a
  fake passphrase window;
- the chat providers themselves, and the third parties their pages load;
- the Ollama server: the program answering on the Ollama port (with the
  packaged service, the `ollama` account) reads your prompts and keeps them in
  its memory until the model is unloaded;
- security bugs in the web engine itself: Qt WebEngine ships its own copy of
  Chromium, which often lags weeks behind Chrome's security fixes, and a
  page that exploits such a bug runs inside Plasma (see below); pages have
  their own sandboxed renderer processes, but Chromium's browser process
  (Plasma itself) and its network and GPU processes serve every site's
  profile, so such a page that also escapes Chromium's sandbox can reach
  every site's data;
- what all sites share: the clipboard, your Downloads folder, your system
  browser and your network;
- with a site you added on the home network over plain `http://`: anything
  on the network between you and that device, and a device that takes its
  address (it gets that one site's sign-in and data, never another site's);
- background requests a page makes to this computer or your network (fetch,
  WebSocket, images), which the widget can't filter; with a site on your
  network, bugs in the web engine are reachable from that network, not only
  from the internet;
- swap, hibernation, core dumps, or clipboard managers, unless configured as
  below;
- other local users seeing, in the process list, the path of a file dropped
  on the Ollama chat (and, with Usage history on, its percentages, and the
  origin of an http site at the moment you confirm its warning), unless
  `/proc` is mounted with `hidepid` as below.

The settings backup's [identity](#backup-identity) protects against:

- accidental damage (disk errors, a truncated copy or sync): the file is
  refused;
- a backup that came from elsewhere (another computer or user, a dotfiles
  repository, a shared or downloaded file, a sync conflict copy): a warning;
- tampering by something that can write `~/.config/hearthwire` but can't read
  `~/.local/share/hearthwire` (for example a sync tool limited to the config
  folder): a warning.

It does not protect against:

- anything running as you, root, or anyone with a copy of your home folder
  including `~/.local/share`: they can read the key and sign any file (and
  could change Plasma's settings directly anyway);
- an older genuine backup from this computer put back in place (there is no
  replay protection);
- reading the file: it is not encrypted;
- older files counting as "made on this computer" after you move or restore
  your home folder with the key;
- proving anything to anyone else: this is not a public-key signature.

### Recommended system settings

- **Keep Qt WebEngine updated.** The Chat tab's engine (`qt6-webengine` and
  similar packages) is Chromium, and Qt's releases often lag behind Chrome's
  security fixes. Run system updates regularly, and restart Plasma
  (`systemctl --user restart plasma-plasmashell`, or log out and in) after a
  Qt WebEngine update, since the running Plasma keeps using the old library
  until then. Enable only the chat sites you actually use: each one is a
  site whose scripts, and the third-party scripts it loads, run in that
  engine.
- Use full-disk encryption, or at least encrypted `/home` and encrypted
  swap. Without it, a stolen or lost computer gives away the provider
  credential files, the Antigravity token cache, your Plasma settings, the
  usage history and the settings backup (if you have them), and memory paged
  out to disk (or a hibernation image) is readable later.
  The encrypted folder for saved sign-ins stays protected either way.
- Disable stored core dumps for the Plasma widget: for systemd-coredump,
  create `/etc/systemd/coredump.conf.d/50-no-storage.conf` with `[Coredump]`
  and `Storage=none`. The widget runs inside plasmashell, which Hearthwire
  doesn't control, so a Plasma crash dump would contain chat pages, Off-mode
  sessions and cookies, the Ollama conversation, provider tokens and, while
  the folder is unlocked, the saved sign-ins Plasma has read from it; an
  Ollama crash dump would contain its context. The Hyprland / Omarchy app
  needs no setting for itself: it turns its own core dumps off at start
  (core size limit 0, which its Qt WebEngine processes inherit), as
  `hearthwire-askpass` and the helper's encrypted-folder worker do. The
  helper itself, also when the widget starts it, sets its core size limit to
  0 (soft and hard) at the start, so a helper run never dumps core. The
  setting still covers Ollama and the rest of your system.
- Text you copy is handled by your clipboard manager. If Klipper (or another
  clipboard manager) keeps its history across sessions, copied chat text
  (including Ollama replies and code blocks) may be written to disk. Pages
  cannot read the clipboard.
- Never set `QTWEBENGINE_REMOTE_DEBUGGING` for Plasma; it would expose every
  open page, including your sessions, to local connections.
- On a computer shared with other users, mounting `/proc` with
  `hidepid=invisible` hides your processes, and with them the path of a
  dropped file and the usage history percentages, from those users. This needs root and is your choice; some
  system services expect to see every process, so check your distribution's
  notes first.

## The hearthwire-hyprland app

The separate Hyprland/Omarchy app uses the same helper. It tells the helper
so with one environment variable it sets for its own commands
(`HEARTHWIRE_FRONTEND=app`); nothing on a command line can switch it, and the
Plasma widget never sets it. For the widget nothing changes. The helper never
passes any `HEARTHWIRE_*` variable on to a program it starts (gocryptfs and
what it runs, the passphrase window, secret-tool, kwallet-query, the login
shell and the rest), so none of those programs, and nobody reading their
environment, learns which front end is running.

The app's code starts only the helper. Qt WebEngine's own processes and the
helper's dialogs are not started by app code.

- **Its own settings file.** The app keeps its settings in
  `~/.config/hearthwire-hyprland/settings.json` (folder `0700`, file `0600`),
  not in Plasma's config. It holds the same settings as the widget (tracked
  providers, chat sites with your custom and added addresses, alerts, and so
  on) plus the app's own switches (keep running in the background, Agents
  panel, tray icon). No sign-ins, passphrases, keys or chat text are in it. The
  helper only reads it, for a settings backup, and refuses it when it is a
  link, someone else's, over 1 MiB, or when other users could read or change
  it: the folder must be `0700` or stricter and the file `0600` or stricter.
- **Separate from the widget.** The app uses one fixed id of its own
  (2147483648), so its chat profiles inside the encrypted folder and its
  usage history are kept apart from every widget's. Shared on purpose: the
  encrypted folder itself (one passphrase), the settings backup file and its
  key, so a backup made in the app restores in the widget and the other way
  round. The app's own switches are never in a backup. The app can't clear
  the widgets' usage history ("clear all" is refused there; it clears only
  its own) and never runs the move from the former name, which changes
  Plasma's own files.
- **Passphrase window.** Instead of KDE's kdialog the app's own small
  passphrase window, `hearthwire-askpass`, asks for the passphrase, and
  gocryptfs reads it from there directly, as with kdialog; it never passes
  through the helper or the app. The helper runs only the copy at
  `/usr/lib/hearthwire-hyprland/hearthwire-askpass`, and only while that file
  and every folder above it belong to root and nobody else can change them,
  so another program of yours (or another user) can't put a look-alike in
  its place there. It takes exactly one fixed argument form (a title and a
  prompt, as plain text), prints the answer only on its standard output and
  nothing else, and writes nothing: no files, no settings, no logs, no
  network, no D-Bus of its own. While the window is open it is not
  dumpable (other programs of yours can't attach to it or read its
  `/proc` entries), core dumps are off, and it exits if its parent dies. It
  refuses to start with a Qt display backend that would show the window over
  the network or where nobody sees it (such as vnc), and it ignores the
  environment variables that name extra plugin, QML, GTK or GIO folders or
  turn on Qt, GLib or Wayland debug output. Its memory copy of the passphrase
  is wiped after it is written, as far as Qt allows. What it can't stop, all
  of it needing a program that already runs as you or controls your
  session's environment:
  - the answer travels over a pipe that such a program can reach through
    `/proc/<gocryptfs pid>/fd/` while gocryptfs holds it;
  - `LD_PRELOAD` and the variables that choose GL, EGL, Vulkan or GBM
    drivers load code into any program, this one too;
  - an input method (IME) sees the keys you type;
  - with the xcb backend, a `DISPLAY` that names another host shows the
    window there, over the network; `DISPLAY` or `WAYLAND_DISPLAY` can also
    point at another display server;
  - a library's constructor can write to the answer stream before the
    program's `main()` runs;
  - a look-alike window opened by a program already running as you is not
    something the helper can tell apart.
- **Unlock with the keyring (Secret Service).** In the app, Settings →
  General → Privacy → **Unlock with** offers **Keyring** instead of KDE
  Wallet; it needs libsecret's `secret-tool`. Setting it up works like the
  widget's wallet: a second key slot, `vault-keys/secret-service.conf`, that
  opens with a random 256-bit key kept in your session keyring (item
  `encrypted-chat-folder`, application `hearthwire`). The key moves only
  between the keyring's tool, openssl and gocryptfs through pipes; it never
  passes through the helper, the app, process arguments, the environment,
  logs or the app's settings (only the word `wallet` is saved). The KDE
  Wallet slot is never touched, and the widget's KDE Wallet is not used.
  - **Plain or encrypted keyring.** On Omarchy the default keyring is
    stored as a plain file (`~/.local/share/keyrings/Default_keyring.keyring`)
    and is unlocked without a password. The key is then readable by anyone
    who can read your files (a backup, a disk without full-disk encryption,
    another user with access to it), and the key slot next to the encrypted
    folder opens it. So the app checks how the default keyring is stored (by
    reading the keyring's name from `keyrings/default`, at most 256 bytes, and
    the first 32 bytes of that keyring's file, nothing more) and, while it
    is plain or can't be told, shows a warning under the setting and asks
    for a confirmation before setting it up (Cancel is the default). An
    encrypted keyring (a keyring with a password) is protected by that
    password while it is locked.
  - **Same-user programs.** Whether plain or encrypted, while the keyring is
    unlocked every program running as you can read the key (the Secret
    Service has no per-program access control), and so open the folder
    when it is unlocked. That is the same trade as the KDE Wallet unlock.
  - **At app start.** If the keyring is set up, the folder opens silently at
    app start when the keyring is plain, or encrypted but already unlocked
    (for example by a PAM login). With an encrypted keyring that is
    locked nothing is asked at start; the Chat tab shows the locked card, and
    its Unlock button may show the keyring's own password window. A
    passphrase unlock is always offered too and its slot never changes.
  - **Removing it.** Choosing Passphrase again, or deleting the folder from
    the app, deletes the key slot and overwrites and removes the keyring
    item.
  - **KDE Wallet entry.** The app never uses KDE Wallet and never changes
    the widget's wallet key. Deleting the encrypted folder from the app
    removes the folder and its key slots but leaves the widget's wallet entry;
    it is useless without the slot, and the widget's own remove or uninstall
    deletes it.
  - **A left-behind item.** When the Plasma widget deletes the folder
    (destroy, or `scripts/install.sh --uninstall-web-data`) or the app is
    uninstalled, they run no keyring tool, so the app's keyring item stays.
    It is useless without the slot file, but it stays in your keyring until
    you delete it there (for example in Seahorse, application `hearthwire`).
- **Chat in the app.** The Chat tab runs Qt WebEngine inside the app's own
  processes, with Chromium's sandbox always on. The app drops every
  `QTWEBENGINE*` environment variable except the one that switches screen
  reader support on, plus `SSLKEYLOGFILE` (TLS session keys) and the
  `CHROME_*` and `GOOGLE_*` names Chromium reads, before any web page
  exists; if one can't be dropped it does not start. It refuses
  `--webEngineArgs` and the Chromium switches that would weaken the sandbox
  or send data elsewhere (`--no-sandbox`, remote debugging, a proxy, a log
  or key-log file, and the like), and Qt's own `-platform` and `-plugin`
  options, and a `QT_QPA_PLATFORM` outside a short list (Wayland, X11,
  offscreen): vnc would serve the window over the network without a
  password. Qt's generic input plugin settings are dropped for the same
  reason (one of those plugins listens on UDP port 3333). The app has no
  default profile: every site has its own, in memory only with Stay signed
  in Off or in the encrypted folder, so Qt WebEngine's usual folders under
  `~/.local/share/QtWebEngine` and `~/.cache/QtWebEngine` are not created.
  Everything else (sites, sign-in, downloads, the clipboard, the owner
  check for local sites) works as described for the widget.
- **Links.** A link in a chat page goes to your browser only after you
  confirm it, through the desktop's portal (Qt asks it to open the address;
  the app starts no browser). That is the user-confirmed prompt (**Open
  example.net in your browser?**, Cancel is the default) for a link or
  window the page asks for, or your own click on **Open in browser**. A page
  can only cause the prompt right after your own click or key press on it.
  `https://` addresses go as they are; `http://` ones first show a "not
  secure" warning, once per site, and the site is remembered in the app's
  settings file (not in a backup). Other kinds of address are never opened.
  Chat sites other than your own Local one never get a prompt for an
  address on this computer or your home network; Local only for its own
  exact address. Your browser may keep the address in its history, and a
  clipboard manager may keep a link you copy.
- **Saved prompts.** Adding or replacing a saved prompt or persona opens
  `hearthwire-askpass`'s text box (the same program as the passphrase
  window, started by the helper with the same checks), never KDE's kdialog.
  The text box is plain text; you can paste into it and copy out of it,
  because it holds a prompt, not a secret. The text goes from the window to a
  new `0600` file inside the unlocked encrypted folder (the window's standard
  output is that file), never through a command line. The window is as locked down as the
  passphrase one (not dumpable, no core dumps, no files, network or D-Bus of
  its own).
- **Only Qt's own plugin and QML folders.** The app ignores the variables
  that name extra folders to load code from: Qt's (`QT_PLUGIN_PATH`,
  `QT_QPA_PLATFORM_PLUGIN_PATH`, `QML_IMPORT_PATH`, `QML2_IMPORT_PATH`) and
  those of GTK and GIO, which a GTK platform theme would load (`GTK_PATH`,
  `GTK_MODULES`, `GTK3_MODULES`, `GIO_EXTRA_MODULES` and the like). It
  refuses to start with the `-platformpluginpath` argument. The helper and
  the windows it opens get only a fixed list of the app's variables (paths,
  locale, session, display), none of these. A Qt theming plugin (a platform
  theme or style) therefore works only when installed system-wide in Qt's
  own plugin folder. This does not protect against the session itself:
  whoever can set the environment the app starts in (for example
  `LD_PRELOAD`) can still run code in it, so that environment must be one
  you trust. The app follows the Omarchy theme by reading
  `~/.local/state/omarchy/current/theme/colors.toml` (only its colours, only
  a file of yours that only you can change, at most 64 KiB); colours that
  would not be readable, such as a warning colour too close to the
  background, are replaced by the app's own, and so are the theme's
  critical, warning and good colours together when they are too grey or
  too alike in hue to tell apart.
- **QML folders only you or root can change.** The QML folders the app loads
  from (Qt's own, such as `/usr/lib/qt6/qml`) are used only when that folder
  and every folder above it belong to root or to you and nobody else can
  write to them (a root-owned sticky folder such as `/tmp` above it
  excepted). What is inside that folder (the module folders and their
  files) is not checked: it is trusted as installed. Any other folder is
  left out; the app logs how many, never which. If Qt's own folder is left
  out, the app does not start (exit 3).
- **One copy, and what other programs can ask it.** The app runs once per
  session. It owns the name `io.github.flybytechprog.hearthwire.hyprland` on
  your session bus, and launching it again (or `hearthwire-hyprland
  --toggle` / `--tab usage|chat|ollama`, for example from a Hyprland key
  binding) only asks the running copy to show itself on a tab, or to hide
  or show. That is all any program can ask it over the bus: show, hide, pick
  a tab, with the desktop's activation token so the window may take the
  focus. Nothing is read, returned, changed or started that way: no
  settings, no usage, no chat, no helper. Only your own programs can ask (a
  call from another user is refused), and a program of yours that takes the
  name first would only get those same requests. The activation token is
  never logged and never passed to the helper. Without a session bus the
  app simply runs on its own.
- **Notifications.** Usage alerts and settings-backup results are shown
  through the desktop's notification service (`org.freedesktop.Notifications`)
  with the same text as the widget's: the provider and limit names from the
  catalog, a whole percentage, or a fixed backup message; never helper
  output, sign-ins or chat. They are marked transient, so a daemon that
  honours that keeps no history of them, but the notification daemon in use
  (and any program watching your session bus) sees the text, and some
  daemons keep a history anyway. The app never logs their text.
- **Closing and Minimize.** Closing the window (its close button or
  Hyprland's close shortcut) quits the app, unless you turned on **Keep
  running in the background** (Settings → Omarchy; off by default): then it
  hides, and the app keeps running (refreshing usage, sending alerts, and
  writing the files of the opt-in extras below) until you launch it again or
  use `--toggle`. An open Settings window closes with it and changes not yet
  applied are dropped. The popup's Minimize
  button hides the window and the app keeps running (refreshing usage and
  sending alerts) until you launch it again or use `--toggle`/`--tab`;
  without a session bus Minimize leaves the window where it is, since
  nothing could bring it back.
- **Tray icon.** Opt-in (Settings → Omarchy, off by default, and only with
  Keep running in the background). While it is on, the app publishes an icon,
  a title and a tooltip on your session bus (the StatusNotifierItem and a
  menu), so any program of yours on that bus can read them. The tooltip holds
  provider names and percentages, no amounts, sign-ins or chat. Nothing is
  published while it is off, and nothing is written to disk. Only under
  Ubuntu's indicator-application watcher does Qt write a temporary icon PNG;
  Omarchy's tray does not. A tray menu action never passes the activation token
  on to the helper.

## Omarchy extras (hearthwire-hyprland)

These are opt-in extras of the Hyprland/Omarchy app. All of them are off until
you turn them on in the app's **Settings → Omarchy** page. Each one has a
Remove button, and each changes only files Hearthwire owns (plus one marked
block in `hyprland.lua`). How to use them, and how to remove them by hand if
the helper ever refuses, is in [Omarchy extras](omarchy.md).

### Usage written to disk (opt-in)

Everywhere else Hearthwire keeps the last usage readings in memory only. These
two switches are the exception. While one is on, the helper writes a small file
after each usage refresh:

- **Show in Omarchy's Agents panel** (and one switch per provider) writes one
  record per provider you switched on:
  `~/.local/state/omarchy/agents/usage/hearthwire-<provider>.json`
  (`$XDG_STATE_HOME` is used when set). Omarchy's own panel reads that folder.
- **Add bar module** makes the helper also write
  `~/.local/state/hearthwire/bar/usage.json`, which the bar module reads.

What is in them: the provider's display name followed by "(Hearthwire)", the
plan name, for each limit its caption (`Session · 5h` is written
`Session (5-hour)`, the form Omarchy reads), the percent used and the reset
time, the time of the reading, whether that reading is out of date, and fixed
sentences such as "Waiting for auth" or "These numbers may be out of date:
Hearthwire hasn't refreshed them recently." The
bar file holds the highest percent used over all tracked providers, a colour
class (normal, warn, critical) and a tooltip with one line per provider.

What never is in them: tokens, API keys, an account name or e-mail address,
error messages, raw provider replies and billing amounts. The helper builds
each file field by field from a fixed list, never by copying the provider's
reply. Text from a provider is limited to letters, digits, spaces and a few
marks (`% : . , ( ) / + -`); anything else is replaced by a fixed word. That
also means no `<`, `>`, `&` or quote can reach Omarchy's shell, which can show
rich text from some of its widgets (a quirk of Quickshell's text items), so a
provider's text can't turn into markup, a link or an image there.

How they are stored: files `0600`, in folders only you can reach, written
atomically (a temporary file, then a rename). The helper refuses a folder that
is a link, belongs to someone else or that others can write. It never makes
Omarchy's `agents/usage` folder; it makes `hearthwire/bar` (`0700`).

How long: the files stay until you switch the item off or remove it. Turning
the Agents panel off, or one provider off, deletes those records at once.
**Remove** of the bar module deletes the bar file. The files hold only the
latest reading; nothing older is kept. They are updated only while the app
runs, so with the app closed they go stale: the bar shows `–` after 125
minutes without an update. Omarchy's panel has no such rule: a record is
marked out of date only when it was written with an old reading, so with the
app closed the panel keeps showing the last numbers without a mark. (The 2.0
helper has a command that marks them when the app quits; the 2.0 app will use
it.)

For a provider with two or more accounts, a record of the 2.0 helper also
holds each account's limits. The accounts are only numbered ("Account 1"):
their names and folders are never in it.

Who can read them: you, and any program running as you. Omarchy's panel shows
the records to whoever sees your screen. If you turn on Omarchy's own agent
sync, Omarchy may copy the name and plan of Hearthwire's entries to your sync
folder; usage limits are not synced by Omarchy.

### The bar module

The bar module is a small Quickshell plugin that Omarchy loads into its own
shell, which is not sandboxed. So it is kept as small as possible and checked
by a script before every release. It can only read the bar file above: no
network, no program start, no other file, no secrets, no click action. It
shows its text as plain text only, and refuses a bar file that is over 4 KiB,
is not exactly our format, or holds a character outside the allowed set. Its
files are installed to `~/.config/omarchy/plugins/hearthwire-usage/` and
switched on and off with Omarchy's own `omarchy plugin enable` and `disable`.
The plugin code is trusted as installed from the package; if you edit it,
the helper treats it as yours and refuses to remove it (see the manual
steps).

### What setup changes on your computer

- **Key and window rules.** One module, `~/.config/hypr/hearthwire.lua`
  (`0600`, with your chosen key and the rules that float the app and its
  passphrase window), and one three-line block appended at the end of
  `~/.config/hypr/hyprland.lua`. Before any change the helper copies the file
  to `<name>.hearthwire-backup-<time>` (`0600`; the newest three stay). Those
  backups are copies of your Hyprland config, so they hold whatever your
  config holds; delete them by hand when you don't need them. The helper
  never reads or edits any of Omarchy's own files under its install folder
  (`$OMARCHY_PATH`, usually `/usr/share/omarchy`), `bindings.lua` or your other
  Hyprland files. If Hyprland reports a new config error after the change, the
  old file is put back.
- **Start at login.** One file, `~/.config/autostart/hearthwire-hyprland.desktop`
  (`0600`), that starts the app hidden when you log in.
- **Bar module.** The plugin folder above and the bar file. Turning it on makes
  Omarchy add one entry, `{"id":"hearthwire.usage"}`, to its own
  `~/.config/omarchy/shell.json`. **The helper never writes `shell.json`**;
  only Omarchy's own `omarchy plugin enable` and `disable` do, and `disable`
  puts the file back as it was.
- **A record of what was installed.** `~/.local/state/hearthwire/omarchy-setup.json`
  (`0600`) holds the chosen key and a hash of each file we made, so Remove
  only deletes files that are still exactly ours, and never one you edited.

### Programs the helper starts

For these extras the helper starts `hyprctl`, `omarchy-menu-keybindings`, and
the three Omarchy tools `omarchy`, `omarchy-plugin-catalog` and
`omarchy-shell`. All are found on your `PATH` and are never run from below
Omarchy's install folder. Each gets a fixed list of words as arguments, the
same on every run, runs in its own process group with a time limit and a size
limit on its output, and its output is never printed or logged. The key you
chose is never among those arguments: it is only in the helper's own
arguments (`--key`, from the app), which is not secret, is checked against a
strict pattern, and appears in `ps` while the helper runs. No file contents,
no usage and no secrets go into any argument or into your journal. The usual same-user note
applies: a program that comes earlier on your `PATH` would be run instead, as
for every tool Hearthwire starts.

### Removing everything

Open Settings → Omarchy and press each Remove, then uninstall the package.
Run Remove first: uninstalling the package does not touch your home folder, so
the key block, autostart file and bar module would stay behind. If the helper
refuses a Remove (it says a file is not safe, because you edited it), or the
app is already gone, use the manual steps in
[Omarchy extras](omarchy.md#removing-by-hand).

## Upgrading from Hearthside

The move from the former name is done once, by `scripts/install.sh` only; the
widget never does it. It copies no data:

- `~/.local/share/hearthside` (the encrypted folder, its key slots and any
  usage history) and `~/.config/hearthside` are renamed in place to their
  `hearthwire` names, and never merged: when both names hold data the installer
  stops. `~/.config/hearthside.notifyrc` is renamed too; if
  `~/.config/hearthwire.notifyrc` already exists it is kept and the old file is
  dropped.
- The Antigravity token cache in `~/.cache/hearthside` is deleted, not moved.
- The KDE Wallet key goes pipe to pipe between KDE's own programs, from wallet
  folder `Hearthside` to `Hearthwire`; it never passes through Hearthwire,
  process arguments, the environment, logs or a file. While it moves, both
  folders hold it. The old entry is removed only after the new one has opened
  the encrypted folder in a real unlock; if that fails, the new copy is removed
  and the old one stays. The empty `Hearthside` wallet folder stays until you
  delete it in KWalletManager.

One new item appears on disk, created by this move:
`~/.config/plasma-org.kde.plasma.desktop-appletsrc.hearthside-backup`, a copy
of Plasma's panel layout as it was before the widgets got their new id. It
holds what that file holds, including custom chat addresses in plain text, but
with mode `0600` so only you can read it. It is written once, and only if a
widget with the old id was found. It is removed automatically on the next
complete install that finds the move finished and a widget using the new id. A
rollback (`scripts/install.sh --rollback-hearthwire`) leaves it in place and
never writes one.

While the move runs the helper also holds the old name's lock file,
`/run/user/<uid>/hearthside/vault.lock`, which is in memory and holds no data.
