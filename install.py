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
import stat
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


def deploy(target, local=False, on_phase=lambda phase: None):
    env = ROOT / '.env'
    if env.exists() and target <= version(env.read_text().splitlines()[0].removeprefix('CRAFTD_TAG=')):
        print('Already up to date')
        return
    tag = '.'.join(map(str, target))
    on_phase('verifying')
    if local:
        subprocess.run(['docker', 'build', '--build-arg', 'VITE_CRAFTD_VERSION=v0.0.0', '-t', IMAGE + ':' + tag, str(Path(__file__).resolve().parent)], check=True)
        ref = IMAGE + ':' + tag
    else:
        ref = verified_ref(tag)
    on_phase('snapshot')
    previous = backup_panel() if env.exists() else None
    try:
        on_phase('deploying')
        compose('up', '-d', '--no-build', '--wait', ref=ref)
        on_phase('checking')
        healthy()
        temp = ROOT / '.env.new'
        temp.write_text(f'CRAFTD_TAG={tag}\nCRAFTD_IMAGE={ref}\n')
        temp.replace(env)
    except Exception:
        if previous:
            on_phase('rollback')
            restore_panel()
            on_phase('rolled_back')
        raise


def install():
    compose = Path(__file__).with_name('docker-compose.yml').read_text()
    # The standalone installer owns its Compose project through systemd.
    compose = re.sub(r"\n  # BEGIN DOCKER UPDATER\n.*?\nvolumes:\n  updater-state:\n", "\n", compose, flags=re.S)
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


REQUEST_UNIT = 'craftd-update-request'
UNITS = Path('/etc/systemd/system')
STABLE = re.compile(r'(0|[1-9][0-9]{0,7})\.(0|[1-9][0-9]{0,7})\.(0|[1-9][0-9]{0,7})')
REQUEST_MAX_BYTES = 4096
ERROR_MAX_CHARS = 500


def update_dir():
    """The directory shared with the panel (`/data/update` inside its container)."""
    path = DATA / 'update'
    if not path.is_symlink():
        path.mkdir(mode=0o700, exist_ok=True)
    info = path.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.geteuid() or info.st_mode & 0o022:
        raise ValueError('Untrusted update directory')
    return path


def write_json(name, data):
    """Atomic 0600 write that never follows a link planted at the target."""
    directory = update_dir()
    temp = directory / ('.' + name + '.tmp')
    temp.unlink(missing_ok=True)
    fd = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
    with os.fdopen(fd, 'w') as out:
        json.dump(data, out)
    os.replace(temp, directory / name)


def installed():
    try:
        line = (ROOT / '.env').read_text().splitlines()[0]
    except (OSError, IndexError):
        return None
    try:
        return version(line.removeprefix('CRAFTD_TAG='))
    except ValueError:
        return None


def write_marker():
    """Tells the panel that this host applies update requests, and what it runs."""
    current = installed()
    write_json('host.json', {
        'installed': '.'.join(map(str, current)) if current else None,
        'updated_at': int(time.time()),
    })


def refresh_marker():
    if (DATA / 'update' / 'host.json').exists():
        write_marker()


def read_request():
    """Strictly validated target of the panel's request, None without a request."""
    path = update_dir() / 'request.json'
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    except FileNotFoundError:
        return None
    except OSError:
        raise ValueError('Untrusted request file')
    with os.fdopen(fd, 'rb') as handle:
        info = os.fstat(handle.fileno())
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.geteuid() or info.st_mode & 0o022
                or info.st_size > REQUEST_MAX_BYTES):
            raise ValueError('Untrusted request file')
        try:
            data = json.loads(handle.read(REQUEST_MAX_BYTES))
        except ValueError:
            raise ValueError('Malformed request file')
    text = data.get('version') if isinstance(data, dict) else None
    if not isinstance(text, str) or not STABLE.fullmatch(text):
        raise ValueError('Request needs a stable X.Y.Z version')
    return version(text)


