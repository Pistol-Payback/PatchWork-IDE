//! The bounded PatchScript parser (Nif Kit `script_parser.rs`, syntax revision 2) and its AST.
//! Literals are typed data; nothing is evaluated here.
use crate::{error, Diagnostic};
/// A source literal. Strings use the usual escapes (`\"`, `\\`, `\/`, `\b`, `\f`,
/// `\n`, `\r`, `\t`, `\uXXXX`); numbers are decimal (or `0x` hexadecimal integers).
#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Null,
    Bool(bool),
    Int(i64),
    /// A positive integer beyond the int range: valid only as the operand of a leading
    /// minus that makes it `i64::MIN`.
    Big(u64),
    Float(f64),
    Str(String),
    Array(Vec<Literal>),
}
pub const MAX_SOURCE_BYTES: usize = 64 * 1024;
pub const MAX_STATEMENTS: usize = 256;
pub const MAX_NESTING: usize = 8;
pub const MAX_ARGUMENTS: usize = 32;
/// Binding strength of unary operators; above every binary operator.
const UNARY: u8 = 11;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Block,
    File,
    Int,
    Float,
    Bool,
    String,
    Array(Box<Type>),
    /// An untyped value inside the compiler: the `null` literal and empty arrays.
    Untyped,
    /// The script-visible `json` type: an immutable parsed JSON value.
    Json,
    /// `T?`: `T` or null, where null means absent.
    Nullable(Box<Type>),
    /// A script-declared struct, by name (checked against the declarations by the compiler).
    Struct(String),
}
/// Nif Script types PatchScript does not carry over (yet): math values and engine handles.
/// They are diagnosed by name rather than read as struct names.
const NOT_CARRIED: &[&str] = &[
    "vec3",
    "quat",
    "transform",
    "skeleton",
    "poses",
    "metrics",
    "transfer",
    "clip",
];
/// Entry-count limits of an array in an `Input` or struct field declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub min: usize,
    pub max: usize,
}
/// A typed struct field, with an optional literal default and array bounds.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub ty: Type,
    pub default: Option<Literal>,
    pub bounds: Option<Bounds>,
}
#[derive(Debug, Clone)]
pub struct StructDecl {
    pub name: String,
    pub fields: Vec<Field>,
}
pub const MAX_STRUCTS: usize = 16;
pub const MAX_FIELDS: usize = 32;
/// Entries an array input or field may hold.
pub const MAX_ENTRIES: usize = 1000;
#[derive(Debug, Clone)]
pub enum Expr {
    Literal(Literal),
    Variable(String),
    Property(Box<Expr>, String),
    Array(Vec<Expr>),
    Index(Box<Expr>, Box<Expr>),
    Unary(String, Box<Expr>),
    Binary(Box<Expr>, String, Box<Expr>),
    Walk(Box<Expr>, String),
    /// A built-in function call: `contains(Name, "Bip01")`.
    Call(String, Vec<Expr>),
    /// An object method with arguments: `Entry.GetInt("/shaderFlags")`.
    MethodCall(Box<Expr>, String, Vec<Expr>),
}
#[derive(Debug, Clone)]
pub enum Statement {
    Declare {
        ty: Type,
        name: String,
        value: Option<Expr>,
    },
    Assign {
        target: Expr,
        value: Expr,
    },
    Method {
        receiver: Expr,
        name: String,
        args: Vec<Expr>,
    },
    /// A function call used as a statement, such as `report(value)`.
    Expression(Expr),
    For {
        ty: Option<Type>,
        variable: String,
        source: Expr,
        body: Vec<Statement>,
    },
    If {
        condition: Expr,
        then_body: Vec<Statement>,
        else_body: Vec<Statement>,
    },
    /// `return` or `return value`: ends a `Scope Function` body.
    Return(Option<Expr>),
    /// The source line of the statements after it: compiled to a marker the VM reads for free.
    Line(u32),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Block,
    File,
    /// A function other scripts of its namespace call by name; its inputs are parameters.
    Function,
    /// Runs once when the user presses Run, on an empty scratch document.
    Run,
}
/// `Scope Function <name> [returns <type>]`.
pub struct FunctionHead {
    pub name: String,
    pub returns: Option<Type>,
}
pub struct Input {
    pub name: String,
    pub ty: Type,
    pub default: Option<Literal>,
    pub bounds: Option<Bounds>,
}
pub struct Program {
    pub name: Option<String>,
    pub structs: Vec<StructDecl>,
    pub inputs: Vec<Input>,
    pub scope: Scope,
    /// `Scope Configure ... end` before the main scope: runs when the configuration opens and
    /// sets inputs from the files the user can choose from (see `configure.rs`).
    pub configure: Option<Vec<Statement>>,
    /// The function's name and result type, in `Scope Function`.
    pub function: Option<FunctionHead>,
    pub filter: Option<Expr>,
    pub body: Vec<Statement>,
}
#[derive(Debug, Clone, PartialEq)]
enum Token {
    Id(String),
    Literal(Literal),
    Sym(String),
}
struct Line {
    number: usize,
    tokens: Vec<Token>,
}
fn err(line: usize, msg: impl AsRef<str>) -> String {
    format!("line {line}, column 1: {}", msg.as_ref())
}
/// A quoted string literal at the start of `s`: its text and the bytes it used.
fn string_literal(s: &str) -> Result<(String, usize), String> {
    let mut out = String::new();
    let mut chars = s.char_indices().skip(1);
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, i + 1)),
            '\\' => {
                let (_, e) = chars.next().ok_or("Unterminated string literal")?;
                out.push(match e {
                    '"' => '"',
                    '\\' => '\\',
                    '/' => '/',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'u' => {
                        let hex = |chars: &mut dyn Iterator<Item = (usize, char)>| {
                            let digits: String = chars.take(4).map(|(_, c)| c).collect();
                            if digits.len() != 4 {
                                return Err("Escape \\u needs four hex digits".to_string());
                            }
                            u32::from_str_radix(&digits, 16)
                                .map_err(|_| "Escape \\u needs four hex digits".to_string())
                        };
                        let first = hex(&mut chars)?;
                        let code = if (0xD800..0xDC00).contains(&first) {
                            // A high surrogate must be followed by an escaped low surrogate.
                            let (Some((_, '\\')), Some((_, 'u'))) = (chars.next(), chars.next())
                            else {
                                return Err("Unpaired surrogate in \\u escape".into());
                            };
                            let second = hex(&mut chars)?;
                            if !(0xDC00..0xE000).contains(&second) {
                                return Err("Unpaired surrogate in \\u escape".into());
                            }
                            0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
                        } else {
                            first
                        };
                        char::from_u32(code).ok_or("Unpaired surrogate in \\u escape")?
                    }
                    other => return Err(format!("Invalid escape \\{other} in string literal")),
                });
            }
            c if (c as u32) < 0x20 => {
                return Err("Control characters must be escaped in string literals".into())
            }
            c => out.push(c),
        }
    }
    Err("Unterminated string literal".into())
}
/// A decimal number literal: an integer, or a float with a fraction or exponent. An
/// integer beyond the u64 range reads as a float.
fn number_literal(text: &str) -> Result<Literal, String> {
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let whole = digits(0);
    let mut end = whole;
    let invalid = || format!("Invalid number literal {text}");
    if whole > 1 && bytes[0] == b'0' {
        return Err(invalid());
    }
    let mut float = false;
    if bytes.get(end) == Some(&b'.') {
        let fraction = digits(end + 1);
        if fraction == 0 {
            return Err(invalid());
        }
        end += 1 + fraction;
        float = true;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        end += 1;
        if matches!(bytes.get(end), Some(b'+' | b'-')) {
            end += 1;
        }
        let exponent = digits(end);
        if exponent == 0 {
            return Err(invalid());
        }
        end += exponent;
        float = true;
    }
    if end != text.len() {
        return Err(invalid());
    }
    if !float {
        if let Ok(value) = text.parse::<u64>() {
            return Ok(i64::try_from(value).map_or(Literal::Big(value), Literal::Int));
        }
    }
    let value: f64 = text.parse().map_err(|_| invalid())?;
    if !value.is_finite() {
        return Err(format!("Number literal {text} is out of range"));
    }
    Ok(Literal::Float(value))
}
fn lex(raw: &str, line: usize) -> Result<Vec<Token>, String> {
    let mut s = raw.trim();
    let mut out = Vec::new();
    while !s.is_empty() {
        if s.starts_with('#') || s.starts_with("//") {
            break;
        }
        let n;
        let b = s.as_bytes()[0];
        if b == b'"' {
            let (text, used) = string_literal(s).map_err(|e| err(line, e))?;
            n = used;
            out.push(Token::Literal(Literal::Str(text)));
        } else if b == b'0' && matches!(s.as_bytes().get(1), Some(b'x' | b'X')) {
            n = 2 + s[2..].bytes().take_while(u8::is_ascii_hexdigit).count();
            let value = u64::from_str_radix(&s[2..n], 16)
                .ok()
                .and_then(|v| i64::try_from(v).ok())
                .ok_or_else(|| {
                    err(
                        line,
                        "Hex literal must be 1..16 digits within the int range",
                    )
                })?;
            if s[n..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
                return Err(err(line, "Invalid hex literal"));
            }
            out.push(Token::Literal(Literal::Int(value)));
        } else if b.is_ascii_digit() {
            // A number ends before `..`, so `1..200` lexes as 1, `.`, `.`, 200.
            let range = s.find("..").unwrap_or(s.len());
            n = s[..range]
                .bytes()
                .take_while(|c| c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-'))
                .enumerate()
                .take_while(|(i, c)| {
                    *i == 0
                        || !matches!(c, b'+' | b'-')
                        || matches!(s.as_bytes()[i - 1], b'e' | b'E')
                })
                .count();
            out.push(Token::Literal(
                number_literal(&s[..n]).map_err(|e| err(line, e))?,
            ));
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let qualified = qualified_name(s);
            if qualified > 0 {
                out.push(Token::Id(s[..qualified].into()));
                s = s[qualified..].trim_start();
                continue;
            }
            n = s
                .bytes()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
                .count();
            out.push(match &s[..n] {
                "true" => Token::Literal(Literal::Bool(true)),
                "false" => Token::Literal(Literal::Bool(false)),
                "null" => Token::Literal(Literal::Null),
                v => Token::Id(v.into()),
            });
        } else {
            let pair = s.get(..2).unwrap_or("");
            if ["==", "!=", "<=", ">=", "&&", "||", "??"].contains(&pair) {
                n = 2;
            } else if b"()[],:.=<>!+-*/%&|^~?{}".contains(&b) {
                n = 1;
            } else {
                return Err(err(
                    line,
                    format!("Unexpected character {:?}", s.chars().next()),
                ));
            }
            out.push(Token::Sym(s[..n].into()));
        }
        s = s[n..].trim_start();
        if out.len() > 4096 {
            return Err(err(line, "Line exceeds 4096 tokens"));
        }
    }
    split_loop_variable(&mut out);
    Ok(out)
}
/// The length of a registered function's qualified name at the start of `s`, when one is
/// called there (`acf:info(`, `architecture:crossings(`); 0 otherwise.
fn qualified_name(s: &str) -> usize {
    let part = |from: usize| {
        s.as_bytes()[from..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
            .count()
    };
    let plugin = part(0);
    if s.as_bytes().get(plugin) != Some(&b':')
        || !s
            .as_bytes()
            .get(plugin + 1)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
    {
        return 0;
    }
    let end = plugin + 1 + part(plugin + 1);
    if s[end..].trim_start().starts_with('(') {
        end
    } else {
        0
    }
}
/// `For (string s:split(...))`: a loop variable written against its collection lexes as one
/// qualified name; the colon before the collection splits it back.
fn split_loop_variable(tokens: &mut Vec<Token>) {
    if !matches!(tokens.first(), Some(Token::Id(v)) if v == "For" || v == "for") {
        return;
    }
    let colon = tokens
        .iter()
        .position(|t| matches!(t, Token::Sym(s) if s == ":"))
        .unwrap_or(tokens.len());
    let Some(at) = tokens[..colon]
        .iter()
        .position(|t| matches!(t, Token::Id(v) if v.contains(':')))
    else {
        return;
    };
    let Token::Id(joined) = tokens[at].clone() else {
        return;
    };
    let (variable, function) = joined.split_once(':').unwrap_or_default();
    tokens.splice(
        at..=at,
        [
            Token::Id(variable.into()),
            Token::Sym(":".into()),
            Token::Id(function.into()),
        ],
    );
}
struct Cursor<'a> {
    tokens: &'a [Token],
    pos: usize,
    line: usize,
}
impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }
    fn is(&self, s: &str) -> bool {
        matches!(self.peek(),Some(Token::Id(v)|Token::Sym(v)) if v==s)
    }
    fn eat(&mut self, s: &str) -> bool {
        if self.is(s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, s: &str) -> Result<(), String> {
        if self.eat(s) {
            Ok(())
        } else {
            Err(err(self.line, format!("Expected `{s}`")))
        }
    }
    fn ident(&mut self) -> Result<String, String> {
        match self.peek().cloned() {
            Some(Token::Id(v)) => {
                self.pos += 1;
                Ok(v)
            }
            _ => Err(err(self.line, "Expected identifier")),
        }
    }
    fn done(&self) -> Result<(), String> {
        if self.pos == self.tokens.len() {
            Ok(())
        } else {
            Err(err(self.line, "Unexpected trailing input"))
        }
    }
    fn ty(&mut self, depth: usize) -> Result<Type, String> {
        if depth > 8 {
            return Err(err(self.line, "Type nesting exceeds 8"));
        }
        let ty = match self.ident()?.as_str() {
            "block" => Type::Block,
            "file" => Type::File,
            "int" => Type::Int,
            "float" => Type::Float,
            "bool" => Type::Bool,
            "string" => Type::String,
            "json" => Type::Json,
            name if NOT_CARRIED.contains(&name) => {
                return Err(err(
                    self.line,
                    format!("{name} is a Nif Script math or engine type; PatchScript has no math values or engine handles"),
                ))
            }
            "array" => {
                self.expect("<")?;
                let t = self.ty(depth + 1)?;
                if self.is(",") {
                    return Err(err(
                        self.line,
                        "Array sizes belong to Input and Struct field declarations",
                    ));
                }
                self.expect(">")?;
                Type::Array(Box::new(t))
            }
            name if RESERVED.contains(&name) => return Err(err(self.line, "Unknown type")),
            name => Type::Struct(name.to_string()),
        };
        Ok(if self.eat("?") {
            Type::Nullable(Box::new(ty))
        } else {
            ty
        })
    }
    /// A declared type with optional array bounds: `array<T, N>` or `array<T, a..b>`.
    fn sized_ty(&mut self) -> Result<(Type, Option<Bounds>), String> {
        if !self.is("array") {
            return Ok((self.ty(0)?, None));
        }
        self.pos += 1;
        self.expect("<")?;
        let item = self.ty(1)?;
        let bounds = if self.eat(",") {
            let count = |c: &mut Self| -> Result<usize, String> {
                match c.peek().cloned() {
                    Some(Token::Literal(Literal::Int(n))) if n >= 0 => {
                        c.pos += 1;
                        Ok(n as usize)
                    }
                    _ => Err(err(c.line, "Array size must be a whole number")),
                }
            };
            let min = count(self)?;
            let max = if self.eat(".") {
                self.expect(".")?;
                count(self)?
            } else {
                min
            };
            if min > max || max > MAX_ENTRIES {
                return Err(err(
                    self.line,
                    format!("Array size must satisfy 0 <= min <= max <= {MAX_ENTRIES}"),
                ));
            }
            Some(Bounds { min, max })
        } else {
            None
        };
        self.expect(">")?;
        Ok((Type::Array(Box::new(item)), bounds))
    }
    fn expr(&mut self, min: u8, depth: usize) -> Result<Expr, String> {
        if depth > 32 {
            return Err(err(self.line, "Expression nesting exceeds 32"));
        }
        let start_pos = self.pos;
        let mut lhs = if self.eat("!") {
            Expr::Unary("!".into(), Box::new(self.expr(UNARY, depth + 1)?))
        } else if self.eat("~") {
            Expr::Unary("~".into(), Box::new(self.expr(UNARY, depth + 1)?))
        } else if self.eat("-") {
            if matches!(self.peek(), Some(Token::Literal(Literal::Big(n))) if *n == 1 << 63) {
                self.pos += 1;
                Expr::Literal(Literal::Int(i64::MIN))
            } else {
                Expr::Unary("-".into(), Box::new(self.expr(UNARY, depth + 1)?))
            }
        } else if self.eat("(") {
            let e = self.expr(0, depth + 1)?;
            self.expect(")")?;
            e
        } else if self.eat("[") {
            let mut items = vec![];
            if !self.eat("]") {
                loop {
                    if items.len() >= 10000 {
                        return Err(err(self.line, "Array exceeds 10000 items"));
                    }
                    items.push(self.expr(0, depth + 1)?);
                    if self.eat("]") {
                        break;
                    }
                    self.expect(",")?;
                }
            }
            Expr::Array(items)
        } else {
            match self.peek().cloned() {
                Some(Token::Literal(v)) => {
                    self.pos += 1;
                    Expr::Literal(v)
                }
                Some(Token::Id(name)) => {
                    self.pos += 1;
                    if name == "walk" && self.eat("(") {
                        let root = self.expr(0, depth + 1)?;
                        self.expect(",")?;
                        let Some(Token::Literal(Literal::Str(edges))) = self.peek().cloned() else {
                            return Err(err(self.line, "walk edges must be a string literal"));
                        };
                        self.pos += 1;
                        if edges.is_empty() || edges.len() > 256 {
                            return Err(err(
                                self.line,
                                "walk follows \"tree\", \"allReferences\" or a link label",
                            ));
                        }
                        self.expect(")")?;
                        Expr::Walk(Box::new(root), edges)
                    } else if self.eat("(") {
                        Expr::Call(name, self.call_args(depth)?)
                    } else {
                        Expr::Variable(name)
                    }
                }
                _ => return Err(err(self.line, "Expected expression")),
            }
        };
        loop {
            if self.pos - start_pos > 128 {
                return Err(err(self.line, "Expression exceeds 128 tokens"));
            }
            if self.eat(".") {
                let name = self.ident()?;
                lhs = if self.eat("(") {
                    let args = self.call_args(depth)?;
                    Expr::MethodCall(Box::new(lhs), name, args)
                } else {
                    Expr::Property(Box::new(lhs), name)
                };
                continue;
            }
            if self.eat("[") {
                let index = self.expr(0, depth + 1)?;
                self.expect("]")?;
                lhs = Expr::Index(Box::new(lhs), Box::new(index));
                continue;
            }
            let Some(Token::Sym(op)) = self.peek() else {
                break;
            };
            // Shifts are two adjacent < or > tokens, so nested array<array<T>> types still lex.
            let next_is =
                |s: &str| matches!(self.tokens.get(self.pos + 1),Some(Token::Sym(v)) if v==s);
            let (op, width) = match op.as_str() {
                "<" if next_is("<") => ("<<".to_string(), 2),
                ">" if next_is(">") => (">>".to_string(), 2),
                other => (other.to_string(), 1),
            };
            let prec = match op.as_str() {
                "??" => 0,
                "||" => 1,
                "&&" => 2,
                "|" => 3,
                "^" => 4,
                "&" => 5,
                "==" | "!=" => 6,
                "<" | "<=" | ">" | ">=" => 7,
                "<<" | ">>" => 8,
                "+" | "-" => 9,
                "*" | "/" | "%" => 10,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.pos += width;
            let rhs = self.expr(prec + 1, depth + 1)?;
            lhs = Expr::Binary(Box::new(lhs), op, Box::new(rhs));
        }
        Ok(lhs)
    }
    /// Positional arguments after an opening parenthesis, through the closing one.
    fn call_args(&mut self, depth: usize) -> Result<Vec<Expr>, String> {
        let mut out = Vec::new();
        if self.eat(")") {
            return Ok(out);
        }
        loop {
            if out.len() >= MAX_ARGUMENTS {
                return Err(err(self.line, "Too many arguments"));
            }
            out.push(self.expr(0, depth + 1)?);
            if self.eat(")") {
                return Ok(out);
            }
            self.expect(",")?;
        }
    }
}
/// The top-level `.` of a statement ending in `.Name(...)`, whose parentheses close at the
/// end of the line.
fn trailing_call(tokens: &[Token]) -> Option<usize> {
    let sym = |i: usize, s: &str| matches!(tokens.get(i), Some(Token::Sym(v)) if v == s);
    let mut depth = 0usize;
    let mut last = None;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Sym(s) if s == "(" || s == "[" => depth += 1,
            Token::Sym(s) if s == ")" || s == "]" => depth = depth.saturating_sub(1),
            Token::Sym(s)
                if s == "."
                    && depth == 0
                    && matches!(tokens.get(index + 1), Some(Token::Id(_)))
                    && sym(index + 2, "(") =>
            {
                last = Some(index)
            }
            _ => {}
        }
    }
    let at = last?;
    // The call's parentheses must close at the last token.
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(at + 2) {
        match token {
            Token::Sym(s) if s == "(" || s == "[" => depth += 1,
            Token::Sym(s) if s == ")" || s == "]" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return (index + 1 == tokens.len()).then_some(at);
                }
            }
            _ => {}
        }
    }
    None
}
/// A declared default: a scalar literal, or a literal array of scalars for array types.
fn declared_default(c: &mut Cursor<'_>, ty: &Type, line: usize) -> Result<Literal, String> {
    if !matches!(ty, Type::Array(_)) {
        return input_literal(c, line);
    }
    c.expect("[")?;
    let mut items = Vec::new();
    if !c.eat("]") {
        loop {
            items.push(input_literal(c, line)?);
            if c.eat("]") {
                break;
            }
            c.expect(",")?;
        }
    }
    Ok(Literal::Array(items))
}
/// A scalar literal for an input default, with an optional leading minus.
fn input_literal(c: &mut Cursor<'_>, line: usize) -> Result<Literal, String> {
    let negative = c.eat("-");
    let Some(Token::Literal(value)) = c.peek().cloned() else {
        return Err(err(line, "Input default must be a scalar literal"));
    };
    c.pos += 1;
    if !negative {
        return Ok(value);
    }
    match value {
        Literal::Int(integer) => Ok(Literal::Int(-integer)),
        Literal::Big(integer) if integer == 1 << 63 => Ok(Literal::Int(i64::MIN)),
        Literal::Big(_) => Err(err(line, "Integer default exceeds signed 64-bit range")),
        Literal::Float(float) => Ok(Literal::Float(-float)),
        _ => Err(err(line, "Only numeric literals may be negated")),
    }
}
/// Names that are never struct names.
const RESERVED: &[&str] = &[
    "block",
    "file",
    "int",
    "float",
    "bool",
    "string",
    "json",
    "vec3",
    "quat",
    "transform",
    "skeleton",
    "poses",
    "metrics",
    "transfer",
    "clip",
    "array",
    "Name",
    "Input",
    "Resource",
    "Scope",
    "Struct",
    "endstruct",
    "Function",
    "return",
    "returns",
    "Block",
    "File",
    "For",
    "for",
    "loop",
    "if",
    "else",
    "endif",
    "end",
    "this",
    "walk",
    "true",
    "false",
    "null",
];
fn is_type(c: &Cursor<'_>, structs: &[String]) -> bool {
    ["block", "file", "int", "float", "bool", "string", "json", "array"]
        .iter()
        .chain(NOT_CARRIED)
        .any(|s| c.is(s))
        // Two identifiers in a row only start a declaration: a struct type, declared or
        // not (the compiler reports unknown types by name), then the variable.
        || matches!(c.peek(), Some(Token::Id(name)) if structs.contains(name) || !RESERVED.contains(&name.as_str()))
            && matches!(c.tokens.get(c.pos + 1), Some(Token::Id(_)))
}
struct Parser {
    lines: Vec<Line>,
    pos: usize,
    count: usize,
    structs: Vec<String>,
}
impl Parser {
    fn body(&mut self, depth: usize, stops: &[&str]) -> Result<Vec<Statement>, String> {
        if depth > MAX_NESTING {
            return Err(err(
                self.lines[self.pos.saturating_sub(1)].number,
                "Statement nesting exceeds 8",
            ));
        }
        let mut out = vec![];
        while self.pos < self.lines.len() {
            let line = &self.lines[self.pos];
            let mut c = Cursor {
                tokens: &line.tokens,
                pos: 0,
                line: line.number,
            };
            if stops.iter().any(|s| c.is(s)) {
                break;
            }
            self.count += 1;
            if self.count > MAX_STATEMENTS {
                return Err(err(line.number, "Script exceeds 256 statements"));
            }
            out.push(Statement::Line(line.number as u32));
            if c.eat("For") || c.eat("for") {
                c.expect("(")?;
                let ty = if is_type(&c, &self.structs) {
                    Some(c.ty(0)?)
                } else {
                    None
                };
                let variable = c.ident()?;
                c.expect(":")?;
                let source = c.expr(0, 0)?;
                c.expect(")")?;
                c.done()?;
                self.pos += 1;
                let body = self.body(depth + 1, &["loop"])?;
                self.close("loop")?;
                out.push(Statement::For {
                    ty,
                    variable,
                    source,
                    body,
                });
                continue;
            }
            if c.eat("return") {
                let value = if c.pos == c.tokens.len() {
                    None
                } else {
                    Some(c.expr(0, 0)?)
                };
                c.done()?;
                out.push(Statement::Return(value));
                self.pos += 1;
                continue;
            }
            if c.eat("if") {
                let condition = c.expr(0, 0)?;
                let braced = c.eat("{");
                c.done()?;
                self.pos += 1;
                if braced {
                    let then_body = self.body(depth + 1, &["}"])?;
                    let else_body = self.close_brace(depth)?;
                    out.push(Statement::If {
                        condition,
                        then_body,
                        else_body,
                    });
                    continue;
                }
                let then_body = self.body(depth + 1, &["else", "endif"])?;
                let else_body = if self.head("else") {
                    self.close("else")?;
                    self.body(depth + 1, &["endif"])?
                } else {
                    vec![]
                };
                self.close("endif")?;
                out.push(Statement::If {
                    condition,
                    then_body,
                    else_body,
                });
                continue;
            }
            let statement = if is_type(&c, &self.structs)
                && !matches!(c.tokens.get(c.pos+1),Some(Token::Sym(s)) if s==".")
            {
                let ty = c.ty(0)?;
                let name = c.ident()?;
                let value = if c.eat("=") {
                    Some(c.expr(0, 0)?)
                } else {
                    None
                };
                c.done()?;
                Statement::Declare { ty, name, value }
            } else if matches!(c.tokens.first(), Some(Token::Id(_)))
                && matches!(c.tokens.get(1),Some(Token::Sym(s)) if s=="(")
            {
                let call = c.expr(0, 0)?;
                c.done()?;
                if !matches!(call, Expr::Call(..)) {
                    return Err(err(c.line, "Expected a function call"));
                }
                Statement::Expression(call)
            } else {
                // The assignment target and method receiver share expression parsing.
                // Find only top-level punctuation so indexed and parenthesized object
                // handles have exactly the same accessor syntax as named handles.
                let mut depth = 0usize;
                let mut assignment = false;
                for token in c.tokens {
                    match token {
                        Token::Sym(s) if s == "(" || s == "[" => depth += 1,
                        Token::Sym(s) if s == ")" || s == "]" => depth = depth.saturating_sub(1),
                        Token::Sym(s) if s == "=" && depth == 0 => {
                            assignment = true;
                            break;
                        }
                        _ => {}
                    }
                }
                if assignment {
                    let target = c.expr(UNARY, 0)?;
                    c.expect("=")?;
                    let value = c.expr(0, 0)?;
                    c.done()?;
                    Statement::Assign { target, value }
                } else {
                    // A method call that ends the line names its member last:
                    // `this.Block("f1").SetField("x", 1)`.
                    let mut member = trailing_call(c.tokens);
                    let mut depth = 0usize;
                    for (index, token) in c.tokens.iter().enumerate() {
                        if member.is_some() {
                            break;
                        }
                        match token {
                            Token::Sym(s) if s == "(" || s == "[" => depth += 1,
                            Token::Sym(s) if s == ")" || s == "]" => {
                                depth = depth.saturating_sub(1)
                            }
                            Token::Sym(s)
                                if s == "."
                                    && depth == 0
                                    && matches!(c.tokens.get(index + 1), Some(Token::Id(_))) =>
                            {
                                // Earlier properties/indexes and empty getter calls may
                                // form the receiver of a later method, not its arguments.
                                let next = c.tokens.get(index + 2);
                                let continues = matches!(next,Some(Token::Sym(s)) if s=="." || s=="[")
                                    || (matches!(next,Some(Token::Sym(s)) if s=="(")
                                        && matches!(c.tokens.get(index+3),Some(Token::Sym(s)) if s==")")
                                        && matches!(c.tokens.get(index+4),Some(Token::Sym(s)) if s=="." || s=="["));
                                if !continues {
                                    member = Some(index);
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    let member = member
                        .ok_or_else(|| err(c.line, "Expected assignment or object method"))?;
                    let mut receiver_cursor = Cursor {
                        tokens: &c.tokens[..member],
                        pos: 0,
                        line: c.line,
                    };
                    let receiver = receiver_cursor.expr(UNARY, 0)?;
                    receiver_cursor.done()?;
                    c.pos = member + 1;
                    let name = c.ident()?;
                    let args = if c.eat("(") {
                        c.call_args(0)?
                    } else if c.pos == c.tokens.len() {
                        vec![]
                    } else {
                        vec![c.expr(0, 0)?]
                    };
                    c.done()?;
                    Statement::Method {
                        receiver,
                        name,
                        args,
                    }
                }
            };
            out.push(statement);
            self.pos += 1;
        }
        Ok(out)
    }
    fn head(&self, s: &str) -> bool {
        self.lines
            .get(self.pos)
            .is_some_and(|l| matches!(l.tokens.first(),Some(Token::Id(v)) if v==s))
    }
    /// The line ending a braced `if`: `}`, or `} else {` and the else body through its own `}`.
    fn close_brace(&mut self, depth: usize) -> Result<Vec<Statement>, String> {
        let Some(l) = self.lines.get(self.pos) else {
            return Err(err(
                self.lines.last().map_or(1, |l| l.number),
                "Missing `}`",
            ));
        };
        let mut c = Cursor {
            tokens: &l.tokens,
            pos: 0,
            line: l.number,
        };
        c.expect("}")?;
        let otherwise = c.eat("else");
        if otherwise {
            c.expect("{")?;
        }
        c.done()?;
        self.pos += 1;
        if !otherwise {
            return Ok(vec![]);
        }
        let body = self.body(depth + 1, &["}"])?;
        self.close("}")?;
        Ok(body)
    }
    fn close(&mut self, s: &str) -> Result<(), String> {
        let Some(l) = self.lines.get(self.pos) else {
            return Err(err(
                self.lines.last().map_or(1, |l| l.number),
                format!("Missing `{s}`"),
            ));
        };
        let mut c = Cursor {
            tokens: &l.tokens,
            pos: 0,
            line: l.number,
        };
        c.expect(s)?;
        c.done()?;
        self.pos += 1;
        Ok(())
    }
}
/// What a `Resource` line is told: PatchScript has no resources yet.
const RESOURCES: &str =
    "Resource declarations are not part of PatchScript yet; take a Work Space path as a string Input";

/// Parses one `.pws` source. Errors carry their line: `script.parse`, or
/// `script.resource-unsupported` for a `Resource` declaration.
pub fn parse(source: &str) -> Result<Program, Diagnostic> {
    program(source).map_err(|e| {
        let (line, message) = located(&e);
        let code = if message == RESOURCES {
            "script.resource-unsupported"
        } else {
            "script.parse"
        };
        let mut d = error(code, message);
        d.line = line;
        d.column = line.map(|_| 1);
        d
    })
}
/// Splits `line N, column 1: message` into its line and message.
fn located(e: &str) -> (Option<u32>, String) {
    e.strip_prefix("line ")
        .and_then(|s| s.split_once(", column 1: "))
        .and_then(|(l, m)| Some((Some(l.parse().ok()?), m.to_owned())))
        .unwrap_or((None, e.to_owned()))
}
fn program(source: &str) -> Result<Program, String> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(err(1, "Script source exceeds 65536 byte limit"));
    }
    let mut lines = Vec::new();
    for (i, raw) in source.lines().enumerate() {
        let tokens = lex(raw, i + 1)?;
        if !tokens.is_empty() {
            lines.push(Line {
                number: i + 1,
                tokens,
            });
        }
    }
    let mut p = Parser {
        lines,
        pos: 0,
        count: 0,
        structs: Vec::new(),
    };
    let mut name = None;
    if p.head("Name") {
        let l = &p.lines[p.pos];
        if l.tokens.len() != 2
            || !matches!(&l.tokens[1],Token::Literal(Literal::Str(s)) if !s.is_empty())
        {
            return Err(err(l.number, "Name requires a nonempty quoted string"));
        }
        if let Token::Literal(Literal::Str(value)) = &l.tokens[1] {
            name = Some(value.clone());
        }
        p.pos += 1;
    }
    let mut structs: Vec<StructDecl> = Vec::new();
    while p.head("Struct") {
        let l = &p.lines[p.pos];
        let line = l.number;
        if structs.len() >= MAX_STRUCTS {
            return Err(err(
                line,
                format!("At most {MAX_STRUCTS} structs are allowed"),
            ));
        }
        let mut c = Cursor {
            tokens: &l.tokens,
            pos: 1,
            line,
        };
        let struct_name = c.ident()?;
        c.done()?;
        if RESERVED.contains(&struct_name.as_str()) {
            return Err(err(line, format!("{struct_name} is reserved")));
        }
        p.pos += 1;
        let mut fields: Vec<Field> = Vec::new();
        loop {
            let Some(l) = p.lines.get(p.pos) else {
                return Err(err(line, "Missing `endstruct`"));
            };
            let mut c = Cursor {
                tokens: &l.tokens,
                pos: 0,
                line: l.number,
            };
            if ["Scope", "Input", "Resource", "Struct"]
                .iter()
                .any(|head| c.is(head))
            {
                return Err(err(line, "Missing `endstruct`"));
            }
            if c.eat("endstruct") {
                c.done()?;
                p.pos += 1;
                break;
            }
            if fields.len() >= MAX_FIELDS {
                return Err(err(
                    l.number,
                    format!("A struct has at most {MAX_FIELDS} fields"),
                ));
            }
            let (ty, bounds) = c.sized_ty()?;
            let field_name = c.ident()?;
            let default = if c.eat("=") {
                Some(declared_default(&mut c, &ty, l.number)?)
            } else {
                None
            };
            c.done()?;
            fields.push(Field {
                name: field_name,
                ty,
                default,
                bounds,
            });
            p.pos += 1;
        }
        p.structs.push(struct_name.clone());
        structs.push(StructDecl {
            name: struct_name,
            fields,
        });
    }
    let mut inputs = Vec::new();
    while p.head("Input") {
        if inputs.len() >= 32 {
            return Err(err(p.lines[p.pos].number, "At most 32 inputs are allowed"));
        }
        let l = &p.lines[p.pos];
        let mut c = Cursor {
            tokens: &l.tokens,
            pos: 1,
            line: l.number,
        };
        let (ty, bounds) = c.sized_ty()?;
        let input_name = c.ident()?;
        let default = if c.eat("=") {
            Some(declared_default(&mut c, &ty, l.number)?)
        } else {
            None
        };
        c.done()?;
        inputs.push(Input {
            name: input_name,
            ty,
            default,
            bounds,
        });
        p.pos += 1;
    }
    if p.head("Resource") {
        return Err(err(p.lines[p.pos].number, RESOURCES));
    }
    // An optional configuration handler before the main scope.
    let configure = match p.lines.get(p.pos) {
        Some(l) if matches!(l.tokens.as_slice(), [Token::Id(a), Token::Id(b)] if a == "Scope" && b == "Configure") =>
        {
            p.pos += 1;
            let body = p.body(0, &["end"])?;
            p.close("end")?;
            Some(body)
        }
        _ => None,
    };
    let l = p
        .lines
        .get(p.pos)
        .ok_or_else(|| err(1, "Expected Scope Block or Scope File"))?;
    let mut c = Cursor {
        tokens: &l.tokens,
        pos: 0,
        line: l.number,
    };
    if !c.eat("Scope") {
        return Err(err(l.number,"Expected Scope Block, Scope File or Scope Function; legacy for/in scripts must be rewritten with Scope and For (... : ...)"));
    }
    let scope = match c.ident()?.as_str() {
        "Block" => Scope::Block,
        "File" => Scope::File,
        "Function" => Scope::Function,
        "Run" => Scope::Run,
        "Configure" => {
            return Err(err(
                l.number,
                "Scope Configure comes once, before the script's main Scope",
            ))
        }
        _ => return Err(err(l.number, "Scope must be Block, File, Run or Function")),
    };
    if scope == Scope::Function && configure.is_some() {
        return Err(err(l.number, "A function has no Scope Configure"));
    }
    let function = if scope == Scope::Function {
        let name = c.ident()?;
        if RESERVED.contains(&name.as_str()) || p.structs.contains(&name) {
            return Err(err(l.number, format!("{name} is reserved")));
        }
        let returns = if c.eat("returns") {
            Some(c.ty(0)?)
        } else {
            None
        };
        Some(FunctionHead { name, returns })
    } else {
        None
    };
    let filter = if matches!(scope, Scope::Block | Scope::File) && c.eat("where") {
        Some(c.expr(0, 0)?)
    } else {
        None
    };
    c.done()?;
    p.pos += 1;
    let body = p.body(0, &["end"])?;
    p.close("end")?;
    if p.pos != p.lines.len() {
        return Err(err(
            p.lines[p.pos].number,
            "Only one script per source is supported",
        ));
    }
    Ok(Program {
        name,
        structs,
        inputs,
        scope,
        configure,
        function,
        filter,
        body,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literals_lex_without_a_json_parser() {
        let one = |source: &str| match lex(source, 1) {
            Ok(tokens) => match tokens.as_slice() {
                [Token::Literal(l)] => Ok(l.clone()),
                other => panic!("{source}: {other:?}"),
            },
            Err(e) => Err(e),
        };
        assert_eq!(
            one(r#""a\"b\\c\/d\b\f\n\r\té🦀""#).unwrap(),
            Literal::Str("a\"b\\c/d\u{8}\u{c}\n\r\té🦀".into())
        );
        for bad in [
            r#""\x""#,
            r#""\u12""#,
            r#""\ud83e""#,
            "\"open",
            "\"tab\there\"",
        ] {
            assert!(one(bad).is_err(), "{bad}");
        }
        assert_eq!(one("42").unwrap(), Literal::Int(42));
        assert_eq!(one("9223372036854775807").unwrap(), Literal::Int(i64::MAX));
        assert_eq!(one("9223372036854775808").unwrap(), Literal::Big(1 << 63));
        assert_eq!(one("1.5e2").unwrap(), Literal::Float(150.0));
        assert_eq!(one("2E-1").unwrap(), Literal::Float(0.2));
        assert_eq!(one("0x7F").unwrap(), Literal::Int(127));
        assert_eq!(one("99999999999999999999").unwrap(), Literal::Float(1e20));
        for bad in ["01", "1.", "1e", "1e+", "1e400"] {
            assert!(one(bad).is_err(), "{bad}");
        }
        assert_eq!(one("null").unwrap(), Literal::Null);
        // Object literals are not part of the language.
        assert!(parse(
            "Scope File
json j = {\"a\": 1}
end"
        )
        .is_err());
    }
    #[test]
    fn constructs() {
        assert!(parse("Name \"Alpha\"\r\nScope File\r\n string s = \"NiAlphaProperty // #\"\n For (block Entry : this.SelectedBlocks)\n if (Entry.GetType() == s || false) // c\n Entry.SetThreshold 42\n else\n int x = 1 + 2 * 3\n endif\n loop\nend").is_ok());
    }
    #[test]
    fn old_rejected() {
        assert!(parse("for block in selected\nend")
            .err()
            .unwrap()
            .message
            .contains("legacy"));
    }
    #[test]
    fn bounds() {
        assert!(parse(&"#".repeat(MAX_SOURCE_BYTES + 1)).is_err());
        assert!(parse("Scope File\nif true\nend").is_err());
        assert!(parse("Scope Block\nthis.Threshold = (((42)))\nend").is_ok());
    }
}
