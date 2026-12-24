# Security

## Reporting a problem

Please report a security problem privately, not in a public issue: on the repository's **Security** tab, choose **Report a vulnerability** (GitHub's private vulnerability reporting). Say what you did, what happened, and which version or commit you used. A small example that shows the problem helps most.

Please give us time to fix it before you write about it in public.

## In scope

Robora for Mac and the shared crates in this repository. For example:

- a file, a pack, a picture or a link that makes the app run code, read or write outside its own folder, or lose notes;
- the sync hub the Mac serves on the local network: its HTTP endpoints, pairing codes and tokens, and the names of pictures and files it takes;
- the tools the app gives the AI assistant: a way for them to reach what they shouldn't.

Problems in other people's code (`THIRD_PARTY.md`, and the Rust packages the app is built from) are best reported to them; tell us too if Robora makes them worse.

## Known limits

These are how the app works today. They are not reports we are waiting for.

- **Other programs under your macOS user account.** The library is an ordinary SQLite file with a folder of pictures and files and a folder of recordings beside it, in `~/Library/Application Support/`. None of it is encrypted. Any program that runs as you can read or change it, and a backup of your home folder holds an unencrypted copy. The app does not defend against that.
- **Sync on the local network.** It is off by default. When you turn it on, the Mac serves a hub on your local network, and a device pairs with a 6-digit code (good for 5 minutes and 5 wrong tries). Pairing with the code happens over plain HTTP, so someone on the same network at that moment can read the code and the token it returns, or get in between. Some devices then move to an encrypted connection, and others stay on plain HTTP, where their notes can be read or changed on the way. This is not finished: use Sync only on a network you trust.
