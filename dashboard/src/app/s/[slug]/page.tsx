"use client";

import { useEffect, useState } from "react";
import { useParams } from "next/navigation";
import {
  getPublicModuleMeta,
  moduleDownloadUrl,
  moduleLogoUrl,
  type PublicModuleMeta,
} from "@/lib/api";

function isDarkHex(hex: string): boolean {
  const c = hex.replace("#", "");
  if (c.length !== 6) return true;
  const r = parseInt(c.slice(0, 2), 16);
  const g = parseInt(c.slice(2, 4), 16);
  const b = parseInt(c.slice(4, 6), 16);
  return 0.299 * r + 0.587 * g + 0.114 * b < 145;
}

export default function PublicModuleDownloadPage() {
  const params = useParams<{ slug: string }>();
  const slug = typeof params?.slug === "string" ? params.slug : "";
  const [meta, setMeta] = useState<PublicModuleMeta | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!slug) return;
    getPublicModuleMeta(slug)
      .then(setMeta)
      .catch((e) => setError(e instanceof Error ? e.message : "Módulo não encontrado"));
  }, [slug]);

  if (error) {
    return (
      <div className="min-h-screen bg-slate-100 flex items-center justify-center p-6">
        <div className="max-w-sm w-full bg-white rounded-2xl border border-slate-200 p-8 text-center space-y-3 shadow-sm">
          <h1 className="text-lg font-bold text-slate-900">Link não encontrado</h1>
          <p className="text-sm text-slate-500">
            Este módulo de suporte não existe ou foi removido pelo administrador.
          </p>
        </div>
      </div>
    );
  }

  if (!meta) {
    return (
      <div className="min-h-screen bg-slate-100 flex items-center justify-center p-6">
        <div className="h-8 w-8 rounded-full border-2 border-blue-600 border-t-transparent animate-spin" />
      </div>
    );
  }

  const darkHeader = isDarkHex(meta.header_color);
  const titleColor = darkHeader ? "#FFFFFF" : "#0F172A";
  const subColor = darkHeader ? "#CBD5E1" : "#475569";
  const isQS = meta.module_type === "quicksupport";
  const displayTitle = meta.title || meta.name;

  return (
    <div className="min-h-screen bg-slate-100 flex flex-col items-center justify-center p-6">
      <main className="w-full max-w-lg rounded-3xl overflow-hidden bg-white shadow-xl border border-slate-200">
        <header
          className="px-8 py-8 flex items-center gap-4"
          style={{ backgroundColor: meta.header_color }}
        >
          {meta.has_logo && (
            // eslint-disable-next-line @next/next/no-img-element
            <img
              src={moduleLogoUrl(meta.slug, meta.updated_at)}
              alt={displayTitle}
              className="h-14 max-w-[140px] object-contain flex-shrink-0"
            />
          )}
          <div className="min-w-0">
            <span
              className="inline-block text-[10px] font-bold uppercase tracking-wider px-2 py-0.5 rounded-full mb-1.5"
              style={{
                backgroundColor: darkHeader ? "rgba(255,255,255,0.16)" : "rgba(15,23,42,0.08)",
                color: titleColor,
              }}
            >
              {isQS ? "Suporte Rápido" : "Acesso Desassistido"}
            </span>
            <h1 className="text-xl font-bold truncate" style={{ color: titleColor }}>
              {displayTitle}
            </h1>
            {meta.company_name && (
              <p className="text-xs truncate mt-0.5" style={{ color: subColor }}>
                {meta.company_name}
              </p>
            )}
          </div>
        </header>

        <div className="p-8 space-y-6">
          <p className="text-sm text-slate-600 leading-relaxed">
            {meta.welcome_text ||
              (isQS
                ? "Baixe e execute o aplicativo abaixo. Nenhuma instalação permanente será feita no seu computador."
                : "Baixe e execute o instalador abaixo para configurar o acesso remoto gerenciado nesta máquina.")}
          </p>

          <a
            href={moduleDownloadUrl(meta.slug)}
            className="w-full flex items-center justify-center gap-2 rounded-2xl py-3.5 px-6 text-sm font-bold text-white shadow-md hover:opacity-95 transition-opacity"
            style={{ backgroundColor: meta.accent_color }}
          >
            <svg className="h-5 w-5" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2">
              <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
              <polyline points="7 10 12 15 17 10" />
              <line x1="12" y1="15" x2="12" y2="3" />
            </svg>
            Baixar para Windows (.exe)
          </a>

          <ol className="space-y-2.5 text-xs text-slate-600">
            <li className="flex gap-2.5">
              <span className="h-5 w-5 rounded-full bg-slate-100 text-slate-700 font-bold flex items-center justify-center flex-shrink-0">
                1
              </span>
              <span>Clique no botão acima para baixar <strong>{meta.file_name || meta.slug}.exe</strong>.</span>
            </li>
            <li className="flex gap-2.5">
              <span className="h-5 w-5 rounded-full bg-slate-100 text-slate-700 font-bold flex items-center justify-center flex-shrink-0">
                2
              </span>
              <span>
                {isQS
                  ? "Abra o arquivo baixado (não precisa ser administrador)."
                  : "Execute o instalador como administrador e clique em Instalar."}
              </span>
            </li>
            <li className="flex gap-2.5">
              <span className="h-5 w-5 rounded-full bg-slate-100 text-slate-700 font-bold flex items-center justify-center flex-shrink-0">
                3
              </span>
              <span>
                {isQS
                  ? "Informe o ID exibido na tela ao técnico e aguarde o atendimento."
                  : "Aguarde a conclusão. A máquina aparecerá automaticamente no painel."}
              </span>
            </li>
          </ol>

          <footer className="pt-4 border-t border-slate-100 flex items-center justify-between text-[11px] text-slate-400">
            <span>Powered by RustDesk</span>
            {meta.support_url && (
              <a
                href={meta.support_url}
                target="_blank"
                rel="noopener noreferrer"
                className="text-blue-600 hover:underline truncate max-w-[200px]"
              >
                {meta.support_url}
              </a>
            )}
          </footer>
        </div>
      </main>
    </div>
  );
}
