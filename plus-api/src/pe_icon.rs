//! PNG validation and pure-Rust Windows x86_64 COFF `.rsrc` `.syso` icon generator.
//!
//! Windows Vista+ natively supports PNG-compressed icons up to 256×256 inside `RT_ICON`
//! resources. Generating the COFF `.syso` object directly in Rust lets Go's PE linker
//! (`GOOS=windows GOARCH=amd64`) embed the custom executable icon on Linux with zero CGO.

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
const LANG_EN_US: u32 = 0x0409;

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
        bail!("dimensões do PNG inválidas ({width}x{height}); máximo permitido: {max_dim}x{max_dim}");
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

/// Builds a Windows `amd64` COFF `.syso` object containing `RT_ICON` (id 1) and
/// `RT_GROUP_ICON` (id 1) backed by the supplied PNG bytes (max 256×256).
pub fn build_icon_syso_amd64(png_bytes: &[u8]) -> Result<Vec<u8>> {
    let (width, height) = validate_png(png_bytes, 256)?;

    // Build `.rsrc` section payload
    let mut rsrc = Vec::with_capacity(200 + png_bytes.len());

    // Offset 0..32: Root directory (2 entries: RT_ICON=3, RT_GROUP_ICON=14)
    push_dir_header(&mut rsrc, 2);
    push_dir_entry(&mut rsrc, RT_ICON, 0x8000_0000 | 32);
    push_dir_entry(&mut rsrc, RT_GROUP_ICON, 0x8000_0000 | 56);
    debug_assert_eq!(rsrc.len(), 32);

    // Offset 32..56: RT_ICON directory (1 entry: icon ID=1)
    push_dir_header(&mut rsrc, 1);
    push_dir_entry(&mut rsrc, 1, 0x8000_0000 | 80);
    debug_assert_eq!(rsrc.len(), 56);

    // Offset 56..80: RT_GROUP_ICON directory (1 entry: group ID=1)
    push_dir_header(&mut rsrc, 1);
    push_dir_entry(&mut rsrc, 1, 0x8000_0000 | 104);
    debug_assert_eq!(rsrc.len(), 80);

    // Offset 80..104: RT_ICON language directory (en-US)
    push_dir_header(&mut rsrc, 1);
    push_dir_entry(&mut rsrc, LANG_EN_US, 128);
    debug_assert_eq!(rsrc.len(), 104);

    // Offset 104..128: RT_GROUP_ICON language directory (en-US)
    push_dir_header(&mut rsrc, 1);
    push_dir_entry(&mut rsrc, LANG_EN_US, 144);
    debug_assert_eq!(rsrc.len(), 128);

    // Offset 128..144: DataEntry 0 (RT_ICON -> offset 160)
    let icon_data_off = 160u32;
    push_data_entry(&mut rsrc, icon_data_off, png_bytes.len() as u32);
    debug_assert_eq!(rsrc.len(), 144);

    // Offset 144..160: DataEntry 1 (RT_GROUP_ICON -> padded offset after PNG)
    let pad_len = (4 - (png_bytes.len() % 4)) % 4;
    let grp_data_off = icon_data_off + (png_bytes.len() + pad_len) as u32;
    push_data_entry(&mut rsrc, grp_data_off, 20);
    debug_assert_eq!(rsrc.len(), 160);

    // Offset 160..grp_data_off: raw PNG bytes + 4-byte alignment padding
    rsrc.extend_from_slice(png_bytes);
    rsrc.resize(rsrc.len() + pad_len, 0);
    debug_assert_eq!(rsrc.len(), grp_data_off as usize);

    // Offset grp_data_off..+20: GRPICONDIR (6 bytes) + GRPICONDIRENTRY (14 bytes)
    let w_byte = if width >= 256 { 0u8 } else { width as u8 };
    let h_byte = if height >= 256 { 0u8 } else { height as u8 };
    rsrc.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    rsrc.extend_from_slice(&1u16.to_le_bytes()); // idType (1 = icon)
    rsrc.extend_from_slice(&1u16.to_le_bytes()); // idCount
    rsrc.push(w_byte);
    rsrc.push(h_byte);
    rsrc.push(0u8); // bColorCount
    rsrc.push(0u8); // bReserved
    rsrc.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
    rsrc.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
    rsrc.extend_from_slice(&(png_bytes.len() as u32).to_le_bytes()); // dwBytesInRes
    rsrc.extend_from_slice(&1u16.to_le_bytes()); // nID (matches RT_ICON id 1)

    // Assemble COFF object
    let section_data_off = 20u32 + 40u32;
    let reloc_off = section_data_off + rsrc.len() as u32;
    let sym_table_off = reloc_off + 20u32; // 2 relocations × 10 bytes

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
    out.extend_from_slice(&2u16.to_le_bytes()); // NumberOfRelocations
    out.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    out.extend_from_slice(&(IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ).to_le_bytes());

    // Section data
    out.extend_from_slice(&rsrc);

    // Relocations (2 × 10 bytes): fix up DataEntry[0].OffsetToData (128) and DataEntry[1].OffsetToData (144)
    for target_off in [128u32, 144u32] {
        out.extend_from_slice(&target_off.to_le_bytes()); // VirtualAddress
        out.extend_from_slice(&0u32.to_le_bytes()); // SymbolTableIndex (.rsrc section symbol)
        out.extend_from_slice(&IMAGE_REL_AMD64_ADDR32NB.to_le_bytes());
    }

    // Symbol Table (1 × 18 bytes): `.rsrc` section symbol at index 0
    out.extend_from_slice(b".rsrc\0\0\0");
    out.extend_from_slice(&0u32.to_le_bytes()); // Value
    out.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber (1-based)
    out.extend_from_slice(&0u16.to_le_bytes()); // Type
    out.push(IMAGE_SYM_CLASS_STATIC);
    out.push(0u8); // NumberOfAuxSymbols

    // Empty String Table (4-byte length = 4)
    out.extend_from_slice(&4u32.to_le_bytes());

    Ok(out)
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

        assert_eq!(u16::from_le_bytes([syso[0], syso[1]]), IMAGE_FILE_MACHINE_AMD64);
        assert_eq!(u16::from_le_bytes([syso[2], syso[3]]), 1);
        assert_eq!(&syso[20..28], b".rsrc\0\0\0");

        let rsrc_size = u32::from_le_bytes([syso[36], syso[37], syso[38], syso[39]]) as usize;
        let sym_off = u32::from_le_bytes([syso[8], syso[9], syso[10], syso[11]]) as usize;
        assert_eq!(sym_off, 60 + rsrc_size + 20);
        assert_eq!(&syso[sym_off..sym_off + 8], b".rsrc\0\0\0");
        assert_eq!(syso[sym_off + 16], IMAGE_SYM_CLASS_STATIC);
        assert_eq!(u32::from_le_bytes(syso[syso.len() - 4..].try_into().unwrap()), 4);

        // Verify GRPICONDIR width/height byte encode 256 as 0
        let grp_start = 60 + rsrc_size - 20;
        assert_eq!(u16::from_le_bytes([syso[grp_start + 2], syso[grp_start + 3]]), 1);
        assert_eq!(u16::from_le_bytes([syso[grp_start + 4], syso[grp_start + 5]]), 1);
        assert_eq!(syso[grp_start + 6], 0);
        assert_eq!(syso[grp_start + 7], 0);
    }
}
