/** Priority hints are optional. Retry with a fresh transaction when a
 * browser rejects them, and keep the track live even without rate control. */
export async function applyAudioPriority(sender: RTCRtpSender, maxBitrate: number): Promise<boolean> {
  for (const priority of [true, false]) {
    try {
      const parameters = sender.getParameters();
      if (parameters.encodings.length === 0) parameters.encodings = [{}];
      const encoding = parameters.encodings[0];
      if (!encoding) return false;
      encoding.maxBitrate = maxBitrate;
      if (priority) Object.assign(encoding, { priority: 'high', networkPriority: 'high' });
      await sender.setParameters(parameters);
      return true;
    } catch {
      // Unsupported parameters or a concurrent renegotiation.
    }
  }
  return false;
}
