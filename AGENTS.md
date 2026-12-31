# Consignes pour les sessions d'agent

Lire [CLAUDE.md](CLAUDE.md) avant toute modification (issue #216).

## Language and runtime policy

Rust is the primary implementation language. Implement all first-party business
logic and runtime services in Rust. Keep domain and application code independent
of inference runtimes. Prefer existing Rust crates and architectural boundaries.
Native Apple integrations may use Swift. JavaScript is limited to necessary
browser glue. Keep shell scripts thin entry points for building, installing and
launching.

Do not use Python for business logic, runtime services, network transports,
model selection or routing, authentication, permissions, configuration,
migrations, backups, monitoring, diagnostics, tests, benchmarks or CI tooling.
Use native Rust tests and Cargo tooling. Standard builds, tests and installations
must work without a Python interpreter. External MLX inference is the only
permitted exception when technically justified. Keep any required MLX adapter
minimal, isolated, optional and explicitly documented. Core functionality must
work without MLX. Any new exception requires explicit owner approval. Never
embed Python in shell scripts, generated files or other runtimes to bypass this
policy.

## Engineering principles

Prefer deleting obsolete functionality over translating it. Avoid mechanical
line-by-line ports. Reuse domain types, application services and ports. Prefer
small cohesive modules. Avoid duplicate runtimes, competing sources of truth,
unnecessary background processes and speculative abstractions. Minimize new
dependencies and bound resource usage. Preserve cancellation, idempotency and
effect guarantees. Use English identifiers and code comments. Document
architectural decisions only when necessary.
