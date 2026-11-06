//! Static type checking and lowering (Nif Kit `script_compiler.rs`), and the [`Namespace`] of
//! `Scope Function` scripts. Handle members are typed against [`document::MEMBERS`] and
//! registered function calls against the host's signatures, so a script that validates only
//! fails at run time on values, never on names or types.
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::console::Severity;
use crate::document::{self, Kind, Op};
use crate::parser::{self, Expr, Statement, Type};
use crate::value::RuntimeValue;
use crate::{
    access, error, functions, inputs, Diagnostic, Effect, Env, Functions, HandleRole, ParamKind,
    ScriptMetadata,
};

/// The `Scope Function` scripts every script may call, by function name (Nif Kit
/// `ScriptLibrary`): plugins' functions and the user's saved ones. A run compiles each one it
/// calls once, when the caller compiles.
#[derive(Default, Clone, Debug)]
pub struct Namespace {
    /// Function name to its origin and source.
    sources: BTreeMap<String, (String, Arc<str>)>,
    bytes: usize,
}
/// Functions one namespace may hold, and their total source size.
pub const MAX_NAMESPACE_FUNCTIONS: usize = 256;
pub const MAX_NAMESPACE_BYTES: usize = 4 * 1024 * 1024;
impl Namespace {
    /// A namespace of `sources` (origin, source), in order. A source that is not a valid
    /// function, or whose name is taken by a different one, is left out and reported.
    pub fn new(sources: &[(String, String)]) -> (Namespace, Vec<Diagnostic>) {
        let mut namespace = Namespace::default();
        let mut diagnostics = Vec::new();
        for (origin, source) in sources {
            if let Err(mut d) = namespace.insert_from(origin, source) {
                d.message = format!("{origin}: {}", d.message);
                diagnostics.push(d);
            }
        }
        (namespace, diagnostics)
    }
    /// Adds a `Scope Function` source; returns the function's name.
    pub fn insert(&mut self, source: &str) -> Result<String, Diagnostic> {
        self.insert_from("", source)
    }
    /// Adds a saved copy's `Scope Function`, from `origin`: a different function of a name the
    /// namespace has is left out.
    pub fn insert_saved(&mut self, origin: &str, source: &str) -> Result<String, Diagnostic> {
        self.insert_from(origin, source)
    }
    fn insert_from(&mut self, origin: &str, source: &str) -> Result<String, Diagnostic> {
        let program = parser::parse(source)?;
        let name = program.function.map(|f| f.name).ok_or_else(|| {
            error(
                "script.namespace",
                "A namespace holds Scope Function scripts",
            )
        })?;
        if functions::NAMES.contains(&name.as_str()) {
            return Err(error(
                "script.namespace",
                format!("Function {name} has the name of a built-in function"),
            ));
        }
        if let Some((_, existing)) = self.sources.get(&name) {
            // The same function again (a saved copy of a plugin's) is not a conflict.
            if &**existing == source {
                return Ok(name);
            }
            return Err(error(
                "script.namespace",
                format!("The namespace already has a function {name}"),
            ));
        }
        if self.sources.len() >= MAX_NAMESPACE_FUNCTIONS
            || self.bytes + source.len() > MAX_NAMESPACE_BYTES
        {
            return Err(error(
                "script.namespace",
                format!("A namespace holds at most {MAX_NAMESPACE_FUNCTIONS} functions and 4 MiB of source"),
            ));
        }
        self.bytes += source.len();
        self.sources
            .insert(name.clone(), (origin.to_owned(), Arc::from(source)));
        Ok(name)
    }
    /// The namespace's function names, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.sources.keys().map(String::as_str)
    }
    /// Each function's name, origin and source.
    pub fn sources(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.sources
            .iter()
            .map(|(name, (origin, source))| (name.as_str(), origin.as_str(), &**source))
    }
    pub fn source_bytes(&self) -> usize {
        self.bytes
    }
    fn source(&self, name: &str) -> Option<&str> {
        self.sources.get(name).map(|(_, s)| &**s)
    }
    /// A function's origin and source.
    pub(crate) fn entry(&self, name: &str) -> Option<(&str, &str)> {
        self.sources.get(name).map(|(o, s)| (o.as_str(), &**s))
    }
}

/// What a compiled script depends on (ADR 0030): if any of it differs, the script compiles again.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptHeader {
    /// Block type to its block type hash.
    pub types: BTreeMap<String, String>,
    /// Registered function to its signature hash.
    pub functions: BTreeMap<String, String>,
    /// The hash of its source and of every `Scope Function` helper it compiles in, so changing a
    /// helper recompiles its callers.
    pub source: String,
    pub format: u16,
}

/// `source`'s header against `env`, compiling it.
pub(crate) fn header(source: &str, env: &Env) -> Result<ScriptHeader, Diagnostic> {
    let program = parser::parse(source)?;
    let linker = Linker::new(env);
    if program.function.is_some() {
        linker.check(program)?;
    } else {
        compile(program, &linker)?;
    }
    let mut text = source.to_owned();
    for name in linker.loaded() {
        text.push_str(linker.library.source(&name).unwrap_or_default());
    }
    let types = (linker.bound.borrow().iter())
        .map(|t| {
            let hash = pw_core::encoding::block_type_hash(env.registry, t);
            (t.clone(), hash.unwrap_or_default())
        })
        .collect();
    let hash =
        |sig: crate::FunctionSig| pw_core::encoding::sha256_hex(format!("{sig:?}").as_bytes());
    let functions = (linker.called.borrow().iter())
        .filter_map(|f| Some((f.clone(), hash(env.functions.signature(f)?))))
        .collect();
    Ok(ScriptHeader {
        types,
        functions,
        source: pw_core::encoding::sha256_hex(text.as_bytes()),
        format: pw_core::encoding::FORMAT_VERSION,
    })
}

/// Parses and type-checks `source` (a script or a `Scope Function`, with its configuration
/// handler) against `env`; returns its metadata. Never runs it.
pub(crate) fn check(source: &str, env: &Env) -> Result<ScriptMetadata, Diagnostic> {
    let program = parser::parse(source)?;
    let metadata = inputs::metadata(&program)?;
    let linker = Linker::new(env);
    if program.function.is_some() {
        linker.check(program)?;
    } else {
        compile(program, &linker)?;
    }
    // The configuration handler type-checks as its own body.
    if metadata.configure {
        compile_configure(parser::parse(source)?, &linker)?;
    }
    Ok(metadata)
}
#[derive(Clone)]
pub(crate) struct Expression {
    pub ty: Type,
    pub node: ExpressionNode,
}
#[derive(Clone)]
pub(crate) enum ExpressionNode {
    Literal(RuntimeValue),
    Slot(usize),
    Array(Vec<Expression>),
    Index(Box<Expression>, Box<Expression>),
    /// A handle member that returns a value.
    Member {
        receiver: Box<Expression>,
        op: Op,
        args: Vec<Expression>,
    },
    Unary(String, Box<Expression>),
    Binary(Box<Expression>, String, Box<Expression>),
    Walk(Box<Expression>, String),
    Function(String, Vec<Expression>),
    /// One field of a struct value.
    Field(Box<Expression>, usize),
    /// A struct value with every field at its declared default.
    NewStruct(Arc<StructInfo>),
}
/// A declared struct: field names, types and runtime defaults, in declaration order.
#[derive(Debug)]
pub(crate) struct StructInfo {
    pub names: Arc<[String]>,
    pub types: Vec<Type>,
    pub defaults: Vec<RuntimeValue>,
}
/// One step from a variable to the place an assignment writes.
#[derive(Clone)]
pub(crate) enum Step {
    Field(usize),
    Index(Expression),
}
#[derive(Clone)]
pub(crate) enum Instruction {
    Declare {
        slot: usize,
        value: Option<Expression>,
    },
    Assign {
        slot: usize,
        value: Expression,
    },
    IndexAssign {
        slot: usize,
        index: Expression,
        value: Expression,
    },
    /// A handle member used as a statement (one that changes the document).
    Member {
        receiver: Expression,
        op: Op,
        args: Vec<Expression>,
    },
    /// A registered function call, its arguments by parameter name; its `json` result lands
    /// in `result`.
    Register {
        name: String,
        args: Vec<(String, Expression)>,
        result: usize,
        facts: Arc<CallFacts>,
    },
    For {
        slot: usize,
        source: Expression,
        body: Arc<[Instruction]>,
    },
    If {
        condition: Expression,
        then_body: Arc<[Instruction]>,
        else_body: Arc<[Instruction]>,
    },
    /// Writes a struct field or array entry reached from a local variable.
    PathAssign {
        slot: usize,
        steps: Vec<Step>,
        value: Expression,
    },
    /// A console message: `print`, `report`, `warn`, `error`.
    Output(Severity, Expression),
    /// `pass()`: the script's verdict.
    Pass,
    /// `emit(file, name)`: keeps a `Scope Run` document as an output.
    Emit(Expression),
    /// The source line of what follows; read for free, so it spends no step.
    Line(u32),
    /// Stops this job with the message; nothing it changed is kept.
    Fail(Expression),
    /// Calls a function of the script's namespace: `args` fill its inputs, in order (missing
    /// ones are their defaults), and its result lands in `result`.
    Invoke {
        function: Arc<Function>,
        args: Vec<Expression>,
        result: Option<usize>,
    },
    /// Ends the current function, with its result.
    Return(Option<Expression>),
    /// `set(Input, value)` in `Scope Configure`: the input's value the form shows.
    SetInput {
        input: String,
        value: Expression,
    },
    /// `choices(Input, values[, labels])` in `Scope Configure`: the values the input's control
    /// offers, with optional labels.
    Choices {
        input: String,
        values: Expression,
        labels: Option<Expression>,
    },
}

