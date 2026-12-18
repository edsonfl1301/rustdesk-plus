"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import Link from "next/link";
import {
  buildWebSocketUrl,
  createDeviceWebSession,
  createQuickWebSession,
} from "@/lib/api";
import {
  extractModifiers,
  jsButtonToRustDesk,
  mapCanvasPointToRemote,
  mapKeyboardEventToCommand,
  type RemoteDisplay,
} from "@/lib/remote-input";
import {
  RemoteSessionClient,
  type CursorShape,
  type PeerInfoPayload,
  type SessionState,
} from "@/lib/remote-session";
import {
  isWebCodecsSupported,
  RemoteVideoDecoder,
} from "@/lib/video-decoder";

const RECENT_KEY = "rdp_web_recent_peers";

type RecentPeer = {
  rustdesk_id: string;
  device_id: string | null;
  name: string;
  last_connected_at: string;
};

function saveRecentPeer(peer: RecentPeer) {
  if (typeof window === "undefined") return;
  try {
    const raw = localStorage.getItem(RECENT_KEY);
    const list: RecentPeer[] = raw ? JSON.parse(raw) : [];
    const filtered = list.filter((p) => p.rustdesk_id !== peer.rustdesk_id);
    filtered.unshift(peer);
    localStorage.setItem(RECENT_KEY, JSON.stringify(filtered.slice(0, 10)));
  } catch {
    // ignore storage errors
  }
}

