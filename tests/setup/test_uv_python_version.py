from __future__ import annotations

import sys
from pathlib import Path
from types import SimpleNamespace

import pytest


REPO_ROOT = Path(__file__).resolve().parents[2]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))
SETUP_SHARED_ROOT = REPO_ROOT / "setup" / "shared"
if str(SETUP_SHARED_ROOT) not in sys.path:
    sys.path.insert(0, str(SETUP_SHARED_ROOT))

from setup.shared.setup_python import PythonSetupManager
import setup.shared.setup_python as setup_python_module


def _noop(*_args, **_kwargs):
    return None


@pytest.mark.parametrize("minor, supported", [(9, False), (10, True), (13, True)])
def test_studio_python_minimum(monkeypatch, tmp_path, minor, supported):
    manager = PythonSetupManager(tmp_path, _noop, _noop, _noop, _noop)
    version = SimpleNamespace(major=3, minor=minor, micro=0)
    monkeypatch.setattr(setup_python_module.sys, "version_info", version)
    assert manager.check_python_version() is supported


def test_installed_uv_only_runs_version_check(monkeypatch, tmp_path):
    manager = PythonSetupManager(tmp_path, _noop, _noop, _noop, _noop)
    uv = tmp_path / "bin" / "uv"
    calls = []
    monkeypatch.setattr(setup_python_module.shutil, "which", lambda name: str(uv))
    monkeypatch.setattr(setup_python_module, "wrap_command", lambda command, cwd: (command, cwd))
    monkeypatch.setattr(setup_python_module, "get_real_user_home", lambda: str(tmp_path))
    cache = tmp_path / ".cache/uv/sdists-v9"
    cache.mkdir(parents=True)
    monkeypatch.setattr(
        setup_python_module.subprocess, "run", lambda command, **kwargs: calls.append(command)
    )
    assert manager.ensure_uv()
    assert calls == [[str(uv), "--version"]]
    assert cache.is_dir()


@pytest.mark.parametrize("available_after_install", [True, False])
def test_missing_uv_is_installed_then_verified(monkeypatch, tmp_path, available_after_install):
    manager = PythonSetupManager(tmp_path, _noop, _noop, _noop, _noop)
    checks = iter([False, available_after_install])
    installs = []
    monkeypatch.setattr(manager, "check_uv", lambda: next(checks))
    monkeypatch.setattr(manager, "install_uv", lambda: installs.append("uv") or True)
    assert manager.ensure_uv() is available_after_install
    assert installs == ["uv"]
