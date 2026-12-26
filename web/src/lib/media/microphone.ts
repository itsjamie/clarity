/** Opens the microphone that someone chose, with the cleanup they chose. */
export function openMicrophone({ input, processing }: { readonly input: string; readonly processing: MediaTrackConstraints }) {
  return navigator.mediaDevices.getUserMedia({ audio: { deviceId: input ? { exact: input } : undefined, channelCount: 1, ...processing }, video: false });
}

/** Without the cleanup some devices have two channels, whatever one asks for. A
 * voice is often only on one of them, and would come from one side. */
export function mono(stream: MediaStream, context: AudioContext) {
  if ((stream.getAudioTracks()[0]!.getSettings().channelCount ?? 1) < 2) return stream;
  const mixed = new MediaStreamAudioDestinationNode(context, { channelCount: 1 });
  context.createMediaStreamSource(stream).connect(mixed);
  return mixed.stream;
}

/** Why it did not open, and what helps. */
export function microphoneProblem(error: unknown, chosen: boolean) {
  switch ((error as { name?: unknown } | undefined)?.name) {
    case 'NotAllowedError': return 'Your browser blocks the microphone. Allow it for this site, then try again.';
    case 'NotFoundError': case 'OverconstrainedError': return chosen
      ? 'The microphone you chose isn’t connected. Connect it, or choose another one in the settings.'
      : 'No microphone is connected. Connect one, then try again.';
    default: return 'Your microphone isn’t working. Try again, or choose another one in the settings.';
  }
}
