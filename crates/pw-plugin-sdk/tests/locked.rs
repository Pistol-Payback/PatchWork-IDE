//! A plugin reads a read-only file through shared memory as the host does (ADR 0034). On its own,
//! because the document table's registry is process-wide.

/// A file with a type no installed plugin holds reaches a library read-only, its values intact.
#[test]
fn a_library_sees_a_locked_type_in_the_hosts_memory() {
    let dir = std::env::temp_dir().join(format!("pw-sdk-locked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("locked.acf");
    let pack = r#"{ "namespace": "p", "types": [{ "id": "t", "number": 1, "title": "T", "fields": [
        { "name": "weight", "number": 1, "type": "int" } ] }] }"#;
    let (reg, problems) =
        pw_core::registry::Registry::build([("p".to_owned(), serde_json::from_str(pack).unwrap())]);
    assert!(problems.is_empty(), "{problems:?}");
    let text = r#"{ "schemaVersion": 1, "blocks": [
        { "id": "a", "type": "p.t", "fields": { "weight": 42 } },
        { "id": "b", "type": "core.abstract" } ] }"#;
    let bytes = pw_core::encoding::import_json(text.as_bytes(), &reg, &Default::default()).unwrap();
    std::fs::write(&path, bytes).unwrap();

    let core = pw_core::registry::Registry::with_core();
    pw_host::acf::documents().set_registry(&core);
    pw_host::native::with_table(std::ptr::null_mut(), |table| {
        let doc = pw_host::native::open_document(table, &path).unwrap();
        assert!(doc.read_only());
        assert_eq!(doc.locked_types().collect::<Vec<_>>(), ["p.t"]);
        let (a, b) = (doc.get("a").unwrap(), doc.get("b").unwrap());
        assert!(doc.is_locked(a.ix) && !doc.is_locked(b.ix));
        assert_eq!(doc.type_ix(a.ix), None);
        assert_eq!((a.ty, doc.type_name(a.ix)), ("p.t (locked)", "p.t"));
        assert_eq!(a.fields.get("weight").unwrap().as_i64(), Some(42));
        assert_eq!(doc.validate(&core)[0].rule, "acf.read-only");
    });
    let _ = std::fs::remove_dir_all(&dir);
}
