//! WebAssembly plugins with no ambient authority.
//!
//! A plugin sees only what this module hands it: no files, network,
//! environment or clock. Each capability must be requested in its manifest and
//! granted in the user's configuration. Time and memory are limited.
//!
//! # ABI version 1
//!
//! Exports: `memory`, `aether_abi() -> i32` returning 1,
//! `aether_alloc(len: i32) -> i32`, and
//! `aether_event(kind: i32, ptr: i32, len: i32)`.
//!
//! Events carry JSON. Kind 0, start: `{}`. Kind 1, command finished (needs
//! `commands`): `{"command", "exit", "ms"}`. Kind 2, directory changed (needs
//! `directory`): `{"path"}`.
//!
//! Imports from module `aether`: `set_status(ptr: i32, len: i32) -> i32`
//! (needs `status`) shows text in the status bar and returns 0, or -1 if the
//! capability was not granted or the text is invalid.

use aether_security::clean_text;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use wasmi::{
    Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder,
    TypedFunc,
};

const ABI: i32 = 1;
/// Instructions, roughly, per event: tens of milliseconds.
const FUEL: u64 = 10_000_000;
const MAX_MEMORY: usize = 4 << 20;
const MAX_MODULE: u64 = 4 << 20;
const MAX_STATUS: usize = 120;
const MAX_PLUGINS: usize = 32;
const MAX_QUEUED_EVENTS: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("{0}")]
    Manifest(String),
    #[error("{0}")]
    Module(String),
    #[error("stopped: {0}")]
    Trap(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Status,
    Commands,
    Directory,
}

impl Capability {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "status" => Self::Status,
            "commands" => Self::Commands,
            "directory" => Self::Directory,
            _ => return None,
        })
    }
}

/// Contents of `plugin.toml`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    pub abi: i32,
    /// File name of the module, next to the manifest.
    pub module: String,
    #[serde(default)]
    pub capabilities: BTreeSet<Capability>,
}

impl Manifest {
    fn load(dir: &Path) -> Result<Self, PluginError> {
        let error = |e: &dyn std::fmt::Display| PluginError::Manifest(format!("plugin.toml: {e}"));
        let path = dir.join("plugin.toml");
        if std::fs::metadata(&path).map_err(|e| error(&e))?.len() > 64 << 10 {
            return Err(error(&"too large"));
        }
        let text = std::fs::read_to_string(path).map_err(|e| error(&e))?;
        let manifest: Self = toml::from_str(&text).map_err(|e| error(&e))?;
        if manifest.abi != ABI {
            return Err(error(&format!("ABI {} is not supported", manifest.abi)));
        }
        let plain = |s: &str| {
            !s.is_empty()
                && s.len() <= 64
                && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        if !plain(&manifest.name) || !plain(&manifest.module) || manifest.module.starts_with('.') {
            return Err(error(&"name and module may use only letters, digits, '-', '_' and '.'"));
        }
        Ok(manifest)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginEvent {
    CommandFinished { command: String, exit: Option<i32>, ms: u64 },
    Directory(String),
}

impl PluginEvent {
    fn needs(&self) -> Capability {
        match self {
            Self::CommandFinished { .. } => Capability::Commands,
            Self::Directory(_) => Capability::Directory,
        }
    }

    fn encode(&self) -> (i32, String) {
        match self {
            Self::CommandFinished { command, exit, ms } => {
                (1, serde_json::json!({ "command": command, "exit": exit, "ms": ms }).to_string())
            }
            Self::Directory(path) => (2, serde_json::json!({ "path": path }).to_string()),
        }
    }
}

struct Host {
    granted: BTreeSet<Capability>,
    memory: Option<Memory>,
    status: Option<String>,
    limits: StoreLimits,
}

/// One loaded plugin.
pub struct Plugin {
    pub name: String,
    store: Store<Host>,
    memory: Memory,
    alloc: TypedFunc<i32, i32>,
    event: TypedFunc<(i32, i32, i32), ()>,
}

fn set_status(mut caller: Caller<'_, Host>, ptr: i32, len: i32) -> i32 {
    let host = caller.data();
    let Some(memory) = host.memory.filter(|_| host.granted.contains(&Capability::Status)) else {
        return -1;
    };
    let (start, len) = (ptr as u32 as usize, len as u32 as usize);
    let bytes = start
        .checked_add(len.min(MAX_STATUS * 4))
        .and_then(|end| memory.data(&caller).get(start..end));
    let Some(text) = bytes.and_then(|b| std::str::from_utf8(b).ok()) else { return -1 };
    let text = clean_text(text, MAX_STATUS);
    caller.data_mut().status = Some(text);
    0
}

impl Plugin {
    /// Loads a module with the capabilities that were both requested and granted.
    pub fn new(
        manifest: &Manifest,
        wasm: &[u8],
        grants: &[Capability],
    ) -> Result<Self, PluginError> {
        let module_error = |e: &dyn std::fmt::Display| PluginError::Module(e.to_string());
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, wasm).map_err(|e| module_error(&e))?;
        let granted =
            manifest.capabilities.iter().filter(|c| grants.contains(c)).copied().collect();
        let limits = StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY)
            .table_elements(10_000)
            .instances(1)
            .tables(4)
            .memories(1)
            .build();
        let mut store = Store::new(&engine, Host { granted, memory: None, status: None, limits });
        store.limiter(|host| &mut host.limits);
        store.set_fuel(FUEL).map_err(|e| module_error(&e))?;
        let mut linker = Linker::new(&engine);
        linker.func_wrap("aether", "set_status", set_status).map_err(|e| module_error(&e))?;
        let instance =
            linker.instantiate_and_start(&mut store, &module).map_err(|e| module_error(&e))?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| module_error(&"the module exports no memory"))?;
        store.data_mut().memory = Some(memory);
        let abi = instance
            .get_typed_func::<(), i32>(&store, "aether_abi")
            .map_err(|e| module_error(&e))?
            .call(&mut store, ())
            .map_err(|e| PluginError::Trap(e.to_string()))?;
        if abi != ABI {
            return Err(module_error(&format!("the module speaks ABI {abi}, not {ABI}")));
        }
        let alloc =
            instance.get_typed_func(&store, "aether_alloc").map_err(|e| module_error(&e))?;
        let event =
            instance.get_typed_func(&store, "aether_event").map_err(|e| module_error(&e))?;
        let mut plugin = Self { name: manifest.name.clone(), store, memory, alloc, event };
        plugin.deliver(0, "{}")?;
        Ok(plugin)
    }

