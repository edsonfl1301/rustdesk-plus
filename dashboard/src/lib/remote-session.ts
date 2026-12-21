import type { KeyCommand, MouseButton, RemoteDisplay } from "./remote-input";

export type SessionState =
  | "idle"
  | "requesting_ticket"
  | "connecting"
  | "authenticating"
  | "auth_required"
  | "connected"
  | "closed"
  | "error";

export type PeerInfoPayload = {
  hostname: string;
  username: string;
  platform: string;
  version: string;
  current_display: number;
  sas_enabled: boolean;
  displays: RemoteDisplay[];
};

export type CursorShape = {
  id: string;
  hotx: number;
  hoty: number;
  width: number;
  height: number;
  dataUrl: string;
};

export type RemoteFileEntry = {
  name: string;
  type: "dir" | "dir_link" | "drive" | "file" | "file_link";
  is_hidden: boolean;
  size: number;
  modified_time: number;
};

export type RemoteFileDir = {
  id: number;
  path: string;
  entries: RemoteFileEntry[];
};

export type RemoteSessionCallbacks = {
  onState?: (state: SessionState, message?: string) => void;
  onAuthRequired?: (reason: string) => void;
  onPeerInfo?: (peer: PeerInfoPayload, secured: boolean, kxVersion: number) => void;
  onVideoPacket?: (
    codecId: number,
    isKey: boolean,
    display: number,
    pts: number,
    payload: Uint8Array,
  ) => void;
  onCursorData?: (shape: CursorShape) => void;
  onCursorId?: (id: string) => void;
  onCursorPosition?: (x: number, y: number) => void;
  onClipboard?: (text: string) => void;
  onLatency?: (rttMs: number) => void;
  onAudioFormat?: (sampleRate: number, channels: number) => void;
  onAudioPacket?: (payload: Uint8Array) => void;
  onChatMessage?: (text: string) => void;
  onFileDir?: (dir: RemoteFileDir) => void;
  onFileDownloadStart?: (id: number, size: number) => void;
  onFileUploadReady?: (id: number) => void;
  onFileBlock?: (id: number, blkId: number, data: Uint8Array) => void;
  onFileDone?: (id: number, fileNum: number) => void;
  onFileError?: (id: number, error: string) => void;
};

const PKT_VIDEO = 0x01;
const PKT_CURSOR_DATA = 0x02;
const PKT_CURSOR_POS = 0x03;
const PKT_AUDIO = 0x04;
const PKT_FILE_BLOCK = 0x05;
const PKT_FILE_UPLOAD_CHUNK = 0x06;

function rgbaToDataUrl(width: number, height: number, raw: Uint8Array): string | null {
  if (typeof document === "undefined" || width <= 0 || height <= 0) return null;
  if (raw.byteLength < width * height * 4) return null;
  try {
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    const clamped = new Uint8ClampedArray(width * height * 4);
    clamped.set(raw.subarray(0, width * height * 4));
    ctx.putImageData(new ImageData(clamped, width, height), 0, 0);
    return canvas.toDataURL("image/png");
  } catch {
    return null;
  }
}

export class RemoteSessionClient {
  private ws: WebSocket | null = null;
  private pingTimer: ReturnType<typeof setInterval> | null = null;
  private intentionallyClosed = false;
  private callbacks: RemoteSessionCallbacks;

  constructor(callbacks: RemoteSessionCallbacks) {
    this.callbacks = callbacks;
  }

  connect(wsUrl: string) {
    this.disconnect();
    this.intentionallyClosed = false;
    this.callbacks.onState?.("connecting");

    const ws = new WebSocket(wsUrl);
    ws.binaryType = "arraybuffer";
    this.ws = ws;

    ws.onopen = () => {
      this.startPing();
    };

    ws.onmessage = (ev) => {
      if (typeof ev.data === "string") {
        this.handleJson(ev.data);
      } else if (ev.data instanceof ArrayBuffer) {
        this.handleBinary(ev.data);
      }
    };

    ws.onerror = () => {
      if (!this.intentionallyClosed) {
        this.callbacks.onState?.("error", "Falha na conexão WebSocket com o servidor.");
      }
    };

    ws.onclose = () => {
      this.stopPing();
      if (!this.intentionallyClosed) {
        this.callbacks.onState?.("closed", "Conexão encerrada.");
      }
    };
  }

