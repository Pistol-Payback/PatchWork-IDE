//! The language pack this process speaks to (ADR 0006): a program a plugin ships, installed once
//! the user allowed its exact bytes (`pw_host`), or a handler a test hands in. `sys.index` links
//! no pack and knows no language; it only speaks the protocol to this one.
//!
//! Routing by file to one pack per language isn't built: a process has one pack.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};

use serde_json::{json, Value};

use crate::{InProcess, ProcessPack, Transport};

/// Names a pack program, replacing what's installed: for whoever starts the process (a test, a
/// developer running a pack by hand), who could run the program anyway.
pub const PACK_ENV: &str = "PW_LANGUAGE_PACK";

enum Source {
    Process(PathBuf),
    Handler(fn(&Value) -> Value),
}

/// One language pack, its `initialize` answer kept: a pack's capabilities don't change while it
/// runs, and reads ask for them often.
pub struct Pack {
    source: Source,
    capabilities: OnceLock<Value>,
}

impl Pack {
    /// A pack run as a child process per request.
    pub fn process(program: PathBuf) -> Pack {
        Pack {
            source: Source::Process(program),
            capabilities: OnceLock::new(),
        }
    }

    /// A pack's protocol handler, called in this process: the same requests and answers.
    pub fn in_process(handler: fn(&Value) -> Value) -> Pack {
        Pack {
            source: Source::Handler(handler),
            capabilities: OnceLock::new(),
        }
    }

    /// A connection for one piece of work.
    pub fn open(&self) -> Result<Box<dyn Transport>, String> {
        Ok(match &self.source {
            Source::Process(p) => Box::new(ProcessPack::spawn(p)?),
            Source::Handler(h) => Box::new(InProcess(*h)),
        })
    }

    pub fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.open()?.call(method, params)
    }

    /// The pack's `initialize` answer: name, version, protocol and declared capabilities.
    pub fn capabilities(&self) -> Result<&Value, String> {
        if let Some(c) = self.capabilities.get() {
            return Ok(c);
        }
        let c = self.call("initialize", json!({}))?;
        Ok(self.capabilities.get_or_init(|| c))
    }
}

static INSTALLED: RwLock<Option<Arc<Pack>>> = RwLock::new(None);

/// A test's pack, handed in by the test: a handler stays what's installed.
pub fn in_process(handler: fn(&Value) -> Value) {
    let mut slot = INSTALLED.write().unwrap_or_else(|e| e.into_inner());
    if !slot
        .as_ref()
        .is_some_and(|p| matches!(p.source, Source::Handler(_)))
    {
        *slot = Some(Arc::new(Pack::in_process(handler)));
    }
}
static NAMED: OnceLock<Option<Arc<Pack>>> = OnceLock::new();

/// Make `pack` this process's pack. The same program again keeps what's installed, and what it
/// already answered.
pub fn install(pack: Pack) {
    let mut slot = INSTALLED.write().unwrap_or_else(|e| e.into_inner());
    if let (Some(Source::Process(a)), Source::Process(b)) =
        (slot.as_ref().map(|p| &p.source), &pack.source)
    {
        if a == b {
            return;
        }
    }
    *slot = Some(Arc::new(pack));
}

/// The pack to speak to: [`PACK_ENV`]'s, else the installed one.
pub fn active() -> Result<Arc<Pack>, String> {
    let named = NAMED.get_or_init(|| {
        std::env::var_os(PACK_ENV)
            .filter(|p| !p.is_empty())
            .map(|p| Arc::new(Pack::process(PathBuf::from(p))))
    });
    if let Some(p) = named {
        return Ok(p.clone());
    }
    #[cfg(test)]
    in_process(pw_pack_rust::rpc::handle);
    INSTALLED
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| {
            "no language pack is available: build a language plugin's program and allow it with `patchwork plugins allow <plugin>`".to_owned()
        })
}
