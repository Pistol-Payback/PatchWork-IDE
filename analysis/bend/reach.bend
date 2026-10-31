# Statistical reach kernel (seed).
#
# A CallTree is the spanning tree of a Stitch/call graph rooted at a changed symbol.
# Each node carries how often it was observed (`hits`) out of `runs` instrumented runs.
# `reach` folds the tree in parallel (HVM splits every `fold` branch across cores) and
# returns the summed observed reach plus the count of never-observed nodes — the
# "unknowns" an impact report must surface rather than hide.

type CallTree:
  Node { hits, ~left, ~right }
  Leaf { hits }

type Reach:
  R { observed, unobserved }

def Reach/add(a, b):
  match a:
    case Reach/R:
      match b:
        case Reach/R:
          return Reach/R { observed: a.observed + b.observed, unobserved: a.unobserved + b.unobserved }

def Reach/of(hits):
  if hits == 0:
    return Reach/R { observed: 0, unobserved: 1 }
  else:
    return Reach/R { observed: hits, unobserved: 0 }

def reach(tree):
  fold tree:
    case CallTree/Node:
      return Reach/add(Reach/of(tree.hits), Reach/add(tree.left, tree.right))
    case CallTree/Leaf:
      return Reach/of(tree.hits)

# Synthetic workload: a complete tree of depth `d` with pseudo-random hit counts.
def gen(d):
  bend d, x = 1:
    when d > 0:
      return CallTree/Node { hits: x % 5, left: fork(d - 1, 2 * x), right: fork(d - 1, 2 * x + 1) }
    else:
      return CallTree/Leaf { hits: x % 5 }

def main():
  return reach(gen(16))
