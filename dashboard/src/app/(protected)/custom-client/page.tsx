"use client";

import { useEffect, useState } from "react";
import {
  createCustomModule,
  deleteCustomModule,
  deleteModuleIcon,
  deleteModuleLogo,
  listBranches,
  listCustomModules,
  moduleDownloadUrl,
  moduleIconUrl,
  moduleInstallScriptUrl,
  moduleLogoUrl,
  updateCustomModule,
  uploadModuleIcon,
  uploadModuleLogo,
  type Branch,
  type CustomModule,
  type CustomModulePasswordMode,
  type CustomModulePayload,
  type CustomModuleType,
} from "@/lib/api";

const HEADER_SWATCHES = ["#0F172A", "#1E293B", "#1E3A8A", "#064E3B", "#4C1D95", "#7F1D1D", "#F8FAFC"];
const ACCENT_SWATCHES = ["#2563EB", "#0891B2", "#059669", "#7C3AED", "#DC2626", "#D97706"];

function slugify(input: string): string {
  return input
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60);
}

function isDarkHex(hex: string): boolean {
  const c = hex.replace("#", "");
  if (c.length !== 6) return true;
  const r = parseInt(c.slice(0, 2), 16);
  const g = parseInt(c.slice(2, 4), 16);
  const b = parseInt(c.slice(4, 6), 16);
  return 0.299 * r + 0.587 * g + 0.114 * b < 145;
}

async function resizeImageToPngBlob(
  file: File,
  maxW: number,
  maxH: number,
  square: boolean,
): Promise<Blob> {
  const url = URL.createObjectURL(file);
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("Não foi possível ler a imagem."));
      el.src = url;
    });
    const canvas = document.createElement("canvas");
    if (square) {
      canvas.width = maxW;
      canvas.height = maxH;
      const ctx = canvas.getContext("2d");
      if (!ctx) throw new Error("Canvas indisponível.");
      const scale = Math.min(maxW / img.width, maxH / img.height);
      const dw = img.width * scale;
      const dh = img.height * scale;
      ctx.drawImage(img, (maxW - dw) / 2, (maxH - dh) / 2, dw, dh);
    } else {
      const scale = Math.min(1, maxW / img.width, maxH / img.height);
      canvas.width = Math.max(1, Math.round(img.width * scale));
      canvas.height = Math.max(1, Math.round(img.height * scale));
      const ctx = canvas.getContext("2d");
      if (!ctx) throw new Error("Canvas indisponível.");
      ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
    }
    const blob = await new Promise<Blob | null>((resolve) =>
      canvas.toBlob((b) => resolve(b), "image/png"),
    );
    if (!blob) throw new Error("Falha ao converter imagem para PNG.");
    return blob;
  } finally {
    URL.revokeObjectURL(url);
  }
}

function emptyPayload(type: CustomModuleType): CustomModulePayload {
  return {
    module_type: type,
    name: "",
    slug: "",
    file_name: "",
    title: type === "quicksupport" ? "Suporte Rápido" : "Acesso Remoto",
    welcome_text:
      type === "quicksupport"
        ? "Informe o ID abaixo ao técnico. Ao fechar esta janela, o acesso é encerrado."
        : "Instalação de Acesso Remoto Gerenciado",
    company_name: "",
    support_url: "",
    header_color: "#0F172A",
    accent_color: type === "quicksupport" ? "#0891B2" : "#2563EB",
    password_mode: "tenant",
    branch_id: null,
  };
}

