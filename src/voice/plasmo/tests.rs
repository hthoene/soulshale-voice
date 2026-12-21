//! The Plasmo Voice protocol against packets the mod's own classes wrote (2.2.1, with the audio
//! key [`KEY`] and the secret [`SECRET`]), and the server's packets as those classes read them.

use super::crypt::{self, AudioKey};
use super::wire::{self, Serverbound, UdpIn};
use crate::voice::tests::FakeLink;
use std::time::{Duration, Instant};

const SECRET: u128 = 0x0f1e2d3c_4b5a_6978_8796_a5b4c3d2e1f0;
const SOURCE: u128 = 0x11111111_2222_4333_8444_555555555555;
const PLAYER: u128 = 0x0a0b0c0d_0e0f_4a1b_8c2d_3e4f5a6b7c8d;
const KEY: [u8; 16] = [
    3, 10, 17, 24, 31, 38, 45, 52, 59, 66, 73, 80, 87, 94, 101, 108,
];
/// A 1024-bit RSA private key (PKCS#1 DER) of a test client.
const CLIENT_KEY: &str = "3082025c0201000281810095e3d053d7b5f4f992e1139a8bd643777267572488a906fe6825f7dd860579aa8c\
     89db594b29b6de7591c04f46b336fc4fe7d52725c63194f24d738dc5a2f79faf7b86840a8b581a2ba74f20a5\
     9cdedde3f2325ed0a1930189524f7f0544e9aa604671fa8378846de6c28ecf42864071a7c5b07ae2ac318c7a\
     152a5f30a6cdf1020301000102818100858e2f0375f2586cc4b62e7c875b0c547328a75a1336e0d770bf5c03\
     13b6ef38caeecef6da6539df304d0558ddfb33e44fe29767c15dbeb223d065450eb3ee050b06099efc432e9a\
     6f23d3b4fa24f572dd0cf6414fa927f6fe62c23264a7d2f11c9c0795413501317c915864dfe9f37306b9945a\
     b969a887764fc64a4463c5c1024100c49152cdbf0cfd5b40fa1c56210af6534247853d8581294c0acacdda4b\
     e87475e7bbe2ba72c6830fb53d9a7bd32eb4efef341d39e1222c93769845782b82d2c9024100c3358cdf5c18\
     454d1d7e775fcf20bae4728a47145eb76499dc5afd4750f0707bd6c4db37df5ff9ca5423d9b14a0eaeacbd62\
     4a2b0109a63461b059a4607acde902406ff40ce31de2fa11952a5e2537e09476cb130cf2032d9325ba27d3a2\
     770547ff3722ad795f916c67efe3cc2ea612bdfec1903eed0e2a7694ee40bfa037b7e4f1024051e1074ab4d5\
     55542837e0986647c33c8932a8e7c966c122ac43da12ecc73d57245983dde6aada1a5cba80d815491d494552\
     91eb81ceeb50f35cc5ece5aefce902407549b1f576fce8ccccbdd665d8d4cba9d2c8f226ed1750deafce0c00\
     937d4fdf6b97f6a26ece1522f1b25dd6a5613a316e966105fb5e15e72bec043aeea9cfda";
/// A fixed time for the datagram headers.
const TIME: i64 = 1_766_000_000_000;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn to_hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[test]
fn decodes_the_mods_plugin_messages() {
    let d = |h: &str| Serverbound::decode(&hex(h));
    assert_eq!(
        d("0a0100000632362e342e310005322e322e3100000003010203"),
        Some(Serverbound::PlayerInfo {
            voice_disabled: true,
            microphone_muted: false,
            minecraft_version: "26.4.1".into(),
            version: "2.2.1".into(),
            public_key: vec![1, 2, 3],
        })
    );
    assert_eq!(
        d("0b0001"),
        Some(Serverbound::PlayerState {
            voice_disabled: false,
            microphone_muted: true
        })
    );
    assert_eq!(
        d("0c000000000000002a4aec07bad10933459a0a92022a116cd00010"),
        Some(Serverbound::AudioEnd {
            sequence: 42,
            activation: wire::PROXIMITY_ACTIVATION,
            distance: 16
        })
    );
    assert_eq!(
        d("0f11111111222243338444555555555555"),
        Some(Serverbound::SourceInfoRequest { source: SOURCE })
    );
    assert_eq!(
        d("05000564655f6465"),
        Some(Serverbound::LanguageRequest {
            language: "de_de".into()
        })
    );
    assert_eq!(
        d("0d000000014aec07bad10933459a0a92022a116cd000000018"),
        Some(Serverbound::ActivationDistances)
    );
    // Trailing bytes, truncated bodies, clientbound ids and oversized keys are rejected.
    assert_eq!(d("0b000100"), None);
    assert_eq!(d("0b00"), None);
    assert_eq!(d("02"), None);
    assert_eq!(d("0a0100000632362e342e310005322e322e3100000801"), None);
    assert_eq!(d("0a0100000632362e342e310005322e322e31ffffffff01"), None);
}

