export const CODEC_NAMES: Record<number, string> = {
  0: "VP9",
  1: "VP8",
  2: "H.264",
  3: "H.265",
  4: "AV1",
};

const WEBCODECS_STRINGS: Record<number, string> = {
  0: "vp09.00.10.08",
  1: "vp8",
  2: "avc1.42E01E",
  3: "hev1.1.6.L93.B0",
  4: "av01.0.04M.08",
};

export function isWebCodecsSupported(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.VideoDecoder === "function" &&
    typeof window.EncodedVideoChunk === "function"
  );
}

export type DecoderCallbacks = {
  onFrameSize?: (width: number, height: number) => void;
  onCodec?: (codecName: string) => void;
  onFps?: (fps: number) => void;
  onFirstFrame?: () => void;
  onNeedKeyframe?: () => void;
};

export class RemoteVideoDecoder {
  private decoder: VideoDecoder | null = null;
  private canvas: HTMLCanvasElement | null = null;
  private ctx: CanvasRenderingContext2D | null = null;
  private currentCodecId: number | null = null;
  private waitingForKey = true;
  private requestedKeyframe = false;
  private firstFrameEmitted = false;
  private lastWidth = 0;
  private lastHeight = 0;
  private fpsFrames = 0;
  private fpsWindowStart = 0;
  private callbacks: DecoderCallbacks;

  constructor(callbacks: DecoderCallbacks = {}) {
    this.callbacks = callbacks;
  }

  attachCanvas(canvas: HTMLCanvasElement | null) {
    this.canvas = canvas;
    this.ctx = canvas ? canvas.getContext("2d", { alpha: false }) : null;
  }

  decodePacket(
    codecId: number,
    isKey: boolean,
    pts: number,
    payload: Uint8Array,
  ) {
    if (!isWebCodecsSupported() || payload.byteLength === 0) return;

    if (
      !this.decoder ||
      this.decoder.state === "closed" ||
      this.currentCodecId !== codecId
    ) {
      if (!this.configure(codecId)) return;
    }

    if (this.waitingForKey && !isKey) {
      if (!this.requestedKeyframe) {
        this.requestedKeyframe = true;
        this.callbacks.onNeedKeyframe?.();
      }
      return;
    }

    if (isKey) {
      this.waitingForKey = false;
      this.requestedKeyframe = false;
    }

    try {
      const chunk = new EncodedVideoChunk({
        type: isKey ? "key" : "delta",
        timestamp: pts >= 0 ? pts * 1000 : performance.now() * 1000,
        data: payload,
      });
      this.decoder?.decode(chunk);
    } catch {
      this.reset();
      this.callbacks.onNeedKeyframe?.();
    }
  }

  private configure(codecId: number): boolean {
    const codecString = WEBCODECS_STRINGS[codecId];
    if (!codecString) return false;

    this.closeDecoder();
    this.currentCodecId = codecId;
    this.waitingForKey = true;
    this.requestedKeyframe = false;
    this.callbacks.onCodec?.(CODEC_NAMES[codecId] ?? "RAW");

    try {
      const dec = new VideoDecoder({
        output: (frame) => this.handleFrame(frame),
        error: () => {
          this.waitingForKey = true;
          this.requestedKeyframe = false;
          this.closeDecoder();
          this.callbacks.onNeedKeyframe?.();
        },
      });
      dec.configure({
        codec: codecString,
        optimizeForLatency: true,
      });
      this.decoder = dec;
      return true;
    } catch {
      this.decoder = null;
      return false;
    }
  }

  private handleFrame(frame: VideoFrame) {
    try {
      const w = frame.displayWidth;
      const h = frame.displayHeight;
      if (this.canvas && this.ctx && w > 0 && h > 0) {
        if (this.canvas.width !== w || this.canvas.height !== h) {
          this.canvas.width = w;
          this.canvas.height = h;
        }
        this.ctx.drawImage(frame, 0, 0, w, h);
      }
      if (w !== this.lastWidth || h !== this.lastHeight) {
        this.lastWidth = w;
        this.lastHeight = h;
        this.callbacks.onFrameSize?.(w, h);
      }
      if (!this.firstFrameEmitted) {
        this.firstFrameEmitted = true;
        this.callbacks.onFirstFrame?.();
      }
      const now = performance.now();
      if (this.fpsWindowStart === 0) this.fpsWindowStart = now;
      this.fpsFrames += 1;
      const elapsed = now - this.fpsWindowStart;
      if (elapsed >= 1000) {
        const fps = Math.round((this.fpsFrames * 1000) / elapsed);
        this.callbacks.onFps?.(fps);
        this.fpsFrames = 0;
        this.fpsWindowStart = now;
      }
    } finally {
      frame.close();
    }
  }

  reset() {
    this.waitingForKey = true;
    this.requestedKeyframe = false;
    this.currentCodecId = null;
    this.closeDecoder();
  }

  destroy() {
    this.closeDecoder();
    this.canvas = null;
    this.ctx = null;
  }

  private closeDecoder() {
    if (this.decoder) {
      try {
        if (this.decoder.state !== "closed") {
          this.decoder.close();
        }
      } catch {
        // ignore close errors on torn-down decoders
      }
      this.decoder = null;
    }
  }
}
