//! PNG validation and pure-Rust Windows x86_64 COFF `.rsrc` `.syso` generator.
//!
//! Emits sorted PE resource trees containing:
//! - Optional `RT_ICON` (3) + `RT_GROUP_ICON` (14) backed by PNG bytes (max 256×256)
//! - `RT_VERSION` (16) `VS_VERSIONINFO` (`CompanyName`, `ProductName`, `FileDescription`, etc.)
//! - `RT_MANIFEST` (24) UTF-8 Windows application manifest (`asInvoker` or `requireAdministrator`)
//!
//! Generating the COFF `.syso` directly in Rust lets Go's PE linker
//! (`GOOS=windows GOARCH=amd64`) embed full Windows metadata on Linux with zero CGO.

use anyhow::{bail, ensure, Result};

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_PNG_BYTES: usize = 512 * 1024;

const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
const IMAGE_SCN_CNT_INITIALIZED_DATA: u32 = 0x0000_0040;
const IMAGE_SCN_MEM_READ: u32 = 0x4000_0000;
const IMAGE_REL_AMD64_ADDR32NB: u16 = 0x0003;
const IMAGE_SYM_CLASS_STATIC: u8 = 3;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_VERSION: u32 = 16;
const RT_MANIFEST: u32 = 24;
const LANG_EN_US: u32 = 0x0409;

pub struct AppResourceSpec<'a> {
    pub icon_png: Option<&'a [u8]>,
    pub company_name: &'a str,
    pub product_name: &'a str,
    pub file_description: &'a str,
    pub original_filename: &'a str,
    pub file_version: (u16, u16, u16, u16),
    pub require_admin: bool,
}

/// Validates a PNG buffer and returns `(width, height)` from its IHDR chunk.
pub fn validate_png(bytes: &[u8], max_dim: u32) -> Result<(u32, u32)> {
    ensure!(!bytes.is_empty(), "imagem PNG vazia");
    ensure!(
        bytes.len() <= MAX_PNG_BYTES,
        "imagem excede o limite de 512 KB"
    );
    ensure!(bytes.len() >= 24, "arquivo PNG inválido (truncado)");
    ensure!(&bytes[..8] == PNG_MAGIC, "o arquivo não é um PNG válido");
    ensure!(&bytes[12..16] == b"IHDR", "cabeçalho IHDR ausente no PNG");

    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if width == 0 || height == 0 || width > max_dim || height > max_dim {
        bail!(
            "dimensões do PNG inválidas ({width}x{height}); máximo permitido: {max_dim}x{max_dim}"
        );
    }
    Ok((width, height))
}

fn push_dir_header(buf: &mut Vec<u8>, num_id_entries: u16) {
    buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    buf.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    buf.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // NumberOfNamedEntries
    buf.extend_from_slice(&num_id_entries.to_le_bytes());
}

fn push_dir_entry(buf: &mut Vec<u8>, id: u32, offset_to_data: u32) {
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(&offset_to_data.to_le_bytes());
}

fn push_data_entry(buf: &mut Vec<u8>, offset_to_data: u32, size: u32) {
    buf.extend_from_slice(&offset_to_data.to_le_bytes());
    buf.extend_from_slice(&size.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes()); // CodePage
    buf.extend_from_slice(&0u32.to_le_bytes()); // Reserved
}

fn align4(buf: &mut Vec<u8>) {
    let rem = buf.len() % 4;
    if rem != 0 {
        buf.resize(buf.len() + (4 - rem), 0);
    }
}

fn push_utf16_nul(buf: &mut Vec<u8>, s: &str) -> u16 {
    let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    for u in &units {
        buf.extend_from_slice(&u.to_le_bytes());
    }
    units.len() as u16
}

fn build_version_string(key: &str, value: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // wLength (patched)
    out.extend_from_slice(&0u16.to_le_bytes()); // wValueLength (patched in UTF-16 units)
    out.extend_from_slice(&1u16.to_le_bytes()); // wType = 1 (text)
    push_utf16_nul(&mut out, key);
    align4(&mut out);
    let val_units = push_utf16_nul(&mut out, value);
    let len = out.len() as u16;
    out[0..2].copy_from_slice(&len.to_le_bytes());
    out[2..4].copy_from_slice(&val_units.to_le_bytes());
    align4(&mut out);
    out
}

