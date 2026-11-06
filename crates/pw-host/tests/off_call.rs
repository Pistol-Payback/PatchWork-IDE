//! A library reads documents only on its call's thread: anywhere else a read would quietly go to
//! the file and miss a candidate or unsaved state. On its own, because the first call through
//! `with_call` marks the whole process as a library.

use pw_host::{Context, Host};

#[test]
fn a_read_off_the_calls_thread_is_refused_in_a_library() {
    let dir = std::env::temp_dir().join(format!("pw-off-call-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("doc.acf");
    let reg = pw_core::registry::Registry::with_core();
    let draft: pw_core::acf::ConceptFile =
        serde_json::from_str(r#"{"schemaVersion":1,"blocks":[{"id":"a","type":"core.abstract"}]}"#)
            .unwrap();
    std::fs::write(
        &file,
        pw_core::encoding::encode(&draft, &reg, &Default::default(), None).unwrap(),
    )
    .unwrap();
    let ws = pw_store::workspace::Workspace::implicit(&dir);
    let host = Host::with_plugins(&[]);
    let loaded = host.load_plugins(&[]);
    let ctx = Context {
        workspace: &ws,
        plugins: &loaded,
        plugin_dirs: &[],
        cwd: &dir,
        invocation: pw_host::Invocation::top(),
    };
    assert!(ctx.acf("doc.acf").is_ok(), "the host reads the file");
    let session = pw_host::native::publish(&loaded);
    pw_host::native::with_session(session, std::ptr::null_mut(), |core| {
        pw_host::native::with_call(core, || assert!(ctx.acf("doc.acf").is_ok()));
    });
    assert!(ctx.acf("doc.acf").is_err(), "off the call, nothing to read");
    let _ = std::fs::remove_dir_all(&dir);
}
