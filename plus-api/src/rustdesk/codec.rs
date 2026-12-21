//! RustDesk BytesCodec variable-length framing (1–4 byte little-endian header).
//! Reference: hbb_common/src/bytes_codec.rs.
use anyhow::{bail, ensure, Result};
use bytes::{Buf, BytesMut};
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

/// Attempts to decode a single framed payload from `buf` without consuming
/// any bytes unless the entire header + payload are already buffered.
pub fn try_decode_frame(buf: &mut BytesMut, max_size: usize) -> Result<Option<Vec<u8>>> {
    if buf.is_empty() {
        return Ok(None);
    }
    let width = (buf[0] & 3) as usize + 1;
    if buf.len() < width {
        return Ok(None);
    }
    let mut hdr = [0u8; 4];
    hdr[..width].copy_from_slice(&buf[..width]);
    let size = (u32::from_le_bytes(hdr) >> 2) as usize;
    ensure!(
        size <= max_size,
        "frame exceeds max size: {size} > {max_size}"
    );
    let total = width + size;
    if buf.len() < total {
        buf.reserve(total - buf.len());
        return Ok(None);
    }
    buf.advance(width);
    Ok(Some(buf.split_to(size).to_vec()))
}

/// Cancel-safe frame reader backed by a persistent caller-owned `BytesMut`.
///
/// Safe to poll directly inside `tokio::select!`: `AsyncReadExt::read_buf`
/// appends directly into `buf` and `try_decode_frame` only advances `buf`
/// once a complete frame is available.
pub async fn read_frame_buffered<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut BytesMut,
    max_size: usize,
) -> Result<Option<Vec<u8>>> {
    loop {
        if let Some(frame) = try_decode_frame(buf, max_size)? {
            return Ok(Some(frame));
        }
        if buf.capacity() - buf.len() < 4096 {
            buf.reserve(8192);
        }
        let n = reader.read_buf(buf).await?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            bail!(
                "unexpected EOF with {} trailing bytes in frame buffer",
                buf.len()
            );
        }
    }
}

pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_size: usize,
) -> Result<Option<Vec<u8>>> {
    let mut buf = BytesMut::new();
    read_frame_buffered(reader, &mut buf, max_size).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rustdesk::crypto::StreamCipher;
    use std::io::Cursor;
    use std::time::Duration;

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

    #[tokio::test]
    async fn cancel_safe_under_select_with_cipher() {
        let (mut tx, mut rx) = tokio::io::duplex(64);
        let key = [7u8; 32];
        let mut enc = StreamCipher::new_v0(key);
        let mut dec = StreamCipher::new_v0(key);

        let expected: Vec<Vec<u8>> = (0..120usize)
            .map(|i| {
                let len = match i % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 63,
                    3 => 512,
                    4 => 16_384,
                    _ => 120_000,
                };
                (0..len).map(|j| ((i * 31 + j) % 251) as u8).collect()
            })
            .collect();

        let to_send = expected.clone();
        let writer = tokio::spawn(async move {
            for payload in to_send {
                let ct = enc.encrypt(&payload).unwrap();
                let framed = encode_frame(&ct).unwrap();
                // Drip-feed in small chunks with yields so select! cancels mid-frame.
                for chunk in framed.chunks(37) {
                    tx.write_all(chunk).await.unwrap();
                    tokio::time::sleep(Duration::from_micros(20)).await;
                }
            }
            tx.shutdown().await.unwrap();
        });

        let mut read_buf = BytesMut::new();
        let mut tick = tokio::time::interval(Duration::from_micros(50));
        let mut received = Vec::with_capacity(expected.len());
        let mut cancellations = 0usize;

        loop {
            tokio::select! {
                _ = tick.tick() => {
                    cancellations += 1;
                }
                res = read_frame_buffered(&mut rx, &mut read_buf, DEFAULT_MAX_FRAME_SIZE) => {
                    match res.expect("read_frame_buffered failed after select cancel") {
                        Some(frame) => {
                            let pt = dec.decrypt(&frame).expect("secretbox decryption failed");
                            received.push(pt);
                        }
                        None => break,
                    }
                }
            }
        }

        writer.await.unwrap();
        assert!(cancellations > 0, "expected select! cancellations mid-frame");
        assert_eq!(received.len(), expected.len());
        for (idx, (got, want)) in received.iter().zip(expected.iter()).enumerate() {
            assert_eq!(got, want, "payload mismatch at frame {idx}");
        }
    }
}