/// The built-in struct a `Scope Configure` handler reads files as (`Files`).
pub(crate) const FILE_INFO: &str = "FileInfo";
/// `FileInfo` fields, in order: see [`crate::FileInfo`].
pub(crate) const FILE_INFO_FIELDS: [(&str, Type); 5] = [
    ("name", Type::String),
    ("ref", Type::String),
    ("kind", Type::String),
    ("blocks", Type::Int),
    ("selected", Type::Bool),
];
/// A registered call's arguments, by parameter name.
type NamedArgs = Vec<(String, Expression)>;
/// What a registered function declares, compiled into each call to it.
#[derive(Debug)]
pub(crate) struct CallFacts {
    pub effect: Effect,
    pub handle: Option<HandleRole>,
    pub shares: Option<Vec<String>>,
}
/// A compiled `Scope Function`: its inputs are slots `0..inputs.len()` of its own frame.
pub(crate) struct Function {
    pub name: String,
    pub inputs: Vec<(String, Type)>,
    pub returns: Option<Type>,
    pub body: Arc<[Instruction]>,
    pub slots: usize,
}
/// The functions a script may call while it compiles: its namespace's, compiled once per run
/// on first call, and the host's registered functions.
pub(crate) struct Linker<'a> {
    library: &'a Namespace,
    functions: &'a dyn Functions,
    compiled: RefCell<HashMap<String, Arc<Function>>>,
    /// Functions being compiled, innermost last: a call back into one is recursion.
    active: RefCell<Vec<String>>,
    /// Defaults of each compiled function's inputs, filled in at call sites.
    defaults: RefCell<HashMap<String, Vec<Option<Expression>>>>,
    /// Whether `execute` functions may be called: the caller's, for every function it loads.
    execute: bool,
    /// The block registry, for fields the compiler can resolve.
    registry: &'a pw_core::registry::Registry,
    /// The block types its accesses resolved against, for the header.
    bound: RefCell<BTreeSet<String>>,
    /// The registered functions it calls, for the header.
    called: RefCell<BTreeSet<String>>,
}
/// Functions one run may compile, and how deep their calls may nest.
const MAX_FUNCTIONS: usize = 64;
pub(crate) const MAX_CALL_DEPTH: usize = 16;
impl<'a> Linker<'a> {
    pub(crate) fn new(env: &'a Env) -> Self {
        Linker {
            library: env.namespace,
            functions: env.functions,
            compiled: RefCell::new(HashMap::new()),
            active: RefCell::new(Vec::new()),
            defaults: RefCell::new(HashMap::new()),
            execute: env.execute,
            registry: env.registry,
            bound: RefCell::default(),
            called: RefCell::default(),
        }
    }
    /// A namespace function compiled on its own, with its inputs' defaults.
    pub(crate) fn compiled(
        &self,
        name: &str,
    ) -> Result<(Arc<Function>, Vec<Option<Expression>>), Diagnostic> {
        let function = self.function(name)?;
        let defaults = self
            .defaults
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or_default();
        Ok((function, defaults))
    }
    /// The namespace functions compiled so far: everything a script loads, for its consent.
    pub(crate) fn loaded(&self) -> Vec<String> {
        let mut names: Vec<String> = self.compiled.borrow().keys().cloned().collect();
        names.sort();
        names
    }
    /// Type-checks a `Scope Function` program itself, as a call would compile it.
    pub(crate) fn check(&self, program: parser::Program) -> Result<(), Diagnostic> {
        let name = program
            .function
            .as_ref()
            .map(|f| f.name.clone())
            .unwrap_or_default();
        self.active.borrow_mut().push(name);
        let built = compile_function(program, self);
        self.active.borrow_mut().pop();
        built.map(|_| ())
    }
    fn has(&self, name: &str) -> bool {
        self.library.source(name).is_some()
    }
    /// The named function, compiled on first use; recursion is refused.
    fn function(&self, name: &str) -> Result<Arc<Function>, Diagnostic> {
        if let Some(f) = self.compiled.borrow().get(name) {
            return Ok(f.clone());
        }
        if self.active.borrow().iter().any(|n| n == name) {
            let chain = self.active.borrow().join(" -> ");
            return Err(failure(format!(
                "Function {name} calls itself ({chain} -> {name}); functions do not recurse"
            )));
        }
        if self.compiled.borrow().len() >= MAX_FUNCTIONS {
            return Err(failure(format!(
                "A run compiles at most {MAX_FUNCTIONS} functions"
            )));
        }
        let source = self
            .library
            .source(name)
            .ok_or_else(|| failure(format!("Unknown function {name}")))?;
        let program = parser::parse(source).map_err(|d| {
            error(
                "script.parse",
                format!(
                    "Function {name}: line {}: {}",
                    d.line.unwrap_or(1),
                    d.message
                ),
            )
        })?;
        self.active.borrow_mut().push(name.to_owned());
        let built = compile_function(program, self);
        self.active.borrow_mut().pop();
        let (function, defaults) =
            built.map_err(|d| error(&d.code, format!("Function {name}: {}", d.message)))?;
        let function = Arc::new(function);
        self.compiled
            .borrow_mut()
            .insert(name.to_owned(), function.clone());
        self.defaults.borrow_mut().insert(name.to_owned(), defaults);
        Ok(function)
    }
}
struct Binding {
    name: String,
    ty: Type,
    slot: usize,
    initialized: bool,
    immutable: bool,
}
pub(crate) struct Compiled {
    pub scope: parser::Scope,
    /// `where`: decides which of the captured scope's entries are jobs at all.
    pub filter: Option<Expression>,
    pub body: Arc<[Instruction]>,
    pub slots: usize,
    /// What the script can read, write and call, for the scheduler.
    pub access: access::Access,
}
struct Compiler<'n, 'a> {
    bindings: Vec<Binding>,
    next: usize,
    structs: HashMap<String, Arc<StructInfo>>,
    namespace: &'n Linker<'a>,
    /// In a function, its result type (`Some(None)` when it returns nothing).
    returns: Option<Option<Type>>,
    temporaries: usize,
    /// In `Scope Configure`: the inputs `set` and `choices` name, with their types.
    configure: Option<Vec<(String, Type)>>,
    /// The entry script's scope, `None` in a function: `emit` belongs to `Scope Run`.
    scope: Option<parser::Scope>,
    /// Slots whose block type is known here.
    narrowed: HashMap<usize, String>,
    /// What's known to be present here: `B.Has("f")` and `x != null` narrow `T?` to `T` until
    /// anything could change it.
    present: RefCell<HashSet<Present>>,
    /// Bumped by everything that drops `present`, so a branch can tell one of its paths did.
    forgotten: Cell<u64>,
    /// Slots assigned so far, so a branch can tell what its paths reassigned.
    reassigned: Vec<usize>,
}

/// Something a presence check established.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Present {
    Slot(usize),
    Field(usize, String),
}
fn failure(msg: impl Into<String>) -> Diagnostic {
    error("script.type", msg)
}
/// Every expression result, including receiver shortcuts, checks its binding context.
fn expression_result(
    ty: Type,
    node: ExpressionNode,
    expected: Option<&Type>,
) -> Result<Expression, Diagnostic> {
    let fits = |e: &Type| match e {
        Type::Nullable(inner) => ty == Type::Untyped || ty == *e || compatible(&ty, inner),
        _ => *e == ty,
    };
    if expected.is_some_and(|e| !fits(e)) {
        return Err(failure(format!(
            "Expected {:?}, found {:?}",
            expected.unwrap(),
            ty
        )));
    }
    Ok(Expression { ty, node })
}
fn literal_type(v: &parser::Literal) -> Result<Type, Diagnostic> {
    use parser::Literal;
    Ok(match v {
        Literal::Bool(_) => Type::Bool,
        Literal::Str(_) => Type::String,
        Literal::Int(_) => Type::Int,
        Literal::Big(_) => return Err(failure("Integer literal exceeds signed 64-bit range")),
        Literal::Float(_) => Type::Float,
        Literal::Null | Literal::Array(_) => Type::Untyped,
    })
}
/// Whether statements could change a field or call anything, with the variables they assign.
fn changes(statements: &[Statement], names: &mut Vec<String>) -> bool {
    let mut any = false;
    for s in statements {
        any |= match s {
            Statement::Assign { target, .. } => {
                if let Expr::Variable(name) = target {
                    names.push(name.clone());
                }
                true
            }
            Statement::For { variable, body, .. } => {
                names.push(variable.clone());
                changes(body, names)
            }
            Statement::If {
                then_body,
                else_body,
                ..
            } => changes(then_body, names) | changes(else_body, names),
            Statement::Method { .. } | Statement::Expression(_) => true,
            Statement::Declare { value, .. } => matches!(value, Some(Expr::Call(..))),
            _ => false,
        };
    }
    any
}

