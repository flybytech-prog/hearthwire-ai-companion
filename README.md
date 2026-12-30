<div align="center">

<img src="assets/hearthwire.svg" alt="Hearthwire icon: a heart-shaped fireplace with a lit flame" width="96">

# Hearthwire — your AI companion

**Chat with AI, privately, right from your KDE Plasma panel or your Hyprland/Omarchy desktop — and keep an eye on your AI subscriptions.**

[![Tests](https://github.com/flybytech-prog/hearthwire-ai-companion/actions/workflows/tests.yml/badge.svg?branch=main)](https://github.com/flybytech-prog/hearthwire-ai-companion/actions/workflows/tests.yml)
[![KDE Plasma 6](https://img.shields.io/badge/KDE%20Plasma-6-1d99f3?logo=kde&logoColor=white)](https://kde.org/plasma-desktop/)
[![Python 3.11+](https://img.shields.io/badge/python-3.11%2B-3776ab?logo=python&logoColor=white)](https://www.python.org/)
![stdlib only](https://img.shields.io/badge/deps-stdlib%20only-44cc11)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

</div>

Hearthwire sits in your Plasma panel as a small heart-shaped fireplace. Click
it and a popup opens with two tabs:

- **Chat** — use Claude, ChatGPT, Grok, Gemini, GitHub Copilot, Microsoft
  Copilot, a local web UI, or a built-in chat with your own **Ollama** models,
  without opening a browser. Private by default: nothing is saved to disk.
- **Usage** — how much of each AI coding plan you have left (Claude Code,
  Codex, Cursor, Antigravity, GitHub Copilot, Devin, Grok), with reset times.

Security comes first: sign-ins live in memory unless you choose an
**encrypted, passphrase-protected** folder, and the Ollama chat never leaves
plasmashell's memory.

Not on Plasma? **`hearthwire-hyprland`** is the same Chat and Usage as a
separate Qt app for Hyprland and Omarchy (Arch-based systems), one prebuilt
package you install with `pacman -U`, with optional Omarchy extras: a key,
the tray, entries in Omarchy's Agents panel and a bar module. It needs no
Plasma, no KDE libraries and no bar. See
[Hyprland / Omarchy app](#hyprland--omarchy-app).

## Screenshots

<table>
<tr>
<td align="center"><img src="docs/chat.png" alt="Chat tab with ChatGPT's signed-out start page inside the Hearthwire popup, with the site picker and toolbar above it" width="400"><br><sub>Chat sites in the popup</sub></td>
<td align="center"><img src="docs/ollama.png" alt="Built-in Ollama chat with the llama3 model: the question in a blue bubble on the right and the answer in its own bubble below" width="400"><br><sub>Built-in Ollama chat with chat bubbles</sub></td>
</tr>
<tr>
<td align="center" colspan="2"><img src="docs/chat-split.png" alt="Chat tab split: ChatGPT on the left, Gemini on the right, both signed out" width="700"><br><sub>Split view: two chat sites side by side</sub></td>
</tr>
<tr>
<td align="center"><img src="docs/chat-locked.png" alt="Chat tab: saved sign-ins are locked, with an Unlock button for the passphrase and a Use a private session button" width="400"><br><sub>Encrypted sign-ins, locked</sub></td>
<td align="center"><img src="docs/usage.png" alt="Usage tab: Claude Code (Max), Codex (Plus) and Cursor (Pro) with meters, reset times and Cursor's extra usage" width="400"><br><sub>Usage meters with the next reset</sub></td>
</tr>
<tr>
<td align="center"><img src="docs/hover.png" alt="Panel tooltip with percent left per provider: Claude Code Session and Weekly, Codex Weekly, Cursor Total Usage" width="174"><br><sub>Hover popup with percent left per provider</sub></td>
<td align="center"><img src="docs/panel-ring.png" alt="Panel icon: the Hearthwire heart with a cyan usage ring around it, enlarged 5 times" width="120"><br><sub>Usage ring on the panel icon (5× zoom)</sub></td>
</tr>
<tr>
<td align="center"><img src="docs/settings-general.png" alt="Settings, General page: the Popup section with Open on and the other popup choices" width="400"><br><sub>Settings → General → Popup</sub></td>
<td align="center"><img src="docs/settings-backup.png" alt="Settings, General page scrolled down: the Privacy section (Stay signed in, Off) and the Backup section with Back up automatically, Export and Import" width="400"><br><sub>Settings → General → Privacy and Backup</sub></td>
</tr>
<tr>
<td align="center"><img src="docs/settings-providers.png" alt="Settings, AI Provider Settings page: the provider list with Claude, Codex and Cursor, each marked Detected, with Track switches and reading checkboxes" width="400"><br><sub>Settings → AI Provider Settings: providers</sub></td>
<td align="center"><img src="docs/settings-hover.png" alt="Settings, AI Provider Settings page, Hover popup section: the panel icon switch, the Usage ring choice, and the readings chosen for each provider" width="400"><br><sub>Settings → AI Provider Settings → Hover popup</sub></td>
</tr>
<tr>
<td align="center" colspan="2"><img src="docs/settings-chat.png" alt="Settings, Chat page: the site table with On, Name and Address columns, Add site, and the Open first choice" width="400"><br><sub>Settings → Chat</sub></td>
</tr>
</table>

**Hyprland / Omarchy app** (`hearthwire-hyprland`)

<table>
<tr>
<td align="center"><img src="docs/app-usage.png" alt="The Hearthwire app on Omarchy, Usage tab: Claude Code (Max), Codex (Plus) and Cursor (Pro) with colored meters for each window, the time to each reset, and Cursor's extra usage" width="400"><br><sub>Usage tab in the app</sub></td>
<td align="center"><img src="docs/app-chat.png" alt="The Hearthwire app's Chat tab with the site picker (ChatGPT selected) and ChatGPT's signed-out start page open" width="400"><br><sub>Chat tab in the app</sub></td>
</tr>
<tr>
<td align="center"><img src="docs/app-tray.png" alt="Hearthwire's heart in the Omarchy bar tray with its menu: Show Hearthwire, Refresh, Settings and Quit Hearthwire" width="400"><br><sub>Tray icon and its menu</sub></td>
<td align="center"><img src="docs/app-settings-omarchy.png" alt="The app's Settings, Omarchy page: keep running in the background, start at login, tray icon, the shortcut with Change key and Remove, and the Agents panel with a switch per provider" width="400"><br><sub>Settings → Omarchy</sub></td>
</tr>
<tr>
<td align="center" colspan="2"><img src="docs/app-omarchy-bar.png" alt="Omarchy's bar with the Hearthwire usage entry, and the Agents panel open with Claude Code, Codex and Cursor (Hearthwire) rows, each with its plan and meters" width="590"><br><sub>Bar entry and Omarchy's Agents panel</sub></td>
</tr>
</table>

## Features

### Chat

- **Chat sites in the popup**: pick Claude, ChatGPT, Grok, Gemini, GitHub
  Copilot, Microsoft Copilot or Local web UI (Open WebUI) from a dropdown and
  use the site right there. Choose which sites appear under **Settings →
  Chat**.
- **Split view**: the Chat toolbar's **Split** button shows a second site
  next to the first (the same site twice works too), each with its own site
  picker and zoom; you type in each page yourself. Turning Split on widens
  the popup just enough for both sites (if it isn't that wide already), and
  turning it off puts the popup back to the width it had before. Two sites
  use about twice the memory of one; turning Split off closes the second
  page.
- **One profile per site**: every chat site has its own browser profile
  (cookies, storage, cache, service workers, permissions), so one site's page
  can't use or read another site's sign-in. Each site signs in on its own,
  Google sign-in included. **Clear <site> data…** in the Chat toolbar signs
  you out of just the site you are using. Pages run in their own sandboxed
  renderers, but the sites still share Chromium's browser process (Plasma
  itself) and its network and GPU processes, the clipboard, your Downloads
  folder and your network
  (see [the limits](docs/privacy.md#one-profile-per-chat-site)).
- **Private by default**: pages run in in-memory browser profiles. You sign
  in on each site normally; nothing is saved to disk, and you are signed out
  when Plasma restarts or you choose **Clear chat data**. Every site
  permission (microphone, camera, screen sharing, notifications, location,
  clipboard reading) is denied, downloads ask first, and outside links open
  in your browser only after you confirm.
- **Built-in Ollama chat** (optional, off by default): talk to the models of
  the Ollama server on this computer with a native chat — model picker,
  streaming replies with simple formatting, Stop, Copy, Regenerate, Edit and
  Clear, a personality per model, side-by-side compare of two models, and
  text you drag in from other programs. No browser engine, conversation in
  memory only.
- **Stay signed in** (optional, off by default): keep chat sign-ins across
  Plasma restarts in an encrypted folder protected by a passphrase you choose
  (made with gocryptfs). Unlock it once per Plasma session from the Chat tab,
  or use a private session instead. **Lock** it any time from the toolbar, or
  let **Lock automatically** do it after 1 minute to 24 hours of not using
  Chat. If you forget the passphrase, the saved sign-ins are lost; there is no
  recovery. A new sign-in is saved within about 30 seconds, and at once when
  you lock: lock or wait half a minute after signing in before restarting
  Plasma or logging out.
  - **Unlock with KDE Wallet** (Settings → General → Privacy): the folder
    opens with a key kept in your KDE Wallet, silently at Plasma start when
    the wallet is already open, else with one click. The passphrase always
    still works ("Use passphrase instead…"). Anyone who can use your open
    wallet can open the folder too.
- **Prompt library**: the Chat toolbar's **Prompts** button keeps prompts and
  personalities you reuse. With Stay signed in → Encrypted they are saved
  inside the encrypted folder (typed into a KDE text window); otherwise they
  last for this session only. With Ollama a prompt goes into the message box
  and a saved personality can be a model's default; on a web site a click
  copies the prompt to the clipboard.
- **Google sign-in** works on Google's sign-in page (Hearthwire presents
  itself as Firefox there only, because Google refuses embedded browsers).
  Signing in to Google in Gemini doesn't sign you in on other sites, and
  "Sign in with Google" on Claude, ChatGPT, Grok or Copilot asks for your
  Google account separately.
- **Sign-in pop-ups** open only after a click: a sign-in window a page tries
  to open by itself is dropped, so if nothing appears, click the site's
  sign-in button.
- **Keep open / Minimize**: the popup closes when you click elsewhere unless
  you turn on **Keep the popup open when clicking elsewhere**; the **Minimize**
  button hides it with chat pages, sign-ins and the Ollama conversation
  intact.
- **Zoom per site**: **Ctrl+=** (or **Ctrl++**) or **Ctrl+scroll up** zooms
  in, **Ctrl+-** or **Ctrl+scroll down** zooms out, and **Ctrl+0** goes back
  to 100%, one step at a time from 50% to 200%. Each chat site keeps its own
  zoom, also in its sign-in windows and across Plasma restarts; in the Ollama
  chat the same keys and Ctrl+scroll over the conversation or the message
  box change the text size.

### Usage

- Shows each available quota, plan, reset time, extra usage or credits, with
  **Left** and **Used** display modes. You choose which readings each
  provider shows (all of them by default) and the order of the providers.
- **Updated N min ago** at the top of the tab, with a **Refresh** button.
  The button is there also while the first reading loads or after it failed,
  and is grayed out while a refresh is running.
- **Next reset**: a line under it names the soonest reset among the readings
  the tab shows, such as "Next reset: Claude Code Session in 2h 10m".
- **Accent strips**: a thin strip in a color of its own runs along the
  leading edge of each provider's section, so providers are easy to tell
  apart. It is decoration only, with a light and a dark variant that follow
  your theme.
- **Compact layout** (optional): one slim bar per reading with its name,
  value and a short time until reset (such as Weekly, 38%, 2d 4h), without
  plan names or captions; errors still show, on one line.
- **Colors**: bars use a teal color, then turn to your theme's warning
  color from 60% used (40% left) and to its critical color from 85% used
  (15% left). Both levels can be changed in steps of 5%, and each of the
  three colors can be set with a color box (a reset button goes back to
  the default). A preview next to the color boxes shows a sample bar and dot
  for each level in the colors you picked, before you apply them.
- **Hover popup**: hover over the panel icon for a short summary: each
  provider's name in bold, then one reading per line, such as **Session**
  62% left and **Weekly** 80% left, each with a dot in its level color
  (money and credits get no dot). It shows the Usage tab's readings, or
  readings you choose per provider. Claude Code has no daily limit: its
  **Session** is the 5-hour window and **Weekly** the 7-day one.
- **Usage ring** (on by default): a ring around the panel icon shows one
  reading in the level colors. **Automatic** uses the first reading of the
  first provider in the hover popup that has data; you can pick another
  reading or turn the ring off. With Left the ring drains as usage grows,
  with Used it fills. It is dimmed while it shows an old reading, and hidden
  while the reading has no percentage (for example credits) or the Usage tab
  is hidden.
- **Usage history** (optional, off by default): when you turn it on, the
  widget keeps 7 days of each reading's percent used on this computer and
  draws a small graph under each bar in the standard layout (not in Compact).
  Hours without a reading leave a gap. Each widget keeps its own history;
  turning it off deletes that widget's. See
  [docs/privacy.md](docs/privacy.md#usage-history).
- Detects installed tools through the Plasma login environment, CLI names, and
  Linux/XDG data locations, and contacts only providers that are both
  installed and tracked.
- Keeps successful readings in Plasma session memory when a temporary or
  rate-limit error occurs. Usage is written to disk only if you turn on
  **Usage history**.
- **Notifications** (optional, off by default): a notification when a plan
  drops to a level of usage left you choose (5% to 50%), and when such a plan
  resets.
- Refreshes rotating OAuth credentials back to their exact source with
  compare-before-write protection, and uses Linux Secret Service through
  `secret-tool` without placing secrets in process arguments.

### Settings

Plasma's standard configuration dialog with three pages of its own —
**General** (popup, usage display, refresh and notifications, privacy,
backup),
**AI Provider Settings** (providers and their order, the Usage tab's
readings, layout and colors, and the hover popup) and **Chat** (sites and
addresses) — plus Plasma's **Keyboard Shortcuts** and **About**. Longer explanations sit behind the small **?** buttons. Hearthwire
starts with Plasma while it remains on a panel.

### Chat sites

- **Settings → Chat** lists every site in one table: **On**, its icon, name
  and address, and **↑ ↓** (the order of the Chat tab's site list, **Open
  first**, the split view's list and the middle-click list), **Edit** and,
  for sites you added, **Remove**. Nothing is saved until you press
  **Apply**.
  - **Add site…** adds a site by name and address; it starts on, at the end
    of the list (above Ollama when Ollama is last), and its icon is the
    first letter of its name. You can add up to 200 sites. The address is
    one of these (more in the next point):
    - an `https://` site with a public name, such as `https://chat.example.org/`;
    - a server **on this computer**: `localhost`, `127.0.0.1` or `[::1]`,
      over `http://` or `https://`, with any port;
    - a device **on your home network**, given by its IP address in
      `10.x.x.x`, `172.16.x.x`–`172.31.x.x`, `192.168.x.x` or IPv6
      `fc00::/7` (such as `fd00::20`), over `http://` or `https://`, with any
      port, for example `http://192.168.1.20:3000/`.

    Names are 1 to 40 characters with at least one
    letter or digit, unique in any case (also against the built-in names),
    without `<`, `>`, `&`, control characters, any invisible character
    (Unicode's default-ignorable characters such as zero-width spaces,
    variation selectors, tag characters and Hangul fillers, and the blank
    Braille pattern), format characters (Unicode category Cf, such as the
    Arabic number signs) or private-use characters (Co). Both the widget and
    the backup helper read these categories from the same Unicode 16.0
    table. Unassigned code points are not checked (they show as a box).
    Look-alike letters from other scripts are not detected: the letter badge
    and the address shown next to each site tell them apart.
  - **This computer and the home network.** Each such site matches only its
    exact address: the same scheme, host and port. Its pages can't open or
    frame any other address on this computer or your network, and windows
    it opens to this computer or the network, its own address included, are
    blocked. Public `https://` pages still open as for any site.
    - A site on this computer loads only after the same check as Local web
      UI: the program on that port must belong to you, to root or to the
      `ollama` account, never to another user. The editor says so under the
      address. If the check fails, only the pages on that port go blank.
    - A home-network address is checked too. If it is one of this
      computer's own addresses, another user on this computer could be
      listening there, so the same owner check applies. Otherwise the page
      loads. For a server on this computer, use `localhost`.
    - Plain `http://` to a home-network address isn't encrypted. The editor
      notes it, the table shows the address as `http://…`, and a backup
      import says "not encrypted". Anyone on your network can read and
      change that traffic. On another network (a café, a hotel) a different
      device can have the same address and would get this site's sign-in
      and saved data, though never another site's. Use `https://` with a
      certificate your system trusts to rule this out (self-signed
      certificates are refused). A page over plain `http://` on the network
      also isn't a "secure context" for the browser engine, so some web
      UIs work only partly there (no service workers, clipboard or
      `crypto.subtle`); on this computer `http://` is.
    - Refused, with a message that says why:
      - `http://` with a name (`http://nas.local/`): any device on the
        network can answer for a name;
      - other spellings of this computer (`127.0.0.2`, `localhost.`,
        short names such as `nas`);
      - IP addresses not written in their usual form (`192.168.1.020`,
        `0xc0.168.1.1`, `[fd00:0:0:0:0:0:0:1]`; write `[fd00::1]`), because
        the page must match the address the engine reports;
      - link-local addresses (`169.254.x.x`, `fe80::`), which aren't
        stable and include the cloud metadata address, and the IPv6 cloud
        metadata range `fd00:ec2::/32`;
      - every other IP address, including public ones and `100.64.0.0/10`
        (carrier-grade NAT, also Tailscale's IPv4 range): use a name.
        Tailscale's IPv6 addresses are inside `fc00::/7` and work.
  - Each added site gets its own sign-in, as the built-in ones do (see
    [docs/privacy.md](docs/privacy.md#one-profile-per-chat-site)): no site
    sees another site's cookies or storage.
  - **Edit** changes a name or address. A new address on the same host keeps
    the site's sign-in. An address on **another host** makes it another
    site: the editor warns you, and on Apply the old site is signed out and
    its data deleted, so no sign-in moves to a different host. The same
    applies when a backup import gives an added site an address on another
    host: it gets a new id and shows as a remove plus an add, and the old
    site's data is deleted on Apply. A hand edit of the settings file that
    moves a site to another host is caught the same way while the widget is
    running (the site is signed out, its data deleted, and it opens again
    signed out); an edit made while Plasma isn't running can't be noticed,
    because the old address isn't stored anywhere. A site whose entry was
    damaged and later reappears, for example on another host, starts fresh:
    its old host is unknown, so it is signed out, its data deleted, and it
    gets a new profile (an import renews its id as well).
  - **A damaged list is locked.** If the stored list of added sites can't be
    read whole (for example after a hand edit), Settings → Chat says so and
    doesn't let you add, edit, remove or reorder added sites; built-in sites
    and Ollama can still be changed. Nothing is deleted because of it.
  - **Removing an added site deletes its data.** The page warns you before
    Apply ("When you apply, N removed sites are signed out and their site
    data is deleted"); **Cancel** keeps everything. With **Stay signed in**
    its saved sign-in is deleted on Apply, or at the next unlock while the
    encrypted folder is locked. If your Plasma version shows a **Defaults**
    button on this page, it also removes every added site, with the same
    warning.
- **GitHub Copilot** opens GitHub's sign-in page and goes on to
  `github.com/copilot` once you are signed in (signed-out visitors to
  `/copilot` only get a landing page). Google and Apple sign-in may be
  refused inside the widget; GitHub's own sign-in and two-factor prompts work.
- **Ollama** talks straight to the [Ollama](https://ollama.com) server on this
  computer and shows its own simple chat: pick a model, type, and the reply
  streams in. Turn it on under **Settings → Chat**, then choose it in the
  Chat tab's dropdown. It lists the models you have installed (install one in
  a terminal with `ollama pull llama3`; **Reload models** picks up new ones);
  cloud models are hidden because they send your messages to ollama.com.
  Enter sends, Shift+Enter adds a line, Esc or **Stop** ends a reply, each
  reply and code block has a Copy button, and **Clear conversation** drops it
  from memory and asks Ollama to unload the models it used. Your messages
  sit on the right in a bubble of your theme's highlight color, replies on
  the left in a faint one. **Regenerate**
  (on the last reply) asks again, **Edit** (on your last message) puts it back
  into the message box. Replies show headings, lists, bold, italic and inline
  code, with fenced code blocks in a monospace font, all as plain text; links,
  images, HTML and tables are shown as they are and never load or open
  anything.
  - **Personality**: the toolbar's Personality button sets an instruction for
    the current model ("Answer briefly, in German."), sent first with every
    message to it. It is kept in memory only, until you turn Ollama off or
    Plasma restarts; Clear keeps it.
  - **Compare two models**: the toolbar's Compare button adds a second model
    and pane. Each message goes to the first model, then to the second, and
    each pane keeps its own conversation; Stop also cancels the second
    model's turn. Both models stay loaded until Clear, so this needs memory
    for both. The panes sit side by side when the popup is wide enough
    (**Settings → General → Size: Large**), else one above the other.
  - **Drag and drop**: drag text, or one text file (up to 128 KB), from
    another program onto the chat or onto the panel icon, and it lands in the
    message box (nothing is sent until you press Send). Hearthwire never starts Ollama: if
  it isn't running, the Chat tab says so and shows
  `systemctl start ollama` (or `ollama serve`). The address is
  `http://127.0.0.1:11434` unless you change it with Ollama's **Edit** button
  in **Settings → Chat**; only `http://` on this computer (`127.0.0.1`,
  `localhost`, `[::1]`) with a port is accepted. Before it sends anything,
  Hearthwire checks that the program on that port belongs to you or to the
  system (the packaged `ollama` service), never to another user.
- **Local web UI (Open WebUI)** shows a chat web interface running on this
  computer, by default `http://localhost:3000/`, for example
  [Open WebUI](https://github.com/open-webui/open-webui) on top of Ollama:
  `docker run -d -p 3000:8080 --add-host=host.docker.internal:host-gateway -v open-webui:/app/backend/data --name open-webui ghcr.io/open-webui/open-webui:main`
  (or `open-webui serve`, which listens on port 8080; set that address below).
  As for Ollama, the page loads only when the program on that port belongs
  to you or to the system, never to another user.
- **Custom addresses**: a built-in site's **Edit** button in **Settings →
  Chat** gives it a different address, for example a self-hosted instance;
  **Use the built-in address** goes back. Only a valid address is saved, when
  you press **Save**. Addresses must
  use `https://`; only Local web UI may also use plain `http://`, and only for this
  computer (`localhost`, `127.0.0.1`, `[::1]`). A custom address adds only its
  exact host to the site, never its subdomains. Don't put passwords or tokens
  in an address; it is stored in your Plasma configuration file. The widget
  never opens a page, window or embedded frame on this computer for any site
  but Local web UI and the sites you added on this computer, and for them
  allows plain `http://` only at the configured address; background requests a page makes itself (fetch, WebSocket, images)
  aren't filtered, as in any browser. "This computer" means `localhost`,
  `*.localhost`, `localhost.localdomain`, `*.localhost.localdomain`,
  `ip6-localhost`, `ip6-loopback`, every name without a dot, `[::1]`,
  `0.0.0.0` and any `127.x.x.x` address. So a Local web UI on another machine
  must be addressed by a full name (e.g. `nas.lan`): a short name like `nas`
  is treated as this computer and owner-checked. See
  [docs/privacy.md](docs/privacy.md).
- **A chat server on another machine** (for example Open WebUI on your home
  server): add it with **Add site…** by its home-network IP address (see
  above), give it an `https://` address with a certificate your system trusts
  (self-signed certificates are refused), or forward it to this computer with
  an SSH tunnel such as `ssh -N -L 3000:localhost:3000 server` (use
  `ssh -N -L 3000:server:3000 gateway` when it runs on a third machine) and
  keep Local web UI at `http://localhost:3000/`. For Local web UI itself,
  give it a full name such as `nas.lan`: a short name counts as this
  computer. Whatever you use, a local model server should check the `Host`
  header and require a sign-in (Open WebUI accounts; for Ollama,
  `OLLAMA_ORIGINS`): any web page you open can try to reach a server on your
  network through a name it controls (DNS rebinding), as in any browser.

### Settings → General

- **Popup**: **Open on** Chat or Usage; **Show tabs** Usage and Chat (at
  least one stays on); **Size** Compact, Normal or Large (never larger than
  the screen; changing it resizes the popup, which otherwise keeps the size
  you last left it at); **Keep the popup open when clicking elsewhere**. A hidden Chat
  tab starts no chat page, web engine or Ollama chat, and hiding it locks
  open saved sign-ins. A hidden Usage tab runs no usage refresh, and the panel
  icon's tooltip shows only the name. The keyboard shortcut itself is set in
  Plasma's own **Keyboard Shortcuts** page; **Keyboard shortcut opens**
  chooses what it opens: the popup as when clicking the icon, Chat, the
  Ollama message box (ready to type; the normal popup while Ollama is off) or
  Usage. Pressing the shortcut again closes the popup. **Middle-click
  opens** is a mouse action, not a shortcut: a middle-click on the panel icon
  refreshes usage (the default), or opens the Usage tab, the Ollama message
  box or a chat site. If the popup already shows that tab or site, it
  closes; while that tab is hidden or that site is off, a middle-click acts
  as a normal click.
- **Usage**: **Display** Left or Used (for the Usage tab and the hover
  popup), **Refresh every**, and **Notifications**: **Notify when
  a plan drops below** a percentage **left** (20% by default, whatever
  Display shows) and **Notify when a plan resets** (only for a plan that had
  dropped that low). Plans are checked at each usage refresh while the Usage
  tab is shown; a plan already that low when Plasma starts doesn't notify.
  Mute or adjust them under **System Settings → Notifications →
  Hearthwire**.
- **Privacy**: **Usage history** (off by default; keeps 7 days of usage for
  the Usage tab's graphs) with a **Delete usage history** button, **Stay
  signed in** (Off or Encrypted), **Lock automatically**, and under **Show
  folder actions** **Change passphrase…** and **Delete encrypted folder…**.
  Turning Usage history off and applying deletes this widget's stored
  history; if that fails, the Usage tab says so and the widget tries again
  later.
- **Backup**: **Export** saves your settings to one fixed file,
  `~/.config/hearthwire/settings-backup.json` (only you can read it), and
  asks first before it replaces an earlier backup. **Import** reads that
  file back and, after you choose **Replace**, fills in the settings;
  nothing is saved until you press **Apply** on the General page; the
  confirmation first lists any chat address the import would change. Export
  saves the applied settings only, so press **Apply** first: the helper reads
  them from Plasma's own settings file, and no setting is passed on a command
  line. The backup holds the usage, popup and
  chat site settings, including custom chat addresses and the sites you
  added (names and addresses) with their order; the file is at most 512 KiB.
  The confirmation also lists the sites an import adds or removes: a site the
  backup doesn't have is removed when you apply, and its data is deleted
  (the red warning says so first). A new name for a site you added has its
  own line, and a new address on another host is shown by its host. An added
  site whose address in the backup is on another host is listed as removed
  and added: its old data is deleted and it starts signed out. It never
  holds
  sign-ins or anything about the encrypted folder (Stay signed in, Lock
  automatically, Unlock with), the zoom of each site, or the Usage history
  choice. **Back up automatically when settings are applied** (off by
  default) saves the backup about 3 seconds after you press Apply when a
  backed-up setting changed, and once when you turn it on, replacing the
  previous one without asking (with several Hearthwire widgets, the last one
  to apply wins). The panel menu has **Back up settings** and **Restore
  settings…**, which opens this section and starts an Import. Each backup is
  signed with a key kept only on this computer
  (`~/.local/share/hearthwire/backup-key`), so the import confirmation says
  "Made by Hearthwire on this computer." or warns that it wasn't; a damaged
  file is refused. See [docs/privacy.md](docs/privacy.md#settings-backup).

The hover popup's settings are under **Settings → AI Provider Settings**
(see below).

### Settings → AI Provider Settings

- **Usage tab**: **Layout: Compact** (one slim bar per reading); **Normal
  color**; **Warning color from** (60% used by default) and **Critical
  color from** (85% used by default), each with its color box. The levels
  read as left or used, as **General → Display** shows (with Left the
  defaults read 40% and 15%); when one pick passes the other level, that
  other level moves so the critical one stays further along. The reset button
  next to a color box goes back to the default color; a Critical box left
  empty uses your Warning color, if you chose one. **Preview** shows a
  sample bar and dot for Normal, Warning and Critical in the chosen colors,
  before you apply them. The **Refresh
  status** button checks the tracked providers once.
- **Providers and readings**: one row per provider, in the order the Usage
  tab, the hover popup and the notifications list them. The **Move up** and
  **Move down** arrow buttons move a tracked provider past the next tracked
  one (untracked providers keep their place and can't be moved); **Track** turns it on or off; the reading boxes
  (for example Claude Code's Session, Weekly, Sonnet, Fable and Extra Usage)
  choose what the Usage tab shows. Every box is ticked at first, which also
  shows readings added later; the last ticked box can't be unticked (turn
  **Track** off instead). A reading the provider doesn't report right now is
  marked "(unavailable)".
- **Hover popup**: **Show usage when hovering over the panel icon** and
  **Readings**: **Same as the Usage tab** (the ticked
  readings, or each provider's main reading, such as Weekly, while all of its
  readings are ticked), or untick it to choose each tracked provider's own
  readings, for example Claude Code's Session, its 5-hour window, next to
  Weekly. Percentages say "left" or "used" as **General → Display** shows.
- **Usage ring** (in the Hover popup section, next to the panel icon
  choice): **Automatic** (the default), **Off**, or one reading such as
  "Claude Code: Weekly". Automatic follows the hover popup's first provider
  with data and its first reading. Extra usage can't be chosen, since money
  has no limit to draw. The choice is grayed out while the Usage tab is
  hidden.

Usage notifications follow the Usage tab's ticked readings, or each
provider's main reading while all of its readings are ticked.

Upgrading from a version where these boxes chose only the hover popup's
readings: on its first start the widget moves that choice to the hover
popup's own **Readings** (unless it already had its own), so the hover popup
shows the same as before, and the Usage tab starts with every reading shown.

Fresh installs open on Chat, show both tabs at Normal size, track all
providers in catalog order with every reading shown in the standard layout,
display usage left, refresh every five minutes, color bars from 60% and 85%
used, show the Automatic usage ring, refresh usage on a middle-click, keep no
usage history, and send no notifications.

## Configure usage providers

Under **Settings → AI Provider Settings**, track only the tools you use, put
them in the order you want, and untick the readings you don't need in the
Usage tab. The hover popup shows the same readings unless you untick
**Same as the Usage tab** there and choose its own.

## Omarchy extras

The Hyprland/Omarchy app, `hearthwire-hyprland`, has opt-in extras in
**Settings → Omarchy**: a key and window rules, keep running in the
background, start at login, entries in Omarchy's Agents panel, and a bar
module. All are off by default and each has a Remove. See
[Omarchy extras](docs/omarchy.md), including how to remove them by hand, and
[Privacy](docs/privacy.md#omarchy-extras-hearthwire-hyprland).

## Hyprland / Omarchy app

`hearthwire-hyprland` is Hearthwire as a Qt app for Hyprland and Omarchy:
the same Usage and Chat tabs, with the same helper, in its own window. It
needs no Plasma, no KDE libraries and no bar. It is for Arch-based systems
(Omarchy is one) and comes as **one prebuilt package** with the helper
inside. The package also carries the Plasma widget's files, which do nothing
without Plasma: on a computer with Plasma it is the widget too, so you never
need a second Hearthwire package. Its optional
[Omarchy extras](docs/omarchy.md) live in **Settings → Omarchy**.

The app always starts the helper with `python3 -P -s`, so it uses only the
helper installed with the package, never a copy that `scripts/install.sh`
put in `~/.local`.

The app follows your desktop's text scaling factor (GNOME's
`text-scaling-factor`, through the XDG Settings portal) live, without a
restart; chat sites keep their own zoom (**Ctrl+=**, **Ctrl+-**, **Ctrl+0**).
Without the portal, the app reads the setting once at start with `gsettings`;
restart it to apply a change.

**Requirements.** Hyprland, Qt 6.12 or newer (`qt6-base`, `qt6-declarative`,
`qt6-wayland`, `qt6-svg`), Qt WebEngine (`qt6-webengine`) for the Chat tab
and Python 3.14; `pacman` pulls these in. The prebuilt package needs at least
the Qt version it was built with (Arch's Qt when the release was made), so
`pacman` refuses it on an older Qt; a newer Qt is fine. The app's own source
still builds with Qt 6.8 or newer. Optional, the same as for the widget:
`gocryptfs` and `fuse3` for Stay signed in, `libsecret` (`secret-tool`) and
`openssl` to unlock that folder with your keyring, and Ollama for the Ollama
chat.

### Install

Download `hearthwire-hyprland-1.3.2-1-x86_64.pkg.tar.zst` from the
[latest release](https://github.com/flybytech-prog/hearthwire-ai-companion/releases/latest)
and install it. Update your system first: the package is built against the
current Arch Qt and needs at least that version.

Optional, recommended first: [Check the download](#check-the-download-recommended).

```bash
omarchy update          # on Omarchy (it refuses a direct pacman -Syu)
sudo pacman -Syu        # on other Arch-based systems, instead of the line above
sudo pacman -U ./hearthwire-hyprland-1.3.2-1-x86_64.pkg.tar.zst
```

`pacman` installs the Qt libraries and Python it needs from the Arch
repositories. The release's package runs no install script. Start **Hearthwire** from
the launcher, or run `hearthwire-hyprland`. The widget package
(`hearthwire`) is not needed, and pacman won't install it next to the app:
the app package holds the same widget. To use the widget on a Plasma desktop,
install Plasma as usual and add **Hearthwire** from **Add Widgets…** (the app
package lists Plasma's packages as optional).

If the widget package (`hearthwire`) is already installed, pacman offers to
remove it, because the app package takes its place:

```text
:: hearthwire-hyprland-1.3.2-1 and hearthwire-1.3.2-1 are in conflict. Remove hearthwire? [y/N]
```

Answer **y** (the default is No, which cancels). pacman then asks
`:: Proceed with installation? [Y/n]`; Enter is fine there. The widget
then runs from the app package; your widget settings stay. Coming from 1.2.x,
see [Upgrading](#upgrading).

### Check the download (recommended)

The package is not signed with a pacman key. To check that it is the
release's own file, use the [GitHub CLI](https://cli.github.com) before you
install it:

```bash
gh attestation verify ./hearthwire-hyprland-1.3.2-1-x86_64.pkg.tar.zst \
  --repo flybytech-prog/hearthwire-ai-companion \
  --signer-workflow flybytech-prog/hearthwire-ai-companion/.github/workflows/release.yml \
  --source-ref refs/tags/v1.3.2 --deny-self-hosted-runners
```

It proves that this exact file was built by this repository's release
workflow for the tag `v1.3.2`, on GitHub's own runners, and prints the
workflow run and commit. It fails if a single byte changed, or if the file
comes from another repository, workflow or tag.

Without this check you rely only on the download coming from GitHub over
HTTPS: `pacman` checks no signature on a file you install with `pacman -U`,
so a changed file would be installed as root, its install scripts included.

### Build from source

To build the app yourself instead, download `PKGBUILD-hearthwire-hyprland`
and `hearthwire-1.3.2.tar.gz` from the release into one empty folder, then:

```bash
mv PKGBUILD-hearthwire-hyprland PKGBUILD
makepkg -si
```

`makepkg -si` installs the build tools and Qt libraries through `pacman`,
builds the app and its helper, and installs the same `hearthwire-hyprland`
package. It never runs as root. The release's PKGBUILD carries the source
file's sha256, so `makepkg` refuses any other `hearthwire-1.3.2.tar.gz`;
check `PKGBUILD-hearthwire-hyprland` with the command above (its name in
place of the package's).

### Upgrading

**From 1.3.x to 1.3.2.** Install the new file as in [Install](#install);
pacman asks nothing more than `:: Proceed with installation? [Y/n]`. Restart
the app, or Plasma if you use the widget, afterwards.

**From 1.2.x to 1.3.2, by hand.** Like every release, the move is a manual
`pacman -U`: download `hearthwire-hyprland-1.3.2-1-x86_64.pkg.tar.zst`, update your
system first (the new package may need a newer Qt) and install it:

```bash
omarchy update          # on Omarchy (it refuses a direct pacman -Syu)
sudo pacman -Syu        # on other Arch-based systems, instead of the line above
sudo pacman -U ./hearthwire-hyprland-1.3.2-1-x86_64.pkg.tar.zst
```

- **The app alone** (1.2.2): pacman asks nothing more than
  `:: Proceed with installation? [Y/n]`.
- **The app and the Plasma widget** (1.2.x, the `hearthwire` package next
  to the app): the app package now holds the widget too, so pacman offers to
  remove the widget package:

  ```text
  :: hearthwire-hyprland-1.3.2-1 and hearthwire-1.2.2-1 are in conflict. Remove hearthwire? [y/N]
  ```

  Answer **y** (the default is No, which cancels); Enter is fine at
  `:: Proceed with installation? [Y/n]`. The widget keeps running from the
  app package; restart Plasma afterwards (log out and in).
- **An app you built yourself with the 1.2.1 `hearthwire-helper` package**:
  answer **y** the same way when pacman offers to remove
  `hearthwire-helper` (and `hearthwire`, if the widget is installed too).

Only the widget, no app: see [Install from a package](#install-from-a-package).

Your settings, sign-ins and Omarchy extras stay as they are.

- **Fedora and Ubuntu** keep one `hearthwire` package; install the new file as
  usual.
- **Going back to 1.1.0** on Arch: with the app, remove the new package first
  (`sudo pacman -R hearthwire-hyprland`), then install the 1.1.0 package.
  With only the widget, install the 1.1.0 `hearthwire` file directly with
  `sudo pacman -U`; pacman downgrades it in place. Your data stays.

### Uninstall

1. **Remove the Omarchy extras first**, in the app: **Settings → Omarchy**,
   press Remove for the key and window rules, Start at login and the bar
   module, and switch the Agents panel off. Uninstalling the package does not
   touch your home folder, so these would stay behind otherwise. If one
   refuses to go, use the [manual steps](docs/omarchy.md#removing-by-hand).
2. **Optional, to delete your chat sign-ins:** if you use Stay signed in,
   delete the encrypted folder in **Settings → General → Privacy** (this also
   deletes its keyring key). To delete the app's usage history as well, run
   `HEARTHWIRE_FRONTEND=app python3 -P -m hearthwire --usage-history clear
   --applet 2147483648` before the next step.
3. **Quit the app first** (tray menu **Quit**, or `pkill -f '^/usr/bin/hearthwire-hyprland'`),
   then remove the package:

   ```bash
   sudo pacman -R hearthwire-hyprland
   ```

   This removes the Plasma widget too: it is in the same package. To keep
   only the widget, install the widget package
   (`hearthwire-VERSION-1-any.pkg.tar.zst`) from the same release with
   `sudo pacman -U` instead, and answer **y** when pacman offers to remove
   `hearthwire-hyprland`.

What stays in your home folder, for you to delete if you want:
`~/.config/hearthwire-hyprland/` (the app's settings),
`~/.cache/hearthwire-hyprland/` (Qt's shader and pipeline caches, made at the
app's first start; safe to delete),
`~/.local/share/hearthwire/` (the encrypted folder if you didn't delete it, the
usage history, the settings backup's signing key and, if you also use the
Plasma widget, its confirmed http sites),
`~/.config/hearthwire/settings-backup.json` if you made a backup,
`~/.local/state/hearthwire/` (the record of the extras and the bar file), and
`~/.config/hypr/*.hearthwire-backup-*` (copies of your Hyprland config the app
made before each change to the key; safe to delete). See
[Privacy](docs/privacy.md) for what each file holds.

## Install from a package

Download the package for your system from the
[latest release](https://github.com/flybytech-prog/hearthwire-ai-companion/releases/latest),
together with `SHA256SUMS`, check it, and install it:

```bash
# 1. Required: the release workflow signed SHA256SUMS (needs the GitHub CLI)
gh attestation verify ./SHA256SUMS --repo flybytech-prog/hearthwire-ai-companion \
  --signer-workflow flybytech-prog/hearthwire-ai-companion/.github/workflows/release.yml \
  --source-ref refs/tags/v1.3.2 --deny-self-hosted-runners

# 2. Required: your download matches the checked SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS

# Arch Linux, CachyOS, Manjaro: one package, the widget with its helper inside
sudo pacman -U ./hearthwire-1.3.2-1-any.pkg.tar.zst

# Fedora KDE (Fedora 43 and 44)
sudo dnf install ./hearthwire-1.3.2-1.fc44.noarch.rpm

# Kubuntu / Ubuntu 26.04 LTS (the first Ubuntu LTS with Plasma 6)
sudo apt install ./hearthwire_1.3.2-1_all.deb
```

Then right-click the panel, choose **Add Widgets…**, search for
**Hearthwire**, and add it. If it isn't listed yet, log out and in again.

Every system has one Hearthwire package, with the helper
(`python3 -P -m hearthwire`) inside. On Arch, the
[Hyprland / Omarchy app](#hyprland--omarchy-app) package carries the widget
too: install either the widget package or the app package, never both
(pacman refuses the second one and offers to remove the first).

**From 1.2.x on Arch, by hand** (a manual `pacman -U`, like every release).
1.2.x had
the helper as a package of its own, `hearthwire-helper`, which the new
widget package takes the place of. Install the new file as above; pacman
asks:

```text
:: hearthwire-1.3.2-1 and hearthwire-helper-1.2.2-1 are in conflict. Remove hearthwire-helper? [y/N]
```

Answer **y** (the default is No, which cancels); Enter is fine at
`:: Proceed with installation? [Y/n]`. Then restart Plasma (log out and in).
From 1.1.0 (one `hearthwire` package) pacman asks nothing more. With the
app installed too, install the new app package instead; see
[Upgrading](#upgrading).

Both checks are needed, in this order. Step 1 (with the
[GitHub CLI](https://cli.github.com)) checks the signed build provenance of
`SHA256SUMS`: it prints the workflow and commit it was built from, and fails
if the file was changed, was not signed by this repository's release
workflow on GitHub's own runners, or was built from another tag. Step 2 then
ties your package to it. `sha256sum` alone only catches a broken download:
anyone who can swap the package can swap `SHA256SUMS` too. Each package has
its own provenance record as well; to check one directly, run the same
command with the package's file name instead of `./SHA256SUMS`.

A package installs the same files as the script below, but for all users:
the widget in `/usr/share/plasma/plasmoids/io.github.flybytechprog.hearthwire`,
the helper as a system Python package (the widget runs it as
`python3 -P -m hearthwire`), the icons in `/usr/share/icons/hicolor` and the
usage alert and settings backup notification events in
`/usr/share/knotifications6`. It pulls in Plasma 6, the Qt Quick modules
(with Qt Quick Shapes) and Python 3.11 or newer. The optional
parts are left to you: the Fedora and Ubuntu packages recommend Qt WebEngine
for the Chat tab, and every package lists the tools for Stay signed in
(gocryptfs, fuse3, kdialog), Unlock with KDE Wallet (kwallet-query, qdbus6,
openssl) and `secret-tool` as optional, so install those if you want the
feature. Ollama is never pulled in; install it yourself for the Ollama chat
(Ubuntu doesn't package it). Fedora's `qt6-qttools` names the qdbus tool
`qdbus-qt6`; Hearthwire looks for `qdbus6` first, then `qdbus-qt6`.

What a package leaves to you:

- **Per-user steps**: a package never runs anything as you and never
  touches your home folder. A fresh install needs nothing more. If you used
  Hearthwire's previous name, or AI Usage 2.x, run `scripts/install.sh` once
  from a checkout first (see the upgrade sections below): it moves your data
  and widgets, which a package can't do for each user. Then remove the
  script's copy as below, and install the package.
- **An earlier script install** goes first, too. Its copies in your home
  folder (the helper from `pip install --user`, the widget from
  `kpackagetool6 -i`) win over the package, so the old version silently keeps
  running. Remove them from your checkout, then restart Plasma:

  ```bash
  ./scripts/install.sh --remove-script-install --restart-plasma
  ```

  It removes only the script's helper (with pip's `~/.local/bin/hearthwire`
  command, and `~/.local/bin` itself if pip leaves it empty), widget, icons
  and events file, and prints each one; your data, settings and sign-ins
  stay. It never uses `sudo` and is safe to run again. If no package is
  installed yet, it warns that Hearthwire will be gone until you install one.
  When the widget finds a script copy hiding the package, it says "A script
  install of Hearthwire is running instead of the installed package…" on
  **Settings → General** and in the Usage tab. A script copy older than this
  release can't show that notice, so check by hand: if
  `~/.local/share/plasma/plasmoids/io.github.flybytechprog.hearthwire` or
  `~/.local/lib/python3*/site-packages/hearthwire` exists next to the
  package, run the command above.
- **Restarting Plasma** after an upgrade, so the running widget picks up the
  new files: log out and in, or run
  `systemctl --user restart plasma-plasmashell.service`.
- **Your data**: removing the package (Arch: `sudo pacman -R hearthwire`,
  or `hearthwire-hyprland` with the app; `sudo dnf remove hearthwire`;
  `sudo apt remove hearthwire`) deletes only
  the package's files. Your usage history, settings backup, encrypted folder
  with its saved sign-ins, the folder's KDE Wallet key, and your widget
  settings stay. To delete the chat sign-ins and usage history, lock the
  encrypted folder first (or turn Stay signed in off), then, before you remove
  the package, run:

  ```bash
  python3 -P -m hearthwire --web-data purge
  python3 -P -m hearthwire --usage-history clear --all
  python3 -P -m hearthwire --chat-http-warned clear
  ```

  Each prints `{"ok":true,…}` when it worked. The last one deletes the list
  of http sites whose "not secure" warning you confirmed
  (`~/.local/share/hearthwire/chat-http-warned/`). A settings backup
  (`~/.config/hearthwire/settings-backup.json`) and its signing key
  (`~/.local/share/hearthwire/backup-key`) stay; delete them by hand if you
  don't want them.

Hearthwire's packages are built from the release tag by
[the release workflow](.github/workflows/release.yml); the recipes are in
[`packaging/`](packaging). The workflow saves each release as a draft: it
shows up under **Releases** on the repository page, marked Draft and visible
only to maintainers, until a maintainer checks it and presses **Publish
release**. Only then does the download link above lead to it.

For maintainers: the workflow builds a draft only for a tag `vX.Y.Z` that
matches `pyproject.toml` and whose commit is on `main`. Even so, anyone who
can push a `v*` tag can start it, so a tag ruleset that limits who may create
`v*` tags is recommended (**Settings → Rules → Rulesets → New tag ruleset**,
target `v*`, restrict creations, updates and deletions to the maintainers).

The release workflow runs on `ubuntu-24.04` (never `ubuntu-latest`, so the
job that makes the source tarball and the job that rebuilds it use the same
git and gzip), and its containers are pinned by digest. To move to newer
images, look up each tag's current digest, for example without logging in:

```bash
for ref in archlinux:base-devel archlinux:latest fedora:44 fedora:43 ubuntu:26.04; do
  repo=${ref%%:*} tag=${ref##*:}
  token=$(curl -s "https://auth.docker.io/token?service=registry.docker.io&scope=repository:library/$repo:pull" \
    | python3 -c 'import json, sys; print(json.load(sys.stdin)["token"])')
  curl -sI -H "Authorization: Bearer $token" \
    -H "Accept: application/vnd.oci.image.index.v1+json" \
    -H "Accept: application/vnd.docker.distribution.manifest.list.v2+json" \
    "https://registry-1.docker.io/v2/library/$repo/manifests/$tag" \
    | grep -i '^docker-content-digest'
done
```

(or `skopeo inspect docker://docker.io/library/fedora:44`). Then replace the
`image@sha256:…` values in `.github/workflows/release.yml`, keeping the
`# tag` comment next to each, and run a dry run (**Actions → Release
packages → Run workflow**) before the next tag.

## Install

Instead of a package, you can install from a checkout with the script. It
installs for your user only and also handles the upgrades below.

```bash
git clone --branch main https://github.com/flybytech-prog/hearthwire-ai-companion.git
cd hearthwire-ai-companion
./scripts/install.sh --restart-plasma
```

The script first checks what Hearthwire needs. When you run it in a terminal
on Arch, it offers (y/N) to install anything missing with `sudo pacman`:
required Qt/KDE modules, Qt WebEngine for the Chat tab, and gocryptfs,
kdialog and fuse3 for Stay signed in; otherwise it prints the command to run.
Ollama is only described, since you choose the build for your graphics card.
It then removes the old AI Usage widget, helper, and cache if they are
present, installs the dependency-free Python helper into the user Python site,
installs or upgrades the plasmoid, the color app icon and the settings and
tab icons, and optionally
reloads Plasma.

Then right-click the panel, choose **Add Widgets…**, search for **Hearthwire**,
and add it. Settings does not open by itself; open it from the widget's
right-click menu when you want it. A widget carried over from
the previous name stays on the panel and isn't added again; see the upgrade
section below.

Manual installation remains available:

```bash
python3 -m pip install --user --break-system-packages .
kpackagetool6 -t Plasma/Applet -i plasmoid
mkdir -p ~/.local/share/icons/hicolor/scalable/apps
rm -f ~/.local/share/icons/hicolor/scalable/apps/hearthwire{,-settings-general,-settings-ai,-settings-chat}.svg
cp assets/hearthwire.svg assets/hearthwire-settings-{general,ai,chat}.svg ~/.local/share/icons/hicolor/scalable/apps/
```

Use `-u plasmoid` instead of `-i` when your own copy is already in
`~/.local/share/plasma/plasmoids` (a system package there doesn't count).
The app icon and the settings and tab icons are loaded from
`~/.local/share/icons/hicolor/scalable/apps/`, so copy them there too.

To delete saved chat sign-ins when you stop using Hearthwire, first lock the
encrypted folder in the Chat tab (or turn Stay signed in off), then run:

```bash
./scripts/install.sh --uninstall-web-data
```

It deletes the encrypted folder (with its KDE Wallet key, if you set that
up), the usage history of every widget and the list of http sites you
confirmed in the Chat tab if there is any, the notification
events file (`knotifications6/hearthwire.notifyrc`) and the icons
(`icons/hicolor/scalable/apps/hearthwire*.svg`, the four listed above) and
nothing else, and refuses while the folder is unlocked. A settings backup
file (`~/.config/hearthwire/settings-backup.json`) stays in place, and the
script says so; so does the backup's signing key
(`~/.local/share/hearthwire/backup-key`).

To remove a script install, for example to switch to a package, run
`./scripts/install.sh --remove-script-install` (see
[Install from a package](#install-from-a-package)). To remove a manual
installation by hand:

```bash
kpackagetool6 -t Plasma/Applet -r io.github.flybytechprog.hearthwire
python3 -m pip uninstall --break-system-packages hearthwire
rm -f ~/.local/share/icons/hicolor/scalable/apps/hearthwire{,-settings-general,-settings-ai,-settings-chat}.svg
rm -f ~/.local/share/knotifications6/hearthwire.notifyrc
```

When upgrading from AI Usage 2.x by hand, remove the old helper and widget
first, so the two never refresh the same sign-ins at once:

```bash
python3 -m pip uninstall --break-system-packages ai-usage-kde
kpackagetool6 -t Plasma/Applet -r com.bgn.aiusage
```

## Upgrading from Hearthwire 1.0.1 or earlier

Newer versions give every chat site its own profile. After the update, sign
in once more to each chat site: the old shared profile is not used again, and
with Stay signed in → Encrypted it is deleted inside the encrypted folder after
the next unlock. The Chat tab says so once (**Got it** hides it). Going back to
1.0.1 is harmless, but its chat sign-ins start empty too, and upgrading again
starts every chat site signed out once more (no account from before the
downgrade comes back). See
[Privacy](docs/privacy.md#one-profile-per-site-the-one-time-move).

## Upgrading from AI Usage 2.x

Hearthwire 1.0.0 is the renamed AI Usage 2.x. Run the installer once:

```bash
./scripts/install.sh --restart-plasma
```

It removes the old `com.bgn.aiusage` widget, the old `ai-usage-kde` Python
helper, and the old cache files in `$XDG_CACHE_HOME/ai-usage-kde`. After Plasma
reloads, remove the old widget's placeholder from your panel if it is still
there, then add **Hearthwire** once through **Add Widgets…**. Settings start
fresh because the widget has a new ID. Nothing needs to be re-authenticated:
Hearthwire reads the same provider sign-ins as before.

## Upgrading from Hearthside

Hearthwire is the new name of Hearthside. Your data moves over once, when
`scripts/install.sh` runs. Only the installer does this: after a manual `pip`
or `kpackagetool6` install nothing has moved, and the encrypted folder can't
be created or opened until the installer has run (the Chat tab says so).
The release packages don't do the move either, since a package never runs
anything as you: to switch to a package, run the installer once as below,
then remove its copy with `./scripts/install.sh --remove-script-install`,
then install the package. A script copy left in place hides the package.

What moves:

- **The encrypted folder**: `~/.local/share/hearthside` becomes
  `~/.local/share/hearthwire`, with your saved sign-ins and prompt library.
  It is renamed in place, never copied.
- **The KDE Wallet entry**, if you use Unlock with KDE Wallet: the key moves
  from the wallet folder `Hearthside` to `Hearthwire`. The old entry is removed
  only after the new one has really opened the encrypted folder.
- **Your notification choices**: `~/.config/hearthside.notifyrc` becomes
  `~/.config/hearthwire.notifyrc`.
- **The panel widget and its settings**: it keeps its place, its settings,
  its keyboard shortcut and its saved sign-ins.

The old helper, widget package, icons and notification events file are removed.
The Antigravity token cache is deleted rather than moved; it is rebuilt when
needed.

To upgrade:

1. Lock the encrypted folder in the Chat tab. While it is unlocked the
   installer stops before changing anything.
2. Update your checkout to the latest `main` and run:

   ```bash
   ./scripts/install.sh --restart-plasma
   ```

   Plasma stops for a moment and starts again.
3. If you use Unlock with KDE Wallet, KDE Wallet asks once whether to allow
   Hearthwire. Allow it. If the wallet is locked or you refuse, the passphrase
   still works, and running the installer again finishes moving the key.

The widget does **not** need re-adding.

Before it changes Plasma's widget configuration, the installer saves a copy
as `~/.config/plasma-org.kde.plasma.desktop-appletsrc.hearthside-backup`. The
next complete install deletes that copy automatically.

The wallet folder `Hearthside` stays behind empty. You may delete it by hand
in KWalletManager.

To go back, lock the encrypted folder and run:

```bash
./scripts/install.sh --rollback-hearthwire
```

That moves everything back to the old names and uninstalls Hearthwire (add
`--restart-plasma` if you don't want to be asked before Plasma stops).
It removes only your own copies of the helper and widget; an installed
package stays (remove it with your package manager). Then
check out the `hearthside-final` tag and run its `scripts/install.sh`.

## Helper CLI

```bash
hearthwire --json
hearthwire --providers=claude,codex
hearthwire --catalog
hearthwire --detect
```

The JSON v2 response includes the provider catalog, detected provider IDs,
status/failure classification, available metrics, quota windows, billing
usage, reset/retry times, and no credential data.

The Omarchy extras of the app run `--omarchy-setup` and `--agents-panel`; see
[Provider contracts](docs/provider-contracts.md#omarchy-extras-task-015).

The widget also runs the helper for the usage history (`--usage-history`)
and the settings backup (`--settings-backup`); see
[Provider contracts](docs/provider-contracts.md#usage-history-helper). Once at
start it runs `--install-info`, which says in fixed words whether a script
install hides the package
([Provider contracts](docs/provider-contracts.md#install-info-helper)).

## Requirements

- For the widget: KDE Plasma 6 and Qt 6, with the Qt Quick Shapes QML module for the usage
  ring (Arch: `qt6-declarative`; Fedora: usually `qt6-qtdeclarative`;
  Debian/Ubuntu: `qml6-module-qtquick-shapes`; package names may vary)
- Python 3.11 or newer; standard library only
- For the Hyprland / Omarchy app instead of Plasma: Hyprland, Qt 6.12 or newer
  (the prebuilt package; its source builds with Qt 6.8 or newer) and Qt
  WebEngine (see [Hyprland / Omarchy app](#hyprland--omarchy-app))
- `secret-tool` when a provider stores its session in Linux Secret Service
- For the Chat tab only: Qt WebEngine 6.8 or newer with its QML module
  (Arch: `qt6-webengine`; Fedora: `qt6-qtwebengine`; Debian/Ubuntu:
  `qml6-module-qtwebengine`; package names may vary). It also needs the Qt
  Quick Dialogs QML module, usually already installed with Plasma (Arch:
  `qt6-declarative`; Debian/Ubuntu: `qml6-module-qtquick-dialogs`). Without
  these the usage view works as before and the Chat tab explains what to
  install. Each open
  chat site uses roughly 200–500 MB of memory until Plasma restarts or you
  clear chat data.
- For the Ollama chat only: [Ollama](https://ollama.com) installed and
  running on this computer, with at least one model pulled. Qt WebEngine is
  not needed for it.
- For Stay signed in only: gocryptfs 2 (`sudo pacman -S --needed gocryptfs`
  on Arch), plus kdialog and fuse3, which are usually already installed with
  KDE. The Chat tab shows the install command if something is missing.

## Privacy

A usage refresh prints or caches no tokens, credential fingerprints, raw API
responses or local transcripts. Usage history is kept only if you turn it on:
then the percent used of each reading, one value per hour for 7 days, in
`~/.local/share/hearthwire/usage-history/`, one file per widget (only you
can read it). A settings
backup exists only if you export one; it names the chat sites and custom
addresses you use, but never holds sign-ins. Antigravity's derived access-token cache
is the only authentication cache created by Hearthwire; it is stored with mode
`0600` under `$XDG_CACHE_HOME/hearthwire` and keyed to a one-way refresh-token
fingerprint.

The Chat tab gives every chat site its own profile, so no site can use or
read another's sign-in (Chromium's browser, network and GPU processes, the
clipboard, Downloads and the network are still shared). It keeps cookies, sessions, and site data in
memory only, denies
every site permission (microphone, camera, screen sharing, notifications,
location, clipboard reading), asks before each download, asks before opening
an outside link in your browser (which may keep it in its history), and
never reads or scripts the pages. When a page moves to a site outside the one you chose, a
notice above it names the real host. Provider names, plans and errors, Ollama
replies and download names are shown as plain text, with hidden and control
characters made visible. The Chat tab's engine is Qt WebEngine (Chromium):
keep it updated and restart Plasma after it updates. Page console messages
are discarded. Custom chat addresses are stored in plain text in your Plasma
configuration file. With Stay signed in, sign-ins and site data are saved
only in your encrypted folder, in one folder per site; while it is unlocked,
programs running as you can read it. The Ollama chat keeps the conversation in memory only and sends
it over loopback to the Ollama server on this computer, which can read it
(see [Ollama](docs/privacy.md#ollama-built-in-chat)). The
[Chat tab privacy notes](docs/privacy.md#chat-tab) also list what it does not
protect against.

See [Privacy](docs/privacy.md) and
[Provider contracts](docs/provider-contracts.md).

## Security

Found a security problem? Please report it privately, not in a public issue:
see [SECURITY.md](SECURITY.md).

## Development

```bash
python -m venv .venv
source .venv/bin/activate
python -m pip install -e ".[test]"
QT_QPA_PLATFORM=offscreen python -m pytest
python3 -m compileall -q src
/usr/lib/qt6/bin/qmllint plasmoid/contents/ui/*.qml
QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qmltestrunner -input tests/qml
```

## Credits

Hearthwire began as a fork of
[AI Usage for KDE](https://github.com/burakgon/ai-usage-kde-widget) by Burak
([@burakgon](https://github.com/burakgon)), whose usage-meter widget and helper
are the foundation of the Usage tab. Thank you! The original MIT copyright
notice is kept in [LICENSE](LICENSE).

## License

[MIT](LICENSE)
