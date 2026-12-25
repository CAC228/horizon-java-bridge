"""Exercise the Forge developer launcher's argument and isolation rules without running a game."""
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().parents[1] / "tools/java_bridge/forge1201/run.py"
spec = importlib.util.spec_from_file_location("forge1201_runner", SCRIPT)
runner = importlib.util.module_from_spec(spec)
with patch.object(sys, "path", sys.path.copy()), patch.dict(sys.modules):
    spec.loader.exec_module(runner)


class ForgeLaunch(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.instance = self.root / "source pack"
        self.resources = self.root / "prepared"
        self.resources.mkdir()
        (self.instance / "mods").mkdir(parents=True)
        (self.instance / "mods/example.jar").write_bytes(b"fixture")
        (self.instance / "mods/disabled.jar.off").touch()
        (self.instance / "saves").mkdir()
        (self.instance / "options.txt").write_text("unchanged", encoding="utf-8")
        self.install = self.root / "forge"
        (self.install / "libraries/net/minecraftforge/forge").mkdir(parents=True)
        self.args = [str(SCRIPT), "--play", "--mods", str(self.instance),
                     "--install", str(self.install), "--resources", str(self.resources)]
        self.manifest = self.resources / "horizon-resources.json"

    def test_bad_resources_fail_before_build_or_launch(self):
        with patch.object(sys, "argv", self.args), patch.object(subprocess, "run") as process:
            for content in [None, "bad json", '{"minecraft":"1.20.1"}']:
                if content:
                    self.manifest.write_text(content, encoding="utf-8")
                with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as ex:
                    runner.main()
                self.assertEqual(ex.exception.code, 2)
            process.assert_not_called()

    def test_isolated_launch_copies_only_jars_and_keeps_new_world(self):
        self.manifest.write_text('{"minecraft":"26.3"}', encoding="utf-8")
        game = self.root / "horizon-client.exe"
        event = {"reason": "compiler-artifact", "target": {"name": "horizon-client"},
                 "executable": str(game)}
        build = subprocess.CompletedProcess([], 0, stdout=json.dumps(event))
        launched = subprocess.CompletedProcess([], 0)
        with (patch.object(sys, "argv", self.args),
              patch.object(runner.prepare, "LOCAL", self.root / "runs"),
              patch.object(runner.prepare, "jdk_home", return_value=self.root / "java"),
              patch.object(runner.prepare, "up_to_date", return_value=True),
              patch.object(subprocess, "run", side_effect=[build, launched]) as process,
              contextlib.redirect_stdout(io.StringIO())):
            runner.main()
        compile_call, start = process.call_args_list
        self.assertIn("java-mods-prototypes", compile_call.args[0])
        self.assertEqual(start.args[0], [game, "--resources", self.resources, "--world", "Forge1201", "--creative"])
        work = start.kwargs["cwd"]
        self.assertIn(self.root / "runs", work.parents)
        self.assertIsNone(start.kwargs["timeout"])
        self.assertEqual([p.name for p in (work / "mods-java").iterdir()], ["example.jar"])
        self.assertEqual((work / "mods-java/example.jar").read_bytes(), b"fixture")
        self.assertFalse((work / "saves").exists())
        self.assertFalse((work / "options.txt").exists())
        self.assertEqual((self.instance / "options.txt").read_text(encoding="utf-8"), "unchanged")
        env = start.kwargs["env"]
        self.assertEqual(env["HORIZON_FORGE1201"], str(self.install))
        for key in ["HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"]:
            self.assertEqual(Path(env[key]).parent, work)
        self.assertFalse((work.parent.parent / "active-mcp").exists())

    def test_control_is_opt_in_and_points_at_the_new_window_only(self):
        self.manifest.write_text('{"minecraft":"26.3"}', encoding="utf-8")
        runs = self.root / "runs"
        with (patch.object(runner.prepare, "LOCAL", runs),
              patch.object(runner.prepare, "jdk_home", return_value=self.root / "java"),
              patch.object(runner.prepare, "up_to_date", return_value=True),
              patch.object(runner, "cargo_binary", return_value=self.root / "client"),
              patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0)) as launch,
              contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO())):
            for args in [["--mcp"], ["--play", "--offscreen"]]:
                with patch.object(sys, "argv", [str(SCRIPT), *args]), self.assertRaises(SystemExit):
                    runner.main()
            launch.assert_not_called()
            windows = []
            for flags in [[], ["--offscreen"]]:
                with patch.object(sys, "argv", self.args + ["--mcp", *flags]):
                    runner.main()
                args = launch.call_args.args[0]
                endpoint = args[args.index("--control-socket") + 1]
                self.assertEqual(endpoint, runs / (runs / "active-mcp").read_text() / "control.json")
                self.assertEqual(endpoint.parent, launch.call_args.kwargs["cwd"].parent)
                self.assertEqual("--offscreen" in args, bool(flags))
                windows.append(endpoint)
            self.assertNotEqual(*windows)


if __name__ == "__main__":
    unittest.main()
