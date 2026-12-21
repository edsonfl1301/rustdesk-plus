"use client";

import { useEffect, useState } from "react";
import { canUseWebRemote, getActiveTenantId, listDevices, type Device } from "@/lib/api";
import { getStoredUser } from "@/lib/auth";

const RECENT_KEY = "rdp_web_recent_peers";

type RecentPeer = {
  rustdesk_id: string;
  device_id: string | null;
  name: string;
  last_connected_at: string;
};

function openWebUrl(params: { deviceId?: string | null; rustdeskId?: string; name?: string }) {
  const qs = new URLSearchParams();
  if (params.deviceId) qs.set("deviceId", params.deviceId);
  if (params.rustdeskId) qs.set("rustdeskId", params.rustdeskId);
  if (params.name) qs.set("name", params.name);
  const tid = getActiveTenantId();
  if (tid) qs.set("tid", tid);
  window.open(`/session?${qs.toString()}`, "_blank", "noopener,noreferrer");
}

function fmtId(id: string) {
  return id.replace(/(\d{3})(?=\d)/g, "$1 ");
}

export default function WebConnectPage() {
  const [peerId, setPeerId] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [recent, setRecent] = useState<RecentPeer[]>([]);
  const [onlineDevices, setOnlineDevices] = useState<Device[]>([]);
  const user = getStoredUser();
  const allowed = canUseWebRemote(user);

  useEffect(() => {
    const id = requestAnimationFrame(() => {
      try {
        const raw = localStorage.getItem(RECENT_KEY);
        if (raw) setRecent(JSON.parse(raw) as RecentPeer[]);
      } catch {
        // ignore storage errors
      }
    });
    if (allowed) {
      listDevices({ online: true })
        .then((list) => setOnlineDevices(list.filter((d) => /^\d+$/.test(d.rustdesk_id)).slice(0, 8)))
        .catch(() => {});
    }
    return () => cancelAnimationFrame(id);
  }, [allowed]);

  function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    const clean = peerId.replace(/\s+/g, "");
    if (!/^\d{5,15}$/.test(clean)) {
      setError("Informe um ID RustDesk numérico válido (5 a 15 dígitos).");
      return;
    }
    openWebUrl({ rustdeskId: clean, name: fmtId(clean) });
  }

  if (!allowed) {
    return (
      <div className="p-8 max-w-xl mx-auto">
        <div className="bg-white border border-slate-200 rounded-2xl p-6 text-center space-y-2">
          <h1 className="text-lg font-bold text-slate-900">Acesso Remoto Web</h1>
          <p className="text-sm text-slate-500">
            Seu perfil (<strong>{user?.role}</strong>) possui acesso somente leitura e não pode
            iniciar sessões remotas pelo navegador.
          </p>
        </div>
      </div>
    );
  }

  return (
    <div className="p-6 max-w-4xl mx-auto space-y-8">
      {/* HopToDesk Web inspired centered card */}
      <div className="max-w-md mx-auto bg-white border border-slate-200 rounded-2xl shadow-sm p-8 text-center space-y-5">
        <div className="h-12 w-12 mx-auto rounded-2xl bg-blue-600 flex items-center justify-center shadow-sm">
          <svg className="h-6 w-6 text-white" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
            <rect x="2" y="3" width="20" height="14" rx="2" />
            <line x1="8" y1="21" x2="16" y2="21" />
            <line x1="12" y1="17" x2="12" y2="21" />
          </svg>
        </div>
        <div>
          <h1 className="text-xl font-bold text-slate-900">Conectar a um dispositivo</h1>
          <p className="text-sm text-slate-500 mt-1">
            Digite o ID exibido no aplicativo RustDesk do outro computador para abrir direto no navegador.
          </p>
        </div>

        <form onSubmit={handleSubmit} className="space-y-3 text-left">
          <label className="block text-xs font-semibold text-slate-500 uppercase tracking-wide">
            ID do dispositivo
          </label>
          <input
            type="text"
            inputMode="numeric"
            value={peerId}
            onChange={(e) => setPeerId(e.target.value)}
            placeholder="Ex: 434 203 790"
            className="w-full rounded-xl border border-slate-200 px-4 py-3 text-sm font-mono text-slate-900 focus:outline-none focus:ring-2 focus:ring-blue-500 focus:border-transparent"
          />
          {error && <p className="text-xs text-red-600">{error}</p>}
          <button
            type="submit"
            className="w-full rounded-xl bg-blue-600 hover:bg-blue-700 text-white py-3 text-sm font-semibold transition-colors"
          >
            Conectar no navegador
          </button>
        </form>

        <div className="flex items-center justify-center gap-1.5 text-xs text-slate-400">
          <svg className="h-3.5 w-3.5" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
            <rect x="3" y="11" width="18" height="11" rx="2" />
            <path d="M7 11V7a5 5 0 0 1 10 0v4" />
          </svg>
          <span>Criptografado de ponta a ponta (NaCl)</span>
        </div>
      </div>

      {/* Online quick-pick */}
      {onlineDevices.length > 0 && (
        <div className="space-y-3">
          <h2 className="text-xs font-semibold text-slate-500 uppercase tracking-wide">
            Hosts online agora
          </h2>
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
            {onlineDevices.map((d) => (
              <button
                key={d.id}
                onClick={() =>
                  openWebUrl({
                    deviceId: d.id,
                    name: d.alias || d.hostname || d.rustdesk_id,
                  })
                }
                className="text-left bg-white border border-slate-200 hover:border-blue-400 hover:shadow-sm rounded-xl p-3.5 transition-all space-y-1"
              >
                <div className="flex items-center gap-2">
                  <span className="h-2 w-2 rounded-full bg-emerald-500 flex-shrink-0" />
                  <span className="text-sm font-semibold text-slate-900 truncate">
                    {d.alias || d.hostname || d.rustdesk_id}
                  </span>
                </div>
                <p className="text-xs font-mono text-slate-400">{fmtId(d.rustdesk_id)}</p>
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Recent connections */}
      {recent.length > 0 && (
        <div className="space-y-3">
          <h2 className="text-xs font-semibold text-slate-500 uppercase tracking-wide">
            Conexões recentes
          </h2>
          <div className="bg-white border border-slate-200 rounded-2xl divide-y divide-slate-100">
            {recent.map((r) => (
              <div
                key={r.rustdesk_id}
                className="px-4 py-3 flex items-center justify-between gap-3"
              >
                <div className="min-w-0">
                  <p className="text-sm font-medium text-slate-900 truncate">{r.name}</p>
                  <p className="text-xs font-mono text-slate-400">{fmtId(r.rustdesk_id)}</p>
                </div>
                <button
                  onClick={() =>
                    openWebUrl({
                      deviceId: r.device_id,
                      rustdeskId: r.device_id ? undefined : r.rustdesk_id,
                      name: r.name,
                    })
                  }
                  className="px-3 py-1.5 rounded-lg bg-slate-900 hover:bg-blue-600 text-white text-xs font-semibold transition-colors flex-shrink-0"
                >
                  Reconectar
                </button>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
