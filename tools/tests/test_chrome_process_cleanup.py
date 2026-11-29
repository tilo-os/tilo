"""Chromium fixture cleanup must own live writers, not only its root process."""
import json
import os
from pathlib import Path
import select
import shutil
import signal
import subprocess
import tempfile
import time
import unittest
from hang import HANG_BOUND


REPO = Path(__file__).resolve().parents[2]

# How long the supervisor gets to stop a browser whose test process was killed
# and remove its profile: it asks for TERM, then KILLs, then reaps every owned
# writer. Only a regression makes this wait long; HANG_BOUND stays the guard
# for waits on a host under load.
ORPHAN_BOUND = min(HANG_BOUND, 10)

BROWSER = r'''#!/usr/bin/env python3
import json, os, pathlib, signal, sys, time
root = pathlib.Path(__file__).parent
profile = pathlib.Path(next(a.split('=', 1)[1] for a in sys.argv if a.startswith('--user-data-dir=')))
(root / 'profile').write_text(str(profile))
(profile / 'Default').mkdir(exist_ok=True)
def identity():
    fields = pathlib.Path('/proc/self/stat').read_text().rsplit(')', 1)[1].split()
    return {'pid': os.getpid(), 'birth': fields[19]}
(root / 'root-process.json').write_text(json.dumps(identity()))
writer = os.fork()
if writer == 0:
    os.setsid()
    (root / 'writer-process.json').write_text(json.dumps(identity()))
    def stop(*_args):
        (root / 'writer-closed').touch()
        sys.exit(0)
    signal.signal(signal.SIGTERM, stop)
    (root / 'writer-ready').touch()
    while True:
        if not profile.exists():
            (root / 'early-removal').touch()
        else:
            directory = profile / 'Default'
            directory.mkdir(exist_ok=True)
            (directory / 'heartbeat').write_text('owned writer')
        time.sleep(.005)
while not (root / 'writer-ready').exists():
    time.sleep(.005)
print('DevTools listening on ws://fixture' + str(root), file=sys.stderr, flush=True)
def stop_root(*_args):
    (root / 'root-closed').touch()
    sys.exit(0)
if (root / 'stall-close').exists():
    signal.signal(signal.SIGTERM, stop_root)
while (root / 'stall-close').exists() or not (root / 'close-request').exists():
    time.sleep(.005)
(root / 'root-closed').touch()
sys.exit(7 if (root / 'fail-root').exists() else 0)
'''

CLIENT = r'''
import {existsSync, readFileSync, writeFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';
class FixtureSocket extends EventTarget {
  constructor(endpoint) {
    super();
    this.root = new URL(endpoint).pathname;
    this.readyState = 1;
    globalThis.__fixtureSocket = this;
    queueMicrotask(() => this.dispatchEvent(new Event('open')));
  }
  send(encoded) {
    const message = JSON.parse(encoded);
    // Anything but the close is a request this fixture leaves unanswered, as a
    // browser that stopped does.
    if (message.method !== 'Browser.close') return;
    writeFileSync(this.root + '/close-request', 'requested');
    if (existsSync(this.root + '/no-close-reply')) return;
    queueMicrotask(() => this.dispatchEvent(new MessageEvent('message', {
      data: JSON.stringify({id: message.id, result: {}}),
    })));
  }
  close() {}
}
globalThis.WebSocket = FixtureSocket;
const {launch} = await import(pathToFileURL(process.env.FIXTURE_HELPER));
const roots = JSON.parse(process.env.FIXTURE_ROOTS);
if (process.env.FIXTURE_MODE === 'wait') {
  // A test that has launched its browser and then hangs: what a killed run
  // looks like from the browser's side.
  process.env.CHROME = roots[0] + '/fake-chrome';
  await launch();
  writeFileSync(process.env.FIXTURE_READY, 'ready');
  setInterval(() => {}, 1000);
} else if (process.env.FIXTURE_MODE === 'closed') {
  // A connection that ends with a command still unanswered, and a command asked
  // after it: both must be refused, by name, instead of waiting for ever (a
  // driver left waiting dies as an unsettled top-level await that names
  // neither the command nor the target).
  process.env.CHROME = roots[0] + '/fake-chrome';
  const browser = await launch();
  const waiting = browser.send('Page.captureScreenshot', {format: 'png'});
  globalThis.__fixtureSocket.dispatchEvent(new Event('close'));
  let refused = null;
  try { await waiting; } catch (error) { refused = String(error.message ?? error); }
  let after = null;
  try { await browser.send('Page.bringToFront', {}, 'a-session'); } catch (error) { after = String(error.message ?? error); }
  console.log(JSON.stringify({refused, after, outstanding: browser.outstanding()}));
  process.exit(0);
} else {
const browsers = [];
for (const root of roots) {
  process.env.CHROME = root + '/fake-chrome';
  browsers.push(await launch());
}
// The writer is closed once it is gone, whether it handled TERM in time or
// a loaded runner left the supervisor to KILL it.
const writerRunning = root => {
  const {pid, birth} = JSON.parse(readFileSync(root + '/writer-process.json', 'utf8'));
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, 'utf8');
    const fields = stat.slice(stat.lastIndexOf(')') + 1).trim().split(/\s+/);
    return fields[19] === birth && fields[0] !== 'Z';
  } catch { return false; }
};
const facts = root => ({
  writerClosed: existsSync(root + '/writer-closed') || !writerRunning(root),
  rootClosed: existsSync(root + '/root-closed'),
  earlyRemoval: existsSync(root + '/early-removal'),
  profileExists: existsSync(readFileSync(root + '/profile', 'utf8')),
});
let closeError = null;
try { await browsers[0].close(); } catch (error) { closeError = String(error); }
const first = facts(roots[0]);
let independent = null;
if (browsers.length > 1) {
  independent = facts(roots[1]);
  await browsers[1].close();
}
console.log(JSON.stringify({first, independent, closeError}));
process.exit(0);
}
'''


