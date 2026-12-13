"""部署入口的主机检查、文件锁和 Docker Desktop 网络契约。"""

import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

from deploy import manage


class DeploymentTests(unittest.TestCase):
    def test_admin_password_accepts_twelve_characters_without_changing_periods(self):
        installation = mock.Mock()
        installation.env = {}
        sample = 'a' * 9 + '...'
        with mock.patch.object(manage.getpass, 'getpass', return_value=sample):
            manage.Installation.set_password(installation, 'owner-create', 'owner')
        self.assertEqual(installation.compose.call_args.kwargs['env']['TSW_OWNER_PASSWORD'], sample)
        installation.compose.reset_mock()
        with mock.patch.object(manage.getpass, 'getpass', return_value='a' * 11):
            with self.assertRaisesRegex(RuntimeError, '至少12字符'):
                manage.Installation.set_password(installation, 'owner-create', 'owner')
        installation.compose.assert_not_called()

    def test_check_does_not_initialize_or_create_data(self):
        with tempfile.TemporaryDirectory(prefix='tsw-check-') as folder:
            data = Path(folder) / '尚未安装'
            with mock.patch.object(sys, 'argv', ['manage.py', '--check', '--data-dir', str(data)]), \
                    mock.patch.object(manage, 'check_docker') as check, \
                    mock.patch.object(manage, 'initialize') as initialize, \
                    mock.patch.object(manage.shutil, 'which', return_value='docker'), \
                    mock.patch('sys.stdout', new_callable=io.StringIO):
                manage.main()
            check.assert_called_once_with(start_desktop=False)
            initialize.assert_not_called()
            self.assertFalse(data.exists())

    def test_unresponsive_engine_is_bounded_without_starting_desktop(self):
        with mock.patch.object(manage.shutil, 'which', return_value='docker'), \
                mock.patch.object(manage, 'run', side_effect=[
                    subprocess.CompletedProcess([], 0, stdout='Compose'),
                    subprocess.TimeoutExpired('docker info', 5),
                ]) as run, mock.patch.object(manage.subprocess, 'Popen') as launch:
            with self.assertRaisesRegex(RuntimeError, 'Docker 引擎未就绪'):
                manage.check_docker(start_desktop=False)
            self.assertEqual(run.call_args.kwargs['timeout'], 5)
            launch.assert_not_called()

    def test_windows_containers_are_rejected(self):
        with mock.patch.object(manage.shutil, 'which', return_value='docker'), \
                mock.patch.object(manage, 'run', side_effect=[
                    subprocess.CompletedProcess([], 0, stdout='Compose'),
                    subprocess.CompletedProcess([], 0, stdout='windows\n'),
                ]):
            with self.assertRaisesRegex(RuntimeError, 'Linux 容器模式'):
                manage.check_docker()

    def test_installation_lock_excludes_a_second_process(self):
        child = '''
import sys
from deploy import manage
with open(sys.argv[1], 'a+b') as lock:
    try:
        manage.lock_installation(lock)
    except OSError:
        sys.exit(2)
'''
        with tempfile.TemporaryDirectory(prefix='tsw-lock-') as folder:
            path = Path(folder) / '.lock'
            with path.open('a+b') as lock:
                manage.lock_installation(lock)
                result = subprocess.run([sys.executable, '-c', child, str(path)],
                                        cwd=manage.ROOT, capture_output=True, timeout=15)
                self.assertEqual(result.returncode, 2)
            with path.open('a+b') as lock:
                manage.lock_installation(lock)

    def test_reinitializing_preserves_the_original_keyring_and_credentials(self):
        with tempfile.TemporaryDirectory(prefix='tsw-data-') as folder:
            data = Path(folder)
            with mock.patch.object(manage, 'certificates'):
                first = manage.initialize(data, 19440, 'test:local')
            keyring = (data / 'installation/keyring.json').read_bytes()
            database = (data / 'installation/database.env').read_bytes()
            with mock.patch.object(manage, 'certificates') as certificates:
                second = manage.initialize(data, 20440, 'another:local')
            self.assertEqual(first, second)
            self.assertEqual(keyring, (data / 'installation/keyring.json').read_bytes())
            self.assertEqual(database, (data / 'installation/database.env').read_bytes())
            certificates.assert_not_called()

    def test_linux_installations_keep_host_networking_and_loopback_listeners(self):
        with tempfile.TemporaryDirectory(prefix='tsw-linux-') as folder, \
                mock.patch.object(manage, 'WINDOWS', False), \
                mock.patch.object(manage, 'certificates'):
            data = Path(folder)
            settings = manage.initialize(data, 19440, 'test:local')
            # 旧版 Linux 配置没有 deployment 字段，应继续沿用原部署方式。
            settings.pop('deployment')
            installation = manage.Installation(data, settings, 'test:local')
            self.assertTrue(installation.command[-1].endswith('compose.yaml'))
            self.assertIn('listen 127.0.0.1:19443 ssl;', (data / 'installation/nginx.conf').read_text())

    def test_first_build_precedes_container_certificate_generation(self):
        events = []
        with tempfile.TemporaryDirectory(prefix='tsw-first-') as folder, \
                mock.patch.object(sys, 'argv', ['manage.py', 'start', '--data-dir', folder]), \
                mock.patch.object(manage.shutil, 'which', return_value='docker'), \
                mock.patch.object(manage, 'check_docker'), \
                mock.patch.object(manage.subprocess, 'run', return_value=subprocess.CompletedProcess([], 1)), \
                mock.patch.object(manage, 'run', side_effect=lambda *args, **kwargs: events.append('build')), \
                mock.patch.object(manage, 'certificates', side_effect=lambda *args: events.append('certificates')), \
                mock.patch.object(manage, 'Installation') as installation, \
                mock.patch('sys.stdout', new_callable=io.StringIO):
            installation.return_value.owner.return_value = 'owner'
            manage.main()
        self.assertEqual(events, ['build', 'certificates'])

    @unittest.skipUnless(shutil.which('docker'), '需要 Docker Compose CLI 校验部署配置')
    def test_desktop_compose_only_publishes_https_and_handles_unicode_paths(self):
        with tempfile.TemporaryDirectory(prefix='tsw-compose-') as folder, \
                mock.patch.object(manage, 'WINDOWS', True), \
                mock.patch.object(manage, 'certificates'):
            data = Path(folder) / '安装 资料'
            data.mkdir()
            settings = manage.initialize(data, 19440, 'test:local')
            installation = manage.Installation(data, settings, 'test:local')
            result = installation.compose('--profile', 'maintenance', 'config', '--format', 'json', capture=True, timeout=30)
            services = json.loads(result.stdout)['services']
            published = [(name, port) for name, service in services.items() for port in service.get('ports', [])]
            self.assertEqual(len(published), 2)
            self.assertEqual({str(port['published']) for _, port in published}, {'19443', '19444'})
            self.assertTrue(all(port['host_ip'] == '127.0.0.1' for _, port in published))
            for name in ['control', 'gateway', 'https', 'cli']:
                self.assertEqual(services[name]['network_mode'], 'service:postgres')
            self.assertIn('listen 0.0.0.0:19443 ssl;', (data / 'installation/nginx.conf').read_text())


if __name__ == '__main__':
    unittest.main()
