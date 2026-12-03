# Key surfaces: how a runtime mates to its model client

A runtime is an agent CLI, and every agent CLI reaches a model through a *key surface*: the place a
credential, an endpoint, or a local model file comes from. This page surveys those surfaces across
the runtimes Coven drives, and records two reference implementations of the same idea outside
Coven: TrikeShed's KeyMux/ModelMux and the kinfer inference engine.

The point is a boundary, not a credential store.

## The boundary

Coven never reads, proxies, persists, or mints a provider credential. From
[`AUTH.md`](https://github.com/OpenCoven/coven/blob/main/docs/AUTH.md):

> Harness provider credentials stay in the harness provider's normal local auth flow. Coven should
> not read, proxy, persist, or mint Codex, Claude Code, OpenAI, Anthropic, GitHub, or OpenClaw
> credentials.

So a key surface is always *owned by the runtime*, never by the daemon. What Coven may know is the
surface's **shape and name** (which environment variable, which login file, which local model
path), never its value. The manifest in this repo declares argv only: `model_flag`,
`model_arg_template`, `model_id_transform`, and the install hint that `coven doctor` prints. There
is deliberately no field for a secret, and adding one would cross the boundary above.

## The surface taxonomy

Every model client seen so far mates through one or more of these:

| Surface | Who owns the value | Examples |
| --- | --- | --- |
| Process environment | The operator's shell | `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `OPENROUTER_API_KEY` |
| Dotenv / project env file | The operator's checkout | `.env` beside a project, `~/.hermes/.env` |
| Harness login store | The harness CLI | Claude Code's OAuth login (macOS Keychain item or `.credentials.json`), Codex's auth file, `gh auth` for Copilot |
| Harness credential pool | The harness | Hermes' `auth.json` pool, priority-ordered with cooldowns |
| Endpoint override | The operator | `<PROVIDER>_BASE_URL`, `GLM_BASE_URL`, `KIMI_BASE_URL` |
| Operator key store | A local service | CouchDB credential documents |
| Local model file | The operator | GGUF/safetensors passed to a local engine |

Two distinctions matter when a runtime is wired up:

1. **Provider identity is not endpoint identity.** `llm.zai.key` can exist while the endpoint is the
   coding-plan host rather than the public API. A manifest that transforms model ids
   (`model_id_transform`) is describing the model *name*; it says nothing about which host the key
   is valid for.
2. **A key being present is not a key being good.** A resolved string can 401 or be out of quota.
   The only honest check is a cheap live probe, and only where the provider speaks the probe's
   protocol.

## What the manifest can say today

For model selection, [`conformance.md`](conformance.md) defines:

- `model_flag` for a simple `--flag <value>` selector;
- `model_arg_template` for argv shapes that are not a single flag, with `{model}` required;
- `model_id_transform` (`strip_provider` or `preserve`) when the runtime wants provider prefixes
  kept.

Declare neither and `coven run --model` is a warned no-op. That is the whole model surface: a
runtime that owns its own keying needs nothing else from Coven.

## Reference implementation 1: TrikeShed KeyMux

TrikeShed's `borg.trikeshed.agent.keymux` is a multiplexer over key surfaces, in Kotlin.

**Path algebra.** A key is a dotted path, `llm.<provider>.key` or `llm.<provider>.base_url`
(`KeyMux.kt`, `KeyPath`). Provider and model identifiers are opaque: `custom:api.loom.example` and
`glm-5.3` are single identities, so `toKeyPath()` only splits the last field.

**Source algebra.** `KeySource` is a sealed reader/writer with `read(path)`, `write(path, value)`,
and `invalidate()`. Implementations include `EnvSource`, `EnvVarSource`, `PersistSource`,
`ApiSource`, `ReactorSource`, `FixedKeySource`, `PinOverlaySource`, `CachedKeySource`, plus the
harness-owned readers:

- `HarnessSource` resolves conventional provider env names through `HarnessRegistry`, a table of
  `HarnessProvider(id, envVars, defaultBaseUrl, probeModel, baseUrlEnvVar, publicModels)`;
- `ClaudeCodeSource` reads Claude Code's own OAuth login from the Keychain or
  `.credentials.json`, read-only, because the refresh token is single-use and belongs to the CLI
  that rotates it;
- `HermesCredentialSource` reads Hermes' `auth.json` credential pool, following its
  `env:<VAR>` indirection;
- `CouchKeyStore` reads operator-managed credentials from CouchDB;
- `OAuth` classifies a token as a Console key or a Claude Code bearer and reads its expiry.

**Resolution.** `FirstWinsResolver` over an ordered binding list; `resolveLlm` takes one immutable
snapshot of the pin overlay and credential pool so a key and its base URL cannot come from two
different snapshots. `operatorKeyMux()` fixes the operator lane order: harness env, raw env,
Hermes pool, Claude Code login, then remaining dotenv/harness credentials.

KeyMux is the key half of the picture: it never invents a credential, it only decides which owned
surface answers a path.

## Reference implementation 2: TrikeShed ModelMux

`borg.trikeshed.agent.modelmux` is the model half.

- `ModelDiscovery` parses `/models` listings in both wire shapes it has seen: OpenAI-shaped
  `{"data":[{"id": …}]}` and OpenRouter-shaped entries with `context_length` and `pricing`.
  Unknown fields stay unknown; discovery never fabricates headroom it cannot see.
- `ModelCatalog` carries neutral facts per candidate: provider, model, free tier, quota remaining
  (-1 unobserved, 0 an explicit exhaustion report), latency, quoted price, and cache affinity.
- Routing strategies are provider-blind by invariant: a strategy may read facts, never provider
  identity.
- `MuxAdmission` bounds physical concurrency with named pools, separate from the logical bindings.
- `AutoFallbackRule`, `Airgap`, and the quota ledger cover exhaustion, offline mode, and metering.

The lesson for Coven is the split: the *listing* is discovery, the *catalog* is facts, and the
*decision* is a strategy over facts. None of those needs to see a secret.

## Reference implementation 3: kinfer

`kinfer` (a Kotlin/JVM inference engine) has no key surface: it loads safetensors or GGUF from disk
and runs CUDA kernels through the FFM API. But it is not only a local engine. Its `serve` mode is a
model host with a koboldcpp-compatible HTTP surface (`Server.kt`): `GET /v1/models` and `/models`,
`POST /v1/chat/completions` (JSON or SSE), readiness and perf endpoints. That makes it a model
client's peer, and the place where a model spec matters: the listing it returns is exactly the
surface a client reads to learn what the server can do. A host like this should advertise the
grammar it serves with `describedby` and validate the profile it publishes, the same way the
patched server hosts do. The key surface stays empty; the model surface is where the work is.

## Checklist for a runtime author

- Keep the credential in your CLI's own store; do not pass it through Coven argv or the manifest.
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