fn compatible(actual: &Type, expected: &Type) -> bool {
    actual == expected
        || matches!(
            (actual, expected),
            (Type::Block, Type::String) | (Type::Int, Type::Float)
        )
        || match (actual, expected) {
            (Type::Array(a), Type::Array(b)) => compatible(a, b),
            (Type::Untyped, Type::Nullable(_)) => true,
            (a, Type::Nullable(b)) => compatible(a, b),
            _ => false,
        }
}
impl Compiler<'_, '_> {
    /// Rejects struct types that no `Struct` declares.
    fn known(&self, ty: &Type) -> Result<(), Diagnostic> {
        match ty {
            Type::Struct(name) if !self.structs.contains_key(name) => {
                Err(failure(format!("Unknown type {name}")))
            }
            Type::Array(item) => self.known(item),
            _ => Ok(()),
        }
    }
    /// The variable, fields and indexes an assignment target names, and its type.
    fn place(&self, target: Expr) -> Result<(usize, Vec<Step>, Type), Diagnostic> {
        match target {
            Expr::Variable(name) => {
                if name == "this" {
                    return Err(failure("this is immutable"));
                }
                let b = self.binding(&name)?;
                if b.immutable {
                    return Err(failure("Input bindings are immutable"));
                }
                if !b.initialized {
                    return Err(failure(format!("Variable {name} is uninitialized")));
                }
                Ok((b.slot, Vec::new(), b.ty.clone()))
            }
            Expr::Property(inner, field) => {
                let (slot, mut steps, ty) = self.place(*inner)?;
                let Type::Struct(name) = &ty else {
                    return Err(failure("Field assignment requires a struct"));
                };
                let info = &self.structs[name];
                let index = info
                    .names
                    .iter()
                    .position(|n| *n == field)
                    .ok_or_else(|| failure(format!("{name} has no field {field}")))?;
                steps.push(Step::Field(index));
                Ok((slot, steps, info.types[index].clone()))
            }
            Expr::Index(inner, index) => {
                let (slot, mut steps, ty) = self.place(*inner)?;
                let Type::Array(item) = ty else {
                    return Err(failure("Index assignment requires an array"));
                };
                steps.push(Step::Index(self.expr(*index, Some(&Type::Int))?));
                Ok((slot, steps, *item))
            }
            _ => Err(failure("Invalid assignment target")),
        }
    }
    fn binding(&self, name: &str) -> Result<&Binding, Diagnostic> {
        self.bindings
            .iter()
            .rev()
            .find(|b| b.name == name)
            .ok_or_else(|| error("script.binding", format!("Unknown variable {name}")))
    }
    fn declare(&mut self, name: String, ty: Type, initialized: bool) -> Result<usize, Diagnostic> {
        if name == "this"
            || [
                "Name", "Input", "Scope", "Block", "File", "For", "for", "loop", "if", "else",
                "endif", "end", "where", "walk", "block", "file", "int", "float", "bool", "string",
                "json", "array",
            ]
            .contains(&name.as_str())
            || functions::NAMES.contains(&name.as_str())
            || self.structs.contains_key(&name)
            || self.bindings.iter().any(|b| b.name == name)
        {
            return Err(failure(format!(
                "Variable {name} is reserved or shadows an existing binding"
            )));
        }
        let slot = self.next;
        self.next += 1;
        self.bindings.push(Binding {
            name,
            ty,
            slot,
            initialized,
            immutable: false,
        });
        Ok(slot)
    }
    fn expr(&self, expr: Expr, expected: Option<&Type>) -> Result<Expression, Diagnostic> {
        let (ty, node) = match expr {
            Expr::Literal(v) => {
                let ty = literal_type(&v)?;
                (ty, ExpressionNode::Literal(RuntimeValue::from_literal(v)))
            }
            Expr::Variable(name) => {
                let b = self.binding(&name)?;
                if !b.initialized {
                    return Err(failure(format!("Variable {name} is uninitialized")));
                }
                let ty = match &b.ty {
                    Type::Nullable(inner)
                        if self.present.borrow().contains(&Present::Slot(b.slot)) =>
                    {
                        (**inner).clone()
                    }
                    ty => ty.clone(),
                };
                (ty, ExpressionNode::Slot(b.slot))
            }
            Expr::Array(items) => {
                let expected_item = match expected {
                    Some(Type::Array(t)) => Some(t.as_ref()),
                    _ => None,
                };
                let mut values = vec![];
                let mut item_type = expected_item.cloned();
                for item in items {
                    let e = self.expr(item, item_type.as_ref())?;
                    if item_type.as_ref().is_some_and(|t| *t != e.ty) {
                        return Err(failure("Array items must have one type"));
                    }
                    item_type = Some(e.ty.clone());
                    values.push(e);
                }
                let ty = item_type
                    .ok_or_else(|| failure("Empty array needs an explicit array<T> type"))?;
                (Type::Array(Box::new(ty)), ExpressionNode::Array(values))
            }
            Expr::Index(array, index) => {
                let array = self.expr(*array, None)?;
                let index = self.expr(*index, Some(&Type::Int))?;
                let Type::Array(ty) = &array.ty else {
                    return Err(failure("Indexing requires an array"));
                };
                (
                    (**ty).clone(),
                    ExpressionNode::Index(Box::new(array), Box::new(index)),
                )
            }
            Expr::Property(receiver, name) => {
                let receiver = self.expr(*receiver, None)?;
                {
                    if let Type::Struct(owner) = &receiver.ty {
                        let info = self.structs[owner].clone();
                        let index = info
                            .names
                            .iter()
                            .position(|n| *n == name)
                            .ok_or_else(|| failure(format!("{owner} has no field {name}")))?;
                        return expression_result(
                            info.types[index].clone(),
                            ExpressionNode::Field(Box::new(receiver), index),
                            expected,
                        );
                    }
                    if receiver.ty == Type::Json {
                        return Err(failure(format!(
                            "json {name} takes one JSON Pointer path string, such as {name}(\"\")"
                        )));
                    }
                    // A name no member has is a field: `B.label` is `B.Get("label")`.
                    if receiver.ty == Type::Block && !document::is_member(&name) {
                        let (ty, op) = self.read(&receiver, &name)?;
                        let mut args = vec![Expression {
                            ty: Type::String,
                            node: ExpressionNode::Literal(RuntimeValue::Str(name)),
                        }];
                        self.bind_slot(&receiver, op, &mut args);
                        return expression_result(
                            ty,
                            ExpressionNode::Member {
                                receiver: Box::new(receiver),
                                op,
                                args,
                            },
                            expected,
                        );
                    }
                    let member = member(&receiver.ty, &name)?;
                    if !member.property {
                        return Err(failure(format!("{name} takes arguments: {name}(...)")));
                    }
                    let call = self.member_call(receiver, &name, Vec::new())?;
                    let ty = call.returns.expect("properties return a value");
                    (
                        ty,
                        ExpressionNode::Member {
                            receiver: Box::new(call.receiver),
                            op: call.op,
                            args: call.args,
                        },
                    )
                }
            }
            Expr::Call(name, _) if registered(&name) => {
                return Err(failure(format!(
                    "Call the registered function {name} on its own line: `json r = {name}(...)`, `r = {name}(...)` or `return {name}(...)`"
                )))
            }
            Expr::Call(name, _) if self.calls_namespace(&name) => {
                return Err(failure(format!(
                    "Call the function {name} on its own line: `T x = {name}(...)`, `x = {name}(...)`, `{name}(...)` or `return {name}(...)`"
                )))
            }
            Expr::Call(name, args) => {
                let args = args
                    .into_iter()
                    .map(|a| self.expr(a, None))
                    .collect::<Result<Vec<_>, _>>()?;
                let types: Vec<Type> = args.iter().map(|a| a.ty.clone()).collect();
                let ty = functions::signature(&name, &types)?;
                (ty, ExpressionNode::Function(name, args))
            }
            Expr::MethodCall(receiver, name, args) => {
                let receiver = self.expr(*receiver, None)?;
                if receiver.ty == Type::Json {
                    let mut all = vec![receiver];
                    for a in args {
                        all.push(self.expr(a, None)?);
                    }
                    let name = format!("json.{name}");
                    let types: Vec<Type> = all.iter().map(|a| a.ty.clone()).collect();
                    let ty = functions::signature(&name, &types)?;
                    return expression_result(ty, ExpressionNode::Function(name, all), expected);
                }
                let call = self.member_call(receiver, &name, args)?;
                let ty = call.returns.ok_or_else(|| {
                    failure(format!(
                        "{name} changes the document; use it as a statement"
                    ))
                })?;
                (
                    ty,
                    ExpressionNode::Member {
                        receiver: Box::new(call.receiver),
                        op: call.op,
                        args: call.args,
                    },
                )
            }
            Expr::Unary(op, value) => {
                let value = self.expr(*value, None)?;
                let ty = match op.as_str() {
                    "~" if value.ty == Type::Int => Type::Int,
                    "!" if value.ty == Type::Bool => Type::Bool,
                    "-" if matches!(value.ty, Type::Int | Type::Float) => value.ty.clone(),
                    _ => return Err(failure("Unary operator has incompatible operand type")),
                };
                (ty, ExpressionNode::Unary(op, Box::new(value)))
            }
            Expr::Binary(left, op, right) if op == "??" => {
                let left = self.expr(*left, None)?;
                let Type::Nullable(inner) = left.ty.clone() else {
                    return Err(failure("?? needs a nullable value on its left"));
                };
                let right = self.expr(*right, Some(&inner))?;
                (
                    *inner,
                    ExpressionNode::Binary(Box::new(left), op, Box::new(right)),
                )
            }
            Expr::Binary(left, op, right) => {
                let left = self.expr(*left, None)?;
                // Short-circuit `&&` carries a left-hand presence check into its right.
                let carried = if op == "&&" {
                    let facts = self.presence(&left);
                    let mut present = self.present.borrow_mut();
                    facts.into_iter().filter(|f| present.insert(f.clone())).collect()
                } else {
                    vec![]
                };
                let right = self.binary_right(*right, &op, &left);
                for f in carried {
                    self.present.borrow_mut().remove(&f);
                }
                let right = right?;
                if let (
                    ExpressionNode::Member { op: Op::Type, .. },
                    ExpressionNode::Literal(RuntimeValue::Str(t)),
                ) = (&left.node, &right.node)
                {
                    if self.namespace.registry.template(t).is_some() {
                        return Err(error(
                            "script.type-is-template",
                            format!("`Type` is a block's base type, and {t} is a template: use Is"),
                        ));
                    }
                }
                let ty = {
                    if !compatible(&right.ty, &left.ty) {
                        return Err(failure("Binary operator has incompatible operand types"));
                    }
                    match op.as_str() {
                        "&&" | "||" if left.ty == Type::Bool => Type::Bool,
                        "==" | "!="
                            if !matches!(left.ty, Type::Untyped | Type::Json | Type::Struct(_)) =>
                        {
                            Type::Bool
                        }
                        "<" | "<=" | ">" | ">=" if matches!(left.ty, Type::Int | Type::Float) => {
                            Type::Bool
                        }
                        "+" if left.ty == Type::String => Type::String,
                        "+" | "-" | "*" | "/" | "%"
                            if matches!(left.ty, Type::Int | Type::Float) =>
                        {
                            left.ty.clone()
                        }
                        "&" | "|" | "^" | "<<" | ">>" if left.ty == Type::Int => Type::Int,
                        _ => return Err(failure("Binary operator has incompatible operand types")),
                    }
                };
                (
                    ty,
                    ExpressionNode::Binary(Box::new(left), op, Box::new(right)),
                )
            }
            Expr::Walk(root, edges) => {
                let root = self.expr(*root, None)?;
                if !matches!(root.ty, Type::Block | Type::String) {
                    return Err(failure(
                        "walk root must be a block handle or explicit block ID string",
                    ));
                }
                (
                    Type::Array(Box::new(Type::Block)),
                    ExpressionNode::Walk(Box::new(root), edges),
                )
            }
        };
        expression_result(ty, node, expected)
    }
    /// A field accessor against the registry, where the block's type is known and the field
    /// is a literal (design §4): an unknown name is `script.unknown-field`, a value of the wrong
    /// type `script.field-type`, and `Get` returns the field's own type. Otherwise it's checked
    /// at run time, by the same rules.
    fn resolve_field(
        &self,
        receiver: &Expression,
        member: &document::Member,
        args: &[Expression],
    ) -> Result<(Op, Option<Type>), Diagnostic> {
        use pw_core::registry::FieldType as F;
        let plain = (member.op, member.returns.and_then(Kind::ty));
        if !matches!(
            member.op,
            Op::Get
                | Op::Set
                | Op::Append
                | Op::HasField
                | Op::Size
                | Op::TypeOf
                | Op::GetString
                | Op::GetInt
                | Op::GetFloat
                | Op::GetBool
                | Op::RemoveAt
                | Op::Clear
        ) {
            return Ok(plain);
        }
        // A literal-name `Get` is `B.field`: one resolution path.
        if member.op == Op::Get && args.len() == 1 {
            if let ExpressionNode::Literal(RuntimeValue::Str(field)) = &args[0].node {
                let (ty, op) = self.read(receiver, field)?;
                return Ok((op, Some(ty)));
            }
        }
        let (Some(ty), Some(ExpressionNode::Literal(RuntimeValue::Str(field)))) =
            (self.static_type(receiver), args.first().map(|a| &a.node))
        else {
            return Ok(plain);
        };
        self.namespace.bound.borrow_mut().insert(ty.clone());
        let declared = document::declared_field(self.namespace.registry, &ty, field)?;
        let Some(declared) = declared else {
            return Ok(plain);
        };
        if matches!(member.op, Op::Set | Op::Append) {
            let given = &args[1].ty;
            let fields = self.namespace.registry.fields(&ty);
            let required = fields.iter().any(|f| f.name == *field && f.required);
            let null = matches!(args[1].node, ExpressionNode::Literal(RuntimeValue::Null));
            if required && (null || matches!(given, Type::Nullable(_))) {
                return Err(error(
                    "script.field-type",
                    format!("{field} is required, so it can't be null"),
                ));
            }
            let given = match given {
                Type::Nullable(inner) => inner.as_ref(),
                other => other,
            };
            // No index replaces the whole field, a list included.
            let whole = member.op == Op::Set && args.len() == 2;
            let item = match declared {
                F::StringList if whole => {
                    matches!(given, Type::Array(item) if **item == Type::String)
                }
                F::String | F::StringList => given == &Type::String,
                F::Int => given == &Type::Int,
                F::Float => matches!(given, Type::Int | Type::Float),
                F::Bool => given == &Type::Bool,
                F::Json => true,
            };
            if !item && !matches!(given, Type::Json | Type::Untyped) {
                return Err(error(
                    "script.field-type",
                    format!("{field} doesn't take {}", inputs::type_text(given)),
                ));
            }
        }
        if member.op == Op::Get {
            return Ok(match declared {
                F::String | F::StringList => (Op::GetString, Some(Type::String)),
                F::Int => (Op::GetInt, Some(Type::Int)),
                F::Float => (Op::GetFloat, Some(Type::Float)),
                F::Bool => (Op::GetBool, Some(Type::Bool)),
                F::Json => plain,
            });
        }
        Ok(plain)
    }
    /// The block type a receiver is known to have: from `where` or an enclosing
    /// `if x.Type == "t"`.
    fn static_type(&self, receiver: &Expression) -> Option<String> {
        let ExpressionNode::Slot(slot) = receiver.node else {
            return None;
        };
        self.narrowed.get(&slot).cloned()
    }
    /// A write or a call could have changed anything a presence check established.
    fn forget(&self) {
        self.present.borrow_mut().clear();
        self.forgotten.set(self.forgotten.get() + 1);
    }

