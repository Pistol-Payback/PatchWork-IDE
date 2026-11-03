//! PatchScript (`sys.script`, contract `docs/contracts/patchscript.md`): Nif Kit's Nif Script
//! engine ported to ACF block trees (ADR 0002). Scripts are `.pws` sources that plugins ship in
//! `scripts` components or users save; they run on a private candidate of one ACF and call the
//! registered functions of the master registry (ADR 0017).
//!
//! - [`parser`]: the bounded parser and its AST.
//! - [`inputs`]: inputs, structs, argument binding, form descriptors.
//! - [`form_html`]: the script HTML form sanitizer.
//! - [`compiler`], [`vm`], [`functions`]: type checking, the bounded VM, pure built-ins.
//! - [`document`]: block and file handles over the candidate.
//! - [`configure`]: `Scope Configure` handlers.
//! - [`catalogue`]: plugins' script actions and functions, and saved copies.
//!
//! Entry points: [`validate`], [`check_inputs`] and [`check_inputs_html`] (never run),
//! [`form_html::render`], [`bind_arguments`], [`run`]
//! (returns the candidate; the caller admits it) and [`configure`]. Nothing here touches disk
//! except [`catalogue`], and nothing names a concept type: types are plugin data.

pub mod catalogue;
pub mod compiler;
pub mod configure;
pub mod document;
pub mod form_html;
pub mod functions;
pub mod inputs;
pub mod parser;
mod value;
pub mod vm;

use serde::Serialize;

pub use compiler::Namespace;
pub use configure::{configure, Choice, ChoiceOption, Configuration, FileInfo};
pub use inputs::{
    Arguments, FieldMetadata, FormDescriptor, FormEntry, FormField, FormOption,
    FunctionInputMetadata, FunctionMetadata, InputMetadata, ScriptArgument, ScriptMetadata,
    StructMetadata,
};
pub use vm::{run, Limits, ReadRecord, RunResult, Target};

/// A problem with a script, its arguments or its run. Codes are `script.*`; parse errors carry
/// their line (column 1, as Nif Kit's), and binding errors the input they concern.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    /// The input an argument or form-value problem concerns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
}

pub(crate) fn error(code: &str, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        code: code.to_owned(),
        message: message.into(),
        line: None,
        column: None,
        input: None,
    }
}

/// A registered function's parameter type as PatchScript sees it: `text`, `path` and `block`
/// parameters take a `string` (or a block handle, as its id), `list` an `array<string>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ParamKind {
    Text,
    Int,
    Bool,
    List,
}

/// A registered function's signature: its parameters in declaration order (name, type,
/// required) and whether it writes. Scripts may call only read functions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionSig {
    pub params: Vec<(String, ParamKind, bool)>,
    pub write: bool,
}

/// The run's document as a registered function may read it (S0): its Work Space path, the
/// candidate as it is at the call, and its **edit generation** (bumped by every edit), so a read
/// is bound to the exact candidate it saw. Valid only for the call.
#[derive(Debug, Clone, Copy)]
pub struct DocView<'a> {
    pub path: &'a str,
    pub acf: &'a pw_core::acf::ConceptFile,
    pub generation: u64,
}

/// The registered functions a script may call (ADR 0017), supplied by the host. Names are
/// qualified (`acf:info`); arguments arrive by parameter name, results are JSON.
pub trait Functions {
    fn signature(&self, name: &str) -> Option<FunctionSig>;
    fn call(
        &self,
        name: &str,
        args: serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Value, String>;
    /// A call made during a run: `doc` is the run's candidate, so a function reading the run's
    /// own document reads the candidate, never the saved file. Hosts that cannot honour it fall
    /// back to [`Functions::call`].
    fn call_on(
        &self,
        name: &str,
        args: serde_json::Map<String, serde_json::Value>,
        doc: DocView<'_>,
    ) -> Result<serde_json::Value, String> {
        let _ = doc;
        self.call(name, args)
    }
}

/// No registered functions: for hosts and tests that offer none.
pub struct NoFunctions;
impl Functions for NoFunctions {
    fn signature(&self, _: &str) -> Option<FunctionSig> {
        None
    }
    fn call(
        &self,
        name: &str,
        _: serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        Err(format!("{name} is not registered"))
    }
}

/// What a script is checked and run against: the plugin-built block registry, the registered
/// functions and the `Scope Function` namespace.
pub struct Env<'a> {
    pub registry: &'a pw_core::registry::Registry,
    pub functions: &'a dyn Functions,
    pub namespace: &'a Namespace,
}

/// A script's scope: what `this` is and how often the body runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ScopeKind {
    Block,
    File,
    Run,
    Function,
}

/// The outcome of [`validate`] or [`check_inputs`]. Validation never runs a script.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Validation {
    pub valid: bool,
    pub diagnostics: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<ScriptMetadata>,
    /// [`check_inputs`]: the normalized arguments, when they bind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Arguments>,
    /// [`check_inputs`]: the form descriptor, when it is valid (even if the values are not).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<FormDescriptor>,
}

