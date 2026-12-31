from __future__ import annotations

import os
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest


REPO_ROOT = Path(__file__).resolve().parents[2]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from setup.desktop.setup_dev import (
    DesktopDevSetupScript,
    rerun_as_invoking_user_if_needed,
    setup,
)


def _create_script() -> DesktopDevSetupScript:
    return DesktopDevSetupScript()


@pytest.mark.skipif(os.name == "nt", reason="POSIX sudo behavior")
def test_sudo_setup_restarts_as_invoking_user(monkeypatch, tmp_path):
    run_calls = []

    monkeypatch.setattr("setup.desktop.setup_dev.project_root", tmp_path)
    monkeypatch.setattr("setup.desktop.setup_dev.os.geteuid", lambda: 0)
    monkeypatch.setenv("SUDO_USER", "developer")

    def fake_run(command, **kwargs):
        run_calls.append((command, kwargs))
        return SimpleNamespace(returncode=7)

    monkeypatch.setattr("setup.desktop.setup_dev.subprocess.run", fake_run)

    assert rerun_as_invoking_user_if_needed() == 7
    assert run_calls[0][0][:6] == [
        "sudo",
        "-u",
        "developer",
        "-H",
        "--",
        sys.executable,
    ]
    assert run_calls[0][1]["cwd"] == tmp_path


def test_non_root_setup_does_not_restart(monkeypatch):
    monkeypatch.setattr("setup.desktop.setup_dev.os.geteuid", lambda: 1001)
    monkeypatch.setattr(
        "setup.desktop.setup_dev.subprocess.run",
        lambda *_args, **_kwargs: (_ for _ in ()).throw(AssertionError("must not run")),
    )

    assert rerun_as_invoking_user_if_needed() is None


def test_studio_setup_only_needs_the_desktop_tree(tmp_path):
    script = _create_script()
    script.project_root = tmp_path
    (tmp_path / "src").mkdir()
    (tmp_path / "src-tauri").mkdir()
    (tmp_path / "package.json").touch()
    (tmp_path / "src-tauri/Cargo.toml").touch()

    assert script.check_project_structure()
    assert not (tmp_path / "modules").exists()


@pytest.mark.parametrize("available", [True, False])
def test_setup_checks_git(monkeypatch, available):
    monkeypatch.setattr("setup.desktop.setup_dev.shutil.which", lambda name: "git" if available else None)
    assert _create_script().check_git() is available


def test_setup_passes_launch_to_desktop(monkeypatch):
    monkeypatch.setattr(DesktopDevSetupScript, "run", lambda self, launch: launch)
    assert setup(launch=True)


def test_build_tauri_dev_command_uses_bun_run_wrapper(monkeypatch):
    monkeypatch.setattr("setup.desktop.setup_dev.get_bun_path", lambda: "/tmp/bun")

    script = _create_script()

    assert script.build_tauri_dev_command() == ["/tmp/bun", "run", "tauri", "dev"]


def test_run_desktop_dev_executes_wrapped_command(monkeypatch):
    captured = {}
    script = _create_script()

    monkeypatch.setattr(script, "build_tauri_dev_command", lambda: ["bun", "run", "tauri", "dev"])
    monkeypatch.setattr(
        "setup.desktop.setup_dev.wrap_command",
        lambda command, cwd: (["wrapped", *command], cwd / "wrapped"),
    )

    def fake_run(command, cwd, env):
        captured["command"] = command
        captured["cwd"] = cwd
        captured["env"] = env
        return SimpleNamespace(returncode=0)

    monkeypatch.setattr("setup.desktop.setup_dev.subprocess.run", fake_run)

    assert script.run_desktop_dev() is True
    assert captured["command"] == ["wrapped", "bun", "run", "tauri", "dev"]
    assert captured["cwd"] == script.project_root / "wrapped"
    assert captured["env"]["PATH"] == os.environ["PATH"]


STUDIO_SETUP_STEPS = (
    "check_project_structure",
    "check_python_version",
    "check_git",
    "ensure_uv",
    "ensure_bun",
    "ensure_rust",
    "ensure_desktop_tauri_prerequisites",
    "ensure_linux_tauri_prerequisites",
    "ensure_linux_inotify_limits",
    "setup_bun_packages",
    "ensure_env_file",
)