    pub fn load(dir: &Path, grants: &BTreeMap<String, Vec<String>>) -> Result<Self, PluginError> {
        let manifest = Manifest::load(dir)?;
        let path = dir.join(&manifest.module);
        let error = |e: &dyn std::fmt::Display| PluginError::Module(e.to_string());
        // Grants go by name, so a plugin must not be able to take another's.
        if dir.file_name().and_then(|n| n.to_str()) != Some(manifest.name.as_str()) {
            return Err(error(&format!("its folder must be called {:?}", manifest.name)));
        }
        let meta = std::fs::metadata(&path).map_err(|e| error(&e))?;
        if !meta.is_file() || meta.len() > MAX_MODULE {
            return Err(error(&"the module is missing or larger than 4 MB"));
        }
        let wasm = std::fs::read(path).map_err(|e| error(&e))?;
        let grants: Vec<_> = grants
            .get(&manifest.name)
            .into_iter()
            .flatten()
            .filter_map(|name| Capability::parse(name))
            .collect();
        Self::new(&manifest, &wasm, &grants)
    }

    /// Delivers an event if the plugin may see it. After an error the plugin
    /// must be dropped.
    pub fn send(&mut self, event: &PluginEvent) -> Result<(), PluginError> {
        if !self.store.data().granted.contains(&event.needs()) {
            return Ok(());
        }
        let (kind, json) = event.encode();
        self.deliver(kind, &json)
    }

    fn deliver(&mut self, kind: i32, json: &str) -> Result<(), PluginError> {
        let trap = |e: &dyn std::fmt::Display| PluginError::Trap(e.to_string());
        self.store.set_fuel(FUEL).map_err(|e| trap(&e))?;
        let len = json.len() as i32;
        let ptr = self.alloc.call(&mut self.store, len).map_err(|e| trap(&e))?;
        self.memory
            .write(&mut self.store, ptr as u32 as usize, json.as_bytes())
            .map_err(|_| trap(&"aether_alloc returned memory that does not exist"))?;
        self.event.call(&mut self.store, (kind, ptr, len)).map_err(|e| trap(&e))
    }

    /// Takes the status text set since the last call.
    pub fn take_status(&mut self) -> Option<String> {
        self.store.data_mut().status.take()
    }
}

/// What the host reports back to the application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginNotice {
    Status { plugin: String, text: String },
    Failed { plugin: String, reason: String },
}

/// Runs all plugins on one background thread.
pub struct PluginHost {
    events: SyncSender<PluginEvent>,
}

impl PluginHost {
    /// Loads every plugin directory under `dir`.
    pub fn start(
        dir: &Path,
        grants: BTreeMap<String, Vec<String>>,
        notify: impl Fn(PluginNotice) + Send + 'static,
    ) -> std::io::Result<Self> {
        let mut dirs: Vec<_> = std::fs::read_dir(dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.join("plugin.toml").is_file())
            .collect();
        dirs.sort();
        dirs.truncate(MAX_PLUGINS);
        let (events, rx) = sync_channel::<PluginEvent>(MAX_QUEUED_EVENTS);
        std::thread::Builder::new().name("plugins".into()).spawn(move || {
            let mut plugins = Vec::new();
            for dir in dirs {
                match Plugin::load(&dir, &grants) {
                    Ok(plugin) => plugins.push(plugin),
                    Err(e) => {
                        let name = dir.file_name().unwrap_or_default().to_string_lossy();
                        let plugin = clean_text(&name, 64);
                        notify(PluginNotice::Failed { plugin, reason: e.to_string() });
                    }
                }
            }
            let report = |plugin: &mut Plugin| {
                if let Some(text) = plugin.take_status() {
                    notify(PluginNotice::Status { plugin: plugin.name.clone(), text });
                }
            };
            plugins.iter_mut().for_each(report);
            while let Ok(event) = rx.recv() {
                plugins.retain_mut(|plugin| {
                    let result = plugin.send(&event);
                    report(plugin);
                    if let Err(e) = &result {
                        let plugin = plugin.name.clone();
                        notify(PluginNotice::Failed { plugin, reason: e.to_string() });
                    }
                    result.is_ok()
                });
            }
        })?;
        Ok(Self { events })
    }