def apply_request(deploy_fn=None):
    """Handle one panel request: validate, delete it, update with the normal verified path."""
    deploy_fn = deploy_fn or deploy
    state = {'phase': 'queued', 'version': None, 'result': None, 'started_at': int(time.time()),
             'updated_at': 0, 'error': None}

    def save(**changes):
        state.update(changes, updated_at=int(time.time()))
        write_json('status.json', state)

    try:
        target = read_request()
    except ValueError as error:
        (update_dir() / 'request.json').unlink(missing_ok=True)
        save(phase='failed', result='failed', error=str(error))
        return
    if target is None:
        return
    save(version='.'.join(map(str, target)))
    (update_dir() / 'request.json').unlink()
    try:
        with (ROOT / 'update.lock').open('a') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            current = installed()
            if current and target <= current:
                # Another update (e.g. the daily timer) got there first.
                save(phase='done', result='ok' if target == current else 'failed',
                     error=None if target == current else 'Not newer than the installed version')
                return
            if not shutil.which('cosign'):
                raise RuntimeError('Cosign is not installed on the host')
            phase = ['queued']

            def on_phase(name):
                phase[0] = name
                save(phase=name)

            try:
                deploy_fn(target, False, on_phase)
            except Exception as error:
                result = 'rolled_back' if phase[0] == 'rolled_back' else 'failed'
                save(phase='failed' if result == 'failed' else 'rolled_back', result=result,
                     error=(type(error).__name__ + ': ' + str(error))[:ERROR_MAX_CHARS])
                return
            save(phase='done', result='ok')
    except Exception as error:
        save(phase='failed', result='failed', error=(type(error).__name__ + ': ' + str(error))[:ERROR_MAX_CHARS])
    finally:
        try:
            write_marker()
        except (OSError, ValueError):
            pass


def request_units():
    """Systemd path unit: a request file from the panel starts one verified update."""
    (UNITS / (REQUEST_UNIT + '.service')).write_text("""[Unit]
Description=Apply a craftd update requested in the panel
After=docker.service network-online.target
[Service]
Type=oneshot
ExecStart=/usr/bin/python3 /opt/craftd/install.py --apply-request
""")
    (UNITS / (REQUEST_UNIT + '.path')).write_text(f"""[Unit]
Description=Watch for craftd update requests from the panel
[Path]
PathExists={DATA}/update/request.json
Unit={REQUEST_UNIT}.service
[Install]
WantedBy=multi-user.target
""")
    update_dir()
    subprocess.run(['systemctl', 'daemon-reload'], check=True)
    subprocess.run(['systemctl', 'enable', '--now', REQUEST_UNIT + '.path'], check=True)
    write_marker()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--auto', action='store_true', help='enable daily systemd updates')
    parser.add_argument('--update', action='store_true', help='update a YOLO installation')
    parser.add_argument('--local', action='store_true', help='build the checkout before the first release')
    parser.add_argument('--apply-request', action='store_true', help='apply an update requested in the panel (systemd)')
    parser.add_argument('--rollback', action='store_true', help='restore the previous panel snapshot')
    args = parser.parse_args()
    if args.local and args.update:
        parser.error('--local is for first installation only')
    if os.geteuid() != 0:
        parser.error('Run as root on the Docker host')
    os.umask(0o077)
    subprocess.run(['docker', 'compose', 'version'], check=True)
    if args.apply_request:
        if args.auto or args.update or args.local or args.rollback:
            parser.error('Use --apply-request alone')
        if not (ROOT / '.env').exists():
            parser.error('No installation found')
        apply_request()
        return
    if args.rollback:
        if args.auto or args.update or args.local:
            parser.error('Use --rollback alone')
        with (ROOT / 'update.lock').open('a') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            restore_panel()
            refresh_marker()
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
        if shutil.which('systemctl'):
            request_units()
        else:
            print('systemd not found: one-click updates from the panel are disabled')
    print('craftd: http://localhost:8080')


if __name__ == '__main__':
    main()