class ChromeProcessCleanup(unittest.TestCase):
    def setUp(self):
        if shutil.which('node') is None:
            self.skipTest('the Chromium lifecycle fixture runs under Node.js, which is not installed here')

    def fixture(self, root):
        root.mkdir()
        executable = root / 'fake-chrome'
        executable.write_text(BROWSER)
        executable.chmod(0o755)

    def wait_until(self, condition, message, bound):
        deadline = time.monotonic() + bound
        while not condition():
            self.assertLess(time.monotonic(), deadline, message)
            time.sleep(.02)

    @staticmethod
    def identity_running(record):
        """Whether the fixture process `record` names is still there: its pid
        alone says nothing once another process can have reused it."""
        if not record.exists():
            return False
        identity = json.loads(record.read_text())
        try:
            fields = Path(f'/proc/{identity["pid"]}/stat').read_text().rsplit(')', 1)[1].split()
        except (FileNotFoundError, ProcessLookupError):
            return False
        return fields[19] == identity['birth'] and fields[0] != 'Z'

    @staticmethod
    def stop_owned_fixture(root, homes=()):
        # Failed baseline cleanup can orphan this exact synthetic writer.
        # Bind its recorded start time and private executable before signalling.
        for name in ('writer-process.json', 'root-process.json'):
            record = root / name
            if not record.exists():
                continue
            identity = json.loads(record.read_text())
            pid = identity['pid']
            try:
                descriptor = os.pidfd_open(pid)
            except ProcessLookupError:
                continue
            try:
                fields = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()
                if fields[0] == 'Z':
                    # Exited and waiting for its parent to reap it: an ended
                    # process reads an empty cmdline, and there is nothing to
                    # stop.
                    continue
                arguments = Path(f'/proc/{pid}/cmdline').read_bytes().split(b'\0')
                # The recorded fixture is gone and its pid now names something
                # else — on a loaded node a pid is reused at once. Nothing of
                # ours is left to stop, and signalling what inherited the pid
                # is exactly what this guard exists to prevent: leave it be.
                if fields[19] != identity['birth'] or os.fsencode(root / 'fake-chrome') not in arguments:
                    continue
                signal.pidfd_send_signal(descriptor, signal.SIGTERM)
                if not select.select([descriptor], [], [], HANG_BOUND)[0]:
                    raise AssertionError('the exact fixture writer did not stop')
            except (FileNotFoundError, ProcessLookupError):
                pass
            finally:
                os.close(descriptor)
        record = root / 'profile'
        if record.exists():
            profile = Path(record.read_text())
            # Where chrome.mjs may keep a throwaway profile, plus the runtime
            # directory this run gave it.
            homes = {Path('/dev/shm'), Path(tempfile.gettempdir()), *homes}
            if os.environ.get('XDG_RUNTIME_DIR'):
                homes.add(Path(os.environ['XDG_RUNTIME_DIR']))
            if profile.parent not in homes or not profile.name.startswith('tilo-chrome-'):
                raise AssertionError('refuse deleting an unidentified profile')
            if profile.exists():
                try:
                    shutil.rmtree(profile)
                except FileNotFoundError:
                    # chrome.mjs removes its own throwaway profile as the
                    # browser closes, and it can be mid-way through that as
                    # this runs: the profile leaving under the walk is that
                    # cleanup, not a profile left behind.
                    if profile.exists():
                        raise

    def fixture_facts(self, *, independent=False, root_failure=False, stalled_close=False, close_reply=False, mode=None):
        with tempfile.TemporaryDirectory(prefix='tilo-chrome-lifecycle-') as temporary:
            root = Path(temporary)
            roots = [root / 'first']
            if independent:
                roots.append(root / 'second')
            for directory in roots:
                self.fixture(directory)
            if stalled_close:
                (roots[0] / 'stall-close').touch()
                if not close_reply:
                    (roots[0] / 'no-close-reply').touch()
            if root_failure:
                (roots[0] / 'fail-root').touch()
            script = root / 'client.mjs'
            script.write_text(CLIENT)
            environment = dict(os.environ, FIXTURE_ROOTS=json.dumps([str(p) for p in roots]),
                               FIXTURE_HELPER=str(REPO / 'tools/web/chrome.mjs'))
            if mode:
                environment['FIXTURE_MODE'] = mode
            try:
                process = subprocess.run(['node', str(script)], cwd=REPO, env=environment,
                                         capture_output=True, text=True, timeout=HANG_BOUND)
                self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
                return json.loads(process.stdout)
            finally:
                for directory in roots:
                    self.stop_owned_fixture(directory)

    def test_detached_writer_exits_before_profile_removal(self):
        result = self.fixture_facts()
        self.assertIsNone(result['closeError'], result)
        self.assertTrue(result['first']['rootClosed'], result)
        self.assertTrue(result['first']['writerClosed'], result)
        self.assertFalse(result['first']['earlyRemoval'], result)
        self.assertFalse(result['first']['profileExists'], result)

    def test_a_closed_connection_refuses_its_commands_by_name(self):
        """The browser's connection ending leaves nothing pending: the command
        waiting on it and the one asked after it both fail, naming the method
        and the target. A command left pending ends a driver as an unsettled
        top-level await, which names neither."""
        result = self.fixture_facts(mode='closed')
        self.assertIn('Page.captureScreenshot', result['refused'], result)
        self.assertIn('closed', result['refused'], result)
        self.assertIn('Page.bringToFront', result['after'], result)
        self.assertIn('a-session', result['after'], result)
        self.assertEqual(result['outstanding'], [], result)

    def test_closing_one_browser_keeps_an_independent_browser_live(self):
        result = self.fixture_facts(independent=True)
        self.assertIsNone(result['closeError'], result)
        self.assertTrue(result['first']['writerClosed'], result)
        self.assertFalse(result['independent']['rootClosed'], result)
        self.assertFalse(result['independent']['writerClosed'], result)
        self.assertTrue(result['independent']['profileExists'], result)

    def test_stalled_cdp_close_stops_owned_writers_within_original_deadline(self):
        result = self.fixture_facts(stalled_close=True, independent=True)
        # A close that outlived its own deadline reports a timeout here.
        self.assertIsNone(result['closeError'], result)
        self.assertTrue(result['first']['rootClosed'], result)
        self.assertTrue(result['first']['writerClosed'], result)
        self.assertFalse(result['first']['earlyRemoval'], result)
        self.assertFalse(result['first']['profileExists'], result)
        self.assertFalse(result['independent']['rootClosed'], result)
        self.assertFalse(result['independent']['writerClosed'], result)
        self.assertTrue(result['independent']['profileExists'], result)

    def test_acknowledged_close_still_waits_for_owned_processes(self):
        result = self.fixture_facts(stalled_close=True, close_reply=True)
        self.assertIsNone(result['closeError'], result)
        self.assertTrue(result['first']['rootClosed'], result)
        self.assertTrue(result['first']['writerClosed'], result)
        self.assertFalse(result['first']['earlyRemoval'], result)
        self.assertFalse(result['first']['profileExists'], result)

    def test_abnormal_owned_exit_preserves_the_profile_and_fails(self):
        result = self.fixture_facts(root_failure=True)
        self.assertIsNotNone(result['closeError'], result)
        self.assertTrue(result['first']['writerClosed'], result)
        self.assertFalse(result['first']['earlyRemoval'], result)
        self.assertTrue(result['first']['profileExists'], result)

    def test_killed_test_process_takes_its_browser_and_profile(self):
        with tempfile.TemporaryDirectory(prefix='tilo-chrome-orphan-') as temporary:
            root = Path(temporary) / 'fixture'
            self.fixture(root)
            # A browser which keeps running until it is asked to stop: what a
            # killed test leaves rendering, at full tilt, for ever.
            (root / 'stall-close').touch()
            ready = root / 'ready'
            script = root / 'client.mjs'
            script.write_text(CLIENT)
            environment = dict(os.environ, FIXTURE_MODE='wait', FIXTURE_READY=str(ready),
                               FIXTURE_HELPER=str(REPO / 'tools/web/chrome.mjs'),
                               FIXTURE_ROOTS=json.dumps([str(root)]))
            client = subprocess.Popen(['node', str(script)], cwd=REPO, env=environment,
                                      stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
            try:
                self.wait_until(ready.exists, 'the fixture browser did not start', HANG_BOUND)
                profile = Path((root / 'profile').read_text())
                self.assertTrue(self.identity_running(root / 'root-process.json'), profile)
                client.send_signal(signal.SIGTERM)  # the recorded pid, and nothing else
                self.wait_until(lambda: not self.identity_running(root / 'root-process.json')
                                and not self.identity_running(root / 'writer-process.json')
                                and not profile.exists(),
                                'the killed run left its browser or its profile behind', ORPHAN_BOUND)
            finally:
                if client.poll() is None:
                    client.kill()
                client.wait()
                client.stderr.close()
                self.stop_owned_fixture(root)

    def test_launch_removes_profiles_whose_browser_is_gone(self):
        with tempfile.TemporaryDirectory(prefix='tilo-chrome-sweep-') as temporary:
            home = Path(temporary)
            stale = home / 'tilo-chrome-stale'
            live = home / 'tilo-chrome-live'
            # chrome.mjs marks every profile it makes and sweeps only marked ones: the shared
            # throwaway directory also holds another launcher's start-up queue, which carries
            # this prefix and is not the sweep's to remove.
            unmarked = home / 'tilo-chrome-shared'
            for directory in (stale, live):
                (directory / 'Default').mkdir(parents=True)
                (directory / '.tilo-chrome-profile').write_text('')
            (unmarked / 'Default').mkdir(parents=True)
            gone = subprocess.Popen(['true'])
            gone.wait()
            host = os.uname().nodename
            (stale / 'SingletonLock').symlink_to(f'{host}-{gone.pid}')
            (live / 'SingletonLock').symlink_to(f'{host}-{os.getpid()}')
            root = home / 'fixture'
            self.fixture(root)
            script = home / 'client.mjs'
            script.write_text(CLIENT)
            # chrome.mjs keeps its throwaway profiles where the host has memory
            # for them, and sweeps every one of those places.
            environment = dict(os.environ, CHROME=str(root / 'fake-chrome'), XDG_RUNTIME_DIR=str(home),
                               FIXTURE_HELPER=str(REPO / 'tools/web/chrome.mjs'),
                               FIXTURE_ROOTS=json.dumps([str(root)]))
            try:
                process = subprocess.run(['node', str(script)], cwd=REPO, env=environment,
                                         capture_output=True, text=True, timeout=HANG_BOUND)
                self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
                self.assertFalse(stale.exists(), 'a profile whose browser is gone must not stay')
                self.assertTrue(live.exists(), 'a profile whose browser is running must stay')
                self.assertTrue(unmarked.exists(), 'an unmarked directory in the shared place must stay')
            finally:
                self.stop_owned_fixture(root, homes=(home,))
                shutil.rmtree(live, ignore_errors=True)
                shutil.rmtree(unmarked, ignore_errors=True)


if __name__ == '__main__':
    unittest.main()
