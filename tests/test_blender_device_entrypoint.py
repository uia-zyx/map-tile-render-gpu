"""CPU/GPU device selection through the real Docker entrypoint, no GPU claims."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ENTRY = Path(__file__).resolve().parents[1] / 'docker' / 'entrypoint.sh'


class BlenderDeviceEntrypoint(unittest.TestCase):
    def run_device(self, **overrides):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            runtime = root / 'xdg'
            runtime.mkdir(mode=0o700)
            runner = root / 'map-tile-render-gpu'
            runner.write_text('#!/bin/sh\nprintf "%s" "${MAP_BLENDER_DEVICE:-unset}"\n')
            runner.chmod(0o755)
            probe = root / 'nvidia-smi'
            probe.write_text('#!/bin/sh\nexit "${TEST_NVIDIA_STATUS:-1}"\n')
            probe.chmod(0o755)
            env = {'PATH': f'{root}:/usr/bin:/bin', 'XDG_RUNTIME_DIR': str(runtime),
                   'MAP_BLENDER_ENABLE': '1', 'MAP_BLENDER_DEVICE': 'auto',
                   'MAP_BLENDER_DRM_DEVICE': str(root / 'missing'),
                   'MAP_RENDERER': 'auto', 'MAP_GPU_VENDOR': 'any',
                   'MAP_REQUIRE_HARDWARE_GPU': '0', **overrides}
            output = subprocess.run(['/bin/sh', str(ENTRY)], env=env,
                                    capture_output=True, text=True, check=True)
            return output.stdout

    def test_explicit_cpu_and_accelerators(self):
        for device in ('cpu', 'cuda', 'optix', 'hip', 'oneapi'):
            with self.subTest(device=device):
                self.assertEqual(self.run_device(MAP_BLENDER_DEVICE=device), device)

    def test_profile_selection(self):
        self.assertEqual(self.run_device(MAP_RENDERER='cpu', MAP_GPU_VENDOR='nvidia'), 'cpu')
        for vendor, device in [('nvidia','cuda'), ('amd','hip'), ('intel','oneapi')]:
            self.assertEqual(self.run_device(MAP_RENDERER='gpu', MAP_GPU_VENDOR=vendor,
                                             MAP_REQUIRE_HARDWARE_GPU='1'), device)

    def test_strict_auto_never_silent_cpu(self):
        self.assertEqual(self.run_device(MAP_RENDERER='gpu', MAP_REQUIRE_HARDWARE_GPU='1'), 'unconfigured')
        self.assertEqual(self.run_device(MAP_REQUIRE_HARDWARE_GPU='1'), 'unconfigured')
        self.assertEqual(self.run_device(), 'cpu')

    def test_actual_nvidia_probe_and_disabled(self):
        self.assertEqual(self.run_device(TEST_NVIDIA_STATUS='0'), 'cuda')
        self.assertEqual(self.run_device(MAP_BLENDER_ENABLE='0'), 'auto')


if __name__ == '__main__':
    unittest.main()