function ModuleWindowPreview({
  form,
  logoPreview,
}: {
  form: CustomModulePayload;
  logoPreview: string | null;
}) {
  const darkHeader = isDarkHex(form.header_color);
  const titleColor = darkHeader ? "#FFFFFF" : "#0F172A";
  const subColor = darkHeader ? "#CBD5E1" : "#475569";

  return (
    <div className="rounded-xl overflow-hidden border border-slate-300 shadow-lg bg-slate-50 select-none">
      {/* Fake Windows title bar */}
      <div className="h-7 bg-slate-200 border-b border-slate-300 px-3 flex items-center justify-between text-[11px] text-slate-600">
        <span className="truncate font-medium">
          {(form.title || (form.module_type === "quicksupport" ? "Suporte Rápido" : "RustDesk Plus"))}
          {form.module_type === "quicksupport" ? " — Suporte Rápido" : " — Instalação"}
        </span>
        <span className="flex items-center gap-2 text-slate-400">
          <span>—</span>
          <span>×</span>
        </span>
      </div>

      {/* Header */}
      <div
        className="px-6 py-5 flex items-center gap-3.5"
        style={{ backgroundColor: form.header_color || "#0F172A" }}
      >
        {logoPreview ? (
          // eslint-disable-next-line @next/next/no-img-element
          <img
            src={logoPreview}
            alt="Logo preview"
            className="h-12 max-w-[110px] object-contain flex-shrink-0"
          />
        ) : (
          <span
            className="h-3.5 w-3.5 rounded-full flex-shrink-0"
            style={{ backgroundColor: form.accent_color || "#2563EB" }}
          />
        )}
        <div className="min-w-0">
          <div className="text-base font-bold truncate" style={{ color: titleColor }}>
            {form.title || (form.module_type === "quicksupport" ? "Suporte Rápido" : "RustDesk Plus")}
          </div>
          <div className="text-xs truncate" style={{ color: subColor }}>
            {form.module_type === "quicksupport"
              ? form.company_name || "Suporte Remoto Rápido"
              : form.welcome_text || "Instalação de Acesso Remoto Gerenciado"}
          </div>
        </div>
      </div>

      {/* Body */}
      <div className="p-6 space-y-4">
        {form.module_type === "quicksupport" ? (
          <>
            <p className="text-xs text-slate-700 leading-relaxed">
              {form.welcome_text ||
                "Informe o ID abaixo ao técnico. Ao fechar esta janela, o acesso é encerrado."}
            </p>
            <div className="rounded-xl bg-white border border-slate-200 p-4 flex items-center justify-between gap-3">
              <div>
                <div className="text-[10px] font-bold tracking-wider text-slate-400">
                  SEU ID DE SUPORTE
                </div>
                <div
                  className="text-2xl font-bold font-mono tracking-wide mt-0.5"
                  style={{ color: form.accent_color || "#0891B2" }}
                >
                  434 203 790
                </div>
                {form.password_mode === "one_time" && (
                  <div className="text-[11px] font-semibold text-slate-500 mt-1">
                    SENHA DA SESSÃO: K8P4M2X9
                  </div>
                )}
              </div>
              <div className="flex flex-col gap-1.5">
                <span className="px-3 py-1.5 rounded-md bg-slate-100 border border-slate-300 text-[11px] font-semibold text-slate-700 text-center">
                  Copiar ID
                </span>
                {form.password_mode === "one_time" && (
                  <span className="px-3 py-1 rounded-md bg-slate-100 border border-slate-300 text-[10px] font-semibold text-slate-600 text-center">
                    Copiar Senha
                  </span>
                )}
              </div>
            </div>
            <p className="text-[11px] text-slate-500">
              Pronto para atendimento — aguarde o técnico conectar.
            </p>
          </>
        ) : (
          <div className="space-y-3">
            {[
              "Parar processos existentes",
              "Baixar e instalar RustDesk",
              "Configurar servidor e senha",
              "Ativar serviço de inicialização",
            ].map((step, i) => (
              <div key={step} className="flex items-center gap-3 text-xs">
                <span
                  className="h-6 w-6 rounded-full flex items-center justify-center text-[11px] font-bold text-white"
                  style={{
                    backgroundColor: i === 0 ? form.accent_color || "#2563EB" : "#CBD5E1",
                  }}
                >
                  {i + 1}
                </span>
                <span className={i === 0 ? "text-slate-800 font-semibold" : "text-slate-400"}>
                  {step}
                </span>
              </div>
            ))}
            <div className="pt-2 flex justify-center">
              <span
                className="px-8 py-2 rounded-lg text-xs font-semibold text-white"
                style={{ backgroundColor: form.accent_color || "#2563EB" }}
              >
                Instalar
              </span>
            </div>
          </div>
        )}

        <div className="pt-2 border-t border-slate-200 flex items-center justify-between text-[10px] text-slate-400">
          <span>Powered by RustDesk</span>
          {form.support_url && <span className="truncate max-w-[200px]">{form.support_url}</span>}
        </div>
      </div>
    </div>
  );
}

