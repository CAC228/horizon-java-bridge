# Relay 22 components

This directory contains a standalone Rust workspace for projects that need to inspect local mod packages, run selected class methods, exchange events or preserve mod data. The four crates are independent of any particular modpack. Only `relay-archive` depends on another member, `relay-vm`.

The fork's game workspace stays at its original revision. The code here was extracted from work on a newer host. Nothing in the game starts these crates automatically. Installing this branch alone will **not** make a Forge or NeoForge pack playable.

## Build and test

Use a Rust toolchain with the 2024 edition. From the repository root run

```sh
cd tools/relay
cargo test --locked --workspace
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
```

Add `--offline` to Cargo's test command if the dependencies are cached. Tests use synthetic inputs built in Rust and require no JVM, game installation, world, mods or network services. The archive tests create temporary directories under `archive/temp/tests`.

| Component | What the caller provides | Example |
| --- | --- | --- |
| [relay-vm](vm/src/lib.rs) | Selected class bytes, explicit host bindings and a per-session execution budget | [Construct and execute synthetic classes](vm/tests/assembly.rs) |
| [relay-archive](archive/src/lib.rs) | Approved local packages, catalog and selection policy | [Index, pin, verify and replace packages](archive/tests/archive.rs) |
| [relay-wire](wire/src/lib.rs) | A reliable ordered connection, peer identity, approved routes and a delivery callback | [Two recipients, failed delivery and recovery](wire/tests/transport.rs) |
| [relay-journal](journal/src/lib.rs) | Typed version 1 records and a host callback that writes atomically and reads back | [Save a populated network and preserve a second owner](journal/tests/roundtrip.rs) |

The archive CLI prints its commands when invoked without arguments.

```sh
cargo run --locked -p relay-archive
```

To validate an existing Relay journal, pass its path to the read-only example. It writes the re-serialized JSON to standard output. Keep that output private and never redirect it onto the input file.

```sh
cargo run --quiet --locked -p relay-journal --example check -- path/to/saved.json
```

## Embedding

Treat the manifest as local configuration. Check archive rejection and unresolved-library counts before enabling a package. Supply a host that recognizes exact method signatures. Commit proposed effects only after the entire call succeeds. Maintain separate network state per connection and drop stale state when a player leaves. Restore journal data only through the serializer selected by the host.

See the [portability audit](AUDIT.md) before integrating the crates. The tests cover the published APIs. Game hooks, renderer, physics, content definitions, assets, launch profiles and saved worlds are outside this workspace.

Released under the repository's [MIT license](../../LICENSE).
