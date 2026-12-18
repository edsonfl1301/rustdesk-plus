use anyhow::{Context, Result};
use plus_api::rustdesk::{
    client::connect_via_relay,
    proto::{message, video_frame, Message},
};
use std::time::Duration;
use tokio::time::timeout;

#[tokio::main]
async fn main() -> Result<()> {
    let hbbs = std::env::var("HBBS_ADDR").unwrap_or_else(|_| "hbbs:21116".to_string());
    let hbbr = std::env::var("HBBR_ADDR").unwrap_or_else(|_| "hbbr:21117".to_string());
    let peer_id = std::env::var("PEER_ID").context("PEER_ID env var is required")?;
    let password = std::env::var("PEER_PASSWORD").unwrap_or_default();
    let server_key = match std::env::var("RUSTDESK_KEY") {
        Ok(k) if !k.trim().is_empty() => k,
        _ => {
            let path = std::env::var("RUSTDESK_KEY_PATH")
                .unwrap_or_else(|_| "/rustdesk-data/id_ed25519.pub".to_string());
            std::fs::read_to_string(&path)
                .with_context(|| format!("failed to read server key from {path}"))?
        }
    };

    println!("[poc] connecting to peer={peer_id} via hbbs={hbbs} hbbr={hbbr}");
    let mut session = connect_via_relay(
        &hbbs,
        &hbbr,
        server_key.trim(),
        peer_id.trim(),
        &password,
        "RustDesk Plus Web PoC",
    )
    .await?;

    let pi = &session.peer_info;
    println!(
        "[poc] LOGIN OK | secured={} kx_version={} hostname={} username={} platform={} version={} current_display={}",
        session.secured,
        session.kx_version,
        pi.hostname,
        pi.username,
        pi.platform,
        pi.version,
        pi.current_display
    );
    for (i, d) in pi.displays.iter().enumerate() {
        println!(
            "[poc]   display[{i}]: name={} {}x{} @ ({},{}) online={} scale={}",
            d.name, d.width, d.height, d.x, d.y, d.online, d.scale
        );
    }
    println!("[poc]   encoding={:?}", pi.encoding);
    println!("[poc]   windows_sessions={:?}", pi.windows_sessions);

    let target_display = pi.current_display;
    println!("[poc] sending CaptureDisplays(set=[{target_display}]) + RefreshVideoDisplay({target_display})");
    session.capture_displays(vec![target_display]).await?;
    session.refresh_video(Some(target_display)).await?;
    println!("[poc] sent CaptureDisplays(set=[{target_display}]) + RefreshVideoDisplay({target_display})");

    let mut video_frames = 0usize;
    let mut valid_bytes_frames = 0usize;
    let overall_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut after_first_deadline: Option<tokio::time::Instant> = None;

    while video_frames < 3 {
        let wait_until = match after_first_deadline {
            Some(d) if d < overall_deadline => d,
            _ => overall_deadline,
        };
        let msg = match timeout(wait_until.saturating_duration_since(tokio::time::Instant::now()), session.next_message()).await {
            Ok(Ok(Some(m))) => m,
            Ok(Ok(None)) => {
                println!("[poc] stream closed by peer");
                break;
            }
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                if valid_bytes_frames >= 1 {
                    break;
                }
                anyhow::bail!("timeout waiting for video frames (received {video_frames})");
            }
        };

        match msg.union {
            Some(message::Union::VideoFrame(vf)) => {
                let (codec, chunks, total_bytes, has_key) = match vf.union {
                    Some(video_frame::Union::Vp9s(v)) => {
                        let b: usize = v.frames.iter().map(|f| f.data.len()).sum();
                        let k = v.frames.iter().any(|f| f.key);
                        ("vp9s", v.frames.len(), b, k)
                    }
                    Some(video_frame::Union::Vp8s(v)) => {
                        let b: usize = v.frames.iter().map(|f| f.data.len()).sum();
                        let k = v.frames.iter().any(|f| f.key);
                        ("vp8s", v.frames.len(), b, k)
                    }
                    Some(video_frame::Union::H264s(v)) => {
                        let b: usize = v.frames.iter().map(|f| f.data.len()).sum();
                        let k = v.frames.iter().any(|f| f.key);
                        ("h264s", v.frames.len(), b, k)
                    }
                    Some(video_frame::Union::H265s(v)) => {
                        let b: usize = v.frames.iter().map(|f| f.data.len()).sum();
                        let k = v.frames.iter().any(|f| f.key);
                        ("h265s", v.frames.len(), b, k)
                    }
                    Some(video_frame::Union::Av1s(v)) => {
                        let b: usize = v.frames.iter().map(|f| f.data.len()).sum();
                        let k = v.frames.iter().any(|f| f.key);
                        ("av1s", v.frames.len(), b, k)
                    }
                    Some(video_frame::Union::Rgb(_)) => ("rgb", 1, 0, true),
                    Some(video_frame::Union::Yuv(_)) => ("yuv", 1, 0, true),
                    None => ("none", 0, 0, false),
                };
                video_frames += 1;
                if total_bytes > 0 {
                    valid_bytes_frames += 1;
                    if after_first_deadline.is_none() {
                        after_first_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(3));
                    }
                }
                println!(
                    "[poc] VIDEO #{video_frames}: display={} codec={codec} chunks={chunks} bytes={total_bytes} key={has_key}",
                    vf.display
                );
                let _ = session.send_video_received().await;
            }
            Some(message::Union::TestDelay(t)) => {
                println!(
                    "[poc] msg: TestDelay time={} from_client={} last_delay={}",
                    t.time, t.from_client, t.last_delay
                );
                if !t.from_client {
                    let echo = Message {
                        union: Some(message::Union::TestDelay(t)),
                    };
                    let _ = session.send_message(&echo).await;
                }
            }
            Some(message::Union::Misc(m)) => {
                println!("[poc] msg: Misc({:?})", m.union);
            }
            Some(message::Union::MessageBox(mb)) => {
                println!(
                    "[poc] msg: MessageBox type={} title={} text={}",
                    mb.msgtype, mb.title, mb.text
                );
            }
            Some(message::Union::CursorData(cd)) => {
                println!("[poc] msg: CursorData id={} {}x{}", cd.id, cd.width, cd.height);
            }
            Some(message::Union::CursorPosition(cp)) => {
                println!("[poc] msg: CursorPosition ({},{})", cp.x, cp.y);
            }
            Some(other) => {
                println!("[poc] msg: {:?}", std::mem::discriminant(&other));
            }
            None => {
                println!("[poc] msg: empty");
            }
        }
    }

    if valid_bytes_frames >= 1 {
        println!("[poc] SUCCESS: received {video_frames} video frames ({valid_bytes_frames} non-empty)");
        Ok(())
    } else {
        anyhow::bail!("no non-empty video frames received (total={video_frames})")
    }
}
