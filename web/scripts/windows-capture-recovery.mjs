// Companion to the interactive Windows presenter integration test. Stdout is its control channel.
import { chromium } from '@playwright/test';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createInterface } from 'node:readline';

const children = [];
async function openWindow(color) {
  const command = `
    $ErrorActionPreference='Stop'
    Add-Type -AssemblyName System.Windows.Forms
    $form = New-Object Windows.Forms.Form
    $form.Text = 'Clarity recovery fixture ${color}'
    $form.BackColor = [Drawing.Color]::${color}
    $label = New-Object Windows.Forms.Label
    $form.Controls.Add($label)
    $timer = New-Object Windows.Forms.Timer
    $timer.Interval = 80
    $timer.Add_Tick({
      if (!(Get-Process -Id ${process.pid} -ErrorAction SilentlyContinue)) { $form.Close(); return }
      $label.Text = [DateTime]::UtcNow.ToString('ss.fff')
    })
    $timer.Start()
    $form.Add_Shown({ [Console]::WriteLine($form.Handle.ToInt64()); [Console]::Out.Flush() })
    [Windows.Forms.Application]::Run($form)
  `;
  const child = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-WindowStyle', 'Hidden', '-Command', command],
    { stdio: ['ignore', 'pipe', 'inherit'] });
  children.push(child);
  const lines = createInterface({ input: child.stdout });
  const timeout = setTimeout(() => child.kill(), 15000);
  try {
    const [hwnd] = await Promise.race([once(lines, 'line'), once(child, 'exit').then(() => { throw new Error('Fixture exited'); })]);
    if (!/^\d+$/.test(hwnd)) throw new Error('Invalid fixture HWND');
    console.log(hwnd);
  } finally { clearTimeout(timeout); lines.close(); }
  return child;
}
const browser = await chromium.launch({ channel: 'msedge' });
try {
  const first = await openWindow('Red');
  const page = await browser.newPage();
  await page.addInitScript(() => {
    window.testPeers = [];
    window.RTCPeerConnection = class extends RTCPeerConnection {
      constructor(...args) { super(...args); window.testPeers.push(this); }
    };
  });
  await page.goto(process.env.CLARITY_TEST_INVITE);
  async function expectColor(color) {
    await page.waitForFunction(expected => {
      const video = document.querySelector('video');
      if (!video || video.readyState < 2) return false;
      const ctx = document.createElement('canvas').getContext('2d');
      ctx.drawImage(video, 0, 0, 1, 1);
      const [r, g, b] = ctx.getImageData(0, 0, 1, 1).data;
      return expected === 'red' ? r > 170 && g < 70 && b < 70 : b > 170 && r < 70 && g < 70;
    }, color, { timeout: 25000 }).catch(async error => {
      const debug = await page.evaluate(() => {
        const video = document.querySelector('video');
        const ctx = document.createElement('canvas').getContext('2d');
        if (video?.readyState >= 2) ctx.drawImage(video, 0, 0, 1, 1);
        return { title: document.title, status: document.querySelector('h1')?.textContent,
          dimensions: [video?.videoWidth, video?.videoHeight], rgb: [...ctx.getImageData(0,0,1,1).data],
          peers: window.testPeers.map(peer => peer.connectionState) };
      });
      throw new Error('Waiting for ' + color + ' window: ' + JSON.stringify(debug), { cause: error });
    });
  }
  await expectColor('red');
  await page.evaluate(() => { window.originalPeer = window.testPeers.find(p => p.connectionState === 'connected'); });
  first.kill();
  await page.getByRole('heading', { name: 'Waiting for the presenter to share' }).waitFor({ timeout: 20000 });
  await openWindow('Blue');
  await expectColor('blue');
  if (!await page.evaluate(() => window.testPeers.length === 1 && window.originalPeer?.connectionState === 'connected')) {
    throw new Error('Viewer connection changed during recovery.');
  }
} finally {
  for (const child of children) if (child.exitCode === null && !child.killed) child.kill();
  await browser.close();
}
