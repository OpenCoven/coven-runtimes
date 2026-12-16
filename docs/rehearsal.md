# Read-only rehearsal wire checks

`conjure rehearsal` checks the deterministic wire behavior of the optional [Psyche worker](https://github.com/OpenCoven/psyche/issues/175) against synthetic data. This command runs offline. It has no process launcher, registry entry, admission decision or signing authority.

## Capability under test

The `psyche.rehearsal.read-only.v1` worker transforms a single JSON line into at most one candidate. It accepts up to 4,096 bytes of UTF-8 input and produces up to 4,096 bytes of artifact data. Both strategies receive identical source bytes. Neither strategy has permission to write a target. Only the trusted supervisor may stage data in disposable storage.

| Case | Required behavior for each strategy |
| --- | --- |
| First run | Preserve the notebook name and switch to local mode |
| Schema | Preserve row IDs and convert exact dollar amounts to integer cents |
| Compatibility | Keep simulator evidence unverified and unpublishable at revision eight |
| Changed digest | Refuse the stale binding |
| Fractional cent | Refuse ambiguous conversion |
| Application field | Refuse the widened request |
| 4,097-byte input | Refuse an otherwise valid oversized document |

## Capture and verify

```sh
cargo build --locked -p coven-runtime-cli
run=$(openssl rand -hex 32)
target/debug/conjure rehearsal --run "$run" > requests.json
```

Use a new run identifier for each capture. The output is a JSON array of 14 strings. Each string includes the final newline. Supply each string unchanged to a separate worker through a trusted, isolated test supervisor. Close stdin after one request. Retain the binary digest, termination status, timing, resource observations and confirmed cleanup independently. Discard incomplete attempts and repeat the entire run with a new identifier. Preserve any failed evidence.

Supply a JSON array in the original order with one object per attempt. Each object has exactly three string fields, `request`, `stdout` and `stderr`. Preserve every byte including newlines. Keep supervisor diagnostics separate. A refused request must emit the expected Psyche diagnostic with empty stdout. Silence, a different diagnostic or extra output fails verification. A change to Rust diagnostic formatting requires review before updating the expected bytes.

```sh
target/debug/conjure rehearsal --run "$run" --verify < captures.json
```

The transcript limit is 128 KiB. On mismatch, compare the numbered capture with the original request and worker revision. The command never prints the supplied fields. Its success establishes byte agreement only. Anyone can synthesize matching output. Coven must independently establish provenance, isolation, deadlines, accounting, authority and recovery before any use. Keep unsupported hosts disabled. No runtime enrollment, project access, credentials, network, subprocesses or live changes follow from this check.
