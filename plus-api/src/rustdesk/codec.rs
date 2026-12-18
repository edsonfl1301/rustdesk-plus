//! RustDesk BytesCodec variable-length framing (1–4 byte little-endian header).
//! Reference: hbb_common/src/bytes_codec.rs.
use anyhow::{bail, ensure, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const DEFAULT_MAX_FRAME_SIZE: usize = 16 * 1024 * 1024;

pub fn encode_frame(payload: &[u8]) -> Result<Vec<u8>> {
    let len = payload.len();
    let mut out;
    if len <= 0x3f {
        out = Vec::with_capacity(1 + len);
        out.push((len << 2) as u8);
    } else if len <= 0x3fff {
        out = Vec::with_capacity(2 + len);
        let hdr = ((len << 2) | 1) as u16;
        out.extend_from_slice(&hdr.to_le_bytes());
    } else if len <= 0x3fffff {
        out = Vec::with_capacity(3 + len);
        let hdr = ((len << 2) | 2) as u32;
        out.extend_from_slice(&hdr.to_le_bytes()[..3]);
    } else if len <= 0x3fffffff {
        out = Vec::with_capacity(4 + len);
        let hdr = ((len << 2) | 3) as u32;
        out.extend_from_slice(&hdr.to_le_bytes());
    } else {
        bail!("frame too large: {len} bytes");
    }
    out.extend_from_slice(payload);
    Ok(out)
}

pub async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, payload: &[u8]) -> Result<()> {
    let framed = encode_frame(payload)?;
    writer.write_all(&framed).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_size: usize,
) -> Result<Option<Vec<u8>>> {
    let mut hdr = [0u8; 4];
    match reader.read_exact(&mut hdr[..1]).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let width = (hdr[0] & 3) as usize + 1;
    if width > 1 {
        reader.read_exact(&mut hdr[1..width]).await?;
    }
    let size = (u32::from_le_bytes(hdr) >> 2) as usize;
    ensure!(
        size <= max_size,
        "frame exceeds max size: {size} > {max_size}"
    );
    let mut payload = vec![0u8; size];
    if size > 0 {
        reader.read_exact(&mut payload).await?;
    }
    Ok(Some(payload))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[tokio::test]
    async fn roundtrip_all_header_widths() {
        for len in [0usize, 1, 63, 64, 16_383, 16_384, 70_000] {
            let payload: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let encoded = encode_frame(&payload).unwrap();
            let expected_hdr = if len <= 0x3f {
                1
            } else if len <= 0x3fff {
                2
            } else {
                3
            };
            assert_eq!(encoded.len(), expected_hdr + len, "len={len}");
            let mut cursor = Cursor::new(encoded);
            let decoded = read_frame(&mut cursor, DEFAULT_MAX_FRAME_SIZE)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(decoded, payload, "len={len}");
        }
    }

    #[tokio::test]
    async fn returns_none_on_clean_eof() {
        let mut cursor = Cursor::new(Vec::<u8>::new());
        assert!(read_frame(&mut cursor, DEFAULT_MAX_FRAME_SIZE)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn rejects_oversized_frame() {
        let payload = vec![0u8; 100];
        let encoded = encode_frame(&payload).unwrap();
        let mut cursor = Cursor::new(encoded);
        assert!(read_frame(&mut cursor, 50).await.is_err());
    }
}
