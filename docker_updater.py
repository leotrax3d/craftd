"""Apply signed craftd releases to the craftd service in the bundled Compose project."""
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import tempfile
import time
from urllib.request import urlopen

import install

PROJECT_DIR = Path('/compose')
LATEST = install.IMAGE + ':latest'
DATA = Path('/data')
STATE = Path('/updater-state')
FILES = ('craftd.db', 'craftd.db-wal', 'totp.key')


def docker(*args):
    return subprocess.check_output(['docker', *args], text=True, timeout=30)


def project():
    name = os.environ.get('COMPOSE_PROJECT_NAME', '')
    if not re.fullmatch(r'[a-z0-9][a-z0-9_-]*', name):
        raise ValueError('Invalid Compose project name')
    return name


def panel():
    """Only update the uniquely identified craftd service in our own project."""
    rows = json.loads(docker('inspect', 'craftd'))
    row = rows[0]
    labels = row['Config']['Labels']
    if (labels.get('com.docker.compose.project') != project()
            or labels.get('com.docker.compose.service') != 'craftd'
            or row['Config']['Image'] != LATEST):
        raise ValueError('Unsupported craftd Compose configuration')
    if not re.fullmatch(r'sha256:[a-f0-9]{64}', row['Image']):
        raise ValueError('Invalid current image ID')
    return row['Image']


def compose(*args):
    subprocess.run(['docker', 'compose', '--project-name', project(),
                    '-f', str(PROJECT_DIR / 'docker-compose.yml'), *args, 'craftd'],
                   cwd=PROJECT_DIR, timeout=180, check=True)


def health(expected=None):
    with urlopen('http://craftd:8080/api/v1/health', timeout=2) as response:
        data = json.load(response)
    if data.get('status') != 'ok':
        raise ValueError('Panel health check failed')
    if expected is not None and data.get('version') != expected:
        raise ValueError('Panel has not started the expected version')
    return data.get('version')


def wait_healthy(expected=None):
    for _ in range(30):
        try:
            return health(expected)
        except (OSError, ValueError):
            time.sleep(1)
    raise RuntimeError('Panel health check failed')


def snapshot(directory):
    for filename in FILES:
        path = DATA / filename
        if path.is_symlink():
            raise ValueError('Unexpected symlink in panel state')
        if filename != 'craftd.db-wal' or path.exists():
            shutil.copyfile(path, directory / filename)


def restore(directory):
    for filename in ('craftd.db-wal', 'craftd.db-shm', 'craftd.db-journal'):
        (DATA / filename).unlink(missing_ok=True)
    for filename in FILES:
        path = directory / filename
        if path.exists():
            with tempfile.NamedTemporaryFile(dir=DATA, delete=False) as out:
                with path.open('rb') as src:
                    shutil.copyfileobj(src, out)
            os.replace(out.name, DATA / filename)
    # Do not restore active login sessions or authentication ceremonies.
    with sqlite3.connect(DATA / 'craftd.db') as conn:
        conn.execute('PRAGMA foreign_keys=ON')
        conn.execute('DELETE FROM sessions')
        if conn.execute("SELECT 1 FROM sqlite_master WHERE name='ceremonies'").fetchone():
            conn.execute('DELETE FROM ceremonies')


def write_journal(previous, current, tag, directory):
    pending = STATE / 'pending.new'
    with pending.open('w') as stream:
        json.dump({'previous': previous, 'current': current, 'tag': tag, 'snapshot': directory.name}, stream)
        stream.flush()
        os.fsync(stream.fileno())
    pending.replace(STATE / 'pending.json')


def redeploy(image):
    docker('tag', image, LATEST)
    compose('up', '-d', '--no-build', '--pull', 'never', '--no-deps', '--force-recreate')


def rollback(previous, current, directory):
    compose('stop')
    restore(directory)
    redeploy(previous)
    wait_healthy(current)


def recover():
    journal = STATE / 'pending.json'
    if not journal.exists():
        return
    with journal.open() as stream:
        saved = json.load(stream)
    previous, current, tag, name = (saved[key] for key in ('previous', 'current', 'tag', 'snapshot'))
    if (not re.fullmatch(r'sha256:[a-f0-9]{64}', previous)
            or not re.fullmatch(r'snapshot-[a-z0-9_]+', name)
            or not install.STABLE.fullmatch(current) or not install.STABLE.fullmatch(tag)):
        raise ValueError('Invalid Compose update journal')
    directory = STATE / name
    if not all((directory / file).is_file() for file in ('craftd.db', 'totp.key')):
        raise ValueError('Missing pre-update snapshot')
    try:
        health(tag)
    except (OSError, ValueError):
        rollback(previous, current, directory)
        phase, result = 'rolled_back', 'rolled_back'
    else:
        phase, result = 'done', 'ok'
    now = int(time.time())
    install.write_json('status.json', {
        'phase': phase, 'version': tag, 'result': result, 'started_at': now,
        'updated_at': now, 'error': None,
    })
    journal.unlink()
    shutil.rmtree(directory)


def finish_snapshot(directory):
    (STATE / 'pending.json').unlink(missing_ok=True)
    shutil.rmtree(directory)


def apply(target, _local, phase):
    previous = panel()
    tag = '.'.join(map(str, target))
    current = health()
    if not current or target <= install.version(current):
        raise ValueError('The release must be newer than the running panel')
    phase('verifying')
    if target != install.latest():
        raise ValueError('Only the latest stable release may be installed')
    ref = install.verified_ref(tag)
    phase('snapshot')
    directory = Path(tempfile.mkdtemp(prefix='snapshot-', dir=STATE))
    try:
        compose('stop')
        snapshot(directory)
        write_journal(previous, current, tag, directory)
    except Exception:
        compose('start')
        shutil.rmtree(directory)
        raise
    try:
        phase('deploying')
        redeploy(ref)
        phase('checking')
        wait_healthy(tag)
    except Exception:
        phase('rollback')
        rollback(previous, current, directory)
        phase('rolled_back')
        finish_snapshot(directory)
        raise
    else:
        finish_snapshot(directory)

def installed():
    try:
        panel()
        return install.version(health())
    except (OSError, ValueError, RuntimeError, TypeError, subprocess.SubprocessError, KeyError):
        return None


def main():
    os.umask(0o077)
    install.DATA = DATA
    install.ROOT = STATE
    install.installed = installed
    STATE.mkdir(mode=0o700, exist_ok=True)
    last = None
    while True:
        try:
            recover()
            current = installed()
            if current != last or not (install.update_dir() / 'host.json').exists():
                install.write_marker()
                last = current
            if (install.update_dir() / 'request.json').exists():
                install.apply_request(apply)
        except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
            print(str(error), flush=True)
        time.sleep(3)


if __name__ == '__main__':
    main()
