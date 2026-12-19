import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import install
import docker_updater


DIGEST = install.IMAGE + '@sha256:' + 'a' * 64


class ComposeUpdaterTest(unittest.TestCase):
    @patch.object(docker_updater, 'panel', return_value='sha256:' + 'b' * 64)
    @patch.object(docker_updater, 'health', return_value='1.2.0')
    @patch.object(install, 'latest', return_value=(1, 3, 0))
    def test_signature_failure_keeps_panel_running(self, _latest, _health, _panel):
        with patch.object(install, 'verified_ref', side_effect=ValueError('bad signature')), \
                patch.object(docker_updater, 'compose') as compose:
            phases = []
            with self.assertRaisesRegex(ValueError, 'bad signature'):
                docker_updater.apply((1, 3, 0), False, phases.append)
            self.assertEqual(phases, ['verifying'])
            compose.assert_not_called()

    @patch.object(docker_updater, 'panel', return_value='sha256:' + 'b' * 64)
    @patch.object(docker_updater, 'health', return_value='1.2.0')
    @patch.object(install, 'latest', return_value=(1, 3, 0))
    @patch.object(install, 'verified_ref', return_value=DIGEST)
    def test_health_failure_rolls_back_and_clears_the_journal(self, _ref, _latest, _health, panel):
        with tempfile.TemporaryDirectory() as tmp, \
                patch.object(docker_updater, 'STATE', Path(tmp)), \
                patch.object(docker_updater, 'compose'), \
                patch.object(docker_updater, 'snapshot'), \
                patch.object(docker_updater, 'restore') as restore, \
                patch.object(docker_updater, 'redeploy') as redeploy, \
                patch.object(docker_updater, 'wait_healthy', side_effect=[RuntimeError('unhealthy'), None]):
            phases = []
            with self.assertRaisesRegex(RuntimeError, 'unhealthy'):
                docker_updater.apply((1, 3, 0), False, phases.append)
            self.assertEqual(phases, ['verifying', 'snapshot', 'deploying', 'checking', 'rollback', 'rolled_back'])
            self.assertEqual([call.args[0] for call in redeploy.call_args_list], [DIGEST, panel.return_value])
            restore.assert_called_once()
            self.assertEqual(list(Path(tmp).iterdir()), [])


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

    @patch.object(install, "healthy", lambda: None)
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

    @patch.object(install, "healthy", lambda: None)
    @patch.object(install, "backup_panel", lambda: True)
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

    def test_health_failure_restores_database_key_and_version(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(install, 'ROOT', Path(tmp)), patch.object(
                install, 'DATA', Path(tmp) / 'data'):
            install.DATA.mkdir()
            env = install.ROOT / '.env'
            env.write_text('CRAFTD_TAG=1.0.0\nCRAFTD_IMAGE=previous\n')
            key = install.DATA / 'totp.key'
            key.write_bytes(b'original')
            db = install.DATA / 'craftd.db'
            with install.sqlite3.connect(db) as conn:
                conn.executescript('CREATE TABLE sessions(id); INSERT INTO sessions VALUES(1); PRAGMA user_version=1;')
            with patch.object(install, 'verified_ref', return_value=DIGEST), patch.object(
                    install, 'compose') as compose, patch.object(install, 'healthy', side_effect=[RuntimeError('unhealthy'), None]):
                def change(*args, **kwargs):
                    if kwargs.get('ref') == DIGEST:
                        key.write_bytes(b'broken')
                        with install.sqlite3.connect(db) as conn:
                            conn.execute('PRAGMA user_version=2')
                compose.side_effect = change
                with self.assertRaisesRegex(RuntimeError, 'unhealthy'):
                    install.deploy((2, 0, 0))
            self.assertEqual(key.read_bytes(), b'original')
            self.assertIn('CRAFTD_IMAGE=previous', env.read_text())
            with install.sqlite3.connect(db) as conn:
                self.assertEqual(conn.execute('PRAGMA user_version').fetchone()[0], 1)
                self.assertEqual(conn.execute('SELECT count(*) FROM sessions').fetchone()[0], 0)


class PanelRequestTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.patches = [patch.object(install, 'ROOT', Path(self.tmp.name) / 'panel'),
                        patch.object(install, 'DATA', Path(self.tmp.name) / 'data')]
        for item in self.patches:
            item.start()
            self.addCleanup(item.stop)
        install.ROOT.mkdir()
        install.DATA.mkdir()
        (install.ROOT / '.env').write_text('CRAFTD_TAG=1.0.0\nCRAFTD_IMAGE=x\n')

    def request(self, content):
        directory = install.update_dir()
        (directory / 'request.json').write_text(content if isinstance(content, str) else json.dumps(content))

    def status(self):
        return json.loads((install.update_dir() / 'status.json').read_text())

    def test_valid_request(self):
        self.assertIsNone(install.read_request())
        self.request({'version': '1.2.3', 'requested_by': 'admin', 'requested_at': 1})
        self.assertEqual(install.read_request(), (1, 2, 3))

    def test_invalid_requests(self):
        for content in ('{', '[]', '{"version":1}', '{"version":"v1.2.3"}', '{"version":"1.2"}',
                        '{"version":"1.2.3-rc1"}', '{"version":"1.2.3; rm -rf /"}', '{"version":"1.2.3\\n"}',
                        '{"version":"01.2.3"}', '{"version":"1.2.3/../x"}', '{"version":"' + '9' * 9 + '.0.0"}',
                        '{"version":"1.0.0","x":"' + 'a' * 5000 + '"}'):
            self.request(content)
            with self.assertRaises(ValueError, msg=content):
                install.read_request()

    def test_symlink_and_permissions_are_refused(self):
        directory = install.update_dir()
        target = Path(self.tmp.name) / 'elsewhere'
        target.write_text('{"version":"9.9.9"}')
        (directory / 'request.json').symlink_to(target)
        with self.assertRaises(ValueError):
            install.read_request()
        (directory / 'request.json').unlink()
        self.request({'version': '1.2.3'})
        os.chmod(directory / 'request.json', 0o666)
        with self.assertRaises(ValueError):
            install.read_request()

    def test_apply_updates_and_reports_progress(self):
        self.request({'version': '1.1.0'})
        seen = []

        def fake_deploy(target, local, on_phase):
            for phase in ('verifying', 'snapshot', 'deploying', 'checking'):
                on_phase(phase)
                seen.append(self.status()['phase'])
            (install.ROOT / '.env').write_text('CRAFTD_TAG=1.1.0\nCRAFTD_IMAGE=y\n')

        with patch.object(install.shutil, 'which', return_value='/usr/bin/cosign'):
            install.apply_request(fake_deploy)
        self.assertEqual(seen, ['verifying', 'snapshot', 'deploying', 'checking'])
        status = self.status()
        self.assertEqual((status['phase'], status['result'], status['version'], status['error']), ('done', 'ok', '1.1.0', None))
        self.assertFalse((install.update_dir() / 'request.json').exists())
        self.assertEqual(json.loads((install.update_dir() / 'host.json').read_text())['installed'], '1.1.0')
        self.assertEqual((install.update_dir() / 'status.json').stat().st_mode & 0o777, 0o600)

    def test_apply_refuses_old_equal_and_invalid_versions(self):
        def never(*args):
            raise AssertionError('must not deploy')

        for content, result in (({'version': '0.9.0'}, 'failed'), ({'version': '1.0.0'}, 'ok'), ('nonsense', 'failed')):
            self.request(content)
            with patch.object(install.shutil, 'which', return_value='/usr/bin/cosign'):
                install.apply_request(never)
            self.assertEqual(self.status()['result'], result)
            self.assertFalse((install.update_dir() / 'request.json').exists())

    def test_failed_and_rolled_back_updates(self):
        def failing(target, local, on_phase):
            on_phase('verifying')
            raise subprocess.CalledProcessError(1, 'cosign')

        def rolled_back(target, local, on_phase):
            on_phase('rollback')
            on_phase('rolled_back')
            raise RuntimeError('unhealthy')

        def rollback_broke(target, local, on_phase):
            on_phase('rollback')
            raise RuntimeError('restore failed')

        for fake, result, phase in ((failing, 'failed', 'failed'), (rolled_back, 'rolled_back', 'rolled_back'),
                                    (rollback_broke, 'failed', 'failed')):
            self.request({'version': '1.1.0'})
            with patch.object(install.shutil, 'which', return_value='/usr/bin/cosign'):
                install.apply_request(fake)
            status = self.status()
            self.assertEqual((status['result'], status['phase']), (result, phase))
            self.assertTrue(status['error'])

    def test_missing_cosign_fails_before_deploy(self):
        self.request({'version': '1.1.0'})
        with patch.object(install.shutil, 'which', return_value=None):
            install.apply_request(lambda *args: self.fail('must not deploy'))
        self.assertIn('Cosign', self.status()['error'])

    def test_deploy_reports_phases_and_rollback(self):
        phases = []
        with patch.object(install, 'verified_ref', return_value=DIGEST), patch.object(install, 'backup_panel', return_value=True), patch.object(
                install, 'compose'), patch.object(install, 'healthy', side_effect=RuntimeError('x')), patch.object(install, 'restore_panel'):
            with self.assertRaises(RuntimeError):
                install.deploy((2, 0, 0), on_phase=phases.append)
        self.assertEqual(phases, ['verifying', 'snapshot', 'deploying', 'checking', 'rollback', 'rolled_back'])

    def test_request_units(self):
        units = Path(self.tmp.name) / 'units'
        units.mkdir()
        with patch.object(install, 'UNITS', units), patch.object(subprocess, 'run') as run:
            install.request_units()
        path = (units / 'craftd-update-request.path').read_text()
        self.assertIn('PathExists=' + str(install.DATA) + '/update/request.json', path)
        self.assertIn('Unit=craftd-update-request.service', path)
        self.assertIn('--apply-request', (units / 'craftd-update-request.service').read_text())
        run.assert_called_with(['systemctl', 'enable', '--now', 'craftd-update-request.path'], check=True)
        self.assertEqual(json.loads((install.update_dir() / 'host.json').read_text())['installed'], '1.0.0')
