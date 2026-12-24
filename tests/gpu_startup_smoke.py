"""Real WGPU Vulkan enumeration/pipeline using a known Mesa software ICD."""
import json
import os
from pathlib import Path
import subprocess
import socket
import time
import urllib.request
import sys
import tempfile

binary, icd = map(lambda value: str(Path(value).resolve()), sys.argv[1:3])
root = Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory() as directory:
    env = dict(os.environ, XDG_RUNTIME_DIR=directory, MAP_GPU_BACKEND='vulkan',
               VK_DRIVER_FILES=icd, VK_ICD_FILENAMES=icd, MAP_GPU_VENDOR='any',
               MAP_REQUIRE_HARDWARE_GPU='0', MAP_RENDERER='gpu', RUST_LOG='info')
    env.pop('VK_ADD_DRIVER_FILES', None)
    # The probe is independent of database and application config.
    env['MAP_CONFIG'] = str(Path(directory) / 'not-a-config.json')
    def run(args, **overrides):
        p = subprocess.run([binary, *args], env=dict(env, **overrides),
                           cwd=root, text=True, capture_output=True, timeout=60)
        return p.returncode, p.stdout + p.stderr, p.stdout
    code, log, out = run(['--gpu-info'])
    assert code == 0, log
    result = json.loads(out.strip().splitlines()[-1])
    assert result['backend'] == 'Vulkan' and result['software'] is True
    assert result['hardware_confirmed'] is False
    assert 'WGPU adapter discovery' in log and 'Vulkan ICD discovery' in log, log
    for vendor in ['any', 'nvidia', 'amd', 'intel']:
        code, log, _ = run(['--gpu-info'], MAP_REQUIRE_HARDWARE_GPU='1', MAP_GPU_VENDOR=vendor)
        assert code != 0 and 'no eligible GPU adapter' in log, log
        assert 'software=true' in log and 'hardware required=true' in log, log
    code, log, _ = run([], MAP_REQUIRE_HARDWARE_GPU='1', MAP_RENDERER='auto',
                       MAP_CONFIG=str(root / 'config.json'))
    assert code != 0 and 'no eligible GPU adapter' in log, log
    code, log, _ = run([], MAP_REQUIRE_HARDWARE_GPU='1', MAP_RENDERER='cpu',
                       MAP_CONFIG=str(root / 'config.json'))
    assert code != 0 and 'conflicts with MAP_RENDERER=cpu' in log, log
    # Auto must use the independent CPU renderer when only software Vulkan
    # exists (or the explicit NVIDIA vendor is unavailable) and strict is off.
    # Strict failure paths above must never bind a usable HTTP server.
    for renderer, vendor, expected_backend in [('auto','any','cpu'),
                                                ('auto','nvidia','cpu'),
                                                ('cpu','any','cpu'),
                                                ('gpu','any','gpu')]:
        with socket.socket() as sock:
            sock.bind(('127.0.0.1',0))
            port=sock.getsockname()[1]
        process_env=dict(env, MAP_RENDERER=renderer, MAP_GPU_VENDOR=vendor,
                         MAP_CONFIG=str(root/'config.json'), MAP_BIND=f'127.0.0.1:{port}',
                         MAP_PROJECTS_DIR=str(Path(directory)/'projects'),
                         MAP_PATTERNS_DIR=str(Path(directory)/'patterns'),
                         MAP_AI_ENABLE='0', MAP_EXAMPLE_SEED_PRESETS='0')
        log_file=Path(directory)/'server.log'
        with log_file.open('w') as stream:
            proc=subprocess.Popen([binary],cwd=root,env=process_env,stdout=stream,
                                  stderr=subprocess.STDOUT)
            try:
                for _ in range(150):
                    if proc.poll() is not None:
                        raise AssertionError(log_file.read_text())
                    try:
                        with urllib.request.urlopen(f'http://127.0.0.1:{port}/healthz',timeout=1) as response:
                            health=json.load(response)
                        break
                    except OSError:
                        time.sleep(.1)
                else:
                    raise AssertionError(log_file.read_text())
                assert health['backend']==expected_backend, health
                assert health['hardware_confirmed'] is False, health
                assert health['software']==(expected_backend=='gpu'), health
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=10)
print('Actual software Vulkan pipeline; strict any/NVIDIA/AMD/Intel and strict auto/CPU rejection and actual HTTP auto/CPU/software GPU selection PASS')
