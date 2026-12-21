<p align="center">
  <img src="https://raw.githubusercontent.com/hthoene/soulshale/dev/docs/assets/logo.svg" width="96" alt="Soulshale logo">
</p>

<h1 align="center">Soulshale Voice</h1>

<p align="center">
  <b>Proximity voice chat for Soulshale.</b><br>
  A native Soulshale plugin for players with the Simple Voice Chat (2.6) or Plasmo Voice (2.x) mod.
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
  <a href="#features">Features</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#configuration">Configuration</a> ·
  <a href="#commands">Commands</a> ·
  <a href="#building-from-source">Building</a> ·
  <a href="https://github.com/hthoene/soulshale-voice/releases">Downloads</a>
</p>

Players with the [Simple Voice Chat](https://modrinth.com/plugin/simple-voice-chat) mod (2.6
versions, Fabric, NeoForge, Forge or Quilt) or the [Plasmo Voice](https://modrinth.com/plugin/plasmo-voice)
mod (2.x versions) hear the players around them, quieter with distance, whichever of the two mods
they use. Simple Voice Chat players can also talk in groups. Players without a mod play as usual. A server without this plugin has
no voice chat and spends nothing on it.

## Features

- **Proximity voice.** Players of the same world are heard within `max-distance` blocks,
  whispering players within `whisper-distance`. Other worlds and dimensions are never heard.
- **Groups.** Normal, open and isolated groups, optionally with a password (Simple Voice Chat).
- **Both mods together.** Simple Voice Chat and Plasmo Voice players use the same UDP port and
  hear each other; the voice is passed on as it is, never re-encoded.
- **Light.** One thread relays all voice packets without decoding them; each sound is written once
  and only encrypted per listener.
- **Secure.** Every player gets a random key over the game connection; voice packets are encrypted
  with it (AES-GCM for Simple Voice Chat, AES-CBC as Plasmo Voice expects), and a player's voice is only accepted from the address that
  proved the key. At most 120 voice packets per second per player.
- **Works behind proxies and NAT** with `host` (the address clients send their voice to).
- **Events for other plugins:** voice connected, disconnected and speaking (cancel to mute).
- **Audio for other plugins:** locational, entity and static channels with volume categories
  (`soulshale.audio`), heard by players of both mods; see [Plugin audio](#plugin-audio).
- **Sleep-safe:** the server may sleep with it loaded while nobody is online.

## Installation

1. Download `soulshale-<version>-mc<minecraft>-voice.soul` from the
   [releases](https://github.com/hthoene/soulshale-voice/releases) whose version matches your
   Soulshale server (tag `v<version>+mc<minecraft>`). One package holds the plugin for Linux
   (x86_64, arm64), Windows (x86_64) and macOS (arm64, x86_64).
   Releases start with Beta.35; through Beta.34 the package is in the
   [server release](https://github.com/hthoene/soulshale/releases).
2. Put it into the server's `plugins/` folder and restart the server. The log says
   `Voice chat (Simple Voice Chat 2.6 and Plasmo Voice 2.x clients) on UDP ...`.
3. Open UDP port **24454** (the default) in the firewall or router, next to the game's TCP port.
   In Docker publish it as UDP: `-p 24454:24454/udp`.

Plugins need `plugins.enabled` (on by default). On Linux the server starts `soulshale-gnu` for
them, which the server's release archive holds.

### Verify a download

Each release has `SHA256SUMS`, a keyless Sigstore signature of it and a build provenance
attestation:

```sh
sha256sum -c SHA256SUMS
cosign verify-blob --bundle SHA256SUMS.sigstore.json \
  --certificate-identity https://github.com/hthoene/soulshale-voice/.github/workflows/release.yml@refs/heads/main \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com SHA256SUMS
gh attestation verify soulshale-*-voice.soul --repo hthoene/soulshale-voice
```

## Configuration

`plugins/soulshale-voice/config.toml` is written with every key and its explanation on the first
start. Changes take effect after a restart. An environment variable `SOULSHALE_VOICE__<KEY>`
(`SOULSHALE_VOICE__PORT`, `SOULSHALE_VOICE__MAX_DISTANCE`, ...) wins over the file.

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

Proxies, the tunnel, NAT and everything else:
[voice chat guide](https://github.com/hthoene/soulshale/blob/dev/docs/voice.md).

The Simple Voice Chat and Plasmo Voice plugins of the Open Bukkit Layer serve the same mods: use
either them or this plugin, never both.

### Plasmo Voice

Plasmo Voice 2.x clients (protocol `plasmo:voice/v2`, tested with 2.2.1) connect to the same UDP
port. Their range is the proximity activation with the distances `whisper-distance` and
`max-distance`; a smaller distance chosen in the mod counts as whispering. Not bridged:

- Simple Voice Chat groups: Plasmo Voice players hear and are heard only by players outside a
  group or in open groups.
- Plasmo Voice addons (groups, broadcast, ...), stereo and server-side mutes of the Plasmo Voice
  plugin.
- Plasmo Voice's proxy plugin: behind a proxy, run this plugin on the game servers.

## Plugin audio

This plugin provides `soulshale.audio`: other plugins (native, WASM, or Paper plugins written for
Simple Voice Chat's API through the Open Bukkit Layer) play audio to voice players, for example
music from a jukebox. A channel is heard like a player's voice, quieter with distance, by players
with either mod who did not turn the voice chat off; Plasmo Voice players hear it as a source on
the line of its category. Queued frames go out one every 20 ms from the voice thread, at most a
minute per channel. The interface and its limits are described in the server's
`docs/plugins-providers.md` (section Audio). A minimal Rust plugin:

```rust
use soulshale_plugin::audio::{self, Channel, ChannelSpec};

let channel = Channel::open(&ChannelSpec::locational(world, [10.5, 64.5, 20.5]))?;
for frame in pcm.chunks_exact(audio::FRAME_SAMPLES) {
    channel.queue_pcm(frame)?; // 20 ms of 48 kHz mono 16-bit PCM each
}
```

## Commands

| Command | Who | What |
|---|---|---|
| `/voice`, `/voice status` | Operators (level 3), console | Whether the voice chat runs, its port, the traffic, and for every player with the mod whether it is connected, turned its voice off, and its group. |

## Building from source

```sh
cargo build --locked --release
```

The toolchain is pinned in `rust-toolchain.toml`; the plugin SDK `soulshale-plugin` is pinned to
a commit of [Soulshale](https://github.com/hthoene/soulshale) in `Cargo.toml`. Put `plugin.toml`
and the library from `target/release/` (`libsoulshale_voice.so`, `soulshale_voice.dll` or
`libsoulshale_voice.dylib`) into `plugins/soulshale-voice/` of the server folder.

## License

Licensed under the [Apache License, Version 2.0](LICENSE); see [NOTICE](NOTICE).

Soulshale is not an official Minecraft product and is not approved by or associated with Mojang
or Microsoft.