#[test]
fn decodes_the_mods_datagrams() {
    let ping = hex(
        "4e9004e9010f1e2d3c4b5a69788796a5b4c3d2e1f0000001a2994ae47b000001a2994ae477000d766f696365\
         2e6578616d706c655f86",
    );
    assert_eq!(wire::decode_datagram(&ping), Some((SECRET, UdpIn::Ping)));
    let ping = hex("4e9004e9010f1e2d3c4b5a69788796a5b4c3d2e1f0000001a2994ae47b000001a2994ae47b");
    assert_eq!(wire::decode_datagram(&ping), Some((SECRET, UdpIn::Ping)));
    let audio = hex(
        "4e9004e9020f1e2d3c4b5a69788796a5b4c3d2e1f0000001a2994ae49f000000000000000700000020f05b16\
         083fc53ab8fb87b03ffdf53b23008382f0baad289fb62ec004cf8b5a9d4aec07bad10933459a0a92022a116c\
         d0001800",
    );
    let Some((
        secret,
        UdpIn::Audio {
            sequence,
            data,
            activation,
            distance,
        },
    )) = wire::decode_datagram(&audio)
    else {
        panic!("no audio packet");
    };
    assert_eq!(
        (secret, sequence, activation, distance),
        (SECRET, 7, wire::PROXIMITY_ACTIVATION, 24)
    );
    let mut opus = Vec::new();
    assert!(AudioKey::new(KEY).decrypt(data, &mut opus));
    assert_eq!(opus, [9, 8, 7, 6, 5]);
    // Another key does not open it; a wrong magic or a clientbound kind is no datagram.
    assert!(!AudioKey::new([0; 16]).decrypt(data, &mut opus) || opus != [9, 8, 7, 6, 5]);
    let mut bad = ping.clone();
    bad[0] = 0x4f;
    assert_eq!(wire::decode_datagram(&bad), None);
    let mut bad = ping;
    bad[4] = wire::udp::SOURCE_AUDIO;
    assert_eq!(wire::decode_datagram(&bad), None);
}

