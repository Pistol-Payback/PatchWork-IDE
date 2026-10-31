# patchwork-flow

Control flow and data flow, attached to `code.function` blocks. These blocks are derived and
demand-driven: create a `flow.cfg` only for functions someone is asking about, stamp it with the
revision it was computed for, and treat it as stale once that function changes.

`successors` and `flowsTo` are back links, so tree views stay finite. Walk them with
`allReferences` or the dedicated `controlFlow` / `dataFlow` edge kinds.