    /// `slot` holds another value now, so nothing known about the old one stands.
    fn reassign(&mut self, slot: usize) {
        self.narrowed.remove(&slot);
        self.reassigned.push(slot);
        self.forget();
    }

    /// A loop's body runs again after its last statement, so what it changes must be forgotten
    /// before its first: a read at the top sees the writes at the bottom.
    fn before_loop(&mut self, body: &[Statement]) {
        let mut names = Vec::new();
        if changes(body, &mut names) {
            self.forget();
        }
        for name in names {
            if let Ok(slot) = self.binding(&name).map(|b| b.slot) {
                self.reassign(slot);
            }
        }
    }

    /// The right operand of a binary operator, typed against its left.
    fn binary_right(
        &self,
        right: Expr,
        op: &str,
        left: &Expression,
    ) -> Result<Expression, Diagnostic> {
        if matches!(op, "*" | "/") && matches!(left.ty, Type::Int | Type::Float) {
            self.expr(right, None)
        } else {
            self.expr(right, Some(&left.ty))
        }
    }

    /// What reading `field` of `receiver` gives, and the op that reads it: the declared type when
    /// the block's type is known (`T` required, `T?` optional), else `json?` from its concrete block.
    fn read(&self, receiver: &Expression, field: &str) -> Result<(Type, Op), Diagnostic> {
        let unknown = (Type::Nullable(Box::new(Type::Json)), Op::ReadJson);
        let present = matches!(receiver.node, ExpressionNode::Slot(s)
            if self.present.borrow().contains(&Present::Field(s, field.to_owned())));
        let Some(ty) = self.static_type(receiver) else {
            return Ok(if present {
                (Type::Json, Op::ReadJson)
            } else {
                unknown
            });
        };
        self.namespace.bound.borrow_mut().insert(ty.clone());
        let registry = self.namespace.registry;
        if document::declared_field(registry, &ty, field)?.is_none() {
            return Ok(if present {
                (Type::Json, Op::ReadJson)
            } else {
                unknown
            });
        }
        let fields = registry.fields(&ty);
        let Some(decl) = fields.iter().find(|f| f.name == field) else {
            return Ok(unknown);
        };
        use pw_core::registry::FieldType as F;
        let value = match decl.ty {
            F::String => Type::String,
            F::Int => Type::Int,
            F::Float => Type::Float,
            F::Bool => Type::Bool,
            F::StringList => Type::Array(Box::new(Type::String)),
            F::Json => Type::Json,
        };
        Ok(if decl.required || present {
            (value, Op::Read)
        } else {
            (Type::Nullable(Box::new(value)), Op::Read)
        })
    }

