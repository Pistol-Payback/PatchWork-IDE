# aws-shop (example plugin)

Shows how a user or agent maps their own cloud into PatchWork: a block type pack of generic
deployment shapes (`aws.zone`, `aws.function`, `aws.channel`, ...) with the provider's types
extending them. Because `aws.lambda` *is an* `aws.function`, a walk, script or impact rule written
for the shape already understands it.

`examples/aws-shop.acf` is a document using these types; `scripts/check.*` validates it.
