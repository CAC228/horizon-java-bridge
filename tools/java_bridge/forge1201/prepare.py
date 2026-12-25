"""Build the three local-only Forge 1.20.1 jars with JDK 17. See docs/java-bridge-1201.md."""

import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[3]
JAVA = ROOT / "crates/horizon-jvm/java"
LOCAL = ROOT / ".local/forge1201"
FORGE = "1.20.1-47.4.32"
SHA256 = "bb9c8b89d6ec14ada5b9c7bd46c9465f6cda655e6dac5a9dd4ebf0d53d0c88c3"


def jdk_home(explicit=None):
    setting = explicit or os.environ.get("HORIZON_FORGE1201_JAVA_HOME") or os.environ.get("JAVA_HOME")
    if not setting and shutil.which("java"):
        settings = subprocess.run(["java", "-XshowSettings:properties", "-version"],
                                  stderr=subprocess.PIPE, text=True, errors="replace", check=True)
        setting = next((line.split("=", 1)[1].strip() for line in settings.stderr.splitlines()
                        if line.strip().startswith("java.home =")), None)
    home = Path(setting).resolve() if setting else None
    javac = "javac.exe" if os.name == "nt" else "javac"
    if (not home or not (home / "release").is_file() or not (home / "bin" / javac).is_file()
            or 'JAVA_VERSION="17.' not in (home / "release").read_text(encoding="utf-8")):
        raise SystemExit("Set --java-home or HORIZON_FORGE1201_JAVA_HOME to a JDK 17 directory")
    return home


def install_forge(home, install):
    # Use an empty, dedicated installation. This never runs the generated server script.
    if install.exists() and any(install.iterdir()):
        raise SystemExit(f"{install} is not empty. Use an empty folder or omit --download.")
    install.mkdir(parents=True, exist_ok=True)
    installer = install / "forge-installer.jar"
    url = f"https://maven.minecraftforge.net/net/minecraftforge/forge/{FORGE}/forge-{FORGE}-installer.jar"
    with urllib.request.urlopen(url, timeout=90) as response, installer.open("xb") as target:
        shutil.copyfileobj(response, target)
    if hashlib.sha256(installer.read_bytes()).hexdigest() != SHA256:
        raise SystemExit("Unexpected Forge installer checksum")
    subprocess.run([home / "bin/java", "-Djava.awt.headless=true", "-jar", installer, "--installServer"],
                   cwd=install, check=True)


def up_to_date(install):
    jars = [install / "horizon" / f"forge1201-{kind}.jar" for kind in ("boot", "platform", "fixture")]
    if not all(jar.is_file() for jar in jars):
        return False
    inputs = [Path(__file__), *(JAVA / "forge1201").rglob("*")]
    inputs.extend(JAVA / "dev/horizonlab/bridge" / (name + ".java") for name in ("Boot", "Natives", "Gpu"))
    stamp = install / "horizon" / "built.stamp"
    return stamp.is_file() and max(src.stat().st_mtime_ns for src in inputs) < stamp.stat().st_mtime_ns


def payload(jar):
    with zipfile.ZipFile(jar) as archive:
        return {name: archive.read(name) for name in archive.namelist()}


def build(home, install):
    libraries = install / "libraries"
    forge = libraries / "net/minecraftforge/forge"
    versions = sorted(forge.glob("1.20.1-47.*/forge-1.20.1-47.*-server.jar"))
    if len(versions) != 1:
        raise SystemExit(f"Expected one Forge 47.x server install in {install}. See --download.")
    # The installer's patched classes must precede the intermediate, unpatched SRG jar.
    cp = [versions[0]] + sorted(p for p in libraries.rglob("*.jar")
                               if p != versions[0] and not p.name.startswith("installertools"))
    output = install / "horizon"
    output.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output) as temp:
        for kind in ("boot", "platform", "fixture"):
            src = JAVA / "forge1201" / kind
            sources = sorted(src.rglob("*.java"))
            classes = Path(temp) / kind
            classes.mkdir()
            args = ["-proc:none", "--release", "17", "-encoding", "UTF-8", "-d", classes]
            if kind == "boot":
                sources += [JAVA / "dev/horizonlab/bridge" / (name + ".java")
                            for name in ("Boot", "Natives", "Gpu")]
            else:
                args += ["-cp", os.pathsep.join(map(str, cp))]
            argfile = Path(temp) / "javac.args"
            argfile.write_text("\n".join('"' + str(a).replace("\\", "/") + '"' for a in args + sources),
                               encoding="utf-8")
            subprocess.run([home / "bin/javac", "-J-Dfile.encoding=UTF-8", "@" + str(argfile)], check=True)
            out = output / f"forge1201-{kind}.jar"
            with zipfile.ZipFile(Path(temp) / out.name, "w", zipfile.ZIP_DEFLATED) as jar:
                if kind == "platform":
                    jar.writestr("META-INF/MANIFEST.MF",
                                 "Manifest-Version: 1.0\r\nMixinConfigs: horizon_1201.mixins.json\r\n\r\n")
                for base in (classes, src):
                    for path in sorted(base.rglob("*")):
                        if path.is_file() and path.suffix != ".java":
                            jar.write(path, path.relative_to(base).as_posix())
        # A failed compile must not truncate jars a running JVM may still be using.
        for out in sorted(Path(temp).glob("forge1201-*.jar")):
            target = output / out.name
            # Windows locks the boot jar while a previous game is running.
            if target.is_file() and zipfile.is_zipfile(target) and payload(out) == payload(target):
                continue
            out.replace(target)
            print("Built", target)
        (output / "built.stamp").touch()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--install", type=Path, default=LOCAL / "install")
    parser.add_argument("--java-home", type=Path)
    parser.add_argument("--download", action="store_true", help=f"install Forge {FORGE} first")
    opts = parser.parse_args()
    jdk = jdk_home(opts.java_home)
    target = opts.install.resolve()
    if opts.download:
        install_forge(jdk, target)
    build(jdk, target)
