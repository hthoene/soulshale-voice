<p align="center">
  <img src="https://raw.githubusercontent.com/hthoene/soulshale/dev/docs/assets/logo.svg" width="96" alt="Soulshale logo">
</p>

<h1 align="center">Soulshale Voice</h1>

<p align="center">
  <b>Talk to the players around you.</b><br>
  A Soulshale plugin for players with the Simple Voice Chat or Plasmo Voice mod.
</p>

<p align="center">
  <a href="https://github.com/hthoene/soulshale-voice/actions/workflows/check.yml?query=branch%3Amain"><img src="https://img.shields.io/github/actions/workflow/status/hthoene/soulshale-voice/check.yml?branch=main&label=check&logo=github" alt="Check status on main"></a>
  <a href="https://github.com/hthoene/soulshale-voice/releases"><img src="https://img.shields.io/github/v/release/hthoene/soulshale-voice?include_prereleases&sort=semver&label=release" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Simple%20Voice%20Chat-2.6-62b47a" alt="Simple Voice Chat 2.6">
  <img src="https://img.shields.io/badge/Plasmo%20Voice-2.x-62b47a" alt="Plasmo Voice 2.x">
  <img src="https://img.shields.io/badge/plugin%20API-1.0-dea584" alt="Plugin API 1.0">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/hthoene/soulshale-voice?color=blue" alt="License: Apache 2.0"></a>
</p>

<p align="center">
  <a href="https://github.com/hthoene/soulshale"><img src="https://img.shields.io/badge/server-Soulshale-e2ac3f" alt="Soulshale"></a>
  <a href="https://docs.soulshale.org"><img src="https://img.shields.io/badge/docs-docs.soulshale.org-e2ac3f" alt="Documentation"></a>
  <a href="https://discord.soulshale.org"><img src="https://img.shields.io/badge/Discord-join-5865f2?logo=discord&logoColor=white" alt="Discord"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#who-hears-whom">Who hears whom</a> ·
  <a href="#settings">Settings</a> ·
  <a href="#for-plugin-authors">For plugin authors</a> ·
  <a href="https://github.com/hthoene/soulshale-voice/releases">Downloads</a>
</p>

Players hear the players near them, quieter with distance. It does not matter which of the two mods they
use: they hear each other. Players without a mod play as usual.

## Install

Players need **one** of these mods:

