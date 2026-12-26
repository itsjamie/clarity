import { previewInvitation } from './preview-invitation';

const code = '0123456789ab4def8123456789abcdef';
const ask = vi.fn<typeof fetch>();
const answer = (status: number, body: unknown) => ask.mockResolvedValue(new Response(typeof body === 'string' ? body : JSON.stringify(body), { status }));
const refusal = (kind: string) => ({ protocolVersion: 5, code: kind, message: 'No.', requestId: null });

beforeEach(() => vi.stubGlobal('fetch', ask));
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  ask.mockReset();
});
/** What the browser does with a request that is given up. */
const givenUp = (signal: AbortSignal) => new Promise<never>((_, reject) => signal.addEventListener('abort', () => reject(new DOMException('Aborted', 'AbortError'))));

it('asks without the code in an address', async () => {
  answer(200, { id: 'offered', group: 'Weekend crew', members: 5, full: false, from: 'Mara' });
  await expect(previewInvitation(code)).resolves.toEqual({ kind: 'offered', offer: { id: 'offered', group: 'Weekend crew', members: 5, full: false, from: 'Mara' } });
  const [url, options] = ask.mock.calls[0]!;
  expect(url).toBe('/api/v1/groups/invitation');
  expect(options).toMatchObject({ method: 'POST', cache: 'no-store', body: JSON.stringify({ code }) });
});

it('tells a code that no longer works from a server that is too old to say', async () => {
  answer(404, refusal('invitation_not_found'));
  await expect(previewInvitation(code)).resolves.toEqual({ kind: 'gone' });
  answer(404, refusal('invalid_message'));
  await expect(previewInvitation(code)).resolves.toEqual({ kind: 'offered', offer: {} });
});

it('waits 15 seconds for a network that swallows the question or half of the answer', async () => {
  const half = (signal: AbortSignal) => Promise.resolve({ ok: true, status: 200, json: () => givenUp(signal) } as unknown as Response);
  for (const swallow of [givenUp, half]) {
    vi.useFakeTimers();
    ask.mockImplementation((_, options) => swallow(options!.signal!));
    const found = vi.fn();
    void previewInvitation(code).then(found);
    await vi.advanceTimersByTimeAsync(14_999);
    expect(found).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(found).toHaveBeenCalledExactlyOnceWith({ kind: 'unreached', why: 'offline' });
  }
});

it('says why there was no answer', async () => {
  ask.mockRejectedValue(new TypeError('Failed to fetch'));
  await expect(previewInvitation(code)).resolves.toEqual({ kind: 'unreached', why: 'offline' });
  answer(429, refusal('rate_limited'));
  await expect(previewInvitation(code)).resolves.toEqual({ kind: 'unreached', why: 'busy' });
  // A proxy answers with a page of its own, or something else answers.
  answer(502, '<h1>Bad gateway</h1>');
  await expect(previewInvitation(code)).resolves.toEqual({ kind: 'unreached', why: 'busy' });
  answer(200, { group: 7 });
  await expect(previewInvitation(code)).resolves.toEqual({ kind: 'unreached', why: 'busy' });
});