    /// Queues an event. If plugins are too slow, events are dropped.
    pub fn send(&self, event: PluginEvent) {
        match self.events.try_send(event) {
            Ok(()) | Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../../../docs/plugin-example/plugin.wat");

    fn manifest(caps: &[Capability]) -> Manifest {
        Manifest {
            name: "t".into(),
            abi: 1,
            module: "plugin.wasm".into(),
            capabilities: caps.iter().copied().collect(),
        }
    }

    fn load(
        wat: &str,
        requested: &[Capability],
        granted: &[Capability],
    ) -> Result<Plugin, PluginError> {
        Plugin::new(&manifest(requested), &wat::parse_str(wat).unwrap(), granted)
    }

    fn finished(exit: i32) -> PluginEvent {
        PluginEvent::CommandFinished { command: "make".into(), exit: Some(exit), ms: 5 }
    }

    #[test]
    fn example_plugin_counts_commands() {
        use Capability::{Commands, Status};
        let mut p = load(EXAMPLE, &[Status, Commands], &[Status, Commands]).unwrap();
        assert_eq!(p.take_status().as_deref(), Some("0 commands"));
        p.send(&finished(0)).unwrap();
        p.send(&finished(1)).unwrap();
        assert_eq!(p.take_status().as_deref(), Some("2 commands"));
        p.send(&PluginEvent::Directory("/secret".into())).unwrap();
        assert_eq!(p.take_status(), None);
    }

    #[test]
    fn capabilities_need_request_and_grant() {
        use Capability::{Commands, Status};
        for (requested, granted) in [(&[Status, Commands][..], &[][..]), (&[], &[Status, Commands])]
        {
            let mut p = load(EXAMPLE, requested, granted).unwrap();
            p.send(&finished(0)).unwrap();
            assert_eq!(p.take_status(), None);
        }
    }

    fn module(body: &str) -> String {
        format!(
            "(module (memory (export \"memory\") 1)
               (func (export \"aether_abi\") (result i32) i32.const 1)
               (func (export \"aether_alloc\") (param i32) (result i32) i32.const 1024)
               (func (export \"aether_event\") (param i32 i32 i32) {body}))"
        )
    }

    #[test]
    fn runaway_plugins_are_stopped() {
        let trap = |wat: &str| matches!(load(wat, &[], &[]), Err(PluginError::Trap(_)));
        assert!(trap(&module("(loop br 0)")));
        assert!(trap(&module("unreachable")));
        // Growing past the memory limit fails inside the plugin: -1 means trap here.
        assert!(trap(&module(
            "(if (i32.eq (memory.grow (i32.const 1000)) (i32.const -1)) (then unreachable))"
        )));
        let bad_alloc = module("").replace("i32.const 1024", "i32.const -5");
        assert!(trap(&bad_alloc));
    }

    #[test]
    fn other_imports_do_not_link() {
        let wasi = module("").replacen(
            "(module",
            "(module (import \"wasi_snapshot_preview1\" \"fd_write\" (func (param i32 i32 i32 i32) (result i32)))",
            1,
        );
        assert!(matches!(load(&wasi, &[], &[]), Err(PluginError::Module(_))));
        assert!(matches!(
            load(&module("").replace("i32.const 1)", "i32.const 2)"), &[], &[]),
            Err(PluginError::Module(_))
        ));
    }

    #[test]
    fn manifest_rules() {
        let parse = |text: &str| {
            let dir = std::env::temp_dir().join(format!("aether-manifest-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("plugin.toml"), text).unwrap();
            let result = Manifest::load(&dir);
            std::fs::remove_dir_all(&dir).unwrap();
            result
        };
        assert!(parse("name='a'\nabi=1\nmodule='a.wasm'\ncapabilities=['status']").is_ok());
        // A plugin cannot use the name, and so the grants, of another.
        let dir = std::env::temp_dir().join(format!("aether-grants-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.toml"), "name='counter'\nabi=1\nmodule='a.wasm'").unwrap();
        let loaded = Plugin::load(&dir, &BTreeMap::new()).err().map(|e| e.to_string());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(loaded.is_some_and(|e| e.contains("its folder must be called")));
        for bad in [
            "name='a'\nabi=2\nmodule='a.wasm'",
            "name='a'\nabi=1\nmodule='../a.wasm'",
            "name='a'\nabi=1\nmodule='/etc/x'",
            "name='a'\nabi=1\nmodule='a.wasm'\ncapabilities=['network']",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
