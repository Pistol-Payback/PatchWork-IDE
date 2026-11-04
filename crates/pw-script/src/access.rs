//! What a compiled script can read, write and call (Nif Kit `script-scope-scheduling`, "Block
//! jobs and shared state"). The scheduler needs a job's complete read, write and effect scope
//! before it runs jobs in parallel, so this walks the whole program, called functions included,
//! and answers conservatively: anything it can't place counts as reaching the whole document.
//! Different block ids prove nothing, since a handle can reach any block.
use std::collections::BTreeSet;
use std::sync::Arc;

use crate::compiler::{Expression, ExpressionNode, Function, Instruction, Step};
use crate::document::{Op, Reach};
use crate::parser::Scope;
use crate::Effect;

/// What a job may write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Writes {
    Nothing,
    /// Only the job's own block, through `this`.
    This,
    /// Other blocks, or the document's structure.
    Document,
}

/// A script's access, over every path through it.
#[derive(Debug, Clone)]
pub struct Access {
    pub writes: Writes,
    /// It reads something other than `this`.
    pub reads_elsewhere: bool,
    /// The registered functions it can call, in name order.
    pub calls: BTreeSet<String>,
    /// A function it can call declares nothing about what it shares (ADR 0025 decision 14).
    pub undeclared: Option<String>,
    /// A resource jobs would share through a function: `(function, resource)`.
    pub shared: Option<(String, String)>,
}

/// Why jobs of this script can't run side by side across files, if they can't.
pub(crate) fn effects_reason(a: &Access) -> Option<String> {
    if let Some((function, resource)) = &a.shared {
        return Some(format!("`{function}` shares `{resource}` between jobs"));
    }
    a.undeclared
        .as_ref()
        .map(|f| format!("`{f}` doesn't declare what it shares"))
}

/// Why block jobs of one document can't run side by side, if they can't: the symmetric condition
/// `W(A) ∩ (R(B) ∪ W(B)) = ∅`. Jobs that write nothing hold it whatever they read; jobs that
/// write only their own block hold it when they also read only that block and call nothing,
/// since a registered function reads the candidate.
pub(crate) fn block_reason(a: &Access) -> Option<String> {
    match a.writes {
        Writes::Nothing => None,
        Writes::Document => Some("it writes beyond its own block".into()),
        Writes::This if a.reads_elsewhere => {
            Some("it writes its own block and reads others".into())
        }
        Writes::This if !a.calls.is_empty() => {
            Some("it writes its own block and calls registered functions".into())
        }
        Writes::This => None,
    }
}

pub(crate) fn analyze(
    body: &Arc<[Instruction]>,
    filter: Option<&Expression>,
    scope: Scope,
) -> Access {
    let mut w = Walker {
        access: Access {
            writes: Writes::Nothing,
            reads_elsewhere: false,
            calls: BTreeSet::new(),
            undeclared: None,
            shared: None,
        },
        seen: BTreeSet::new(),
        scope_block: scope == Scope::Block,
    };
    if let Some(e) = filter {
        w.expr(e, true);
    }
    w.body(body, true);
    w.access
}

struct Walker {
    access: Access,
    /// Functions already walked, by name.
    seen: BTreeSet<String>,
    scope_block: bool,
}

impl Walker {
    fn body(&mut self, body: &[Instruction], entry: bool) {
        for i in body {
            self.instruction(i, entry);
        }
    }

    fn function(&mut self, f: &Arc<Function>) {
        if self.seen.insert(f.name.clone()) {
            self.body(&f.body, false);
        }
    }

    fn instruction(&mut self, i: &Instruction, entry: bool) {
        match i {
            Instruction::Declare { value, .. } => {
                if let Some(e) = value {
                    self.expr(e, entry);
                }
            }
            Instruction::Assign { value, .. } | Instruction::Output(_, value) => {
                self.expr(value, entry)
            }
            Instruction::Fail(e) | Instruction::Emit(e) => self.expr(e, entry),
            Instruction::IndexAssign { index, value, .. } => {
                self.expr(index, entry);
                self.expr(value, entry);
            }
            Instruction::PathAssign { steps, value, .. } => {
                for s in steps {
                    if let Step::Index(e) = s {
                        self.expr(e, entry);
                    }
                }
                self.expr(value, entry);
            }
            Instruction::Member { receiver, op, args } => self.member(receiver, *op, args, entry),
            Instruction::Register {
                name, args, facts, ..
            } => {
                for (_, e) in args {
                    self.expr(e, entry);
                }
                self.access.calls.insert(name.clone());
                match &facts.shares {
                    None => {
                        self.access.undeclared.get_or_insert_with(|| name.clone());
                    }
                    Some(shared) => {
                        if let Some(r) = shared.first() {
                            self.access
                                .shared
                                .get_or_insert_with(|| (name.clone(), r.clone()));
                        }
                    }
                }
                debug_assert!(facts.effect != Effect::Write, "scripts never call writes");
            }
            Instruction::For { source, body, .. } => {
                self.expr(source, entry);
                self.body(body, entry);
            }
            Instruction::If {
                condition,
                then_body,
                else_body,
            } => {
                self.expr(condition, entry);
                self.body(then_body, entry);
                self.body(else_body, entry);
            }
            Instruction::Invoke { function, args, .. } => {
                for a in args {
                    self.expr(a, entry);
                }
                self.function(function);
            }
            Instruction::Return(value) => {
                if let Some(e) = value {
                    self.expr(e, entry);
                }
            }
            Instruction::SetInput { value, .. } => self.expr(value, entry),
            Instruction::Choices { values, labels, .. } => {
                self.expr(values, entry);
                if let Some(l) = labels {
                    self.expr(l, entry);
                }
            }
            Instruction::Pass | Instruction::Line(_) => {}
        }
    }

    /// A handle member. Only the entry script's slot 0 in `Scope Block` is `this`: an alias, a
    /// function's parameter or a loop variable could be any block.
    fn member(&mut self, receiver: &Expression, op: Op, args: &[Expression], entry: bool) {
        let this = entry && self.scope_block && matches!(receiver.node, ExpressionNode::Slot(0));
        self.expr(receiver, entry);
        for a in args {
            self.expr(a, entry);
        }
        match op.reach() {
            Reach::Read if !this => self.access.reads_elsewhere = true,
            Reach::Read => {}
            Reach::Document => self.access.reads_elsewhere = true,
            Reach::Write if this => self.access.writes = self.access.writes.max(Writes::This),
            Reach::Write | Reach::Structure => self.access.writes = Writes::Document,
        }
    }

    fn expr(&mut self, e: &Expression, entry: bool) {
        match &e.node {
            ExpressionNode::Literal(_) | ExpressionNode::Slot(_) | ExpressionNode::NewStruct(_) => {
            }
            ExpressionNode::Array(items) | ExpressionNode::Function(_, items) => {
                for i in items {
                    self.expr(i, entry);
                }
            }
            ExpressionNode::Index(a, b) | ExpressionNode::Binary(a, _, b) => {
                self.expr(a, entry);
                self.expr(b, entry);
            }
            ExpressionNode::Unary(_, a) | ExpressionNode::Field(a, _) => self.expr(a, entry),
            ExpressionNode::Member { receiver, op, args } => {
                self.member(receiver, *op, args, entry)
            }
            ExpressionNode::Walk(root, _) => {
                self.expr(root, entry);
                self.access.reads_elsewhere = true;
            }
        }
    }
}
