#!/usr/bin/env python3
"""Single-host craftd installer and opt-in release updater (Linux, Compose v2)."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import time
import tempfile
import subprocess
from urllib.request import urlopen

ROOT = Path('/opt/craftd')
IMAGE = 'ghcr.io/leotrax3d/craftd'
API = 'https://api.github.com/repos/leotrax3d/craftd/releases/latest'


def version(tag):
    if not re.fullmatch(r'v?(0|[1-9][0-9]{0,7})\.(0|[1-9][0-9]{0,7})\.(0|[1-9][0-9]{0,7})', tag):
        raise ValueError('Expected stable vX.Y.Z')
    return tuple(map(int, tag.lstrip('v').split('.')))


def latest():
    with urlopen(API, timeout=15) as response:
        release = json.load(response)
    if release['draft'] or release['prerelease']:
        raise ValueError('Not a stable release')
    return version(release['tag_name'])


def verified_ref(tag):
    image = IMAGE + ':' + tag
    subprocess.run(['docker', 'pull', image], check=True)
    digests = json.loads(subprocess.check_output([
        'docker', 'image', 'inspect', '--format', '{{json .RepoDigests}}', image
    ], text=True))
    refs = [ref for ref in digests if re.fullmatch(re.escape(IMAGE) + r'@sha256:[a-f0-9]{64}', ref)]
    if len(refs) != 1:
        raise ValueError('Expected exactly one craftd image digest')
    identity = 'https://github.com/leotrax3d/craftd/.github/workflows/ci.yml@refs/tags/v' + tag
    subprocess.run(['cosign', 'verify', '--certificate-identity', identity,
                    '--certificate-oidc-issuer', 'https://token.actions.githubusercontent.com',
                    refs[0]], check=True)
    return refs[0]


DATA = Path('/srv/craftd')


def compose(*args, ref=None):
    command = ['docker', 'compose', '-f', str(ROOT / 'compose.yaml'), *args, 'craftd']
    env = dict(os.environ)
    env.pop('CRAFTD_IMAGE', None)
    if ref:
        env['CRAFTD_IMAGE'] = ref
    subprocess.run(command, cwd=ROOT, check=True, env=env)


def healthy():
    for _ in range(30):
        try:
            with urlopen('http://127.0.0.1:8080/api/v1/health', timeout=2) as response:
                if json.load(response).get('status') == 'ok':
                    return
        except (OSError, ValueError):
            pass
        time.sleep(1)
    raise RuntimeError('Panel health check failed')


def backup_panel():
    directory = Path(tempfile.mkdtemp(prefix='snapshot-', dir=ROOT))
    compose('stop')
    try:
        for name in ('craftd.db', 'craftd.db-wal', 'totp.key'):
            path = DATA / name
            if path.is_symlink():
                raise RuntimeError('Unexpected symlink in panel state')
            if name != 'craftd.db-wal' or path.exists():
                shutil.copyfile(path, directory / name)
        shutil.copyfile(ROOT / '.env', directory / '.env')
        pointer = ROOT / 'previous.new'
        pointer.write_text(directory.name)
        pointer.replace(ROOT / 'previous')
        return directory
    except Exception:
        compose('start')
        raise


def restore_panel():
    name = (ROOT / 'previous').read_text()
    if not re.fullmatch('snapshot-[a-z0-9_]+', name):
        raise ValueError('Invalid snapshot pointer')
    directory = ROOT / name
    for filename in ('craftd.db', 'totp.key', '.env'):
        if not (directory / filename).is_file():
            raise ValueError('Incomplete snapshot')
    compose('stop')
    for filename in ('craftd.db-wal', 'craftd.db-shm', 'craftd.db-journal'):
        (DATA / filename).unlink(missing_ok=True)
    for filename in ('craftd.db', 'craftd.db-wal', 'totp.key', '.env'):
        source = directory / filename
        if source.exists():
            dest = (ROOT if filename == '.env' else DATA) / filename
            with tempfile.NamedTemporaryFile(dir=dest.parent, delete=False) as out:
                with source.open('rb') as src:
                    shutil.copyfileobj(src, out)
            os.replace(out.name, dest)
    # Never reactivate sessions or unfinished authentication challenges.
    with sqlite3.connect(DATA / 'craftd.db') as conn:
        conn.execute('PRAGMA foreign_keys=ON')
        conn.execute('DELETE FROM sessions')
        if conn.execute("SELECT 1 FROM sqlite_master WHERE name='ceremonies'").fetchone():
            conn.execute('DELETE FROM ceremonies')
    compose('up', '-d', '--no-build', '--wait')
    healthy()


def deploy(target, local=False):
    env = ROOT / '.env'
    if env.exists() and target <= version(env.read_text().splitlines()[0].removeprefix('CRAFTD_TAG=')):
        print('Already up to date')
        return
    tag = '.'.join(map(str, target))
    if local:
        subprocess.run(['docker', 'build', '--build-arg', 'VITE_CRAFTD_VERSION=v0.0.0', '-t', IMAGE + ':' + tag, str(Path(__file__).resolve().parent)], check=True)
        ref = IMAGE + ':' + tag
    else:
        ref = verified_ref(tag)
    previous = backup_panel() if env.exists() else None
    try:
        compose('up', '-d', '--no-build', '--wait', ref=ref)
        healthy()
        temp = ROOT / '.env.new'
        temp.write_text(f'CRAFTD_TAG={tag}\nCRAFTD_IMAGE={ref}\n')
        temp.replace(env)
    except Exception:
        if previous:
            restore_panel()
        raise


def install():
    compose = Path(__file__).with_name('docker-compose.yml').read_text()
    compose = compose.replace(IMAGE + ':latest', '${CRAFTD_IMAGE:?}').replace('    build: .\n', '')
    compose = compose.replace('# CRAFTD_PUBLIC_URL: https://craftd.example.com', 'CRAFTD_PUBLIC_URL: http://localhost:8080')
    compose = compose.replace('"8080:8080"', '"127.0.0.1:8080:8080"')
    if '${CRAFTD_IMAGE:?}' not in compose or '127.0.0.1:8080' not in compose:
        raise ValueError('Unexpected Compose template')
    ROOT.mkdir(mode=0o700)
    (ROOT / 'compose.yaml').write_text(compose)
    shutil.copyfile(__file__, ROOT / 'install.py')


def timer():
    units = Path('/etc/systemd/system')
    (units / 'craftd-update.service').write_text("""[Unit]
