//! `Scope Configure` (Nif Kit `script_configure.rs`): a script's configuration handler. It
//! runs when the script's form opens and when the files it can choose from change, reads them
//! as `Files` (`array<FileInfo>`), and sets inputs and the choices their controls offer. It
//! runs like any script, on a scratch document, with a 100,000-step limit, and changes nothing.
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::compiler::{compile_configure, Linker, FILE_INFO_FIELDS};
use crate::document::Document;
use crate::inputs::{self, ScriptArgument};
use crate::parser;
use crate::value::RuntimeValue;
use crate::vm::{scratch, Frame, Limits, Script};
use crate::{error, Diagnostic, Env};

/// What a configuration handler knows about one file it can choose from (`FileInfo`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileInfo {
    /// The file name shown to the user.
    pub name: String,
    /// What an input holds to choose the file: a Work Space path, or `sel:<path>` for a
    /// selected file.
    #[serde(rename = "ref")]
    pub reference: String,
    /// `acf` or `unknown`.
    pub kind: String,
    /// The block count; 0 when not read.
    pub blocks: i64,
    /// Whether the user selected it.
    pub selected: bool,
}

/// One value an input's control offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
}

/// The values `choices(Input, values[, labels])` offers for one input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub input: String,
    pub options: Vec<ChoiceOption>,
}

/// What a configuration handler set: input values (argument wire), the choices of the inputs
/// it listed, its report lines, and why it could not run.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Configuration {
    pub values: serde_json::Map<String, serde_json::Value>,
    pub choices: Vec<Choice>,
    pub reports: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Steps a configuration handler may take: it lists files and sets inputs, nothing more.
const MAX_CONFIGURE_STEPS: u32 = 100_000;
/// Files offered to one form.
const MAX_FILES: usize = 1000;

/// Runs `source`'s `Scope Configure` handler with the current `arguments_json` and the files
/// it can choose from. A script without one configures nothing; a failure is reported in
/// `diagnostics` with nothing set.
pub fn configure(
    source: &str,
    arguments_json: &str,
    files: &[FileInfo],
    env: &Env,
) -> Configuration {
    match configured(source, arguments_json, files, env) {
        Ok(out) => out,
        Err(d) => Configuration {
            diagnostics: vec![d],
            ..Configuration::default()
        },
    }
}

fn configured(
    source: &str,
    arguments_json: &str,
    files: &[FileInfo],
    env: &Env,
) -> Result<Configuration, Diagnostic> {
    if files.len() > MAX_FILES {
        return Err(error(
            "script.limit",
            format!("At most {MAX_FILES} files are offered to a form"),
        ));
    }
    let arguments = if arguments_json.trim().is_empty() {
        "{}"
    } else {
        arguments_json
    };
    let program = parser::parse(source)?;
    let metadata = inputs::metadata(&program)?;
    let (_, values) = inputs::bind(&metadata, inputs::parse_arguments(arguments)?)?;
    let Some(compiled) = compile_configure(program, &Linker::new(env))? else {
        return Ok(Configuration::default());
    };
    let names: Arc<[String]> = FILE_INFO_FIELDS
        .iter()
        .map(|(n, _)| n.to_string())
        .collect();
    let listed = files
        .iter()
        .map(|f| {
            RuntimeValue::Record(
                names.clone(),
                vec![
                    RuntimeValue::Str(f.name.clone()),
                    RuntimeValue::Str(f.reference.clone()),
                    RuntimeValue::Str(f.kind.clone()),
                    RuntimeValue::Int(f.blocks),
                    RuntimeValue::Bool(f.selected),
                ],
            )
        })
        .collect();
    let mut bindings = vec![None; compiled.slots];
    bindings[0] = Some(RuntimeValue::Array(listed));
    for (index, value) in values.into_iter().enumerate() {
        bindings[index + 1] = Some(value);
    }
    let limits = Limits {
        steps: MAX_CONFIGURE_STEPS,
        ..Limits::default()
    };
    let mut doc = Document::owned(scratch(), String::new(), Vec::new(), limits.edit_bytes);
    let mut script = Script::new(
        env,
        &limits,
        &mut doc,
        Frame::Body {
            instructions: compiled.body,
            index: 0,
        },
        bindings,
    );
    script.finish(&AtomicBool::new(false))?;
    let mut out = Configuration {
        reports: std::mem::take(&mut script.console.messages)
            .into_iter()
            .map(|m| m.text)
            .collect(),
        ..Configuration::default()
    };
    for (input, value) in std::mem::take(&mut script.configured) {
        let wire = serde_json::to_value(argument_of(value)?)
            .map_err(|e| error("script.runtime", e.to_string()))?;
        out.values.insert(input, wire);
    }
    for (input, values, labels) in std::mem::take(&mut script.choices) {
        out.choices.push(Choice {
            input,
            options: values
                .iter()
                .enumerate()
                .map(|(i, value)| ChoiceOption {
                    value: value.clone(),
                    label: labels.get(i).cloned().unwrap_or_else(|| value.clone()),
                })
                .collect(),
        });
    }
    Ok(out)
}

/// A set input's value as the argument the form holds.
fn argument_of(value: RuntimeValue) -> Result<ScriptArgument, Diagnostic> {
    Ok(match value {
        RuntimeValue::Str(s) => ScriptArgument::Text(s),
        RuntimeValue::Bool(b) => ScriptArgument::Bool(b),
        RuntimeValue::Int(i) => ScriptArgument::Text(i.to_string()),
        RuntimeValue::Float(f) => ScriptArgument::Text(format!("{f:?}")),
        RuntimeValue::Array(items) => ScriptArgument::List(
            items
                .into_iter()
                .map(argument_of)
                .collect::<Result<_, _>>()?,
        ),
        RuntimeValue::Record(names, values) => ScriptArgument::Record(
            names
                .iter()
                .cloned()
                .zip(values.into_iter().map(argument_of))
                .map(|(n, v)| v.map(|v| (n, v)))
                .collect::<Result<_, _>>()?,
        ),
        _ => {
            return Err(error(
                "script.type",
                "set takes string, number, bool, array and struct values",
            ))
        }
    })
}