impl Validation {
    fn failed(d: Diagnostic) -> Self {
        Validation {
            valid: false,
            diagnostics: vec![d],
            metadata: None,
            arguments: None,
            form: None,
        }
    }
}

/// Parses and compiles `source` (a script, or a `Scope Function`) against `env` and reports
/// its metadata. Never runs it.
pub fn validate(source: &str, env: &Env) -> Validation {
    match compiler::check(source, env) {
        Ok(metadata) => Validation {
            valid: true,
            diagnostics: Vec::new(),
            metadata: Some(metadata),
            arguments: None,
            form: None,
        },
        Err(d) => Validation::failed(d),
    }
}

/// [`validate`], then binds `arguments_json` (the argument wire) and checks an optional form
/// descriptor (`form_json`) and the values against it (Nif Kit `configure_script`). The form
/// is reported when it is valid, whether or not the values bind. Never runs the script.
pub fn check_inputs(
    source: &str,
    arguments_json: &str,
    form_json: Option<&str>,
    env: &Env,
) -> Validation {
    let mut report = validate(source, env);
    let Some(metadata) = report.metadata.clone() else {
        return report;
    };
    if let Some(json) = form_json {
        match inputs::parse_form(json).and_then(|form| {
            inputs::check_form(&metadata, &form)?;
            Ok(form)
        }) {
            Ok(form) => report.form = Some(form),
            Err(d) => report.diagnostics.push(d),
        }
    }
    bind_checked(&metadata, arguments_json, &mut report);
    report
}

/// The outcome of [`check_inputs_html`]: [`check_inputs`]' report, whose `form` is the one the
/// HTML form derives, with the sanitized markup beside it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HtmlValidation {
    #[serde(flatten)]
    pub report: Validation,
    /// The sanitized markup, when the form is valid (even if the values are not); the desktop
    /// inserts it through [`form_html::render`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form_html: Option<String>,
    /// The inputs the valid form does not bind, in declaration order: the host shows generated
    /// controls for them under "Other inputs". Empty when the form is rejected.
    pub other_inputs: Vec<String>,
}

/// [`check_inputs`] with the script's HTML form (Nif Kit `configure_script_html`): the form is
/// sanitized against the inputs ([`form_html::html_form`]), its derived descriptor is the
/// report's `form`, and the values are checked against it. A rejected form is a diagnostic
/// with its line and column. Never runs the script.
pub fn check_inputs_html(
    source: &str,
    arguments_json: &str,
    html: &str,
    env: &Env,
) -> HtmlValidation {
    let mut report = validate(source, env);
    let Some(metadata) = report.metadata.clone() else {
        return HtmlValidation {
            report,
            form_html: None,
            other_inputs: Vec::new(),
        };
    };
    let mut form_html = None;
    let mut other_inputs = Vec::new();
    match form_html::html_form(&metadata, html) {
        Ok(built) => {
            other_inputs = metadata
                .inputs
                .iter()
                .filter(|i| !built.form.fields.iter().any(|f| f.input == i.name))
                .map(|i| i.name.clone())
                .collect();
            report.form = Some(built.form);
            form_html = Some(built.html);
        }
        Err(d) => report.diagnostics.push(d),
    }
    bind_checked(&metadata, arguments_json, &mut report);
    HtmlValidation {
        report,
        form_html,
        other_inputs,
    }
}

/// Binds `arguments_json` into `report` and checks the values against its form, if any.
fn bind_checked(metadata: &ScriptMetadata, arguments_json: &str, report: &mut Validation) {
    match inputs::parse_arguments(json_or_empty(arguments_json))
        .and_then(|args| inputs::bind(metadata, args).map(|(args, _)| args))
    {
        Ok(values) => {
            if let Some(form) = &report.form {
                if let Err(d) = inputs::check_form_values(metadata, form, &values) {
                    report.diagnostics.push(d);
                }
            }
            report.arguments = Some(Arguments {
                values,
                schema_fingerprint: metadata.schema_fingerprint.clone(),
            });
        }
        Err(d) => report.diagnostics.push(d),
    }
    report.valid = report.diagnostics.is_empty();
}

/// An empty argument text is the empty map.
fn json_or_empty(json: &str) -> &str {
    if json.trim().is_empty() {
        "{}"
    } else {
        json
    }
}

/// Validates `source` and binds `arguments_json` to its inputs: the normalized arguments a
/// [`run`] takes, fenced to the script's input schema.
pub fn bind_arguments(
    source: &str,
    arguments_json: &str,
    env: &Env,
) -> Result<Arguments, Vec<Diagnostic>> {
    let metadata = compiler::check(source, env).map_err(|d| vec![d])?;
    let args = inputs::parse_arguments(json_or_empty(arguments_json)).map_err(|d| vec![d])?;
    let (values, _) = inputs::bind(&metadata, args).map_err(|d| vec![d])?;
    Ok(Arguments {
        values,
        schema_fingerprint: metadata.schema_fingerprint,
    })
}
