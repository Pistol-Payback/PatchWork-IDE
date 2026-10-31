# patchwork-distributed

Provider-neutral building blocks for mapping cloud and distributed logic into a block tree.
Provider plugins (AWS, GCP, Azure, Kubernetes, on-prem) should **extend** these types and add
provider fields, rather than invent parallel ones — see `examples/plugins/aws-shop`.

- Placement: `distributed.zone` (account / region / cluster / VPC) nests zones and components.
- Compute: `distributed.service`, `distributed.function` (serverless).
- Communication: `distributed.endpoint` (sync), `distributed.channel` (queue/topic/stream).
- State: `distributed.datastore`. Time: `distributed.schedule`.
- `component.code` links a deployed thing to the code blocks that implement it, which is what
  lets impact analysis cross from a code change to the infrastructure it runs on.

Record delivery `semantics` and datastore `consistency`: they are what distributed-system
contracts (ordering, idempotency, staleness) are written against.
