# Security policy

Hearthwire reads the sign-ins of your AI tools to show your usage, and can keep
your chat sign-ins in an encrypted folder. Please report security problems
privately, so they can be fixed before they are public.

## Report a problem

Use **[Report a vulnerability](https://github.com/flybytech-prog/hearthwire-ai-companion/security/advisories/new)**
on this repository's Security page. You need a GitHub account. Only the
maintainer and the people added to the report can read it.

Please don't open a public issue or pull request for a security problem.

It helps to say:

- which version you use, and whether it is the Plasma widget or the Hyprland /
  Omarchy app;
- your distribution and how you installed Hearthwire;
- what happens, what you expected, and the steps to see it.

**Never send real tokens, cookies, passphrases or the contents of your
sign-in files.** Replace them with made-up values.

## What happens next

Hearthwire is maintained by one person in their free time, so there is no fixed
response time and no bug bounty. You get an answer in the report. If the
problem is confirmed, it is fixed in a new release, and an advisory is published
afterwards. You are credited if you want to be.

## Supported versions

Only the newest release gets security fixes. Please check that the problem is
still there in the [latest release](https://github.com/flybytech-prog/hearthwire-ai-companion/releases/latest).

## What belongs here

For example:

- a sign-in, chat sign-in, passphrase or saved prompt that another user, another
  program without the rights to it, or a website can read;
- a website in the Chat tab that gets out of its own profile or reaches files,
  other sites or the desktop;
- a file, backup or web page that makes Hearthwire run a command or write
  outside its own folders;
- a problem in the packages, the release files or their signatures.

Problems in the AI services themselves, in their command line tools, or in Qt
WebEngine belong to those projects. If Hearthwire makes such a problem worse,
report it here too.

How Hearthwire handles your data is described in
[docs/privacy.md](docs/privacy.md).