fn build_version_info(spec: &AppResourceSpec<'_>) -> Vec<u8> {
    let (v1, v2, v3, v4) = spec.file_version;
    let ver_str = format!("{v1}.{v2}.{v3}.{v4}");

    // String entries inside StringTable "040904B0"
    let entries = [
        ("CompanyName", spec.company_name),
        ("FileDescription", spec.file_description),
        ("FileVersion", ver_str.as_str()),
        ("InternalName", spec.original_filename),
        ("OriginalFilename", spec.original_filename),
        ("ProductName", spec.product_name),
        ("ProductVersion", ver_str.as_str()),
    ];

    let mut string_table = Vec::new();
    string_table.extend_from_slice(&0u16.to_le_bytes()); // wLength
    string_table.extend_from_slice(&0u16.to_le_bytes()); // wValueLength = 0
    string_table.extend_from_slice(&1u16.to_le_bytes()); // wType = 1
    push_utf16_nul(&mut string_table, "040904B0");
    align4(&mut string_table);
    for (k, v) in entries {
        string_table.extend_from_slice(&build_version_string(k, v));
    }
    let st_len = string_table.len() as u16;
    string_table[0..2].copy_from_slice(&st_len.to_le_bytes());
    align4(&mut string_table);

    let mut string_file_info = Vec::new();
    string_file_info.extend_from_slice(&0u16.to_le_bytes());
    string_file_info.extend_from_slice(&0u16.to_le_bytes());
    string_file_info.extend_from_slice(&1u16.to_le_bytes());
    push_utf16_nul(&mut string_file_info, "StringFileInfo");
    align4(&mut string_file_info);
    string_file_info.extend_from_slice(&string_table);
    let sfi_len = string_file_info.len() as u16;
    string_file_info[0..2].copy_from_slice(&sfi_len.to_le_bytes());
    align4(&mut string_file_info);

    // VarFileInfo -> Var "Translation" (en-US 0x0409, Unicode 0x04B0)
    let mut var_entry = Vec::new();
    var_entry.extend_from_slice(&0u16.to_le_bytes());
    var_entry.extend_from_slice(&4u16.to_le_bytes()); // wValueLength in bytes (4)
    var_entry.extend_from_slice(&0u16.to_le_bytes()); // wType = 0 (binary)
    push_utf16_nul(&mut var_entry, "Translation");
    align4(&mut var_entry);
    var_entry.extend_from_slice(&0x0409u16.to_le_bytes());
    var_entry.extend_from_slice(&0x04B0u16.to_le_bytes());
    let var_len = var_entry.len() as u16;
    var_entry[0..2].copy_from_slice(&var_len.to_le_bytes());
    align4(&mut var_entry);

    let mut var_file_info = Vec::new();
    var_file_info.extend_from_slice(&0u16.to_le_bytes());
    var_file_info.extend_from_slice(&0u16.to_le_bytes());
    var_file_info.extend_from_slice(&1u16.to_le_bytes());
    push_utf16_nul(&mut var_file_info, "VarFileInfo");
    align4(&mut var_file_info);
    var_file_info.extend_from_slice(&var_entry);
    let vfi_len = var_file_info.len() as u16;
    var_file_info[0..2].copy_from_slice(&vfi_len.to_le_bytes());
    align4(&mut var_file_info);

    // Root VS_VERSIONINFO + VS_FIXEDFILEINFO (52 bytes)
    let mut root = Vec::new();
    root.extend_from_slice(&0u16.to_le_bytes()); // wLength
    root.extend_from_slice(&52u16.to_le_bytes()); // wValueLength (52 bytes)
    root.extend_from_slice(&0u16.to_le_bytes()); // wType = 0 (binary)
    push_utf16_nul(&mut root, "VS_VERSION_INFO");
    align4(&mut root);

    let ver_ms = ((v1 as u32) << 16) | (v2 as u32);
    let ver_ls = ((v3 as u32) << 16) | (v4 as u32);
    root.extend_from_slice(&0xFEEF_04BDu32.to_le_bytes()); // dwSignature
    root.extend_from_slice(&0x0001_0000u32.to_le_bytes()); // dwStrucVersion
    root.extend_from_slice(&ver_ms.to_le_bytes()); // dwFileVersionMS
    root.extend_from_slice(&ver_ls.to_le_bytes()); // dwFileVersionLS
    root.extend_from_slice(&ver_ms.to_le_bytes()); // dwProductVersionMS
    root.extend_from_slice(&ver_ls.to_le_bytes()); // dwProductVersionLS
    root.extend_from_slice(&0x3Fu32.to_le_bytes()); // dwFileFlagsMask
    root.extend_from_slice(&0u32.to_le_bytes()); // dwFileFlags
    root.extend_from_slice(&0x0004_0004u32.to_le_bytes()); // VOS_NT_WINDOWS32
    root.extend_from_slice(&0x0000_0001u32.to_le_bytes()); // VFT_APP
    root.extend_from_slice(&0u32.to_le_bytes()); // dwFileSubtype
    root.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateMS
    root.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateLS
    align4(&mut root);

    root.extend_from_slice(&string_file_info);
    root.extend_from_slice(&var_file_info);
    let root_len = root.len() as u16;
    root[0..2].copy_from_slice(&root_len.to_le_bytes());
    root
}

