# Provider contracts

The implementation follows the macOS AI Usage menubar app, using Linux/XDG
equivalents for local storage. These endpoints are not public provider APIs,
so sanitized fixture tests protect the known response shapes.

## Discovery and failure behavior

The helper merges the process and login-shell `PATH`, then checks provider CLI
names and local data locations. The login-shell capture runs `$SHELL -ilc`
with a command built only from `echo` and `printenv`, so it works the same in
POSIX shells and fish. It reads only the allow-listed variables
`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `XDG_CACHE_HOME`, `XDG_CONFIG_HOME`,
`XDG_DATA_HOME`, and `PATH` (the 2.0 helper also reads `GROK_HOME` and
`XDG_STATE_HOME`, for Grok's env account and Omarchy's account registry, and
keeps what it captured for 10 minutes: see [Privacy](privacy.md)),
parses only the text between its begin and end markers, and ignores
startup-file noise. `--detect` runs only this discovery
step: it reads no credentials and makes no network requests.

Only tracked and installed providers are contacted. A sign-in file that cannot
be read or is not valid UTF-8 skips that source, and the next source is tried.
If a provider cannot be set up at all, only that provider reports a `storage`
failure; the others are still refreshed. Authentication and storage failures clear the widget's previous
reading; transient, rate-limit, and invalid-response failures preserve the
last successful reading in Plasma memory and mark it stale.

A failed token refresh is classified by what the token endpoint said, not as a
sign-out by default: a network error or a `5xx` reply is `transient`, a `429`
is `rate_limited` with a cooldown from `Retry-After`, and only a `4xx` grant
error (or an explicit logout flag) reports the provider as signed out. This
applies to Cursor, Antigravity, and Grok. Cursor and Grok also refresh early;
an early refresh that fails while the access token is still valid is not
reported at all (see their sections).

The helper never follows HTTP redirects: a 3xx from a provider is reported as
a failed request (`invalid-response`), never sent on to the `Location`
address with the credentials.

Every request has a per-read socket timeout (15 s by default) and an overall
deadline of 20 s across connect, TLS handshake, headers and body (every
step except the name lookup, which cannot be interrupted); a server
that drips its answer past the deadline is cut off and the request fails like
an unreachable provider. Bodies are read up to 1 MiB; a larger body (declared
or streamed) fails the request instead of being read into memory.

`Retry-After` accepts seconds or an HTTP date and defaults to five minutes
when missing or unparseable. The resulting cooldown is clamped to between now
and one hour from now (task 030; it was 24 hours), so a bad header can't
park a provider for long. GitHub's `x-ratelimit-reset` (epoch seconds) gets
the same clamp.
Cooldowns are held in Plasma memory and are not written to disk, except
Claude Code's read pace, which every helper run shares (see Claude Code).

Every provider clamps a window's `used_percent` to 0..100 before it reaches
the snapshot (task 028), so "Used" and "Left" modes always agree. A provider
reply with a known period but no percentage is an `invalid_response`, never
a made-up 0 %.

### Usage snapshot (`--json`, schema v2)

`hearthwire --json` (and `--providers=a,b`) prints one line of compact JSON
(`separators=(",", ":")`, UTF-8 not escaped). `--catalog` and `--detect` print
the same object with an empty `providers` list. Keys appear in this order:

| Key | Type | Meaning |
|-----|------|---------|
| `schema_version` | int | Always `2` for this layout. |
| `generated_at` | ISO 8601 string | UTC time the snapshot was built. |
| `catalog` | list | One entry per supported provider (from `core/catalog.py`, mirrored in `ProviderCatalog.js`): `provider_id`, `display_name`, `icon`, `executable_names`, `installation_indicators`, `default_metric`, `color`, `metrics` (`id`, `title`, `short_label`). |
| `installed_provider_ids` | list of strings | Detected providers, in catalog order. |
| `providers` | list | One object per tracked, installed provider (below). |

Each `providers[]` object:

| Key | Type | Meaning |
|-----|------|---------|
| `provider_id`, `display_name`, `icon` | string | As in the catalog. |
| `plan` | string or null | Plan label, for example `Max 20x`. |
| `status` | string | `ok`, `unauthenticated`, `error`, `rate_limited` (`stale` exists in the model but the helper never emits it). |
| `failure_kind` | string or null | `authentication`, `transient`, `rate_limited`, `invalid_response`, `storage`; null when `ok`. |
| `error_message` | string or null | Fixed text; never a token, a response body or a path. |
| `retry_at` | ISO string or null | Cooldown end for `rate_limited` (from `Retry-After`). |
| `last_updated` | ISO string or null | Set on `ok`; also on a `paused` provider that keeps its last good numbers. |
| `available_metrics` | list of strings | Window kinds, then `credits` or `extra_usage` when `billing_usage` is set. |
| `billing_usage` | object or null | `kind` (`bounded_spend`, `unbounded_spend`, `flex_credit_balance`) plus only the fields that are set: `used_amount`, `limit_amount`, `currency_code`, `remaining_credits`, `usd_value`. |
| `windows` | list | Each `{caption, kind, used_percent (0..100), color, resets_at}`; `color` is the fixed 60/85 band colour and is not read by the current frontends. |

The snapshot never holds credential data. `tests/test_golden_snapshots.py`
pins the exact bytes per provider and scenario (ok, refresh, `429`, `5xx`,
changed schema) in `tests/fixtures/golden/`; a change there is a contract
change and must be called out in review.

Schema v3 is asked for with `--schema=3` (next section); a plain `--json`
keeps printing these v2 bytes unchanged for all of 2.x.

### Usage snapshot v3 (`--json --schema=3`)

The 2.0 helper (`crates/`) prints schema v3 when asked with
`hearthwire --json --schema=3` (`--schema 3` also works; `3` is the only
accepted value, and the option may be given once). It accepts `--providers=`
as v2 does. The 1.x helper has no `--schema` option. 2.0 frontends always ask
for v3. The types, the serializer and the rules below live in
`crates/hw-contract/src/v3.rs`; the code is the reference where this text
and the code differ.

The output is one line of compact JSON (no spaces, UTF-8 not escaped) and a
newline. Keys appear in the order of the tables below. Numbers are printed in
the shortest form that reads back the same value; an integer stays an integer
(`100`) and a fraction keeps its point (`67.0`). Readers compare numbers by
value, not by text.

Parsing is strict: an unknown key, a missing key and a repeated key are all
refused. A key whose type says "or null" is always present, with `null` when
it has no value.

Top level:

| Key | Type | Meaning |
|-----|------|---------|
| `schema_version` | int | Always `3`; any other value is refused. |
| `helper_version` | string | The running helper's version, three dot-separated numbers (`2.0.0`), each 1 to 5 digits. |
| `generated_at` | time string | UTC time the snapshot was built. |
| `providers` | list | One object per provider account (below). |

Times are UTC in the form `YYYY-MM-DDTHH:MM:SSZ`, with `.ffffff`
(six digits of microseconds) before the `Z` only when the microseconds are
not zero, for example `2027-01-15T12:00:00.123456Z`. A `+00:00` suffix or a
`.000000` fraction is refused. Years run from 1 to 9999.

Each `providers[]` object:

| Key | Type | Meaning |
|-----|------|---------|
| `id` | string | Catalog provider id (`claude`, `codex`, `cursor`, `antigravity`, `copilot`, `devin`, `grok`). |
| `account` | object | Which account of the provider this is (below). |
| `status` | string | `ok`, `paused`, `unauthenticated`, `rate_limited`, `error`, `not_installed`. |
| `failure_kind` | string or null | `authentication`, `storage`, `transient`, `rate_limited`, `invalid_response`, `not_shared`; null when `ok`. |
| `message` | string or null | One fixed sentence from the vocabulary below; null when `ok`. |
| `retry_at` | time string or null | Cooldown end for `rate_limited` (from `Retry-After`). |
| `fetched_at` | time string or null | When the shown numbers were measured. |
| `stale` | bool | `true`: the last good numbers are kept past a failed check. |
| `plan` | string or null | Plan label, for example `Max 20x`. |
| `windows` | list | Usage windows (below). |
| `billing` | object or null | Spend or balance figure (below). |
| `available_metrics` | list of strings | The window ids, then the billing metric, each once, in that order. |

The states that are new in v3:

- `paused`: the sign-in lapsed and Hearthwire does not refresh it (2.0 is
  read-only toward other tools' credentials by default). The last good
  numbers may be kept with `stale: true`. Its `failure_kind` is
  `authentication` and its message is always the one `paused` sentence of
  the vocabulary below.
- `not_installed`: a provider that is not installed. It carries no
  numbers: no windows, no billing, no `fetched_at`, never stale.
- `not_shared` (a `failure_kind`): the tool does not share its usage with
  Hearthwire.

`providers[].account`:

| Key | Type | Meaning |
|-----|------|---------|
| `key` | string | 12 lowercase hex digits: the first 12 of the SHA-256 over the canonical path of the tool's config folder (for example `~/.claude` resolved), not over `$HOME`, a token or an email. |
| `label` | string | Display name of the account (rules below). |
| `source` | string | Where the account was found: `default` (the tool's default folder), `env` (a folder from the tool's environment variable, such as `CLAUDE_CONFIG_DIR`, `CODEX_HOME` or `GROK_HOME`), `omarchy` (Omarchy's account registry, read-only). |
| `primary` | bool | The provider's primary account; at most one per provider. |

A label is the Omarchy registry label, else a name from the folder
(`~/.claude` gives `Default`). It is 1 to 64 characters with no control
character, and it never contains an email: any `@` is refused, not only
address-shaped text. When the name would hold an `@`, discovery uses a
neutral label such as `Account 2` instead. Window labels follow the same
rules.

Accounts (2.0). Each provider lists, in this order:

1. The env home, when its variable is set to an absolute path:
   `CLAUDE_CONFIG_DIR`, `CODEX_HOME` or `GROK_HOME`. `source: env`, never
   `primary` (Omarchy selects added accounts by these variables). It comes
   first because it is the account 1.x read. A variable that names the
   default folder itself (`CLAUDE_CONFIG_DIR=~/.claude`) is the default
   account below, not an env account.
2. The default folder (`~/.claude`, `~/.codex`, `~/.grok`, `~/.cursor`,
   `~/.config/github-copilot`, `~/.local/share/devin`,
   `~/.gemini/antigravity-cli`): `source: default`, `primary: true`. It is
   listed when it or one of its sign-in files exists, or when nothing else
   was found (so "Not logged in" still shows).
3. Omarchy's registry,
   `$XDG_STATE_HOME/omarchy/agents/accounts/<claude|codex|grok>.json`
   (else `~/.local/state/...`; Omarchy keeps no agy accounts): `source:
   omarchy`. It is read only, as a regular file of the current user, and only
   `home`, `label` and Claude's `login` are taken. Tokens, emails and plans
   are never read. At most 16 accounts per file. `home` is the tool's own
   folder; an empty `home` is Omarchy's primary account, `~/.claude`,
   `~/.codex` or `~/.grok`, and marks that card `primary`. A Claude account's
   sign-in is read at its `login` (where Omarchy keeps it now: `~/.claude` for
   the seated account, `accounts/claude/.primary` for an unseated primary),
   not at its `home`. A registry with fewer than 2 usable accounts is ignored,
   as Omarchy does, so a single account shows as "Default". Only usable
   entries count (those that pass the checks above); Omarchy counts every
   entry with an `id`. So a registry with one good and one broken entry shows
   one "Default" card here, where Omarchy shows 2 accounts. This is intended:
   no card is shown for a folder the helper refuses to read.

   Each registry is read under Omarchy's registry lock next to it,
   `accounts/.claude.lock`, `.codex.lock` or `.grok.lock`, taken as a shared
   `flock` (opened read-only, never created, never through a link). Omarchy's
   own Claude usage collector takes `.claude.lock` the same way; for Codex and
   Grok it was not checked whether Omarchy's readers take it. A shared take
   waits only for a process that holds the lock exclusively (which Omarchy
   steps do that was not recorded). No lock file at all is read without one. For Claude the lock is held from the
   registry read through the run's local sign-in reads (each account's sign-in
   file is read then, with the listing) and released before the first request;
   no lock is held across a request. A Claude refresh (`--refresh=claude`,
   refused for now: see Claude below) is meant to re-read the sign-in later,
   under Claude Code's own locks, not under this one.

   While another process holds the lock exclusively (an account switch, for
   example), the read waits up to 5 seconds. If
   it is still busy, or the lock file is not a regular file of the current
   user, the registry is read without the lock for its list only (folders and
   labels), and none of its accounts is read or fetched in that run: each
   shows its last good numbers, marked stale, with "Omarchy is switching
   accounts. The last numbers are shown." An account with no
   last good reading is left out, unless that would leave no card at all; then
   the first one shows that sentence alone. Accounts the registry does not
   list (an env folder, a default folder the registry does not name) are read
   as usual.

Joins, in two passes, so the registry's order does not matter:

1. The same folder found twice is one account. A registry entry for a folder
   already listed gives it the registry label and `source: omarchy` (so the
   default card carries the primary's label), makes it `primary` when the
   entry is the primary, and keeps its place. For Claude the card's sign-in
   is then read at the entry's `login`. So after a switch the primary's card
   (keyed by `~/.claude`) reads `accounts/claude/.primary`, and the seated
   account's card (keyed by its own `home`) reads `~/.claude`: two cards.
2. Two Claude accounts whose sign-in file is in the same folder are one
   account: a registry entry joined that way gives an unmarked card its
   label and `source: omarchy`. The card keeps its own folder.

v3 lists and reads every account. v2 lists one entry per provider, the
account 1.x read (the env or the default folder, without the registry), and
reads only that one, so no other account's token is sent and no other `agy`
is started.

`providers[].windows[]`:

| Key | Type | Meaning |
|-----|------|---------|
| `id` | string | Metric id (table below). |
| `kind` | string | `session`, `daily`, `weekly`, `monthly`, `scoped`; fixed per `id`. |
| `label` | string | Window caption, for example `Session · 5h`. |
| `used_percent` | number | Clamped to 0..100. |
| `resets_at` | time string or null | When the window resets. |
| `scope` | string or null | The model name for a `scoped` window; null otherwise. |

A `scoped` window is a limit on one model. Its period is not in `kind`: it
comes from the `id` (`spark` is the session-length Spark window,
`spark_weekly` the weekly one; the same for `claude_pool` and
`claude_pool_weekly`). Frontends read the period from the `id`.

Metric ids per provider, with their v3 `kind` and `scope` (from
`crates/hw-contract/src/catalog.rs`):

| Provider | Metric id | v3 `kind` | `scope` |
|----------|-----------|-----------|---------|
| `claude` | `session` | `session` | null |
| `claude` | `weekly` | `weekly` | null |
| `claude` | `sonnet` | `scoped` | `Sonnet` |
| `claude` | `fable` | `scoped` | `Fable` |
| `claude` | `extra_usage` | billing only (money) | |
| `codex` | `session` | `session` | null |
| `codex` | `weekly` | `weekly` | null |
| `codex` | `spark` | `scoped` (session period) | `Spark` |
| `codex` | `spark_weekly` | `scoped` (weekly period) | `Spark` |
| `codex` | `credits` | billing only (credits balance) | |
| `cursor` | `total_usage`, `auto_usage`, `api_usage` | `monthly` | null |
| `antigravity` | `session` | `session` | null |
| `antigravity` | `weekly` | `weekly` | null |
| `antigravity` | `claude_pool` | `scoped` (session period) | `Claude` |
| `antigravity` | `claude_pool_weekly` | `scoped` (weekly period) | `Claude` |
| `copilot` | `credits` (premium requests), `chat`, `completions` | `monthly` | null |
| `devin` | `daily` | `daily` | null |
| `devin` | `weekly` | `weekly` | null |
| `grok` | `weekly` | `weekly` | null |

`credits` is a monthly window for Copilot and the billing metric for Codex.
Codex never has a `credits` window: its credits are only the billing
balance (rule `codex credits window` below).

`providers[].billing` (null when the provider reports no billing figure):

| Key | Type | Meaning |
|-----|------|---------|
| `kind` | string | `spend` or `balance`. There is no `credits` kind. |
| `used` | number | The figure the kind measures: the amount spent for `spend`, the amount remaining for `balance`. |
| `limit` | number or null | The spend limit; null for an unbounded spend and for a balance. |
| `currency` | string | An ISO 4217 code (`USD`), or `credits`. `credits` only with kind `balance`. |
| `decimal_places` | int | The currency's ISO 4217 minor units: 2 for most codes, 0 for codes such as `JPY` or `KRW`, 3 for codes such as `KWD`; 0 for `credits`. |
| `value` | object or null | The money worth of a balance (below). Always present. Only a `balance` may have one; a `spend` always has `null`. A balance whose money worth is not known also has `null` (never a made-up `0.00`). |

`billing.value`:

| Key | Type | Meaning |
|-----|------|---------|
| `amount` | number | The worth. |
| `currency` | string | An ISO 4217 code, never `credits`. |
| `decimal_places` | int | That currency's minor units. |

How a 1.x `billing_usage` becomes v3 `billing`:

| 1.x `kind` | v3 `kind` | `used` | `limit` | `currency` | `value` |
|------------|-----------|--------|---------|------------|---------|
| `bounded_spend` | `spend` | `used_amount` | `limit_amount` | `currency_code` | null |
| `unbounded_spend` | `spend` | `used_amount` | null | `currency_code` | null |
| `flex_credit_balance` (Codex) | `balance` | `remaining_credits` | null | `credits` | `usd_value` in `USD` with 2 places, or null when 1.x had no `usd_value` |

The billing metric in `available_metrics` is `credits` for a figure in
credits and `extra_usage` otherwise.

Rules the helper checks before it prints (and a reader can check after
parsing), each with the fixed rule word it fails with:

- `helper_version`: three dot-separated numbers.
- `account listed twice`: each (provider id, account key) pair appears once.
- `two primary accounts`: at most one `primary: true` per provider.
- `ok with a failure`: an `ok` provider has `failure_kind` and `message`
  null.
- `rate_limited failure_kind`: a `rate_limited` provider has `failure_kind`
  `rate_limited`.
- `not_installed with numbers`: a `not_installed` provider has no windows,
  no billing, no `fetched_at`, and is not stale.
- `stale without fetched_at`: `stale: true` needs a `fetched_at`.
- `window metric`: a window `id` is a window metric (not `extra_usage`).
- `window id/kind/scope`: the window `id` is one of the provider's metrics,
  and its `kind` and `scope` are the ones in the table above.
- `codex credits window`: a `codex` provider has no window with id
  `credits` (Codex credits are billing only, a `balance`; a `credits`
  window is Copilot's premium requests).
- `used_percent`: 0 to 100.
- `billing metric`: the billing metric (`credits` or `extra_usage`) is one of
  the provider's metrics.
- `billing decimal_places`: the currency's minor units.
- `credits only as balance`: currency `credits` only with kind `balance`
  (a balance in money is allowed).
- `value only with balance`: a `spend` has `value: null`.
- `value currency`: an ISO 4217 code, never `credits`.
- `value decimal_places`: the value currency's minor units.
- `available_metrics`: exactly the window ids, then the billing metric,
  each once, in that order.

The types refuse the rest: an account key that is not 12 lowercase hex
digits, a label that breaks the label rules, a message outside the
vocabulary, an unknown status, kind or source, and a time in another form.
A currency is three uppercase letters or `credits`; anything else fails
`billing decimal_places` or `value currency`. If the helper's own snapshot
fails a check, it prints nothing on stdout and stops with "hearthwire: the
snapshot could not be printed" (exit 1). The error names only the rule word,
never the offending value.

Compatibility with v2:

- `hearthwire --json` without `--schema` prints v2 byte-identically to 1.x
  for all of 2.x; it is removed in 3.0. The 2.0 helper builds both forms
  from the same internal snapshot (`crates/hw-contract/src/v2.rs`).
- `--catalog` stays v2 in 2.0. `--catalog --schema=3` is refused with
  "hearthwire: --schema applies to usage runs only" (exit 2).
- Removed in v3: `windows[].color` (the frontends colour by their own
  warn/critical settings), `catalog` (only `--catalog` prints it), `icon`
  and `display_name` (both come from the catalog), and
  `installed_provider_ids`.
- Renamed in v3: `provider_id` → `id`, `error_message` → `message`,
  `last_updated` → `fetched_at`, `billing_usage` → `billing`, and in windows
  `caption` → `label` and the old `kind` (the metric id) → `id`; the new
  window `kind` is the period.
- `used_percent`: every provider already clamps it to 0..100 before the
  snapshot. The v3 serializer clamps it again; the v2 serializer does not
  clamp, so v2 prints the value it is given, as 1.x did.

How the v3 states appear in v2:

| v3 | v2 |
|----|----|
| `status: paused` | `status: unauthenticated`, with its message, the `paused` sentence (the 1.x widget shows a sign-in hint). |
| `status: not_installed` | Not listed in `providers`. |
| `failure_kind: not_shared` | `failure_kind: authentication`. |
| `fetched_at` | `last_updated` (so a paused provider with kept numbers has one). |
| `stale`, `account` | No v2 form. |
| Times | `+00:00` instead of `Z`, same microseconds rule. |

`installed_provider_ids` in v2 lists the installed providers in catalog
order.

Message vocabulary. `message` (and v2 `error_message`) is always one of
these sentences, word for word (`crates/hw-contract/src/vocab.rs`). No server
text, path, token or account name can reach it. Two templates carry only a
three-digit HTTP status from 100 to 599:

- `<who> usage request failed (<status>).`, where `<who>` is `Claude`,
  `Codex`, `Copilot`, `Cursor`, `Devin` or `Grok`.
- `<who> token refresh failed (<status>).`, where `<who>` is `Claude` or
  `Codex`.

Claude Code, Codex and Grok when Omarchy's registry lock is busy or not a
regular file of the current user (new in 2.0; `failure_kind: transient`; see
Accounts above):

```text
Omarchy is switching accounts. The last numbers are shown.
```

Any provider that is `paused` (new in 2.0; `failure_kind: authentication`):

```text
Limits paused. Run the CLI once to renew the sign-in.
```

Claude Code:

```text
Claude could not be reached.
Claude is rate limited. Try again later.
Claude returned an invalid refreshed token.
Claude returned unreadable usage data.
Not logged in. Run `claude` to authenticate.
Re-login for live usage. Run `claude` and sign in again.
Session expired. Run `claude` to log in again.
Token expired. Run `claude` to log in again.
Claude Code credentials could not be updated.
Claude Code is being read by another process. Try again shortly.
Claude Code is being refreshed by another process. Try again shortly.
Your Claude organization doesn't allow OAuth sign-ins, so its usage can't be read. Signing in again won't change this.
```

Codex:

```text
Codex could not be reached.
Codex is rate limited. Try again later.
Codex returned unreadable usage data.
Not logged in. Run `codex` to authenticate.
Token expired. Run `codex` to log in again.
Usage not available for API key.
Session expired. Run `codex` to log in again.
Token conflict. Run `codex` to log in again.
Token revoked. Run `codex` to log in again.
Codex credentials could not be updated.
Codex is being refreshed by another process. Try again shortly.
```

GitHub Copilot:

```text
Copilot returned unreadable usage data.
Copilot usage data is unavailable for this account.
Copilot usage response changed.
GitHub Copilot could not be reached.
GitHub Copilot is rate limited. Try again later.
GitHub token expired. Run `gh auth login` again.
Not logged in. Sign in to GitHub Copilot or run `gh auth login`.
```

Cursor:

```text
Cursor could not be reached.
Cursor could not refresh its session.
Cursor is rate limited. Try again later.
Cursor quota response changed.
Cursor returned unreadable usage data.
Cursor session could not be saved.
Cursor session expired. Sign in again.
No active Cursor subscription.
Not logged in. Sign in through Cursor.
Cursor's editor sign-in is encrypted and can't be read. Signing in to the Cursor CLI (`agent login`) may help.
```

Devin:

```text
Devin could not be reached.
Devin is rate limited. Try again later.
Devin quota data is unavailable.
Devin quota response changed.
Devin returned unreadable usage data.
Devin session expired. Run `devin auth login`.
Not logged in. Run `devin auth login`.
```

Grok:

```text
Grok could not be reached.
Grok could not refresh its session.
Grok credentials could not be updated.
Grok is rate limited. Try again later.
Grok quota response changed.
Grok returned unreadable usage data.
Grok session expired. Run `grok login`.
Grok sign-in data could not be read.
Grok weekly quota is unavailable for this account.
Not logged in. Run `grok login`.
Grok is being refreshed by another process. Try again shortly.
```

The 2.0 helper refreshes no provider (see [The 2.0 helper](#the-20-helper)),
so it never shows the refresh sentences: Codex's "Session expired", "Token
conflict", "Token revoked" and "credentials could not be updated", and Grok's
"could not refresh its session", "credentials could not be updated" and
"session expired"; nor Claude's "Session expired", "returned an invalid
refreshed token", "credentials could not be updated" and "is being
refreshed", Cursor's "could not refresh its session", "session could not be
saved" and "session expired", Antigravity's "could not refresh its session",
or the "<who> token refresh failed (<status>)." template. They stay in the
list for the 1.x helper, and so do "Codex is being refreshed by another
process. Try again shortly." and Grok's sentence of the same form.

Antigravity:

```text
Antigravity could not be reached.
Antigravity could not refresh its session.
Antigravity is rate limited. Try again later.
Antigravity quota response changed.
Antigravity returned unreadable usage data.
Antigravity session expired. Sign in again.
Install Antigravity's CLI.
Not logged in. Sign in through Antigravity.
Not logged in. Sign in through Antigravity. A sign-in kept in the desktop keyring needs the setting "Let Antigravity use the session bus".
Antigravity could not use the session bus.
```

The five "returned unreadable usage data" sentences of Copilot, Cursor,
Devin, Grok and Antigravity, and "Install Antigravity's CLI.", are new in
2.0. An answer the transport refuses (over the size cap, or not a readable
reply) reports `invalid_response` with the unreadable sentence; the
provider's "response changed" sentence stays for an answer that was read
but has the wrong shape. "Install Antigravity's CLI." is an `error` with no
failure kind. The keyring hint (new in 2.0) is the `unauthenticated` sentence
of an agy that asked for a sign-in while the session-bus setting was off
(with the setting on it is the plain "Not logged in. Sign in through
Antigravity."). "Antigravity could not use the session bus." (new in 2.0,
`unauthenticated` too) is the same case with the setting on but the helper's
bus address refused or missing.

Any provider, when its check fails unexpectedly (`transient`):

```text
Claude Code could not be refreshed.
Codex could not be refreshed.
Cursor could not be refreshed.
Antigravity could not be refreshed.
GitHub Copilot could not be refreshed.
Devin could not be refreshed.
Grok could not be refreshed.
```

Any provider that cannot be set up at all (`storage`; Grok's sentence is in its own list):

```text
Claude Code sign-in data could not be read.
Codex sign-in data could not be read.
Cursor sign-in data could not be read.
Antigravity sign-in data could not be read.
GitHub Copilot sign-in data could not be read.
Devin sign-in data could not be read.
```

Tests that pin the contract:

- `crates/hw-contract/tests/goldens.rs`:
  `every_v2_golden_reserializes_byte_equal` parses each of the 32 v2
  goldens in `tests/fixtures/golden/` and prints it back byte for byte;
  `every_v3_golden_passes_the_schema_and_round_trips_by_value` checks the
  32 v3 goldens in `tests/fixtures/golden-v3/` (same scenario names) against
  the schema and compares them as parsed JSON values, numbers by value;
  `v3_goldens_agree_with_v2_goldens` checks every v3 field that has a v2
  source against the v2 golden of the same scenario;
  `synthetic_scenarios_build_the_goldens` builds both forms from one model;
  `v3_prints_keys_in_plan_order` pins the key order;
  `v3_schema_refuses_rule_breaks` refuses single changes to a golden.
- `crates/hw-contract/tests/rules.rs`: one `v3_rule_*` test per rule above,
  each a single change to a valid snapshot, refused with that rule word, plus
  `v2_maps_paused_not_installed_and_not_shared` (the v2 mapping, as literal
  bytes) and `v3_keeps_the_new_states`.
- `crates/hearthwire/tests/golden_runner.rs` runs the built helper (with the
  test-only `test-transport` feature) on fixture scenarios under a cleared
  environment and compares stdout with the v2 golden (bytes) or the v3 golden
  (parsed values). It refuses a helper built without that feature.
- `crates/hearthwire/tests/catalog_sync.rs` runs `hearthwire --catalog` and
  compares it field by field with `plasmoid/contents/ui/ProviderCatalog.js`.
  The 1.x `tests/test_catalog_sync.py` does the same for `core/catalog.py`.

The v3 goldens were derived from the v2 goldens of the same scenario: the
renames and mappings above, times with `Z`, `stale: false`, and one account
per scenario with `label` `Default`, `source` `default`, `primary` `true`,
`helper_version` `2.0.0`, and a `key` over the fixture folder `/hw-golden/`
plus the provider's first installation indicator (for example
`/hw-golden/.claude` gives `8c7c04805c34`). The Antigravity v3 goldens are the
exception since 037c: their `key` is over agy's own folder
`/hw-golden/.gemini/antigravity-cli` (`ccf7c24127e3`), the folder the 2.0
helper reads Antigravity through. A change to any golden is a contract
change and must be called out in review.

## The 2.0 helper

The Rust helper of 2.0 (`crates/`) replaces the 1.x Python helper; the
provider sections below say where it differs. It is not released yet, and
the widget and the app still run the 1.x helper; they get the settings below
with the 2.0 frontends.

### Read only by default

The 2.0 helper refreshes no provider's sign-in, never sends a refresh
token, and writes no other tool's file or keyring item. The read-only rule
for Claude Code, Codex, Cursor and Grok: a token whose expiry has not passed
is sent for the usage request (also within the five minutes before it, where
1.x refreshed early); one past its expiry is `paused` and no request is sent;
a token the usage request refuses is `paused` too (Claude and Codex: "Token
expired. ..." when the sign-in has no refresh token at all). Copilot and
Devin answer as in 1.x, which never refreshed them; agy reads its own
sign-in itself.

- `--refresh=IDS` (comma-separated catalog ids, given once; default empty:
  read only) names the providers whose sign-in the helper may refresh. In
  2.0 it changes nothing for any provider:
  - `claude` is refused in every build with "hearthwire: --refresh=claude is
    held back until it can take all of Claude Code's locks" (exit 2, nothing
    on stdout), also next to other ids. See [Claude Code](#claude-code).
  - `codex` and `grok` are accepted and never refresh: neither tool has a
    lock that would keep a refresh from racing its own CLI (see
    [Codex](#codex) and [Grok](#grok)).
  - `cursor`, `copilot`, `devin` and `antigravity` are accepted and never
    refresh: Cursor would need a write, 1.x never refreshed Copilot or Devin,
    and agy reads its own sign-in.
- `--session-bus=IDS` (given once; default none): the providers whose own
  program may use your session bus. Only `antigravity` is accepted; any other
  id stops the helper with "hearthwire: unknown, repeated or invalid option"
  (exit 2). What it allows is in [Antigravity](#antigravity).

Neither option holds a secret. An unknown id in either one is refused the
same way as an unknown option.

Every run of the 2.0 helper, whatever the command, first sets
`PR_SET_DUMPABLE` to 0; a failure there is ignored. No other program of the
user, its parent included, can then attach to it or open its
`/proc/<pid>/mem`, `environ` or `fd`, and the kernel writes no core dump of
it. In 1.x only the worker of `--vault` and `--prompts` does this. What it
does not protect:

- the sign-in files, keyring entries and saved prompts themselves: a program
  of yours can still read them where they are kept;
- against root, or a program that already traces the helper or opened its
  memory before that first step (such as a debugger that started it);
- the programs the helper starts (agy, `secret-tool`, a dialog): they are
  ordinary programs again.

### Desktop commands

The 2.0 helper has the 1.x commands described below (`--detect`,
`--web-data`, `--prompts`, `--read-dropped`, `--port-owner`,
`--install-info`, `--usage-history`, `--settings-backup`,
`--chat-http-warned`, `--omarchy-setup`, `--agents-panel`), with the same
options, replies, exit codes, front-end rules and files: 1.3 and 2.0 read
each other's. So does `--vault` (see
[The encrypted folder in 2.0](#the-encrypted-folder-in-20), also for
`--web-data purge`). What differs:

- A usage error prints one fixed sentence on stderr and never names an option
  or a value. `--data` and `--migrate` have their own; both are refused in
  every form (exit 2, nothing on stdout). 2.0 does not move the data of
  release 1.0; 1.3 does.
- `--prompts` has no worker process: the helper the front end started runs the
  job itself. SIGTERM, SIGHUP and SIGINT stop the job as described under
  [Signal handling](#signal-handling), but SIGKILL does not: the text box gets
  SIGTERM, and its file, `library/pending-<pid>-<16 hex>.tmp`, can stay in the
  encrypted folder until the next `--prompts add` or `replace` deletes it
  (1.x's worker deleted it at once). No reply lists it.
- An internal error (a panic) of one of these commands gives
  `{"ok":false,"error":"os-error"}` (`unreadable` for `--port-owner`) and exit
  0, as in 1.x, and also the one fixed line `hearthwire: internal error` on
  stderr, where 1.x prints nothing. It never says what failed.
- `--port-owner` looks up the `ollama` account in `/etc/passwd` only, not
  through the system's other account sources (NSS). A listener of an `ollama`
  account that only those know (systemd's `DynamicUser`, `/usr/lib/passwd`,
  LDAP) is `other`.
- `--install-info`: a copy of the helper is an executable file `hearthwire` in
  a `bin` folder (`~/.local/bin` for `user_helper`; `/usr/bin` or
  `/usr/local/bin` for `system_helper`; links are followed), or a 1.x package
  (`hearthwire/__init__.py`) in a `python3*/site-packages` or `dist-packages`
  folder below `~/.local/lib`, or below `/usr/lib`, `/usr/lib64`,
  `/usr/local/lib` or `/usr/local/lib64`. `helper` is `user` or `system` when the
  running program is in such a `bin` folder, else `other`.
- `--web-data remove-site` looks for held `LOCK` files up to 511 folder levels
  below the site's folder (as deep as it can delete), 2,000,000 entries and 30
  seconds, where 1.3.1 and older stop at 16 levels and 200,000 entries, so a page that
  stores very much can't keep its own data from being deleted. Beyond a limit
  the reply is `os-error`, as in 1.x, and nothing is deleted. An open file whose
  path is too long for the kernel to give (4096 bytes or more) counts as in the
  folder (`busy`) when it is on the folder's device or a device can't be read.
- `--settings-backup` also knows `sessionBus`: `""` (the default) or
  `antigravity`. 1.3 reads a backup of 2.0 and drops that key (it counts as
  one dropped setting).
- `--usage-history` can also reply `applet-not-found` and `bad-frontend`.
- `--agents-panel stale` (the app's quit) marks Hearthwire's records in
  Omarchy's Agents panel out of date and keeps their numbers. Reply
  `{"ok":true,"marked":N}`, or `unsafe-file` / `os-error` as for `clear`.
- The records (see [Agents-panel records](#agents-panel-records)):
  - a limit of a session, weekly or monthly window also has
    `"title":"Session"`, `"Weekly"` or `"Monthly"`;
  - `usageStatusText` is `Limits paused` for a paused provider and
    `Sign-in expired` for every sign-in problem;
  - `limitsStale` is also true for numbers kept past a failed check;
  - a provider with two or more accounts also has `accounts`, one entry each:
    `label` (`Account 1`, `Account 2`, ...: never an account's name),
    `limits`, `stale`, `fetchedAt`, `usageStatusText` and `authHelpText`. The
    fields above it describe the primary account. Only a run with
    `--schema=3` reads more than one account.

### The encrypted folder in 2.0

`--vault status`, `create`, `unlock`, `lock`, `change-passphrase` and
`destroy` work as in 1.x (see [Commands](#commands) and
[Signal handling](#signal-handling)): the same options, replies, exit codes,
dialogs, folders and modes. What differs:

- **The KDE Wallet key slot** works as in 1.x (see
  [Commands](#commands)): `add-key`, `remove-key`, `unlock --method wallet`,
  `auto-unlock`, and `wallet` and `missing` in `status`. The differences:
  - `create` with a slot of an older folder deletes the slot's files and leaves
    the key in the wallet: there is one entry per user, so another data folder
    may use it. A new `add-key` replaces it.
  - After a stop, no new password prompt opens. When the wallet is known to be
    locked by then, `add-key` leaves its spare entry
    `encrypted-chat-folder.new` and `remove-key` the entry itself, and the reply
    is `interrupted`; the next `add-key` or `remove-key` deletes it. A stop
    after `destroy` or `purge` deleted the files is different: they finish, so
    KDE Wallet may still ask for its password then.
  - When the swap of the slot's files itself fails, the old slot is put back
    too, not only when the wallet fails.
- **The app's keyring slot** works as in 1.x (see "Secret Service" under
  [Commands](#commands)): the same commands, the same item, slot file, tools,
  replies and time limits, and `keyring`, `keyringStorage` and `missing` in
  `status`. The differences:
  - A set-up only counts the characters of a key: anything but 64, or 64 and a
    line feed, is never stored and never used for a slot. The kernel moves the
    key from pipe to pipe; the helper never reads it.
  - `create` leaves the item in the keyring: another data folder may use it.
  - `secret-tool store` writes to the default keyring, but a lookup takes the
    first unlocked item it finds in any keyring. So `add-key` replies
    `wallet-write-failed` when the staged item is not the only one of its name,
    when another keyring already holds the real one (for example from before you
    changed the default keyring), or when the keyring does not say. It looks before the passphrase window opens
    and again before it writes the real item; the old slot and its key still
    work. 1.x does not look: its new slot can end up with a key that the unlock
    doesn't find. `remove-key`, then `add-key` puts it right. Unlock the other
    keyring first: by libsecret's source `secret-tool` deletes only in unlocked
    ones, and `remove-key` replies `wallet-failed` while an item is left.
  - A second item that another program writes at the very moment of the last step
    is seen after it: `add-key` replies `wallet-write-failed` too, but the new
    slot stays, because the old key is overwritten by then. One written still
    later, or between the look and the lookup, is not seen.
  - With two items, `status` still says `set-up`: it looks only at the slot.
    `unlock --method wallet` and `auto-unlock` use the item the lookup gives: the
    right one opens the folder, any other gives `wallet-mismatch` and opens
    nothing. `auto-unlock` replies `wallet-closed` when one of them is in a locked
    keyring other than the plain default one.
  - No tool gets the variable `SECRET_BACKEND`. With `file` libsecret would keep
    the key in a file of its own, while `busctl` asks the Secret Service whether it
    is gone.
  - After a stop, no new password prompt opens when the item is known to be in a
    locked keyring that does not open by itself. Then `add-key` leaves its spare
    item `encrypted-chat-folder.new` and `remove-key` the item itself, the reply
    is `interrupted`, and the next `add-key` or `remove-key` deletes it. When the
    keyring says neither where the item is nor that it is locked, the item is
    deleted all the same, which may bring up its prompt; the same goes for a KDE
    Wallet that doesn't say whether it is locked. A stopped
    `destroy` whose files are gone finishes, so the keyring may still ask for
    its password then, for at most 10 seconds per item (there can be a spare one).
  - `auto-unlock` replies `wallet-closed` and starts nothing when the item is in
    a locked keyring other than the plain default one, also while the default
    keyring is unlocked (1.x looks only at the default one's lock and may
    prompt). `unlock --method wallet` may ask for that keyring's password. To get
    the silent unlock back, unlock that keyring, then run `remove-key` and
    `add-key`; `add-key` alone is not enough.
  - `auto-unlock` asks first whether a prompt could come up. A keyring that is
    locked in the moment between that answer and gocryptfs's own read can still
    show its prompt; the unlock is given up after 10 seconds (`wallet-closed`).
    KDE Wallet has the same moment, there for up to 120 seconds
    (`wallet-failed`).
- `destroy` deletes the slot files of both front ends, but only its own front
  end's key: in Plasma mode the KDE Wallet entry, in app mode the keyring's
  items. It asks that store only when this folder had that front end's slot.
  When something in `vault-keys/` or the bare mountpoint can't be deleted, the
  key is deleted all the same, and then the reply is the error (1.x stops
  before the key when it is `vault-keys/`). When the wallet is on but doesn't
  say whether the entry is there, `destroy` tries to delete it and replies
  `wallet-failed` unless the wallet then says it is gone (1.x replies
  `"ok":true`). A wallet that is off, can't be reached or has no tools is no
  error, as in 1.x. When both `vault-keys/` and the store fail, the reply is the
  store's, `wallet-failed`, although a part of `vault-keys/` is left too; another
  `destroy` clears both.
- `destroy` also replies `not-locked`, and deletes nothing, when the encrypted
  folder is mounted anywhere else in the mount table, for example by a second
  session with a runtime folder of its own, as `purge` does (1.x deletes the
  files under it). A mount in another mount namespace or on another machine can't
  be seen.
- `status`, `lock` and every other command clean up a dead mount (its program is
  gone) at the mountpoint only when it is a gocryptfs mount of the encrypted
  folder. Any other is `not-verified` and stays; 1.x unmounts it.
  No command here clears a dead mount at another mountpoint, or one from before
  the data folder was moved. `fusermount3 -u <mountpoint>` or a restart does.
- **`--web-data purge`**, for a folder that still has a wallet slot file, says
  `"ok":true` only when the wallet entry is gone or was never there, where 1.x
  also says so for a wallet that is off or without its tools. Otherwise the
  reply is `wallet-failed`: the encrypted folder is deleted, but `vault-keys/`
  stays, so another run (with the wallet on) deletes the entry and the rest.
  Without a slot file, and in app mode, the wallet is not asked. So an entry can
  stay beside an `"ok":true`: after a `remove-key` that replied `wallet-failed`,
  or the spare entry of a failed first `add-key`; `remove-key` clears both. The
  wallet asked is always KDE's current local one: when another wallet was made
  the local one after the set-up, the entry in the old one stays. `purge` runs
  in a worker like `--vault`: a stop before the first delete replies
  `interrupted` and nothing is deleted; after it the worker finishes.
- A comma in the path of the data folder: gocryptfs writes its folder into the
  mount table with a `_` for every `,`. 2.0 knows that form, so such a folder
  also opens (1.x replies `not-verified`).
- **The worker** is the same program, started again through `/proc/self/exe`
  with `--vault-worker <pid>` before the same options, so it runs even when an
  upgrade replaced or deleted the file meanwhile. It learns that the front was
  killed from SIGTERM (the kernel's parent-death signal) and from its parent
  being another process; the second also works when SIGTERM was ignored at the
  start. The front never runs the job itself: if the worker can't be started,
  the reply is `os-error`. The front prints the worker's reply.
- **The relay** of `change-passphrase` is the same program with
  `--vault-relay`. gocryptfs has to start it by its path: when that file is no
  longer the one that runs, the reply is `missing-tool` before any dialog
  opens. Try again: the next run is the new version. No Python runs.
- `--vault-worker` is refused like any unknown option unless the front itself
  started this process. `--vault-relay` is refused for every command line but
  gocryptfs's own, and without a pipe as its output; it does not ask who calls.
  It gives nothing away: any of your programs can open the same dialog, and
  the relay writes only the dialog's exit status.
- When `-init` fails or is stopped, the one file it can have left is deleted,
  and only when it is alone in the folder: `gocryptfs.conf.tmp`, or a
  `gocryptfs.conf` that is still alone a second later. Anything else stays (two
  files, or a `gocryptfs.diriv` alone), because another session with the same
  home folder (another machine, a container) may have made it. After a cancelled
  dialog, or when gocryptfs never started, no file is deleted at all: gocryptfs
  asks before it writes. The new folder itself goes only when it is empty.
  One case is accepted: a folder made by hand with `-plaintextnames` or
  `-deterministic-names` never has a `gocryptfs.diriv`, so if another session
  makes one while our `-init` fails or is stopped, and it is still empty a
  second later, its config is deleted.
- When an `unlock` or `create` fails or is stopped, its undo looks at the top
  mount at the mountpoint before every unmount and stops at the first one that
  is not a gocryptfs mount of the encrypted folder: another program's mount is
  never taken down. The reply is `busy` when gocryptfs failed, `not-verified`
  when it did not, `interrupted` after a stop. A mount of ours below another
  one stays, open, until that one is gone; then `lock` works again. A mount of
  the encrypted folder that did not pass the check is taken down. The bare
  mountpoint is made read-only only when nothing at all is mounted there.
- gocryptfs's exit 19 (already mounted) with a mount there replies `busy` and
  undoes nothing, also when that mount is one of our own folder: it is another
  session's, or an earlier run's. `status` and `lock` then treat it like any
  other.
- When the mount table can't be read, one unmount is tried and nothing is made
  read-only.
- A change of the passphrase that is stopped counts as finished only when the
  config was replaced after the new passphrase was asked for.
- A SIGKILL of the worker itself (not of the front) is not undone, as in 1.x.
  gocryptfs gets SIGTERM from the kernel, but not the process it split off to
  mount, nor a dialog: these can stay, and the unlock can still finish. A
  cut-off `-init` can leave files behind.
  The next `status` says what is there (`unlocked`, or `damaged` for files
  without a config; a config without the rest still says `locked`), and
  `lock` or `destroy` cleans up. No front end does this.
  With either key slot: killed while `add-key` puts the new slot in place, the
  slot and the key in the wallet or keyring may not fit each other
  (`unlock --method wallet` replies `wallet-mismatch`), and
  `wallet.conf.old` (the app: `secret-service.conf.old`) or
  `encrypted-chat-folder.new` can stay. The passphrase always opens the folder,
  and another `add-key` or `remove-key` puts it right. Killed in `destroy` after
  the files went, the key stays in the wallet or keyring: it opens nothing any
  more, and KWalletManager, or a keyring manager such as Seahorse, can delete
  it. Killed in `purge`, another `purge` finishes.
- `kwallet-query`, or `secret-tool` in the app, gets 120 seconds (10 after a
  stop) to write the entry of a new slot. One that is cut off then may have
  written it all the same: the old slot is back, but its key is gone, so
  `unlock --method wallet` replies `wallet-mismatch`. The passphrase opens the folder; run `add-key` again.
- A cut-off `gocryptfs.conf.tmp` next to a whole `gocryptfs.conf` is deleted
  before and after a passphrase change; gocryptfs would refuse every later
  change while it is there.
- An unmount that belongs to an undo is retried like `lock`'s.

### Runtime requirements

What the 2.0 helper needs on the system (the packages, task 041, are to
declare these minimums):

- glibc 2.34 or newer. The helper calls `close_range` (new in glibc 2.34)
  when it starts a program, so it does not start on an older glibc.
- Linux 5.11 or newer is recommended, not required: on an older kernel the
  helper marks every inherited file descriptor close-on-exec one by one, with
  the same result.
- libsqlite3 3.43 or newer, the system's (the helper links it; it is not
  bundled). Reading Cursor's and Devin's editor databases uses
  `octet_length`, which is new in 3.43. With an older SQLite those databases
  read as holding no sign-in (the other sign-ins are still tried).
- The system OpenSSL (`libssl`, `libcrypto`, the version it was built
  against) for HTTPS, with the system's certificate store. No TLS library is
  bundled.
- A private runtime folder: `$XDG_RUNTIME_DIR` absolute, a real folder of
  yours, mode `0700`. Without one, Antigravity reports "Antigravity sign-in
  data could not be read." (agy needs its scratch folder there), Claude's
  read pace is not kept (every run reads), and the login-shell capture is
  not cached. Unlike 1.x there is no fallback in the temp folder.
- Optional: `secret-tool` (libsecret) for sign-ins kept in the Secret Service
  (Codex, Cursor, Copilot), and agy (`antigravity-cli`) for Antigravity.

## Claude Code

- Auth: `$CLAUDE_CONFIG_DIR/.credentials.json`, otherwise
  `~/.claude/.credentials.json`
- Usage: `GET https://api.anthropic.com/api/oauth/usage`
- Refresh: `POST https://platform.claude.com/v1/oauth/token`
- Metrics: Session, Weekly, Sonnet, Fable, Extra Usage