/// The server's packets as the mod's own classes read them back (the interop harness decoded
/// each with `PacketTcpCodec`/`PacketUdpCodec` and the frame with its `AesEncryption` and
/// [`KEY`]): the connection to `voice.example:24454`, the settings (distances 24 and 48, `VOIP`,
/// mtu 1024), the language, the player list, update and disconnect, the source info and end,
/// a ping and a frame `[9, 8, 7]`.
const VERIFIED: [(&str, &str); 11] = [
    (
        "tcp_connection",
        "010f1e2d3c4b5a69788796a5b4c3d2e1f0000d766f6963652e6578616d706c6500005f86",
    ),
    (
        "tcp_config",
        "03111111112222433384445555555555550000bb80000004000100046f7075730000000200046d6f64650004\
         564f495000076269747261746500052d313030300100144145532f4342432f504b43533550616464696e6700\
         0001000707070707070707070707070707070707070707070707070707070707070707070707070707070707\
         0707070707070707070707070707070707070707070707070707070707070707070707070707070707070707\
         0707070707070707070707070707070707070707070707070707070707070707070707070707070707070707\
         0707070707070707070707070707070707070707070707070707070707070707070707070707070707070707\
         0707070707070707070707070707070707070707070707070707070707070707070707070707070707070707\
         0707070707070707070707070707070707070707070707070707070707070707070707070707070000000100\
         0970726f78696d697479001770762e61637469766174696f6e2e70726f78696d6974790026706c61736d6f76\
         6f6963653a74657874757265732f69636f6e732f737065616b65722e706e673ff00000000000000000000100\
         00000001000970726f78696d697479001770762e61637469766174696f6e2e70726f78696d6974790029706c\
         61736d6f766f6963653a74657874757265732f69636f6e732f6d6963726f70686f6e652e706e670000000200\
         0000180000003000000030010100000000000100000001001070762e616c6c6f775f6672656563616d010000\
         0000000000000000000000000000000000000000000000000000",
    ),
    (
        "tcp_language",
        "06000564655f646500000001001770762e61637469766174696f6e2e70726f78696d697479000950726f7869\
         6d697479",
    ),
    (
        "tcp_player_list",
        "07000000020a0b0c0d0e0f4a1b8c2d3e4f5a6b7c8d0004416c65780000010f1e2d3c4b5a69788796a5b4c3d2\
         e1f000055374657665000100",
    ),
    (
        "tcp_player_update",
        "080a0b0c0d0e0f4a1b8c2d3e4f5a6b7c8d0004416c6578000001",
    ),
    (
        "tcp_player_disconnect",
        "090a0b0c0d0e0f4a1b8c2d3e4f5a6b7c8d",
    ),
    (
        "tcp_source_info",
        "100006504c41594552000b706c61736d6f766f6963651111111122224333844455555555555500010100046f\
         7075730000000000d9392647f6b2332d9adf30a6400828d601000000000a0b0c0d0e0f4a1b8c2d3e4f5a6b7c\
         8d0004416c6578000001",
    ),
    (
        "tcp_source_end",
        "12111111112222433384445555555555550000000000000063",
    ),
    (
        "udp_ping",
        "4e9004e9010f1e2d3c4b5a69788796a5b4c3d2e1f00000019b2dcd7c000000019b2dcd7c00",
    ),
    (
        "udp_source_audio",
        "4e9004e9030f1e2d3c4b5a69788796a5b4c3d2e1f00000019b2dcd7c00000000000000006300000020380447\
         75ee6c06038a958b53e8dc64eea6495266cd033b5a00a7f775133ed057111111112222433384445555555555\
         55010030",
    ),
    (
        "aes_frame",
        "38044775ee6c06038a958b53e8dc64eea6495266cd033b5a00a7f775133ed057",
    ),
];

/// The server's packets, the frame encrypted with a fixed nonce.
fn encodings() -> Vec<(&'static str, String)> {
    let alex = wire::PlayerInfo {
        player: PLAYER,
        name: "Alex",
        voice_disabled: false,
        microphone_muted: true,
    };
    let steve = wire::PlayerInfo {
        player: SECRET,
        name: "Steve",
        voice_disabled: true,
        microphone_muted: false,
    };
    let config = wire::Config {
        server_id: SOURCE,
        sample_rate: 48_000,
        mtu: 1024,
        opus_mode: "VOIP",
        encrypted_key: &[7; 256],
        distances: &[24, 48],
        default_distance: 48,
    };
    let key = AudioKey::new(KEY);
    let mut frame = Vec::new();
    assert!(key.encrypt(&[9, 8, 7], [1; 12], &mut frame));
    let mut ping = Vec::new();
    wire::ping(&mut ping, SECRET, TIME);
    let mut audio = Vec::new();
    wire::source_audio(
        &mut audio,
        &wire::SourceAudio {
            secret: SECRET,
            time: TIME,
            sequence: 99,
            data: &frame,
            source: SOURCE,
            state: 1,
            distance: 48,
        },
    );
    vec![
        (
            "tcp_connection",
            to_hex(&wire::connection(SECRET, "voice.example", 24454)),
        ),
        ("tcp_config", to_hex(&wire::config(&config))),
        ("tcp_language", to_hex(&wire::language("de_de"))),
        (
            "tcp_player_list",
            to_hex(&wire::player_list([alex, steve].into_iter())),
        ),
        (
            "tcp_player_update",
            to_hex(&wire::player_info_update(&alex)),
        ),
        (
            "tcp_player_disconnect",
            to_hex(&wire::player_disconnect(PLAYER)),
        ),
        (
            "tcp_source_info",
            to_hex(&wire::source_info(SOURCE, 1, &alex)),
        ),
        (
            "tcp_source_end",
            to_hex(&wire::source_audio_end(SOURCE, 99)),
        ),
        ("udp_ping", to_hex(&ping)),
        ("udp_source_audio", to_hex(&audio)),
        ("aes_frame", to_hex(&frame)),
    ]
}

#[test]
fn writes_what_the_mod_reads() {
    let out = encodings();
    assert_eq!(out.len(), VERIFIED.len());
    for ((name, got), (want_name, want)) in out.iter().zip(VERIFIED) {
        assert_eq!((*name, got.as_str()), (want_name, want));
    }
}

