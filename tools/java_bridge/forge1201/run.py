"""Run trusted Forge 1.20.1 jars in a fresh Horizon process. See docs/java-bridge-1201.md."""

import argparse
from contextlib import nullcontext
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

# Also work with python -I, which excludes the script directory.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import prepare


def cargo_binary(env, client, play=False):
    if play:
        args = ["build", "-p", "horizon-client", "--bin", "horizon-client", "--no-default-features",
                "--features", "java-mods-prototypes", "--features", "audio"]
        target = "horizon-client"
    elif client:
        args = ["test", "-p", "horizon-client", "--lib", "--no-run", "--no-default-features",
                "--features", "java-mods-prototypes"]
        target = "horizon_client"
    else:
        args = ["build", "-p", "horizon-jvm", "--features", "prototypes", "--example", "forge1201_probe"]
        target = "forge1201_probe"
    result = subprocess.run(["cargo", *args, "--locked", "--message-format=json-render-diagnostics"],
                            cwd=prepare.ROOT, env=env, stdout=subprocess.PIPE, check=True)
    for line in result.stdout.splitlines():
        event = json.loads(line)
        if (event["reason"] == "compiler-artifact" and event["target"]["name"] == target
                and event["executable"]):
            return Path(event["executable"])
    raise SystemExit(f"Cargo did not return an executable for {target}")


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def verify_fixture(work, report):
    require(report["blocks"] == ["forgehello:lamp"], "Forge block registration failed")
    require(report["items"] == ["forgehello:gear", "forgehello:lamp"], "Forge item registration failed")
    data = work / "content/work/mods/forgehello/carry/data/forgehello"
    props = read(data / "horizon/block/lamp.json")["properties"]
    require((props["hardness"], props["explosion_resistance"], props["light"]) == (2.5, 4, 12),
            "Wrong lamp properties")
    require(read(data / "horizon/item/gear.json")["max_stack_size"] == 16, "Wrong stack size")
    require(read(data / "recipe/gear.json")["key"]["I"] == "minecraft:iron_ingot", "Unresolved iron tag")
    recipe = read(data / "recipe/lamp.json")
    require(recipe["ingredients"] == ["forgehello:gear", "minecraft:redstone"]
            and recipe["result"] == {"id": "forgehello:lamp", "count": 1}, "Wrong lamp recipe")


def publish_control(out):
    # One local directory name, never the game's private control token. Each
    # window owns its endpoint, so closing an old game cannot unlink a new one.
    pointer = out / "active-mcp.tmp"
    pointer.write_text(out.name, encoding="utf-8")
    pointer.replace(out.parent / "active-mcp")


