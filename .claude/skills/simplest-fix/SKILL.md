---
name: simplest-fix
description: Use before adding architecture to solve a design problem, and when weighing a review's or proposal's recommendation: fingerprints, identities, registries, versioning schemes, new layers, caches, new ABI calls. Check whether a decision already made removes the problem, or part of it, then take the smallest fix that holds. Trigger on spec reviews, design proposals, "should we add…", and any fix that adds a new concept.
---

# The simplest fix that holds

A real problem doesn't need the fix that was proposed for it. Reviews find real problems and then answer them with
general machinery, built for a system that hasn't made PatchWork's decisions. Often a decision already made removes
the problem, or most of it.

Keep the two apart: **is the problem real?** and **is this the fix?** Accepting one doesn't accept the other.

## 1. Confirm the problem

Read the code or the text the claim is about. If it's real, it stays real whatever the fix turns out to be: never
dismiss a finding because its solution is too big.

## 2. Ask what's already decided

Before designing anything, go through what already holds here:

- **What already runs at this point?** A check at load means a later check needn't exist. (`ABI_VERSION` is checked before
  any header is read, so a bootstrap prefix isn't needed.)
- **What can't happen any more?** A session that only starts at boot has one registry per process, so nothing needs a
  registry identity.
- **What do we control on both sides?** One crate compiled by both sides can't drift, so it needs less defence than an
  interface between strangers.
- **What rule already forbids this?** Greenfield means no migration paths. Consent already covers trust in native code.
- **What's the rarest case?** If it's rare, a host call or a slow path may be enough.

Check the decision still holds in the code before leaning on it. A decision the code doesn't honour is a bug to fix, not
a simplification. (The refresh button still rebuilt plugins, which broke "a session starts at boot".)

## 3. Prefer, in order

1. **Removing the problem:** an earlier decision, or a small change that makes the case impossible.
2. **Making one thing stronger:** one process-wide counter, not a four-part identity.
3. **A rule or a check** at the place that already runs.
4. **A new concept,** only when the others can't hold.

A fix that adds a type, an identity, a version, a cache or a layer has to say what it costs forever, not only what it
solves today. An index beats a hash lookup, and a stated rule beats a mechanism that enforces it.

## 4. Don't cut what's needed

Simplifying isn't dropping a safety property. For each fix you shrink, say what still protects against the original
problem, and name the case where the simple version fails. If you can't, keep the fuller fix. Soundness rules stay:
lifetimes, bounds, alignment and anything that can misread memory get no shortcut.

## 5. Report it

For each item say whether the problem is real, then which fix: accept it, or simplify it and say which decision makes
that safe. If a decision can't be relied on, say so, and name what would have to change.