/// Prints the server's encodings for the interop harness (`cargo test -- --ignored`), with the
/// audio key sealed for the harness's public key (`PLASMO_RSA_PUBLIC`, hex DER).
#[test]
#[ignore = "produces input for the interop harness"]
fn print_for_harness() {
    for (name, hex) in encodings() {
        println!("{name} {hex}");
    }
    if let Ok(public) = std::env::var("PLASMO_RSA_PUBLIC") {
        let sealed = crypt::seal_key(&hex(&public), &KEY).unwrap();
        println!("rsa_key {}", to_hex(&sealed));
    }
}

/// The audio key reaches the client: sealed for its public key, opened with its private key.
#[test]
fn seals_the_key_for_the_client() {
    use rsa::pkcs1::DecodeRsaPrivateKey;
    use rsa::pkcs8::EncodePublicKey;
    let private = rsa::PrivateKey::from_pkcs1_der(&hex(CLIENT_KEY)).unwrap();
    let public = rsa::PublicKey::from(&private).to_public_key_der().unwrap();
    assert!(crypt::valid_public_key(public.as_bytes()));
    let sealed = crypt::seal_key(public.as_bytes(), &KEY).unwrap();
    assert_eq!(private.pkcs1v15_decrypt(&sealed).unwrap(), KEY);
    assert!(crypt::seal_key(&[0x30, 0x03, 0x02, 0x01, 0x01], &KEY).is_none());
}

#[test]
fn frames_round_trip_with_fresh_ivs() {
    let key = AudioKey::new(KEY);
    let (mut a, mut b, mut plain) = (Vec::new(), Vec::new(), Vec::new());
    for len in [0usize, 1, 15, 16, 17, 200] {
        let opus: Vec<u8> = (0..len).map(|i| i as u8).collect();
        assert!(key.encrypt(&opus, [1; 12], &mut a));
        assert!(key.encrypt(&opus, [2; 12], &mut b));
        assert_ne!(a[..16], b[..16]);
        assert_eq!(a.len() % 16, 0);
        assert!(key.decrypt(&a, &mut plain));
        assert_eq!(plain, opus);
    }
    // Truncated frames and frames off the block size are refused.
    assert!(!key.decrypt(&a[..16], &mut plain));
    assert!(!key.decrypt(&a[..a.len() - 1], &mut plain));
}

#[test]
fn splits_the_host() {
    assert_eq!(super::split_host("", 24454), ("0.0.0.0".into(), 24454));
    assert_eq!(
        super::split_host("voice.example", 24454),
        ("voice.example".into(), 24454)
    );
    assert_eq!(
        super::split_host("voice.example:30001", 24454),
        ("voice.example".into(), 30001)
    );
    assert_eq!(
        super::split_host("[2001:db8::1]:30001", 24454),
        ("2001:db8::1".into(), 30001)
    );
    assert_eq!(
        super::split_host("2001:db8::1", 1),
        ("2001:db8::1".into(), 1)
    );
}

