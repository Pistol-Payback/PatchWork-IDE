# aws-shop (example plugin)

Shows how a user or agent maps their own cloud into PatchWork: extend the provider-neutral
`patchwork-distributed` types, add provider fields, and nothing else. Because `aws.lambda`
*is a* `distributed.function`, every walk, script and impact rule written for the default
plugin already understands it.

`examples/aws-shop.acf` is a document using these types; `scripts/check.*` validates it.