Description=Apply stable craftd releases
After=docker.service network-online.target
[Service]
Type=oneshot
ExecStart=/usr/bin/python3 /opt/craftd/install.py --update
""")
    (units / 'craftd-update.timer').write_text("""[Unit]
Description=Check for craftd updates daily
[Timer]
OnCalendar=*-*-* 04:00:00
RandomizedDelaySec=15min
Persistent=true
[Install]
WantedBy=timers.target
""")
    subprocess.run(['systemctl', 'daemon-reload'], check=True)
    subprocess.run(['systemctl', 'enable', '--now', 'craftd-update.timer'], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--auto', action='store_true', help='enable daily systemd updates')
    parser.add_argument('--update', action='store_true', help='update a YOLO installation')
    parser.add_argument('--local', action='store_true', help='build the checkout before the first release')
    parser.add_argument('--rollback', action='store_true', help='restore the previous panel snapshot')
    args = parser.parse_args()
    if args.local and args.update:
        parser.error('--local is for first installation only')
    if os.geteuid() != 0:
        parser.error('Run as root on the Docker host')
    os.umask(0o077)
    subprocess.run(['docker', 'compose', 'version'], check=True)
    if args.rollback:
        if args.auto or args.update or args.local:
            parser.error('Use --rollback alone')
        with (ROOT / 'update.lock').open('a') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            restore_panel()
        return
    if not args.update and (ROOT.exists() or Path('/srv/craftd').exists()):
        parser.error('Fresh installs only. For an existing YOLO installation use --update')
    if (args.auto or not args.local) and not shutil.which('cosign'):
        parser.error('Install Sigstore Cosign before using signed GitHub releases')
    target = (0, 0, 0) if args.local else latest()
    if not args.update:
        install()
    with (ROOT / 'update.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        deploy(target, args.local)
        if args.auto:
            timer()
    print('craftd: http://localhost:8080')


if __name__ == '__main__':
    main()