  private handleJson(raw: string) {
    let msg: Record<string, unknown>;
    try {
      msg = JSON.parse(raw) as Record<string, unknown>;
    } catch {
      return;
    }
    switch (msg.type) {
      case "status": {
        const state = msg.state as SessionState;
        const message = typeof msg.message === "string" ? msg.message : undefined;
        if (state === "closed" || state === "error") {
          this.intentionallyClosed = true;
        }
        this.callbacks.onState?.(state, message);
        break;
      }
      case "auth_required": {
        this.callbacks.onState?.("auth_required");
        this.callbacks.onAuthRequired?.(
          typeof msg.reason === "string"
            ? msg.reason
            : "Digite a senha de acesso remoto.",
        );
        break;
      }
      case "peer_info": {
        if (msg.peer) {
          this.callbacks.onPeerInfo?.(
            msg.peer as PeerInfoPayload,
            Boolean(msg.secured),
            Number(msg.kx_version ?? 0),
          );
        }
        break;
      }
      case "cursor_id": {
        if (typeof msg.id === "string") {
          this.callbacks.onCursorId?.(msg.id);
        }
        break;
      }
      case "clipboard": {
        if (typeof msg.text === "string") {
          this.callbacks.onClipboard?.(msg.text);
        }
        break;
      }
      case "pong": {
        if (typeof msg.ts === "number") {
          this.callbacks.onLatency?.(Math.max(0, Math.round(performance.now() - msg.ts)));
        }
        break;
      }
      case "audio_format": {
        const sr = Number(msg.sample_rate ?? 48000);
        const ch = Number(msg.channels ?? 2);
        this.callbacks.onAudioFormat?.(sr, ch);
        break;
      }
      case "chat": {
        if (typeof msg.text === "string") {
          this.callbacks.onChatMessage?.(msg.text);
        }
        break;
      }
      case "file_dir": {
        if (msg.dir) {
          this.callbacks.onFileDir?.(msg.dir as RemoteFileDir);
        }
        break;
      }
      case "file_download_start": {
        this.callbacks.onFileDownloadStart?.(
          Number(msg.id ?? 0),
          Number(msg.size ?? 0),
        );
        break;
      }
      case "file_upload_ready": {
        this.callbacks.onFileUploadReady?.(Number(msg.id ?? 0));
        break;
      }
      case "file_done": {
        this.callbacks.onFileDone?.(
          Number(msg.id ?? 0),
          Number(msg.file_num ?? 0),
        );
        break;
      }
      case "file_error": {
        this.callbacks.onFileError?.(
          Number(msg.id ?? 0),
          typeof msg.error === "string" ? msg.error : "Erro na transferência de arquivos.",
        );
        break;
      }
    }
  }

  private handleBinary(buf: ArrayBuffer) {
    if (buf.byteLength < 1) return;
    const view = new DataView(buf);
    const kind = view.getUint8(0);

    if (kind === PKT_VIDEO && buf.byteLength > 12) {
      const codecId = view.getUint8(1);
      const isKey = (view.getUint8(2) & 1) !== 0;
      const display = view.getUint8(3);
      const pts = Number(view.getBigInt64(4, false));
      const payload = new Uint8Array(buf, 12);
      this.callbacks.onVideoPacket?.(codecId, isKey, display, pts, payload);
      return;
    }

    if (kind === PKT_CURSOR_DATA && buf.byteLength >= 25) {
      const id = view.getBigUint64(1, false).toString();
      const hotx = view.getInt32(9, false);
      const hoty = view.getInt32(13, false);
      const width = view.getInt32(17, false);
      const height = view.getInt32(21, false);
      const raw = new Uint8Array(buf, 25);
      const dataUrl = rgbaToDataUrl(width, height, raw);
      if (dataUrl) {
        this.callbacks.onCursorData?.({ id, hotx, hoty, width, height, dataUrl });
      }
      return;
    }

    if (kind === PKT_CURSOR_POS && buf.byteLength >= 9) {
      const x = view.getInt32(1, false);
      const y = view.getInt32(5, false);
      this.callbacks.onCursorPosition?.(x, y);
      return;
    }

    if (kind === PKT_AUDIO && buf.byteLength > 1) {
      this.callbacks.onAudioPacket?.(new Uint8Array(buf, 1));
      return;
    }

    if (kind === PKT_FILE_BLOCK && buf.byteLength >= 9) {
      const jobId = view.getInt32(1, false);
      const blkId = view.getUint32(5, false);
      this.callbacks.onFileBlock?.(jobId, blkId, new Uint8Array(buf, 9));
    }
  }

