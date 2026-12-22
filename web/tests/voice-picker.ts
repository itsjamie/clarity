import { spawn, type ChildProcess } from 'node:child_process';
import { once } from 'node:events';
import { copyFile, mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

// Two separately named WASAPI processes. Only the music process owns
// the test window. Keep subprocess cleanup independent of peer teardown.
export async function withPickerApps(tag: string, run: () => Promise<void>) {
  const root = process.env.GSTREAMER_1_0_ROOT_MSVC_X86_64;
  if (process.platform !== 'win32' || !root || !/^[a-f0-9]{16}$/u.test(tag)) {
    throw new Error('Windows with MSVC GStreamer is required for the picker lab');
  }
  const dir = await mkdtemp(join(tmpdir(), 'clarity-picker-'));
  const children: ChildProcess[] = [];
  try {
    for (const music of [false, true]) {
      const executable = join(dir, (music ? 'Music' : 'Clarity') + tag + '.exe');
      await copyFile(join(root, 'bin', 'gst-launch-1.0.exe'), executable);
      // Bound both sources even if the test worker is interrupted.
      const child = spawn(executable, [
        '-q', 'audiotestsrc', 'is-live=true', 'num-buffers=2400', 'volume=0.05', music ? 'freq=880' : 'freq=1520',
        '!', 'audioconvert', '!', 'wasapi2sink',
        ...(music ? ['videotestsrc', 'is-live=true', 'num-buffers=1500', 'pattern=ball', '!', 'video/x-raw,width=640,height=360',
          '!', 'videoconvert', '!', 'd3d11videosink'] : []),
      ], { windowsHide: !music, stdio: 'ignore' });
      children.push(child);
      await once(child, 'spawn');
    }
    await run();
    if (children.some(child => child.exitCode !== null || child.signalCode !== null)) {
      throw new Error('A playback process exited during the isolation check');
    }
  } finally {
    await Promise.all(children.map(async child => {
      if (!child.pid || child.exitCode !== null || child.signalCode !== null) return;
      const exited = once(child, 'exit');
      child.kill();
      await exited;
    }));
    await rm(dir, { recursive: true, maxRetries: 5 });
  }
}
