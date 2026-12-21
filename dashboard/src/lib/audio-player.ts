export function isWebAudioCodecsSupported(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.AudioDecoder === "function" &&
    typeof window.EncodedAudioChunk === "function" &&
    (typeof window.AudioContext === "function" ||
      typeof (window as unknown as { webkitAudioContext?: unknown }).webkitAudioContext ===
        "function")
  );
}

export class RemoteAudioPlayer {
  private ctx: AudioContext | null = null;
  private dest: MediaStreamAudioDestinationNode | null = null;
  private decoder: AudioDecoder | null = null;
  private sampleRate = 48000;
  private channels = 2;
  private enabled = false;
  private nextPlayTime = 0;
  private timestampUs = 0;

  configure(sampleRate: number, channels: number) {
    if (sampleRate > 0) this.sampleRate = sampleRate;
    if (channels > 0 && channels <= 2) this.channels = channels;
    if (this.enabled && this.decoder && this.decoder.state === "configured") {
      this.recreateDecoder();
    }
  }

  async enable(): Promise<boolean> {
    if (!isWebAudioCodecsSupported()) return false;
    try {
      if (!this.ctx) {
        const AudioCtx =
          window.AudioContext ||
          (window as unknown as { webkitAudioContext: typeof AudioContext })
            .webkitAudioContext;
        this.ctx = new AudioCtx({ sampleRate: this.sampleRate });
        this.dest = this.ctx.createMediaStreamDestination();
      }
      if (this.ctx.state === "suspended") {
        await this.ctx.resume();
      }
      this.enabled = true;
      this.nextPlayTime = 0;
      this.recreateDecoder();
      return true;
    } catch {
      this.enabled = false;
      return false;
    }
  }

  disable() {
    this.enabled = false;
    this.nextPlayTime = 0;
    if (this.decoder) {
      try {
        if (this.decoder.state !== "closed") this.decoder.close();
      } catch {
        // ignore close errors
      }
      this.decoder = null;
    }
    if (this.ctx && this.ctx.state === "running") {
      this.ctx.suspend().catch(() => {});
    }
  }

  getMediaStream(): MediaStream | null {
    return this.enabled && this.dest ? this.dest.stream : null;
  }

  private recreateDecoder() {
    if (this.decoder) {
      try {
        if (this.decoder.state !== "closed") this.decoder.close();
      } catch {
        // ignore
      }
      this.decoder = null;
    }
    try {
      const dec = new AudioDecoder({
        output: (audioData) => this.handleAudioData(audioData),
        error: () => {
          // silently ignore transient decode errors
        },
      });
      dec.configure({
        codec: "opus",
        sampleRate: this.sampleRate,
        numberOfChannels: this.channels,
      });
      this.decoder = dec;
    } catch {
      this.decoder = null;
    }
  }

  decodePacket(opusBytes: Uint8Array) {
    if (!this.enabled || !this.decoder || this.decoder.state !== "configured") {
      return;
    }
    if (opusBytes.byteLength === 0) return;
    try {
      const data = new Uint8Array(opusBytes.byteLength);
      data.set(opusBytes);
      const chunk = new EncodedAudioChunk({
        type: "key",
        timestamp: this.timestampUs,
        data,
      });
      // Typical Opus frame duration is 20ms
      this.timestampUs += 20000;
      this.decoder.decode(chunk);
    } catch {
      // ignore malformed opus chunk
    }
  }

  private handleAudioData(data: AudioData) {
    try {
      if (!this.enabled || !this.ctx || this.ctx.state !== "running") return;
      const frames = data.numberOfFrames;
      const ch = data.numberOfChannels;
      if (frames <= 0 || ch <= 0) return;

      const buf = this.ctx.createBuffer(ch, frames, data.sampleRate);
      const fmt = data.format ?? "f32-planar";

      if (fmt.includes("planar")) {
        for (let c = 0; c < ch; c++) {
          const out = new Float32Array(frames);
          data.copyTo(out, { planeIndex: c, format: "f32-planar" });
          buf.copyToChannel(out, c);
        }
      } else {
        const interleaved = new Float32Array(frames * ch);
        data.copyTo(interleaved, { planeIndex: 0, format: "f32" });
        for (let c = 0; c < ch; c++) {
          const channel = buf.getChannelData(c);
          for (let i = 0; i < frames; i++) {
            channel[i] = interleaved[i * ch + c];
          }
        }
      }

      const src = this.ctx.createBufferSource();
      src.buffer = buf;
      src.connect(this.ctx.destination);
      if (this.dest) {
        src.connect(this.dest);
      }

      const now = this.ctx.currentTime;
      // Keep audio drift clamped under 150ms for live remote desktop responsiveness
      if (this.nextPlayTime < now || this.nextPlayTime - now > 0.15) {
        this.nextPlayTime = now + 0.03;
      }
      src.start(this.nextPlayTime);
      this.nextPlayTime += buf.duration;
    } catch {
      // ignore playback scheduling errors
    } finally {
      data.close();
    }
  }

  destroy() {
    this.disable();
    if (this.ctx) {
      this.ctx.close().catch(() => {});
      this.ctx = null;
      this.dest = null;
    }
  }
}
