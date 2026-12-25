"""Exercise the state projection policy without the VM or game libraries."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


PLATFORM = (Path(__file__).resolve().parents[1] /
            "crates/horizon-jvm/java/forge1201/platform/dev/horizonlab/forge1201")


class ForgeStateBudget(unittest.TestCase):
    def test_limit_has_stable_ties_and_preserves_orientations(self):
        env = os.environ.copy()
        if "JAVA_HOME" in env:
            env["PATH"] = str(Path(env["JAVA_HOME"]) / "bin") + os.pathsep + env["PATH"]
        if not shutil.which("javac", path=env["PATH"]):
            self.skipTest("JDK 17 or newer required")
        with tempfile.TemporaryDirectory() as work:
            probe = Path(work) / "BudgetProbe.java"
            probe.write_text("""
package dev.horizonlab.forge1201;
import java.util.Set;

public class BudgetProbe {
    public static void main(String[] args) {
        StateBudget b = new StateBudget();
        b.add("minecraft:stairs", 80, 80);
        b.add("example:plain", 1, 1);
        b.add("example:b", 64, 4);
        b.add("example:a", 64, 4);
        b.add("example:post", 100, 3);
        if (!b.select(0).isEmpty() || !b.select(309).isEmpty()) throw new AssertionError();
        if (!b.select(212).equals(Set.of("example:post"))) throw new AssertionError();
        if (!b.select(211).equals(Set.of("example:post", "example:a"))) throw new AssertionError();
        if (!b.select(92).equals(Set.of("example:post", "example:a", "example:b"))) {
            throw new AssertionError();
        }
        try {
            b.select(91);
            throw new AssertionError("exceeded requested limit");
        } catch (IllegalArgumentException expected) {}
    }
}
""", encoding="utf-8")
            subprocess.run(["javac", "--release", "17", "-d", work,
                            str(PLATFORM / "StateBudget.java"), str(probe)],
                           check=True, env=env)
            subprocess.run(["java", "-cp", work, "dev.horizonlab.forge1201.BudgetProbe"],
                           check=True, env=env)


if __name__ == "__main__":
    unittest.main()
