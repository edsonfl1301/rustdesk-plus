//! Fast TeamViewer-style Custom Module builder (Host + QuickSupport).
//! Cross-compiles the lightweight Go Win32 wrapper in ~2 seconds with embedded logo PNG,
//! dynamic colors/texts (Base64-encoded ldflags), and an optional PE icon `.syso` resource.

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

use crate::{config::ServerConfig, installer::INSTALLER_BUILD, pe_icon};

pub const MODULE_BUILD: &str = "5";
pub const QUICKSUPPORT_BUILD: &str = "3";

pub struct ModuleBuildSpec<'a> {
    pub server: &'a ServerConfig,
    pub tenant_id: Uuid,
    pub install_code: &'a str,
    pub rustdesk_password: &'a str,
    pub module_id: Uuid,
    pub module_type: &'a str,
    pub slug: &'a str,
    pub title: &'a str,
    pub welcome_text: &'a str,
    pub company_name: &'a str,
    pub support_url: &'a str,
    pub header_color: &'a str,
    pub accent_color: &'a str,
    pub password_mode: &'a str,
    pub logo_png: Option<&'a [u8]>,
    pub icon_png: Option<&'a [u8]>,
}

fn generated_dir() -> PathBuf {
    let base = PathBuf::from(
        std::env::var("INSTALLER_PATH")
            .unwrap_or_else(|_| "/app/generated/rustdesk-installer.exe".to_string()),
    );
    base.parent()
        .unwrap_or_else(|| Path::new("/app/generated"))
        .to_path_buf()
}

fn sha256_hex(bytes: Option<&[u8]>) -> String {
    match bytes {
        Some(data) if !data.is_empty() => {
            let mut h = Sha256::new();
            h.update(data);
            h.finalize().iter().map(|b| format!("{b:02x}")).collect()
        }
        _ => String::new(),
    }
}

fn run(command: &mut Command, description: &str) -> anyhow::Result<()> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(());
    }
    anyhow::bail!(
        "{description} falhou: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    )
}

fn copy_go_sources(src: &Path, dst: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "go.mod" || name_str == "go.sum" || name_str.ends_with(".go") {
            fs::copy(&path, dst.join(name))?;
        }
    }
    Ok(())
}

pub fn remove_cached_module(module_id: Uuid) {
    let dir = generated_dir();
    let _ = fs::remove_file(dir.join(format!("module-{module_id}.exe")));
    let _ = fs::remove_file(dir.join(format!("module-{module_id}.json")));
}

/// Builds (or serves from cache) the SINGLE immutable TeamViewer-style
/// QuickSupport executable shared by every QuickSupport module on this server.
/// If `/generated/quicksupport-signed.exe` is present, it is served verbatim so
/// a single Authenticode-signed binary can cover every tenant.
pub fn build_quicksupport_base(server: &ServerConfig) -> anyhow::Result<PathBuf> {
    if server.api_url.trim().is_empty() {
        anyhow::bail!("configure a URL da API antes de gerar o QuickSupport");
    }

    let dir = generated_dir();
    let signed_override = dir.join("quicksupport-signed.exe");
    if signed_override.exists() {
        return Ok(signed_override);
    }

    let output_path = dir.join("quicksupport-base.exe");
    let metadata_path = dir.join("quicksupport-base.json");
    let api_base = server.api_url.trim().trim_end_matches('/');

    let expected_metadata = serde_json::to_vec(&serde_json::json!({
        "_qs_build": QUICKSUPPORT_BUILD,
        "api_url": api_base,
    }))?;

    if output_path.exists()
        && fs::read(&metadata_path)
            .map(|existing| existing == expected_metadata)
            .unwrap_or(false)
    {
        return Ok(output_path);
    }

    let source_root = PathBuf::from(
        std::env::var("INSTALLER_SOURCE_DIR").unwrap_or_else(|_| "/app/build-src".to_string()),
    );
    let work_root = std::env::temp_dir().join(format!("rustdesk-plus-qs-{}", Uuid::new_v4()));
    let qs_dir = work_root.join("quicksupport");
    fs::create_dir_all(&qs_dir)?;
    copy_go_sources(&source_root.join("quicksupport"), &qs_dir)?;

    let syso = pe_icon::build_app_syso_amd64(&pe_icon::AppResourceSpec {
        icon_png: None,
        company_name: "RustDesk Plus",
        product_name: "Suporte Remoto",
        file_description: "Modulo de Suporte Rapido (Powered by RustDesk)",
        original_filename: "quicksupport.exe",
        file_version: (0, 3, 0, 0),
        require_admin: false,
    })?;
    fs::write(qs_dir.join("rsrc_windows_amd64.syso"), syso)?;

    let ldflags = format!("-H=windowsgui -X main.defaultAPIURL={api_base}");
    let temporary_output = work_root.join("quicksupport.exe");
    let build_res = run(
        Command::new("go")
            .current_dir(&qs_dir)
            .env("CGO_ENABLED", "0")
            .env("GOOS", "windows")
            .env("GOARCH", "amd64")
            .args(["build", "-trimpath", "-ldflags", &ldflags, "-o"])
            .arg(&temporary_output)
            .arg("."),
        "build do QuickSupport base",
    );

    if let Err(err) = build_res {
        let _ = fs::remove_dir_all(&work_root);
        return Err(err);
    }

    fs::create_dir_all(&dir)?;
    fs::rename(&temporary_output, &output_path)
        .or_else(|_| fs::copy(&temporary_output, &output_path).map(|_| ()))?;
    fs::write(metadata_path, expected_metadata)?;
    let _ = fs::remove_dir_all(&work_root);
    Ok(output_path)
}

