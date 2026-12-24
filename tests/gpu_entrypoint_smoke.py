"""Entrypoint uses effective UID, preserves valid XDG, rejects unsafe dirs."""
import os
from pathlib import Path
import stat
import subprocess
import tempfile

entrypoint = Path(__file__).resolve().parents[1] / 'docker' / 'entrypoint.sh'
with tempfile.TemporaryDirectory() as td:
    root = Path(td)
    stub = root / 'map-tile-render-gpu'
    stub.write_text('#!/bin/sh\nprintf "%s\\n" "$XDG_RUNTIME_DIR" "$@"\n')
    stub.chmod(0o755)
    vulkan = root / 'vulkaninfo'
    vulkan.write_text(stub.read_text())
    vulkan.chmod(0o755)
    glx = root / 'glxinfo'
    glx.write_text(stub.read_text())
    glx.chmod(0o755)
    env = dict(os.environ, PATH=f'{root}:{os.environ["PATH"]}')
    original = root / 'valid'
    original.mkdir(mode=0o700)
    unsafe = root / 'unsafe'
    unsafe.mkdir(mode=0o755)
    symlink = root / 'symlink'
    symlink.symlink_to(original, target_is_directory=True)

    def invoke(path, arg='--gpu-info'):
        current = dict(env)
        if path is None:
            current.pop('XDG_RUNTIME_DIR', None)
        else:
            current['XDG_RUNTIME_DIR'] = str(path)
        result = subprocess.run(['sh', str(entrypoint), arg], env=current,
                                text=True, capture_output=True, check=True)
        assert not result.stderr, result.stderr
        runtime, *args = result.stdout.splitlines()
        p = Path(runtime)
        assert p.is_absolute() and p.is_dir() and not p.is_symlink()
        assert p.stat().st_uid == os.getuid()
        assert stat.S_IMODE(p.stat().st_mode) == 0o700
        assert args == (['--summary'] if arg == '--vulkan-info' else ['-B'] if arg == '--gl-info' else [arg])
        return p

    assert invoke(original) == original
    assert invoke(original, '--vulkan-info') == original
    assert invoke(original, '--gl-info') == original
    for value in [None, unsafe, symlink, 'relative', root / 'missing']:
        assert invoke(value) not in [unsafe, symlink, original]
    assert stat.S_IMODE(unsafe.stat().st_mode) == 0o755
    assert symlink.is_symlink()
print('GPU entrypoint XDG effective UID, unsafe paths and all diagnostics PASS')
