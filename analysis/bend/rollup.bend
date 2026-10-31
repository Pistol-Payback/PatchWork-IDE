# Statistical roll-up kernel (used by `pw-run`, ADR 0008).
#
# The System tree is encoded first-child / next-sibling. Each node carries its own evidence
# counters: errors, warnings, infos, test runs, passed runs, fuzz crashes, ZAP alerts, failed
# fault scenarios, and pieces of evidence. `roll` folds the tree in parallel (HVM splits every
# `fold` branch across cores) and returns, for every System, the totals of its subtree as a flat
# list of rows `[idx, e, w, i, r, p, c, a, f, v, idx, …]`. `pw-run` generates `main` with the
# real tree and checks the result against its Rust mirror; the `main` below is a fixed example
# for the gate.

type Sys:
  Node { idx, e, w, i, r, p, c, a, f, v, ~child, ~next }
  Nil

type Tot:
  Tot { e, w, i, r, p, c, a, f, v }

def Tot/add(x, y):
  match x:
    case Tot/Tot:
      match y:
        case Tot/Tot:
          return Tot/Tot { e: x.e + y.e, w: x.w + y.w, i: x.i + y.i, r: x.r + y.r, p: x.p + y.p, c: x.c + y.c, a: x.a + y.a, f: x.f + y.f, v: x.v + y.v }

def cat(xs, ys):
  match xs:
    case List/Nil:
      return ys
    case List/Cons:
      return List/Cons(xs.head, cat(xs.tail, ys))

def row(idx, t):
  match t:
    case Tot/Tot:
      return [idx, t.e, t.w, t.i, t.r, t.p, t.c, t.a, t.f, t.v]

# (total of this node's subtree and its following siblings, rows for all of them)
def roll(s):
  fold s:
    case Sys/Node:
      (ct, crows) = s.child
      (nt, nrows) = s.next
      sub = Tot/add(Tot/Tot { e: s.e, w: s.w, i: s.i, r: s.r, p: s.p, c: s.c, a: s.a, f: s.f, v: s.v }, ct)
      return (Tot/add(sub, nt), cat(row(s.idx, sub), cat(crows, nrows)))
    case Sys/Nil:
      return (Tot/Tot { e: 0, w: 0, i: 0, r: 0, p: 0, c: 0, a: 0, f: 0, v: 0 }, [])

def main():
  tree = Sys/Node { idx: 0, e: 0, w: 1, i: 0, r: 5, p: 5, c: 0, a: 1, f: 0, v: 6, child: Sys/Node { idx: 1, e: 2, w: 0, i: 0, r: 5, p: 4, c: 1, a: 0, f: 0, v: 6, child: Sys/Nil, next: Sys/Node { idx: 2, e: 1, w: 0, i: 0, r: 0, p: 0, c: 0, a: 0, f: 1, v: 3, child: Sys/Nil, next: Sys/Nil } }, next: Sys/Nil }
  (t, rows) = roll(tree)
  return rows
