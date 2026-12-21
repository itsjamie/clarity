// Loaded only in the Chromium lab AudioWorklet. Count contiguous quiet
// render quanta independently so other speakers cannot mask a dropout.
class VoiceGaps extends AudioWorkletProcessor {
  constructor(options) {
    super();
    this.runs = new Uint32Array(options.numberOfInputs);
    this.peaks = new Uint32Array(options.numberOfInputs);
    this.frames = 0;
    this.port.onmessage = ({ data }) => {
      this.port.postMessage({
        elapsed: this.frames / sampleRate,
        gaps: Array.from(this.peaks, frames => Math.round(frames * 1000 / sampleRate)),
      });
      if (data === 'reset') this.runs.fill(0);
      this.peaks.fill(0);
      this.frames = 0;
    };
  }

  process(inputs, outputs) {
    const frames = outputs[0][0].length;
    this.frames += frames;
    for (let i = 0; i < inputs.length; i++) {
      const channel = inputs[i][0];
      let energy = 0;
      if (channel) {
        for (let j = 0; j < frames; j++) energy += channel[j] ** 2;
      }
      // RMS below -60 dBFS, including disconnected inputs.
      this.runs[i] = energy < frames * 1e-6 ? this.runs[i] + frames : 0;
      this.peaks[i] = Math.max(this.peaks[i], this.runs[i]);
    }
    return true;
  }
}

registerProcessor('voice-gaps', VoiceGaps);
