// SPDX-License-Identifier: MIT OR Apache-2.0

// The system one scenario runs on: its own bus, BlueZ mock, PipeWire,
// WirePlumber, two speakers and backend, with an empty state directory. Nothing
// is shared between two scenarios, so their order never matters.

import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, openSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test as base } from '@playwright/test';

const STACK = '/e2e/stack';
const ADAPTER = 'hci0';
const START_BOUND = 15_000;

export const URL = 'https://127.0.0.1:4000';

/** One second of a recording: 48 kHz, two channels. */
const ONE_SECOND = 48_000 * 2;
/** Far above silence and far below the test tone, whose peak is 8192. */
const LOUD = 1_000;

const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

type Process = { name: string; child: ChildProcess; log: string; failure?: string };

/**
 * The processes of one scenario. Each logs to a file of its own under `logs`,
 * and a wait that fails names the part that is missing, with the end of its log.
 */
class Processes {
  readonly env: NodeJS.ProcessEnv;
  private readonly started: Process[] = [];

  constructor(
    private readonly logs: string,
    readonly home: string,
  ) {
    const bin = join(home, 'bin');
    mkdirSync(bin);
    // The backend finds `librespot` through PATH and only needs it to stay up.
    writeFileSync(join(bin, 'librespot'), '#!/bin/sh\nexec sleep infinity\n');
    chmodSync(join(bin, 'librespot'), 0o755);
    this.env = {
      PATH: `${bin}:${process.env.PATH}`,
      HOME: home,
      XDG_RUNTIME_DIR: home,
      DBUS_SYSTEM_BUS_ADDRESS: `unix:path=${join(home, 'system-bus')}`,
    };
  }

  start(name: string, command: string, args: string[]): Process {
    const log = join(this.logs, `${name}.log`);
    const output = openSync(log, 'a');
    const child = spawn(command, args, { env: this.env, stdio: ['ignore', output, output] });
    const started: Process = { name, child, log };
    child.on('error', (error) => (started.failure = error.message));
    child.on('exit', (code, signal) => (started.failure ??= `it exited (${code ?? signal})`));
    this.started.push(started);
    return started;
  }

  /** Waits until `ready` answers true, or `part` stops, or START_BOUND passes. */
  async until(part: Process, what: string, ready: () => boolean): Promise<void> {
    const deadline = Date.now() + START_BOUND;
    while (Date.now() < deadline) {
      if (part.failure) break;
      if (ready()) return;
      await pause(50);
    }
    const reason = part.failure ?? `nothing after ${START_BOUND / 1000} s`;
    const tail = readFileSync(part.log, 'utf8').split('\n').slice(-15).join('\n');
    throw new Error(`e2e stack: ${part.name}: ${what}: ${reason}\n${tail}`);
  }

  /** What `command` prints, or an empty string when it fails. */
  ask(command: string, args: string[]): string {
    try {
      return execFileSync(command, args, {
        env: this.env,
        stdio: ['ignore', 'pipe', 'ignore'],
        maxBuffer: 1 << 26,
      }).toString();
    } catch {
      return '';
    }
  }

  async stop(part: Process, signal: NodeJS.Signals = 'SIGTERM'): Promise<void> {
    if (part.child.exitCode !== null || part.child.signalCode !== null || !part.child.pid) return;
    const exited = new Promise<void>((resolve) => part.child.once('exit', () => resolve()));
    part.child.kill(signal);
    const stubborn = setTimeout(() => part.child.kill('SIGKILL'), 5_000);
    await exited;
    clearTimeout(stubborn);
  }

  async stopAll(): Promise<void> {
    for (const part of [...this.started].reverse()) await this.stop(part);
  }
}

/** Calls the BlueZ mock's control interface. */
function bluez(processes: Processes, method: string, ...args: string[]): string {
  return processes.ask('gdbus', [
    'call', '--system', '--dest', 'org.bluez', '--object-path', '/org/bluez',
    '--method', `org.bluez.Mock.${method}`, ...args,
  ]);
}

