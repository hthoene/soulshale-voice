//! The functions for AI agents in a real plugin host, without a server.

use std::path::PathBuf;
use std::sync::OnceLock;

use soulshale_plugin::abi::hosting::ChildPlugin;
use soulshale_plugin::abi::interop::{CallRequest, Interop};
use soulshale_plugin::abi::{self, Bytes, HostRoot, PluginId, PluginInfo, Status, Str, status};
use soulshale_plugin::calls::{Data, PluginApi, apis};
use soulshale_plugin::{__private, data, record_size};
use soulshale_plugin_host::{NoWorlds, PluginHost, Settings};

use crate::VoicePlugin;

const TOOLS: &str = "soulshale-voice:tools";

static ROOT: OnceLock<&'static HostRoot> = OnceLock::new();

fn info() -> &'static PluginInfo {
    // SAFETY: the info is a static of the SDK.
    unsafe { &*__private::info::<__private::AsConcurrent<VoicePlugin>>() }
}

/// Keeps the host's table for calls in another plugin's name, then loads the plugin.
unsafe extern "C" fn load(root: *const HostRoot, id: PluginId) -> Status {
    // SAFETY: the host's table lives as long as the process.
    if let Some(root) = unsafe { root.as_ref() } {
        let _ = ROOT.set(root);
    }
    // SAFETY: as the host called it.
    unsafe { (info().load)(root, id) }
}

extern "C" fn entry() -> *const PluginInfo {
    Box::leak(Box::new(PluginInfo { load, ..*info() }))
}

/// The answer of a function to another native plugin.
fn call(function: &str, request: Data) -> Data {
    PluginApi::new(TOOLS, (1, 1))
        .call_from_thread(function, request)
        .expect("the function answers")
}

unsafe extern "C" fn ignore(_: *mut std::ffi::c_void, _: Bytes) {}

/// What a plugin in a sandbox gets that nobody has given a right.
fn call_from_sandbox(function: &str, request: &Data) -> Status {
    static CHILD: OnceLock<PluginId> = OnceLock::new();
    let child = *CHILD.get_or_init(|| {
        let id = Str::new("sandboxed");
        let child = ChildPlugin {
            size: record_size::<ChildPlugin>(),
            id,
            name: id,
            version: Str::new("1"),
            description: Str::EMPTY,
            authors: Str::EMPTY,
            website: Str::EMPTY,
            group: Str::EMPTY,
            flags: 0,
            sha256: Str::EMPTY,
        };
        // SAFETY: the texts are static.
        let child = unsafe { soulshale_plugin::raw::hosting::add_child(&child) };
        let child = child.expect("a plugin in a sandbox");
        let running = abi::hosting::child_state::ENABLED;
        soulshale_plugin::raw::hosting::set_child_state(child, running).expect("it runs");
        child
    });
    let root = ROOT.get().expect("the plugin is loaded");
    let name = Str::new(Interop::NAME);
    let mut minor = 0;
    // SAFETY: the host's table, asked for by its name and version; it lives as long as the process.
    let interop = unsafe {
        let table = (root.interface)(child, name, Interop::MAJOR, Interop::MINOR, &raw mut minor);
        table.cast::<Interop>().as_ref()
    };
    let interop = interop.expect("the interface");
    let mut number = 0;
    let (api, function) = (Str::new(TOOLS), Str::new(function));
    // SAFETY: the texts and the number outlive the call.
    let found = unsafe { (interop.find)(child, api, 1, 1, function, &raw mut number) };
    assert_eq!(found, status::OK);
    let request = request.encode().expect("a request");
    let request = CallRequest {
        size: record_size::<CallRequest>(),
        identity: 0,
        function: number,
        data: Bytes::new(&request),
        flags: 0,
    };
    let sink = abi::ByteSink {
        size: record_size::<abi::ByteSink>(),
        state: std::ptr::null_mut(),
        write: ignore,
    };
    // SAFETY: the request and the sink outlive the call; without a context it touches no world.
    unsafe {
        (interop.call)(
            child,
            std::ptr::null_mut(),
            &raw const request,
            &raw const sink,
        )
    }
}

/// The names of the functions `describe` tells of one class.
fn described(class: &str) -> Vec<String> {
    let tools: Vec<Data> = call("describe", data!({})).get("tools").expect("tools");
    let of = |tool: &Data| tool.get::<String>("class").expect("a class") == class;
    let names = tools.iter().filter(|tool| of(tool));
    names
        .map(|tool| tool.get("name").expect("a name"))
        .collect()
}

/// Loads and enables the plugin in a folder of its own with this `config.toml`.
fn start(config: &str) -> (PluginHost, PathBuf) {
    let dir = std::env::temp_dir().join(format!("soulshale-voice-agent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("soulshale-voice")).expect("a folder");
    let file = dir.join("soulshale-voice/config.toml");
    std::fs::write(&file, config).expect("a config.toml");
    let settings = Settings {
        enabled: true,
        ..Settings::default()
    };
    let host = PluginHost::load(&dir, settings);
    host.load_linked(include_str!("../plugin.toml"), entry)
        .expect("the plugin loads");
    // The SDK's hook tells a panic to the host's log; a failed test has to tell it here.
    drop(std::panic::take_hook());
    host.enable_all(&mut NoWorlds);
    (host, file)
}

/// Every function is offered, and only what may be open is.
fn check_offer(open: &[&str]) {
    let apis = apis().expect("the offers");
    let tools = apis.iter().find(|api| api.name == TOOLS);
    let tools = tools.expect("the description is valid");
    let found = tools.functions.iter().filter(|f| f.open);
    let mut found: Vec<&str> = found.map(|f| f.name.as_str()).collect();
    found.sort_unstable();
    assert_eq!(found, open);
}

/// Any free port, only of this machine.
const CONFIG: &str = "port = 0\nbind-address = \"127.0.0.1\"\nmax-distance = 48.0\n";
const OPEN: [&str; 2] = ["describe", "get_settings"];

#[test]
fn an_agent_changes_a_setting_only_with_the_right() {
    let (host, file) = start(CONFIG);
    check_offer(&OPEN);
    assert_eq!(described("change"), ["change_settings"]);
    let written = || std::fs::read_to_string(&file).expect("the config.toml");

    let request = data!({ "codec": "audio", "max-distance": 32.0 });
    assert_eq!(
        call_from_sandbox("change_settings", &request),
        status::DENIED
    );
    let refused = call(
        "change_settings",
        data!({ "codec": "loud", "max-distance": 32 }),
    );
    assert_eq!(refused.get::<String>("refused").as_deref(), Ok("limit"));
    assert_eq!(written(), CONFIG);

    let done = call("change_settings", request.clone());
    assert_eq!(done.get("restart_needed"), Ok(true));
    let settings = call("get_settings", data!({}));
    assert_eq!(settings.field("after_restart"), Some(&request));
    assert!(
        written().contains("\nmax-distance = 32.0\n"),
        "{}",
        written()
    );
    assert_eq!(call_from_sandbox("get_status", &data!({})), status::DENIED);
    let refused = call("change_settings", data!({ "host": "example.com" }));
    assert_eq!(refused.get::<String>("refused").as_deref(), Ok("not-found"));
    let running = call("get_status", data!({}));
    assert_eq!(running.get("running"), Ok(true));
    assert!(!format!("{running:?} {settings:?}").contains("127.0.0.1"));
    host.disable_all(&mut NoWorlds);
    let _ = std::fs::remove_dir_all(file.ancestors().nth(2).expect("the folder"));
}