    /// A field read on a known type carries its slot, so it reads the row and not a name.
    fn bind_slot(&self, receiver: &Expression, op: Op, args: &mut Vec<Expression>) {
        let (Op::Read, Some(ty), Some(ExpressionNode::Literal(RuntimeValue::Str(field)))) = (
            op,
            self.static_type(receiver),
            args.first().map(|a| &a.node),
        ) else {
            return;
        };
        if let Some(slot) = document::slot_of(self.namespace.registry, &ty, field) {
            args.push(Expression {
                ty: Type::Int,
                node: ExpressionNode::Literal(RuntimeValue::Int(slot as i64)),
            });
        }
    }

    /// What a condition establishes when it's true: `x != null`, `B.f != null` and a literal
    /// `B.Has("f")`, through `&&`.
    fn presence(&self, condition: &Expression) -> Vec<Present> {
        let field = |e: &Expression| -> Option<Present> {
            let ExpressionNode::Member { receiver, args, .. } = &e.node else {
                return None;
            };
            let ExpressionNode::Slot(slot) = receiver.node else {
                return None;
            };
            match &args.first()?.node {
                ExpressionNode::Literal(RuntimeValue::Str(f)) => {
                    Some(Present::Field(slot, f.clone()))
                }
                _ => None,
            }
        };
        match &condition.node {
            ExpressionNode::Binary(l, op, r) if op == "&&" => {
                let mut out = self.presence(l);
                out.extend(self.presence(r));
                out
            }
            ExpressionNode::Binary(l, op, r)
                if op == "!=" && matches!(r.node, ExpressionNode::Literal(RuntimeValue::Null)) =>
            {
                match &l.node {
                    ExpressionNode::Slot(s) => vec![Present::Slot(*s)],
                    ExpressionNode::Member {
                        op: Op::Read | Op::ReadJson,
                        ..
                    } => field(l).into_iter().collect(),
                    _ => vec![],
                }
            }
            ExpressionNode::Member {
                op: Op::HasField, ..
            } => field(condition).into_iter().collect(),
            _ => vec![],
        }
    }

    /// `x.Type == "t"` as (slot, type), when a branch can narrow on it. `Is` classifies and narrows
    /// nothing: a flat type can carry a tag with other fields (ADR 0031). `Type` is always the base,
    /// so this covers `t`'s templates, whose layout is `t`'s.
    fn narrowing(&self, condition: &Expression) -> Option<(usize, String)> {
        let ExpressionNode::Binary(left, op, right) = &condition.node else {
            return None;
        };
        let ExpressionNode::Member {
            receiver,
            op: Op::Type,
            ..
        } = &left.node
        else {
            return None;
        };
        let ExpressionNode::Slot(slot) = receiver.node else {
            return None;
        };
        match &right.node {
            ExpressionNode::Literal(RuntimeValue::Str(t))
                if op == "==" && self.namespace.registry.get(t).is_some() =>
            {
                Some((slot, t.clone()))
            }
            _ => None,
        }
    }

