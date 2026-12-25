# Forge 1.20.1 developer prototype

The Rust process starts a Java 17 VM and runs Forge's dedicated-side mod loading stages.
Horizon can read static block and item declarations, assets and a subset of crafting recipes.
It can also run a water-powered Create belt and mechanical press in a resident Horizon world.
This is an experimental import path. **Keep existing worlds and player profiles out of it.**

## Containers and cooking

Iron Chests and the Farmer's Delight pot use Horizon's own inventory synchronization
and save data. Copper has 45 slots, iron 54, gold 81 and diamond, crystal and obsidian
108 each. The two large grids use custom Horizon menus. Dirt retains its previous
nine-slot layout. Animated lids and trapped-chest signals are
not implemented. The generic pot menu is a 3×3 grid. Put the ingredients in the upper
six slots, a serving container in the bottom middle if required, and collect the dish
from the bottom right. Each ingredient uses a distinct slot. Heat comes from a lit
stove, lit campfire, fire, lava or magma block below the pot. Recipe matching uses
resolved Forge tags and the recipe's cooking time. Experience awards, arbitrary
custom ingredients and the original mod screens are unsupported.

## Run from the checkout

Use a JDK 17, Python 3 and Cargo. The runner defaults to Rust 1.95.0 with rustup.
For Java it checks `--java-home`, `HORIZON_FORGE1201_JAVA_HOME`, `JAVA_HOME` and then the Java
on PATH. Both scripts accept `--install PATH` for a dedicated Forge installation.

```powershell
# Once per clean checkout, with a network connection
python -I tools/java_bridge/forge1201/prepare.py --download

# The self-contained Forge test mod
python -I tools/java_bridge/forge1201/run.py
python -I tools/java_bridge/forge1201/run.py --client-test

# Replace the example path with the folder of trusted jars or an instance containing mods/
python -I tools/java_bridge/forge1201/run.py --mods 'D:\MyPack\mods'
python -I tools/java_bridge/forge1201/run.py --client-test --mods 'D:\MyPack\mods'
```