  private sendJson(payload: Record<string, unknown>) {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(payload));
    }
  }

  private startPing() {
    this.stopPing();
    this.pingTimer = setInterval(() => {
      this.sendJson({ type: "ping", ts: performance.now() });
    }, 5000);
  }

  private stopPing() {
    if (this.pingTimer) {
      clearInterval(this.pingTimer);
      this.pingTimer = null;
    }
  }

  submitPassword(password: string) {
    this.sendJson({ type: "auth_submit", password });
  }

  sendMouse(
    event: "move" | "down" | "up" | "wheel",
    x: number,
    y: number,
    button?: MouseButton,
    modifiers: string[] = [],
  ) {
    this.sendJson({ type: "mouse", event, button, x, y, modifiers });
  }

  sendKey(cmd: KeyCommand) {
    this.sendJson(cmd);
  }

  sendCtrlAltDel() {
    this.sendJson({ type: "ctrl_alt_del" });
  }

  sendLockScreen() {
    this.sendJson({ type: "lock_screen" });
  }

  sendClipboard(text: string) {
    this.sendJson({ type: "clipboard", text });
  }

  sendChat(text: string) {
    this.sendJson({ type: "chat", text });
  }

  setAudioEnabled(enabled: boolean) {
    this.sendJson({ type: "audio", enabled });
  }

  listRemoteDir(path: string, includeHidden = false) {
    this.sendJson({ type: "file_list", path, include_hidden: includeHidden });
  }

  downloadRemoteFile(id: number, path: string) {
    this.sendJson({ type: "file_download", id, path });
  }

  startUploadFile(id: number, path: string, size: number, modifiedTime = 0) {
    this.sendJson({
      type: "file_upload_start",
      id,
      path,
      size,
      modified_time: modifiedTime,
    });
  }

  sendUploadChunk(id: number, blkId: number, chunk: Uint8Array) {
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) return;
    const out = new Uint8Array(9 + chunk.byteLength);
    const view = new DataView(out.buffer);
    view.setUint8(0, PKT_FILE_UPLOAD_CHUNK);
    view.setInt32(1, id, false);
    view.setUint32(5, blkId, false);
    out.set(chunk, 9);
    this.ws.send(out.buffer);
  }

  finishUploadFile(id: number) {
    this.sendJson({ type: "file_upload_end", id });
  }

  createRemoteDir(id: number, path: string) {
    this.sendJson({ type: "file_mkdir", id, path });
  }

  deleteRemoteFile(id: number, path: string, isDir: boolean) {
    this.sendJson({ type: "file_delete", id, path, is_dir: isDir });
  }

  switchDisplay(display: number) {
    this.sendJson({ type: "switch_display", display });
  }

  refreshVideo(display?: number) {
    this.sendJson({ type: "refresh_video", display });
  }

  setOptions(opts: {
    level?: "best" | "balanced" | "low";
    view_only?: boolean;
    show_remote_cursor?: boolean;
    disable_clipboard?: boolean;
    custom_fps?: number;
  }) {
    this.sendJson({ type: "quality", ...opts });
  }

  disconnect() {
    this.intentionallyClosed = true;
    this.stopPing();
    if (this.ws) {
      try {
        if (this.ws.readyState === WebSocket.OPEN) {
          this.ws.send(JSON.stringify({ type: "disconnect" }));
        }
        this.ws.close();
      } catch {
        // ignore close errors
      }
      this.ws = null;
    }
  }
}