def run(opts, work, out, env, binary, install, mods):
    for name in ("HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"):
        (work / name).mkdir()
        env[name] = str(work / name)
    if opts.client_test or opts.play:
        env.update(HORIZON_JAVA_MODS="1", HORIZON_FORGE1201=str(install))
        target = work / "mods-java"
        target.mkdir()
        if mods:
            for jar in mods.glob("*.jar"):
                if jar.is_file():
                    shutil.copyfile(jar, target / jar.name)
        else:
            shutil.copyfile(install / "horizon/forge1201-fixture.jar", target / "forge1201-fixture.jar")
    if opts.play:
        # Never pass the source instance as a player or game directory. A
        # developer may want to inspect the new world even if a mod crashes.
        env["HORIZON_FORGE1201_ANIMATE"] = "1"
        args = [binary, "--resources", opts.resources, "--world", "Forge1201", "--creative"]
        if opts.mcp:
            args.extend(["--control-socket", out / "control.json"])
            if opts.offscreen:
                args.extend(["--offscreen", "--no-pause"])
            publish_control(out)
        print("Isolated game directory:", work, flush=True)
    elif opts.client_test:
        if opts.kinetics:
            test = "game::java_server::kinetics::tests::forge1201_gears"
        else:
            name = "forge1201_pack_crafting" if mods else "forge1201_crafts_lamp"
            test = "game::java_mods::bridge::" + name
        args = [binary, "--ignored", "--nocapture", "--exact", test]
    else:
        args = [binary, install] + ([mods] if mods else [])
    log = out / "output.log"
    print("Log:", log, flush=True)
    try:
        with log.open("wb") as stream:
            result = subprocess.run(args, cwd=work, env=env, stdout=stream, stderr=subprocess.STDOUT,
                                    timeout=None if opts.play else 360)
    except subprocess.TimeoutExpired:
        raise SystemExit(f"Forge timed out. See {log}") from None
    finally:
        for name in ("registries.json", "report.json", "crafting.json", "kinetics.json"):
            if (work / name).is_file():
                shutil.copyfile(work / name, out / name)
    if opts.play:
        if result.returncode:
            raise SystemExit(f"Horizon exited with code {result.returncode}. See {log}")
        return
    output = log.read_text(encoding="utf-8", errors="replace")
    if result.returncode:
        print("\n".join(output.splitlines()[-24:]), file=sys.stderr)
        raise SystemExit(f"Forge run failed ({result.returncode}). See {log}")
    if not mods:
        require("[forgehello] common setup: forgehello:lamp" in output, "FML common setup did not run")
    if opts.client_test:
        require("test result: ok. 1 passed" in output, "Client test did not run")
        if opts.kinetics:
            report = read(out / "kinetics.json")
            line = report["line"]
            result = line["processed"]
            print(f'Create passed {len(report["scenarios"])} drive scenarios. Report: {out / "kinetics.json"}')
            print(f'Press: {result["count"]} x {result["from"]} -> {result["count"]} x {result["to"]} '
                  f'in {line["duration_ticks"]} powered ticks. {len(line["recipes"])} supported inputs.')
        elif mods:
            report = read(out / "crafting.json")
            print(f'Client matched {report["matched"]} crafting recipes. Report: {out / "crafting.json"}')
        else:
            print("Client crafting passed: iron ingots -> gear, gear + redstone -> lamp")
        return
    require(not any((work / "game" / path).exists() for path in ("world", "eula.txt", "server.properties")),
            "Unexpected dedicated server startup")
    report = read(out / "report.json")
    if not mods:
        verify_fixture(work, report)
    print("Report:", out / "report.json")
    print("Loaded:", ", ".join(f"{k} {v}" for k, v in report["mods"].items()))
    complete = True
    for name in ("blocks", "items"):
        counts = report["horizon"][name]
        print(f'{name}: {counts["read"]}/{counts["registered"]} matching IDs')
        if counts["extra"] or counts["missing"]:
            complete = False
    for name, counts in report["horizon"].get("recipes", {}).items():
        differences = len(report["differences"][name])
        print(f'{name}: {counts["converted"]} recipes converted, {counts["outside"]} set aside, '
              f'{differences} declarations with differences')
    require(complete, "Registry mismatch. See missing and extra IDs in report.json")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--install", type=Path, default=prepare.LOCAL / "install")
    parser.add_argument("--java-home", type=Path)
    parser.add_argument("--keep", action="store_true", help="keep generated files, including copies of jars")
    parser.add_argument("--mods", type=Path, help="trusted Forge jar directory or instance with mods/")
    parser.add_argument("--resources", type=Path, help="prepared Horizon 26.3 resources for --play or --kinetics")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--client-test", action="store_true", help="test the client crafting engine")
    mode.add_argument("--kinetics", action="store_true",
                      help="test Create gears, water wheels, belts and pressing in a resident Horizon world")
    mode.add_argument("--play", action="store_true",
                      help="start a fresh creative world with trusted Forge jars and keep it for inspection")
    parser.add_argument("--mcp", action="store_true",
                        help="allow local engine control of this --play session via horizon-ctl")
    parser.add_argument("--offscreen", action="store_true",
                        help="render without showing a window (requires --play --mcp)")
    opts = parser.parse_args()
    if opts.mcp and not opts.play:
        parser.error("--mcp requires --play")
    if opts.offscreen and not opts.mcp:
        parser.error("--offscreen requires --play --mcp")
    if opts.resources and not (opts.play or opts.kinetics):
        parser.error("--resources requires --play or --kinetics")
    if opts.play or opts.resources:
        opts.resources = (opts.resources or prepare.ROOT / ".local/horizon-client/26.3").resolve()
        manifest = opts.resources / "horizon-resources.json"
        if not manifest.is_file():
            parser.error(f"Missing {manifest}. Supply --resources with prepared Minecraft 26.3 files.")
        try:
            metadata = read(manifest)
        except (OSError, ValueError) as error:
            parser.error(f"Cannot read {manifest}: {error}")
        if not isinstance(metadata, dict) or metadata.get("minecraft") != "26.3":
            parser.error(f"Expected prepared Minecraft 26.3 resources at {manifest}")
        if opts.play:
            opts.keep = True
    if opts.kinetics:
        opts.client_test = True
    if opts.kinetics or opts.play:
        opts.mods = opts.mods or prepare.LOCAL / "createmods"
    mods = opts.mods.resolve() if opts.mods else None
    if mods:
        if (mods / "mods").is_dir():
            mods = mods / "mods"
        if not mods.is_dir() or not any(p.is_file() for p in mods.glob("*.jar")):
            parser.error(f"No .jar files found in {mods}")
    home = prepare.jdk_home(opts.java_home)
    install = opts.install.resolve()
    if not (install / "libraries/net/minecraftforge/forge").is_dir():
        parser.error(f"No Forge install at {install}. Run prepare.py --download first.")
    if not prepare.up_to_date(install):
        prepare.build(home, install)
    env = os.environ.copy()
    env.pop("HORIZON_FORGE1201_TEST_RESOURCES", None)
    if opts.kinetics and opts.resources:
        env["HORIZON_FORGE1201_TEST_RESOURCES"] = str(opts.resources)
    env.update(JAVA_HOME=str(home), HORIZON_FORGE1201_JAVA_HOME=str(home), HORIZON_NO_AUDIO="1",
               HORIZON_ROOT=str(prepare.ROOT), HORIZON_LAUNCHER_NO_SELF_UPDATE="1",
               HORIZON_BRIDGE_PLATFORM="source")
    env.setdefault("RUSTUP_TOOLCHAIN", "1.95.0")
    env.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    env.setdefault("CARGO_PROFILE_TEST_DEBUG", "0")
    env.setdefault("CARGO_BUILD_JOBS", "6")
    env.setdefault("CARGO_INCREMENTAL", "0")
    binary = cargo_binary(env, opts.client_test, opts.play)
    prepare.LOCAL.mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix="run-", dir=prepare.LOCAL))
    scratch = (nullcontext(tempfile.mkdtemp(dir=out)) if opts.keep
               else tempfile.TemporaryDirectory(dir=out))
    with scratch as work:
        run(opts, Path(work), out, env, binary, install, mods)


if __name__ == "__main__":
    main()
