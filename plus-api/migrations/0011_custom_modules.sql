-- Módulos Personalizados estilo TeamViewer (Host e QuickSupport) por tenant.
CREATE TABLE IF NOT EXISTS custom_modules (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    branch_id     UUID REFERENCES branches(id) ON DELETE SET NULL,
    module_type   TEXT NOT NULL CHECK (module_type IN ('host', 'quicksupport')),
    name          TEXT NOT NULL,
    slug          TEXT NOT NULL UNIQUE,
    file_name     TEXT NOT NULL DEFAULT '',
    title         TEXT NOT NULL DEFAULT '',
    welcome_text  TEXT NOT NULL DEFAULT '',
    company_name  TEXT NOT NULL DEFAULT '',
    support_url   TEXT NOT NULL DEFAULT '',
    header_color  TEXT NOT NULL DEFAULT '#0F172A',
    accent_color  TEXT NOT NULL DEFAULT '#2563EB',
    password_mode TEXT NOT NULL DEFAULT 'tenant' CHECK (password_mode IN ('tenant', 'one_time')),
    logo_png      BYTEA,
    icon_png      BYTEA,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_custom_modules_tenant
    ON custom_modules(tenant_id, created_at DESC);
