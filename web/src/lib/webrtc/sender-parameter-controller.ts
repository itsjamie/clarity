import type { EncodingProfile } from './profiles';

export interface SenderParameterResult {
  applied: Array<'maxBitrate' | 'maxFramerate' | 'scaleResolutionDownBy'>;
  unsupported: Array<'maxBitrate' | 'maxFramerate' | 'scaleResolutionDownBy'>;
}

type EncodingKey = SenderParameterResult['applied'][number];

/**
 * Asks the browser for a quality level. The level alone sets the size of the picture. A browser that
 * may choose the size to keep the frame rate goes far too low: Chrome 161 sent a moving 1440p window
 * as 354 by 190 pixels on a perfect connection, and stayed there.
 */
export class SenderParameterController {
  public async apply(sender: RTCRtpSender, profile: Pick<EncodingProfile, EncodingKey>): Promise<SenderParameterResult> {
    const requested: Record<EncodingKey, number> = {
      maxBitrate: profile.maxBitrate,
      maxFramerate: profile.maxFramerate,
      scaleResolutionDownBy: profile.scaleResolutionDownBy,
    };
    const applied: EncodingKey[] = [];
    const unsupported: EncodingKey[] = [];

    for (const key of Object.keys(requested) as EncodingKey[]) {
      const candidate = sender.getParameters();
      if (candidate.encodings.length === 0) candidate.encodings = [{}];
      const encoding = candidate.encodings[0];
      if (!encoding) {
        unsupported.push(key);
        continue;
      }
      encoding[key] = requested[key];
      if (key === 'maxBitrate') candidate.degradationPreference = 'maintain-resolution';
      try {
        await sender.setParameters(candidate);
        applied.push(key);
      } catch {
        unsupported.push(key);
      }
    }
    return { applied, unsupported };
  }
}
