from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import install


DIGEST = install.IMAGE + '@sha256:' + 'a' * 64


class InstallerTest(unittest.TestCase):
    def test_release(self):
        with patch.object(install, 'urlopen') as fetch:
            response = fetch.return_value.__enter__.return_value
            response.read.return_value = b'{"draft":false,"prerelease":false,"tag_name":"v1.10.2"}'
            self.assertEqual(install.latest(), (1, 10, 2))
            response.read.return_value = b'{"draft":false,"prerelease":true,"tag_name":"v2.0.0"}'
            with self.assertRaises(ValueError):
                install.latest()
        for value in ('v1.2.3-beta', '1.0', 'latest', '1.0.1/path'):
            with self.assertRaises(ValueError):
                install.version(value)

    def test_compose_and_upgrade(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(install, 'ROOT', Path(tmp) / 'panel'):
            install.install()
            directory = install.ROOT
            with patch.object(subprocess, 'run') as run, patch.object(
                    subprocess, 'check_output', return_value='["' + DIGEST + '"]'):
                install.deploy((1, 10, 0))
                install.deploy((1, 9, 0))
                self.assertEqual(run.call_count, 3)
                self.assertEqual(run.call_args_list[1].args[0][:2], ['cosign', 'verify'])
                self.assertIn('https://github.com/leotrax3d/craftd/.github/workflows/ci.yml@refs/tags/v1.10.0', run.call_args_list[1].args[0])
                self.assertEqual(run.call_args_list[2].kwargs['env']['CRAFTD_IMAGE'], DIGEST)
                run.side_effect = subprocess.CalledProcessError(1, 'docker')
                with self.assertRaises(subprocess.CalledProcessError):
                    install.deploy((2, 0, 0))
            self.assertEqual((directory / '.env').read_text(), 'CRAFTD_TAG=1.10.0\nCRAFTD_IMAGE=' + DIGEST + '\n')
            config = subprocess.check_output(['docker', 'compose', 'config'], cwd=directory, text=True)
            for value in ('127.0.0.1', 'http://localhost:8080', DIGEST):
                self.assertIn(value, config)
            self.assertNotIn('build:', config)

    def test_local_then_stable(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(install, 'ROOT', Path(tmp) / 'panel'):
            install.install()
            with patch.object(subprocess, 'run') as run, patch.object(
                    subprocess, 'check_output', return_value='["' + DIGEST + '"]'):
                install.deploy((0, 0, 0), local=True)
                self.assertEqual(run.call_args_list[0].args[0][:2], ['docker', 'build'])
                self.assertIn('VITE_CRAFTD_VERSION=v0.0.0', run.call_args_list[0].args[0])
                install.deploy((0, 1, 0))
                self.assertEqual(run.call_args_list[2].args[0], ['docker', 'pull', install.IMAGE + ':0.1.0'])
                self.assertEqual((install.ROOT / '.env').read_text(), 'CRAFTD_TAG=0.1.0\nCRAFTD_IMAGE=' + DIGEST + '\n')

    def test_timer(self):
        with tempfile.TemporaryDirectory() as tmp:
            with patch.object(install, 'Path', return_value=Path(tmp)), patch.object(subprocess, 'run') as run:
                install.timer()
                run.assert_called_with(['systemctl', 'enable', '--now', 'craftd-update.timer'], check=True)
            self.assertIn('OnCalendar=', (Path(tmp) / 'craftd-update.timer').read_text())
            self.assertIn('/opt/craftd/install.py --update', (Path(tmp) / 'craftd-update.service').read_text())

    def test_bad_signature_never_replaces_panel(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(install, 'ROOT', Path(tmp)):
            with patch.object(subprocess, 'check_output', return_value='["' + DIGEST + '"]'), patch.object(
                    subprocess, 'run', side_effect=[None, subprocess.CalledProcessError(1, 'cosign')]) as run:
                with self.assertRaises(subprocess.CalledProcessError):
                    install.deploy((1, 0, 0))
                self.assertEqual(run.call_count, 2)
                self.assertFalse((install.ROOT / '.env').exists())