    /// `receiver.Name(args)` against the member table: its arguments typed against the
    /// member's parameters.
    fn member_call(
        &self,
        receiver: Expression,
        name: &str,
        args: Vec<Expr>,
    ) -> Result<MemberCall, Diagnostic> {
        if receiver.ty == Type::Json {
            return Err(failure(format!(
                "json {name} returns a value; assign it or use it in an expression"
            )));
        }
        let member = member(&receiver.ty, name)?;
        if args.len() > member.params.len() || args.len() + member.optional < member.params.len() {
            return Err(failure(format!(
                "{name} takes {} argument(s)",
                member.params.len()
            )));
        }
        let mut compiled = Vec::with_capacity(args.len());
        for (index, (kind, arg)) in member.params.iter().zip(args).enumerate() {
            let empty = matches!(&arg, Expr::Array(items) if items.is_empty());
            let value = match kind.ty() {
                Some(expected) => {
                    let value = self.expr(arg, empty.then_some(&expected))?;
                    if !compatible(&value.ty, &expected) {
                        return Err(failure(format!(
                            "Argument {} of {name} must be {}",
                            index + 1,
                            inputs::type_text(&expected)
                        )));
                    }
                    value
                }
                None if empty => Expression {
                    ty: Type::Untyped,
                    node: ExpressionNode::Literal(RuntimeValue::Array(Vec::new())),
                },
                None => {
                    let value = self.expr(arg, None)?;
                    if holds_file(&value.ty) {
                        return Err(failure(format!(
                            "{name} stores scalars, arrays, structs and json; a file is none of them"
                        )));
                    }
                    value
                }
            };
            compiled.push(value);
        }
        let (op, returns) = self.resolve_field(&receiver, member, &compiled)?;
        self.bind_slot(&receiver, op, &mut compiled);
        Ok(MemberCall {
            receiver,
            op,
            args: compiled,
            returns,
            writes: member.writes,
        })
    }
    /// A registered function call's arguments by parameter name, typed against the host's
    /// signature. Only read functions may be called.
    fn registered(
        &self,
        name: &str,
        args: Vec<Expr>,
    ) -> Result<(NamedArgs, Arc<CallFacts>), Diagnostic> {
        self.namespace.called.borrow_mut().insert(name.to_owned());
        let signature = self.namespace.functions.signature(name).ok_or_else(|| {
            error(
                "script.unknown-function",
                format!("{name} is not a registered function"),
            )
        })?;
        match signature.effect {
            Effect::Read => {}
            Effect::Write => {
                return Err(error(
                    "script.write-function",
                    format!("{name} writes; a script changes documents through its handles and calls only read functions"),
                ))
            }
            Effect::Execute if !self.namespace.execute => {
                return Err(error(
                    "script.write-function",
                    format!("{name} runs something; only an action declaring `execute: true` may call it"),
                ))
            }
            Effect::Execute => {}
        }
        if args.len() > signature.params.len() {
            return Err(failure(format!(
                "{name} takes at most {} arguments",
                signature.params.len()
            )));
        }
        let mut given = args.into_iter();
        let mut out = Vec::new();
        for (param, kind, required) in &signature.params {
            let Some(arg) = given.next() else {
                if *required {
                    return Err(failure(format!("{name} needs its parameter {param}")));
                }
                continue;
            };
            let expected = match kind {
                ParamKind::Text => Type::String,
                ParamKind::Int => Type::Int,
                ParamKind::Bool => Type::Bool,
                ParamKind::List => Type::Array(Box::new(Type::String)),
            };
            let empty = matches!(&arg, Expr::Array(items) if items.is_empty());
            let value = self.expr(arg, empty.then_some(&expected))?;
            if !compatible(&value.ty, &expected) {
                return Err(failure(format!(
                    "{name} parameter {param} takes {}",
                    inputs::type_text(&expected)
                )));
            }
            out.push((param.clone(), value));
        }
        let facts = CallFacts {
            effect: signature.effect,
            handle: signature.handle,
            shares: signature.shares,
        };
        Ok((out, Arc::new(facts)))
    }
    /// Whether `name` is a function of the namespace rather than a built-in.
    fn calls_namespace(&self, name: &str) -> bool {
        !registered(name) && !functions::NAMES.contains(&name) && self.namespace.has(name)
    }
    /// A call to a namespace function, with every input filled (defaults for missing ones).
    fn invoke(
        &mut self,
        name: &str,
        args: Vec<Expr>,
        result: Option<usize>,
    ) -> Result<(Instruction, Option<Type>), Diagnostic> {
        let function = self.namespace.function(name)?;
        if args.len() > function.inputs.len() {
            return Err(failure(format!(
                "{name} takes at most {} arguments",
                function.inputs.len()
            )));
        }
        let defaults = self.namespace.defaults.borrow()[name].clone();
        let mut given = args.into_iter();
        let mut compiled = Vec::with_capacity(function.inputs.len());
        for ((input, ty), default) in function.inputs.iter().zip(defaults) {
            compiled.push(match given.next() {
                Some(arg) => self
                    .expr(arg, Some(ty))
                    .map_err(|d| error(&d.code, format!("{name} input {input}: {}", d.message)))?,
                None => default.ok_or_else(|| {
                    failure(format!("{name} needs a value for its input {input}"))
                })?,
            });
        }
        let returns = function.returns.clone();
        Ok((
            Instruction::Invoke {
                function,
                args: compiled,
                result,
            },
            returns,
        ))
    }
    fn call_returns(&self, name: &str) -> Result<Option<Type>, Diagnostic> {
        Ok(self.namespace.function(name)?.returns.clone())
    }
    /// A hidden variable holding a call's result for the statement that uses it.
    fn temporary(&mut self, ty: Type) -> Result<usize, Diagnostic> {
        self.temporaries += 1;
        let name = format!("\u{1}result{}", self.temporaries);
        self.declare(name, ty, true)
    }
    /// The statement's namespace or registered call, run first into a hidden variable that
    /// the statement then reads; `None` when the call is the whole statement.
    fn lower_call(
        &mut self,
        statement: Statement,
        out: &mut Vec<Instruction>,
    ) -> Result<Option<Statement>, Diagnostic> {
        let call = |e: &Expr| matches!(e, Expr::Call(name, _) if self.calls_namespace(name) || registered(name));
        match statement {
            Statement::Expression(Expr::Call(name, args)) if self.calls_namespace(&name) => {
                let (invoke, _) = self.invoke(&name, args, None)?;
                out.push(invoke);
                Ok(None)
            }
            Statement::Declare {
                ty,
                name,
                value: Some(value),
            } if call(&value) => {
                let Expr::Call(function, args) = value else {
                    unreachable!("checked call")
                };
                self.known(&ty)?;
                if registered(&function) {
                    if ty != Type::Json {
                        return Err(failure(format!(
                            "{function} returns json, not {}",
                            inputs::type_text(&ty)
                        )));
                    }
                    let (args, facts) = self.registered(&function, args)?;
                    let result = self.declare(name, ty, true)?;
                    out.push(Instruction::Register {
                        name: function,
                        args,
                        result,
                        facts,
                    });
                    return Ok(None);
                }
                let returns = self.call_returns(&function)?;
                if returns.as_ref() != Some(&ty) {
                    return Err(failure(format!(
                        "{function} returns {}, not {}",
                        returns
                            .as_ref()
                            .map_or("nothing".to_owned(), inputs::type_text),
                        inputs::type_text(&ty)
                    )));
                }
                let (mut invoke, _) = self.invoke(&function, args, None)?;
                let slot = self.declare(name, ty, true)?;
                if let Instruction::Invoke { result, .. } = &mut invoke {
                    *result = Some(slot);
                }
                out.push(invoke);
                Ok(None)
            }
            Statement::Assign { target, value } if call(&value) => {
                let Expr::Call(function, args) = value else {
                    unreachable!("checked call")
                };
                let name = self.call_into_temporary(function, args, out)?;
                Ok(Some(Statement::Assign {
                    target,
                    value: Expr::Variable(name),
                }))
            }
            Statement::Return(Some(value)) if call(&value) => {
                let Expr::Call(function, args) = value else {
                    unreachable!("checked call")
                };
                let name = self.call_into_temporary(function, args, out)?;
                Ok(Some(Statement::Return(Some(Expr::Variable(name)))))
            }
            other => Ok(Some(other)),
        }
    }
    /// Runs a namespace or registered call into a hidden variable; returns its name.
    fn call_into_temporary(
        &mut self,
        function: String,
        args: Vec<Expr>,
        out: &mut Vec<Instruction>,
    ) -> Result<String, Diagnostic> {
        self.forget();
        if registered(&function) {
            let (args, facts) = self.registered(&function, args)?;
            let result = self.temporary(Type::Json)?;
            out.push(Instruction::Register {
                name: function,
                args,
                result,
                facts,
            });
        } else {
            let returns = self.call_returns(&function)?;
            let ty = returns.ok_or_else(|| failure(format!("{function} returns nothing")))?;
            let (mut invoke, _) = self.invoke(&function, args, None)?;
            let slot = self.temporary(ty)?;
            if let Instruction::Invoke { result, .. } = &mut invoke {
                *result = Some(slot);
            }
            out.push(invoke);
        }
        Ok(self.bindings.last().expect("temporary").name.clone())
    }
    fn body(&mut self, statements: Vec<Statement>) -> Result<Arc<[Instruction]>, Diagnostic> {
        let base = self.bindings.len();
        let mut out = vec![];
        for statement in statements {
            let Some(statement) = self.lower_call(statement, &mut out)? else {
                continue;
            };
            // A write or a call could change what a presence check established.
            if matches!(
                statement,
                Statement::Assign { .. } | Statement::Method { .. } | Statement::Expression(_)
            ) {
                self.forget();
            }
            out.push(match statement {
                Statement::Line(line) => Instruction::Line(line),
                Statement::Return(value) => {
                    let Some(returns) = self.returns.clone() else {
                        return Err(failure("return belongs to a Scope Function"));
                    };
                    match (value, returns) {
                        (None, None) => Instruction::Return(None),
                        (Some(value), Some(ty)) => {
                            Instruction::Return(Some(self.expr(value, Some(&ty))?))
                        }
                        (None, Some(ty)) => {
                            return Err(failure(format!(
                                "return needs a {} value",
                                inputs::type_text(&ty)
                            )))
                        }
                        (Some(_), None) => {
                            return Err(failure(
                                "This function returns nothing; declare `returns <type>` on its Scope line",
                            ))
                        }
                    }
                }
                Statement::Declare { ty, name, value } => {
                    // `Foo x` parses as a declaration; an unknown Foo may be a mistyped statement.
                    if let Type::Struct(owner) = &ty {
                        if !self.structs.contains_key(owner) {
                            return Err(failure(format!("Unknown type or statement {owner}")));
                        }
                    }
                    self.known(&ty)?;
                    let value = match (value, &ty) {
                        (Some(e), _) => Some(self.expr(e, Some(&ty))?),
                        (None, Type::Struct(owner)) => Some(Expression {
                            ty: ty.clone(),
                            node: ExpressionNode::NewStruct(self.structs[owner].clone()),
                        }),
                        (None, _) => None,
                    };
                    let slot = self.declare(name, ty, value.is_some())?;
                    Instruction::Declare { slot, value }
                }
                Statement::Assign { target, value } => match target {
                    Expr::Variable(name) => {
                        if name == "this" {
                            return Err(failure("this is immutable"));
                        }
                        let b = self.binding(&name)?;
                        if b.immutable {
                            return Err(failure("Input bindings are immutable"));
                        }
                        let slot = b.slot;
                        let value = self.expr(value, Some(&b.ty))?;
                        self.reassign(slot);
                        self.bindings
                            .iter_mut()
                            .find(|b| b.slot == slot)
                            .unwrap()
                            .initialized = true;
                        Instruction::Assign { slot, value }
                    }
                    Expr::Property(receiver, name)
                        if matches!(
                            self.expr((*receiver).clone(), None).map(|r| r.ty),
                            Ok(Type::Struct(_))
                        ) =>
                    {
                        let (slot, steps, ty) = self.place(Expr::Property(receiver, name))?;
                        let value = self.expr(value, Some(&ty))?;
                        if !compatible(&value.ty, &ty) {
                            return Err(failure("Assignment has an incompatible type"));
                        }
                        Instruction::PathAssign { slot, steps, value }
                    }
                    Expr::Property(receiver, name) => {
                        let receiver = self.expr(*receiver, None)?;
                        // A name no member has is a field: `B.label = x` is `B.Set("label", x)`.
                        if receiver.ty == Type::Block && !document::is_member(&name) {
                            let field = Expr::Literal(parser::Literal::Str(name));
                            let call = self.member_call(receiver, "Set", vec![field, value])?;
                            self.forget();
                            out.push(Instruction::Member {
                                receiver: call.receiver,
                                op: call.op,
                                args: call.args,
                            });
                            continue;
                        }
                        let member = member(&receiver.ty, &name)?;
                        let op = member
                            .setter
                            .ok_or_else(|| failure(format!("Property {name} is read-only")))?;
                        let ty = member.returns.and_then(Kind::ty).expect("setters are typed");
                        let value = self.expr(value, Some(&ty))?;
                        Instruction::Member {
                            receiver,
                            op,
                            args: vec![value],
                        }
                    }
                    // An entry of an array reached through struct fields or other indexes.
                    Expr::Index(array, index) if !matches!(*array, Expr::Variable(_)) => {
                        let (slot, steps, ty) = self.place(Expr::Index(array, index))?;
                        let value = self.expr(value, Some(&ty))?;
                        if !compatible(&value.ty, &ty) {
                            return Err(failure("Assignment has an incompatible type"));
                        }
                        Instruction::PathAssign { slot, steps, value }
                    }
                    Expr::Index(array, index) => {
                        let Expr::Variable(name) = *array else {
                            return Err(failure("Array assignment requires a named array"));
                        };
                        let b = self.binding(&name)?;
                        if b.immutable {
                            return Err(failure("Input bindings are immutable"));
                        }
                        if !b.initialized {
                            return Err(failure("Array is uninitialized"));
                        }
                        let Type::Array(ty) = &b.ty else {
                            return Err(failure("Index assignment requires an array"));
                        };
                        Instruction::IndexAssign {
                            slot: b.slot,
                            index: self.expr(*index, Some(&Type::Int))?,
                            value: self.expr(value, Some(ty))?,
                        }
                    }
                    _ => return Err(failure("Invalid assignment target")),
                },
                Statement::Method {
                    receiver,
                    name,
                    args,
                } => {
                    let receiver = self.expr(receiver, None)?;
                    let call = self.member_call(receiver, &name, args)?;
                    if !call.writes {
                        return Err(failure("Getter result must be used in an expression"));
                    }
                    Instruction::Member {
                        receiver: call.receiver,
                        op: call.op,
                        args: call.args,
                    }
                }
                Statement::Expression(Expr::Call(name, mut args)) if name == "report" || name == "print" => {
                    if args.len() != 1 {
                        return Err(failure(format!("{name} takes one value")));
                    }
                    let value = self.expr(args.pop().unwrap(), None)?;
                    if !matches!(
                        value.ty,
                        Type::Nullable(_)
                            | Type::Int
                            | Type::Float
                            | Type::Bool
                            | Type::String
                            | Type::Block
                            | Type::Json
                            | Type::Struct(_)
                    ) {
                        return Err(failure(format!(
                            "{name} expects a scalar or json value; use toString or join first",
                        )));
                    }
                    Instruction::Output(Severity::Info, value)
                }
                Statement::Expression(Expr::Call(name, mut args)) if name == "warn" || name == "error" => {
                    if args.len() != 1 {
                        return Err(failure(format!("{name} takes one message")));
                    }
                    let severity = if name == "warn" { Severity::Warning } else { Severity::Error };
                    Instruction::Output(severity, self.expr(args.pop().unwrap(), Some(&Type::String))?)
                }
                Statement::Expression(Expr::Call(name, args)) if name == "pass" => {
                    if !args.is_empty() {
                        return Err(failure("pass takes nothing"));
                    }
                    Instruction::Pass
                }
                Statement::Expression(Expr::Call(name, mut args)) if name == "emit" => {
                    if !matches!(self.scope, None | Some(parser::Scope::Run)) {
                        return Err(failure("emit belongs to Scope Run"));
                    }
                    if args.len() != 2 {
                        return Err(failure("emit takes a file and a name"));
                    }
                    let output = self.expr(args.pop().unwrap(), Some(&Type::String))?;
                    let file = self.expr(args.pop().unwrap(), None)?;
                    if file.ty != Type::File {
                        return Err(failure("emit takes a file and a name"));
                    }
                    Instruction::Emit(output)
                }
                Statement::Expression(Expr::Call(name, mut args))
                    if self.configure.is_some() && (name == "set" || name == "choices") =>
                {
                    let Some(Expr::Variable(input)) = args.first().cloned() else {
                        return Err(failure(format!("{name} names an Input first")));
                    };
                    let ty = self
                        .configure
                        .as_ref()
                        .unwrap()
                        .iter()
                        .find(|(n, _)| *n == input)
                        .map(|(_, t)| t.clone())
                        .ok_or_else(|| failure(format!("{input} is not an Input of this script")))?;
                    args.remove(0);
                    if name == "set" {
                        if args.len() != 1 {
                            return Err(failure("set takes an Input and its value"));
                        }
                        let value = self.expr(args.pop().unwrap(), Some(&ty))?;
                        Instruction::SetInput { input, value }
                    } else {
                        if args.is_empty() || args.len() > 2 {
                            return Err(failure("choices takes an Input, its values and optional labels"));
                        }
                        let text = Type::Array(Box::new(Type::String));
                        if ty != Type::String && ty != text {
                            return Err(failure("choices applies to string and array<string> Inputs"));
                        }
                        let labels = if args.len() == 2 {
                            Some(self.expr(args.pop().unwrap(), Some(&text))?)
                        } else {
                            None
                        };
                        let values = self.expr(args.pop().unwrap(), Some(&text))?;
                        Instruction::Choices { input, values, labels }
                    }
                }
                Statement::Expression(Expr::Call(name, mut args)) if name == "fail" => {
                    if args.len() != 1 {
                        return Err(failure("fail takes one message"));
                    }
                    Instruction::Fail(self.expr(args.pop().unwrap(), Some(&Type::String))?)
                }
                Statement::Expression(Expr::Call(name, args)) => {
                    if functions::NOT_CARRIED.contains(&name.as_str()) {
                        functions::signature(&name, &[])?;
                    }
                    if registered(&name) {
                        // Report an unknown or writing function before the unused result.
                        self.registered(&name, args)?;
                        return Err(failure(format!(
                            "The result of {name} is unused; assign it: `json r = {name}(...)`"
                        )));
                    }
                    return Err(failure(format!(
                        "The result of {name} is unused; assign it or pass it to report"
                    )));
                }
                Statement::Expression(_) => return Err(failure("Expected a function call")),
                Statement::For {
                    ty,
                    variable,
                    source,
                    body,
                } => {
                    let source = self.expr(source, None)?;
                    let Type::Array(element) = &source.ty else {
                        return Err(failure("For requires an array collection"));
                    };
                    self.before_loop(&body);
                    if let Some(ty) = &ty {
                        self.known(ty)?;
                    }
                    let local_base = self.bindings.len();
                    let before: Vec<_> = self.bindings.iter().map(|b| b.initialized).collect();
                    let slot = if let Some(ty) = ty {
                        if ty != **element {
                            return Err(failure(
                                "Loop variable type differs from collection item type",
                            ));
                        }
                        self.declare(variable, ty, true)?
                    } else {
                        if variable == "this" {
                            return Err(failure("Loop cannot rebind this"));
                        }
                        let b = self.binding(&variable)?;
                        if b.ty != **element {
                            return Err(failure(
                                "Loop variable type differs from collection item type",
                            ));
                        }
                        if b.immutable {
                            return Err(failure("Input bindings are immutable"));
                        }
                        let slot = b.slot;
                        self.reassign(slot);
                        self.bindings
                            .iter_mut()
                            .find(|b| b.slot == slot)
                            .unwrap()
                            .initialized = true;
                        slot
                    };
                    let body = self.body(body)?;
                    self.bindings.truncate(local_base);
                    for (b, state) in self.bindings.iter_mut().zip(before) {
                        b.initialized = state;
                    }
                    Instruction::For { slot, source, body }
                }
                Statement::If {
                    condition,
                    then_body,
                    else_body,
                } => {
                    let condition = self.expr(condition, Some(&Type::Bool))?;
                    let before: Vec<_> = self.bindings.iter().map(|b| b.initialized).collect();
                    let known_before = self.present.borrow().clone();
                    let forgotten = self.forgotten.get();
                    let assigned = self.reassigned.len();
                    self.present.borrow_mut().extend(self.presence(&condition));
                    // `if b.Type == "t"` narrows `b` inside the branch, unless the branch reassigns.
                    let narrowing = self.narrowing(&condition);
                    let known = narrowing.as_ref().and_then(|(slot, t)| {
                        self.narrowed.insert(*slot, t.clone()).map(|old| (*slot, old))
                    });
                    let then_body = self.body(then_body)?;
                    *self.present.borrow_mut() = known_before.clone();
                    if let Some((slot, _)) = narrowing {
                        self.narrowed.remove(&slot);
                    }
                    self.narrowed.extend(known);
                    let after_then: Vec<_> = self.bindings.iter().map(|b| b.initialized).collect();
                    for (b, v) in self.bindings.iter_mut().zip(&before) {
                        b.initialized = *v;
                    }
                    let else_body = self.body(else_body)?;
                    for (b, v) in self.bindings.iter_mut().zip(after_then) {
                        b.initialized &= v;
                    }
                    // Either path may have run, so what either changed is changed.
                    if self.forgotten.get() != forgotten {
                        self.present.borrow_mut().clear();
                    }
                    for slot in &self.reassigned[assigned..] {
                        self.narrowed.remove(slot);
                    }
                    Instruction::If {
                        condition,
                        then_body,
                        else_body,
                    }
                }
            });
        }
        self.bindings.truncate(base);
        Ok(out.into())
    }
}
/// The result of [`Compiler::member_call`].
struct MemberCall {
    receiver: Expression,
    op: Op,
    args: Vec<Expression>,
    returns: Option<Type>,
    writes: bool,
}
/// A handle type's member, by name.
fn member(ty: &Type, name: &str) -> Result<&'static document::Member, Diagnostic> {
    let receiver = document::receiver(ty)
        .ok_or_else(|| failure("Dot access requires a file or block object"))?;
    document::find(receiver, name)
        .ok_or_else(|| failure(format!("{} has no member {name}", inputs::type_text(ty))))
}
/// Whether `name` is a registered function's qualified name (`acf:info`).
fn registered(name: &str) -> bool {
    name.contains(':')
}
/// Whether a value of `ty` is or holds a file handle.
fn holds_file(ty: &Type) -> bool {
    match ty {
        Type::File => true,
        Type::Array(item) => holds_file(item),
        _ => false,
    }
}
/// A compiler for `program`'s body: its structs registered, `this` bound when it has one.
fn compiler<'n, 'a>(
    program: &parser::Program,
    this: Option<Type>,
    namespace: &'n Linker<'a>,
) -> Compiler<'n, 'a> {
    let mut c = Compiler {
        bindings: Vec::new(),
        next: 0,
        structs: HashMap::new(),
        namespace,
        returns: None,
        temporaries: 0,
        configure: None,
        scope: None,
        narrowed: HashMap::new(),
        present: RefCell::default(),
        forgotten: Cell::new(0),
        reassigned: Vec::new(),
    };
    if let Some(ty) = this {
        c.bindings.push(Binding {
            name: "this".into(),
            ty,
            slot: 0,
            initialized: true,
            immutable: true,
        });
        c.next = 1;
    }
    for decl in &program.structs {
        let defaults = decl
            .fields
            .iter()
            .map(|f| {
                f.default
                    .clone()
                    .map_or_else(|| zero(&f.ty, &c.structs), RuntimeValue::from_literal)
            })
            .collect();
        c.structs.insert(
            decl.name.clone(),
            Arc::new(StructInfo {
                names: decl.fields.iter().map(|f| f.name.clone()).collect(),
                types: decl.fields.iter().map(|f| f.ty.clone()).collect(),
                defaults,
            }),
        );
    }
    c
}
/// Binds `declared` as immutable inputs, in order, in the slots after `this`.
fn bind_inputs(c: &mut Compiler, declared: Vec<(String, Type)>) -> Result<(), Diagnostic> {
    for (name, ty) in declared {
        let slot = c.declare(name, ty, true)?;
        c.bindings
            .iter_mut()
            .find(|b| b.slot == slot)
            .unwrap()
            .immutable = true;
    }
    Ok(())
}
pub(crate) fn compile(
    program: parser::Program,
    namespace: &Linker,
) -> Result<Compiled, Diagnostic> {
    let ty = match program.scope {
        parser::Scope::Block => Type::Block,
        // A run's `this` is its scratch document.
        parser::Scope::File | parser::Scope::Run => Type::File,
        parser::Scope::Function => {
            return Err(failure(
                "A Scope Function runs when another script of its namespace calls it",
            ))
        }
    };
    inputs::metadata(&program)?;
    let mut c = compiler(&program, Some(ty), namespace);
    c.scope = Some(program.scope);
    // Inputs take the slots after `this`, in declaration order.
    let declared = program
        .inputs
        .iter()
        .map(|i| (i.name.clone(), i.ty.clone()))
        .collect::<Vec<_>>();
    bind_inputs(&mut c, declared)?;
    let filter = program
        .filter
        .map(|e| c.expr(e, Some(&Type::Bool)))
        .transpose()?;
    if let Some((slot, t)) = filter.as_ref().and_then(|f| c.narrowing(f)) {
        c.narrowed.insert(slot, t);
    }
    let body = c.body(program.body)?;
    let access = access::analyze(&body, filter.as_ref(), program.scope);
    Ok(Compiled {
        scope: program.scope,
        filter,
        body,
        slots: c.next,
        access,
    })
}

