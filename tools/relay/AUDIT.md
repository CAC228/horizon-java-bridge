# Portability audit for Relay 22

## Decision

Publish the four libraries separately from the game workspace. They can be used across packs with compatible data formats and host contracts. Two use Minecraft and loader API conventions. No supported-pack list or compatibility percentage follows from these tests.

This branch starts at `e51be8e5` of the fork's `forge-1.20.1` line. The extraction came from development with a Horizon 26.4.1 host. No API or binary compatibility between the two engines is assumed. The engine entry points on this branch are unchanged.

## Findings

| Priority | Evidence | Consequence and integration requirement |
| --- | --- | --- |
| High | [Receipt order and connection state](wire/src/lib.rs) and [loss case](wire/tests/transport.rs) | Omitting the oldest receipt blocks subsequent confirmations for that peer. The 128-entry window fills. A host needs a deadline, explicit recovery and a state snapshot or a reliable retry protocol. Cancel a reservation only when a frame was never accepted for delivery. A second peer can still progress. |
| High | [Host interface](vm/src/lib.rs), [registration discovery](vm/src/tick21.rs) and [prelinked method hooks](vm/src/weave.rs) | The VM accepts selected calls with explicit host bindings. One registration heuristic looks for a static `create` on an owner ending in `Registrate`. Do not treat this heuristic as proof of the complete event lifecycle. Only exact prelinked hooks are supported. Arbitrary Mixin transformations, Java screens and host objects require more implementation. |
| High | [Typed records and writes](journal/src/lib.rs) | The format is Relay JSON version 1. Supported tag IDs are 1–6, 8, 9 and 10. Arrays with IDs 7, 11 or 12 and heterogeneous lists are rejected. The host owns atomic replacement, readback and recovery. No Minecraft region or native save files are handled. |
| Medium | [Record key checks](vm/src/records.rs) and [map lookup](vm/src/library.rs) | Generated equality is recognized only for the verified bootstrap and bytecode shape. Custom record equality fails closed. Nested comparison stops at depth 12. Lookup scans entries, so large maps need profiling before raising the execution limits. |
| Medium | [Archive discovery](archive/src/distribution.rs) and [nested packages](archive/src/nested.rs) | Discovery handles flat directories and one layer of numeric package directories. Class candidates are based on recognized API markers. Metadata discovery recognizes a limited set of literal declarations. Review rejected entries and unresolved libraries. Two-input recipe candidates still require a host to evaluate conditions and datapack order. |
| Medium | [Coordinate encoding](wire/src/position.rs) | Positions use signed 26/12/26-bit fields. Packing truncates high bits. Validate out-of-range positions before packing. |

### Resource limits

* The [VM defaults](vm/src/lib.rs) include 512 classes, 16 MiB of class data, a call depth of 24 and up to 131,072 fuel units per session. Registered sessions with enough fuel start with 4,096 object slots. The [saved-value allowance](vm/src/heap.rs) can grow this to 12,288. These limits can still reject valid programs.
* The journal permits up to 256 named records and 2 MiB of JSON. Many connections can live in one record. Connections and records are different units.
* The wire format caps each payload at 65,536 bytes and tracks at most 256 peers with outstanding frames. The host must authenticate connections and explicitly authorize routes. Framing alone provides neither function.

## Evidence and scope

The source review covered all four `src` trees, the public tests and the read-only example. A scan of 43 implementation files found no selected pack content IDs, launch-profile environment variables or user directory paths. Nine files still reference platform or library conventions such as Minecraft, NeoForge, Fabric or Registrate. Literal matching cannot detect all semantic dependencies.

| Package | Tests | Examples of coverage |
| --- | ---: | --- |
| relay-vm | 56 | Synthetic classes, equal keys on separate instances, unsupported equality, enum catalogue checks |
| relay-archive | 14 | Verified imports, duplicate and malformed inputs, overfull directory, conditional recipe query |
| relay-journal | 4 | 256 links in one record, preservation of a second owner, malformed tags, failed readback and retry |
| relay-wire | 7 | Frame layout, isolated peers, missing receipts, delivery failure, coordinate signs |
| **Total** | **81** | Run `cargo test --locked --workspace` from this directory. |

The archive scanner in this extraction reports directory limits explicitly instead of returning an incomplete enumeration. Empty recipe type queries return an error. The extracted journal validates batches before accepting changes and retains pending state on failed verification. These changes are local to the libraries until a game host adopts them.

Additional local verification compared decoded JSON from three saved snapshots of the same seeded 64-link network. The round trips preserved every value. Those private fixtures are excluded. This exercise cannot establish live multiplayer behavior, controller discovery, physics parity or compatibility with unrelated packs. No game binaries, third-party mod sources, worlds or user configurations are included in this directory.

## Before claiming broader compatibility

1. Build an adapter against a pinned host version. Fail startup with named missing capabilities when registrations, event handlers or serializers are absent.
2. Run two authenticated clients on different hosts. Inject a lost receipt and an interrupted send, then reconnect and compare both clients with server state.
3. Exercise an independent pack with different registries, controllers and saves. Compare resulting game state against known expected behavior after a cold restart. Keep supported, rejected and untested cases separate.