pub fn build_module(spec: &ModuleBuildSpec<'_>) -> anyhow::Result<PathBuf> {
    if spec.server.server_ip.trim().is_empty()
        || spec.server.server_key.trim().is_empty()
        || spec.server.api_url.trim().is_empty()
    {
        anyhow::bail!("configure o servidor antes de gerar o módulo");
    }

    let is_host = spec.module_type == "host";
    let embed_password = if is_host || spec.password_mode == "tenant" {
        spec.rustdesk_password
    } else {
        ""
    };
    let agent_on = is_host && crate::config::agent_enabled();

    let dir = generated_dir();
    let output_path = dir.join(format!("module-{}.exe", spec.module_id));
    let metadata_path = dir.join(format!("module-{}.json", spec.module_id));

    let expected_metadata = serde_json::to_vec(&serde_json::json!({
        "_module_build": MODULE_BUILD,
        "_installer_build": INSTALLER_BUILD,
        "server_ip": spec.server.server_ip,
        "server_key": spec.server.server_key,
        "api_url": spec.server.api_url,
        "tenant_id": spec.tenant_id,
        "install_code": spec.install_code,
        "has_password": !embed_password.is_empty(),
        "pwd_hash": sha256_hex(Some(embed_password.as_bytes())),
        "agent_on": agent_on,
        "module_type": spec.module_type,
        "slug": spec.slug,
        "title": spec.title,
        "welcome_text": spec.welcome_text,
        "company_name": spec.company_name,
        "support_url": spec.support_url,
        "header_color": spec.header_color,
        "accent_color": spec.accent_color,
        "password_mode": spec.password_mode,
        "logo_hash": sha256_hex(spec.logo_png),
        "icon_hash": sha256_hex(spec.icon_png),
    }))?;

    if output_path.exists()
        && fs::read(&metadata_path)
            .map(|existing| existing == expected_metadata)
            .unwrap_or(false)
    {
        return Ok(output_path);
    }

    let source_root = PathBuf::from(
        std::env::var("INSTALLER_SOURCE_DIR").unwrap_or_else(|_| "/app/build-src".to_string()),
    );
    let work_root = std::env::temp_dir().join(format!("rustdesk-plus-mod-{}", Uuid::new_v4()));
    let agent_dir = work_root.join("agent");
    let installer_dir = work_root.join("installer");
    fs::create_dir_all(&installer_dir)?;

    copy_go_sources(&source_root.join("installer"), &installer_dir)?;

    // Write embedded logo PNG (or empty placeholder)
    fs::write(
        installer_dir.join("logo.png"),
        spec.logo_png.unwrap_or(&[]),
    )?;

    // Generate Windows x64 PE resources (RT_VERSION + RT_MANIFEST + optional icon)
    let company = if spec.company_name.trim().is_empty() {
        "RustDesk Plus"
    } else {
        spec.company_name.trim()
    };
    let product = if spec.title.trim().is_empty() {
        "RustDesk Plus"
    } else {
        spec.title.trim()
    };
    let desc = if is_host {
        "Instalador de Acesso Remoto (Powered by RustDesk)"
    } else {
        "Modulo de Suporte Rapido (Powered by RustDesk)"
    };
    let syso = pe_icon::build_app_syso_amd64(&pe_icon::AppResourceSpec {
        icon_png: spec.icon_png.filter(|b| !b.is_empty()),
        company_name: company,
        product_name: product,
        file_description: desc,
        original_filename: if is_host { "host.exe" } else { "quicksupport.exe" },
        file_version: (0, 3, 0, 0),
        require_admin: is_host,
    })?;
    fs::write(installer_dir.join("rsrc_windows_amd64.syso"), syso)?;

    // Build agent only for host modules with agent enabled
    let agent_exe = installer_dir.join("rustdesk-agent.exe");
    if agent_on {
        copy_go_sources(&source_root.join("agent"), &agent_dir)?;
        run(
            Command::new("go")
                .current_dir(&agent_dir)
                .args(["mod", "tidy"]),
            "preparação das dependências do agente",
        )?;
        let agent_ldflags = format!(
            "-s -w -H=windowsgui -X main.apiURL={} -X main.tenantID={} -X main.installCode={} -X main.agentVersion={}",
            spec.server.api_url, spec.tenant_id, spec.install_code, INSTALLER_BUILD
        );
        run(
            Command::new("go")
                .current_dir(&agent_dir)
                .env("CGO_ENABLED", "0")
                .env("GOOS", "windows")
                .env("GOARCH", "amd64")
                .args(["build", "-trimpath", "-ldflags", &agent_ldflags, "-o"])
                .arg(&agent_exe)
                .arg("."),
            "build do agente",
        )?;
    } else {
        fs::write(&agent_exe, [])?;
    }

    let ldflags = format!(
        "-H=windowsgui \
        -X main.serverIP={} \
        -X main.serverKey={} \
        -X main.apiURL={} \
        -X main.unattendedPassword={} \
        -X main.tenantID={} \
        -X main.installCode={} \
        -X main.agentEnabled={} \
        -X main.moduleMode={} \
        -X main.moduleSlug={} \
        -X main.brandTitleB64={} \
        -X main.brandWelcomeB64={} \
        -X main.brandCompanyB64={} \
        -X main.brandSupportURLB64={} \
        -X main.headerColorHex={} \
        -X main.accentColorHex={} \
        -X main.passwordMode={}",
        spec.server.server_ip,
        spec.server.server_key,
        spec.server.api_url,
        embed_password,
        spec.tenant_id,
        spec.install_code,
        agent_on,
        spec.module_type,
        spec.slug,
        B64.encode(spec.title.as_bytes()),
        B64.encode(spec.welcome_text.as_bytes()),
        B64.encode(spec.company_name.as_bytes()),
        B64.encode(spec.support_url.as_bytes()),
        spec.header_color,
        spec.accent_color,
        spec.password_mode,
    );

    let temporary_output = work_root.join("module.exe");
    let build_res = run(
        Command::new("go")
            .current_dir(&installer_dir)
            .env("CGO_ENABLED", "0")
            .env("GOOS", "windows")
            .env("GOARCH", "amd64")
            .args(["build", "-trimpath", "-ldflags", &ldflags, "-o"])
            .arg(&temporary_output)
            .arg("."),
        "build do módulo personalizado",
    );

    if let Err(err) = build_res {
        let _ = fs::remove_dir_all(&work_root);
        return Err(err);
    }

    fs::create_dir_all(&dir)?;
    fs::rename(&temporary_output, &output_path)
        .or_else(|_| fs::copy(&temporary_output, &output_path).map(|_| ()))?;
    fs::write(metadata_path, expected_metadata)?;
    let _ = fs::remove_dir_all(&work_root);
    Ok(output_path)
}