| Mod | Version |
|---|---|
| [Simple Voice Chat](https://modrinth.com/plugin/simple-voice-chat) | 2.6 |
| [Plasmo Voice](https://modrinth.com/plugin/plasmo-voice) | 2.x |

1. Download the `.soul` file from the [releases](https://github.com/hthoene/soulshale-voice/releases). **Take the
   release with the same version as your server**; `/soulshale version` shows it. One file works on Linux,
   Windows and macOS (64-bit).
2. Put it into the `plugins/` folder of your server and restart the server.
3. Open **UDP port 24454** in your firewall or router. In Docker, publish it with `-p 24454:24454/udp`.

**It works when** the console says `Voice chat (Simple Voice Chat 2.6 and Plasmo Voice 2.x clients) on UDP`
and `/voice` lists your player as connected. `/voice` is for operators (level 3) and the console.

## Who hears whom

- You hear players in the same world up to 48 blocks away, and whispering players up to 24 blocks.
- With Simple Voice Chat, players can make groups, with a password if they like.
- Players with Plasmo Voice hear players who are in no group or in an open group.

Do not run this plugin together with the Java plugins of Simple Voice Chat or Plasmo Voice. Use one or the
other.

## Settings

The first start writes `plugins/soulshale-voice/config.toml`, where every setting is explained. Change what you
need and restart the server. An environment variable `SOULSHALE_VOICE__<KEY>` (for example `SOULSHALE_VOICE__PORT`) wins over the file.

<details>
<summary>All settings</summary>

| Key | Default | What |
|---|---|---|
| `port` | `24454` | UDP port; `-1` = the game port. Must not be Bedrock's UDP port. |
| `bind-address` | empty | Address to bind; empty = `server-ip`, `*` = all addresses. |
| `host` | empty | Address clients send their voice to (`host` or `host:port`); empty = the address they joined with. |
| `max-distance` | `48` | How far players are heard, in blocks (1 to 1000). |
| `whisper-distance` | `24` | How far whispering players are heard, in blocks (1 to 1000). |
| `groups` | `true` | Players may create and join groups. |
| `codec` | `voip` | Opus mode of the clients: `voip`, `audio` or `restricted-lowdelay`. |
| `mtu` | `1024` | Largest voice packet a client sends, in bytes (256 to 10000). |
| `keep-alive` | `1000` | Milliseconds between keep-alives (1000 to 10000). |
| `allow-recording` | `true` | Clients may record the voice chat. |
| `spectator-interaction` | `false` | Spectators are heard by the players around them. |
| `plasmo` | `true` | Players with the Plasmo Voice mod may join the voice chat too. |
| `chat.name` | `Voice` | Name in front of the plugin's messages; empty = none. |
| `chat.accent`, `chat.marks`, `chat.text`, `chat.values`, `chat.errors` | `#e6b04a`, `dark_gray`, `gray`, `white`, `red` | Colours of the messages: a name of the game or `#rrggbb`. |

</details>

**In the browser:** with a panel such as [SoulPanel](https://github.com/hthoene/SoulPanel) you change the
settings on a page, with the explanation of each one beside it. The port and the addresses are shown there, but can only be changed in `config.toml`. They are written to `config.toml` and count
after a restart. Without a panel nothing changes.

## AI agents

An AI agent can read and change the settings for you. You need a plugin that connects AI agents to your
server; it finds these functions by itself:

| Function | What | Kind |
|---|---|---|
| `get_status` | Whether the voice chat runs and who is connected | reads, locked |
| `get_settings` | The settings | reads |
| `change_settings` | Changes settings | changes |

The functions never tell an address or who is in a group with whom. The port and the addresses can only be
changed in the file.

Changed settings are written to `config.toml` with the limits of the table above and count after a
restart.

`get_status` and `change_settings` are locked for WebAssembly plugins until you allow them:
`/wasm grant <plugin> plugins.call.soulshale-voice:tools`. Native and Paper plugins can always call them.

## For plugin authors

This plugin provides `soulshale.audio`: other plugins (native, WebAssembly, or Java plugins written for
Simple Voice Chat's API through the Open Bukkit Layer) play audio to voice players, for example
music from a jukebox. A channel is heard like a player's voice, quieter with distance, by players
with either mod who did not turn the voice chat off; Plasmo Voice players hear it as a source on
the line of its category. Queued frames go out one every 20 ms from the voice thread, at most a
minute per channel. The interface and its limits are in the
[provider reference](https://github.com/hthoene/soulshale/blob/main/docs/plugins-providers.md). A minimal Rust plugin:

```rust
use soulshale_plugin::audio::{self, Channel, ChannelSpec};

let channel = Channel::open(&ChannelSpec::locational(world, [10.5, 64.5, 20.5]))?;
for frame in pcm.chunks_exact(audio::FRAME_SAMPLES) {
    channel.queue_pcm(frame)?; // 20 ms of 48 kHz mono 16-bit PCM each
}
```

The plugin also tells other plugins when a player connects, disconnects or speaks. Cancel the speaking
event to mute a player.

## More

- [Guide: set up voice chat](https://docs.soulshale.org/commands/voice-chat)
- [Technical reference: proxies, tunnel and NAT](https://github.com/hthoene/soulshale/blob/main/docs/voice.md)
- Questions: [Discord](https://discord.soulshale.org)
- Problems: [issues](https://github.com/hthoene/soulshale-voice/issues)

<details>
<summary>Check a download</summary>

Each release has the checksums `SHA256SUMS`, a Sigstore signature of them and a build provenance attestation:

```sh
sha256sum -c SHA256SUMS
cosign verify-blob --bundle SHA256SUMS.sigstore.json \
  --certificate-identity https://github.com/hthoene/soulshale-voice/.github/workflows/release.yml@refs/heads/main \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com SHA256SUMS
gh attestation verify soulshale-*-voice.soul --repo hthoene/soulshale-voice
```

</details>

<details>
<summary>Build it yourself</summary>

```sh
cargo build --locked --release
```

The toolchain is pinned in `rust-toolchain.toml`; the plugin SDK `soulshale-plugin` is pinned to
a commit of [Soulshale](https://github.com/hthoene/soulshale) in `Cargo.toml`. Put `plugin.toml`
and the library from `target/release/` (`libsoulshale_voice.so`, `soulshale_voice.dll` or
`libsoulshale_voice.dylib`) into `plugins/soulshale-voice/` of the server folder.

</details>

## License

Licensed under the [Apache License, Version 2.0](LICENSE); see [NOTICE](NOTICE).

Soulshale is not an official Minecraft product and is not approved by or associated with Mojang
or Microsoft.