/**
 * A fake speaker: a BlueZ device, and the sink PipeWire would create for it.
 * That sink is a loopback into the speaker's "ear", because the backend ignores
 * a bare null sink it does not own.
 */
export class Speaker {
  private sink?: Process;

  constructor(
    private readonly processes: Processes,
    readonly name: string,
    readonly address: string,
    readonly ear: string,
  ) {}

  /** In reach of the PC: BlueZ can connect it, and its sink exists. */
  async switchOn(): Promise<void> {
    bluez(this.processes, 'SetPower', ADAPTER, this.address, 'true');
    const output = `${this.ear}_feed`;
    this.sink = this.processes.start(`speaker-${this.ear}`, 'pw-loopback', [
      '--capture-props',
      `{ node.name = "bluez_output.${this.address.replaceAll(':', '_')}.1" media.class = Audio/Sink audio.position = [ FL FR ] }`,
      '--playback-props',
      `{ node.name = "${output}" target.object = "${this.ear}" node.dont-reconnect = true audio.position = [ FL FR ] }`,
    ]);
    // Only WirePlumber creates this link.
    await this.processes.until(this.sink, 'its sink is not linked by WirePlumber', () =>
      this.processes.ask('pw-link', ['--links', '--output', output]).includes(`${this.ear}:`),
    );
  }

  /** Out of reach, as when it is powered off: no link, no sink. */
  async switchOff(): Promise<void> {
    bluez(this.processes, 'SetPower', ADAPTER, this.address, 'false');
    if (this.sink) await this.processes.stop(this.sink);
  }
}

/** A recording in progress of what one speaker receives. */
class Ear {
  private readonly file: string;
  private readonly recorder: Process;

  constructor(
    private readonly processes: Processes,
    readonly speaker: Speaker,
    logs: string,
  ) {
    this.file = join(logs, `${speaker.ear}.wav`);
    this.recorder = processes.start(`recorder-${speaker.ear}`, 'pw-record', [
      '--target', speaker.ear, '-P', '{ stream.capture.sink = true }',
      '--rate', '48000', '--channels', '2', '--format', 's16', this.file,
    ]);
  }

  /** The samples received so far: how many, and the loudest. */
  heard(): { samples: number; peak: number } {
    let sound: Buffer;
    try {
      sound = readFileSync(this.file).subarray(44);
    } catch {
      return { samples: 0, peak: 0 };
    }
    let peak = 0;
    for (let at = 0; at + 1 < sound.length; at += 2) peak = Math.max(peak, Math.abs(sound.readInt16LE(at)));
    return { samples: Math.floor(sound.length / 2), peak };
  }

  /** Records `samples` more than `from`. */
  async reach(samples: number): Promise<void> {
    await this.processes.until(this.recorder, `no sound recorded from ${this.speaker.ear}`, () => this.heard().samples >= samples);
  }

  async loud(): Promise<boolean> {
    const deadline = Date.now() + 10_000;
    while (Date.now() < deadline) {
      if (this.heard().peak >= LOUD) return true;
      await pause(100);
    }
    return false;
  }

  stop(): Promise<void> {
    return this.processes.stop(this.recorder, 'SIGINT');
  }
}

export class Stack {
  readonly jbl: Speaker;
  readonly second: Speaker;
  private backend?: Process;

  constructor(
    private readonly processes: Processes,
    private readonly logs: string,
  ) {
    this.jbl = new Speaker(processes, 'JBL Test', 'AA:BB:CC:00:00:01', 'ear_jbl');
    this.second = new Speaker(processes, 'Second', 'AA:BB:CC:00:00:02', 'ear_second');
  }

