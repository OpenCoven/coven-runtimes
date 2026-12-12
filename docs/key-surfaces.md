# Key surfaces: how a runtime mates to its model client

A runtime is an agent CLI, and every agent CLI reaches a model through a *key surface*: the place a
credential, an endpoint, or a local model file comes from. This page surveys those surfaces and the
boundary Coven keeps around them.

The point is a boundary, not a credential store.

## The boundary

Coven never reads, proxies, persists, or mints a provider credential. From
[`AUTH.md`](https://github.com/OpenCoven/coven/blob/main/docs/AUTH.md):

> Harness provider credentials stay in the harness provider's normal local auth flow. Coven should
> not read, proxy, persist, or mint Codex, Claude Code, OpenAI, Anthropic, GitHub, or OpenClaw
> credentials.

So a key surface is owned by the runtime, a harness, the operator, or a local service the operator
runs, never by the Coven daemon. What Coven may know is the surface's **shape and name** (which
environment variable, which login file, which local model path), never its value. For model
selection a manifest declares only `model_flag`, `model_arg_template`, and `model_id_transform`;
the rest of a `RuntimeAdapter` covers launch argv, capabilities, sandbox, continuity, and registry
metadata, and `install_hint` is the sentence `coven doctor` prints. There is deliberately no field
for a secret, and adding one would cross the boundary above.

## The surface taxonomy

Every model client seen so far mates through one or more of these:

| Surface | Who owns the value | Examples |
| --- | --- | --- |
| Process environment | The operator's shell | `OPENAI_API_KEY`, `ANTHROPIC_API_KEY` |
| Dotenv / project env file | The operator's checkout | `.env` beside a project |
| Harness login store | The harness CLI | an OAuth login in the OS keychain or a credentials file |
| Harness credential pool | The harness | an ordered pool of keys with cooldowns |
| Endpoint override | The operator | `<PROVIDER>_BASE_URL` |
| Operator key store | A local service | a credential document in a local database |
| Local model file | The operator | GGUF/safetensors passed to a local engine |

Two distinctions matter when a runtime is wired up:

1. **Provider identity is not endpoint identity.** A key can exist while the endpoint is a
   coding-plan host rather than the public API. A manifest that transforms model ids
   (`model_id_transform`) is describing the model *name*; it says nothing about which host the key
   is valid for.
2. **A key being present is not a key being good.** A resolved string can 401 or be out of quota.
   The only honest check is a cheap live probe, and only where the provider speaks the probe's
   protocol.

A third split keeps the design small: the *listing* is discovery, the *catalog* is facts, and the
*decision* is a strategy over facts. None of those needs to see a secret.

## What the manifest can say today

For model selection, [`conformance.md`](conformance.md) defines:

- `model_flag` for a simple `--flag <value>` selector;
- `model_arg_template` for argv shapes that are not a single flag, with `{model}` required;
- `model_id_transform` (`strip_provider` or `preserve`) when the runtime wants provider prefixes
  kept.

Declare neither and `coven run --model` is a warned no-op. That is the whole model surface: a
runtime that owns its own keying needs nothing else from Coven.

## Checklist for a runtime author

- Keep the credential in the runtime/provider-owned or operator-owned surface your CLI supports; do
  not pass it through Coven argv or the manifest.
- Use `model_flag`/`model_arg_template` plus `model_id_transform` to express selection.
- Make your install and login hint one sentence in `install_hint`, so `coven doctor` is useful.
- If you resolve an endpoint from a key, resolve key and base URL from one snapshot.
- Treat a present key as unproven until a cheap probe succeeds, and say so when no probe exists.
- For a local engine, say that the model surface is a path; there is nothing to key.

## Open questions

- Should a manifest gain a read-only `key_surface` descriptor (names only: env vars, login files,
  local path) so `coven doctor` can report *which* surface a runtime will use without reading it?
- Should `coven doctor` probe a runtime's cheapest model when the runtime exposes one, or stay a
  presence check?
- How should a harness pool with cooldowns be surfaced to the operator without Coven becoming the
  pool?