/// What plugins saw: connections and speaking, and whether they mute everybody.
#[derive(Default)]
struct Hooks {
    events: std::sync::Mutex<Vec<(&'static str, u128, bool)>>,
    mute: std::sync::atomic::AtomicBool,
}

impl crate::voice::VoiceHooks for Hooks {
    fn connected(&self, player: u128) {
        self.events
            .lock()
            .unwrap()
            .push(("connected", player, false));
    }
    fn disconnected(&self, player: u128) {
        self.events
            .lock()
            .unwrap()
            .push(("disconnected", player, false));
    }
    fn speak(&self, player: u128, whispering: bool) -> bool {
        self.events
            .lock()
            .unwrap()
            .push(("speak", player, whispering));
        !self.mute.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// The last packet of kind `id` the voice thread sent `link` on the Plasmo channel, waiting up
/// to five seconds for it.
fn plasmo_sent(link: &FakeLink, id: u8) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let sent = link.sent.lock().unwrap().clone();
        let found = sent
            .iter()
            .rev()
            .find(|(c, d)| *c == wire::CHANNEL && d.first() == Some(&id));
        if let Some((_, d)) = found {
            return d.clone();
        }
        assert!(Instant::now() < deadline, "no Plasmo packet {id}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A test client with the Plasmo Voice mod: its socket, secret and audio key.
struct PlasmoClient {
    socket: std::net::UdpSocket,
    secret: u128,
    key: AudioKey,
    server: std::net::SocketAddr,
}

impl PlasmoClient {
    /// A datagram as the mod writes it.
    fn send(&self, kind: u8, body: &[u8]) {
        let mut d = wire::MAGIC.to_vec();
        d.push(kind);
        d.extend_from_slice(&self.secret.to_be_bytes());
        d.extend_from_slice(&TIME.to_be_bytes());
        d.extend_from_slice(body);
        self.socket.send_to(&d, self.server).unwrap();
    }

    fn talk(&self, opus: &[u8], sequence: i64, distance: i16) {
        let mut frame = Vec::new();
        assert!(self.key.encrypt(opus, [sequence as u8; 12], &mut frame));
        let mut body = sequence.to_be_bytes().to_vec();
        body.extend_from_slice(&(frame.len() as i32).to_be_bytes());
        body.extend_from_slice(&frame);
        body.extend_from_slice(&wire::PROXIMITY_ACTIVATION.to_be_bytes());
        body.extend_from_slice(&distance.to_be_bytes());
        body.push(0);
        self.send(wire::udp::PLAYER_AUDIO, &body);
    }

    /// The voice frames received (source, Opus, distance) until none comes for a while; pings
    /// left out.
    fn heard(&self) -> Vec<(u128, Vec<u8>, i16)> {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok((n, _)) = self.socket.recv_from(&mut buf) {
            let d = &buf[..n];
            assert_eq!(d[..4], wire::MAGIC);
            assert_eq!(
                u128::from_be_bytes(d[5..21].try_into().unwrap()),
                self.secret
            );
            if d[4] != wire::udp::SOURCE_AUDIO {
                continue;
            }
            let len = i32::from_be_bytes(d[37..41].try_into().unwrap()) as usize;
            let rest = &d[41 + len..];
            let mut opus = Vec::new();
            assert!(self.key.decrypt(&d[41..41 + len], &mut opus));
            let source = u128::from_be_bytes(rest[..16].try_into().unwrap());
            assert_eq!(rest[16], 1, "the source state");
            out.push((source, opus, i16::from_be_bytes([rest[17], rest[18]])));
        }
        out
    }
}

/// The handshake of a Plasmo client: registers the channel, answers the info request with its
/// public key, pings the voice port and opens the audio key of its settings.
fn plasmo_connect(voice: &crate::voice::Voice, uuid: u128, link: &FakeLink) -> PlasmoClient {
    use rsa::pkcs1::DecodeRsaPrivateKey;
    use rsa::pkcs8::EncodePublicKey;
    voice.message(uuid, crate::voice::REGISTER, b"fabric:x\0plasmo:voice/v2");
    assert_eq!(plasmo_sent(link, wire::tcp::PLAYER_INFO_REQUEST), [2]);
    let private = rsa::PrivateKey::from_pkcs1_der(&hex(CLIENT_KEY)).unwrap();
    let public = rsa::PublicKey::from(&private).to_public_key_der().unwrap();
    let mut info = hex("0a0000000632362e342e310005322e322e31");
    info.extend_from_slice(&(public.as_bytes().len() as i32).to_be_bytes());
    info.extend_from_slice(public.as_bytes());
    voice.message(uuid, wire::CHANNEL, &info);
    let connection = plasmo_sent(link, wire::tcp::CONNECTION);
    let secret = u128::from_be_bytes(connection[1..17].try_into().unwrap());
    assert_eq!(&connection[17..26], b"\0\x070.0.0.0");
    let port = i32::from_be_bytes(connection[26..30].try_into().unwrap());
    assert_eq!(port, i32::from(voice.port()));
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    socket
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    let mut c = PlasmoClient {
        socket,
        secret,
        key: AudioKey::new([0; 16]),
        server: std::net::SocketAddr::from(([127, 0, 0, 1], voice.port())),
    };
    c.send(wire::udp::PING, &TIME.to_be_bytes());
    let config = plasmo_sent(link, wire::tcp::CONFIG);
    // The sealed key: after the id, server id, rates, codec and algorithm name.
    let at = config
        .windows(wire::ENCRYPTION.len())
        .position(|w| w == wire::ENCRYPTION.as_bytes())
        .unwrap()
        + wire::ENCRYPTION.len();
    let n = i32::from_be_bytes(config[at..at + 4].try_into().unwrap()) as usize;
    let key = private
        .pkcs1v15_decrypt(&config[at + 4..at + 4 + n])
        .unwrap();
    c.key = AudioKey::new(key.try_into().unwrap());
    let mut pong = [0u8; 64];
    let (n, _) = c.socket.recv_from(&mut pong).unwrap();
    assert_eq!(
        pong[4],
        wire::udp::PING,
        "the server answers the first ping"
    );
    assert_eq!(n, 37);
    c
}

/// Plasmo and Simple Voice Chat players in range hear each other, in either direction and
/// among themselves; one far away does not, and the voice events fire for Plasmo players.
#[test]
fn plasmo_and_simple_voice_chat_players_hear_each_other() {
    use crate::voice::tests::{connect, link};
    use crate::voice::{Voice, VoiceSettings, wire as svc};
    use std::sync::Arc;
    let hooks = Arc::new(Hooks::default());
    let voice = Voice::start(
        VoiceSettings {
            bind: "127.0.0.1:0".parse().unwrap(),
            announced_port: 0,
            host: String::new(),
            max_distance: 48.0,
            whisper_distance: 24.0,
            groups: true,
            codec: 0,
            mtu: 1024,
            keep_alive_ms: 1000,
            allow_recording: true,
            spectator_interaction: false,
            plasmo: true,
            plasmo_server_id: SOURCE,
        },
        Arc::clone(&hooks) as _,
    )
    .unwrap();
    // 1 and 3 have Simple Voice Chat, 2 and 4 Plasmo Voice; 3 is far away.
    let links = [link(0, 0.0), link(0, 10.0), link(0, 100.0), link(0, 20.0)];
    for (i, l) in links.iter().enumerate() {
        voice.join(i as u128 + 1, format!("p{i}"), Arc::clone(l) as _);
    }
    // In a world: the clients get the channels.
    std::thread::sleep(Duration::from_millis(120));
    let mut alex = connect(&voice, 1, &links[0]);
    let pia = plasmo_connect(&voice, 2, &links[1]);
    let far = connect(&voice, 3, &links[2]);
    let paul = plasmo_connect(&voice, 4, &links[3]);
    assert!(
        hooks
            .events
            .lock()
            .unwrap()
            .contains(&("connected", 2, false))
    );
    let list = plasmo_sent(&links[3], wire::tcp::PLAYER_LIST);
    assert_eq!(list[1..5], 4i32.to_be_bytes(), "every voice player");
    let svc_server = std::net::SocketAddr::from(([127, 0, 0, 1], voice.port()));

    // A Simple Voice Chat player talks: the Plasmo players in range get its frame under its
    // source, and its info first.
    let mut mic = vec![svc::udp::MIC, 3, 0xAA, 0xBB, 0xCC];
    mic.extend_from_slice(&5i64.to_be_bytes());
    mic.push(0);
    alex.send(&mic, svc_server);
    let heard = pia.heard();
    assert_eq!(heard.len(), 1);
    let (source, opus, distance) = &heard[0];
    assert_eq!((opus.as_slice(), *distance), (&[0xAA, 0xBB, 0xCC][..], 48));
    let info = plasmo_sent(&links[1], wire::tcp::SOURCE_INFO);
    assert_eq!(info[1..9], *b"\0\x06PLAYER");
    assert!(info.windows(16).any(|w| w == source.to_be_bytes()));
    assert!(info.windows(16).any(|w| w == 1u128.to_be_bytes()));
    assert_eq!(paul.heard().len(), 1);
    assert_eq!(far.drain(), Vec::<Vec<u8>>::new());

    // A Plasmo player talks: the Simple Voice Chat player in range hears its Opus frame, the
    // other Plasmo player too; at the short distance it whispers.
    pia.talk(&[1, 2, 3, 4], 9, 48);
    let got = alex.drain();
    assert_eq!(got.len(), 1);
    let p = &got[0];
    assert_eq!(p[0], svc::udp::PLAYER_SOUND);
    assert_eq!(u128::from_be_bytes(p[1..17].try_into().unwrap()), 2);
    assert_eq!(p[33..38], [4, 1, 2, 3, 4]);
    assert_eq!(i64::from_be_bytes(p[38..46].try_into().unwrap()), 9);
    assert_eq!(f32::from_be_bytes(p[46..50].try_into().unwrap()), 48.0);
    assert_eq!(p[50], 0);
    let paul_heard = paul.heard();
    assert_eq!(paul_heard.len(), 1);
    assert_eq!(paul_heard[0].1, [1, 2, 3, 4]);
    assert_eq!(far.drain(), Vec::<Vec<u8>>::new());
    pia.talk(&[5], 10, 24);
    let got = alex.drain();
    assert_eq!(got[0][33..35], [1, 5]);
    assert_eq!(
        (
            got[0][47],
            f32::from_be_bytes(got[0][43..47].try_into().unwrap())
        ),
        (1, 24.0)
    );
    assert!(hooks.events.lock().unwrap().contains(&("speak", 2, true)));
    assert_eq!(paul.heard()[0].2, 24);

    // A frame from another address with a valid secret is not taken.
    let spoof = PlasmoClient {
        socket: std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
        secret: pia.secret,
        key: AudioKey::new(KEY),
        server: pia.server,
    };
    spoof.talk(&[6], 11, 48);
    assert_eq!(alex.drain(), Vec::<Vec<u8>>::new());

    // A plugin cancels speaking: nobody hears.
    hooks.mute.store(true, std::sync::atomic::Ordering::Relaxed);
    pia.talk(&[7], 12, 48);
    assert_eq!(alex.drain(), Vec::<Vec<u8>>::new());
    hooks
        .mute
        .store(false, std::sync::atomic::Ordering::Relaxed);

    // The status names the mods; a leave tells the Plasmo players.
    let status = voice.status();
    assert_eq!(status.players.iter().filter(|p| p.plasmo).count(), 2);
    assert!(status.players.iter().all(|p| p.connected));
    voice.leave(1);
    assert_eq!(
        plasmo_sent(&links[1], wire::tcp::PLAYER_DISCONNECT)[1..],
        1u128.to_be_bytes()
    );
    voice.leave(2);
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        hooks
            .events
            .lock()
            .unwrap()
            .contains(&("disconnected", 2, false))
    );
}

/// A plugin's channel reaches Plasmo players as a static source on its category's line.
#[test]
fn plasmo_players_hear_plugin_audio() {
    use crate::voice::audio::{Category, ChannelSpec, Kind};
    use crate::voice::tests::link;
    use crate::voice::{NoHooks, Voice, VoiceSettings};
    use std::sync::Arc;
    let voice = Voice::start(
        VoiceSettings {
            bind: "127.0.0.1:0".parse().unwrap(),
            announced_port: 0,
            host: String::new(),
            max_distance: 48.0,
            whisper_distance: 24.0,
            groups: true,
            codec: 0,
            mtu: 1024,
            keep_alive_ms: 1000,
            allow_recording: true,
            spectator_interaction: false,
            plasmo: true,
            plasmo_server_id: SOURCE,
        },
        Arc::new(NoHooks),
    )
    .unwrap();
    let links = [link(0, 10.0), link(0, 100.0)];
    for (i, l) in links.iter().enumerate() {
        voice.join(i as u128 + 1, format!("p{i}"), Arc::clone(l) as _);
    }
    std::thread::sleep(Duration::from_millis(120));
    let pia = plasmo_connect(&voice, 1, &links[0]);
    let far = plasmo_connect(&voice, 2, &links[1]);
    voice.category(Category {
        id: "music_discs".into(),
        name: "Music Discs".into(),
        description: None,
        icon: Vec::new(),
    });
    let line = plasmo_sent(&links[0], wire::tcp::SOURCE_LINE_REGISTER);
    assert!(line.windows(11).any(|w| w == b"music_discs"));
    let id = 0x77_u128;
    let handle = voice
        .audio_open(ChannelSpec {
            kind: Kind::Locational,
            id,
            world: 0,
            pos: [0.0, 64.0, 0.0],
            entity: 0,
            distance: 40.0,
            whisper: false,
            category: Some("music_discs".into()),
        })
        .unwrap();
    voice.audio_frame(handle, &[9, 8, 7], false, false).unwrap();
    let heard = pia.heard();
    assert_eq!(heard.len(), 1);
    assert_eq!((heard[0].1.as_slice(), heard[0].2), (&[9, 8, 7][..], 40));
    let info = plasmo_sent(&links[0], wire::tcp::SOURCE_INFO);
    assert_eq!(info[1..9], *b"\0\x06STATIC");
    assert!(info.windows(16).any(|w| w == heard[0].0.to_be_bytes()));
    assert!(far.heard().is_empty(), "90 blocks away");
}