export default function CustomModulesPage() {
  const [modules, setModules] = useState<CustomModule[]>([]);
  const [branches, setBranches] = useState<Branch[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  // Editor state
  const [editingId, setEditingId] = useState<string | "new" | null>(null);
  const [form, setForm] = useState<CustomModulePayload>(emptyPayload("host"));
  const [slugTouched, setSlugTouched] = useState(false);
  const [logoBlob, setLogoBlob] = useState<Blob | null>(null);
  const [logoPreview, setLogoPreview] = useState<string | null>(null);
  const [iconBlob, setIconBlob] = useState<Blob | null>(null);
  const [iconPreview, setIconPreview] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  async function refresh() {
    setLoading(true);
    setError(null);
    try {
      const [mods, brs] = await Promise.all([listCustomModules(), listBranches()]);
      setModules(mods);
      setBranches(brs);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Erro ao carregar módulos.");
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    let cancelled = false;
    Promise.all([listCustomModules(), listBranches()])
      .then(([mods, brs]) => {
        if (cancelled) return;
        setModules(mods);
        setBranches(brs);
      })
      .catch((e) => {
        if (cancelled) return;
        setError(e instanceof Error ? e.message : "Erro ao carregar módulos.");
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  function openNew(type: CustomModuleType) {
    setEditingId("new");
    setForm(emptyPayload(type));
    setSlugTouched(false);
    setLogoBlob(null);
    setLogoPreview(null);
    setIconBlob(null);
    setIconPreview(null);
    setError(null);
    setNotice(null);
  }

  function openEdit(m: CustomModule) {
    setEditingId(m.id);
    setForm({
      module_type: m.module_type,
      name: m.name,
      slug: m.slug,
      file_name: m.file_name,
      title: m.title,
      welcome_text: m.welcome_text,
      company_name: m.company_name,
      support_url: m.support_url,
      header_color: m.header_color,
      accent_color: m.accent_color,
      password_mode: m.password_mode,
      branch_id: m.branch_id,
    });
    setSlugTouched(true);
    setLogoBlob(null);
    setLogoPreview(m.has_logo ? moduleLogoUrl(m.slug, m.updated_at) : null);
    setIconBlob(null);
    setIconPreview(m.has_icon ? moduleIconUrl(m.slug, m.updated_at) : null);
    setError(null);
    setNotice(null);
  }

  async function handleLogoSelect(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    try {
      const blob = await resizeImageToPngBlob(file, 400, 120, false);
      setLogoBlob(blob);
      setLogoPreview(URL.createObjectURL(blob));
    } catch (err) {
      setError(err instanceof Error ? err.message : "Logo inválido.");
    }
  }

  async function handleIconSelect(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    try {
      const blob = await resizeImageToPngBlob(file, 256, 256, true);
      setIconBlob(blob);
      setIconPreview(URL.createObjectURL(blob));
    } catch (err) {
      setError(err instanceof Error ? err.message : "Ícone inválido.");
    }
  }

  async function handleSave(e: React.FormEvent) {
    e.preventDefault();
    setSaving(true);
    setError(null);
    setNotice(null);
    try {
      const saved =
        editingId === "new"
          ? await createCustomModule(form)
          : await updateCustomModule(editingId!, form);

      if (logoBlob) {
        await uploadModuleLogo(saved.id, logoBlob);
      }
      if (iconBlob) {
        await uploadModuleIcon(saved.id, iconBlob);
      }
      await refresh();
      setEditingId(null);
      setNotice("Módulo salvo! O executável será gerado em ~2 segundos no primeiro download.");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Erro ao salvar módulo.");
    } finally {
      setSaving(false);
    }
  }

  async function handleDelete(m: CustomModule) {
    if (!window.confirm(`Excluir o módulo "${m.name}" (/s/${m.slug})?`)) return;
    try {
      await deleteCustomModule(m.id);
      await refresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Erro ao excluir módulo.");
    }
  }

  function copyText(key: string, text: string) {
    navigator.clipboard.writeText(text).then(() => {
      setCopiedId(key);
      setTimeout(() => setCopiedId(null), 2000);
    });
  }

  const origin = typeof window !== "undefined" ? window.location.origin : "";
  const inputCls =
    "mt-1 w-full rounded-xl border border-slate-200 bg-white px-3 py-2 text-sm text-slate-800 focus:outline-none focus:ring-2 focus:ring-blue-500/40";
  const labelCls = "block text-xs font-semibold text-slate-600";

  return (
    <div className="p-6 max-w-6xl space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-2xl font-bold text-slate-900">Módulos Personalizados</h1>
          <p className="text-sm text-slate-500 mt-0.5">
            Crie instaladores <strong>Host</strong> (desassistido) e <strong>QuickSupport</strong> (suporte rápido) em segundos, com logo, cores e link próprio.
          </p>
        </div>
        {!editingId && (
          <div className="flex gap-2">
            <button
              onClick={() => openNew("quicksupport")}
              className="rounded-xl bg-cyan-600 hover:bg-cyan-700 text-white px-4 py-2 text-xs font-semibold transition-colors"
            >
              + Novo QuickSupport
            </button>
            <button
              onClick={() => openNew("host")}
              className="rounded-xl bg-blue-600 hover:bg-blue-700 text-white px-4 py-2 text-xs font-semibold transition-colors"
            >
              + Novo Host
            </button>
          </div>
        )}
      </div>

      {error && (
        <div className="rounded-xl border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-700">
          {error}
        </div>
      )}
      {notice && (
        <div className="rounded-xl border border-emerald-200 bg-emerald-50 px-4 py-3 text-sm text-emerald-700">
          {notice}
        </div>
      )}

      {/* Editor Split View */}
      {editingId && (
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-6 items-start">
          <form
            onSubmit={handleSave}
            className="lg:col-span-7 rounded-2xl border border-slate-200 bg-white p-5 space-y-4 shadow-sm"
          >
            <div className="flex items-center justify-between border-b border-slate-100 pb-3">
              <h2 className="text-sm font-bold text-slate-800">
                {editingId === "new" ? "Criar novo módulo" : "Editar módulo"}
              </h2>
              <button
                type="button"
                onClick={() => setEditingId(null)}
                className="text-xs text-slate-400 hover:text-slate-700"
              >
                Cancelar
              </button>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div>
                <label className={labelCls}>Tipo de módulo</label>
                <select
                  className={inputCls}
                  value={form.module_type}
                  onChange={(e) => {
                    const nextType = e.target.value as CustomModuleType;
                    setForm((f) => ({
                      ...f,
                      module_type: nextType,
                      password_mode: nextType === "host" ? "tenant" : f.password_mode,
                    }));
                  }}
                >
                  <option value="host">Host (Acesso Desassistido)</option>
                  <option value="quicksupport">QuickSupport (Suporte Rápido)</option>
                </select>
              </div>
              <div>
                <label className={labelCls}>Filial destino (opcional)</label>
                <select
                  className={inputCls}
                  value={form.branch_id ?? ""}
                  onChange={(e) => setForm((f) => ({ ...f, branch_id: e.target.value || null }))}
                >
                  <option value="">Sem filial padrão</option>
                  {branches.map((b) => (
                    <option key={b.id} value={b.id}>
                      {b.name}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div>
                <label className={labelCls}>Nome interno *</label>
                <input
                  className={inputCls}
                  required
                  value={form.name}
                  placeholder="Ex.: Central Médica — Suporte"
                  onChange={(e) => {
                    const name = e.target.value;
                    setForm((f) => ({
                      ...f,
                      name,
                      slug: slugTouched ? f.slug : slugify(name),
                    }));
                  }}
                />
              </div>
              <div>
                <label className={labelCls}>Link público (/s/slug) *</label>
                <input
                  className={`${inputCls} font-mono`}
                  required
                  value={form.slug}
                  placeholder="central-medica-suporte"
                  onChange={(e) => {
                    setSlugTouched(true);
                    setForm((f) => ({ ...f, slug: e.target.value.toLowerCase() }));
                  }}
                />
              </div>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div>
                <label className={labelCls}>Título da janela</label>
                <input
                  className={inputCls}
                  value={form.title}
                  placeholder="Alfa Estelar Suporte"
                  onChange={(e) => setForm((f) => ({ ...f, title: e.target.value }))}
                />
              </div>
              <div>
                <label className={labelCls}>Nome do arquivo (.exe)</label>
                <input
                  className={inputCls}
                  value={form.file_name}
                  placeholder="Suporte-AlfaEstelar"
                  onChange={(e) => setForm((f) => ({ ...f, file_name: e.target.value }))}
                />
              </div>
            </div>

            <div>
              <label className={labelCls}>Mensagem de boas-vindas</label>
              <input
                className={inputCls}
                value={form.welcome_text}
                placeholder="Informe o ID abaixo ao técnico..."
                onChange={(e) => setForm((f) => ({ ...f, welcome_text: e.target.value }))}
              />
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div>
                <label className={labelCls}>Empresa</label>
                <input
                  className={inputCls}
                  value={form.company_name}
                  placeholder="Alfa Estelar TI"
                  onChange={(e) => setForm((f) => ({ ...f, company_name: e.target.value }))}
                />
              </div>
              <div>
                <label className={labelCls}>Site / Link de suporte</label>
                <input
                  className={inputCls}
                  value={form.support_url}
                  placeholder="https://alfaestelar.com.br"
                  onChange={(e) => setForm((f) => ({ ...f, support_url: e.target.value }))}
                />
              </div>
            </div>

            {form.module_type === "quicksupport" && (
              <div>
                <label className={labelCls}>Senha no QuickSupport</label>
                <select
                  className={inputCls}
                  value={form.password_mode}
                  onChange={(e) =>
                    setForm((f) => ({
                      ...f,
                      password_mode: e.target.value as CustomModulePasswordMode,
                    }))
                  }
                >
                  <option value="tenant">
                    Usar senha do cliente (você clica em Web e entra direto)
                  </option>
                  <option value="one_time">
                    Gerar senha temporária aleatória na tela do cliente
                  </option>
                </select>
              </div>
            )}

            {/* Colors */}
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div>
                <label className={labelCls}>Cor do cabeçalho</label>
                <div className="mt-1.5 flex items-center gap-2">
                  <input
                    type="color"
                    value={form.header_color}
                    onChange={(e) => setForm((f) => ({ ...f, header_color: e.target.value.toUpperCase() }))}
                    className="h-9 w-10 rounded-lg border border-slate-200 cursor-pointer"
                  />
                  <input
                    className="flex-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-mono uppercase"
                    value={form.header_color}
                    onChange={(e) => setForm((f) => ({ ...f, header_color: e.target.value.toUpperCase() }))}
                  />
                </div>
                <div className="mt-1.5 flex gap-1.5">
                  {HEADER_SWATCHES.map((c) => (
                    <button
                      type="button"
                      key={c}
                      onClick={() => setForm((f) => ({ ...f, header_color: c }))}
                      className="h-5 w-5 rounded-full border border-slate-300"
                      style={{ backgroundColor: c }}
                      title={c}
                    />
                  ))}
                </div>
              </div>

              <div>
                <label className={labelCls}>Cor principal (botão / ID)</label>
                <div className="mt-1.5 flex items-center gap-2">
                  <input
                    type="color"
                    value={form.accent_color}
                    onChange={(e) => setForm((f) => ({ ...f, accent_color: e.target.value.toUpperCase() }))}
                    className="h-9 w-10 rounded-lg border border-slate-200 cursor-pointer"
                  />
                  <input
                    className="flex-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-mono uppercase"
                    value={form.accent_color}
                    onChange={(e) => setForm((f) => ({ ...f, accent_color: e.target.value.toUpperCase() }))}
                  />
                </div>
                <div className="mt-1.5 flex gap-1.5">
                  {ACCENT_SWATCHES.map((c) => (
                    <button
                      type="button"
                      key={c}
                      onClick={() => setForm((f) => ({ ...f, accent_color: c }))}
                      className="h-5 w-5 rounded-full border border-slate-300"
                      style={{ backgroundColor: c }}
                      title={c}
                    />
                  ))}
                </div>
              </div>
            </div>

            {/* Logo & Icon uploads */}
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div className="rounded-xl border border-slate-200 p-3 space-y-2">
                <label className={labelCls}>Logo da janela e página (PNG)</label>
                <div className="flex items-center gap-2">
                  {logoPreview && (
                    // eslint-disable-next-line @next/next/no-img-element
                    <img
                      src={logoPreview}
                      alt="Logo"
                      className="h-9 max-w-[80px] object-contain rounded border border-slate-200 bg-slate-800 p-1"
                    />
                  )}
                  <label className="cursor-pointer rounded-lg bg-slate-100 hover:bg-slate-200 px-3 py-1.5 text-xs font-semibold text-slate-700">
                    Escolher imagem
                    <input type="file" accept="image/*" className="hidden" onChange={handleLogoSelect} />
                  </label>
                  {logoPreview && editingId !== "new" && !logoBlob && (
                    <button
                      type="button"
                      onClick={async () => {
                        await deleteModuleLogo(editingId);
                        setLogoPreview(null);
                      }}
                      className="text-xs text-red-500 hover:underline"
                    >
                      Remover
                    </button>
                  )}
                </div>
              </div>

              <div className="rounded-xl border border-slate-200 p-3 space-y-2">
                <label className={labelCls}>Ícone do .exe (256×256)</label>
                <div className="flex items-center gap-2">
                  {iconPreview && (
                    // eslint-disable-next-line @next/next/no-img-element
                    <img
                      src={iconPreview}
                      alt="Ícone"
                      className="h-9 w-9 object-contain rounded border border-slate-200 bg-slate-50"
                    />
                  )}
                  <label className="cursor-pointer rounded-lg bg-slate-100 hover:bg-slate-200 px-3 py-1.5 text-xs font-semibold text-slate-700">
                    Escolher ícone
                    <input type="file" accept="image/*" className="hidden" onChange={handleIconSelect} />
                  </label>
                  {iconPreview && editingId !== "new" && !iconBlob && (
                    <button
                      type="button"
                      onClick={async () => {
                        await deleteModuleIcon(editingId);
                        setIconPreview(null);
                      }}
                      className="text-xs text-red-500 hover:underline"
                    >
                      Remover
                    </button>
                  )}
                </div>
              </div>
            </div>

            <div className="pt-2 flex items-center justify-end gap-2">
              <button
                type="button"
                onClick={() => setEditingId(null)}
                className="rounded-xl px-4 py-2 text-xs font-semibold text-slate-600 hover:bg-slate-100"
              >
                Cancelar
              </button>
              <button
                type="submit"
                disabled={saving}
                className="rounded-xl bg-blue-600 hover:bg-blue-700 disabled:opacity-50 px-5 py-2 text-xs font-semibold text-white"
              >
                {saving ? "Salvando..." : "Salvar módulo"}
              </button>
            </div>
          </form>

          {/* Live Preview */}
          <div className="lg:col-span-5 space-y-3 lg:sticky lg:top-6">
            <div className="text-xs font-bold uppercase tracking-wider text-slate-400">
              Pré-visualização ao vivo (Windows)
            </div>
            <ModuleWindowPreview form={form} logoPreview={logoPreview} />
            <div className="rounded-xl border border-slate-200 bg-white px-4 py-3 text-xs text-slate-500">
              Link público de download:{" "}
              <span className="font-mono text-blue-600 break-all">
                {origin}/s/{form.slug || "seu-slug"}
              </span>
            </div>
          </div>
        </div>
      )}

      {/* List of existing modules */}
      {!editingId && (
        loading ? (
          <div className="text-sm text-slate-400">Carregando módulos...</div>
        ) : modules.length === 0 ? (
          <div className="rounded-2xl border border-dashed border-slate-300 bg-white p-10 text-center space-y-3">
            <p className="text-sm font-semibold text-slate-700">
              Nenhum módulo personalizado criado ainda.
            </p>
            <p className="text-xs text-slate-400 max-w-md mx-auto">
              Crie um módulo <strong>Host</strong> para instalar acesso permanente nos clientes ou um{" "}
              <strong>QuickSupport</strong> para suporte rápido sem instalação.
            </p>
            <div className="flex justify-center gap-2 pt-2">
              <button
                onClick={() => openNew("quicksupport")}
                className="rounded-xl bg-cyan-600 hover:bg-cyan-700 text-white px-4 py-2 text-xs font-semibold"
              >
                + Criar QuickSupport
              </button>
              <button
                onClick={() => openNew("host")}
                className="rounded-xl bg-blue-600 hover:bg-blue-700 text-white px-4 py-2 text-xs font-semibold"
              >
                + Criar Host
              </button>
            </div>
          </div>
        ) : (
          <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
            {modules.map((m) => {
              const shareUrl = `${origin}/s/${m.slug}`;
              const psCmd = `[Net.ServicePointManager]::SecurityProtocol='Tls12'; irm ${origin}${moduleInstallScriptUrl(m.slug)} | iex`;
              const isQS = m.module_type === "quicksupport";
              return (
                <div
                  key={m.id}
                  className="rounded-2xl border border-slate-200 bg-white overflow-hidden shadow-sm flex flex-col"
                >
                  <div
                    className="h-2"
                    style={{ backgroundColor: m.header_color }}
                  />
                  <div className="p-4 flex-1 space-y-3">
                    <div className="flex items-start justify-between gap-3">
                      <div className="flex items-center gap-3 min-w-0">
                        {m.has_logo ? (
                          // eslint-disable-next-line @next/next/no-img-element
                          <img
                            src={moduleLogoUrl(m.slug, m.updated_at)}
                            alt={m.name}
                            className="h-10 w-10 rounded-lg object-contain border border-slate-200 p-1 flex-shrink-0"
                            style={{ backgroundColor: m.header_color }}
                          />
                        ) : (
                          <div
                            className="h-10 w-10 rounded-lg flex items-center justify-center text-white text-sm font-bold flex-shrink-0"
                            style={{ backgroundColor: m.accent_color }}
                          >
                            {isQS ? "QS" : "H"}
                          </div>
                        )}
                        <div className="min-w-0">
                          <h3 className="text-sm font-bold text-slate-900 truncate">{m.name}</h3>
                          <p className="text-xs text-slate-400 truncate">/s/{m.slug}</p>
                        </div>
                      </div>
                      <span
                        className={`text-[11px] font-semibold px-2.5 py-0.5 rounded-full flex-shrink-0 ${
                          isQS
                            ? "bg-cyan-50 text-cyan-700 border border-cyan-200"
                            : "bg-blue-50 text-blue-700 border border-blue-200"
                        }`}
                      >
                        {isQS ? "QuickSupport" : "Host"}
                      </span>
                    </div>

                    <div className="flex flex-wrap gap-2 pt-1">
                      <button
                        onClick={() => copyText(`link-${m.id}`, shareUrl)}
                        className="rounded-lg bg-slate-100 hover:bg-slate-200 px-3 py-1.5 text-xs font-semibold text-slate-700"
                      >
                        {copiedId === `link-${m.id}` ? "Link copiado ✓" : "Copiar link"}
                      </button>
                      <a
                        href={moduleDownloadUrl(m.slug)}
                        className="rounded-lg bg-emerald-600 hover:bg-emerald-700 px-3 py-1.5 text-xs font-semibold text-white"
                      >
                        Baixar .exe
                      </a>
                      {!isQS && (
                        <button
                          onClick={() => copyText(`ps-${m.id}`, psCmd)}
                          className="rounded-lg border border-slate-200 hover:bg-slate-50 px-3 py-1.5 text-xs font-semibold text-slate-600"
                        >
                          {copiedId === `ps-${m.id}` ? "PowerShell copiado ✓" : "PowerShell"}
                        </button>
                      )}
                      <button
                        onClick={() => openEdit(m)}
                        className="rounded-lg border border-slate-200 hover:bg-slate-50 px-3 py-1.5 text-xs font-semibold text-blue-600"
                      >
                        Editar
                      </button>
                      <button
                        onClick={() => handleDelete(m)}
                        className="rounded-lg border border-red-200 hover:bg-red-50 px-3 py-1.5 text-xs font-semibold text-red-600 ml-auto"
                      >
                        Excluir
                      </button>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )
      )}
    </div>
  );
}