fn build_manifest_xml(spec: &AppResourceSpec<'_>) -> Vec<u8> {
    let level = if spec.require_admin {
        "requireAdministrator"
    } else {
        "asInvoker"
    };
    let (v1, v2, v3, v4) = spec.file_version;
    let desc = spec
        .file_description
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="{v1}.{v2}.{v3}.{v4}" processorArchitecture="amd64" name="RustDeskPlus.Module" type="win32"/>
  <description>{desc}</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="{level}" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
      <supportedOS Id="{{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}}"/>
      <supportedOS Id="{{1f676c76-80e1-4239-95bb-83d0f6d0da78}}"/>
    </application>
  </compatibility>
</assembly>
"#
    )
    .into_bytes()
}

fn build_group_icon_dir(png_bytes: &[u8], width: u32, height: u32) -> Vec<u8> {
    let w_byte = if width >= 256 { 0u8 } else { width as u8 };
    let h_byte = if height >= 256 { 0u8 } else { height as u8 };
    let mut grp = Vec::with_capacity(20);
    grp.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    grp.extend_from_slice(&1u16.to_le_bytes()); // idType (1 = icon)
    grp.extend_from_slice(&1u16.to_le_bytes()); // idCount
    grp.push(w_byte);
    grp.push(h_byte);
    grp.push(0u8); // bColorCount
    grp.push(0u8); // bReserved
    grp.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
    grp.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
    grp.extend_from_slice(&(png_bytes.len() as u32).to_le_bytes()); // dwBytesInRes
    grp.extend_from_slice(&1u16.to_le_bytes()); // nID (matches RT_ICON id 1)
    grp
}