/// Compiles a script's `Scope Configure` handler, if it has one: slot 0 is `Files`
/// (array<FileInfo>), then the inputs, read-only. It sets inputs and their choices and changes
/// no document.
pub(crate) fn compile_configure(
    mut program: parser::Program,
    namespace: &Linker,
) -> Result<Option<Compiled>, Diagnostic> {
    let Some(body) = program.configure.take() else {
        return Ok(None);
    };
    if program.structs.iter().any(|s| s.name == FILE_INFO) {
        return Err(failure(format!(
            "{FILE_INFO} is the built-in file struct; rename yours"
        )));
    }
    let info = Type::Struct(FILE_INFO.into());
    let mut c = compiler(&program, Some(Type::Array(Box::new(info))), namespace);
    c.bindings[0].name = "Files".into();
    c.structs.insert(
        FILE_INFO.into(),
        Arc::new(StructInfo {
            names: FILE_INFO_FIELDS
                .iter()
                .map(|(n, _)| n.to_string())
                .collect(),
            types: FILE_INFO_FIELDS.iter().map(|(_, t)| t.clone()).collect(),
            defaults: FILE_INFO_FIELDS
                .iter()
                .map(|(_, t)| zero(t, &HashMap::new()))
                .collect(),
        }),
    );
    let declared: Vec<(String, Type)> = program
        .inputs
        .iter()
        .map(|i| (i.name.clone(), i.ty.clone()))
        .collect();
    c.configure = Some(declared.clone());
    bind_inputs(&mut c, declared)?;
    let body = c.body(body)?;
    let access = access::analyze(&body, None, program.scope);
    Ok(Some(Compiled {
        scope: program.scope,
        filter: None,
        body,
        slots: c.next,
        access,
    }))
}

