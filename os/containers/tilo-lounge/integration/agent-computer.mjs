// The computer an agent runs on, as these flows give one: its own home, where
// its commands keep their state and configuration, its own runtime directory,
// and the daemon it runs.
//
// The daemon is started here as the computer's service would run it: a check's
// sandbox has no user service manager to start one, which a real computer has.
// It answers at the runtime directory the commands name, so `tilo login` finds
// it running and starts no service of its own.
import {execFile, spawn} from 'node:child_process';
import {closeSync, existsSync, mkdirSync, openSync} from 'node:fs';
import {dirname, join} from 'node:path';
import {sleep} from '../../../../tools/web/chrome.mjs';

/** How long the daemon may take to open its socket. */
const START_MS = 30_000;

/**
 * The computer kept at `home`, whose commands are `tiloBin`: `{home, env,
 * ready, tilo}`. `vars` are what its commands carry besides the paths (the
 * tool they run under, their log level); `log` is where its daemon writes,
 * `<home>/daemon.log` when none is named.
 *
 * `ready()` starts the daemon once, and resolves when it answers; it rejects
 * with why not when its socket never opens. `tilo(args, {input, timeout})`
 * resolves to how one command ended, as the agent reads it. `stop()` ends the
 * daemon, if it started, so nothing of the computer outlives its flow.
 */
export function agentComputer({home, tiloBin, log = join(home, 'daemon.log'), vars = {}}) {
  mkdirSync(join(home, 'bin'), {recursive: true});
  const runtime = join(home, 'run');
  mkdirSync(runtime, {recursive: true, mode: 0o700});
  const env = {
    PATH: `${join(home, 'bin')}:${process.env.PATH}`,
    // Use the same signed app layer as the workspace host. Keep each
    // computer's home, identity and writable runtime profile separate.
    TILO_APPS_DATA_DIR: process.env.TILO_APPS_DATA_DIR,
    TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE: process.env.TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE,
    TILO_RUNTIME_BUNDLE_DIR: process.env.XDG_DATA_HOME && join(process.env.XDG_DATA_HOME, 'tilo-runtime'),
    HOME: home,
    XDG_STATE_HOME: join(home, 'state'),
    XDG_CONFIG_HOME: join(home, 'config'),
    XDG_RUNTIME_DIR: runtime,
    // A flow's computers share one machine, and a daemon that takes work holds
    // the port its device names: an ephemeral one each, where a fixed port
    // (7703) is held by the first started against the next.
    TILO_DEVICE_PORT: '0',
    ...vars,
  };
  let started = null;
  let daemon = null;
  const ready = () => (started ??= (async () => {
    const written = openSync(log, 'a');
    daemon = spawn(join(dirname(tiloBin), 'tilo-runtime'), [], {
      env, stdio: ['ignore', written, written], detached: true,
    });
    closeSync(written);
    daemon.unref();
    const native = join(runtime, 'tilo', 'native.sock');
    for (let tried = 0; tried < START_MS / 50 && !existsSync(native); tried += 1) await sleep(50);
    if (!existsSync(native)) throw new Error(`the computer's daemon did not start (${log})`);
  })().catch(error => {
    started = null;
    throw error;
  }));
  const tilo = (args, {input, timeout = 180_000} = {}) => new Promise(resolve => {
    const child = execFile(tiloBin, args, {env, timeout, maxBuffer: 1 << 20},
      (error, stdout, stderr) => resolve({code: error ? (error.code ?? 1) : 0, stdout, stderr}));
    if (input !== undefined) child.stdin.end(input);
  });
  const stop = () => daemon?.kill('SIGTERM');
  return {home, env, ready, tilo, stop};
}