export function RemoteViewer({
  deviceId,
  rustdeskId,
  displayName,
}: {
  deviceId?: string;
  rustdeskId?: string;
  displayName?: string;
}) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const clientRef = useRef<RemoteSessionClient | null>(null);
  const decoderRef = useRef<RemoteVideoDecoder | null>(null);
  const cursorMapRef = useRef<Map<string, CursorShape>>(new Map());
  const lastMoveSentRef = useRef(0);
  const activeDisplayRef = useRef(0);
  const peerRef = useRef<PeerInfoPayload | null>(null);
  const viewOnlyRef = useRef(false);
  const modalOpenRef = useRef(false);
  const stateRef = useRef<SessionState>("idle");

  const [webCodecsOk] = useState(() => isWebCodecsSupported());
  const [sessionState, setSessionState] = useState<SessionState>("requesting_ticket");
  const [statusMessage, setStatusMessage] = useState<string>("");
  const [authReason, setAuthReason] = useState<string>("");
  const [passwordInput, setPasswordInput] = useState("");
  const [peer, setPeer] = useState<PeerInfoPayload | null>(null);
  const [targetLabel, setTargetLabel] = useState(displayName || rustdeskId || "Host remoto");
  const [secured, setSecured] = useState(false);
  const [activeDisplay, setActiveDisplay] = useState(0);
  const [codecName, setCodecName] = useState("");
  const [frameSize, setFrameSize] = useState<{ w: number; h: number } | null>(null);
  const [fps, setFps] = useState<number | null>(null);
  const [latencyMs, setLatencyMs] = useState<number | null>(null);
  const [hasFirstFrame, setHasFirstFrame] = useState(false);
  const [showNoFrameHint, setShowNoFrameHint] = useState(false);

  // Menus & options
  const [openMenu, setOpenMenu] = useState<"display" | "actions" | null>(null);
  const [quality, setQuality] = useState<"best" | "balanced" | "low">("balanced");
  const [scaleMode, setScaleMode] = useState<"fit" | "original">("fit");
  const [viewOnly, setViewOnly] = useState(false);
  const [showRemoteCursor, setShowRemoteCursor] = useState(true);
  const [disableClipboard, setDisableClipboard] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [cursorCss, setCursorCss] = useState<string>("default");

  // Clipboard UI
  const [clipboardModalOpen, setClipboardModalOpen] = useState(false);
  const [clipboardDraft, setClipboardDraft] = useState("");
  const [remoteClipboardToast, setRemoteClipboardToast] = useState<string | null>(null);
  const [attemptCounter, setAttemptCounter] = useState(0);

  useEffect(() => {
    activeDisplayRef.current = activeDisplay;
  }, [activeDisplay]);

  useEffect(() => {
    peerRef.current = peer;
  }, [peer]);

  useEffect(() => {
    viewOnlyRef.current = viewOnly;
  }, [viewOnly]);

  useEffect(() => {
    stateRef.current = sessionState;
  }, [sessionState]);

  useEffect(() => {
    modalOpenRef.current = clipboardModalOpen || sessionState === "auth_required";
  }, [clipboardModalOpen, sessionState]);

  useEffect(() => {
    function onFsChange() {
      setIsFullscreen(Boolean(document.fullscreenElement));
    }
    document.addEventListener("fullscreenchange", onFsChange);
    return () => document.removeEventListener("fullscreenchange", onFsChange);
  }, []);

  useEffect(() => {
    if (sessionState !== "connected" || hasFirstFrame) {
      return;
    }
    const timer = setTimeout(() => setShowNoFrameHint(true), 4500);
    return () => clearTimeout(timer);
  }, [sessionState, hasFirstFrame]);

  useEffect(() => {
    if (!webCodecsOk) return;
    if (!deviceId && !rustdeskId) {
      return;
    }

    let cancelled = false;

    const decoder = new RemoteVideoDecoder({
      onFrameSize: (w, h) => {
        if (!cancelled) setFrameSize({ w, h });
      },
      onCodec: (name) => {
        if (!cancelled) setCodecName(name);
      },
      onFps: (value) => {
        if (!cancelled) setFps(value);
      },
      onFirstFrame: () => {
        if (!cancelled) {
          setHasFirstFrame(true);
          setShowNoFrameHint(false);
        }
      },
      onNeedKeyframe: () => {
        clientRef.current?.refreshVideo(activeDisplayRef.current);
      },
    });
    decoder.attachCanvas(canvasRef.current);
    decoderRef.current = decoder;

    const client = new RemoteSessionClient({
      onState: (next, msg) => {
        if (cancelled) return;
        setSessionState(next);
        if (msg) setStatusMessage(msg);
      },
      onAuthRequired: (reason) => {
        if (cancelled) return;
        setAuthReason(reason);
        setPasswordInput("");
      },
      onPeerInfo: (info, isSecured) => {
        if (cancelled) return;
        setPeer(info);
        setSecured(isSecured);
        setActiveDisplay(info.current_display);
        if (info.hostname && !displayName) {
          setTargetLabel(info.hostname);
        }
      },
      onVideoPacket: (codecId, isKey, display, pts, payload) => {
        if (display !== activeDisplayRef.current) return;
        decoder.decodePacket(codecId, isKey, pts, payload);
      },
      onCursorData: (shape) => {
        cursorMapRef.current.set(shape.id, shape);
        if (!cancelled && showRemoteCursor) {
          setCursorCss(`url("${shape.dataUrl}") ${Math.max(0, shape.hotx)} ${Math.max(0, shape.hoty)}, auto`);
        }
      },
      onCursorId: (id) => {
        const shape = cursorMapRef.current.get(id);
        if (shape && !cancelled && showRemoteCursor) {
          setCursorCss(`url("${shape.dataUrl}") ${Math.max(0, shape.hotx)} ${Math.max(0, shape.hoty)}, auto`);
        }
      },
      onClipboard: (text) => {
        if (!cancelled && !disableClipboard && text.length > 0) {
          setRemoteClipboardToast(text);
        }
      },
      onLatency: (rtt) => {
        if (!cancelled) setLatencyMs(rtt);
      },
    });
    clientRef.current = client;

    async function start() {
      try {
        const ticket = deviceId
          ? await createDeviceWebSession(deviceId)
          : await createQuickWebSession(rustdeskId!);
        if (cancelled) return;

        const name =
          displayName ||
          ticket.device.alias ||
          ticket.device.hostname ||
          ticket.device.rustdesk_id;
        setTargetLabel(name);
        saveRecentPeer({
          rustdesk_id: ticket.device.rustdesk_id,
          device_id: ticket.device.id,
          name,
          last_connected_at: new Date().toISOString(),
        });

        client.connect(buildWebSocketUrl(ticket.ws_url));
      } catch (err) {
        if (cancelled) return;
        setSessionState("error");
        setStatusMessage(
          err instanceof Error ? err.message : "Não foi possível iniciar a sessão web.",
        );
      }
    }

    start();

    return () => {
      cancelled = true;
      client.disconnect();
      decoder.destroy();
      clientRef.current = null;
      decoderRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [deviceId, rustdeskId, displayName, attemptCounter, webCodecsOk]);

  useEffect(() => {
    decoderRef.current?.attachCanvas(canvasRef.current);
  }, [sessionState]);

  const currentDisplayObj = useCallback((): RemoteDisplay | null => {
    const p = peerRef.current;
    if (!p || p.displays.length === 0) return null;
    return (
      p.displays.find((d) => d.index === activeDisplayRef.current) ?? p.displays[0]
    );
  }, []);

  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      if (stateRef.current !== "connected" || viewOnlyRef.current || modalOpenRef.current) {
        return;
      }
      const cmd = mapKeyboardEventToCommand(e, true);
      if (cmd) {
        e.preventDefault();
        clientRef.current?.sendKey(cmd);
      }
    }
    function onKeyUp(e: KeyboardEvent) {
      if (stateRef.current !== "connected" || viewOnlyRef.current || modalOpenRef.current) {
        return;
      }
      const cmd = mapKeyboardEventToCommand(e, false);
      if (cmd) {
        e.preventDefault();
        clientRef.current?.sendKey(cmd);
      }
    }
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
    };
  }, []);

  function handleMouseMove(e: React.MouseEvent<HTMLCanvasElement>) {
    if (sessionState !== "connected" || viewOnly) return;
    const now = performance.now();
    if (now - lastMoveSentRef.current < 16) return;
    lastMoveSentRef.current = now;
    const disp = currentDisplayObj();
    if (!disp || !canvasRef.current) return;
    const pt = mapCanvasPointToRemote(
      e.clientX,
      e.clientY,
      canvasRef.current.getBoundingClientRect(),
      disp,
    );
    clientRef.current?.sendMouse("move", pt.x, pt.y, undefined, extractModifiers(e.nativeEvent));
  }

  function handleMouseDown(e: React.MouseEvent<HTMLCanvasElement>) {
    setOpenMenu(null);
    if (sessionState !== "connected" || viewOnly) return;
    e.preventDefault();
    const disp = currentDisplayObj();
    if (!disp || !canvasRef.current) return;
    const pt = mapCanvasPointToRemote(
      e.clientX,
      e.clientY,
      canvasRef.current.getBoundingClientRect(),
      disp,
    );
    clientRef.current?.sendMouse(
      "down",
      pt.x,
      pt.y,
      jsButtonToRustDesk(e.button),
      extractModifiers(e.nativeEvent),
    );
  }

  function handleMouseUp(e: React.MouseEvent<HTMLCanvasElement>) {
    if (sessionState !== "connected" || viewOnly) return;
    e.preventDefault();
    const disp = currentDisplayObj();
    if (!disp || !canvasRef.current) return;
    const pt = mapCanvasPointToRemote(
      e.clientX,
      e.clientY,
      canvasRef.current.getBoundingClientRect(),
      disp,
    );
    clientRef.current?.sendMouse(
      "up",
      pt.x,
      pt.y,
      jsButtonToRustDesk(e.button),
      extractModifiers(e.nativeEvent),
    );
  }

  function handleWheel(e: React.WheelEvent<HTMLCanvasElement>) {
    if (sessionState !== "connected" || viewOnly) return;
    e.preventDefault();
    const y = e.deltaY < 0 ? 1 : e.deltaY > 0 ? -1 : 0;
    const x = e.deltaX < 0 ? -1 : e.deltaX > 0 ? 1 : 0;
    if (x !== 0 || y !== 0) {
      clientRef.current?.sendMouse("wheel", x, y, undefined, extractModifiers(e.nativeEvent));
    }
  }

  function handleSwitchDisplay(index: number) {
    setActiveDisplay(index);
    setHasFirstFrame(false);
    setShowNoFrameHint(false);
    decoderRef.current?.reset();
    clientRef.current?.switchDisplay(index);
    clientRef.current?.refreshVideo(index);
  }

  function handleQualityChange(next: "best" | "balanced" | "low") {
    setQuality(next);
    clientRef.current?.setOptions({ level: next });
    setOpenMenu(null);
  }

  function handleViewOnlyToggle(checked: boolean) {
    setViewOnly(checked);
    clientRef.current?.setOptions({ view_only: checked });
  }

  function handleCursorToggle(checked: boolean) {
    setShowRemoteCursor(checked);
    if (!checked) setCursorCss("default");
    clientRef.current?.setOptions({ show_remote_cursor: checked });
  }

  function handleClipboardToggle(checked: boolean) {
    setDisableClipboard(checked);
    clientRef.current?.setOptions({ disable_clipboard: checked });
  }

  function handleScreenshot() {
    const canvas = canvasRef.current;
    if (!canvas || canvas.width === 0) return;
    const url = canvas.toDataURL("image/png");
    const a = document.createElement("a");
    a.href = url;
    a.download = `rustdesk-${targetLabel.replace(/[^a-zA-Z0-9_-]/g, "_")}-${Date.now()}.png`;
    a.click();
  }

  function toggleFullscreen() {
    if (!document.fullscreenElement) {
      containerRef.current?.requestFullscreen().catch(() => {});
    } else {
      document.exitFullscreen().catch(() => {});
    }
  }

  function handleReconnect() {
    setHasFirstFrame(false);
    setShowNoFrameHint(false);
    setStatusMessage("");
    setSessionState("requesting_ticket");
    setAttemptCounter((c) => c + 1);
  }

  function handleDisconnect() {
    clientRef.current?.disconnect();
    setSessionState("closed");
    setStatusMessage("Sessão encerrada pelo operador.");
  }

  function handleSubmitPassword(e: React.FormEvent) {
    e.preventDefault();
    if (!passwordInput.trim()) return;
    setSessionState("authenticating");
    clientRef.current?.submitPassword(passwordInput);
    setPasswordInput("");
  }

  function handleSendClipboard(e: React.FormEvent) {
    e.preventDefault();
    if (clipboardDraft.length > 0) {
      clientRef.current?.sendClipboard(clipboardDraft);
    }
    setClipboardDraft("");
    setClipboardModalOpen(false);
  }

  const badgeColor =
    sessionState === "connected"
      ? "bg-emerald-500/20 text-emerald-300 border-emerald-500/30"
      : sessionState === "error" || sessionState === "closed"
        ? "bg-red-500/20 text-red-300 border-red-500/30"
        : "bg-amber-500/20 text-amber-300 border-amber-500/30";

  const statusLabel: Record<SessionState, string> = {
    idle: "Aguardando",
    requesting_ticket: "Autorizando...",
    connecting: "Conectando...",
    authenticating: "Autenticando...",
    auth_required: "Senha necessária",
    connected: "Conectado",
    closed: "Encerrado",
    error: "Erro",
  };

  return (
    <div
      ref={containerRef}
      className="h-screen w-screen bg-slate-950 text-slate-100 flex flex-col select-none overflow-hidden"
      onClick={() => {
        if (openMenu) setOpenMenu(null);
      }}
    >
      {/* Top toolbar */}
      <header
        className="h-12 px-3 bg-slate-900 border-b border-slate-800 flex items-center justify-between gap-2 z-30 flex-shrink-0"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center gap-2 min-w-0">
          <Link
            href="/devices"
            className="text-slate-400 hover:text-white p-1.5 rounded-lg hover:bg-slate-800 transition-colors"
            title="Voltar para Dispositivos"
          >
            <svg className="h-4 w-4" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
              <path d="M19 12H5M12 19l-7-7 7-7" />
            </svg>
          </Link>
          <span className="font-semibold text-sm truncate max-w-[180px]">{targetLabel}</span>
          <span className={`text-[11px] font-medium px-2 py-0.5 rounded-full border ${badgeColor}`}>
            {statusLabel[sessionState]}
          </span>
          {secured && sessionState === "connected" && (
            <span
              className="hidden sm:inline-flex items-center gap-1 text-[11px] text-emerald-300 bg-emerald-500/10 border border-emerald-500/20 px-2 py-0.5 rounded-full"
              title="Criptografia ponta a ponta (NaCl)"
            >
              <svg className="h-3 w-3" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5">
                <rect x="3" y="11" width="18" height="11" rx="2" />
                <path d="M7 11V7a5 5 0 0 1 10 0v4" />
              </svg>
              E2E
            </span>
          )}
          {sessionState === "connected" && (
            <span className="hidden md:inline-block text-[11px] font-mono text-slate-400">
              {frameSize ? `${frameSize.w}×${frameSize.h}` : "—"}
              {codecName ? ` · ${codecName}` : ""}
              {fps !== null ? ` · ${fps} FPS` : ""}
              {latencyMs !== null ? ` · ${latencyMs}ms` : ""}
            </span>
          )}
        </div>

        {/* Multi-monitor selector */}
        {peer && peer.displays.length > 1 && (
          <div className="flex items-center gap-1 bg-slate-800/80 rounded-lg p-0.5">
            {peer.displays.map((d) => (
              <button
                key={d.index}
                onClick={() => handleSwitchDisplay(d.index)}
                className={`px-2 py-1 rounded-md text-xs font-medium transition-colors ${
                  activeDisplay === d.index
                    ? "bg-blue-600 text-white"
                    : "text-slate-300 hover:bg-slate-700"
                }`}
              >
                Monitor {d.index + 1}
              </button>
            ))}
          </div>
        )}

        {/* Right controls */}
        <div className="flex items-center gap-1.5">
          {/* Display dropdown */}
          <div className="relative">
            <button
              onClick={() => setOpenMenu(openMenu === "display" ? null : "display")}
              className="px-2.5 py-1.5 rounded-lg text-xs font-medium text-slate-200 hover:bg-slate-800 border border-slate-700/80 transition-colors"
            >
              Exibição
            </button>
            {openMenu === "display" && (
              <div className="absolute right-0 mt-1.5 w-56 bg-slate-900 border border-slate-700 rounded-xl shadow-2xl p-2 z-50 space-y-2 text-xs">
                <div>
                  <p className="px-2 py-1 text-[10px] uppercase tracking-wider text-slate-400 font-semibold">
                    Qualidade
                  </p>
                  {(
                    [
                      { id: "best", label: "Melhor qualidade" },
                      { id: "balanced", label: "Equilibrada" },
                      { id: "low", label: "Otimizada (mais rápida)" },
                    ] as const
                  ).map((q) => (
                    <button
                      key={q.id}
                      onClick={() => handleQualityChange(q.id)}
                      className={`w-full text-left px-2 py-1.5 rounded-lg ${
                        quality === q.id
                          ? "bg-blue-600/20 text-blue-300 font-medium"
                          : "text-slate-200 hover:bg-slate-800"
                      }`}
                    >
                      {q.label}
                    </button>
                  ))}
                </div>
                <div className="border-t border-slate-800 pt-2">
                  <p className="px-2 py-1 text-[10px] uppercase tracking-wider text-slate-400 font-semibold">
                    Escala
                  </p>
                  <button
                    onClick={() => {
                      setScaleMode("fit");
                      setOpenMenu(null);
                    }}
                    className={`w-full text-left px-2 py-1.5 rounded-lg ${
                      scaleMode === "fit" ? "bg-blue-600/20 text-blue-300" : "hover:bg-slate-800"
                    }`}
                  >
                    Adaptar à tela
                  </button>
                  <button
                    onClick={() => {
                      setScaleMode("original");
                      setOpenMenu(null);
                    }}
                    className={`w-full text-left px-2 py-1.5 rounded-lg ${
                      scaleMode === "original" ? "bg-blue-600/20 text-blue-300" : "hover:bg-slate-800"
                    }`}
                  >
                    Tamanho original (1:1)
                  </button>
                </div>
                <div className="border-t border-slate-800 pt-2 space-y-1.5 px-2">
                  <label className="flex items-center justify-between cursor-pointer">
                    <span>Mostrar cursor remoto</span>
                    <input
                      type="checkbox"
                      checked={showRemoteCursor}
                      onChange={(e) => handleCursorToggle(e.target.checked)}
                    />
                  </label>
                  <label className="flex items-center justify-between cursor-pointer">
                    <span>Somente visualização</span>
                    <input
                      type="checkbox"
                      checked={viewOnly}
                      onChange={(e) => handleViewOnlyToggle(e.target.checked)}
                    />
                  </label>
                </div>
                <div className="border-t border-slate-800 pt-1">
                  <button
                    onClick={() => {
                      decoderRef.current?.reset();
                      clientRef.current?.refreshVideo(activeDisplay);
                      setOpenMenu(null);
                    }}
                    className="w-full text-left px-2 py-1.5 rounded-lg hover:bg-slate-800 text-slate-200"
                  >
                    Atualizar vídeo
                  </button>
                </div>
              </div>
            )}
          </div>

          {/* Actions dropdown */}
          <div className="relative">
            <button
              onClick={() => setOpenMenu(openMenu === "actions" ? null : "actions")}
              className="px-2.5 py-1.5 rounded-lg text-xs font-medium text-slate-200 hover:bg-slate-800 border border-slate-700/80 transition-colors"
            >
              Ações
            </button>
            {openMenu === "actions" && (
              <div className="absolute right-0 mt-1.5 w-56 bg-slate-900 border border-slate-700 rounded-xl shadow-2xl p-2 z-50 space-y-1 text-xs">
                <button
                  onClick={() => {
                    clientRef.current?.sendCtrlAltDel();
                    setOpenMenu(null);
                  }}
                  className="w-full text-left px-2 py-1.5 rounded-lg hover:bg-slate-800"
                >
                  Enviar Ctrl + Alt + Del
                </button>
                <button
                  onClick={() => {
                    clientRef.current?.sendLockScreen();
                    setOpenMenu(null);
                  }}
                  className="w-full text-left px-2 py-1.5 rounded-lg hover:bg-slate-800"
                >
                  Bloquear tela remota
                </button>
                <button
                  onClick={() => {
                    setClipboardModalOpen(true);
                    setOpenMenu(null);
                  }}
                  className="w-full text-left px-2 py-1.5 rounded-lg hover:bg-slate-800"
                >
                  Enviar texto (Clipboard)
                </button>
                <div className="border-t border-slate-800 pt-2 px-2">
                  <label className="flex items-center justify-between cursor-pointer">
                    <span>Desativar clipboard</span>
                    <input
                      type="checkbox"
                      checked={disableClipboard}
                      onChange={(e) => handleClipboardToggle(e.target.checked)}
                    />
                  </label>
                </div>
              </div>
            )}
          </div>

          <button
            onClick={handleScreenshot}
            title="Capturar screenshot (.png)"
            className="p-1.5 rounded-lg text-slate-300 hover:text-white hover:bg-slate-800 border border-slate-700/80 transition-colors"
          >
            <svg className="h-4 w-4" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
              <path d="M23 19a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4l2-3h6l2 3h4a2 2 0 0 1 2 2z" />
              <circle cx="12" cy="13" r="4" />
            </svg>
          </button>

          <button
            onClick={toggleFullscreen}
            title={isFullscreen ? "Sair da tela cheia" : "Tela cheia"}
            className="p-1.5 rounded-lg text-slate-300 hover:text-white hover:bg-slate-800 border border-slate-700/80 transition-colors"
          >
            <svg className="h-4 w-4" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
              <path d="M8 3H5a2 2 0 0 0-2 2v3m18 0V5a2 2 0 0 0-2-2h-3m0 18h3a2 2 0 0 0 2-2v-3M3 16v3a2 2 0 0 0 2 2h3" />
            </svg>
          </button>

          <button
            onClick={handleDisconnect}
            className="px-2.5 py-1.5 rounded-lg text-xs font-semibold bg-red-600 hover:bg-red-700 text-white transition-colors"
          >
            Desconectar
          </button>
        </div>
      </header>

      {/* Canvas stage */}
      <div
        className={`relative flex-1 bg-black flex items-center justify-center ${
          scaleMode === "original" ? "overflow-auto" : "overflow-hidden"
        }`}
      >
        <canvas
          ref={canvasRef}
          onMouseMove={handleMouseMove}
          onMouseDown={handleMouseDown}
          onMouseUp={handleMouseUp}
          onWheel={handleWheel}
          onContextMenu={(e) => e.preventDefault()}
          style={{ cursor: viewOnly ? "default" : cursorCss }}
          className={
            scaleMode === "fit"
              ? "max-w-full max-h-full w-auto h-auto object-contain outline-none"
              : "w-auto h-auto outline-none"
          }
          tabIndex={0}
        />

        {/* WebCodecs unsupported */}
        {!webCodecsOk && (
          <div className="absolute inset-0 bg-slate-950/95 flex items-center justify-center p-6">
            <div className="max-w-md bg-slate-900 border border-amber-500/40 rounded-2xl p-6 text-center space-y-3">
              <h2 className="text-lg font-bold text-amber-300">Navegador sem suporte a WebCodecs</h2>
              <p className="text-sm text-slate-300">
                Para renderizar vídeo em tempo real pelo navegador, acesse o painel via{" "}
                <strong>HTTPS</strong> usando uma versão recente do Chrome, Edge, Safari ou Firefox.
              </p>
              <Link
                href="/devices"
                className="inline-block px-4 py-2 rounded-xl bg-slate-800 hover:bg-slate-700 text-sm font-medium"
              >
                Voltar aos Dispositivos
              </Link>
            </div>
          </div>
        )}

        {/* Missing target */}
        {webCodecsOk && !deviceId && !rustdeskId && (
          <div className="absolute inset-0 bg-slate-950/95 flex items-center justify-center p-6">
            <div className="max-w-sm bg-slate-900 border border-slate-700 rounded-2xl p-6 text-center space-y-3">
              <p className="text-sm text-slate-300">Nenhum dispositivo informado para a sessão.</p>
              <Link
                href="/devices"
                className="inline-block px-4 py-2 rounded-xl bg-blue-600 hover:bg-blue-700 text-sm font-semibold"
              >
                Ir para Dispositivos
              </Link>
            </div>
          </div>
        )}

        {/* Connecting / authenticating overlay */}
        {webCodecsOk &&
          (deviceId || rustdeskId) &&
          (sessionState === "requesting_ticket" ||
            sessionState === "connecting" ||
            sessionState === "authenticating") && (
            <div className="absolute inset-0 bg-slate-950/85 backdrop-blur-sm flex items-center justify-center p-6">
              <div className="bg-slate-900 border border-slate-800 rounded-2xl px-8 py-6 text-center space-y-3 shadow-2xl">
                <div className="h-8 w-8 mx-auto rounded-full border-2 border-blue-500 border-t-transparent animate-spin" />
                <p className="text-sm font-medium">{statusLabel[sessionState]}</p>
                <p className="text-xs text-slate-400">{targetLabel}</p>
                <button
                  onClick={handleDisconnect}
                  className="mt-2 px-3 py-1.5 rounded-lg text-xs text-slate-300 hover:bg-slate-800 border border-slate-700"
                >
                  Cancelar
                </button>
              </div>
            </div>
          )}

        {/* No video frame hint (e.g. locked screen) */}
        {sessionState === "connected" && showNoFrameHint && !hasFirstFrame && (
          <div className="absolute bottom-6 left-1/2 -translate-x-1/2 max-w-md w-[calc(100%-2rem)] bg-slate-900/95 border border-amber-500/30 rounded-2xl px-5 py-4 shadow-2xl text-center space-y-3">
            <p className="text-xs text-amber-200">
              Conectado ao host, mas nenhum frame de vídeo chegou ainda. A tela remota pode estar
              bloqueada ou com o monitor desligado.
            </p>
            <div className="flex items-center justify-center gap-2">
              <button
                onClick={() => clientRef.current?.sendCtrlAltDel()}
                className="px-3 py-1.5 rounded-lg text-xs font-medium bg-amber-500/20 hover:bg-amber-500/30 text-amber-200 border border-amber-500/30"
              >
                Enviar Ctrl+Alt+Del
              </button>
              <button
                onClick={() => clientRef.current?.refreshVideo(activeDisplay)}
                className="px-3 py-1.5 rounded-lg text-xs font-medium bg-slate-800 hover:bg-slate-700 text-slate-200"
              >
                Atualizar vídeo
              </button>
            </div>
          </div>
        )}

        {/* Auth required modal */}
        {sessionState === "auth_required" && (
          <div className="absolute inset-0 bg-slate-950/85 backdrop-blur-sm flex items-center justify-center p-6">
            <form
              onSubmit={handleSubmitPassword}
              className="w-full max-w-sm bg-slate-900 border border-slate-700 rounded-2xl p-6 space-y-4 shadow-2xl"
            >
              <div>
                <h2 className="text-base font-bold">Senha de acesso remoto</h2>
                <p className="text-xs text-slate-400 mt-1">{authReason}</p>
              </div>
              <input
                type="password"
                autoFocus
                value={passwordInput}
                onChange={(e) => setPasswordInput(e.target.value)}
                placeholder="Digite a senha do dispositivo"
                className="w-full rounded-xl bg-slate-950 border border-slate-700 px-3.5 py-2.5 text-sm text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
              />
              <div className="flex gap-2 justify-end">
                <button
                  type="button"
                  onClick={handleDisconnect}
                  className="px-3 py-2 rounded-xl text-xs font-medium text-slate-300 hover:bg-slate-800"
                >
                  Cancelar
                </button>
                <button
                  type="submit"
                  className="px-4 py-2 rounded-xl text-xs font-semibold bg-blue-600 hover:bg-blue-700 text-white"
                >
                  Conectar
                </button>
              </div>
            </form>
          </div>
        )}

        {/* Closed / Error overlay */}
        {(sessionState === "closed" || sessionState === "error") && (
          <div className="absolute inset-0 bg-slate-950/90 backdrop-blur-sm flex items-center justify-center p-6">
            <div className="max-w-sm w-full bg-slate-900 border border-slate-700 rounded-2xl p-6 text-center space-y-4 shadow-2xl">
              <h2 className="text-base font-bold">
                {sessionState === "error" ? "Falha na sessão" : "Sessão encerrada"}
              </h2>
              {statusMessage && <p className="text-xs text-slate-300">{statusMessage}</p>}
              <div className="flex items-center justify-center gap-2">
                <button
                  onClick={handleReconnect}
                  className="px-4 py-2 rounded-xl text-xs font-semibold bg-blue-600 hover:bg-blue-700 text-white"
                >
                  Reconectar
                </button>
                <Link
                  href="/devices"
                  className="px-4 py-2 rounded-xl text-xs font-medium bg-slate-800 hover:bg-slate-700 text-slate-200"
                >
                  Dispositivos
                </Link>
              </div>
            </div>
          </div>
        )}

        {/* Send clipboard modal */}
        {clipboardModalOpen && (
          <div className="absolute inset-0 bg-slate-950/70 flex items-center justify-center p-6 z-40">
            <form
              onSubmit={handleSendClipboard}
              className="w-full max-w-md bg-slate-900 border border-slate-700 rounded-2xl p-5 space-y-3 shadow-2xl"
            >
              <h3 className="text-sm font-bold">Enviar texto para área de transferência remota</h3>
              <textarea
                rows={4}
                autoFocus
                value={clipboardDraft}
                onChange={(e) => setClipboardDraft(e.target.value)}
                placeholder="Cole aqui o texto para enviar ao host..."
                className="w-full rounded-xl bg-slate-950 border border-slate-700 p-3 text-xs text-white focus:outline-none focus:ring-2 focus:ring-blue-500 resize-none"
              />
              <div className="flex justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setClipboardModalOpen(false)}
                  className="px-3 py-1.5 rounded-lg text-xs text-slate-300 hover:bg-slate-800"
                >
                  Cancelar
                </button>
                <button
                  type="submit"
                  className="px-4 py-1.5 rounded-lg text-xs font-semibold bg-blue-600 hover:bg-blue-700 text-white"
                >
                  Enviar
                </button>
              </div>
            </form>
          </div>
        )}

        {/* Remote clipboard received toast */}
        {remoteClipboardToast && (
          <div className="absolute bottom-4 right-4 max-w-sm bg-slate-900 border border-slate-700 rounded-xl px-4 py-3 shadow-2xl flex items-center gap-3 z-40">
            <div className="flex-1 min-w-0">
              <p className="text-[11px] font-semibold text-blue-300">Texto recebido do host</p>
              <p className="text-xs text-slate-300 truncate">{remoteClipboardToast}</p>
            </div>
            <button
              onClick={() => {
                navigator.clipboard.writeText(remoteClipboardToast).catch(() => {});
                setRemoteClipboardToast(null);
              }}
              className="px-2.5 py-1 rounded-lg bg-blue-600 hover:bg-blue-700 text-xs font-medium text-white flex-shrink-0"
            >
              Copiar
            </button>
            <button
              onClick={() => setRemoteClipboardToast(null)}
              className="text-slate-400 hover:text-white text-xs"
            >
              ✕
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