The installer comes from [Forge's Maven](https://maven.minecraftforge.net/net/minecraftforge/forge/1.20.1-47.4.32/).
The script verifies the installer SHA-256 before running `--installServer` in an empty directory.
It does not run the generated server scripts or accept a EULA. Tested with
[Forge 47.4.32](https://files.minecraftforge.net/net/minecraftforge/forge/index_1.20.1.html).
The mod loader, boot jar and fixture use the installer's patched SRG classes. To force a Java
rebuild, run `prepare.py` without `--download`.

**Use only trusted mods.** Jars execute with your account's permissions. A separate working
directory isolates ordinary game files but provides no sandbox. The runner copies top-level
`.jar` files and leaves the input directory alone. Supply dependencies alongside the mods.
It does not import configs, saves, scripts, client options or external data packs.
Client-only mods can fail on the dedicated side. FML handles version checks and dependencies.

The installer, reports and generated jars stay in the ignored `.local/forge1201/` folder.
Each run prints the log path. By default a test keeps the log and reports and discards the
temporary game, copied jars and converted content. Use `--keep` to inspect those as well.
After a failed launch, check `output.log` for FML diagnostics.

## Start an isolated developer world

The optional `--play` mode needs the host's prepared 26.3 files, including
`horizon-resources.json`. The Forge 1.20.1 server installation only provides the Java
side. When the host's files are in `.local/horizon-client/26.3`, omit `--resources`.

```powershell
python -I tools/java_bridge/forge1201/run.py --play --mods 'D:\MyPack\mods' --resources 'D:\Horizon\26.3'
```

This builds the developer client, stages the selected jars and requests a new creative
world named `Forge1201`. Every invocation keeps its own game directory under
`.local/forge1201/run-*/`. The script prints the directory and log paths. No existing
save is opened. Without `--mods`, this uses the same local `createmods` folder as
`--kinetics`. Resource validation and staging are tested independently of the window.
The headless tests below can run without the host's prepared files.

### Local MCP control

Ordinary `--play` launches leave agent control off. To opt in for a test window, build the
controller and launch with `--mcp`. Add `--offscreen` for a background rendering test.

```powershell
cargo +1.95.0 build --locked -p horizon-client-lib --bin horizon-ctl --no-default-features
python -I tools/java_bridge/forge1201/run.py --play --mcp
```

Use the printed run directory's `control.json` with `horizon-ctl --socket <path> state`.
Each opted-in game keeps its own private endpoint. Keep this file local.

### Mixed-loader packs

The loader checks the supplied jars before starting the VM. A Fabric-only mod is
accepted in a Forge pack if the pack supplies the Sinytra Connector locator and
its Forge service declaration. Connector owns compatibility, and Java client-only
screens or renderers are unsupported by the dedicated-side bootstrap. Start with
a separate copy of the pack. Check the first Forge exception for conflicting
versions or a client-only dependency. The runner never deletes or excludes a jar
from the supplied selection. A successful registry export does not imply a
successful content conversion, world load or mod-specific event handling.

When two jars declare the same mod ID, the importer follows the version
chosen by FML. An ambiguous match stops conversion. Forge can add custom
item rarities. These use the template’s rarity in Horizon and are reported
as differences during conversion. If the combined content overlay fails,
the Forge client stops before opening the world. The developer override
`HORIZON_JAVA_OPTIONAL=1` allows fallback and can cause loss of modded
content if used with a save. Leave it unset when playing.

### Large state registries

The host world supports up to 1,048,576 combined block states. For a **new**
test instance, set `HORIZON_FORGE1201_STATE_BUDGET=154000` to limit the number
of Forge states exported. The budget counts Forge's vanilla reference blocks
as well. The final host total can differ because the vanilla versions differ.
With the option unset the exporter emits every state.

The exporter keeps all block IDs. It reduces blocks in descending order of
potential savings with ties broken by ID. A reduced block retains its default
and its facing, axis and rotation variants. Other properties stay at default
values. Minecraft, Create, Farmer's Delight and Iron Chests are always exported
in full. The log shows the original and reduced counts. A budget too small to
preserve those guarantees is an error. Use the same budget, jars and bridge
version whenever reopening a test save. Reducing the export can affect models,
placement, waterlogging and interactions. Never apply it to an existing save.

For repeated runs in the same game directory, `HORIZON_FORGE1201_CACHE=1`
allows reuse of a completed conversion from a sibling session. Forge still
starts and exports fresh registry facts every time. The key covers the
importer format, loaded mod IDs and versions, jar names and bytes, the host
block and item tables and the new export. Keep the whole `.horizon-cache`
directory together. If its files have been manually edited, disable reuse.

On Windows the content root may hard-link files in the local conversion
cache. It does not link to the original mod library. Only `data/<namespace>/tags/`
is a Minecraft tag directory. A nested `custom/tags/` remains mod-specific data.

Kelp variants that inherit the built-in growing-plant rule can use a namespaced
head and body, for example `garden:dulse_kelp` and `garden:dulse_kelp_plant`.
Both must exist and have that rule. Each pair keeps its own support checks.
This handles initial block survival, without simulating Java plant growth.

## What the tests establish

- The default probe compares Forge's live block and item IDs against the declarations read
  by `horizon_mods::Package` and `Content`. It includes the items of blocks. A difference makes
  the probe fail. `registries.json` is written before conversion and `report.json` includes the
  comparison, recipe counts, `skipped_recipes` paths and per-mod `differences` describing
  properties the block and item templates cannot reproduce. Entity and fluid IDs are inventory only.
- The independent `forgehello` fixture uses deferred registration and enqueues work in common
  setup. Its lamp has light 12, hardness 2.5 and explosion resistance 4. The gear stacks to 16.
- `--client-test` runs an isolated Rust test in `horizon-client`. It uses the client's actual
  Java content path and crafting code without a renderer or a world. Four iron ingots matched
  through `forge:ingots/iron` make the gear. Adding redstone makes the lamp. The gear alone
  cannot produce the lamp.
- With `--client-test --mods`, the test parses the converted crafting files under each mod ID
  and tries one 3×3 grid per recipe. `crafting.json` lists the matched IDs. An empty list
  means no recipes were tested. This test uses a minimal item table. It cannot verify
  progression, inventory remainders, competing recipes or whether ingredients are obtainable.

For a reproducible set of external test inputs, use
[Create 6.0.8](https://modrinth.com/mod/create/version/mc1.20.1-6.0.8),
[Farmer's Delight 1.3.4](https://modrinth.com/mod/farmers-delight/version/SiIpcZzM)
and [Iron Chests 14.4.4](https://modrinth.com/version/YjbOtYwN) for Forge 1.20.1.
The porter's static inventory can flag Flywheel and Ponder as absent from the top-level
folder. Forge loads both from inside Create. Check the live `mods` field in the report.
No third-party jars, Minecraft data or generated mod assets belong in Git.

## Create transmission and pressing

With the Forge build of Create 6.0.8 installed in a test folder, run

```powershell
python -I tools/java_bridge/forge1201/run.py --kinetics --mods 'D:\MyPack\mods'
# With the prepared host files, also validate the full block registry and shape references
python -I tools/java_bridge/forge1201/run.py --kinetics --resources .local/horizon-client/26.3
```

Omitting `--mods` in this mode selects `.local/forge1201/createmods/`. The command runs a
single client test in a fresh process. It loads the mods and content, then builds a minimal
block registry from the actual converted Horizon block declarations. When `--resources` is given,
it builds the full game overlay instead and checks each imported block in the resulting registry.
The test edits two real Horizon chunks,
advances the same simulation used at the level tick and reads the signed RPM back from each
Java block entity. See `kinetics.json` for the positions, orientation, RPM, shaft angle in
degrees and conflict flag in each scenario. The test requires no renderer or existing save.

The basic drive has a south-facing creative motor at (-1, 64, 5), followed by a Z shaft at
(-1, 64, 6), small Z cogs at (-1, 64, 7) and (0, 64, 7), and a large Z cog at (1, 65, 7).
The small cogs straddle the chunk boundary. In a developer game the empty main hand can
inspect a supported part with a right-click. The action bar shows signed RPM. The default
placement axis follows the clicked face. A cog next to another cog inherits its axis and a
motor placed against a relay faces into it. Sneak to force the clicked face instead.

The server keeps each dimension separate. Changed chunk revisions trigger a palette check.
Changes to the supported layout or wheel torque rebuild the network. The Java adapter instantiates
Create's registered block entities and asks its version-specific `RotationPropagator` for
contact ratios and its creative motors for generated speed. Rust solves the network, writes
the speeds to those entities and integrates the angles at 20 ticks per second. A disconnected
part stops. Inconsistent speed constraints stall their component. This conflict rule is a
prototype safeguard. It does not reproduce Create's stress, breakage or load handling.

### Water-powered line

The second half of the same test uses a small water wheel, a shaft, five small cogwheels,
a straight belt and a mechanical press. The belt crosses from chunk (0, 0) to (1, 0).
The table gives the coordinates used by the test. The route and the direction matter.

| Part | Block positions (x, y, z) | Setting |
|---|---|---|
| Water wheel | (14, 64, 3) | Facing south |
| Water | (15, 64, 3) | Falling |
| Input shaft | (14, 64, 4) | Z axis |
| Cogwheels | (14, 64, 5), (14, 65, 5), (15, 65, 5), (16, 65, 5), (16, 66, 5) | Z axes |
| Belt | (14, 64, 6) through (18, 64, 6) | East, horizontal |
| Mechanical press | (16, 66, 6) | Facing north, air directly below |

In a hosted developer world, place two dry parallel horizontal shafts at the belt endpoints.
Right-click both with a belt connector in the main hand. Endpoints must share a height
and lie at most 20 blocks apart along the axis perpendicular to the shafts. The path must
be loaded and clear except for optional parallel shafts that become pulleys. The server
checks the world border and spawn protection at each block. Drop an item onto the belt or right-click
with a plain pressing ingredient to feed one. Inspect speeds with an empty main hand.

- Horizon samples water currents at four points around each wheel. It uses a radius of one
  for small wheels and two for large wheels. Opposing currents cancel. Create computes the
  generated speed from the signed score. The large wheel uses its central block only.
- Complete horizontal runs transfer rotation through end shafts and intermediate pulleys.
  Create supplies signed belt motion, press cycle length and processing speed. Horizon
  moves dropped item entities and holds one stack at a time under a press. The cycle pauses
  when power is lost. Removing the item cancels its job. A missing belt segment stops the run.
- The bridge reads static mod recipes through Forge's registered `create:pressing` serializer
  and expands item tags during content import. Only unambiguous single-input, one-for-one
  outputs are eligible. Inputs can be item IDs, tags or alternatives. Only `forge:mod_loaded`
  conditions are supported. Stacks with damage or extra components pass through untouched.
  The whole stack changes at the end of one cycle if it fits the output stack limit.
  This separate table appears in `kinetics.json` under `line.recipes`. Pressing files
  remain excluded from counts for ordinary crafting.

The test uses the real Horizon chunk map, block states, fluid queries, dropped-item data
and drive and transport code. It sets water levels and grounded item positions explicitly.
It does not run a renderer, player inputs, full item physics, fluid spreading or a save reload.
Inclined belts, stress, configurable motor speeds, waterlogged behavior,
saved work in progress, Create's UI and other machine types remain outside this prototype.

## Implementation and limits

- `horizon-jvm/src/forge1201.rs` translates the installer's server arguments to JNI options.
  The JVM uses the real module path and ModLauncher class loader. One process can run one VM.
  A mixin at the head of the dedicated entry point runs bootstrap and FML, then hands the
  transformed game class loader back to Rust before a server or a world starts.
- `horizon-jvm/java/forge1201/platform` exports properties, static shapes sampled in an empty
  level and item tags read from vanilla and mod jars by Minecraft's tag loader. Dynamic
  shapes, data reload listeners and optional packs may produce different results in a world.
- `horizon-port-pack/src/carry/forge1201.rs` converts ordinary shaped and shapeless recipes.
  It freezes tag membership at import. Unsupported recipes, conditional data, custom
  ingredient serializers and NBT results are set aside. A modern file wins over its legacy
  counterpart. The rest of the content conversion shares the existing porter.
- `horizon-port-pack/src/carry/forge1201/models.rs` prepares the uncased horizontal
  belt, press and closed chest models in the local carry directory. With
  `HORIZON_FORGE1201_ANIMATE=1` (enabled by `--play`), the integrated
  client draws shafts, cogwheels, pulleys, simplified water wheels and the press
  head from the server's speed, angle and job progress. The two belt surfaces
  scroll in opposite directions using signed transport speed. Remote clients and
  arbitrary Forge renderers are unsupported.
- The 26.3 client remains the host. It still needs its own prepared resources for a normal
  launch. With `java-mods-prototypes`, set `HORIZON_JAVA_MODS=1`,
  `HORIZON_FORGE1201` to the absolute install directory and `HORIZON_FORGE1201_JAVA_HOME`
  to the JDK 17 directory. Put only trusted test jars in the scratch player's `mods-java/`.
  Each such client launch uses a new `.horizon-cache/forge1201-*/` directory. Release builds
  ignore this switch. Fabric and Forge cannot share the same JVM session.
- There is no general Forge world mirror, tick forwarding, arbitrary machine support, screen, entity
  synchronization, networking, world generation or save compatibility yet. Successful
  registration and crafting tests alone cannot establish that a modpack is playable.