/// Whether a function input or result holds a struct: structs are each script's own, so
/// they do not cross a call.
fn holds_struct(ty: &Type) -> bool {
    match ty {
        Type::Struct(_) => true,
        Type::Array(item) => holds_struct(item),
        _ => false,
    }
}
/// A `Scope Function` program as a callable function, and its inputs' defaults.
pub(crate) fn compile_function(
    program: parser::Program,
    namespace: &Linker,
) -> Result<(Function, Vec<Option<Expression>>), Diagnostic> {
    let head = program
        .function
        .as_ref()
        .ok_or_else(|| failure("Expected Scope Function"))?;
    let (name, returns) = (head.name.clone(), head.returns.clone());
    let mut c = compiler(&program, None, namespace);
    if let Some(ty) = &returns {
        c.known(ty)?;
        if holds_struct(ty) {
            return Err(failure(format!(
                "{name} returns a struct; functions return scalars, handles, json and their arrays"
            )));
        }
    }
    let mut defaults = Vec::with_capacity(program.inputs.len());
    for input in &program.inputs {
        c.known(&input.ty)?;
        if holds_struct(&input.ty) {
            return Err(failure(format!(
                "Input {} holds a struct; function inputs are scalars, handles, json and their arrays",
                input.name
            )));
        }
        defaults.push(
            input
                .default
                .clone()
                .map(|literal| default_value(literal, &input.ty))
                .transpose()
                .map_err(|d| error(&d.code, format!("Input {}: {}", input.name, d.message)))?,
        );
    }
    let inputs: Vec<(String, Type)> = program
        .inputs
        .iter()
        .map(|i| (i.name.clone(), i.ty.clone()))
        .collect();
    bind_inputs(&mut c, inputs.clone())?;
    c.returns = Some(returns.clone());
    let body = c.body(program.body)?;
    Ok((
        Function {
            name,
            inputs,
            returns,
            body,
            slots: c.next,
        },
        defaults,
    ))
}
/// A function input's declared default as a value of the input's type.
fn default_value(literal: parser::Literal, ty: &Type) -> Result<Expression, Diagnostic> {
    use parser::Literal as L;
    let value = match (literal, ty) {
        (L::Int(v), Type::Float) => RuntimeValue::Float(v as f64),
        (L::Array(items), Type::Array(item)) => RuntimeValue::Array(
            items
                .into_iter()
                .map(|l| {
                    default_value(l, item).map(|e| match e.node {
                        ExpressionNode::Literal(v) => v,
                        _ => unreachable!("defaults are literals"),
                    })
                })
                .collect::<Result<_, _>>()?,
        ),
        (literal, ty) => {
            let found = literal_type(&literal)?;
            if found != *ty {
                return Err(failure(format!(
                    "Default is {}, not {}",
                    inputs::type_text(&found),
                    inputs::type_text(ty)
                )));
            }
            RuntimeValue::from_literal(literal)
        }
    };
    Ok(Expression {
        ty: ty.clone(),
        node: ExpressionNode::Literal(value),
    })
}
/// The value a field without a declared default starts with.
/// A struct field starts as a record of that (earlier) struct at its own defaults.
fn zero(ty: &Type, structs: &HashMap<String, Arc<StructInfo>>) -> RuntimeValue {
    match ty {
        Type::Struct(name) => structs.get(name).map_or(RuntimeValue::Null, |info| {
            RuntimeValue::Record(info.names.clone(), info.defaults.clone())
        }),
        Type::Int => RuntimeValue::Int(0),
        Type::Float => RuntimeValue::Float(0.0),
        Type::Bool => RuntimeValue::Bool(false),
        Type::Array(_) => RuntimeValue::Array(Vec::new()),
        Type::Nullable(_) => RuntimeValue::Null,
        _ => RuntimeValue::Str(String::new()),
    }
}