  async start(): Promise<void> {
    const { processes } = this;
    const bus = processes.start('bus', 'dbus-daemon', [
      `--config-file=${STACK}/bus.conf`, '--nofork', `--address=${processes.env.DBUS_SYSTEM_BUS_ADDRESS}`,
    ]);
    await processes.until(bus, 'the system bus does not answer', () =>
      processes.ask('gdbus', ['call', '--system', '--dest', 'org.freedesktop.DBus', '--object-path', '/', '--method', 'org.freedesktop.DBus.GetId']) !== '',
    );

    const mock = processes.start('bluez', 'python3', ['-m', 'dbusmock', '--system', '--template', `${STACK}/bluez.py`]);
    await processes.until(mock, 'the BlueZ mock does not answer', () => bluez(processes, 'AddAdapter', ADAPTER, 'e2e') !== '');
    for (const speaker of [this.jbl, this.second]) bluez(processes, 'AddDevice', ADAPTER, speaker.address, speaker.name);
    // One speaker the PC knows, one it has yet to bond with.
    bluez(processes, 'PairDevice', ADAPTER, this.jbl.address);

    const pipewire = processes.start('pipewire', 'pipewire', ['-c', `${STACK}/pipewire.conf`]);
    await processes.until(pipewire, 'PipeWire does not answer', () => processes.ask('pw-dump', []).includes(this.second.ear));
    const wireplumber = processes.start('wireplumber', 'wireplumber', []);
    await processes.until(wireplumber, 'WirePlumber is not connected to PipeWire', () => processes.ask('pw-dump', []).includes('"WirePlumber"'));

    await this.jbl.switchOn();
    await this.second.switchOn();
    await this.startBackend({ pairing: true });
  }

  async startBackend({ pairing }: { pairing: boolean }): Promise<void> {
    this.backend = this.processes.start('backend', 'blue2th-server', [
      '--bind', '127.0.0.1:4000', '--web-ui', '/web', ...(pairing ? ['--pair'] : []),
    ]);
    await this.processes.until(this.backend, 'the backend does not answer /health', () =>
      this.processes.ask('curl', ['--silent', '--insecure', '--fail', `${URL}/health`]) !== '',
    );
  }

  async stopBackend(): Promise<void> {
    if (this.backend) await this.processes.stop(this.backend);
  }

  /** The pairing code the backend printed for its user. */
  pairingCode(): string {
    const code = readFileSync(join(this.logs, 'backend.log'), 'utf8').match(/type this pairing code in .*: ([A-Z0-9]{6})/)?.[1];
    if (!code) throw new Error('e2e stack: the backend printed no pairing code');
    return code;
  }

  /**
   * Which speakers the test tone reaches once `play` ran. Both are recorded
   * before it and for a full second after the tone was heard: a speaker counts
   * as silent only on sound that was really recorded, since an empty recording
   * has a peak of 0 too.
   */
  async speakersReachedBy(play: () => Promise<void>): Promise<string[]> {
    const ears = [this.jbl, this.second].map((speaker) => new Ear(this.processes, speaker, this.logs));
    try {
      for (const ear of ears) await ear.reach(1);
      await play();
      await Promise.any(ears.map(async (ear) => (await ear.loud()) || Promise.reject())).catch(() => undefined);
      for (const ear of ears) await ear.reach(ear.heard().samples + ONE_SECOND);
      return ears.filter((ear) => ear.heard().peak >= LOUD).map((ear) => ear.speaker.name);
    } finally {
      for (const ear of ears) await ear.stop();
    }
  }
}

export const test = base.extend<{ stack: Stack }>({
  stack: async ({}, use, testInfo) => {
    // Kept by Playwright when the scenario fails, next to its trace.
    const logs = testInfo.outputPath('stack');
    mkdirSync(logs, { recursive: true });
    const processes = new Processes(logs, mkdtempSync('/run/e2e-'));
    const stack = new Stack(processes, logs);
    try {
      await stack.start();
      await use(stack);
    } finally {
      await processes.stopAll();
    }
  },
});

export { expect } from '@playwright/test';
