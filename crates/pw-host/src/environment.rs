//! Environment validation (ADR 0032): one pass answering "does this environment hold together?",
//! so nothing asks again while reading or running. Plugin info already ran before anything loaded;
//! this gathers what that found, reads every ACF's types without its blocks, and takes the scripts.
//! A finding disables only what it names.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use pw_core::registry::{Diagnostic, Registry};
use pw_plugins::Loaded;
use pw_store::workspace::Workspace;
use serde::Serialize;

use crate::Host;

/// What a validation found.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Report {
    pub findings: Vec<Diagnostic>,
    /// The types locked in each file: a script naming one doesn't run on that file.
    pub locked: BTreeMap<PathBuf, Vec<String>>,
}

impl Report {
    /// One file's types against the installed ones. Its blocks aren't read, so a file's size
    /// doesn't cost anything here.
    pub fn check_file(&mut self, path: &Path, reg: &Registry) {
        let name = path.display();
        let said = |d: Diagnostic| Diagnostic {
            subject: format!("{name}: {}", d.subject),
            ..d
        };
        let checked = std::fs::read(path)
            .map_err(|e| {
                vec![Diagnostic {
                    rule: "environment.file-readable",
                    subject: "file".to_owned(),
                    message: e.to_string(),
                }]
            })
            .and_then(|bytes| pw_core::encoding::check_types(&bytes, reg));
        match checked {
            Ok((notes, locked)) => {
                self.findings.extend(notes.into_iter().map(said));
                if !locked.is_empty() {
                    self.locked.insert(path.to_path_buf(), locked);
                }
            }
            Err(problems) => self.findings.extend(problems.into_iter().map(said)),
        }
    }
}

/// Plugins, then the Work Space's ACF types, then scripts.
pub fn validate(host: &Host, loaded: &Loaded, ws: &Workspace) -> Report {
    let mut r = Report {
        findings: (loaded.diagnostics.iter())
            .chain(&host.diagnostics)
            .cloned()
            .collect(),
        ..Report::default()
    };
    for file in ws.acf_files() {
        r.check_file(&file, &loaded.registry);
    }
    let scripts = crate::scripts::load(loaded, host, Some(&crate::builtin::saved_dir()));
    r.findings
        .extend(scripts.catalogue.problems.iter().map(|p| Diagnostic {
            rule: "environment.script",
            subject: p.plugin.clone(),
            message: p.message.clone(),
        }));
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_checked_from_its_tables_and_a_locked_type_is_named() {
        let dir = std::env::temp_dir().join(format!("pw-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pack = |fields: &str| {
            let text = format!(
                r#"{{"namespace":"p","types":[{{"id":"t","number":1,"title":"T","fields":[{fields}]}}]}}"#
            );
            let (reg, d) =
                Registry::build([("p".to_owned(), serde_json::from_str(&text).unwrap())]);
            assert!(d.is_empty(), "{d:?}");
            reg
        };
        let reg = pack(r#"{"name":"a","number":1,"type":"int"}"#);
        let cf: pw_core::acf::ConceptFile = serde_json::from_str(
            r#"{"schemaVersion":1,"blocks":[{"id":"x","type":"p.t","fields":{"a":1}}]}"#,
        )
        .unwrap();
        let bytes = pw_core::encoding::encode(&cf, &reg, &Default::default(), None).unwrap();
        let path = dir.join("f.acf");
        std::fs::write(&path, bytes).unwrap();

        let mut same = Report::default();
        same.check_file(&path, &reg);
        assert_eq!(same, Report::default());

        let retyped = pack(r#"{"name":"a","number":1,"type":"string"}"#);
        let mut r = Report::default();
        r.check_file(&path, &retyped);
        assert_eq!(r.findings[0].rule, "encoding.type-changed");
        assert_eq!(r.locked[&path], ["p.t"]);

        let mut gone = Report::default();
        gone.check_file(&dir.join("nope.acf"), &reg);
        assert_eq!(gone.findings[0].rule, "environment.file-readable");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