The `user:profile` scope is required when scope metadata exists.
`CLAUDE_CODE_OAUTH_TOKEN` setup tokens are intentionally ignored.

Read pace (task 030, from burakgon/ai-usage-kde-widget #5, MIT). Anthropic
answers frequent usage reads with long runs of `429`s, so the helper reads
Claude at most once per 15 minutes, counted across every helper run (the
widget's, the Hyprland app's, whose reply also feeds the bar file, and each
manual refresh). Within the
15 minutes a run sends nothing and returns the last reading unchanged:
status `ok`, with the `last_updated` of the read that produced it. A `429`
waits for its `Retry-After` (at most an hour) or the backoff, whichever is
later: 5 minutes, doubling with each consecutive `429` (10, 20, 40) up to 60.
Meanwhile each run returns the same `rate_limited` reply with that
`retry_at`, and sends nothing. A good read resets the backoff; any other
failure starts no wait. A window of the last reading that has reset since
ends the 15-minute wait (one extra read per reset). A new sign-in (the
credentials file rewritten, by inode, modification time and size) ends any wait,
also one that finishes while a read is under way; only the run's own token
refresh is not taken for a new sign-in. Runs take turns under a
cross-process lock (`claude.read.lock`, up to 30 seconds; a run that can't
get its turn reports `transient`). The pace lives in a private file, see
[Privacy](privacy.md). No JSON fields change.

A usage `403` whose body has `error.details.error_code` =
`oauth_not_allowed_for_organization` is the organization's own setting:
it reports `unauthenticated` with "Your Claude organization doesn't allow
OAuth sign-ins, so its usage can't be read. Signing in again won't change
this." The refresh token is not spent and the sign-in is left as it is.
Any other `401`/`403` still tries one refresh.

The 2.0 helper does not refresh Claude yet. `--refresh=claude` is refused in
every build with "hearthwire: --refresh=claude is held back until it can take
all of Claude Code's locks" (exit 2, nothing on stdout; it is refused however
it is given, also next to other ids). Claude Code also takes a
`.storage-write.lock` around writes of its credentials file, which the helper
does not take yet: a refresh racing such a write would drop the rotated tokens
after the old refresh token was spent, and sign Claude Code out. An account
switch in Omarchy during a refresh is not re-checked either. The refresh code
stays for the release that turns it on (037 decisions 8 and 26). It is to
refresh only under Claude Code's own locks, both about the folder that
holds the sign-in (the account folder, or a registry account's `login`; never
the registry `home`): `<folder resolved>.lock` (the canonical folder plus
`.lock`, as Claude Code and Omarchy's account switch take it) outside,
`<folder>/.oauth_refresh.lock` inside. A lock that cannot be taken safely
skips the refresh and the read-only rule applies.

Until then the read-only rule applies in every mode (see
[The 2.0 helper](#read-only-by-default)): a token whose expiry has not
passed is sent; one past it is reported `paused` with no request; a token
the usage request refuses is `paused` ("Token expired. Run `claude` to log
in again." when there is no refresh token at all). `.credentials.json` is
never written. The read pace above is kept per account in 2.0
(`claude-<key>-pacing.json`, see [Privacy](privacy.md)); a run that can't
get its turn reports "Claude Code is being read by another process. Try
again shortly." (`transient`).

## Codex

- Auth: `$CODEX_HOME/auth.json` exclusively when set; otherwise
  `~/.config/codex/auth.json`, `~/.codex/auth.json`, then Secret Service
  `Codex Auth`
- Usage: `GET https://chatgpt.com/backend-api/wham/usage`
- Refresh (1.x only): `POST https://auth.openai.com/oauth/token`
- Metrics: Session, Weekly, Spark, Spark Weekly, Credits

API-key-only documents are detected but cannot read ChatGPT subscription
usage.

The 2.0 helper never refreshes Codex. Codex has no lock of its own, and
Omarchy takes none for it either, so nothing could keep a refresh from racing
the `codex` CLI over a rotating refresh token. `--refresh=codex` is accepted
and changes nothing. The read-only rule applies in every mode: an access token
whose JWT expiry has not passed is sent for the usage request; one past it is
reported `paused` with no request; a token the usage request refuses is
`paused` too ("Token expired. Run `codex` to log in again." when there is no
refresh token at all). The refresh token is never sent and the sign-in is
never written, from a file or the Secret Service. The 2.0 helper's Codex hosts
are the usage host only.

## Cursor

- Auth: `~/.config/Cursor/User/globalStorage/state.vscdb` (plus the legacy
  `~/.cursor` equivalent), then Secret Service services
  `cursor-access-token` and `cursor-refresh-token`
- Usage:
  `POST https://api2.cursor.sh/aiserver.v1.DashboardService/GetCurrentPeriodUsage`
- Plan:
  `POST https://api2.cursor.sh/aiserver.v1.DashboardService/GetPlanInfo`
- Refresh: `POST https://api2.cursor.sh/oauth/token`
- Metrics: Total Usage, Auto Usage, API Usage

Cursor refreshes early, within five minutes of the access token's expiry. If
that early refresh hits an outage or a `429` while the access token is still
valid, the helper uses the current token; the failure is reported only once
the token has actually expired. The same holds for a refused grant (a `4xx`
or `shouldLogout`) while the token is still valid: the usage request decides,
and if it is rejected the refused refresh reports signed out. A storage
failure is reported at once. Each helper run sends a given refresh token at
most once. The access token is written back with compare-before-write against
the value as read (surrounding whitespace ignored).

Cursor 3.27 and later seal the editor's sign-in: its `state.vscdb` values
start with `cursor-safe-storage:` (`v1:` today) followed by ciphertext only
Cursor can open. A sealed value is never sent anywhere (no `Bearer`, no
refresh), and one sealed value seals the whole login. A readable Secret
Service login (the Cursor CLI's) is used instead when present; otherwise
the provider reports `unauthenticated` with "Cursor's editor sign-in is
encrypted and can't be read. Signing in to the Cursor CLI (`agent login`)
may help." It helps when the CLI keeps its login in the Secret Service; the
1.x helper does not read the CLI's file login (`~/.config/cursor/auth.json`),
the 2.0 helper does (below).

The 2.0 helper reads Cursor without writing anything, in every mode
(`--refresh=cursor` included). It opens `state.vscdb` read-only and
immutable: no lock, no journal, no `-wal` or `-shm` file. It runs none of
the database's own SQL: `ItemTable` must be a plain table (not a view, not a
virtual table such as FTS5, no generated column), else the database reads as
holding no sign-in. The connection is hardened (SQLite's defensive mode,
`trusted_schema` off, `query_only` and `cell_size_check` on), a read of one
database is cut off after 2 seconds, and a value longer than 1 MiB is not
read. These checks need SQLite 3.43 or newer; with an older one the database
reads as holding no sign-in (see
[Runtime requirements](#runtime-requirements)). Devin's editor database is
read with the same rules. It never sends a refresh. An access token whose
JWT expiry has passed, or that the usage
request refuses, is reported `paused` and the next sign-in is tried. After
the editor and Secret Service logins it also reads the Cursor CLI's file
login: `$XDG_CONFIG_HOME/cursor/auth.json` (else `~/.config/cursor/auth.json`),
then `~/.cursor/auth.json`, field `accessToken` (or `access_token`). A sealed
value there is never sent either. While Cursor is writing its database, a
read may see the value before its last change. The next run reads it again.
The helper first opens `state.vscdb` itself (a link is followed; it must be a
regular file of the current user). SQLite then opens it by its resolved name,
never through a link, and that name must still hold the file the helper
checked, both before SQLite opens it and after the read; otherwise the
database gives no value.

## Antigravity

- Auth: Secret Service service `gemini`, username `antigravity`
- OAuth refresh metadata: resolved at runtime from the installed Antigravity IDE
  bundle; no OAuth client credentials are shipped in this repository
- Refresh: `POST https://oauth2.googleapis.com/token`
- Usage: `retrieveUserQuotaSummary`, falling back to
  `fetchAvailableModels`, on Google's daily Cloud Code and Cloud Code hosts
- Plan: `loadCodeAssist`
- Metrics: Gemini Session/Weekly and Claude Session/Weekly

The fallback also runs when the summary succeeds but holds no known quota
bucket. Each request tries both hosts. A `429` from one host is reported as
`rate_limited` (with its `Retry-After`) only if no host succeeds, and then no
further plan or quota requests are sent. If neither host answers, the provider
reports `transient`. A refresh outage leaves the derived-token cache untouched,
and each helper run sends a given refresh token at most once. The cached token
expires after the token endpoint's `expires_in` (one hour only when the field
is missing; `0` means already expired).

The derived access-token cache is documented in [Privacy](privacy.md).

The 2.0 helper reads Antigravity only through its official CLI (checked
against a real `agy` 1.6.0 in an Omarchy lab VM, task 037). It reads no
Antigravity token, takes no client secret from the editor, sends nothing
itself, and keeps no token cache. It runs
`agy -p /usage --output-format json --log-file /dev/null` (argv only, no
shell), found on the user's search path (absolute folders only). Without it
the provider reports "Install Antigravity's CLI." The one account folder is
agy's own `~/.gemini/antigravity-cli` (Omarchy keeps no agy accounts and
`$AGY_DIR` is not read). It must be a folder of the current user, otherwise
"Not logged in. Sign in through Antigravity." and agy does not run. The
isolation:

- HOME is a new private scratch folder
  (`$XDG_RUNTIME_DIR/hearthwire/agy-<pid>-<n>/home`, 0700, next to `tmp/`,
  agy's TMPDIR, and `bin/`, the stand-ins), removed after the run with
  whatever agy wrote into it. Without a private runtime folder agy does not
  run: "Antigravity sign-in data could not be read." (`storage`).
- It holds a link `.gemini/antigravity-cli` to the account folder. agy reads
  its own sign-in through the link and writes there as it does when you run
  it yourself (see [Privacy](privacy.md)). The helper never opens or copies a
  file there.
- The environment holds only `HOME`, `TMPDIR` and the four `XDG_*_HOME`
  (inside the scratch folder), `PATH` (first a folder with `xdg-open`,
  `gio`, `kde-open`, `kde-open5`, `sensible-browser`, `x-www-browser` and
  `www-browser` stand-ins that do nothing, then the search path), `BROWSER`
  (the `xdg-open` stub) and
  `DBUS_SESSION_BUS_ADDRESS=disabled:`. There is no display, no runtime
  folder and no SSH agent.
- The session bus, opt-in: the setting "Let Antigravity use the session bus"
  (`--session-bus=antigravity`; off by default, only `antigravity` is
  accepted; the widget and the app offer the setting with the 2.0
  frontends, until then it is only the helper option). A sign-in made on a
  desktop is kept in the keyring (Secret
  Service `service=gemini`), and agy reads it only over the session bus and
  only with its marker `~/.gemini/antigravity-unified-session` in its HOME.
  With the setting on, `DBUS_SESSION_BUS_ADDRESS` is the helper's own when it
  is exactly `unix:path=<socket>`, the socket is the current user's, below
  `$XDG_RUNTIME_DIR` (no `..`, no link in its folder), else the run is as with
  the setting off. Then, when that marker is a regular file of the current
  user (looked at without following a link; a link, a folder or a missing
  marker gives none), the scratch HOME also holds a new, empty file
  `.gemini/antigravity-unified-session` of its own (mode `0600`, made new,
  never through a link). The marker itself is an empty file, so this stand-in
  is all agy needs (checked with agy 1.6.0 in a lab VM); your own marker is
  never opened, linked or written, and
  whatever agy writes into the stand-in goes away with the scratch folder.
  With the bus, agy can talk to desktop services; that is why it is off by
  default.
- stdin is closed. stdout (at most 1 MiB) and stderr (at most 64 KiB) are
  read into separate buffers; neither is ever printed or stored. The run gets
  a new session and 30 seconds; then its whole process group is killed.
- Not signed in, agy writes "Authentication required" on stderr and waits 60
  seconds for a pasted code. That text (any case, either stream) ends the run
  at once, with "Not logged in. Sign in through Antigravity. A sign-in kept in
  the desktop keyring needs the setting "Let Antigravity use the session bus"."
  when the setting is off, or "Not logged in. Sign in through Antigravity."
  when it is on, or "Antigravity could not use the session bus." when it is
  on but the helper's bus address was refused or missing.
- When agy exits, its process group is killed and only what is already in
  the pipes is read, for 200 ms: a process that left agy's session and keeps
  a pipe open cannot turn an answer into a timeout.
- A usage run makes the helper adopt orphans (`PR_SET_CHILD_SUBREAPER`).
  After every agy run, on a normal exit, at the deadline and after the
  sign-in text, what agy left outside its group (a detached helper or
  server: in a group one of them leads, or started with the run's own
  `HOME`) is killed and reaped. Other children of the helper are left. At the
  end of the usage run, every child still left is killed and reaped.
- At most two agy runs go on at once; the other accounts wait for a slot.
- At most one agy run every 5 minutes, whatever the widget's interval: each
  run writes into agy's own folder. In between, every helper run returns the
  last run's reading as it was (a good one with its `last_updated`, a
  failure as it was; v3 keeps the last good numbers past a failure as
  stale). A rate limit waits its `retryDelay` or 5 minutes, whichever is
  later, doubling with each `429` in a row up to an hour. Turning the
  session-bus setting on or off ends the wait, and so does, with the setting
  on, signing in or out (agy's marker `~/.gemini/antigravity-unified-session`
  appears or goes; only looked at, once per helper run). With the setting off
  the marker plays no part, since agy gets no stand-in. The pace is kept as
  Claude's is (`antigravity-<key>-pacing.json`, see [Privacy](privacy.md)).
  A run that can't get its turn within 30 seconds (another helper run is
  deciding or running agy for that account) reports "Antigravity could not
  be reached." (`transient`).
- A scratch folder that a killed helper left behind (`agy-<pid>-<n>` of a
  pid that is gone, a folder of the current user) is removed by the next
  agy run. A link inside is removed as a link; its target is never entered.

The answer (the shape a real signed-in `agy` printed): one JSON object,
`{"status": "SUCCESS", "command": {"name": "usage", "data": {"groups":
[{"name", "buckets": [{"id", "name", "window", "remaining_fraction",
"reset_time"}]}]}}, "response": <text>, ...}`.

- A `status` other than `SUCCESS`, a nonzero exit, or an `error` key is a
  failure. An `error` object in Google's API shape is a refused sign-in (401,
  403, `UNAUTHENTICATED`, `PERMISSION_DENIED`: "Antigravity session expired.
  Sign in again."), a rate limit (429, `RESOURCE_EXHAUSTED`, with its
  `retryDelay`) or `transient`; any other failure is `transient`. No failure
  answer has been recorded yet; the Google shape is the one agy is a client
  of.
- No `status` at all, or no usable bucket: "Antigravity quota response
  changed."
- Each bucket: used = 1 - `remaining_fraction` (in percent, clamped to 0-100,
  rounded half to even as 1.x), `window` `5h` (Session) or `weekly`
  (Weekly), `reset_time` (RFC 3339). A group whose `name` holds "Gemini"
  (any case) is the Gemini pool; any other group is the partner models' pool
  (`claude_pool`, `claude_pool_weekly`, as 1.x). The first bucket of each
  kind wins; other windows are skipped.
- No plan: agy's answer names none (1.x read it from `loadCodeAssist`).

Every 2.0 usage run, whether or not it reads Antigravity, removes 1.x's
`antigravity-auth.json` cache and its temporary files from
`$XDG_CACHE_HOME/hearthwire/`, by exact name only.

## GitHub Copilot

- Auth: `~/.config/github-copilot/apps.json`, then `hosts.json`, then
  `~/.config/gh/hosts.yml`, then Secret Service `gh:github.com`
- Usage: `GET https://api.github.com/copilot_internal/user`
- Metrics: Credits, Chat, Completions

Unlimited and zero-entitlement buckets are not rendered.

GitHub sends its rate limits as `429`, or as `403` with
`x-ratelimit-remaining: 0` or a `Retry-After`. Both report `rate_limited`
(the last good reading stays), never "token expired". The wait is the
`Retry-After`, else `x-ratelimit-reset`, else five minutes, at most an hour.
Any other `401`/`403` reports the token as expired.

## Devin

- Auth: `~/.local/share/devin/credentials.toml`, then the Linux Devin
  `state.vscdb`
- Usage:
  `POST /exa.seat_management_pb.SeatManagementService/GetUserStatus` on the
  configured HTTPS server or `https://server.codeium.com`
- Metrics: Daily, Weekly

A usage `429` reports `rate_limited` with its `Retry-After`.

Proto3 JSON leaves out zero values, so a quota with a reset time
(`*QuotaResetAtUnix`) but no `*QuotaRemainingPercent` has none left: it is
shown as 100 % used, not dropped or reported as a changed response.

The 2.0 helper reads Devin read-only (1.x never refreshed a Devin key). It
reads the CLI file through the same checks as other tools' files, and the
editor database the way Cursor's is read (read-only, immutable, checked
name). The key goes only to Devin's own host, `server.codeium.com` over
https on port 443. An `api_server_url` that names another host is refused,
the key is never sent there, and the next sign-in is tried. A value that is
not an https URL uses the default server, as in 1.x.

## Grok

- Auth: `~/.grok/auth.json`
- Refresh (1.x only): `POST https://auth.x.ai/oauth2/token`
- Usage: `GET https://cli-chat-proxy.grok.com/v1/billing?format=credits`
- Plan: `GET https://cli-chat-proxy.grok.com/v1/settings`
- Metric: Weekly

A missing or empty `auth.json`, or one with no usable account entry, reports
signed out. A file that exists but cannot be read, is not valid UTF-8, or is
not valid JSON reports `storage`. A usage `429` reports `rate_limited` with
its `Retry-After` and skips the plan request. A weekly period without
`creditUsagePercent` reports `invalid_response`.

All credential rotations use source-aware, mode-`0600` writes and avoid
overwriting a concurrent login. A credential file that is a symlink is written
through to its final target, leaving the link in place; the write is refused
(`storage`) if the target is missing, is not a regular file, or is not owned
by the current user.

In the 1.x helper, Claude Code, Codex, and Grok rotate refresh tokens, so each
refresh holds a per-provider cross-process lock (`flock` on an empty lock file,
waiting up to 30 seconds). Under the lock the helper re-reads the exact
credential source.
If another process already rotated the tokens, the helper uses them and sends
no refresh. Otherwise it sends at most one refresh `POST` per refresh token
and writes the result back with compare-before-write. If that write fails, the
provider reports a `storage` failure and does not reload or retry, because the
old refresh token has already been spent. If the lock stays busy, the provider
reports a `transient` failure without sending a refresh. Grok refreshes early,
within five minutes of expiry; if that early refresh fails for any reason
other than storage (including a busy lock) while its access token has not yet
expired, Grok still uses the current access token, and reports the failure
only once the token has expired. A refresh token that already failed in this
run is not resent; the earlier failure is reported again. If the re-read finds the
login gone (file deleted or emptied, or Codex switched to an API key), the
provider reports it as signed out; if the source cannot be read or decoded, or
the Secret Service lookup fails, it reports `storage`. Neither case sends a
refresh. The usage request
itself never runs under the lock. Provider CLIs do not take this lock;
compare-before-write still catches their concurrent writes.

The 2.0 helper never refreshes Grok, for the same reason as Codex: the Grok
CLI has no known lock of its own and Omarchy takes none for it.
`--refresh=grok` is accepted and changes nothing. The read-only rule applies in
every mode: a token whose expiry has not passed is used (also within five
minutes of it); an expired or refused token is reported `paused` and the next
account entry is tried. The refresh token is never read or sent and
`auth.json` is never written. The 2.0 helper's Grok hosts are the usage host
only.

## Chat tab

The Chat tab is not a provider contract: it shows each provider's own website
and never calls an API or reads the pages. The one exception is the built-in
Ollama chat, which calls the local Ollama API (see
[below](#built-in-ollama-chat)). It runs the helper only for Stay signed in
(see [below](#stay-signed-in-helper)) and for the port owner check of the
Ollama chat and Local web UI (see [below](#port-owner-helper)), never with
chat data. Web sites, their home
pages and host lists live only in `plasmoid/contents/ui/ChatSites.js`. The
navigation rules below are the same with Stay signed in Off or Encrypted.

| Site | Home page | Site hosts | Sign-in hosts |
| --- | --- | --- | --- |
| Claude | `https://claude.ai/new` | claude.ai, claude.com, anthropic.com | accounts.google.com, appleid.apple.com |
| ChatGPT | `https://chatgpt.com/` | chatgpt.com, openai.com | accounts.google.com, login.microsoftonline.com, login.live.com, appleid.apple.com |
| Grok | `https://grok.com/` | grok.com, x.ai, x.com | accounts.google.com, appleid.apple.com |
| Gemini (best effort) | `https://gemini.google.com/app` | gemini.google.com, accounts.google.com, consent.google.com | accounts.google.com |
| GitHub Copilot | `https://github.com/login?return_to=%2Fcopilot` | github.com | github.com, accounts.google.com, appleid.apple.com |
| Microsoft Copilot | `https://copilot.microsoft.com/` | copilot.microsoft.com, microsoft.com, bing.com | login.microsoftonline.com, login.live.com, account.live.com, accounts.google.com, appleid.apple.com |
| Local web UI (Open WebUI), off by default | `http://localhost:3000/` | localhost, 127.0.0.1, [::1] | none |

GitHub Copilot starts at the sign-in page because signed-out visitors to
`/copilot` are redirected to a landing page; after sign-in GitHub returns to
`/copilot`.

A host matches when it equals a listed host or ends with `.` plus that host,
case-insensitively, so `evilclaude.ai` never matches `claude.ai`.

Custom addresses (`chatCustomUrls`, JSON `{siteId: url}`, written only by the
settings page):

- Only known site ids with a valid, non-empty address are kept, in catalog
  order; unreadable JSON, unknown ids, or invalid entries fall back to the
  built-in address. Every use re-validates the address.
- An address must be at most 2048 characters, contain no whitespace or user
  info (`@` in the host part), and use `https:`. Local may also use `http:`,
  but only with the host `localhost`, `127.0.0.1`, or `[::1]`. No other site
  may point at this computer. Control characters (U+0000–U+001F, U+007F) are
  rejected like whitespace.
- A custom address adds exactly its own host to the site (no subdomains); the
  built-in site and sign-in hosts still apply.

Added sites (`chatUserSites`, written only by Settings → Chat and a backup
Replace; task 005):

- A JSON array of at most 200 entries (`MAX_USER_SITES`; with the 7 built-ins
  that is the web data helper's 207-id cap), at most 458752 UTF-16 units,
  each exactly `{"id","name","url"}`, written in that key order. Any other key
  (`local`, `site_hosts`, `auth_hosts`, `icon`...) makes the entry invalid.
- `id`: `user-` and 8 lower-case hex digits, random (`ChatSites.newUserSiteId`),
  unique, never reused while its delete is owed.
- `name`: stored trimmed, 1 to 40 UTF-16 units, no C0/C1 controls, lone
  surrogates, `<`, `>`, `&`, Default_Ignorable_Code_Point characters
  (U+00AD, U+034F, U+061C, U+115F–1160, U+17B4–17B5, U+180B–180F,
  U+200B–200F, U+202A–202E, U+2060–206F, U+3164, U+FE00–FE0F, U+FEFF,
  U+FFA0, U+FFF0–FFF8, U+1BCA0–1BCA3, U+1D173–1D17A, U+E0000–E0FFF),
  U+FFF9–FFFB, U+2800, U+2028–2029, or general category Cf or Co; at least
  one letter or digit (general category L* or N*). Both categories come from
  tables generated from Unicode 16.0 and shared by both ports
  (`FORMAT_PRIVATE_RANGES`, `LETTER_DIGIT_RANGES` in `ChatSites.js` and
  `settingsbackup.py`, kept equal by a test); unassigned (Cn) code points are
  not checked. And not a built-in name, `Ollama` or another
  added site's name in any case (code-point lower case, no confusable
  matching).
  Codes, first failure wins: `name-empty`, `name-too-long`, `name-chars`,
  `name-taken`.
- `url`, in order: `url-empty`, `too-long` (2048), `whitespace`,
  `url-chars` (outside 0x21–0x7E or one of `` " \ < > ` { } | ^ ``),
  `userinfo`, `malformed` (no scheme), `http-not-allowed`, `scheme`,
  `malformed` (`parseUrl`), `loopback-not-allowed` (`isLocalAddress`),
  `ip-literal` (any IPv4 literal, even a public one, until local sites
  arrive). What is left is a public DNS name, `ChatSites.addressClass` →
  `"public"`.
- The site is rebuilt from the name and address on every use
  (`ChatSites.effectiveSite`): no site or sign-in hosts, its exact host only,
  never local. Every navigation call takes `userSites`; an added id without
  its entry resolves to nothing and is blocked. `ChatSites.parseUserSites`
  is ok only when the whole value is valid; only an ok read may remove sites,
  build the `prune --known` list or prune zoom entries.
- Navigation for added sites: main-frame `https:` to any public host loads
  (redirects, sign-in); a clicked link off its host goes to the "Open in your
  browser" prompt; main frame, subframes and new windows block this computer
  (as above) and every IPv4 literal in 10/8, 172.16/12, 192.168/16,
  169.254/16 or 0/8 in any spelling, plus unreadable bracketed literals. New
  windows: a clicked dialog opens as the sign-in overlay, anything else
  `https:` goes to the browser. The built-in rules are unchanged (a recorded
  golden table, `tests/qml/ChatSitesGolden.js`).
- An address on another host gives the site a new id; the old id is removed.
  On import, `SettingsBackup.importPlan` (`renewMovedSites`) gives a backup
  entry whose id the page has on another exact host a fresh id (never one of
  the page's, the backup's, the applied value's or an owed delete's) and
  follows it in `chatSites`, `chatSiteOrder`, `chatDefaultSite` and
  `middleClickOpens`; the confirmation shows Removes plus Adds. At runtime
  main.qml (`chatUserSiteHostsSeen`) removes an id that is a valid entry of
  both the previous and the current read with another exact host, on any
  read (ok or not); ChatWebView's `applyCustomUrls` blanks such a view and
  `home()` refuses the new host, so the old profile never loads it. An id
  that was unreadable (its host never known) and becomes readable counts as
  moved too (`chatUserSiteUnreadableSeen`), and on import such an id (in the
  applied raw text but unreadable on the page, `tools.unreadableIds`) is
  renewed (L-2b, fails closed). Not caught: an edit made while the widget
  isn't running (the old host isn't stored).
- A damaged `chatUserSites` (not ok): Settings → Chat disables add, edit,
  remove and reorder for added sites, and its removal warning counts every
  `user-[0-9a-f]{8}` id in the raw applied text the page lacks.
- Removal (main.qml `chatRemoveUserSites`, after Apply; absent ids only on an
  ok read, moved ids as above): with
  Stay signed in the ids join `chatPendingSiteClears` first, then the Chat tab
  drops their views and profiles, and each folder goes through the same
  `wait` and `remove-site --site <id>` path as Clear <site> data (with its
  busy retry); while locked the delete waits for the next unlock.

`chatSiteOrder`: `""` (built-ins, added sites, Ollama) or a JSON array of
site ids (built-in, added, `ollama`), each once. Unknown ids are dropped and
missing ones appended in the default order, a missing `ollama` last. The
order the user set is written as `""` when it equals the default order.

Navigation in a site view (main frame unless noted):

- Only `https:` main-frame pages load, plus `about:blank`. `http:`, `file:`,
  `data:`, `javascript:`, `view-source:`, `chrome:`, `qrc:`, other schemes, and
  malformed URLs (including user info in the host) are blocked.
- Local only: every main-frame navigation to this computer (any scheme the
  rules allow, port 80/443 when absent) first runs the
  [port owner check](#port-owner-helper); the request is rejected and loads
  only after the helper said `self` or `system`, as a one-time pass for
  exactly that address. The Local view is not even created before such an
  answer. Anything else loads nothing, shows a message, and turns an open
  Local page into `about:blank`. A form post is not replayed after the check;
  the user sends it again. That pass expires after 10 seconds
  (`ownerPassLifetime`) and is cleared on Dismiss and on any problem. Pure decisions: `ChatSites.localOwnerPort` and
  `ChatSites.localOwnerGate`; the check runs in `LocalOwnerCheck.qml`.
- Exception for Local only: `http:` loads when the host is a loopback name
  (`localhost`, `127.0.0.1`, `[::1]`) and host plus port (80 when absent)
  equal those of Local's address exactly. Any other port, loopback spelling or
  host is blocked; with an `https:` custom address Local allows no `http:`.
- Every site except Local is blocked from this computer under any scheme:
  `localhost`, `*.localhost`, `localhost.localdomain`,
  `*.localhost.localdomain`, `ip6-localhost`, `ip6-loopback`, every name
  without a dot, `[::1]`, `0.0.0.0`, and any `127.x.x.x` address in any
  numeric spelling. So a Local web UI on another machine must be addressed by
  a full name (e.g. `nas.lan`): a short name like `nas` is treated as this
  computer and owner-checked.
- Embedded frames (subframes) may load `https:` from any host and `about:`,
  `blob:`, `data:` or srcdoc content, with two exceptions: an `http:` or
  `https:` frame on this computer (same test as above) is blocked for every
  site except Local, and Local's `http:` frames load only for the exact origin
  of its address. Malformed `http:`/`https:` frame URLs are blocked.
- Scope: these rules cover what the widget can intercept, which is main-frame
  and frame navigations and new windows. Background requests made by a page
  (fetch, XHR, WebSocket, images, scripts, styles) are not filtered, so a page
  can still reach this computer that way, directly or through names that
  resolve to it (such as `*.nip.io`), as in any browser. The same applies to
  the Local page's own subresources over `http:`.
- A clicked link to a host outside the site and sign-in hosts is cancelled.
  The widget then asks "Open <host> in your browser?" (plain text, host from
  `ChatSites.displayHost`); only Open hands it to the system browser. One
  prompt at a time; requests while one is shown or within 3 seconds after
  the last one was shown or answered are dropped, as are addresses without
  a readable host. `Qt.openUrlExternally` is called only in `LinkOut.js`,
  from that Open and from the toolbar's **Open in browser**, and only for an
  `https:` or `http:` address of at most 4096 characters; every other scheme
  is refused.
- An `http:` address is not secure, so before the first open of a site the
  prompt says so ("not secure", Open / Cancel, Cancel is the default). It is
  asked once per site: the origin `http://host:port` (port 80 when absent)
  is stored on Open (canonical origins only, the newest 200; never in a
  settings backup), and later opens of that site go straight through. In
  Plasma mode the helper keeps the list in a private file
  (`--chat-http-warned`, see
  [Confirmed http sites helper](#confirmed-http-sites-helper)); the main.xml
  key `chatHttpWarnedSites` (StringList) only holds what an earlier build
  stored there, until the one-time `import` moves it and the widget empties
  the key. In app mode it
  stays `chatHttpWarnedSites` in the app's `settings.json`. The toolbar's **Open in browser** asks the same
  way for an `http:` page. `https:` is unchanged.
- A prompt a page asks for (a clicked link to another site, a clicked new
  window) appears only when the user gave real pointer or key input to that
  view within the last second, and not with input from before the last
  prompt was answered or dropped; page scripts make no such input. After
  Cancel no new page-asked prompt appears until the next real input. The
  toolbar is not limited this way. For every site except Local the prompt
  never offers an address on this computer or a private, link-local or
  `0.0.0.0/8` IP literal, `http:` or `https:`. Local's own exact origin is
  the only local address Local may ask for, in a clicked window or
  navigation. The prompt shows `host:port` when the port is not the scheme's
  default.
- Other `https:` navigations, such as sign-in redirects and form posts, stay
  in the view, so sign-in flows keep working. While the main frame is on a
  host outside the site, sign-in and custom hosts, a plain-text notice "You
  are on <host> — not <site>" with **Back to <site>** (home) stays above the
  page (`ChatSites.offSiteHost`). The host is ASCII: lower case, without user
  info or port, international labels in their `xn--` (punycode) form, at most
  64 characters, shortened from the front. An authority containing `\` has
  no readable host (browsers read it as `/`), so the notice says "another
  site".

New windows requested by a page:

- A popup dialog (`about:blank` or `https:`) or an `https:` window on one of
  the site's sign-in hosts opens in a sign-in overlay inside the popup, using
  the profile of the site that opened it, and closes when the page closes it.
  Its plain-text title names its own host ("Sign-in window: <host>"), or
  while it has none (`about:blank`, empty, written by a script) the opener's
  ("Window opened by <host>", `ChatSites.overlayHost`).
  A sign-in window opens only when the page's window request was
  user-initiated (a click); script-opened windows are dropped.
- Any other `https:` window, or a sign-in window opened from the overlay,
  gets the same "Open <host> in your browser?" prompt, and only when you
  clicked to open it; windows a page opens by itself are dropped. A clicked
  `http:` window gets the prompt too, with the "not secure" wording until
  its site was acknowledged. An `http:` main-frame navigation to another
  site, with real input as above, reaches the prompt the same way; same-site
  navigation is as before.
- Everything else is blocked, including windows to this computer from any
  site except Local, and windows to a private, link-local or `0.0.0.0/8` IP
  literal from any built-in or added site. Local reaches this computer or
  such a literal, over `http:` or `https:`, only at its own exact origin
  (scheme, host and port); every other local target is blocked. A Local
  sign-in window that would start on this computer is dropped too, because
  it would skip the port owner check.

**Open in browser** is offered only for a page of the current site: an
`https:` page (not on this computer, except for Local), an `http:` page
after the once-per-site warning, or Local's own `http:` loopback address.

Gemini sign-in may be refused by Google inside embedded browsers. The
Microsoft Copilot host lists are a best guess; a wrong entry only changes
whether a link opens inside the widget or in the browser.

### Built-in Ollama chat

"Ollama" (id `ollama`, off by default) is not a web site and is not in
`ChatSites.js`: `plasmoid/contents/ui/OllamaChat.js` holds its entry and all
parsing, and `OllamaChatView.qml` makes the requests with QML
`XMLHttpRequest` (the only file that does). `chatSites` may contain `ollama`,
and `chatDefaultSite` may be `ollama`; the dropdown lists it after the web
sites. The web view never gets `ollama` as a site and does not start while
Ollama is shown.

Address (`chatOllamaUrl`, String, default `http://127.0.0.1:11434`, written
only by the settings page):

- Exactly `http://<host>:<port>` with an optional trailing `/`, at most 64
  characters, saved normalized as `http://host:port`. `host` is `127.0.0.1`,
  `localhost`, or `[::1]` (any case), nothing else: no other `127.x` address,
  `0.0.0.0`, numeric spellings such as `2130706433` or `0x7f000001`,
  `*.localhost`, or names that resolve to loopback. `port` is 1 to 65535 and
  must be given.
- Refused, with these codes: `too-long`, `whitespace` (also control
  characters), `userinfo`, `scheme` (anything but `http`), `not-loopback`,
  `port-missing`, `port-range`, `path` (any path, query or fragment),
  `malformed`. Empty text means the default. While the field holds invalid
  text the value saved when the page opened stays saved. A config value that
  doesn't validate is replaced by the default when used.

Requests, all to the configured address, nothing in the URL but the path:

| Request | When | Body |
| --- | --- | --- |
| `GET /api/version` | The Ollama view is shown, after the owner check | none |
| `GET /api/tags` | After a valid version reply | none |
| `POST /api/chat` | Send or Regenerate, after its own owner check; while comparing, again for model B once A is done (second owner check) | `{"model":m,"messages":[{"role":"system","content":p}?,{"role":"user"\|"assistant","content":s},…],"stream":true}` |
| `POST /api/chat` | Clear conversation, once per model used, after an owner check | `{"model":m,"messages":[],"keep_alive":0}` (unloads the model) |

The only header set is `Content-Type: application/json` (POST only); no
credentials, cookies or `Authorization`, and Qt's XMLHttpRequest sends no
`Origin` header (Ollama answers 403 to a foreign `Origin`). Nothing is
requested until Ollama is enabled and shown in the open popup, and there is no
polling: the list is loaded when the view is shown while it isn't loaded yet
(also after a failure), on **Retry** or **Reload models**, and when the
address changes. Each turn sends the whole
conversation; prompts are at most 32000 characters (Send is disabled above
that).

System message: the model's personality (memory only, per model name, at
most 8000 characters) is sent as the **first** message,
`{"role":"system","content":p}`, built only by
`OllamaChat.chatRequestBody(model, messages, system)`. No personality (empty,
blank, null or undefined) sends no system message; a longer one, or a
non-string, sends nothing at all (Send is disabled). The history never
carries the system role (`ROLES` is user and assistant; a history message
with any other role makes the body empty). llama3 obeys it (spike O1, Ollama
0.40.13), but drifts away from it in longer conversations, so with a
personality the newest user message is sent as
`OllamaChat.PERSONA_REMINDER` ("(Stay in character as described in your
instructions.)" and a blank line) followed by the text
(`withPersonaReminder`); earlier turns are sent as typed.

Compare runs the two models one after the other, never at once: model A's
request, then model B's with B's own history and personality. Stop aborts
the running request and B is not asked; B is also not asked after a failure
that means the server is gone (not running, refused, timeout). Clear unloads
every model either pane used. Regenerate drops the pane's last reply and
sends the same history again; Edit only changes the conversation in memory.

Formatting (`OllamaChat.blocks`): the reply is read into heading (`#`–`###`),
paragraph, bullet (`-`, `*`, `+`, nested to depth 2), numbered (`1.`) and
code (```` ``` ```` fences, unterminated = code to the end) blocks, each with
spans of plain text marked bold (`**`/`__`), italic (`*`/`_`) or inline code
(`` ` ``). Unclosed markers stay literal; links, autolinks, images, HTML and
entities and tables are never recognized. A block over 300 words (or 4000
characters) is one plain span with its markers left in. Every block's text
goes through `revealHidden` first.

Replies:

- `/api/version` must be status 200 with a JSON object whose `version`
  matches `^\d+\.\d+` (at most 32 characters); anything else is "Something
  other than Ollama is answering at this address." and nothing more is sent.
- `/api/tags`: `models[]` in server order, at most 200. A model is kept when
  its `name` matches `^[A-Za-z0-9._:/+-]{1,200}$`. Dropped and counted as
  hidden: entries with `remote_host` or `remote_model`, or names ending in
  `:cloud` or `-cloud` (cloud models forward prompts to ollama.com). Dropped
  silently: entries whose `capabilities` exists but lacks `completion`
  (embedding models) and duplicates. `details.parameter_size` and `family`
  are shown only when they are short plain words. The model choice is
  runtime only: the previous choice while it is still listed, else the first.
- `/api/chat` streams NDJSON. Only complete `\n`-terminated lines are read
  (plus the last line when the reply ends); blank lines are skipped. For each
  object, `message.content` is appended; `message.thinking` only shows
  "Thinking…" and its text is discarded; `done: true` ends the reply; an
  `error` string ends it as a server error. A line that isn't a JSON object
  ends it as unreadable. Replies are cut at 200000 characters (the request is
  aborted and the text kept). Unknown fields are ignored.
- Server error text is shown only as plain text, at most 300 characters,
  with control characters, bidi controls and `<`, `>`, `&` removed.

Status handling: 0 (connection refused) "Ollama isn't running."; 403
"Ollama refused the request."; 404 on chat "This model isn't installed any
more."; anything else non-2xx a generic error plus the server's `error`
text. No first byte within 300 s (a model can take minutes to load on a CPU)
or no data for 120 s aborts with "Ollama stopped responding." Stop and Esc
abort the request; a reply that was already partly shown is kept and marked
stopped. Late events of any aborted or finished request are ignored.

Owner check (see [below](#port-owner-helper)): `none` is "Ollama isn't
running.", `other` "Another user's program is using port N. Hearthwire won't
send anything to it.", any failure or a check that takes over 15 s
"Couldn't check which program is using port N."; only `self` and `system`
let a request through. Error texts never show the address, only its port.

Redirects: Qt's XMLHttpRequest follows HTTP redirects on its own, including
to another host or port, and repeats a POST body there; JavaScript never sees
the 3xx (measured with Qt 6.12.0 for 302 and 307). From readyState 3 on,
`responseURL` holds the address that actually answered, so every reply is
checked against the exact `OllamaChat.endpoint()` it was sent to. On the
first mismatch the request is aborted and nothing from it is read: a
redirected `/api/version` or `/api/tags` is "Something other than Ollama is
answering at this address." (no model list, nothing can be sent), a
redirected `/api/chat` ends as "Ollama reported an error." with no reply text
and no server error text shown.

Limits: by the time a redirect is seen, Qt has already sent the request to
the new address, so a trusted listener (one that passed the owner check) that
answers `/api/version` and `/api/tags` normally but redirects only
`POST /api/chat` still hands the prompt to wherever it points, possibly
another computer. That is the same trust as in a listener that proxies the
request onward itself; the owner check covers only the configured port. An
unload request (no prompt) is sent the same way and its reply is never read.
The check also cannot tell programs of your own user apart. While a reply
streams, it is read at most every 100 ms (Qt decodes the whole body again on
each read), and once more when it ends.

## Stay signed in helper

For **Stay signed in → Encrypted** the plasmoid runs the helper for a few
fixed jobs. These commands touch no provider credentials, make no network
requests, and pass no chat data; the wallet jobs read and write only the
folder's own key entry in KDE Wallet. The plasmoid builds them in
`plasmoid/contents/ui/ChatStorage.js` from fixed words and integers only, as
`env HEARTHWIRE_RUN=<n> HEARTHWIRE_APPLET=<applet> python3 -P -m hearthwire ...`
(`-P`: Python doesn't put the working folder on the module path).
`HEARTHWIRE_RUN` is a run counter and `HEARTHWIRE_APPLET` the widget id; together
they keep command names unique across widgets and settings pages so replies are
told apart. The helper ignores both.

### Layout

- Encrypted folder (gocryptfs cipher directory):
  `$XDG_DATA_HOME/hearthwire/vault/` (`~/.local/share` when `XDG_DATA_HOME` is
  unset or not absolute).
- Mount: `$XDG_RUNTIME_DIR/hearthwire/vault/`. `XDG_RUNTIME_DIR` must be set,
  absolute, a real directory, owned by you and mode `0700`, else the reply is
  `no-runtime-dir`. The bare mountpoint is mode `0700` while mounting and
  `0500` while locked.
- Profiles: `<mount>/web/applet-<N>-g<G>/` is the generation folder, one per
  widget id `N` and profile generation `G` (`chatProfileGeneration`, raised by
  Clear chat data). It is only a container: each chat site keeps its own
  profile in `site-<id>/` inside it, so no two sites share cookies, storage,
  cache or service workers. Folders are mode `0700`.
- Site ids: exactly one of the built-in ids `claude`, `chatgpt`, `grok`,
  `gemini`, `copilot`, `mscopilot`, `local`, or an added site's `user-`
  followed by 8 lowercase hex digits (`user-[0-9a-f]{8}`). `ollama` is never a
  site id. Ids are matched exactly, never trimmed or by prefix; the grammar is
  prefix-free, so two ids never share a folder.
- KDE Wallet key slot: `$XDG_DATA_HOME/hearthwire/vault-keys/wallet.conf`
  (folder `0700`, file `0400`, outside the cipher directory). It is a copy of
  `gocryptfs.conf` whose master key is wrapped with a random key
  (`openssl rand -hex 32`) kept in your KDE Wallet (`localWallet`, normally
  `kdewallet`), folder `Hearthwire`, entry `encrypted-chat-folder`. The
  passphrase slot (`gocryptfs.conf`) is never changed by it and stays the
  recovery slot. While being set up the copy is `wallet.conf.new` (gocryptfs
  itself writes `wallet.conf.new.tmp`) and its key is staged in the entry
  `encrypted-chat-folder.new`; while the new slot is swapped in, the previous
  one is `wallet.conf.old`. Leftovers of all of these are cleared.
- Lock file: `$XDG_RUNTIME_DIR/hearthwire/vault.lock` (`flock`). Jobs that
  may open a window (`create`, `unlock`, `change-passphrase`, `add-key`,
  `remove-key`) wait for it as long as needed; all others (including
  `auto-unlock`) give up after 5 seconds with `busy`.

A mount is used only after `/proc/self/mountinfo` shows a `fuse.gocryptfs`
mount of exactly that cipher directory with your `user_id` and without
`allow_other` or `allow_root`, and the mount root is a directory you own on a
different device than its parent. Every folder below it is opened one level
at a time without following symlinks.

### Commands

| Command | Does | Success reply |
| --- | --- | --- |
| `--vault status` | Reports the folder's state; cleans up a dead mount; never prompts | `{"ok":true,"state":"absent"}`, `"damaged"`, `{"ok":true,"state":"locked","wallet":W}`, `{"ok":true,"state":"unlocked","wallet":W}` (optionally with `"missing"`, see below), or `{"ok":true,"state":"unavailable","missing":[...]}` |
| `--vault create` | Creates and initialises the folder (kdialog `--newpassword`), then mounts it (kdialog `--password`); deletes a `vault-keys/` left from an older folder | `{"ok":true}` |
| `--vault unlock [--method passphrase]` | Mounts the folder (kdialog `--password`); already unlocked is success | `{"ok":true}` |
| `--vault unlock --method wallet` | Mounts the folder with the wallet slot: gocryptfs runs `kwallet-query -r` itself (KWallet's own password prompt if the wallet is locked; capped at 120 s); already unlocked is success | `{"ok":true}` |
| `--vault auto-unlock` | For Plasma start: like `unlock --method wallet`, but only when the Secret Service says the wallet is unlocked; otherwise `wallet-closed` and nothing else runs, so it never prompts | `{"ok":true}` |
| `--vault add-key --method wallet` | Sets up (or replaces) the wallet slot, folder locked or unlocked: copies `gocryptfs.conf`, stages a new random key in the wallet, re-keys the copy with `gocryptfs -passwd -config` (kdialog `--password` for the current passphrase), then swaps slot and key in; a failure leaves an existing slot working | `{"ok":true}` |
| `--vault remove-key --method wallet` | Deletes the wallet slot, then overwrites the wallet entry (and a leftover staging entry) with a fresh random value and deletes it; no slot and no entry is success; needs no openssl (without it the overwrite is skipped) | `{"ok":true}` |
| `--vault lock` | `fusermount3 -u`; retried after 0.5 s and 1 s, never forced or lazy; already locked or a dead mount is success | `{"ok":true}` |
| `--vault change-passphrase` | `gocryptfs -passwd`, only while locked (kdialog `--password`, then `--newpassword`) | `{"ok":true}` |
| `--vault destroy` | Deletes the cipher directory, `vault-keys/` and the bare mountpoint, only while not unlocked, then the wallet entry when this folder had a wallet slot and the wallet holds it; nothing there is success | `{"ok":true}` |
| `--web-data prepare --store encrypted --applet N --generation G [--sites IDS]` | Creates `web/applet-N-gG/` inside the verified mount and, for each id in `IDS`, `site-<id>/` inside it (all `0700`; an existing folder is reset to `0700` and keeps its contents). Without `--sites` only the generation folder is made. First, if the generation folder's root holds anything but `site-<id>` entries (rollback evidence, see below), it deletes everything in it, site folders first, then makes the listed ones empty. Run when a site is first opened | `{"ok":true}` |
| `--web-data prune --store encrypted --applet N --generation G --known IDS` | Inside `applet-N-gG/` only, deletes every entry except a `site-<id>/` folder whose id is in `IDS`: unknown or removed sites, and a symlink or file wearing a known name (it is unlinked, never followed). If the root holds anything but `site-<id>` entries (rollback evidence, see below), it deletes every entry, known site folders included. Never touches other generations, other applets or anything else in `web/`. A missing `web/` or generation folder is success and nothing is created. The widget runs it only when its site list reads as valid, after each unlock's prepare and after an added site is removed | `{"ok":true}` |
| `--web-data remove-site --store encrypted --applet N --generation G --site ID` | Deletes `applet-N-gG/site-<ID>` only (a symlink there is unlinked, never followed); a missing folder is success. Before the delete it scans `/proc/<pid>/fd` and `/proc/<pid>/maps` of every process whose real, effective, saved and fs uids (the four `Uid:` fields of `/proc/<pid>/status`) all are the caller's; every other process (other users', and root's through sudo or a setuid program, which can read the folder anyway) is skipped, and so is any process whose fd folder, fd links or maps can't be read (vanished, non-dumpable, with file capabilities like kwin_wayland, or in another user namespace: a normal Plasma desktop always has some, review-4 H1). It replies `busy` and deletes nothing while any scanned process has a file in that folder open or mapped (resolved path equal to the folder or below it; a ` (deleted)` suffix is stripped once). An open file whose path is too long for the kernel to give (4096 bytes or more) counts too when it is on the folder's device or its device can't be read. Then, covering processes the scan can't see, it checks every entry named `LOCK` below the folder (Chromium's LevelDB lock; walked with directory fds, never following a link, one open listing per level, at most 511 levels, 2000000 entries and 30 seconds, else `os-error` and nothing deleted; a folder moved away during the walk counts as held). A regular file is opened `O_RDWR\|O_NOFOLLOW\|O_NONBLOCK` without creating it and gets a non-blocking `fcntl` write lock and then a non-blocking `flock`, each released at once. A held lock, a `LOCK` entry that isn't a regular file (FIFO, directory, socket, device or symlink; never followed), or a `LOCK` or folder that can't be opened (anything but gone), is `busy` too. If `/proc` can't be listed it replies `os-error` and deletes nothing. Up to 30 seconds (the `LOCK` check) can lie between the `/proc` scan and the delete, and a file that a process opens in that time without a `LOCK` is not seen; the widget asks only after the site's views and profile are gone. Used by "Clear <site> data" after the site's profile is gone | `{"ok":true}`; `{"ok":false,"error":"busy"}` while a file in the folder is open |
| `--web-data remove --store encrypted --applet N [--keep G]` | Deletes this widget's `applet-N-g*` folders, except generation `G` when given; nothing there is success. Unchanged by per-site folders: deleting a generation folder deletes its `site-*` folders with it | `{"ok":true}` |
| `--web-data purge` | Deletes the encrypted folder and `vault-keys/` for `scripts/install.sh --uninstall-web-data`, then the wallet entry when `vault-keys/` held a wallet slot, kwallet-query and qdbus6 are there and the wallet holds it; refuses while anything is mounted at the mountpoint or from the cipher directory (also checks `/run/user/<uid>`); runs no other tool | `{"ok":true,"removed":[...]}` with any of `"vault"`, `"vault-keys"`, `"wallet-entry"` in that order (empty when nothing was there) |

**Rollback evidence.** Since every site has its own profile, nothing this
version makes lives at the root of `applet-N-gG/`; only an older version that
opened the folder as its one shared profile (1.0.1 or earlier, after a
downgrade) writes there. Any root name that isn't `site-` plus a valid site id
counts. Then `prepare` and `prune` delete every entry with the safe delete
(`remove_entry`): all site entries first and the root leftovers last, so a
refused entry (`not-owned`) keeps the evidence and the next run tries again.
Every site then starts signed out, and no account from before the downgrade
comes back (review REV-M1). `prepare` does this too because it runs before any
saved profile opens; prune alone would come after one.

#### How the widget uses the web-data commands

Every chat site has its own Qt WebEngine profile. Its storage name
`applet-<N>-g<G>-<id>` (only a label; the path is given explicitly) and its
folder `<runtime>/hearthwire/vault/web/applet-<N>-g<G>/site-<id>` are built
only by `ChatStorage.siteProfileName` and `siteProfilePath`, which return ""
for anything that isn't a site id. The `prepare`, `prune` and `remove-site`
builders in `ChatStorage.webDataCommand` return "" when any id fails the
grammar; the step then fails and no command runs. main.qml runs the steps one
at a time:

- **Unlock:** once `--vault status` says `unlocked` and saved sign-ins are
  wanted, the order is `remove-site` for each id in `chatPendingSiteClears`,
  then `prepare --sites`, then (after the first prepare of this generation
  since the unlock) `remove --keep G` and `prune --known`. `prepare --sites`
  covers the sites the shown panes need (the current site, and the second
  pane's in split view), never one whose delete is still owed, and the
  prepare reply never counts a pending id as prepared. `remove --keep G`
  deletes older generations, including the shared profile from 1.0.1 or
  earlier; `prune --known` takes every built-in site id (added sites join in
  a later version). These steps show no card. A site gets a saved profile only
  after its folder was prepared in the current generation; until then its view
  waits.
- **A shown site without a folder** (a site switch, split view): one more
  `prepare --sites`, at most one at a time, again without pending ids.
- **Clear <site> data** with saved sign-ins.
  Clear <site> data first records the site in the widget's settings, then deletes its saved sign-in; if the delete fails, the site stays closed and is deleted at the next unlock (also after a restart) before it can open again, and Clear chat data, once its delete succeeds, settles every such pending delete.
  main.qml first stores the id in `chatPendingSiteClears` ("" or
  comma-separated site ids, written with `ChatStorage.pendingClearsText` and
  read strictly with `parsePendingClears`, which drops anything that isn't a
  site id) and calls `writeConfig()` when the configuration offers it. Only if
  the stored value took does ChatView destroy the site's views and then its
  profile. main.qml drops the site from the prepared set, waits
  `chatProfileCloseWait` (1 s) and runs one `remove-site --site <id>` for each
  owed id not yet tried in this round. An ok reply removes the id from the
  list, and the site is prepared again when shown. A failure marks it tried
  and shows `site-remove-failed`; the id stays in the list, so the site stays
  closed (never prepared) until a later unlock's `remove-site` works, also
  after a Plasma restart. In memory mode no helper runs: destroying the
  profile is the whole clear.
- **Clear chat data:** a new generation, wait, `remove`, then `lock`. Deleting
  the generation folders deletes every `site-*` folder, so an ok `remove`
  reply empties `chatPendingSiteClears`; a failed one leaves it as it is.
- **The one-time move** (`chatProfileLayout` 0): at start the widget raises
  `chatProfileGeneration` once and stores 1 (Encrypted on a widget already set
  up: the Chat tab's notice shows until **Got it** stores 2) or 2. The keep
  step after the next unlock's prepare then deletes the old shared profile's
  folder.

`absent` means there is no cipher directory or it is empty. `damaged` means the
cipher directory holds files but no regular `gocryptfs.conf`: gocryptfs can
neither open nor initialise it, so `create`, `unlock`, and `change-passphrase`
fail with `damaged` and only `destroy` (or `purge`) clears it.

With `"state":"unavailable"`, `missing` lists, in this order, whichever of
`gocryptfs`, `gocryptfs-v2` (gocryptfs is older than 2.0, or its version can't
be read), `kdialog`, and `fusermount3` are not found on `PATH`. `--store`
accepts only `encrypted`; there is no unencrypted store.

`wallet` (only with `locked` and `unlocked`) is `set-up` when
`vault-keys/wallet.conf` is a regular file of yours with mode `0400`, `off`
when there is none (or anything else is in its place), and `unavailable` when
`kwallet-query` or `qdbus6` is missing, KWallet is disabled
(`isEnabled` = false), or `qdbus6` did not answer within 2 seconds. When a
tool is missing the reply also has `"missing"` with any of `kwallet-query`,
`qdbus6` and `openssl`, in that order (packages `kwallet`, `qt6-tools` and
`openssl`). `qdbus6` is looked up on `PATH` as `qdbus6` first, then as
`qdbus-qt6` (Fedora's `qt6-qttools` installs only that name); either is
called and reported as `qdbus6`, held to the same argument contract, and,
like every tool, must resolve to an absolute path. `openssl` is needed only by `add-key` (`remove-key`, `destroy`
and `purge` skip their best-effort overwrite without it), so when only it is
missing `wallet` still says `set-up` or `off`. `status` never checks the
wallet entry or opens the wallet; `unlock --method wallet` does. It does run
one `qdbus6 … org.kde.KWallet.isEnabled` query (when kwallet-query and qdbus6
are there and the folder is locked or unlocked): that call can D-Bus-activate
kwalletd6 if it is not running yet, and while a KWallet password prompt is
pending it waits for its 2 second timeout, so `status` can take up to 2
seconds longer and then reports `wallet:"unavailable"` for that call.

Wallet unlock, step by step (all queries through `qdbus6` with a 2 second
timeout, answers are booleans, the wallet's name or a handle):

1. `org.kde.kwalletd6 /modules/kwalletd6 org.kde.KWallet.isEnabled`; false →
   `wallet-disabled`. `localWallet` must match `^[A-Za-z0-9._ -]{1,64}$` and
   not start with `-`.
2. The slot must be set up (see above), else `not-set-up`.
3. `auto-unlock` only: `org.freedesktop.secrets
   /org/freedesktop/secrets/aliases/default Label` must equal the wallet's
   name, then that alias's `Locked` is read (else the collection
   `/org/freedesktop/secrets/collection/<name>` when the name is a valid path
   element). Anything but `false` is `wallet-closed`. kwalletd6 `isOpen` is
   never used: it is false right after a PAM login even with the wallet
   unlocked.
4. `keyDoesNotExist(<wallet>, Hearthwire, encrypted-chat-folder)` (answers
   while locked, without a prompt); true → `not-set-up`.
5. `gocryptfs -q -nosyslog -config <slot> -extpass kwallet-query -extpass
   --folder -extpass Hearthwire -extpass --read-password -extpass
   encrypted-chat-folder -extpass <wallet> <cipher> <mount>`, then the usual
   mount checks.

Setting up (`add-key`) is staged, so a failed re-setup (Cancel, a wrong
passphrase, a wallet error) leaves an existing slot and entry working:

1. After the same step 1, `gocryptfs.conf` is copied to `wallet.conf.new`.
2. `openssl rand -hex 32` writes into `kwallet-query --folder Hearthwire
   --write-password encrypted-chat-folder.new <wallet>` through a pipe. If
   openssl fails after kwallet-query stored what it got (an empty value),
   that staging entry is deleted again (`wallet-write-failed`).
3. `kwallet-query --read-password encrypted-chat-folder.new` writes into a
   second pipe, and only when it exited 0 does that pipe become the stdin of
   `gocryptfs -passwd -q -config <slot>.new -extpass kdialog ... <cipher>`
   (kwallet-query prints its errors on stdout, so a failed read must never
   reach gocryptfs).
4. When gocryptfs exited 0, the copy is made `0400` and fsynced;
   `wallet.conf` (if any) becomes `wallet.conf.old` and the copy becomes
   `wallet.conf`. The staged key is then moved to the real entry:
   `kwallet-query --read-password encrypted-chat-folder.new` into a pipe and,
   after it exited 0, `kwallet-query --write-password encrypted-chat-folder`
   from that pipe (the helper never reads it). Only when that write exited 0
   is `wallet.conf.old` deleted; otherwise the new slot goes back to
   `wallet.conf.new` and `wallet.conf.old` back to `wallet.conf`, so the old
   slot keeps opening the folder with the old entry (unless kwallet-query
   changed the real entry before it failed).
5. The staging entry is overwritten with a fresh value and deleted, after a
   success and after a failure. When the wallet itself did not answer
   (`wallet-failed`) it is not asked again; a staging entry left then is
   deleted by the next set-up or `remove-key`, and by `destroy` or `purge` when
   `vault-keys/` holds a slot file (after a failed first set-up it doesn't).

On the first set-up a failure leaves no slot. `remove-key` removes the slot
first in every case; if it then fails (`missing-tool`, `wallet-disabled`,
`wallet-failed`), only wallet entries may remain. It removes both the entry
and a leftover staging entry: each is overwritten with a fresh value (only
when openssl is there), then deleted through
`org.kde.KWallet.open(<wallet>, 0, Hearthwire)` → handle,
`removeEntry(handle, Hearthwire, <entry>, Hearthwire)`,
`close(handle, false, Hearthwire)`, and checked with `keyDoesNotExist`.
`destroy` and `purge` delete the files first and the entries last (openssl
is not needed), and touch the wallet only when this data folder's
`vault-keys/` held a wallet slot of ours (a regular file `wallet.conf`, or the
`wallet.conf.old` / `wallet.conf.new` an interrupted set-up leaves; checked
without following links before anything is deleted). A stray or empty
`vault-keys/` leaves the wallet alone and is not reported as `wallet-entry`.
There `wallet-failed` means only an entry may remain (`remove-key` or
KWalletManager removes it; running destroy or purge again does not, the slot
being gone), and purge reports `wallet-entry` when it removed either entry.

Calls that may show KWallet's own password prompt (the wallet is locked):
`kwallet-query` in `unlock --method wallet`, `add-key`, `remove-key`,
`destroy` and `purge`, and `open` in the last three. Each is capped at 120
seconds; a timeout is `wallet-failed`. The key never passes through the
helper: it moves only between children through pipes the helper holds but
never reads, and never appears in argv, the environment or a reply.

Argument rules (argparse exits 2 with a usage message on stderr otherwise):

- `--web-data`, `--vault`, `--prompts`, `--read-dropped`, `--port-owner`,
  `--install-info`, `--usage-history`, `--settings-backup`, `--migrate`, and
  `--chat-http-warned` (see
  [Confirmed http sites helper](#confirmed-http-sites-helper)) cannot be combined with each other or with `--json`, `--providers`,
  `--catalog`, or `--detect`.
- `--method passphrase|wallet` needs `--vault unlock`, `add-key`, or
  `remove-key`; `add-key` and `remove-key` need `--method wallet`; `unlock`
  defaults to `passphrase`.
- `--store`, `--applet`, `--generation`, `--keep`, `--sites`, `--known`, and
  `--site` need `--web-data` `prepare`, `prune`, `remove-site`, or `remove`.
  `prepare`, `prune`, and `remove-site` need `--store`, `--applet`, and
  `--generation` and refuse `--keep`; `remove` needs `--store` and `--applet`
  and refuses `--generation`; `purge` takes none of them.
- `--sites` is only for `prepare` (optional), `--known` only for `prune`
  (required), `--site` only for `remove-site` (required). `IDS` is 1 to 207
  comma-separated site ids (see Layout) with no duplicates, no spaces and no
  empty items; `ID` is one site id. Any other id, including `ollama`, is a
  usage error and nothing is touched.
- `N` and `G` are plain decimal integers from 0 to 2147483648 (at most 10
  digits; no sign, leading zero, spaces, or underscores), and so is the
  `--keep` and `--id` value. `--applet 0` is refused for `--web-data` too
  (Plasma applet ids start at 1), as for `--usage-history`.
- Every option may be given at most once, under any of its names or
  abbreviations (`--site a --site b`, `--gen 0 --generation 1`); a repeat is a
  usage error that names the option but never its value.
- `--usage-history read|record|clear` need `--applet N` with N from 1 to
  2147483648 (the widget's Plasma applet id; 2147483648 is the
  hearthwire-hyprland app's and refused for the widget, see App mode); only `clear --all` takes no
  `--applet`, and `--all` is refused anywhere else (and in app mode, see App
  mode). `--settings-backup export` needs `--applet N` (1 or more); `status`
  and `import` accept it and ignore it, except that the other front end's id
  is `applet-not-found` (App mode). `--store`, `--generation` and `--keep`
  stay `--web-data` only.
- `--data` is refused with every command (audit M1: settings must never be
  in argv, which every local user can read through `/proc`). The refusal
  names the option but never echoes its value.

### Replies and errors

Every job prints one JSON object on stdout and exits 0 (143 after a stop
signal, see Signal handling below). Replies never contain
paths, names, counts, keys, or passphrases; stderr carries only argparse usage.
Children get an argument list (no shell) with stdin, stdout, and stderr on
`/dev/null`; the only exceptions are the pipe between the second
change-passphrase dialog and gocryptfs and the wallet key's pipes (openssl →
`kwallet-query -w`; `kwallet-query -r` → `gocryptfs -passwd -config`), which
the helper never reads, the version line of `gocryptfs -version`, and the
`qdbus6` answers. gocryptfs runs with `-q -nosyslog`
(and `-init -q`, so the master key is never printed). Every child's arguments
are checked against an allow-list before it starts: gocryptfs gets only
`-init`, `-passwd`, `-q`, `-nosyslog`, `-extpass`, and `-config` (each only in
its phase, plus a lone `-version`) and absolute paths; `-config` only with the
one slot path the helper computed (`wallet.conf` to mount, `wallet.conf.new`
to re-key); the `-extpass` program is kdialog (or, in app mode,
`hearthwire-askpass` at its fixed path), the relay running one of those, or exactly
`kwallet-query --folder Hearthwire --read-password encrypted-chat-folder
<wallet>` (never the staging entry); `fusermount3` only `-u <mountpoint>`;
kdialog only the new-passphrase dialog; `openssl` only `rand -hex 32`;
`kwallet-query` only `--read-password` or `--write-password` of
`encrypted-chat-folder` or `encrypted-chat-folder.new` in folder
`Hearthwire` (the one-time migration has its own rule, in the last section of
this page; it never applies to `-extpass`); `qdbus6` only the kwalletd6 methods `isEnabled`, `localWallet`,
`keyDoesNotExist`, `open`, `removeEntry`, `close` with our folder, those two
entries and app id, and the Secret Service properties
`Label` and `Locked`. Anything else (for example `-passfile`, `-masterkey`,
`-ko`, `-o`, another `-config`, `-fsname`, `-zerokey`, `-fusedebug`) and any
argument containing `allow_` outside an `-extpass` value is refused with
`os-error`. `gocryptfs -passwd`, and with it
the Python extpass relay, runs with every `PYTHON*` variable removed and
`PYTHONNOUSERSITE=1` and `PYTHONSAFEPATH=1` set. A tool that `PATH` finds only
through a relative entry counts as missing.

Before mounting, under the lock and with nothing mounted, the bare mountpoint
must be empty. The only leftovers removed there are `web/applet-<N>-g<G>/`
folders you own (a chat that kept writing into the in-memory directory after
another widget locked the folder); they are deleted without following links.
Anything else there gives `mount-failed` and nothing is deleted.

A failure is `{"ok":false,"error":"<code>"}`:

| Code | Meaning |
| --- | --- |
| `missing-tool` | A needed tool is missing or could not start |
| `no-runtime-dir` | `XDG_RUNTIME_DIR` is unusable (see above) |
| `exists` | `create`: a folder already exists |
| `absent` | `unlock`, `change-passphrase`: no folder yet (or gocryptfs found no folder) |
| `damaged` | `create`, `unlock`, `change-passphrase`: the cipher directory holds files but no `gocryptfs.conf`; delete it with `destroy` |
| `cancelled` | The passphrase window was cancelled, or the passphrase was empty |
| `wrong-passphrase` | gocryptfs rejected the passphrase |
| `init-failed` | `create`: gocryptfs could not initialise the folder |
| `mount-failed` | `create`, `unlock`: the mount did not come up, or the mountpoint holds something other than leftover profile folders |
| `not-verified` | The folder is not unlocked, or the mount failed the checks above (a failed check after mounting unmounts it again) |
| `stale-mount` | A dead mount could not be cleaned up |
| `busy` | The lock file is held by another job, the folder is mounted elsewhere, `lock` found it still in use, or `--web-data remove-site` found a file in the site's folder still open (nothing deleted) |
| `not-locked` | `change-passphrase`, `destroy`, `purge`: the folder is unlocked (for `purge`: anything is mounted there) |
| `symlink`, `not-directory`, `not-owned` | Something in the way is a symlink, not a folder, or not yours; nothing is followed and it is not deleted. `--web-data prune` and `remove` stop there; entries before it (in name order) may already be gone |
| `not-set-up` | `unlock --method wallet`, `auto-unlock`: no usable wallet slot, or the wallet has no entry for it (gocryptfs exit 11 with `-config`, too) |
| `wallet-disabled` | Wallet jobs: KWallet is disabled (`isEnabled` = false) |
| `wallet-missing` | `add-key` (Plasma, KDE Wallet): KWallet is enabled but has no wallet file yet (`~/.local/share/kwalletd/<wallet>.kwl`); the wallet was never created. New in 028-B; nothing was run |
| `wallet-closed` | `auto-unlock`: the wallet is locked (or its state is unknown); nothing was run |
| `wallet-failed` | Wallet jobs: `kwallet-query` exited non-zero or did not finish within 120 s (denied, cancelled, locked and not answered, no entry), a `qdbus6` query failed or timed out, `localWallet` is not a valid name, or (gocryptfs exit 9 with the wallet extpass) an empty value; for `remove-key`, `destroy`, `purge`: the wallet entry may remain |
| `wallet-mismatch` | `unlock --method wallet`, `auto-unlock`: the wallet's value does not open the slot (gocryptfs exit 12); set the wallet up again |
| `wallet-write-failed` | `add-key`: openssl failed, gocryptfs could not write the slot (exit 24 or another code) or the slot could not be saved |
| `legacy-data` | `create`, `unlock`, `auto-unlock`, `add-key`, `--web-data purge`, `--usage-history record`, `--settings-backup export`: the previous version's data folder still exists and only the installer may move it; nothing else was done. The Chat tab and settings page show one fixed message, and `scripts/install.sh --uninstall-web-data` stops with one |
| `os-error` | Any other failure, including unexpected errors (no traceback is printed) |

The plasmoid accepts only these codes (plus `empty-passphrase`, which the
helper does not currently send because gocryptfs reports an empty passphrase
like a cancel). Any other code becomes `failed`; a non-zero exit or output
that is not one of the replies above becomes `bad-reply`. Every failure keeps
the Chat tab on its card or in the private session; nothing is saved.

gocryptfs exit codes are mapped as measured with gocryptfs 2.6.1 (2.7.0 was
compared with it by its source only, not run): 12
`wrong-passphrase`; 9 `cancelled`; 10 `mount-failed`; 6 `absent` (`exists`
for `create`); 11 `absent`; 19 `busy` when a mount is present afterwards,
else `mount-failed`; anything else `init-failed` (`create`), `mount-failed`
(mount), or `os-error` (`change-passphrase`). With the wallet slot (mount
with `-config`): 9 `wallet-failed`, 12 `wallet-mismatch`, 11 `not-set-up`,
10 and 19 `mount-failed`, 6 `absent`, anything else `mount-failed`. Re-keying
the slot (`add-key`): 9 `cancelled` (the current-passphrase window), 12
`wrong-passphrase`, 6 and 11 `absent`, 24 and anything else
`wallet-write-failed`.

### Signal handling

Task 011c (`src/hearthwire/core/termination.py`): the clean stop below
applies when the helper gets SIGTERM, SIGHUP or SIGINT. The Hyprland app
sends SIGTERM for its time limit, a disconnected or destroyed source, and
when it quits; a logout sends SIGTERM too. The Plasma widget's executable
engine instead deletes the process of a dropped source, which is SIGKILL
(closing the settings window, removing the widget, plasmashell quitting).

Task 011d (`src/hearthwire/core/worker.py`) covers the widget too: a SIGKILL
of the helper still stops the step. From the command line (`python3 -m
hearthwire`, the console script), `--vault` and `--prompts` run in a worker
process:

- The process the front end started (the front) forks the worker (no exec)
  right after it checked the arguments and the front end, and only if it
  has a single thread and libc's `prctl` is there; otherwise the job runs
  in the front as before. It opens nothing and never takes the vault lock.
  SIGTERM, SIGHUP and SIGINT are blocked from just before the fork. The
  front forwards them to the worker (one ignored at start stays ignored in
  the front) and then unblocks them, so one that came meanwhile, or one
  blocked at start, is forwarded too. It waits for the worker and exits with
  its exit status; its old mask comes back afterwards. stdout and stderr are
  inherited, so the reply and the exit status are unchanged.
- The worker first sets `PR_SET_DUMPABLE` to 0 (no core dump, no same-user
  ptrace or `/proc/<pid>/mem` read; a failure there is ignored). A SIGTERM
  ignored at start is set back to its default, so the death signal always
  stops the job (fail closed); SIGHUP and SIGINT ignored at start stay
  ignored. It sets `PR_SET_PDEATHSIG` to SIGTERM and reads it back with
  `PR_GET_PDEATHSIG`. If that fails (a seccomp filter, say), the worker runs
  nothing and exits with 120, and the front runs the job itself, as when
  `prctl` is missing or the process has a second thread; a stop that came
  meanwhile ends the run with exit 143 and no reply. Then the worker checks
  that the front is still its parent; if not, it exits at once and runs
  nothing. Then it records stop signals, unblocks them (its children get
  the old mask without them) and runs the job, holding the vault lock
  itself. A stop that came before the job's own signal handling is kept, so
  the job stops at its first check.
- When the front is killed (SIGKILL included), the kernel sends the worker
  SIGTERM, and the stop below runs there. A forwarded signal followed by
  that one is the same stop. The front never exits before its worker is
  reaped, so no worker outlives a front that exited on its own.
- The app kills the front 1 s after its SIGTERM when it quits, or 3 s after
  it on a forced stop. That kill now reaches only the front: the worker
  keeps going, including the 10 s finish wait below, and holds the vault
  lock until its step is finished or undone. A job started meanwhile waits
  for the lock (or replies `busy` after 5 s, as for any held lock).

Every command starts with SIGCHLD set to its default. For `--vault` and
`--prompts` only, the helper (the worker, when split) records SIGTERM,
SIGHUP and SIGINT (a signal ignored at start stays ignored) and sets SIGCHLD
to its default for the run. It acts on the signal at the next point where it
waits: for a dialog's or kwallet-query's child, for the vault lock, or in the
change-passphrase poll loop. After a stop signal no child that can wait for
the user is started any more, and neither is the mount after an `-init` that
finished. `fusermount3`, `gocryptfs -version` and `cmp`
are short and never cut short. Neither are the `qdbus6` calls, including a
wallet `open` that may wait for KDE Wallet's own prompt (up to 120 s): the
job then waits for that answer and finishes normally.

- Every child that can wait for the user (gocryptfs `-init`, mount and
  `-passwd`, the new-passphrase dialog, kwallet-query, openssl, the prompt
  text box) runs in its own process group. An unfinished step's group gets
  SIGTERM, 0.3 s, then SIGKILL.
  - The group is signalled only while its leader is confirmed unreaped
    (`waitid` with `WNOWAIT`), so the id is still ours.
  - It is signalled only when the child is that group's leader; otherwise
    only the child is signalled.
  - A child that was already reaped is never signalled. Nothing else is ever
    signalled: not the helper's group, not a front end.
- A child that already exited is only reaped. A gocryptfs that mounted and
  exited 0 leaves its daemon (the open folder) alone, and so does a daemon
  from an earlier unlock.
- A step that already has everything it needs gets up to 10 s to finish
  instead of being cut off:
  - `-passwd` once the new-passphrase dialog returned 0 (while that dialog
    is still open, the stop is immediate);
  - `-init` once it has started writing the folder;
  - add-key's `kwallet-query -w` of the real entry, once it has started.
  A finished change or add-key then replies as usual. A finished `-init`
  leaves a complete, locked folder, and no mount is started after it.
- The unfinished step is undone:
  - a mount that came up before gocryptfs reported it is unmounted and the
    mountpoint sealed (0500);
  - a folder that an unfinished `create` made is removed (only while still
    empty). An `-init` cut off at its first write can leave only
    `gocryptfs.conf.tmp`; with no `gocryptfs.conf` next to it, that regular
    file of yours is removed first (without following links), so the folder
    is never left `damaged`;
  - `add-key`: `wallet.conf.new` is removed. A stop while the staged key is
    read for the copy to the real entry, or a `-w` that does not finish within
    the 10 s, puts the old `wallet.conf` back, as after other failures. The
    staged entry is then deleted. A `-w` that timed out may still have
    written the real entry, so run `add-key` again if the wallet unlock fails.
  - the prompt's pending file is removed;
  - `passwd.status` is cleared.
- Entry deletes (`remove-key`, `destroy`, the add-key cleanup) skip their
  overwrite after a stop, or end it when the signal comes while it waits, and
  still delete through `qdbus6`. A `remove-key` stopped this way finishes and
  replies as usual.
- The reply is then `{"ok":false,"error":"interrupted"}` with exit status
  143, whichever signal it was. A signal that arrives after the last such
  wait lets the job finish its short file work and print its normal reply
  (exit 0). Other commands keep Python's default signal behaviour.
- Neither front end reads a stopped job's reply, so `interrupted` is not
  in the plasmoid's list of codes. Should one ever be read, the non-zero exit
  makes it `bad-reply`.

### How the plasmoid uses the wallet jobs

`chatVaultUnlock` (String, default `passphrase`; only the exact word `wallet`
means KDE Wallet, anything else is the passphrase) is written only by
Settings → General (`cfg_chatVaultUnlock`), and only after the helper answered:
`add-key --method wallet` succeeded → `wallet`; `remove-key --method wallet`
succeeded (or no slot was set up) → `passphrase`. The Chat tab uses the wallet
only when the setting is `wallet` **and** `status` says `"wallet":"set-up"`
(`ChatStorage.effectiveUnlockMethod`); a missing or unknown `wallet` field
counts as `unavailable`. `auto-unlock` is queued only once, from main.qml's
`Component.onCompleted`, behind a `status`, and runs only when that status is
`locked` with `wallet: set-up` and nothing locked it on purpose
(`ChatStorage.dropStep`); `wallet-closed` and `busy` from it show nothing. The
card's **Unlock** runs `unlock --method wallet` (or the passphrase), **Use
passphrase instead…** runs `unlock`, and after `wallet-mismatch` or
`not-set-up` **Set up KDE Wallet again…** runs `add-key --method wallet`,
then the wallet unlock.

## Prompt library helper

Saved prompts and personas live only inside the unlocked encrypted folder
(`src/hearthwire/core/promptstore.py`):

- `<mount>/library/` (`0700`) holds `prompt-<id>.txt` and `persona-<id>.txt`
  (`0600`, UTF-8) and `personas.json` (`0600`, `{"<model>": <persona id>}`,
  model names and integers only). Ids are integers from 1, unique across both
  kinds, never reused below the highest id in use.
- At most 100 items; a prompt holds at most 32000 characters, a persona 8000.
- Nothing is written anywhere else. While the folder is locked every command
  fails with `locked`.

| Command | Does | Success reply |
| --- | --- | --- |
| `--prompts list` | Returns every saved item, sorted by id, and the per-model persona defaults (only those pointing at a listed persona). Files that are not regular files of yours, symlinks, odd names, invalid UTF-8 or over the cap are skipped | `{"ok":true,"items":[{"id":N,"kind":"prompt"\|"persona","text":"..."}],"personas":{"<model>":N}}` |
| `--prompts add --kind prompt\|persona` | Opens `kdialog --title Hearthwire --textinputbox "<fixed label>"` (app mode: `hearthwire-askpass`, same argv; no initial text) with its stdout on a new `O_EXCL` file inside `library/`; files it as the next id | `{"ok":true,"id":N}` |
| `--prompts replace --id N` | The same dialog; replaces item `N` (same id and kind) | `{"ok":true,"id":N}` |
| `--prompts remove --id N` | Deletes item `N` (and every persona default pointing at it) | `{"ok":true}` |
| `--prompts set-persona --model <name> --id N` | Makes persona `N` the default for `<name>` | `{"ok":true}` |
| `--prompts set-persona --model <name> --none` | Clears `<name>`'s default (nothing saved is success) | `{"ok":true}` |

The dialog's answer is accepted only when kdialog exits 0 and the file is not
empty: one trailing newline (kdialog adds it) is dropped; strict UTF-8, no
NUL, not only whitespace, within the character cap. The helper does not hold
the vault lock while the dialog is open (only before and after), so other
widgets keep working; its open file keeps the mount busy, so a Lock at that
moment answers `busy` until the dialog is closed. Afterwards the library must
still be the same directory in a verified mount.

`list` is the one reply that carries user text (plan D53); nothing is logged
and no reply carries a path. Rules: `--kind` only and always with `add`;
`--id N` (1 to 2147483648) with `replace` and `remove`, or with
`set-persona` instead of `--none`; `--model` only and always with
`set-persona`, matching `^[A-Za-z0-9._:/+-]{1,200}$` and not starting with
`-`. Otherwise argparse exits 2.

Errors (`{"ok":false,"error":"<code>"}`): `locked` (nothing is mounted),
`not-verified` (a mount failed the checks, or vanished while the dialog was
open), `cancelled` (Cancel, or an empty answer), `too-long`, `not-text`
(invalid UTF-8 or NUL), `full` (100 items, or 200 persona defaults),
`absent` (no such item, or `set-persona --id` names a prompt), `busy` (vault
lock held), `missing-tool` (no kdialog; in app mode no trusted `hearthwire-askpass`), `os-error` (anything else, including
a symlink or non-folder in place of `library/`). A stop signal while the
text box is open closes it, removes the pending file and replies
`interrupted` with exit status 143 (see Signal handling, under the Stay
signed in helper).

The plasmoid builds these commands only in `PromptLibrary.js`
(`promptsCommand`), with the same `env HEARTHWIRE_RUN=… HEARTHWIRE_APPLET=…
python3 -P -m hearthwire` prefix, from fixed words, ids (1 to 2147483648) and a
model name checked against the helper's rule; anything else builds nothing.
main.qml runs one job at a time, lists the library whenever the folder turns
unlocked and after every change, and drops its copy (and queued changes) as
soon as the folder is not unlocked. Replies are reduced by `parseList` (at
most 100 items with a valid id, kind and non-empty text within its cap,
duplicates dropped; defaults kept only for valid model names pointing at a
listed persona) and `parseChange`. The text is shown as plain text only and
never written to the configuration.

## Dropped file helper

For a single local `file://` URL dropped on the Ollama chat, the plasmoid
runs `--read-dropped <HEX>`, where `<HEX>` is the path's UTF-8 bytes as
lowercase hex (`^([0-9a-f]{2}){1,4096}$`; the decoded path must be absolute
and contain no NUL; otherwise argparse exits 2). It stands alone like the
other helper modes (`src/hearthwire/core/droppedfile.py`). It runs no
program and writes nothing.

- `lstat` first: anything but a regular file (symlink in the last
  component, FIFO, device, directory) is refused before it is opened. Then
  `O_RDONLY|O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC|O_NOCTTY`; the opened file must be
  the same one.
- Size 1 to 131072 bytes (`/proc` files report 0). A file that grows while
  being read is refused.
- Before the open, the file's filesystem type comes from
  `/proc/self/mountinfo` (the mounts of its device number; for a device no
  line names, the longest mount point above its real path). proc, sysfs,
  efivarfs, securityfs, pstore, debugfs, tracefs, cgroup, cgroup2, bpf,
  configfs, fusectl, devpts, mqueue, hugetlbfs, binfmt_misc, autofs,
  rpc_pipefs and nsfs are refused (`not-file`). Unreadable mountinfo, or no
  mount for the file, is `os-error` (nothing is read).
- Strict UTF-8, no NUL, at most 32000 characters.

Reply: `{"ok":true,"text":"..."}` (the text only, never the path), or
`{"ok":false,"error":E}` with `absent` (missing), `unreadable` (permission),
`not-file` (not a regular file, a symlink, empty, a kernel pseudo-filesystem,
or a bad argument), `too-large`, `not-text`, `too-long`, `os-error`.

The plasmoid runs it only for a drop of exactly one URL on the Ollama chat or
the panel icon, with `PromptLibrary.hexPath(url)`: `file:///` URLs only (no
host, query or fragment), percent-decoded as UTF-8, absolute, no NUL, at most
8192 hex digits; anything else is "Drop text, not files." and runs nothing.
`parseDropped` accepts only a string of at most 32000 characters without NUL;
that text then goes through `OllamaChat.dropText` into the message box and is
never sent by itself.

## Port owner helper

Before the built-in Ollama chat loads the model list or sends a message, the
plasmoid asks the helper who listens on the Ollama port, so a prompt never
goes to another user's program that took the port while Ollama was down.
Local web UI runs the same check on its port before its page is created and
before each main-frame navigation to this computer
(`plasmoid/contents/ui/LocalOwnerCheck.qml`). The command is built only in
`plasmoid/contents/ui/OllamaChat.js` (`ownerCommand`), from integers only:

    env HEARTHWIRE_RUN=<n> HEARTHWIRE_APPLET=<applet> python3 -P -m hearthwire --port-owner <port>
    env HEARTHWIRE_RUN=<n> HEARTHWIRE_APPLET=<applet> python3 -P -m hearthwire --port-owner <port> --address <ip>

The env words only keep DataSource names unique (as for the Stay signed in
helper); the helper ignores them. The command carries no prompt, model name,
or web address, touches no credentials, and makes no network request.

The `--address` form (task 006, round 2) is for a chat site you added by a
home-network IP address. `<ip>` is exactly that site's host:
- a canonical dotted quad in `10.0.0.0/8`, `172.16.0.0/12` or `192.168.0.0/16`
  (`192.168.1.20`);
- or a bracketed, lower-case, short-form IPv6 literal in `fc00::/7` outside
  `fd00:ec2::/32` (`[fd00::20]`).

Anything else (loopback, public, link-local, upper case, leading zeros, a
zone id, IPv6 without brackets) exits 2. If `<ip>` is not one of this
computer's own addresses, a connection to it leaves the machine, so no local
listener can take it: the reply is `remote`. If it is one, another local user
could listen on it, so the usual owner check applies to the listeners on
`<ip>` and on the wildcard. Loopback sites, Ollama and Local web UI keep the
plain form.

- Reads only `/proc/net/tcp` and `/proc/net/tcp6`, and with `--address`
  also `/proc/net/fib_trie`, `/proc/net/if_inet6` and `/proc/net/ipv6_route`;
  opens no socket and starts no program (`src/hearthwire/core/portowner.py`).
- With `--address`, this computer's addresses come from the kernel's tables:
  - IPv4: every `LOCAL` route in `fib_trie`, in every table. A `/N` local
    route makes its whole range local, so `ip route add local` (AnyIP)
    counts.
  - IPv6: the addresses in `if_inet6`, and every `ipv6_route` route flagged
    `RTF_LOCAL` (`0x80000000`).
  - There is no bind test: with `net.ipv4.ip_nonlocal_bind` any user can
    bind any address, and that says nothing about where a connection goes.
  - Packet-filter rules are not read. A NAT, port-forwarding or
    transparent-proxy rule (`iptables`/`nftables` DNAT or REDIRECT) can send
    traffic for a `remote` address to a local listener. Only root can set up
    such a rule, and root is already a trusted owner (uid 0 counts as
    `system`), so this is accepted and documented in `docs/privacy.md`.
  - A missing or unreadable table, a line of another shape, or a `fib_trie`
    without a single `LOCAL` route gives `unreadable`.
- Counts sockets in state LISTEN (`0A`) on `<port>` whose local address a
  connection to `127.0.0.1`, `localhost`, or `[::1]` can reach: `127.0.0.1`,
  `0.0.0.0`, `::1`, `::`, `::ffff:127.0.0.1`, `::ffff:0.0.0.0`. Other bind
  addresses (for example `127.0.0.2` or a LAN address) and connections in any
  other state are ignored. With `--address <ip>`, the counted addresses are:
  - for an IPv4 `<ip>`: `<ip>` and `0.0.0.0`, plus `::`, `::ffff:<ip>` and
    `::ffff:0.0.0.0` in `tcp6` (dual-stack sockets);
  - for an IPv6 `<ip>`: `<ip>` and `::`.
- Trusted owners are your own uid, root (uid 0), and the system `ollama`
  account when that user exists (`getpwnam("ollama")`; the 2.0 helper reads
  `/etc/passwd` only, see [Desktop commands](#desktop-commands)).
- A missing `/proc/net/tcp6` (kernel without IPv6) counts as no IPv6 sockets.
  A missing or unreadable `/proc/net/tcp`, an unreadable `tcp6`, or any line
  that does not parse gives `unreadable`, never `none`.

Reply (one JSON object on stdout, exit 0):

| Reply | Meaning |
| --- | --- |
| `{"ok":true,"owner":"none"}` | Nothing listens there |
| `{"ok":true,"owner":"self"}` | Every listener is yours |
| `{"ok":true,"owner":"system"}` | Every listener is trusted and at least one is root or `ollama` (the packaged `ollama.service`) |
| `{"ok":true,"owner":"other"}` | At least one listener belongs to another user |
| `{"ok":true,"owner":"remote"}` | Only with `--address`: the address is not this computer's, so no local listener can answer |
| `{"ok":false,"error":"unreadable"}` | The tables could not be read or parsed, or anything unexpected happened |

Replies never contain uids, user names, inodes, or addresses. `<port>` is a
plain decimal integer from 1 to 65535 (at most 5 digits; no sign, leading
zero, spaces, or underscores), `--port-owner` and `--address` may each be
given only once, `--address` needs `--port-owner`, and they can't be
combined with any other option;
otherwise argparse exits 2 with a usage message on stderr and prints nothing on
stdout. The plasmoid sends (or, for Local web UI and the sites on this
computer, loads) only for `self` or `system`, and a home-network site also
for `remote`, and fails closed on everything else, including a non-zero exit, any other
output (`bad-reply`), or no answer within 15 seconds. For Local web UI, a
server bound only to another loopback address (for example `127.0.0.2`) is
not seen and so reads as `none`: nothing loads.
The check cannot tell your own programs apart, and a listener could change in
the milliseconds between the check and the request; see `docs/privacy.md`.

## Usage history helper

Opt-in (plan D70): the widget runs it only while **Settings → General →
Privacy → Usage history** (`usageHistoryEnabled`, off by default) is on, and
to delete the history (`src/hearthwire/core/usagehistory.py`). No network, no
credentials, no provider data other than percentages.

- `$XDG_DATA_HOME` (when absolute, else `~/.local/share`)`/hearthwire/usage-history/`
  (`0700`) holds one `applet-<N>.json` per widget (`N` its Plasma applet id;
  the on/off choice is per widget, audit L1) and one shared `history.lock`
  (all `0600`). Every folder is opened through `webdata.open_base` /
  `open_child_dir` (no symlinks, owner checked). The single shared
  `history.json` of earlier builds is never read; every `clear` deletes it.
- `applet-<N>.json` is `{"history_version":1,"series":[{"provider_id","metric_id","points":[[t,used],...]}]}`.
  `t` is the start of a UTC hour bucket (a multiple of 3600), `used` an
  integer percent used from 0 to 100. A corrupt, oversized (over 256 KiB),
  duplicate-key or wrong-version file counts as empty, and so does one whose
  arrays and objects nest deeper than 6 (the format nests 5: document >
  series > entry > points > point). The depth is counted before the JSON is
  parsed, by a linear scan that skips string contents, so the limit doesn't
  depend on the Python build's recursion handling. Series of pairs the
  catalog no longer has, and odd points, are skipped.
- Writes hold an `flock` on `history.lock` (2 s wait, else `busy`), write an
  `O_EXCL|O_NOFOLLOW` temporary, fsync it, `os.replace` it with directory
  descriptors and fsync the folder. Each write keeps only the last 7 days
  (the current bucket and the 168 before it, so at most 169 points per
  series), drops future points, keeps one value per bucket (the last wins)
  and writes nothing when the bytes would not change. Temporaries a crashed
  writer left (of any widget) are deleted under the lock.
- `read` prunes too (audit L2): when the file holds points older than 7
  days, future points or anything it cannot use, it takes the lock, reads
  again, and rewrites the file exactly as `record` does, or deletes it when
  nothing within 7 days is left. With nothing to prune it takes no lock and
  creates nothing. When the lock stays held for 2 s the prune waits for a
  later `read`; the reply is the same pruned series.

| Command | Does | Success reply |
| --- | --- | --- |
| `--usage-history read --applet N` | Widget N's last 7 days (pruning the file as above) | `{"ok":true,"history_version":1,"bucket_seconds":3600,"now":<int>,"series":[...]}` |
| `--usage-history record --applet N --sample a.b=N,...` | Stores the sample in widget N's current bucket, then replies as `read` | the same |
| `--usage-history clear --applet N` | Deletes `applet-N.json`, the old shared `history.json` and stray temporaries; the folder too once only the lock is left in it (nothing there is success) | `{"ok":true}` |
| `--usage-history clear --all` | Deletes `usage-history/` and everything in it (nothing there is success) | `{"ok":true}` |

`series` entries are `{"provider_id","metric_id","points":[[t,used],...]}` in
catalog order, points ascending, empty series left out. The sample is
comma-joined pairs, each a fullmatch of
`[a-z_]{1,32}\.[a-z_]{1,32}=(100|[1-9]?[0-9])`, at most 64, none twice, each
a catalog (provider, supported metric) pair other than `extra_usage`;
anything else is `bad-sample` and writes nothing. `--sample` is required with
`record` and refused otherwise, `--applet N` (1 to 2147483648) is required
except with `clear --all`, and `--usage-history` stands alone; otherwise
argparse exits 2.

Errors (`{"ok":false,"error":"<code>"}`, exit 0): `bad-sample`, `symlink` (a
folder or file of ours is a symlink), `not-directory`, `not-owned`, `busy`
(`record`, `clear`; never `read`), `legacy-data` (`record` only: the previous
version's data still waits for the installer), `os-error` (anything else).
Replies never carry a path or text. `scripts/install.sh --uninstall-web-data`
also runs `--usage-history clear --all` once the chat sign-in data is gone.

### How the plasmoid uses it

`UsageHistory.historyCommand` builds
`env HEARTHWIRE_RUN=<run> python3 -P -m hearthwire --usage-history <op> --applet <Plasmoid.id>`,
plus `--sample <checked sample>` for `record`; anything odd gives no command. Steps
run one at a time from a queue, so a `clear` never overtakes a running
`record`.

- `read` once per Plasma session, when history is on and the Usage tab is
  shown.
- `record` after a successful usage refresh, at most once every 15 minutes
  (`RECORD_MIN_GAP_MS`), while history is on and the Usage tab is shown. The
  sample holds every catalog reading (not `extra_usage`) of each tracked
  provider whose status is `ok` and that is not a kept stale reading, with
  `used_percent` rounded and clamped to 0..100. An empty sample records
  nothing.
- `clear` when history is turned off. The widget first sets
  `usageHistoryClearOwed` to true, drops what it showed and queued, and sets
  it back to false only after `{"ok":true}`. `busy` is retried up to three
  times, three seconds apart (`CLEAR_MAX_TRIES`, `CLEAR_RETRY_MS`); any other
  failure, or the last `busy`, shows a fixed notice in the Usage tab. While
  the flag is set and history is off, the widget runs `clear` again at
  Plasma start and each time the popup opens. Turning history on clears the
  flag. **Delete usage history** on the settings page runs its own `clear`
  and shows a fixed result text.

`UsageHistory.parseReply` checks a whole reply: exit code 0, at most
257 KiB of stdout, exactly the keys above, `history_version` 1,
`bucket_seconds` 3600, catalog pairs only, none twice, points ascending hour
buckets inside the last 7 days with `used` 0..100, and a known error code.
Anything else is `invalid` and the shown series are dropped. Only
`legacy-data` has its own notice; the helper's text is never shown. Each
reading's sparkline (`usageSparkline`, standard layout only) is drawn from
these points.

## Confirmed http sites helper

Task 017 H2c (`src/hearthwire/core/httpwarned.py`). The origins whose "http
is not secure" warning the user confirmed (Chat tab above) are a piece of
browsing history, so in Plasma mode the helper keeps them in a private file
instead of Plasma's rc file (mode `0644` on most systems). No network, no
credentials.

- `$XDG_DATA_HOME` (when absolute, else `~/.local/share`)`/hearthwire/chat-http-warned/`
  (`0700`) holds `sites.json` and `sites.lock` (both `0600`, the lock
  empty). Every folder is opened through `webdata.open_base` /
  `open_child_dir` (no symlinks, owner checked); a group or other bit on the
  folder or a file is taken away. One list for every widget of the user.
- `sites.json` is `{"format":"hearthwire-http-warned","version":1,"origins":[...]}`.
  A corrupt, duplicate-key, oversized (over 64 KiB), too deep (over 3) or
  wrong-format file counts as empty; odd and repeated entries are skipped.
- An origin is exactly what ChatSites.js `httpWarnOrigin` writes and
  `cleanWarnedSites` keeps: a fullmatch of
  `http://(\[::1\]|[a-z0-9.-]+):([1-9][0-9]{0,4})`, the host not starting
  with `.` and without `..`, the port at most 65535, at most 300 characters
  in all. The list holds no repeats and at most 200, the newest; an origin
  already there keeps its place.
- Writes (`add`, `import`) hold an `flock` on `sites.lock` (2 s wait, else
  `busy`), delete stray temporaries, write an `O_EXCL|O_NOFOLLOW` temporary
  (`0600`), fsync it, `os.replace` it with directory descriptors and fsync
  the folder, and write nothing when the bytes would not change. `clear`
  deletes the folder under the lock.

| Command | Does | Success reply |
| --- | --- | --- |
| `--chat-http-warned list` | The stored origins, oldest first; creates nothing | `{"ok":true,"origins":["http://host:port",...]}` |
| `--chat-http-warned add --origin ORIGIN` | Adds ORIGIN last (newest) unless it is there, keeps the newest 200, replies as `list` | the same |
| `--chat-http-warned import --applet N` | One-time move (Plasma mode only): reads widget N's `chatHttpWarnedSites` from Plasma's rc file itself (as `--settings-backup export`, core/appletconfig.py), skips odd entries, puts them before the stored ones, keeps the newest 200, replies as `list`. A key that is missing or empty imports nothing; a value that is not a readable list is `settings-unreadable` and stores nothing, so the widget keeps its key; running it again changes nothing | the same |
| `--chat-http-warned clear` | Deletes `chat-http-warned/` (nothing there is success) | `{"ok":true,"origins":[]}` |

`--origin` is required with `add` and refused otherwise; a value that is not
an origin as above is a usage error (exit 2, the value never echoed), and the
module refuses it as `bad-origin` too. `--applet N` (1 to 2147483648) is
required with `import` and refused otherwise. `--chat-http-warned` stands
alone; otherwise argparse exits 2.

Errors (`{"ok":false,"error":"<code>"}`, exit 0): `bad-origin`, `symlink` (a
folder or file of ours is a symlink), `not-directory`, `not-owned`, `busy`
(`add`, `import`, `clear`), `legacy-data` (`add`, `import`: the previous
version's data still waits for the installer), `applet-not-found` (`import`:
no widget N of ours in the rc files, two of them, the app's id in Plasma
mode, or any `import` in app mode), `settings-unreadable` (`import`: an rc
file is a symlink, someone else's, not a regular file or too large, or the key's value is not a readable list),
`os-error` (anything else). Errors never carry an origin or a path; the
origins appear only in a success reply on stdout, never on stderr or in a
log.

`import` reads the rc file itself so the list never passes through argv,
which every local user can read through `/proc`. `add` does carry one
origin in argv for the moment the helper runs, as the whole address then is
in the browser's own command line. The widget passes it in single quotes:
`[::1]` holds the shell's glob characters.

The Hyprland / Omarchy app always starts the helper with `python3 -P -s`
(`-s` leaves the user site off `sys.path`), so a helper installed by
`scripts/install.sh` into `~/.local` is not used by the app, only the packaged
helper (inside the `hearthwire-hyprland` package since 1.2.2; since 1.3.0 also
inside the Arch `hearthwire` widget package, which has no separate helper package).

### How the plasmoid uses it (H2d)

Plasma mode only; the app keeps `chatHttpWarnedSites` in its `settings.json`
(`0600`) and never runs this command.

- At start: `env HEARTHWIRE_RUN=<run> python3 -P -m hearthwire --chat-http-warned list`
  fills the in-memory list. When the rc key still holds entries, first
  `... --chat-http-warned import --applet <Plasmoid.id>`, then, on `ok`, the
  widget sets `chatHttpWarnedSites` to `[]` (the key never comes back).
- On Open after the warning: `... --chat-http-warned add --origin '<httpWarnOrigin(url)>'`,
  and the reply's `origins` replace the in-memory list.
- A reply is used only with exit code 0, one JSON object with exactly the
  keys above, every origin passing `httpWarnOrigin(item) === item`, at most
  200, and a known error code; anything else leaves the list as it was.

## Settings backup helper

Saves the widget's settings to one fixed file and reads them back (plan D71;
no file dialog; `src/hearthwire/core/settingsbackup.py`). The widget runs it
from **Settings → General → Backup**, and `export` also from the panel menu's
**Back up settings** and from Automatic backup (task 007). No network, no
credentials.

Export saves the **applied** settings: the helper reads them itself, read
only, from Plasma's own config (`src/hearthwire/core/appletconfig.py`), so
nothing the user typed is ever in argv (audit M1). Changes not yet applied
are not in the backup. In app mode it reads the hearthwire-hyprland app's
settings file instead (App mode, below).

- `$XDG_CONFIG_HOME` (when absolute, else `~/.config`)`/plasma-org.kde.plasma.desktop-appletsrc`,
  else `plasmawindowedrc` next to it. The second file is tried when the
  first is missing, has no widget N, or its widget N is another plugin
  (plasmawindowed ids are small, so the desktop often has, say, a pager with
  the same id). In the desktop file the group is
  `[Containments][C][Applets][N][Configuration][General]` for any containment
  C, and the widget's group `[Containments][C][Applets][N]` must say
  `plugin=io.github.flybytechprog.hearthwire`. plasmawindowed keeps its
  widget at the top level, so `plasmawindowedrc` also takes `[Applets][N]`
  and `[Applets][N][Configuration][General]` (the containment form too); the
  desktop file never takes the top-level form. The settings of a widget of
  another plugin are never read. N names exactly one widget in a file (Plasma
  reads the group name as a number, so `021` and `21` are the same widget);
  two are `applet-not-found`, never a guess, and the other file is not tried
  then. When both files have our widget N, the desktop file wins.
- The rc file is opened `O_RDONLY|O_NOFOLLOW|O_NONBLOCK` and never written; a
  symlink, a non-regular file, another user's file or one over 4 MiB is
  `settings-unreadable` (no fallback to the other file).
- Lines are trimmed as KConfig trims them; `#` comments and lines without
  `=` are skipped; the last line of a key wins. Values are decoded exactly as
  `KConfigIniBackend::printableToString` does (`\s \t \n \r \\ \xHH`; `\;` and
  `\,` stay as written; a bad `\x` gives `x`; any other escape keeps its
  backslash). Keys with a suffix (`key[de]`, `key[$e]`, `key[$i]`) are
  ignored, never trusted, and a malformed group header starts a group that
  is not read.
- A key that is not there takes its `main.xml` default from
  `appletconfig.CONFIG_ENTRIES` (kept equal to `main.xml` by
  `tests/test_applet_config_sync.py`). A value that is not UTF-8, or a Bool
  or Int in a spelling KConfig never writes (Bool: `true on yes 1` /
  `false off no 0`, any case; Int: an optional sign and up to 10 digits), is
  dropped and counted like any other bad value.

- `$XDG_CONFIG_HOME` (when absolute, else `~/.config`)`/hearthwire/settings-backup.json`.
  The folder is `0700` and made only by `export` (which also tightens a safe
  existing one to `0700`); the file is `0600`, written as an
  `O_EXCL|O_NOFOLLOW` temporary, fsynced and `os.replace`d with directory
  descriptors. Export refuses to replace a symlink or someone else's file,
  and first deletes `settings-backup.json.<16 hex>.tmp` files a crashed
  export left (audit I1; a symlink there is unlinked, never followed).
  `scripts/install.sh --uninstall-web-data` keeps the backup (it holds no
  sign-ins) and says so, with its path, when it exists (audit I2).
- Format (version 2, task 007; written compact in this key order, ending in a newline):
  `{"format":"hearthwire-settings","version":2,"config_schema":3,"exported_at":"YYYY-MM-DDTHH:MM:SSZ","settings":{...},"sha256":"<64 hex>","signature":"<64 hex>"}`.
  Import also reads version 1, `{"format":…,"version":1,"config_schema":3,"exported_at":…,"settings":{…}}`
  (1.0.x and 1.1 pre-release builds); export always writes version 2.
  Exactly these keys per version (a version 1 file with either digest, or a
  version 2 file without one, is `invalid`); each digest is 64 lowercase hex
  digits (`fullmatch`, else `invalid`). `version` and `config_schema` must be
  integers (not booleans, else `invalid`); a `version` other than 1 or 2, or
  a `config_schema` other than 3, is `unsupported`.
- Canonical content (what both digests cover; M-2): `CONTENT_KEYS =
  ("format", "version", "config_schema", "exported_at", "settings")` as
  parsed from the file (before `validate_settings` drops anything),
  `json.dumps({k: doc[k] for k in CONTENT_KEYS}, ensure_ascii=False,
  sort_keys=True, separators=(",", ":"), allow_nan=False)` in UTF-8. So
  whitespace and key order don't count. A lone surrogate (a `\ud800`
  escape) has no UTF-8 form and is `invalid`.
  - `sha256 = hashlib.sha256(content).hexdigest()`;
  - `signature = hmac.new(key, b"hearthwire-settings-backup\x00" + content, hashlib.sha256).hexdigest()`
    (the prefix is `SIGN_CONTEXT`, domain separation).
  - Both are compared with `hmac.compare_digest`, the checksum first. A
    fixed test vector in `tests/test_settingsbackup.py` pins the bytes.
- `origin` (import only; informational, M-6: it never changes which
  settings are kept; M-8: once an `other` or `unsigned` import is applied,
  the next export signs those settings with this install's key):

  | File | Result |
  | --- | --- |
  | version 2, checksum and signature match this install's key | `"origin":"this-computer"` |
  | version 2, checksum doesn't match | `{"ok":false,"error":"damaged"}` from `status` and `import` (refused, M-4) |
  | version 2, checksum matches; signature doesn't, or the key is missing or unusable | `"origin":"other"` |
  | version 1 | `"origin":"unsigned"` |

- Backup key (M-1): `$XDG_DATA_HOME` (when absolute, else
  `~/.local/share`)`/hearthwire/backup-key`, exactly 32 bytes from
  `secrets.token_bytes(32)`, raw, mode `0600`. The folder is opened with
  `webdata.open_base` / `open_child_dir` (no symlink, ours) and must not be
  group- or other-writable; only `export` makes it (`0700`), after
  `refuse_legacy_data`, and tightens a safe existing one to `0700` with
  `fchmod` on the opened descriptor (round 3, LOW-B: no other user can then
  open it and hold its lock; a failed `fchmod` is `key-unusable`). `import`
  and `status` never change a mode. Only `export`
  makes the key: an `O_CREAT|O_EXCL|O_NOFOLLOW` temporary
  `backup-key.<16 hex>.tmp` at `0600`, fsynced, then `link()`ed to
  `backup-key` (never replaces; on `EEXIST` the existing key is read and
  used, so two exports at once share one key), the temporary unlinked and
  the folder fsynced. Export first deletes stale `backup-key.<16 hex>.tmp`
  files (a symlink is unlinked, never followed). Export holds an exclusive
  `flock` on the backup folder's descriptor for its whole write, and on the
  key folder's while it reads or makes the key (round 2, LOW-1; the key
  folder's descriptor, and so its lock, is closed before the backup is
  written, when the key is already final), so a concurrent export never
  deletes another's live temporary or sees a key mid-link. When both are the
  same folder (`XDG_DATA_HOME` equal to `XDG_CONFIG_HOME`; compared by
  `(st_dev, st_ino)` of the opened descriptors), the lock is taken once
  (round 3, LOW-A). Import takes the key folder's lock shared, `status`
  none. No lock file is made; a wait over
  10 s (`LOCK_WAIT_SECONDS`) is `os-error`, and a file system without flock
  runs unlocked (still fail-closed). Read (`export` and
  `import`; `status` never reads it, and `import` only after the checksum
  passed) with `O_RDONLY|O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC|O_NOCTTY`; it must be
  a regular file, ours, with no group or other bits, exactly 32 bytes and one
  name (`st_nlink == 1`); an open refused with `ELOOP`, `EACCES`, `ENXIO` or
  `EISDIR` counts as unusable too. A crash between `link()` and the unlink
  of the temporary leaves the key with two names (`st_nlink` 2), so import
  gives `other` until the next export, whose stale cleanup removes the
  temporary first, so that export uses the key as before (INFO-A).
  Otherwise `export` is `key-unusable` and `import` gives `other`; the key
  is never replaced or repaired (M-5). No rotation. The key is never in
  argv, the environment, stdout, stderr, a reply, the backup or a log.
  `scripts/install.sh --uninstall-web-data` and package removal leave it
  (M-9).

| Command | Success reply |
| --- | --- |
| `--settings-backup status [--applet N]` | `{"ok":true,"exists":false}` or `{"ok":true,"exists":true,"exported_at":"..."}` |
| `--settings-backup export --applet N` | `{"ok":true,"saved":N,"dropped":M}` |
| `--settings-backup import [--applet N]` | `{"ok":true,"exported_at":"...","settings":{...},"dropped":M,"origin":"this-computer"\|"other"\|"unsigned"}` |

`--applet N` (1 to 2147483648, the widget's Plasma applet id) is required
with `export`; `status` and `import` accept it and ignore it, except that the
other front end's id is `applet-not-found` (App mode). `--data` is
refused everywhere; `--settings-backup` stands alone. `status` and `import`
create nothing (no folder, no key) and check the whole file the same way,
the checksum included; only `import` checks the signature. The argv is
unchanged by task 007: no key, path or setting is ever on the command line.

One check (`validate_settings`) runs on the applied settings export reads
(every `BACKUP_KEYS` key, defaults included) and on the import file. JSON with NaN, Infinity, overflowing numbers or duplicate keys is
refused, and so is JSON whose arrays and objects nest deeper than 4, both the
file and the JSON a setting holds (both nest at most 2). The depth is counted
before parsing, by a linear scan that skips string contents, so the limit
doesn't depend on the Python build's recursion handling. Only `BACKUP_KEYS` are kept, in that order; unknown keys,
`EXCLUDED_KEYS` (`chatSignInStorage`, `chatProfileGeneration`,
`chatAutoLockMinutes`, `chatVaultUnlock`, `chatSiteZoom`,
`configSchemaVersion`, `initialSetupComplete`, `usageHistoryEnabled`,
`usageHistoryClearOwed`, `chatProfileLayout`, `chatPendingSiteClears`) and
known keys with a value the widget would not store are dropped and counted
in `dropped`. Strings hold at most 4096 characters (`chatCustomUrls` 32768,
`chatUserSites` 458752 UTF-16 units) and no C0/C1 controls or lone
surrogates; a boolean is never an integer.

A second pass checks the keys that may name an added site: `chatSites`,
`chatSiteOrder`, `chatDefaultSite` and `middleClickOpens` may name only the
added ids of the `chatUserSites` the same settings keep (none when that key
is absent or dropped). Any other `user-` id drops that whole key.

| Key | Accepted value |
| --- | --- |
| `trackedProviders` | JSON array of catalog provider ids, none twice |
| `providerMetrics` | JSON object `{providerId: [metric ids of that provider]}`, none twice |
| `providerOrder` | `""` or a JSON array like `trackedProviders` |
| `usageMode` | `remaining` or `used` |
| `refreshInterval` | 60, 300, 900, 1800 or 3600 |
| `tooltipShowsUsage`, `usageCompact`, `alertLowEnabled`, `alertResetEnabled`, `chatKeepOpen`, `showUsageTab`, `showChatTab` | boolean |
| `tooltipMetrics` | `""` or a JSON object like `providerMetrics` |
| `usageWarnPercent` / `usageCriticalPercent` | 50 to 90 / 55 to 95, steps of 5 |
| `usageNormalColor`, `usageWarnColor`, `usageCriticalColor` | `""` or `#rrggbb` (kept in lower case) |
| `alertLowPercent` | 5, 10, 15, 20, 25, 30, 40 or 50 |
| `chatSites` | JSON array of `claude chatgpt grok gemini copilot mscopilot local ollama` and the kept added ids, none twice |
| `chatDefaultSite` | one of those ids |
| `chatSiteOrder` | `""` or a JSON array like `chatSites` |
| `chatUserSites` | JSON array of added sites under the rules above (`settingsbackup.user_site_name_error`, `user_site_url_error`, the same codes as `ChatSites.js`); one bad entry, extra key, repeated id or name, more than 200 entries or more than 458752 UTF-16 units drops the whole key. Re-serialized with the keys in `id, name, url` order |
| `chatOllamaUrl` | `http://<127.0.0.1\|localhost\|[::1]>:<1-65535>` exactly as the widget stores it |
| `popupDefaultTab` | `chat` or `usage` |
| `popupSize` | `compact`, `normal` or `large` |
| `shortcutOpens` | `popup`, `chat`, `ollama` or `usage` |
| `panelRing` | `off`, `auto` or a catalog `provider.metric` pair (not `extra_usage`) |
| `middleClickOpens` | `refresh`, `usage`, `ollama`, a web site id or a kept added id |
| `chatCustomUrls` | JSON object `{webSiteId: address}` (D74); every address non-empty and valid under the rules of `ChatSites.validateCustomUrl` (https only, http only for Local and only to loopback, at most 2048 UTF-16 units, no whitespace or control characters, no user info, no local address except for Local). One bad entry drops the whole key |

`BACKUP_KEYS` and `EXCLUDED_KEYS` together are every `main.xml` key, with no
overlap (`tests/test_settings_backup_sync.py`). `backupAutoExport` and
`backupRestoreAt` (task 007) are excluded, so a restore never changes backup
behavior.

The helper is stricter than the widget about custom addresses: it rejects
every C0 and C1 control character in them, while
`ChatSites.validateCustomUrl` refuses only JavaScript whitespace, C0 and
U+007F. An address the widget accepted with U+0085 or another C1 character
therefore drops the whole `chatCustomUrls` key on export.

JSON settings are stored re-serialized as `JSON.stringify` writes them, in
catalog order. `dropped` on export counts the backup keys whose applied
value failed; excluded keys are never read. An export that keeps nothing is
`bad-data` (an existing backup is never replaced with an empty one).

Errors (`{"ok":false,"error":"<code>"}`, exit 0): `absent` (no backup;
`import` only), `invalid` (not a backup file), `unsupported` (another
version or schema), `too-large` (file over 512 KiB, or an export that would
be), `damaged` (`status` and `import`: a version 2 file whose `sha256`
doesn't match its content), `key-unusable` (`export` only: the backup key or
its folder is unsafe, see above; nothing was exported), `bad-data` (export:
no applied setting passed), `symlink`, `not-owned`,
`unsafe-mode` (the backup folder or file is group- or other-writable),
`legacy-data` (`export` only: the previous version's data still waits for the
installer), `applet-not-found` (`export` only: no rc file has exactly one
widget of ours with that id), `settings-unreadable` (`export` only: an rc file
is a symlink, not a regular file, not yours, or over 4 MiB), `os-error`.
Replies never carry a path.

### How the plasmoid uses it

`SettingsBackup.backupCommand` builds
`env HEARTHWIRE_RUN=<run> python3 -P -m hearthwire --settings-backup <op> --applet <Plasmoid.id>`;
anything odd gives no command. One step runs at a time.

- `status` when the General page opens and after each export, for the
  "Last backup" line.
- `export` on **Export**, and after an inline **Replace** confirmation when
  a backup exists (or its status isn't known to be `absent`). main.qml also
  runs exactly `SettingsBackup.backupCommand("export", root.backupRun,
  Plasmoid.id)` for the menu's **Back up settings** and for Automatic backup
  (`backupAutoExport`, about 3 s after an Apply that changed a backup key,
  and once when it is turned on); it never runs `status` or `import`.
- **Restore settings…** writes `backupRestoreAt` (`String(Date.now())`) and
  opens Settings; General runs `status` then `import` when that request is
  at most 60 s old (`SettingsBackup.restoreRequested`).
  The helper saves the applied settings it reads itself; changes not yet
  applied do not count, so the page asks for Apply first.
- `import` on **Import**. `SettingsBackup.importPlan` checks every value
  again with the widget's own rules (the catalog, `ChatSites.siteIds`,
  `ChatSites.validateCustomUrl`, `OllamaChat.checkedAddress`, the ring
  pairs, and `ChatSites.validateUserSite` / `serializeUserSites` with the
  same cross-key check, the added ids taken only from the import's own
  `chatUserSites`), drops what fails, and adds that to the helper's
  `dropped`. `origin` is shown as one line ("Made by Hearthwire on this
computer." or, for `other` and `unsigned`, one warning) and is never passed
to `importPlan` or `addressChanges`. The confirmation lists address changes, added sites ("Adds
  <name> (<host>)") and removed ones ("Removes <name> and deletes its site
  data when you apply") as plain text, at most 8 lines and a count. It also
  drops both levels when the warning level isn't below the critical one, and
  both tab switches when they would hide both tabs. Only
  after an inline **Replace** does `applyBackup` set the page's `cfg_` values
  for backup keys (never an excluded key); Apply on the General page saves
  them. A plan with nothing to apply shows a fixed message instead.

`SettingsBackup.parseReply` accepts exit code 0, at most 512 KiB + 1024
characters of stdout (`MAX_REPLY_CHARS`),
exactly the keys of each reply above and a known error code; anything else
is `bad-reply`. Every code is shown as fixed text, never the helper's own.

## Install info helper

A script install (`scripts/install.sh`: `pip install --user`,
`kpackagetool6 -i`) puts the helper in the Python user site and the widget in
`$XDG_DATA_HOME/plasma/plasmoids`. Both win over a system package, so after a
package is installed an older script copy keeps running. The widget runs
`hearthwire --install-info` once per start (main.qml) and once per open of
Settings → General to notice that, and to pick the package names of the
distribution family for its install hints
(`src/hearthwire/core/installinfo.py`). The command is built only by
`InstallInfo.command(run, applet, retry)` in
`plasmoid/contents/ui/InstallInfo.js`, as
`env HEARTHWIRE_RUN=<run> HEARTHWIRE_APPLET=<applet>` followed by one of two
fixed forms:

1. `python3 -P -s -m hearthwire --install-info` (`retry` not `true`): the
   first run. `-s` leaves the user site off `sys.path`, so the system package
   answers even when an older home-folder copy (which doesn't know the
   option) would be imported; the reply still reports that copy, since the
   directories are checked directly.
2. `python3 -P -m hearthwire --install-info` (`retry === true`): run once,
   only when the first run exited non-zero (`InstallInfo.needsRetry(exitCode,
   retried)`: `exitCode !== 0 && retried !== true`), for example because no
   system package is installed. A script install alone then still reports
   its distro family.

A first run that exits 0 is never retried, whatever it printed. The retry's
result is final: its exit code and stdout go through the same strict
`InstallInfo.parseReply`, so a failing retry (such as a copy too old to know
the option) means unknown, and there is never a third run. The retried flag is
never cleared, so a widget start or a page open makes at most two runs. Only
the exit code and stdout are read, never stderr. `scripts/install.sh
--remove-script-install` runs the checkout's copy to see whether a package is
installed before it removes the script copy.

Read only: no network, no credentials, nothing written or started, and no
Hearthwire copy is imported (each directory is checked with
`importlib.machinery.PathFinder.find_spec`). It stands alone like the other
helper modes (argparse exits 2 otherwise).

Reply (one JSON object on stdout, exit 0, keys in this order):

    {"ok":true,"install_info_version":1,"helper":"user"|"system"|"other","system_helper":BOOL,"user_helper":BOOL,"user_plasmoid":BOOL,"system_plasmoid":BOOL,"distro":"arch"|"fedora"|"debian"|"other"}

| Key | Meaning |
| --- | --- |
| `helper` | Where the running `hearthwire` package lives: `user` in `site.getusersitepackages()`, `system` in a site directory of the base interpreter (`site.getsitepackages()`, `/usr/local` included), `other` anywhere else (a checkout, a venv, `PYTHONPATH`) |
| `user_helper` | A regular `hearthwire` package (with `__init__.py`) is in the user site directory |
| `system_helper` | One is in a system site directory |
| `user_plasmoid` | `$XDG_DATA_HOME/plasma/plasmoids/io.github.flybytechprog.hearthwire/metadata.json` is a regular file (links followed); `$XDG_DATA_HOME` defaults to `~/.local/share` when unset or relative |
| `system_plasmoid` | The same under any absolute `$XDG_DATA_DIRS` entry (`/usr/local/share:/usr/share` when unset or without one), except an entry that is the data home itself |
| `distro` | The family from os-release, see below |

The site directories come from `site`, not from `sys.path`, so the reply is
the same under `python3 -s` or in a venv. Empty and relative entries and the
current directory are never searched.

`distro` reads `/etc/os-release`, or `/usr/lib/os-release` only when that does
not exist. The file, after following links, must be inside `/etc` or
`/usr/lib`, be a regular file and hold at most 64 KiB; it must be UTF-8 without
NUL, and every line must be blank, a `#` comment, or `KEY=value` with the
value unquoted (no spaces, quotes, `\`, `` ` `` or `$`) or in matching quotes.
Anything else makes `distro` `other`. `ID` is looked up first, then each
`ID_LIKE` word in order; the first known word wins:

| Word | `distro` |
| --- | --- |
| `arch`, `cachyos`, `manjaro`, `endeavouros` | `arch` |
| `fedora` | `fedora` |
| `debian`, `ubuntu`, `kubuntu`, `neon` | `debian` |
| anything else, or no os-release | `other` |

Any surprise is `{"ok":false,"error":"os-error"}`. The reply never holds a
path, version, name or file text. The widget treats the install as shadowed
when `(user_helper && system_helper) || (user_plasmoid && system_plasmoid)`,
and then shows the fixed notice "A script install of Hearthwire is running
instead of the installed package…" with the remedy on Settings → General and
in the Usage tab. A helper too old to know `--install-info` exits 2 with a
usage message, which counts as unknown (no notice). A widget copy older than
this release never asks, so a script install of such a version that hides
the package shows no notice; the README says how to check by hand.

`scripts/install.sh --remove-script-install [--restart-plasma]` removes what
the script installs in the home folder and nothing else: the helper in the
Python user site (`pip uninstall`, only when `site.getusersitepackages()`
holds a copy and `pip show` resolves `hearthwire` to exactly that directory;
pip also deletes its `~/.local/bin/hearthwire` entry point and may remove
`~/.local/bin` if that leaves it empty),
the folder `$XDG_DATA_HOME/plasma/plasmoids/io.github.flybytechprog.hearthwire`
(a link there is unlinked, never followed), the four
`icons/hicolor/scalable/apps/hearthwire*.svg` icons and
`knotifications6/hearthwire.notifyrc`. It never touches Hearthwire's data
or settings (`~/.local/share/hearthwire`, `~/.config/hearthwire`,
`~/.config/hearthwire.notifyrc`, the widget settings), never touches a file
outside the home folder, never runs `sudo` or `kpackagetool6`, and refuses to
run as root. Without both system copies (by `--install-info`) it first warns
that Hearthwire is gone until a package is installed. It prints each removed
item, says so when there was nothing to remove (a second run is harmless),
and asks for a Plasma restart unless `--restart-plasma` did one.

`kpackagetool6 -s` also finds the system package in `/usr/share`, so the
installer never uses it to ask whether this user has a widget copy: a plain
install runs `kpackagetool6 -u` only when
`$XDG_DATA_HOME/plasma/plasmoids/io.github.flybytechprog.hearthwire` (an
absolute `$XDG_DATA_HOME`, else `~/.local/share`) is a folder and `-i`
otherwise, and `--rollback-hearthwire` runs `kpackagetool6 -r` only for that
folder, never for the package. Likewise the rollback runs `pip uninstall
hearthwire` only when `pip show` names exactly the Python user site
(`site.getusersitepackages()`, the same check as `--remove-script-install`);
a copy pip finds anywhere else, such as the system package, is left in place
and the script says where it is.

## App mode (hearthwire-hyprland)

The helper also serves `hearthwire-hyprland`, the separate Hyprland/Omarchy
app (task 008, slice 011; `src/hearthwire/core/frontend.py`). Nothing changes
for the Plasma widget: without the variable below every command behaves
exactly as in 1.1.0.

- Environment, never argv: `HEARTHWIRE_FRONTEND` is unset, `plasma` or `app`.
  Only the app's process runner sets it, in the child's environment; no
  command-line option sets or changes it. Any other value (also the empty
  string, other case or spaces) runs nothing: the reply is
  `{"ok":false,"error":"bad-frontend"}` on stdout with exit status 2 (usage
  errors stay argparse's, exit 2 with a message on stderr). The value is never
  echoed.
- The helper never passes any `HEARTHWIRE_*` variable to a program it starts
  (`core/childenv.py`: gocryptfs and what it runs, the dialog, the `-passwd`
  relay, fusermount3, secret-tool, busctl, openssl, kwallet-query, qdbus6,
  kdialog, the login shell). Only the worker, a fork of the helper that
  starts no program itself, keeps them. The helper's own environment is not
  changed.
- App id: `APP_APPLET_ID = 2147483648` (2**31). In app mode every `--applet`
  must be that id; in Plasma mode that id is refused. Both are
  `{"ok":false,"error":"applet-not-found"}` (exit 0), for `--web-data`,
  `--usage-history` and every `--settings-backup` operation, before anything
  is read or created. So the app's chat profiles
  (`web/applet-2147483648-g<G>/`) and history (`usage-history/applet-2147483648.json`)
  never mix with a widget's. `usagehistory.run` and `webdata.run` check the
  id again on their own. Shared on purpose: the encrypted folder, the
  settings backup file and the backup key.
- `--usage-history clear --all` (install.sh only) is unchanged in Plasma
  mode. In app mode it would delete every widget's history, so it is refused
  with `{"ok":false,"error":"applet-not-found"}` (exit 0, nothing deleted);
  the app clears its own history with `clear --applet 2147483648`.
- `--migrate …` rewrites Plasma's own files and moves the widget's wallet
  entry, so app mode refuses every operation with
  `{"ok":false,"error":"bad-frontend"}` and exit status 2, before anything
  is read. `legacy.run_operation` refuses app mode (and a bad value) with
  `bad-frontend` again on its own.
- `--prompts add|replace` (app mode, task 015): the text box is
  `hearthwire-askpass --title Hearthwire --textinputbox <fixed label>` (see
  Omarchy extras), run only at exactly
  `/usr/lib/hearthwire-hyprland/hearthwire-askpass` and only while
  `frontend.askpass_path()` trusts it; otherwise they reply `missing-tool`.
  kdialog is never looked up in app mode. Cancel (exit 1), the one trailing
  LF and the caps work as with kdialog. `list`, `remove` and `set-persona`
  work as in Plasma mode. `replace` looks the item up first, as in Plasma
  mode, so it replies `locked` while the encrypted folder is locked and
  `absent` for an id that does not exist, before `missing-tool`.
- `--settings-backup export --applet 2147483648` (app mode) reads the app's
  settings file below instead of Plasma's rc files. A missing folder or file,
  or a file that is not exactly the format, is `bad-data`; a link, a
  non-regular file or folder, someone else's, a folder whose permission bits
  are more open than 0700 or a file more open than 0600 (any group or other
  bit, read included), or a file over 1 MiB is `settings-unreadable`; other codes as
  before. The backup file and its format are the same for both front ends, so
  a backup made in one restores in the other (origin `this-computer`, the
  key is shared).
- `--vault …` (app mode): the passphrase dialog is `hearthwire-askpass`
  instead of kdialog, with kdialog's arguments (`--title T --password P`,
  `--title T --newpassword P`; it prints the passphrase and a newline, exit 0
  OK, 1 cancelled). It is used only at exactly
  `/usr/lib/hearthwire-hyprland/hearthwire-askpass`, never looked up on
  `PATH` or taken from the environment, and only while that path is a
  regular file (not a link) owned by root, executable, without set-id bits
  and not writable by group or others, and `/usr/lib/hearthwire-hyprland`,
  `/usr/lib`, `/usr` and `/` are real directories (not links) owned by root
  and not writable by group or others. Otherwise `status` replies
  `{"ok":true,"state":"unavailable","missing":["hearthwire-askpass"]}` (in
  `TOOLS` order, so `["gocryptfs","hearthwire-askpass","fusermount3"]` when
  all three are missing) and the dialog operations reply `missing-tool`;
  kdialog is never used in app mode, even when it is installed. The child
  allow-list (Replies and errors, above) takes `hearthwire-askpass` only at
  that path, as an `-extpass` program, as the dialog the `-passwd` relay
  runs, and as the new-passphrase dialog. Each mode takes only its own
  dialog in all three places: app mode only that path (never kdialog),
  Plasma mode only an absolute kdialog (never `hearthwire-askpass`).
- KDE Wallet (app mode): the wallet slot (`vault-keys/wallet.conf`) belongs
  to the Plasma widget and is never used or changed. The vault's argv check
  refuses every kwallet-query and qdbus6 argv, and the `kwallet-query`
  extpass, in app mode; Plasma mode refuses every `secret-tool` and
  `busctl` argv and the `secret-tool` extpass in the same way, so neither
  mode runs the other's tools. `openssl rand -hex 32` is the one program
  both modes may run. `destroy` and `--web-data purge` still delete the shared folder and
  its key slots, but run no wallet tool in app mode, so a wallet entry the
  widget made stays there (useless without the slot) until the widget's
  remove or uninstall; purge's reply then has no `wallet-entry`.
- Secret Service (app mode, task 014): the method `wallet` means the
  session keyring through libsecret's `secret-tool` (`core/secretkey.py`).
  Plasma mode is unchanged and never runs `secret-tool` or `busctl`.
  - Key slot: `vault-keys/secret-service.conf` (mode 0400; with `.new`,
    gocryptfs's `.tmp` and `.old` while a set-up swaps), separate from
    `wallet.conf`, made and swapped in by the same staging, commit and
    rollback steps as the KDE Wallet slot. Its key is 64 hex digits from
    `openssl rand -hex 32`, stored without a trailing LF in the keyring item
    `application hearthwire item encrypted-chat-folder` (the staging item is
    `encrypted-chat-folder.new`). The key moves only through pipes: openssl
    into `secret-tool store`, `secret-tool lookup` into `gocryptfs -passwd`,
    or `secret-tool lookup` as gocryptfs's `-extpass` program. The helper
    never reads it, and an empty key is never stored.
  - CLI: `--vault unlock|add-key|remove-key --method wallet` and
    `--vault auto-unlock` mean the Secret Service in app mode. No new
    option and no new error code.
  - `--vault status` in app mode, with `state` `locked` or `unlocked` only,
    adds `"keyring":"secret-service"` (always that word) and
    `"keyringStorage"`: `plain`, `encrypted` or `unknown`. Plasma-mode
    replies never contain either field. `wallet` keeps its three words:
    - `set-up`: `secret-service.conf` is a regular file of ours with mode
      0400, and the Secret Service answers;
    - `off`: the Secret Service answers but there is no slot;
    - `unavailable`: `secret-tool` or `busctl` is missing, or the query of
      the default collection's `Locked` property fails (no service, or no
      default collection).
    `missing` may list `secret-tool` and `openssl`, in that order (packages
    libsecret and openssl); `busctl` (systemd) is never listed, without it
    `wallet` is `unavailable`.
  - `keyringStorage` describes gnome-keyring's files in
    `$XDG_DATA_HOME/keyrings` (`~/.local/share/keyrings`): the directory must
    be a real one of ours; the default keyring's name comes from the file
    `default` (opened without following links, a regular file of ours, at
    most 256 bytes, one trailing LF stripped, name `[A-Za-z0-9_.-]{1,64}` not
    starting with `.` or `-`), or is `login` when there is no `default` file.
    Then `<name>.keyring` (no link, a regular file of ours) gets exactly one
    read of at most 32 bytes: it starts with `[keyring]` for `plain`, with
    `GnomeKeyring` plus its binary marker for `encrypted`, anything else is
    `unknown`. The rest of the file is never read. Anything odd is
    `unknown`. A Secret Service that is not gnome-keyring (KeePassXC,
    ksecretd) may be misdescribed by a stale gnome file; the UI warns on
    `unknown` too.
  - Tools, exact argv (`check_argv` and the extpass allow-list take these in
    app mode only; the attributes are always `application hearthwire item
    <ITEM>`, `<ITEM>` being `encrypted-chat-folder` or
    `encrypted-chat-folder.new`):
    - `secret-tool store --label=Hearthwire encrypted chat folder
      application hearthwire item <ITEM>` (the label is one argv element;
      stdin is a pipe);
    - `secret-tool lookup application hearthwire item <ITEM>` (stdout
      always into a pipe, or as the `-extpass` program, one `-extpass` per
      word, no word starting with a dash);
    - `secret-tool clear application hearthwire item <ITEM>`, after an
      overwrite store of a fresh random value;
    - `busctl --user --timeout=2 get-property org.freedesktop.secrets
      /org/freedesktop/secrets/aliases/default
      org.freedesktop.Secret.Collection Locked` (only `b true` and `b
      false` are accepted);
    - `busctl --user --timeout=2 call org.freedesktop.secrets
      /org/freedesktop/secrets org.freedesktop.Secret.Service SearchItems
      a{ss} 2 application hearthwire item <ITEM>` (object paths only, in
      both the unlocked and the locked group; `secret-tool search` is never
      used, it prints secrets);
    - `openssl rand -hex 32`.
    No secret is ever in an argument. Captured output is capped at 4096
    bytes, comes only from busctl, and is never logged or returned. The
    busctl calls time out after 2 s; store, lookup and clear after 120 s
    (the keyring's own prompt may wait on the user); the lookup of an
    auto-unlock after 10 s. The children run in their own process group and
    stop as in 011c/d.
  - Errors, existing codes only: `wallet-disabled` (no Secret Service or no
    default collection), `wallet-closed` (auto-unlock only: the default
    collection is locked and the keyring is not `plain`, or the lookup did
    not answer in 10 s), `not-set-up` (no slot, or SearchItems finds no
    item), `wallet-failed` (a query or lookup failed or timed out),
    `wallet-write-failed` (a store failed, or a slot file could not be
    swapped; 2.0 also: a second item was found), `wallet-mismatch` and `wallet-passwd-*` as in Plasma mode.
    `missing-tool` when `secret-tool`, or `openssl` for a set-up, is missing.
  - Auto-unlock never prompts. While `Locked` is not `false` nothing more
    runs and the reply is `wallet-closed`, except for a `plain` keyring whose
    item sits only in the default collection: gnome-keyring starts locked
    after every restart and unlocks a plain keyring silently on a lookup, so
    the folder still opens at app start with no prompt. A manual unlock may
    show the keyring's own password prompt (the lookup then waits up to 120
    s; cancelling it is `wallet-failed`).
  - `remove-key` deletes the slot files, then overwrites and clears both
    items. `destroy` deletes the files as before and then, only if this
    folder held a `secret-service.conf` slot, overwrites and clears both
    items (`wallet-failed` if that fails; the files are already gone).
    `--web-data purge`, and the Plasma widget's destroy and uninstall, run no
    `secret-tool`: the app's keyring item stays, useless without the slot.
  - The plain-keyring warning and its confirm are the UI's (`ChatStorage.keyringWarning`
    and `keyringNeedsConfirm`, from `keyring` and `keyringStorage`); the helper
    has no flag for them and no `keyringWarning` field.
- Chat in the app (task 013): the app runs the Chat tab in Qt WebEngine's
  own processes (`app/src/WebEngineEnv.h`, `QpaPolicy.h`); no helper is
  involved.
  - The Chromium sandbox is always on. Before `QtWebEngineQuick::initialize()`
    (which runs before `QGuiApplication`) the app unsets every variable whose
    name starts with `QTWEBENGINE` except exactly
    `QTWEBENGINE_ENABLE_LINUX_ACCESSIBILITY` (screen readers), and
    `SSLKEYLOGFILE`, `CHROME_DEVEL_SANDBOX`, `CHROME_SANDBOX_DEBUGGING`,
    `CHROME_LOG_FILE`, `GOOGLE_API_KEY`, `GOOGLE_DEFAULT_CLIENT_ID` and
    `GOOGLE_DEFAULT_CLIENT_SECRET`. If one remains, the app prints one fixed
    line and exits 2. Proxy variables stay. The app never sets a
    `QTWEBENGINE_*` variable or adds a Chromium switch.
  - The command line: `--webEngineArgs` and the Chromium switches that
    weaken the sandbox, the site isolation, what the renderer runs or where
    data goes (`--no-sandbox`, `--remote-debugging-*`, `--user-data-dir`,
    `--proxy-server`, `--ssl-key-log-file` and the like; one or two dashes,
    alone or with `=value`, any letter case) end with one fixed line and
    exit 2, before `QGuiApplication`. `-platform` and `-plugin` (Qt's own
    options) are refused the same way, and any other unknown option ends at
    the app's own parser with exit 2.
  - Qt's platform layer: `QT_QPA_PLATFORM` must be unset, empty, or exactly
    one of `wayland`, `wayland-egl`, `xcb`, `wayland;xcb`, `xcb;wayland`,
    `offscreen` (no `:options`), else the app exits 2 (vnc would serve the
    window over the network, eglfs and linuxfb draw where nobody sees it).
    `QT_QPA_GENERIC_PLUGINS` and the `QT_QPA_EVDEV_*`, `QT_QPA_TSLIB*` and
    `QT_QPA_FB_*` settings are dropped (the tuiotouch plugin would listen on
    UDP 3333). The same list serves `hearthwire-askpass`.
  - No default-profile data: every chat profile is an off-the-record
    profile or a profile inside the encrypted folder (applet id
    2147483648), so Qt WebEngine's usual folders
    `~/.local/share/QtWebEngine` and `~/.cache/QtWebEngine` are never
    created (checked in the Omarchy VM).
  - Sites, navigation, new windows, the owner check and the link prompt are
    the widget's rules (`ChatSites.js`, `ChatWebView.qml`, see Chat tab):
    the app builds from the same files (`app/tools/sync_plasmoid.py`).
  - The app's code starts only the helper. Qt WebEngine's own processes and
    the helper's dialogs (`hearthwire-askpass`) are not started by app code.
    The one other thing a user-confirmed link does is a Qt call that asks the
    desktop's portal to open the address (see Links below).

### The app's own interfaces (no helper involved)

These belong to the app itself (task 012 R3, `app/src/SingleInstance.h`,
`app/src/Notifier.h`); the helper has no part in them.

- Single instance, session bus: name
  `io.github.flybytechprog.hearthwire.hyprland`, object
  `/io/github/flybytechprog/hearthwire/hyprland`, interface
  `io.github.flybytechprog.hearthwire.hyprland.Window`, exported with
  scriptable slots only (no properties, no signals):
  - `Toggle(s activationToken)`, returns nothing: hide a shown, active
    window, else show it.
  - `Show(s tab, s activationToken)`, returns nothing: show the window;
    `tab` is `""` (keep the tab), `usage`, `chat` or `ollama` (chosen as the
    widget's shortcut does: a hidden tab falls back to the other, `ollama`
    needs the Chat tab and the Ollama entry). Any other tab:
    `org.freedesktop.DBus.Error.InvalidArgs` ("unknown tab"), nothing happens.
  - Token: used only when it is 1..255 characters of `[A-Za-z0-9_.:+/=-]`,
    otherwise taken as `""` (no error). The sending side applies the same rule.
  - A caller whose uid (bus `GetConnectionUnixUser`) is not the app's:
    `org.freedesktop.DBus.Error.AccessDenied` ("not allowed"), nothing happens.
  - The name is taken with do-not-queue and no replacement.
- Command line: `hearthwire-hyprland [--toggle | --tab usage|chat|ollama]`.
  When another copy owns the name, the new one calls `Toggle(token)` (with
  `--toggle`) or `Show(tab or "", token)` (token from its own
  `XDG_ACTIVATION_TOKEN`), waits at most 5 s and exits 0; if the name has no
  owner after all it becomes the first copy; any other error or no answer:
  "another copy is running but did not answer", exit 1. Every usage error
  ends with one fixed line and exit 2, before the bus is used: both options,
  a tab outside the three, an unknown option, an option without its value
  (`--tab` alone) or with one it does not take (`--toggle=x`), or an extra
  argument. `--help` and `--version` exit 0 and never use the bus. The first copy starts shown
  (on the `--tab` tab). The second copy reads no settings and starts no helper.
- Activation token (first copy): the token of a later launch is handed to Qt once, in
  `XDG_ACTIVATION_TOKEN` set just before the window is shown and removed right after, for
  exactly one activation; it is never logged or passed to the helper. The first copy's own
  startup token is Qt's (used on the first show where the compositor supports activation). It
  may stay readable in the app's own `/proc/<pid>/environ` after it is unset (the kernel keeps
  the start-up environment block; readable only by the same user), and on X11 or without
  xdg_activation it is never used at all; it is single use, and the helper never gets it.
- Notifications: `org.freedesktop.Notifications.Notify` (asynchronous),
  app_name `Hearthwire`, replaces_id 0, app_icon `hearthwire`, summary =
  title, body = text, no actions, expire_timeout -1, hints `transient` (b
  true), `urgency` (y: Low 0; Default, Normal, High 1; Critical 2) and
  `desktop-entry` `hearthwire-hyprland`. The body arrives escaped; it is
  un-escaped (`&lt;`, `&gt;`, then `&amp;`) and then every `<`, `>` and `&`
  is dropped, for every daemon, so none gets markup (not even one that
  re-parses escaped text). The title is sent as it is (plain text).
  `GetCapabilities` is never called (its answer could not change the
  stripped body).
- Desktop file: `hearthwire-hyprland.desktop`; its name is the app id (the
  Wayland app id from `setDesktopFileName`, `StartupWMClass` and the
  notifications' `desktop-entry`). No D-Bus activation, no actions.
- `hearthwire-askpass` (task 013 P2, `app/askpass/`): the passphrase window
  the helper's vault runs instead of kdialog. Task 015 adds a third mode,
  `--title TITLE --textinputbox LABEL`, the prompt library's text box (see
  Omarchy extras); the rest of this entry is about the two passphrase modes. Installed only at
  `/usr/lib/hearthwire-hyprland/hearthwire-askpass` (root, 0755).
  - Argv: exactly `--title TITLE --password PROMPT` or `--title TITLE
    --newpassword PROMPT`, in that order. TITLE and PROMPT are 1..200
    characters of valid UTF-8 without control, line-separator or bidi
    characters, shown as plain text. Anything else (`--title=T`, another
    order, a missing or extra word, a Qt option such as `-platform`) is a
    usage error; Qt itself is given `argc = 1`.
  - Answer: on OK the passphrase's UTF-8 bytes and one LF go to the stdout the
    program was started with (a write loop on a private close-on-exec copy
    of it; fd 1 is `/dev/null` from the start, so a library can't print in
    front of the answer), exit 0. Cancel, Escape, closing the window,
    SIGTERM, SIGINT, SIGHUP or the parent's death write nothing and exit 1.
    A usage error, no display, a refused platform or a failed write exit 2
    with one fixed line on stderr. The passphrase is 1..1024 bytes, never
    `\n`, `\r` or NUL (refused in the window, which stays open);
    `--newpassword` shows two fields that must match. The buffer is zeroed
    after the write (best effort).
  - Hardening: not dumpable (`PR_SET_DUMPABLE 0`, so the entries under `/proc/<pid>` (environ, mem, maps, fd, status) are
    root's and no other process of the user can ptrace it), no core dumps
    (`RLIMIT_CORE 0`), `PR_SET_PDEATHSIG`; `QT_QPA_PLATFORM` only unset or
    one of the app's allow-list (no vnc); the environment's QML import, Qt
    plugin, GTK and GIO module paths, the Qt generic input plugin and its
    settings, GLib and Wayland debug output and the shader and pipeline
    cache variables are dropped, and the QML and shader disk caches are off,
    so nothing is written; QML only from the binary's resources and trusted
    Qt folders; every Qt message is dropped (none is printed, so
    `QT_LOGGING_RULES` can't log keys); no D-Bus, network, settings or file
    writes of its own; built with `-z now` and `_FORTIFY_SOURCE=3`, QML
    debugger off.
  - Not covered (same-user residuals, see the privacy notes): the answer
    pipe's read end can be opened through `/proc/<reader pid>/fd/N`;
    `LD_PRELOAD` and the GL, EGL, Vulkan and GBM driver variables load code;
    an input method sees the keys; on xcb a `DISPLAY` naming another host
    sends the window over the network; `DISPLAY` or `WAYLAND_DISPLAY` can
    point at another server; a library's writes before `main()` reach the
    answer stream; a look-alike window. All need control of the user's own
    session.
- Links (task 013): a link the user confirmed goes to the desktop through
  `Qt.openUrlExternally`, called only in `LinkOut.js`, which the widget and
  the app use byte for byte (the app build refuses any other bytes, and
  `check_no_opener` allows exactly that file). Qt hands it to the desktop
  portal (`org.freedesktop.portal.OpenURI`), which starts the browser; the
  app starts no browser itself. The rules are the widget's (Chat tab above):
  `https:`, or `http:` after the once-per-site warning, at most 4096
  characters; only after the user's click or Open on the prompt.
  `chatHttpWarnedSites` is a key of the app's `settings.json` too (a JSON
  array of strings, at most 1000 entries, otherwise dropped whole) and is
  never in a settings backup.

### App settings file

Written only by the app (0700 folder, 0600 file, replaced atomically, at most
1 MiB; the reader refuses anything more open as `settings-unreadable`, so the
app's writer must create exactly those modes); the helper only reads it, for a backup
(`src/hearthwire/core/appconfig.py`):

- `$XDG_CONFIG_HOME` (when absolute, else `~/.config`)`/hearthwire-hyprland/settings.json`
- `{"format":"hearthwire-app-settings","version":1,"settings":{"<main.xml key>":<value>,...},"app":{"background":false,"agentsPanel":false,"tray":false,"omarchyBar":false,"agentsPanelProviders":{"claude":true},"keybind":"SUPER+CTRL+ALT+U"}}`
- Exactly `format`, `version` and `settings`, plus `app` (optional); any
  other top-level key, another `format`, a `version` other than the integer
  1, a non-object `settings` or `app`, or JSON that `strict_loads` refuses
  (duplicate keys, NaN, Infinity, nesting deeper than 4) is `bad-data`.
- `settings` holds the group General keys of `main.xml`
  (`appletconfig.CONFIG_ENTRIES`, kept equal by
  `tests/test_applet_config_sync.py`; `tests/test_app_config_sync.py` checks
  the reader against it). A missing key is its `main.xml` default; an
  unknown key is ignored; a value of the wrong JSON type (Bool: `true` or
  `false`; Int: an integer from -2147483648 to 2147483647, not a boolean;
  String: a string) is dropped and counted by the backup, as an unreadable
  rc value is. `app.*` is never read into a backup. The `app` keys are the
  booleans `background`, `agentsPanel`, `tray` and `omarchyBar`, the object
  `agentsPanelProviders` (`{"<catalog id>":bool}`) and the string `keybind`
  (the canonical key); unknown ids and wrong types are dropped by the app,
  and the format version stays 1.
- `app.tray` (task 016) means the system tray icon of the app. It counts only
  with `app.background` true and a running tray: the icon is shown when
  `tray`, `background`, the single-instance name is claimed and
  `org.kde.StatusNotifierWatcher` has an owner whose
  `IsStatusNotifierHostRegistered` is a real boolean `true`. Turning the
  background off writes `tray` false, and the app refuses `tray` true while the
  background is off; a file holding `tray` true with `background` false reads
  as `tray` false (the settings store enforces all three). The helper only carries the flag in a backup.
- App exit codes for signals (task 016): SIGTERM and SIGINT quit the app
  through the same path as the window's close-quit, with exit status 0 (the
  name is released). A second signal while the quit is still running kills it
  with the signal's default status (143 for SIGTERM). A signal the parent left
  ignored stays ignored; SIGHUP is not handled. The tray's Quit is the same
  quit path.

## Omarchy extras (task 015)

Opt-in extras for `hearthwire-hyprland` on Omarchy (Hyprland with the Lua
config). Each one changes only files Hearthwire owns, has a Remove, and is off
until the user turns it on in the app's Settings → Omarchy page. The helper
modules are `src/hearthwire/core/omarchysetup.py` (setup) and
`src/hearthwire/core/agentspanel.py` (records and the bar file). Nothing here
changes JSON v2, the snapshot, or any command's reply for the Plasma widget.

### Options

All of these use no network and no credentials, work in both front-end modes,
and stand alone like the other helper modes (a mix with a snapshot option or
another helper mode is an argparse usage error, exit 2).

| Option | Meaning |
| --- | --- |
| `--omarchy-setup status` | Reports what is installed. Takes no item and no `--key`. |
| `--omarchy-setup add --keybind --key KEY` | Installs the Hyprland key and window rules, or changes the key. `--key` is required here and allowed nowhere else. |
| `--omarchy-setup add --autostart` | Installs Start at login. |
| `--omarchy-setup add --bar` | Installs the bar module, or updates it when it is installed. |
| `--omarchy-setup remove --keybind\|--autostart\|--bar` | Removes that one item. |
| `--agents-panel clear [--keep-providers=LIST]` | Deletes Hearthwire's records in Omarchy's Agents panel folder, except the kept ones. `--keep-providers` needs `--agents-panel`; `LIST` is `none` or catalog ids (grammar below). Without it nothing is kept. |

`add` and `remove` take exactly one of `--keybind`, `--autostart` and `--bar`.
Any other combination is a usage error (exit 2, a message on stderr that never
holds the key's value). The key's own value is checked by the setup (`bad-key`),
not by argparse.

### Environment variables

Both are set by the app's process runner, in the child's environment only, and
only for the usage run the app's `RefreshGate` builds:
`-P [-s] -m hearthwire --json --providers=<ids>`. The app adds
`HEARTHWIRE_AGENTS_PANEL` only while its `agentsPanel` flag is on, and
`HEARTHWIRE_OMARCHY_BAR` only while its `omarchyBar` flag is on. Its exact
child allow-list also gains exactly two names for the setup commands:
`HYPRLAND_INSTANCE_SIGNATURE` (hyprctl finds the running Hyprland only
through it) and `OMARCHY_PATH`.

| Variable | Exact grammar |
| --- | --- |
| `HEARTHWIRE_AGENTS_PANEL` | `none`, or catalog ids joined by commas: `^(none\|ID(,ID)*)$` with ID one of `claude`, `codex`, `cursor`, `antigravity`, `copilot`, `devin`, `grok`, each at most once. It is the full list of providers switched on for the panel (the app never narrows it to the run). Any other value (empty, a duplicate, an unknown id, spaces, other case) is ignored. |
| `HEARTHWIRE_OMARCHY_BAR` | Exactly `1`. Anything else is ignored. |

The helper honours a variable only when all of these hold: the front end is
`app`; the value matches its grammar; and the run is the default snapshot
branch with `--providers`. Otherwise it is ignored without an error and
without a file. The files are written after the one JSON reply was printed
and flushed, so stdout, stderr and the exit status are byte-identical with
the variables set or not. Any failure while writing is swallowed. Both names
begin with `HEARTHWIRE_`, so no program the helper starts ever sees them.

### Agents-panel records

- Folder: `${XDG_STATE_HOME:-~/.local/state}/omarchy/agents/usage/` (the
  environment value is used only when it is absolute). Omarchy makes it; the
  helper never does. It is opened one folder at a time without following a
  link, and every folder from `$HOME` (or from the absolute
  `XDG_STATE_HOME`) down must be a real directory owned by the user and not
  writable by group or others. Otherwise nothing is written.
- File: `hearthwire-<id>.json`, 0600, at most 16 KiB. It is written
  atomically: a temporary `.hearthwire-<id>.json.<16 hex>.tmp` made with
  `O_CREAT|O_EXCL|O_NOFOLLOW`, fsync, rename over the old record, fsync of the
  folder (Omarchy's panel rejects a half-written file). The names never
  collide with Omarchy's own `<agent>.json`.
- Retention. Let P be the list in `HEARTHWIRE_AGENTS_PANEL`, R the run's
  `--providers` ids and S the provider ids in the snapshot:
  - **P ∩ R ∩ S**: the record is written;
  - **catalog ids not in P** (switched off for the panel) and **P ∩ R − S**
    (asked for in this run, no data): our record is deleted;
  - **P − R**: left as it is, so a refresh of a subset never removes the
    other providers' records.
  Omarchy's own `<agent>.json` and any foreign `hearthwire-*` name are never
  touched. A provider whose record can't be built or written loses its old
  record, and never stops the others.
- Only tracked and installed providers are ever in the snapshot, so only they
  can get a record. No second fetch is made.
- `--agents-panel clear` deletes `hearthwire-<id>.json` for every catalog id
  not in `--keep-providers`, plus our temporaries
  (`.hearthwire-<id>.json.<16 hex>.tmp`). Reply `{"ok":true,"removed":N}`
  (N counts records only; a missing folder is `removed:0`), or
  `{"ok":false,"error":"unsafe-file"}` for a folder that fails the checks,
  or `os-error`.
- Fields, built one by one (never a copy of the provider's dict):

| Key | Value |
| --- | --- |
| `schemaVersion` | `1` |
| `id` | `hearthwire-<id>` |
| `name` | `<display name> (Hearthwire)` |
| `updatedAt` | write time, `YYYY-MM-DDTHH:MM:SSZ` (UTC) |
| `ready` | true only for status `ok` |
| `tierLabel` | the plan as a fixed tier: `Free`, `Go`, `Plus`, `Pro`, `Individual`, `Max`, `Ultra`, `Team`, `Business`, `Enterprise`, `Edu` or `SuperGrok` (case and spaces ignored, `_` counts as a space, and a trailing 1-3 digit `Nx` suffix such as `5x` or `20x` is dropped; the aliases `hobby` is `Free`, `prolite`, `pro+` and `Individual Pro` are `Pro`, `Teams` is `Team` and `SuperGrok Heavy` is `SuperGrok`); any other plan name is `Other`, no plan is `""` |
| `limits` | at most 16 entries, each exactly `{"label":S,"percent":F,"resetsAt":S}`. `percent` is the used fraction 0.0 to 1.0 (`used_percent / 100`, clamped, 4 decimals); `label` is the window caption, or `Limit`; a caption `<Name> · <N>h` or `<Name> · <N>d` (Claude's and Codex's `Session · 5h`, `Weekly · 7d`) is written `<Name> (<N>-hour)` / `<Name> (<N>-day)`, the form Omarchy's panel reads as Session and Weekly (task 030); `resetsAt` is `YYYY-MM-DDTHH:MM:SSZ` (UTC) or `""`. |
| `limitsStale` | true when the status is `ok` and the reading (`last_updated`) is more than 20 minutes old at write time (Claude's 15-minute read pace plus a margin), else `false` |
| `limitsFetchedAt` | the reading's `last_updated` as integer epoch milliseconds, `0` when unknown |
| `retryAdvised` | always `false` (task 030: `true` makes Omarchy start its update script for our id every 30 s, and that script has no collector for it; the app's own refresh retries) |
| `usageStatusText` | fixed text: `""` for ok; `Waiting for auth` for unauthenticated; `Sign-in expired` for an authentication failure; otherwise `<Name> limits unavailable` |
| `authHelpText` | "Sign in with the provider CLI, then Hearthwire shows its limits here." for unauthenticated or an authentication failure; "These numbers may be out of date: Hearthwire hasn't refreshed them recently." when `limitsStale` (Omarchy shows its "not current" mark only with a non-empty help text and uses it as the hover text); otherwise `""` |
| `hasLocalStats`, `hasPromptStats` | always `false` (a missing key reads as true in Omarchy's panel) |

  Omarchy's stats keys are left out on purpose (the panel defaults them).
  `name`, `tierLabel` and every `label` must match
  `^[A-Za-z0-9 %:.,()/+-]{1,64}$` (`tierLabel` may be empty); otherwise the
  catalog display name, `""` and `Limit` are used. A record never holds
  `error_message`, a token, an account or e-mail address, a raw response or
  a billing amount.

### Bar file

- Path: `${XDG_STATE_HOME:-~/.local/state}/hearthwire/bar/usage.json`. The
  folders are made 0700 (an existing `bar` folder is set to 0700) without
  following a link; each must be the user's and have no group or other bits.
  File 0600, atomic as above (temporary `.usage.json.<16 hex>.tmp`), at most
  4 KiB (tooltip lines are dropped from the end until it fits).
- Content, exactly these keys:
  `{"format":"hearthwire-bar","version":1,"updatedAt":"<UTC YYYY-MM-DDTHH:MM:SSZ>","text":S,"tooltip":S,"class":C}`.
  - `text`: the highest whole used percent over every limit of every
    provider in the snapshot (0 to 100, half up) as `NN%`, or `""` with no
    data. The bar is not tied to the panel switches.
  - `class`: `critical` from 85, `warn` from 60, otherwise `normal`; `none`
    with no data.
  - `tooltip`: one line per provider, `<Name>: <label> NN%, <label> NN%`
    (at most 8 labels) or `<Name>: <fixed status text>`; `Hearthwire: no
    usage yet` with no provider.
- Charset rule (the markup quirk, see privacy.md): every string is checked
  against `^[A-Za-z0-9 %:.,()/+\n-]*$` before it is written. A name outside it
  becomes the catalog id, a label becomes `limit`. No `<`, `>`, `&`, quote or
  backslash ever reaches the file.
- Removed by `--omarchy-setup remove --bar` (with its temporaries and the
  `bar` folder when empty).

### The key

- Canonical form, the only accepted form (no normalization):
  `^(SUPER\+)?(CTRL\+)?(ALT\+)?(SHIFT\+)?([A-Z]|[0-9]|F[1-9]|F1[0-2])$`, at
  most 24 characters, at least one of SUPER, CTRL and ALT. Refused as
  `bad-key`: lower case, another order, repeated modifiers, `SHIFT+U` alone,
  `F13`, any other character, and `CTRL+ALT+F1` to `F12` (the console switch,
  also with SUPER or SHIFT held). The vectors are in
  `tests/fixtures/omarchy_keys.json`, used by the helper's tests and the
  app's ctest, so both validate the same.
- Default: `SUPER+CTRL+ALT+U`.
- The Lua text is built from fixed token tables, joined as
  `SUPER + CTRL + ALT + U`; no input byte is copied into a file.
- Conflicts. Before writing, a key is `key-taken` when any of these matches:
  - a bind in `hyprctl binds -j` with the same modifier mask (SHIFT 1, CTRL 4,
    ALT 8, SUPER 64) and the same key name (any case);
  - a line of `omarchy-menu-keybindings --print` (it also lists the Lua
    binds that `hyprctl` shows with an empty key), read as
    `MOD + … + KEY`, then a tab or two spaces, then the description. If the
    tool is missing, fails, times out or prints non-UTF-8, it is ignored;
  - SUPER with any digit (Omarchy's workspace keys);
  - an entry of a fixed reserved table (empty on Omarchy 4.5).

  The default key is exempt from the refusal: it installs and the clash is
  reported. `status.keyConflict` is true when another bind has the installed
  key, false when none does, null when there is no key of ours or hyprctl
  can't tell. A key the user chose that clashes is refused with `key-taken`
  before anything is written.

### Reply

`status`, and every successful `add` and `remove`, reply with one object:

```json
{"ok":true,"omarchy":true,"hyprland":"lua","keybind":true,"key":"SUPER+CTRL+ALT+U","keyConflict":false,"autostart":false,"bar":false,"barOutdated":false,"barOrphan":false,"collectors":["claude","codex"]}
```

- `omarchy`: `$OMARCHY_PATH` (when absolute, else `/usr/share/omarchy`) is a
  real directory (not a link) owned by root or the user and not writable by
  group or others.
- `hyprland`: `lua` when `~/.config/hypr/hyprland.lua` exists, `conf` when
  only `hyprland.conf` does, else `none` (`$XDG_CONFIG_HOME` is used when
  absolute). `conf` and `none` make `add --keybind` reply `not-omarchy`.
- `keybind` and `key`: the key is installed only when the state file names
  it, our unedited module is there and the block is in `hyprland.lua` once.
  `key` is `null` otherwise.
- `bar`: `true` when our plugin files are there as recorded, `false` when
  nothing of ours is, `null` when it can't tell (edited, partial, a cleanup
  left to do, unreadable). `barOutdated`: the installed files differ from
  the packaged ones (the Update button is `add --bar` again). `barOrphan`:
  Omarchy's `shell.json` names `hearthwire.usage` while our plugin folder has
  no manifest.
- `collectors`: our catalog ids, in catalog order, for which Omarchy has its
  own usage collector. Map: claude, codex, cursor, copilot, devin and grok to
  the same name, antigravity to `agy`. Present means `omarchy-agent-usage-<name>`
  is on `PATH`, or is a regular executable in `<OMARCHY_PATH>/bin` (`os.stat`
  only: never opened and never run). On Omarchy 4.5 all seven were present; the app's panel switch for a provider starts off where its id is in `collectors`, on elsewhere.
- An error is `{"ok":false,"error":CODE}` with exit status 0, except
  `interrupted`.

| Code | When |
| --- | --- |
| `not-omarchy` | Not Omarchy (the folder check above fails), `hyprland` is not `lua` for a keybind, or `~/.config/omarchy/plugins` is missing for the bar (we never make it). |
| `unsafe-file` | A link, a file or folder of someone else, a folder others may write, a `hyprland.lua` over 1 MiB, a block or marker line the user edited or duplicated, a file of ours the user edited, an unknown file in our plugin folder, a packaged plugin file that is not root's. Nothing is changed. |
| `bad-key` | The key is not in the canonical form. |
| `key-taken` | See Conflicts. |
| `config-error-restored` | After a change `hyprctl configerrors` printed a line it did not print before; the old bytes are back. |
| `missing-tool` | `hyprctl`, or for the bar `omarchy`, `omarchy-plugin-catalog`, `omarchy-shell`, or the packaged plugin folder, is not found. |
| `os-error` | Anything else (a tool failed or timed out, the plugin never showed in Omarchy's catalog, a write failed, the lock wasn't free in time). |
| `interrupted` | SIGTERM, SIGHUP or SIGINT arrived. The unfinished step is undone first. Exit status 143. |

### Setup files

`<config>` is `$XDG_CONFIG_HOME` when absolute, else `~/.config`; `<state>`
likewise with `XDG_STATE_HOME` and `~/.local/state`. Every file is opened
below a descriptor of its folder without following links; every file of ours
is 0600 and every folder we make 0700.

| Item | File | Notes |
| --- | --- | --- |
| Keybind | `<config>/hypr/hearthwire.lua` | Ours (below). Made with `O_EXCL`; replaced atomically on a key change. |
| Keybind | `<config>/hypr/hyprland.lua` | The user's. We append one block and cut it again: `\n-- >>> hearthwire (remove: hearthwire --omarchy-setup remove --keybind) >>>\nrequire("hypr.hearthwire")\n-- <<< hearthwire <<<\n`. The file's mode is kept. |
| Keybind | `<config>/hypr/<name>.hearthwire-backup-<UTC YYYYmmddTHHMMSSZ>[.n]` | A copy made before any change of `hyprland.lua` or of our module (and of our module when the user edited it, before Remove deletes it). Our newest 3 of each name stay. |
| Autostart | `<config>/autostart/hearthwire-hyprland.desktop` | Fixed bytes: `[Desktop Entry]`, `Type=Application`, `Name=Hearthwire`, `Exec=/usr/bin/hearthwire-hyprland --background`, `Icon=hearthwire`, `X-Hearthwire-Managed=true`. |
| Bar | `<config>/omarchy/plugins/hearthwire-usage/` | Folder 0700 with `manifest.json`, `BarWidget.qml`, `BarLogic.js`, copied from `/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/`. |
| Bar | `<state>/hearthwire/bar/usage.json` | The bar file above. |
| State | `<state>/hearthwire/omarchy-setup.json` | What we installed (below). |
| State | `<state>/hearthwire/omarchy-setup.lock` | Empty; its `flock` serializes setup runs. |

Our module, byte for byte (`K` is the joined key, for example
`SUPER + CTRL + ALT + U`):

```
-- Managed by Hearthwire; `hearthwire --omarchy-setup remove --keybind` deletes it.
hl.bind("K", hl.dsp.exec_cmd("/usr/bin/hearthwire-hyprland --toggle"), { description = "Hearthwire" })
hl.window_rule({ name = "hearthwire-hyprland", match = { class = "hearthwire-hyprland" }, float = true, center = true })
hl.window_rule({ name = "hearthwire-askpass", match = { class = "hearthwire-askpass" }, float = true, center = true })
```

How each item behaves:

- **Keybind, add.** Checks (a regular, unlinked `hyprland.lua` of the user's
  up to 1 MiB, our folder, no block or marker already there, the key), reads
  the conflicts, takes the `configerrors` baseline (a multiset of the stripped
  non-empty lines), reads whether Hyprland auto-reloads (`getoption`, before
  any write), backs up `hyprland.lua`, writes our module, appends the block
  through a temporary file and a rename, then reads `configerrors` three
  times, one second apart. Any line not in the baseline puts the old bytes
  back, removes our module, and replies `config-error-restored`. Then
  `hyprctl binds -j` must show a bind described `Hearthwire` with the new
  modifier mask and key (key name in any case); see "Loaded check" below. The
  state file is written last; if that fails, the add is undone and the reply
  is `os-error`.
- **Reloads (task 015 F1).** A write of `hyprland.lua` or of our module makes
  Hyprland reload by itself. `hyprctl reload` is sent (once after a change,
  once after an undo or a remove) only when `hyprctl getoption
  misc:disable_autoreload -j` says auto-reload is off: `{"option":
  "misc:disable_autoreload", "bool": true, ...}` (Hyprland 0.56) or `"int": 1`
  (older). Stock Omarchy replies `"bool": false`. It is read once per change,
  before the first write, while Hyprland is idle (final review L1). An
  unreadable reply (a failure, `no such option`, another shape) counts as
  off, so the `configerrors` check never looks at a config that was not
  loaded. Two
  triggers of ours (a write of either file, a reload) are always at least 1 s
  apart: Hyprland 0.56.2 can deadlock on two reloads in quick succession while
  a config error is shown. (`hyprctl reload` exits 0 and prints `ok` even for
  a broken module, so its result is not used.) The 1 s gap spaces the writes
  within one helper run only: two runs back to back are not spaced, but in
  practice each run spends more than 1 s on its checks before its first
  write.
- **Loaded check (task 015 final review M1).** With auto-reload on, no reload
  of ours follows a write, so `configerrors` alone could pass on a module
  Hyprland never loaded. After the `configerrors` looks, `hyprctl binds -j`
  must show our bind (description `Hearthwire`) at the new key and none at
  the old key (a change). If not, one `hyprctl reload` of ours (spaced like
  every trigger; auto-reload then counts as off for the rest of the change,
  so the undo reloads too), the three `configerrors` looks again (a new line
  is `config-error-restored`), and `binds -j` again. Still not shown: the add
  or change is undone and the reply is `os-error`. A remove checks the same
  way that no bind of ours is left at the removed key (any key when the
  module was edited); if one is still shown after our reload, the files stay
  removed and the state entry cleared (the next reload of any kind drops the
  bind), and the reply is `os-error`. A failing `binds -j` here is `os-error`
  for an add or change (undone); for a remove it means there is no Hyprland
  to ask (no session), and the remove replies ok as before.
- **Undo bound (final review L2).** A keybind undo is at most three spaced
  writes and one reload: 3 x 1 s of gaps, then `hyprctl reload` with a 1 s
  limit (never cut short by the stop signal that started the undo), plus
  0.3 s to stop a hung `hyprctl`: about 4.3 s. Every call and wait of the
  check before it ends at once on a stop signal (our own reload looks for
  the stop before its 1 s gap, final review N1), so from SIGTERM to exit is
  at most about 5.3 s (a stop right after the first write still waits the
  1 s gap before the second one), inside the app's 6 s grace. A `hyprctl
  reload` cut at 1 s may leave Hyprland on the rejected config until its next
  reload; the files are already back.
- **Keybind, change** (the item is installed with another key): the block
  stays, our module is backed up and replaced atomically; the same
  `configerrors` check; any problem puts the old module back. The same key is
  a no-op. A module that is not the one the state file records is
  `unsafe-file`. A kill between our writes and the state file leaves our exact
  module and block; the next add adopts them when they match byte for byte.
- **Keybind, remove.** The block must occur exactly once (a marker line
  without the whole block, or a second block, is `unsafe-file`). It backs up
  `hyprland.lua`, cuts the block, deletes our module (first copying it to a
  backup when the user edited it; a `hearthwire.lua` that is neither ours nor
  starts with our header line stays and is `unsafe-file`) 1 s after the
  block, reloads when auto-reload is off, clears the state entry, then runs
  the loaded check (no bind of ours left). A stop signal during that check
  replies `interrupted`, but the remove stays done and recorded. Add then
  Remove leaves `hyprland.lua` byte-identical, also without a final newline.
- **Autostart.** Add writes the file (the autostart folder is made when
  missing). Remove deletes it only when its hash is the one the state file
  recorded, else `unsafe-file`. Needs neither Omarchy nor hyprctl.
- **Bar, add (new).** The packaged files must be a real folder and regular
  files owned by root or the user that nobody else can write, each at most
  64 KiB, with manifest `id` `hearthwire.usage`. The three tools `omarchy`,
  `omarchy-plugin-catalog` and `omarchy-shell` must all be on `PATH`. Then:
  copy the files (`BarWidget.qml`, `BarLogic.js`, `manifest.json` last, each
  atomically); poll the catalog (`omarchy-plugin-catalog`, no arguments) for
  the id for up to 10 s, then run `omarchy-shell shell rescanPlugins` once and
  poll for up to 10 s more; run `omarchy plugin enable hearthwire.usage`
  (tried again for up to 10 s while the shell catches up); write the state
  entry. Any failure, or a stop signal, undoes it: `omarchy plugin disable`
  first when an enable was tried, then the files, then the folder. If that
  disable fails, every file is kept (the id may be in `shell.json`) and a
  cleanup entry is recorded.
- **Bar, add (installed) = update.** The files are replaced in place; no
  catalog, no disable and no enable. A folder holding exactly the packaged
  files but no state entry is adopted. A cleanup entry is not "installed": the
  full path runs again.
- **Bar, remove.** The files must be the packaged ones or the ones the state
  file records, else `unsafe-file` and nothing runs. Then
  `omarchy plugin disable hearthwire.usage` FIRST (a failure leaves every
  file in place), the cleanup entry is recorded, the files and the folder go
  (`manifest.json` first), then the bar file and its folder, then the state
  entry is cleared. Deleting the folder before the disable would leave an
  orphan id in `shell.json` that `omarchy plugin disable` can't remove.
  With nothing installed no tool runs and only the bar file is removed.
- **shell.json is never written by the helper.** Only Omarchy's own
  `omarchy plugin enable` and `disable` change it, and Omarchy's disable puts
  the file back as it was. The helper only reads it, for `barOrphan`.

### State file

`<state>/hearthwire/omarchy-setup.json`, 0600, written atomically, at most
16 KiB, depth at most 4, read with the same checks. It holds what we
installed, so Remove compares against those hashes and a package upgrade that
changes our template never blocks it. Anything that is not exactly this shape
reads as "nothing installed".

```json
{"format":"hearthwire-omarchy-setup","version":1,
 "keybind":{"key":"SUPER+CTRL+ALT+U","sha256":"<64 hex>"},
 "autostart":{"sha256":"<64 hex>"},
 "bar":{"pluginId":"hearthwire.usage","files":{"manifest.json":"<64 hex>","BarWidget.qml":"<64 hex>","BarLogic.js":"<64 hex>"}}}
```

Each of the three entries is `null` when not installed. `bar` has a second
exact shape, the cleanup entry, for files we wrote that may still be on disk
after a failed step:

```json
{"pluginId":"hearthwire.usage","files":{"BarLogic.js":"<64 hex>"},"enabled":false,"pending":"cleanup"}
```

`files` holds the hashes of some of the three names; `enabled` is `false`
(disabled, the files are left to delete) or `null` (can't tell; the undo's
disable failed); `pending` is exactly `"cleanup"`. It is written after a
successful disable in Remove, before any delete (it becomes `null` when every
delete worked), and when an Add's undo could not disable. While it is there
`status` says `bar:null`, `barOutdated:false`. Add then installs again (files,
catalog, enable, a normal entry); Remove disables (harmless when it isn't
enabled), deletes, and clears it. Because it keeps the hashes, those bytes stay
known as ours after a package upgrade.

### Programs the helper starts for setup

From an absolute path found with `shutil.which` on `PATH` only; never from
below `$OMARCHY_PATH` (a test plants one there and checks it never runs). Each
runs with an argv list of fixed words from a per-tool allow-list, no shell,
stdin and stderr on `/dev/null`, its own process group, no `HEARTHWIRE_*`
variable, and output that is capped and never echoed. The `omarchy` tools
also get exactly the resolved `OMARCHY_PATH` added.

| Program | Argv | Timeout | Output cap |
| --- | --- | --- | --- |
| `hyprctl` | `binds -j`, `reload`, `configerrors`, `getoption misc:disable_autoreload -j` | 5 s | 1 MiB for `binds -j`, else 64 KiB |
| `omarchy-menu-keybindings` | `--print` | 15 s | 256 KiB |
| `omarchy` | `plugin enable hearthwire.usage`, `plugin disable hearthwire.usage` | 15 s (4 s in an undo) | 64 KiB |
| `omarchy-plugin-catalog` | no arguments | 15 s | 1 MiB |
| `omarchy-shell` | `shell rescanPlugins` | 15 s | 64 KiB |

A child that overruns its time or cap, or exits non-zero, is `os-error`.

### Time bounds

Every `--omarchy-setup` run has **one deadline**, counted from its start
(task 015 round 3). The setup lock wait (at most 20 s), every tool call
(the smaller of its own timeout in the table above and what is left) and
every wait (the `configerrors` looks, the bar add's catalog polls) share
it, and so does the status the run replies with after a change. Only an
undo keeps its own short limits after the deadline: the keybind undo's
`hyprctl reload` (1 s) and the bar undo's `omarchy plugin disable` (4 s).

- **Deadline passes before a change**: `os-error`, nothing changed. A keybind
  add, change or remove also starts writing only with at least 8 s left (our
  writes, the three looks and the `binds -j` look take about 5 s with tools
  that answer at once); less is `os-error` with nothing changed.
- **Deadline passes in the middle of a change**: the same undo as on a stop
  signal (keybind: old bytes back, the undo's own reload; bar add: disable if
  an enable was tried, our files and new folder out) and the reply is
  `os-error` (no new code). A keybind remove has nothing to undo: its check
  cut short counts as "no Hyprland to ask", the files stay removed and the
  reply is the status, as for a `hyprctl` that does not answer.
- **Deadline passes in the status after a change** (or in `status` itself):
  the reply keeps its shape. Only `keyConflict` comes from tools (`binds -j`
  and the menu); when the deadline has passed by the end of those calls (the
  menu may not have answered), it is `null` (can't tell). Every other field is
  read from files.
- `--agents-panel clear` runs no tool and waits for nothing: no deadline.

Worst cases (deadline, plus at most one 1 s write gap already started or
0.3 s to stop a cut call, plus the undo; plus the helper's start-up, well
under 1 s) against the app's limits (`OmarchySetup.js` `timeoutMs`, unchanged):

| Call | Deadline | Worst case | App limit |
| --- | --- | --- | --- |
| keybind add or change | 53 s | 53 + 1 gap + undo 4.3 (3 x 1 s gaps, 1 s reload, 0.3 s stop) = about 58.3 s | 65 s |
| keybind remove | 53 s | 53 + 1 gap + 0.3 stop = about 54.3 s (no undo) | 65 s |
| autostart add or remove | 53 s | 53 (lock wait) + file work | 65 s |
| `add --bar` | 64 s | 64 + 0.3 stop + undo 4.3 (4 s disable, 0.3 s stop) = about 68.6 s | 75 s |
| `remove --bar` | 54 s | 54 + 0.3 stop + file work = about 54.3 s | 60 s |
| `status` | 14 s | 14 + 0.3 stop = about 14.3 s | 20 s |
| `--agents-panel clear` | none | file work only | 20 s |

Each stays at least about 5.7 s under the app's limit, so the helper always
replies itself (the app's SIGTERM at its limit is no longer part of any
normal path; it stays the backstop, with the 6 s grace and the stop-signal
undo above). The slowest case per call is what fills the deadline: for a
keybind add with every tool slow but answering inside its limit (lock 20 +
`binds -j` 5 + menu 15 + baseline 5 + `getoption` 5 = 50 s) less than 8 s is
left, so it ends `os-error` with nothing changed; with the lock free, the
deadline ends the check and the change is undone. A successful bar add or
remove with an installed keybind and a slow menu replies with `keyConflict`
`null`.

- Bar add/remove details: the add's catalog polls and enable retries
  (`BAR_WAIT`, 10 s each) end at the deadline too. A stop signal ends every
  wait of the add at once and its undo takes at most about 4.6 s; the app
  gives setup calls a SIGTERM grace of at least 6 s before SIGKILL. What a
  SIGKILL leaves (the exact files, perhaps enabled, no state entry) is
  adopted by the next add and cleaned by Remove. A failed `remove --bar`
  makes the app re-read the status, and its `omarchyBar` flag is set from it.
  Remove disables first (a bar file that can't be deleted is `os-error`).

### hearthwire-askpass text box

`hearthwire-askpass --title TITLE --textinputbox LABEL` is the app's text box
for the prompt library (`--prompts add|replace`, app mode), in that order and
with the same TITLE and LABEL rules as the passphrase modes; `kdialog`'s
optional initial text is not accepted. It shows an empty multi-line
plain-text area with OK and Cancel; OK is off while the text is blank. Return
is a new line; OK or Ctrl+Return sends. `\r\n` becomes `\n`; the text must be
1 to 32000 code points with no NUL and no control character except LF and TAB
(refused in the window, which stays open). Paste in and copy out work (it
holds a prompt, not a secret). OK writes the UTF-8 bytes and one LF to the
answer channel and exits 0; cancel, Escape, closing the window or a signal
write nothing and exit 1; errors exit 2. All the passphrase modes' hardening
is the same.

The helper's `--prompts add|replace` in app mode runs it at exactly
`/usr/lib/hearthwire-hyprland/hearthwire-askpass`, only while
`frontend.askpass_path()` trusts it (same checks as for the vault); otherwise
the reply is `missing-tool`. kdialog is never used in app mode and the askpass
never runs in Plasma mode. The helper keeps its own rule for the answer: NUL
and invalid UTF-8 are refused (`not-text`), one trailing LF is dropped, a
blank answer is `cancelled`, and the caps are 32000 characters for a prompt and
8000 for a persona (`too-long`); the window itself allows 32000 for both.

## Upgrading from Hearthside

`hearthwire --migrate status|run|applets|rollback` is the one-time move from
the former name (`src/hearthwire/core/legacy.py`, the only Python file with the
old names apart from `LEGACY_FOLDER` in `walletkey.py`). Only
`scripts/install.sh` runs it; the widget never does. It uses no network and no
provider credentials, and stands alone like the other helper modes (argparse
exits 2 otherwise). Every reply is one JSON object on stdout with exit 0, and
holds only category names and fixed codes, never a path, count, name or key.

Categories, always in this order: `data`, `config`, `notifyrc`, `cache`,
`wallet-entry`, `applets`.

| Category | What happens |
| --- | --- |
| `data` | `$XDG_DATA_HOME/hearthside` becomes `.../hearthwire` by one rename; never merged, and an empty target is removed first |
| `config` | `$XDG_CONFIG_HOME/hearthside` likewise |
| `notifyrc` | `$XDG_CONFIG_HOME/hearthside.notifyrc` becomes `hearthwire.notifyrc`; an existing new file is kept and the old one dropped |
| `cache` | `$XDG_CACHE_HOME/hearthside/antigravity-auth.json` and its temporaries are deleted, not moved; the folder goes only if that leaves it empty |
| `wallet-entry` | Only when the moved folder has a wallet slot (`vault-keys/wallet.conf`, a regular file of yours); see the wallet rule below |
| `applets` | With plasmashell stopped, exact `plugin=io.github.flybytechprog.hearthside` lines directly under `[Containments][N][Applets][M]` get the new id; every other byte stays |

| Command | Does | Success reply |
| --- | --- | --- |
| `--migrate status` | Read only. `pending` is what still has to move, `present` what already uses the new name (`data`, `config`, `notifyrc`, `wallet-entry`, `applets`). With work pending it also refuses a mounted vault, a held lock and data under both names; with nothing pending, or only `wallet-entry`, a mounted vault is fine | `{"ok":true,"pending":[...],"present":[...]}` |
| `--migrate run` | Moves the first five categories. `migrated` is what this call moved, `pending` what is still left afterwards (including `applets`, which is its own step). With none of the five pending it returns at once and takes no lock. plasmashell may keep running when only `wallet-entry` is left | `{"ok":true,"migrated":[...],"pending":[...]}` |
| `--migrate applets` | Checks everything first under the locks, so a refusal changes nothing. Writes `<appletsrc>.hearthside-backup` (mode `0600`, once; an existing one is kept), then replaces appletsrc atomically, keeping its mode, after checking again that plasmashell is stopped and the file is unchanged | `{"ok":true,"migrated":[...],"pending":[...]}` |
| `--migrate rollback` | The inverse of `run` and `applets`, except that the token cache is not restored. `pending` can only be `["wallet-entry"]` or empty; a later rollback finishes it | `{"ok":true,"restored":[...],"pending":[...]}` |

A failure is `{"ok":false,"error":CODE}`, with `"category":NAME` added when one
category's step failed. The checks that come before the steps (the mounted
vault and the locks, and plasmashell for `run` and `rollback`) have no
category; a planted link or another user's entry among the moved folder's fixed
children (`vault`, `usage-history`, `vault-keys` and its `wallet.conf`,
`.old`, `.new`) is `data` or `wallet-entry` and refuses before anything changes; `plasma-running` from the appletsrc step itself has
`"category":"applets"`.

| Code | Meaning |
| --- | --- |
| `not-locked` | A vault is mounted under either name |
| `busy` | The vault lock of either name is held (5 second wait) |
| `symlink`, `not-directory`, `not-owned` | Something in the way is a symlink, the wrong kind of file, or not yours; nothing is followed |
| `conflict` | `data` or `config` holds files under both names, or a rename target appeared |
| `plasma-running` | A plasmashell process of this user exists (`/proc/<pid>/comm`) |
| `invalid` | appletsrc is over 16 MiB, not a regular file, not UTF-8, holds NUL, has a malformed group header, or names either id in an inexact `plugin` line of an applet group |
| `os-error` | Anything else, including no usable runtime directory or an appletsrc that changed during the rewrite |

Every step is idempotent, so a run that stopped half-way is finished by the
next. The old and then the new vault lock are held. Names are opened one
component at a time without following links and must be yours; renames use
directory descriptors and `renameat2(RENAME_NOREPLACE)` where available; nothing
is deleted recursively.

Wallet rule (`walletkey.LEGACY_FOLDER`, `Hearthside`, migration only):
`kwallet-query` may read or write `encrypted-chat-folder` there, and `qdbus6`
may call `keyDoesNotExist` or `removeEntry` for `encrypted-chat-folder` and
`encrypted-chat-folder.new`. It is never an `-extpass` value, and the folder
itself is never removed (`removeFolder` is not an allowed method). In `run`, an
entry in the new folder that already opens the slot is kept; otherwise the old
entry is copied with `kwallet-query -r` into a pipe and `-w` from it. The copy
is proven by a real mount with the wallet slot, then unmounted, and only then
are the old entry and any old staging entry removed. If the proof fails the
copy is removed and `wallet-entry` stays pending. Without an enabled wallet,
its tools, gocryptfs or fusermount3 the step also stays pending. A staging
entry with no real old entry proves nothing: it stays and is not reported. In
`rollback`, the new entry is copied into the old folder and removed only after
`cmp -s` on two pipes (this process never reads them) found both entries equal;
without that proof both stay and `wallet-entry` is pending.

The installer checks `status` before changing anything, needs
`--restart-plasma` or a yes in a terminal, stops plasmashell (an exit trap
starts it again), runs `run` then `applets`, and removes the old package,
widget, icons and events file. When only `wallet-entry` is pending it does not
stop Plasma or ask: it tries `run`, carries on with the install either way, and
while the entry stays pending prints "KDE Wallet wasn't available; run the
installer again later to finish moving its entry". A later complete install
that finds nothing pending and `applets` in `present` deletes the appletsrc backup (an owned
regular file only, never through a symlink). `--rollback-hearthwire` runs
`rollback` and uninstalls this release.