@pytest.mark.parametrize("launch", [True, False])
def test_run_checks_studio_prerequisites_before_optional_launch(monkeypatch, launch):
    script = _create_script()
    calls = []
    for step in STUDIO_SETUP_STEPS:
        monkeypatch.setattr(script, step, lambda name=step: calls.append(name) or True)
    monkeypatch.setattr(script, "run_desktop_dev", lambda: calls.append("launch") or True)

    assert (script.run(launch=True) if launch else script.run())
    assert calls == [*STUDIO_SETUP_STEPS, *(["launch"] if launch else [])]


@pytest.mark.parametrize("failed_step", STUDIO_SETUP_STEPS)
def test_run_aborts_if_a_prerequisite_fails(monkeypatch, failed_step):
    script = _create_script()
    for step in STUDIO_SETUP_STEPS:
        monkeypatch.setattr(script, step, lambda name=step: name != failed_step)
    monkeypatch.setattr(script, "run_desktop_dev", lambda: pytest.fail("unexpected launch"))

    assert not script.run(launch=True)


def test_print_summary_handles_warnings(capsys):
    script = _create_script()
    script.warnings.append("Example Linux prerequisite warning")

    script.print_summary()

    output = capsys.readouterr().out
    assert "Setup completed with 1 warning(s)" in output
    assert "Example Linux prerequisite warning" in output


def test_linux_inotify_check_warns_for_low_limits(monkeypatch, capsys):
    script = _create_script()
    script.system = "Linux"

    values = {
        "max_user_watches": "65536",
        "max_user_instances": "128",
    }
    monkeypatch.setattr(
        Path,
        "read_text",
        lambda path, **_kwargs: values[path.name],
    )

    assert script.check_linux_inotify_limits() is False
    assert any("OS file watch limit reached" in warning for warning in script.warnings)
    assert "sudo sysctl --system" in capsys.readouterr().out


def test_linux_inotify_check_accepts_recommended_limits(monkeypatch):
    script = _create_script()
    script.system = "Linux"

    values = {
        "max_user_watches": "524288",
        "max_user_instances": "1024",
    }
    monkeypatch.setattr(
        Path,
        "read_text",
        lambda path, **_kwargs: values[path.name],
    )

    assert script.check_linux_inotify_limits() is True
    assert script.warnings == []


def test_linux_inotify_ensure_persists_and_reloads_limits(monkeypatch):
    script = _create_script()
    script.system = "Linux"
    checks = iter([False, True])
    calls = []

    monkeypatch.setattr(script, "check_linux_inotify_limits", lambda: next(checks))
    monkeypatch.setattr(os, "geteuid", lambda: 1000)

    def fake_run(command, **kwargs):
        calls.append((command, kwargs))
        return SimpleNamespace(returncode=0)

    monkeypatch.setattr("setup.desktop.setup_dev.subprocess.run", fake_run)

    assert script.ensure_linux_inotify_limits() is True
    assert calls[0][0] == [
        "sudo",
        "tee",
        "/etc/sysctl.d/99-sourccey-inotify.conf",
    ]
    assert "max_user_watches=524288" in calls[0][1]["input"]
    assert calls[1][0] == ["sudo", "sysctl", "--system"]


def test_macos_prerequisites_require_xcode_select(monkeypatch):
    script = _create_script()
    script.system = "Darwin"

    monkeypatch.setattr(
        "setup.desktop.setup_dev.subprocess.run",
        lambda *args, **kwargs: SimpleNamespace(returncode=1, stdout="", stderr="missing"),
    )

    assert script.ensure_desktop_tauri_prerequisites() is False
    assert any("Xcode Command Line Tools are required" in error for error in script.errors)


def test_windows_prerequisites_accept_vs_build_tools(monkeypatch):
    script = _create_script()
    script.system = "Windows"

    monkeypatch.setattr("setup.desktop.setup_dev.shutil.which", lambda name: None)
    monkeypatch.setattr(
        script,
        "_find_windows_vswhere",
        lambda: Path("C:/Program Files/Microsoft Visual Studio/Installer/vswhere.exe"),
    )
    monkeypatch.setattr(
        "setup.desktop.setup_dev.subprocess.run",
        lambda *args, **kwargs: SimpleNamespace(
            returncode=0,
            stdout="C:\\BuildTools\n",
            stderr="",
        ),
    )

    assert script.ensure_desktop_tauri_prerequisites() is True