/// Wraps a sorted list of `(type_id, resource_id, payload)` entries into a
/// Windows `amd64` COFF `.syso` object containing a `.rsrc` section.
fn assemble_rsrc_syso_amd64(items: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    let n = items.len();
    let root_size = 16 + n * 8;
    let name_dirs_off = root_size;
    let lang_dirs_off = name_dirs_off + n * 24;
    let data_entries_off = lang_dirs_off + n * 24;
    let payloads_off = data_entries_off + n * 16;

    let mut rsrc = Vec::with_capacity(payloads_off + 2048);

    // 1. Root directory (entries sorted by ascending type_id)
    push_dir_header(&mut rsrc, n as u16);
    for (i, (type_id, _, _)) in items.iter().enumerate() {
        let name_dir_at = (name_dirs_off + i * 24) as u32;
        push_dir_entry(&mut rsrc, *type_id, 0x8000_0000 | name_dir_at);
    }
    debug_assert_eq!(rsrc.len(), name_dirs_off);

    // 2. Resource-ID directories (1 entry each)
    for (i, (_, res_id, _)) in items.iter().enumerate() {
        let lang_dir_at = (lang_dirs_off + i * 24) as u32;
        push_dir_header(&mut rsrc, 1);
        push_dir_entry(&mut rsrc, *res_id, 0x8000_0000 | lang_dir_at);
    }
    debug_assert_eq!(rsrc.len(), lang_dirs_off);

    // 3. Language directories (en-US)
    for i in 0..n {
        let data_entry_at = (data_entries_off + i * 16) as u32;
        push_dir_header(&mut rsrc, 1);
        push_dir_entry(&mut rsrc, LANG_EN_US, data_entry_at);
    }
    debug_assert_eq!(rsrc.len(), data_entries_off);

    // 4. Placeholder IMAGE_RESOURCE_DATA_ENTRY array + append payloads with 4-byte alignment
    rsrc.resize(payloads_off, 0);
    let mut reloc_offsets = Vec::with_capacity(n);
    for (i, (_, _, payload)) in items.iter().enumerate() {
        let off = rsrc.len() as u32;
        let size = payload.len() as u32;
        rsrc.extend_from_slice(payload);
        align4(&mut rsrc);

        let entry_at = data_entries_off + i * 16;
        let mut entry = Vec::with_capacity(16);
        push_data_entry(&mut entry, off, size);
        rsrc[entry_at..entry_at + 16].copy_from_slice(&entry);
        reloc_offsets.push(entry_at as u32);
    }

    // 5. Assemble COFF object
    let section_data_off = 20u32 + 40u32;
    let reloc_off = section_data_off + rsrc.len() as u32;
    let sym_table_off = reloc_off + (reloc_offsets.len() * 10) as u32;

    let mut out = Vec::with_capacity(sym_table_off as usize + 18 + 4);

    // COFF File Header (20 bytes)
    out.extend_from_slice(&IMAGE_FILE_MACHINE_AMD64.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    out.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    out.extend_from_slice(&sym_table_off.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // NumberOfSymbols
    out.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    out.extend_from_slice(&0u16.to_le_bytes()); // Characteristics

    // Section Header `.rsrc` (40 bytes)
    out.extend_from_slice(b".rsrc\0\0\0");
    out.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize
    out.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    out.extend_from_slice(&(rsrc.len() as u32).to_le_bytes());
    out.extend_from_slice(&section_data_off.to_le_bytes());
    out.extend_from_slice(&reloc_off.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    out.extend_from_slice(&(reloc_offsets.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    out.extend_from_slice(&(IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ).to_le_bytes());

    // Section data
    out.extend_from_slice(&rsrc);

    // Relocations (`IMAGE_REL_AMD64_ADDR32NB`) pointing to each DataEntry.OffsetToData
    for target_off in reloc_offsets {
        out.extend_from_slice(&target_off.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&IMAGE_REL_AMD64_ADDR32NB.to_le_bytes());
    }

    // Symbol Table (1 × 18 bytes): `.rsrc` section symbol at index 0
    out.extend_from_slice(b".rsrc\0\0\0");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber (1-based)
    out.extend_from_slice(&0u16.to_le_bytes());
    out.push(IMAGE_SYM_CLASS_STATIC);
    out.push(0u8);

    // Empty String Table (4-byte length = 4)
    out.extend_from_slice(&4u32.to_le_bytes());
    out
}

/// Builds a complete Windows `amd64` COFF `.syso` with optional icon plus
/// `RT_VERSION` (`VS_VERSIONINFO`) and `RT_MANIFEST` (`asInvoker`/`requireAdministrator`).
pub fn build_app_syso_amd64(spec: &AppResourceSpec<'_>) -> Result<Vec<u8>> {
    // Strictly sorted by ascending resource type ID: 3, 14, 16, 24
    let mut items: Vec<(u32, u32, Vec<u8>)> = Vec::with_capacity(4);
    if let Some(png) = spec.icon_png.filter(|b| !b.is_empty()) {
        let (width, height) = validate_png(png, 256)?;
        items.push((RT_ICON, 1, png.to_vec()));
        items.push((RT_GROUP_ICON, 1, build_group_icon_dir(png, width, height)));
    }
    items.push((RT_VERSION, 1, build_version_info(spec)));
    items.push((RT_MANIFEST, 1, build_manifest_xml(spec)));
    Ok(assemble_rsrc_syso_amd64(&items))
}

/// Backwards-compatible icon-only `.syso` generator.
#[allow(dead_code)]
pub fn build_icon_syso_amd64(png_bytes: &[u8]) -> Result<Vec<u8>> {
    let (width, height) = validate_png(png_bytes, 256)?;
    let items = [
        (RT_ICON, 1, png_bytes.to_vec()),
        (RT_GROUP_ICON, 1, build_group_icon_dir(png_bytes, width, height)),
    ];
    Ok(assemble_rsrc_syso_amd64(&items))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_png(width: u32, height: u32) -> Vec<u8> {
        let mut png = Vec::new();
        png.extend_from_slice(PNG_MAGIC);
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&width.to_be_bytes());
        png.extend_from_slice(&height.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        png.extend_from_slice(&0u32.to_be_bytes());
        png
    }

    #[test]
    fn validates_png_dimensions_and_rejects_invalid_data() {
        assert_eq!(validate_png(&fake_png(256, 256), 256).unwrap(), (256, 256));
        assert!(validate_png(&fake_png(512, 512), 256).is_err());
        assert!(validate_png(b"not-a-png", 256).is_err());
        assert!(validate_png(&[], 256).is_err());
    }

    #[test]
    fn builds_valid_amd64_coff_syso_for_256px_icon() {
        let png = fake_png(256, 256);
        let syso = build_icon_syso_amd64(&png).unwrap();

        assert_eq!(
            u16::from_le_bytes([syso[0], syso[1]]),
            IMAGE_FILE_MACHINE_AMD64
        );
        assert_eq!(u16::from_le_bytes([syso[2], syso[3]]), 1);
        assert_eq!(&syso[20..28], b".rsrc\0\0\0");

        let rsrc_size = u32::from_le_bytes([syso[36], syso[37], syso[38], syso[39]]) as usize;
        let sym_off = u32::from_le_bytes([syso[8], syso[9], syso[10], syso[11]]) as usize;
        assert_eq!(sym_off, 60 + rsrc_size + 20);
        assert_eq!(&syso[sym_off..sym_off + 8], b".rsrc\0\0\0");
        assert_eq!(syso[sym_off + 16], IMAGE_SYM_CLASS_STATIC);
        assert_eq!(
            u32::from_le_bytes(syso[syso.len() - 4..].try_into().unwrap()),
            4
        );
    }

    #[test]
    fn builds_full_syso_with_version_and_manifest_without_icon() {
        let syso = build_app_syso_amd64(&AppResourceSpec {
            icon_png: None,
            company_name: "ElisionSystem",
            product_name: "Suporte Remoto",
            file_description: "Modulo de Suporte Rapido",
            original_filename: "quicksupport.exe",
            file_version: (0, 3, 0, 0),
            require_admin: false,
        })
        .unwrap();

        // Root directory: 2 entries (RT_VERSION=16, RT_MANIFEST=24)
        assert_eq!(u16::from_le_bytes([syso[60 + 14], syso[60 + 15]]), 2);
        assert_eq!(
            u32::from_le_bytes(syso[60 + 16..60 + 20].try_into().unwrap()),
            RT_VERSION
        );
        assert_eq!(
            u32::from_le_bytes(syso[60 + 24..60 + 28].try_into().unwrap()),
            RT_MANIFEST
        );
        // Relocation count = 2
        assert_eq!(u16::from_le_bytes([syso[52], syso[53]]), 2);
        // VS_FIXEDFILEINFO signature present and modern manifest entries present
        assert!(syso.windows(4).any(|w| w == 0xFEEF_04BDu32.to_le_bytes()));
        assert!(syso.windows(9).any(|w| w == b"asInvoker"));
        assert!(syso
            .windows(33)
            .any(|w| w == b"Microsoft.Windows.Common-Controls"));
        assert!(syso.windows(12).any(|w| w == b"PerMonitorV2"));
    }

    #[test]
    fn builds_full_syso_with_icon_version_and_admin_manifest() {
        let png = fake_png(64, 64);
        let syso = build_app_syso_amd64(&AppResourceSpec {
            icon_png: Some(&png),
            company_name: "Alfa Estelar",
            product_name: "Host Remoto",
            file_description: "Instalador RustDesk Plus",
            original_filename: "host.exe",
            file_version: (0, 3, 0, 0),
            require_admin: true,
        })
        .unwrap();

        // Root directory: 4 sorted entries (3, 14, 16, 24)
        assert_eq!(u16::from_le_bytes([syso[60 + 14], syso[60 + 15]]), 4);
        let ids: Vec<u32> = (0..4)
            .map(|i| {
                let off = 60 + 16 + i * 8;
                u32::from_le_bytes(syso[off..off + 4].try_into().unwrap())
            })
            .collect();
        assert_eq!(ids, vec![RT_ICON, RT_GROUP_ICON, RT_VERSION, RT_MANIFEST]);
        assert_eq!(u16::from_le_bytes([syso[52], syso[53]]), 4);
        assert!(syso.windows(20).any(|w| w == b"requireAdministrator"));
    }
}
