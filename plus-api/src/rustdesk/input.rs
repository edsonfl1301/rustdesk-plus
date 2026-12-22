//! Builders translating web JSON input/control commands into RustDesk Protobuf `Message`s.
use anyhow::{bail, Result};
use std::io::Read;

use super::proto::{
    self, file_action, file_response, file_transfer_send_confirm_request, key_event, message, misc,
    option_message::BoolOption, CaptureDisplays, ChatMessage, Clipboard, ClipboardFormat,
    ControlKey, FileAction, FileDirCreate, FileEntry, FileRemoveDir, FileRemoveFile,
    FileResponse, FileTransferBlock, FileTransferDone, FileTransferReceiveRequest,
    FileTransferSendConfirmRequest, FileTransferSendRequest, FileType, ImageQuality, KeyEvent,
    KeyboardMode, Message, Misc, MouseEvent, OptionMessage, ReadDir, TestDelay,
};

const MAX_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;

pub const MOUSE_TYPE_MOVE: i32 = 0;
pub const MOUSE_TYPE_DOWN: i32 = 1;
pub const MOUSE_TYPE_UP: i32 = 2;
pub const MOUSE_TYPE_WHEEL: i32 = 3;

pub const MOUSE_BUTTON_LEFT: i32 = 0x01;
pub const MOUSE_BUTTON_RIGHT: i32 = 0x02;
pub const MOUSE_BUTTON_WHEEL: i32 = 0x04;
pub const MOUSE_BUTTON_BACK: i32 = 0x08;
pub const MOUSE_BUTTON_FORWARD: i32 = 0x10;

pub fn map_control_key(name: &str) -> Option<ControlKey> {
    match name {
        "Alt" | "AltLeft" => Some(ControlKey::Alt),
        "AltGraph" | "AltRight" | "RAlt" => Some(ControlKey::RAlt),
        "Backspace" => Some(ControlKey::Backspace),
        "CapsLock" => Some(ControlKey::CapsLock),
        "Control" | "ControlLeft" | "Ctrl" => Some(ControlKey::Control),
        "ControlRight" | "RControl" => Some(ControlKey::RControl),
        "Delete" => Some(ControlKey::Delete),
        "ArrowDown" | "DownArrow" => Some(ControlKey::DownArrow),
        "End" => Some(ControlKey::End),
        "Escape" => Some(ControlKey::Escape),
        "F1" => Some(ControlKey::F1),
        "F2" => Some(ControlKey::F2),
        "F3" => Some(ControlKey::F3),
        "F4" => Some(ControlKey::F4),
        "F5" => Some(ControlKey::F5),
        "F6" => Some(ControlKey::F6),
        "F7" => Some(ControlKey::F7),
        "F8" => Some(ControlKey::F8),
        "F9" => Some(ControlKey::F9),
        "F10" => Some(ControlKey::F10),
        "F11" => Some(ControlKey::F11),
        "F12" => Some(ControlKey::F12),
        "Home" => Some(ControlKey::Home),
        "Insert" => Some(ControlKey::Insert),
        "ArrowLeft" | "LeftArrow" => Some(ControlKey::LeftArrow),
        "Meta" | "MetaLeft" | "OS" | "Super" => Some(ControlKey::Meta),
        "MetaRight" | "RWin" => Some(ControlKey::RWin),
        "PageDown" => Some(ControlKey::PageDown),
        "PageUp" => Some(ControlKey::PageUp),
        "Enter" | "Return" => Some(ControlKey::Return),
        "ArrowRight" | "RightArrow" => Some(ControlKey::RightArrow),
        "Shift" | "ShiftLeft" => Some(ControlKey::Shift),
        "ShiftRight" | "RShift" => Some(ControlKey::RShift),
        " " | "Space" => Some(ControlKey::Space),
        "Tab" => Some(ControlKey::Tab),
        "ArrowUp" | "UpArrow" => Some(ControlKey::UpArrow),
        "NumLock" => Some(ControlKey::NumLock),
        "ScrollLock" | "Scroll" => Some(ControlKey::Scroll),
        "Pause" => Some(ControlKey::Pause),
        "PrintScreen" | "Snapshot" => Some(ControlKey::Snapshot),
        "ContextMenu" | "Apps" => Some(ControlKey::Apps),
        "NumpadEnter" => Some(ControlKey::NumpadEnter),
        "CtrlAltDel" => Some(ControlKey::CtrlAltDel),
        "LockScreen" => Some(ControlKey::LockScreen),
        _ => None,
    }
}

fn map_modifiers(mods: &[String]) -> Vec<i32> {
    mods.iter()
        .filter_map(|m| map_control_key(m).map(|k| k.into()))
        .collect()
}

fn map_mouse_button(button: Option<&str>) -> i32 {
    match button.unwrap_or("left") {
        "left" => MOUSE_BUTTON_LEFT,
        "right" => MOUSE_BUTTON_RIGHT,
        "middle" | "wheel" => MOUSE_BUTTON_WHEEL,
        "back" => MOUSE_BUTTON_BACK,
        "forward" => MOUSE_BUTTON_FORWARD,
        _ => 0,
    }
}

pub fn build_mouse_event(
    event: &str,
    button: Option<&str>,
    x: i32,
    y: i32,
    modifiers: &[String],
) -> Result<Message> {
    let mask = match event {
        "move" => MOUSE_TYPE_MOVE,
        "down" => (map_mouse_button(button) << 3) | MOUSE_TYPE_DOWN,
        "up" => (map_mouse_button(button) << 3) | MOUSE_TYPE_UP,
        "wheel" => MOUSE_TYPE_WHEEL,
        other => bail!("unsupported mouse event: {other}"),
    };
    Ok(Message {
        union: Some(message::Union::MouseEvent(MouseEvent {
            mask,
            x,
            y,
            modifiers: map_modifiers(modifiers),
        })),
    })
}

pub fn build_key_event(
    down: bool,
    press: bool,
    control_key: Option<&str>,
    unicode: Option<u32>,
    seq: Option<&str>,
    modifiers: &[String],
) -> Result<Message> {
    let mapped_mods = map_modifiers(modifiers);
    let has_hotkey_mod = mapped_mods.iter().any(|m| {
        matches!(
            ControlKey::try_from(*m),
            Ok(ControlKey::Control
                | ControlKey::RControl
                | ControlKey::Alt
                | ControlKey::RAlt
                | ControlKey::Meta
                | ControlKey::RWin)
        )
    });

    let (union, ev_down, ev_press) = if let Some(name) = control_key {
        let Some(ck) = map_control_key(name) else {
            bail!("unsupported control key: {name}");
        };
        if matches!(ck, ControlKey::CtrlAltDel | ControlKey::LockScreen) {
            // Function keys must fire ONCE in Legacy mode (press=true calls handle_key twice).
            (key_event::Union::ControlKey(ck.into()), true, false)
        } else {
            (key_event::Union::ControlKey(ck.into()), down, press)
        }
    } else if let Some(cp) = unicode {
        if has_hotkey_mod {
            // Hotkeys like Ctrl+C / Win+R expect Chr with press=true in Legacy mode.
            (key_event::Union::Chr(cp), false, true)
        } else {
            // Printable Unicode runs regardless of `down`, so send down=true, press=false to avoid double typing.
            (key_event::Union::Unicode(cp), true, false)
        }
    } else if let Some(text) = seq {
        (key_event::Union::Seq(text.to_string()), true, false)
    } else {
        bail!("key event must include control_key, unicode, or seq");
    };

    Ok(Message {
        union: Some(message::Union::KeyEvent(KeyEvent {
            down: ev_down,
            press: ev_press,
            union: Some(union),
            modifiers: mapped_mods,
            mode: KeyboardMode::Legacy.into(),
        })),
    })
}

pub fn build_ctrl_alt_del() -> Message {
    Message {
        union: Some(message::Union::KeyEvent(KeyEvent {
            down: true,
            press: false,
            union: Some(key_event::Union::ControlKey(ControlKey::CtrlAltDel.into())),
            modifiers: Vec::new(),
            mode: KeyboardMode::Legacy.into(),
        })),
    }
}

pub fn build_lock_screen() -> Message {
    Message {
        union: Some(message::Union::KeyEvent(KeyEvent {
            down: true,
            press: false,
            union: Some(key_event::Union::ControlKey(ControlKey::LockScreen.into())),
            modifiers: Vec::new(),
            mode: KeyboardMode::Legacy.into(),
        })),
    }
}

pub fn build_clipboard(text: &str) -> Message {
    Message {
        union: Some(message::Union::Clipboard(Clipboard {
            compress: false,
            content: text.as_bytes().to_vec(),
            width: 0,
            height: 0,
            format: ClipboardFormat::Text.into(),
            special_name: String::new(),
        })),
    }
}

fn opt_bool(value: Option<bool>) -> i32 {
    match value {
        Some(true) => BoolOption::Yes.into(),
        Some(false) => BoolOption::No.into(),
        None => BoolOption::NotSet.into(),
    }
}

pub fn build_quality_option(
    level: Option<&str>,
    view_only: Option<bool>,
    show_remote_cursor: Option<bool>,
    disable_clipboard: Option<bool>,
    custom_fps: Option<i32>,
) -> Message {
    let image_quality = match level {
        Some("best") => ImageQuality::Best.into(),
        Some("balanced") => ImageQuality::Balanced.into(),
        Some("low") | Some("optimized") => ImageQuality::Low.into(),
        _ => ImageQuality::NotSet.into(),
    };
    Message {
        union: Some(message::Union::Misc(Misc {
            union: Some(misc::Union::Option(OptionMessage {
                image_quality,
                disable_keyboard: opt_bool(view_only),
                show_remote_cursor: opt_bool(show_remote_cursor),
                disable_clipboard: opt_bool(disable_clipboard),
                custom_fps: custom_fps.unwrap_or(0).clamp(0, 60),
                ..Default::default()
            })),
        })),
    }
}

pub fn build_switch_display(display: i32) -> Message {
    Message {
        union: Some(message::Union::Misc(Misc {
            union: Some(misc::Union::CaptureDisplays(CaptureDisplays {
                add: Vec::new(),
                sub: Vec::new(),
                set: vec![display],
            })),
        })),
    }
}

pub fn build_refresh_video(display: Option<i32>) -> Message {
    let inner = match display {
        Some(d) => misc::Union::RefreshVideoDisplay(d),
        None => misc::Union::RefreshVideo(true),
    };
    Message {
        union: Some(message::Union::Misc(Misc { union: Some(inner) })),
    }
}

pub fn build_test_delay_echo(t: TestDelay) -> Message {
    Message {
        union: Some(message::Union::TestDelay(t)),
    }
}

pub fn build_client_test_delay(time_ms: i64) -> Message {
    Message {
        union: Some(message::Union::TestDelay(TestDelay {
            time: time_ms,
            from_client: true,
            last_delay: 0,
            target_bitrate: 0,
        })),
    }
}

pub fn build_audio_option(disable_audio: bool) -> Message {
    Message {
        union: Some(message::Union::Misc(Misc {
            union: Some(misc::Union::Option(OptionMessage {
                disable_audio: opt_bool(Some(disable_audio)),
                ..Default::default()
            })),
        })),
    }
}

pub fn build_chat_message(text: &str) -> Message {
    Message {
        union: Some(message::Union::Misc(Misc {
            union: Some(misc::Union::ChatMessage(ChatMessage {
                text: text.to_string(),
            })),
        })),
    }
}

pub fn build_file_read_dir(path: &str, include_hidden: bool) -> Message {
    Message {
        union: Some(message::Union::FileAction(FileAction {
            union: Some(file_action::Union::ReadDir(ReadDir {
                path: path.to_string(),
                include_hidden,
            })),
        })),
    }
}

pub fn build_file_send_request(job_id: i32, path: &str) -> Message {
    Message {
        union: Some(message::Union::FileAction(FileAction {
            union: Some(file_action::Union::Send(FileTransferSendRequest {
                id: job_id,
                path: path.to_string(),
                include_hidden: true,
                file_num: 0,
                file_type: 0,
            })),
        })),
    }
}

pub fn build_file_send_confirm(job_id: i32, file_num: i32, offset_blk: u32) -> Message {
    Message {
        union: Some(message::Union::FileAction(FileAction {
            union: Some(file_action::Union::SendConfirm(
                FileTransferSendConfirmRequest {
                    id: job_id,
                    file_num,
                    union: Some(file_transfer_send_confirm_request::Union::OffsetBlk(
                        offset_blk,
                    )),
                },
            )),
        })),
    }
}

pub fn build_file_receive_request(
    job_id: i32,
    path: &str,
    size: u64,
    modified_time: u64,
) -> Message {
    Message {
        union: Some(message::Union::FileAction(FileAction {
            union: Some(file_action::Union::Receive(FileTransferReceiveRequest {
                id: job_id,
                path: path.to_string(),
                files: vec![FileEntry {
                    entry_type: FileType::File as i32,
                    name: String::new(),
                    is_hidden: false,
                    size,
                    modified_time,
                }],
                file_num: 0,
                total_size: size,
            })),
        })),
    }
}

pub fn build_file_block(job_id: i32, file_num: i32, blk_id: u32, data: Vec<u8>) -> Message {
    Message {
        union: Some(message::Union::FileResponse(FileResponse {
            union: Some(file_response::Union::Block(FileTransferBlock {
                id: job_id,
                file_num,
                data,
                compressed: false,
                blk_id,
            })),
        })),
    }
}

pub fn build_file_done(job_id: i32, file_num: i32) -> Message {
    Message {
        union: Some(message::Union::FileResponse(FileResponse {
            union: Some(file_response::Union::Done(FileTransferDone {
                id: job_id,
                file_num,
            })),
        })),
    }
}

pub fn build_file_create_dir(job_id: i32, path: &str) -> Message {
    Message {
        union: Some(message::Union::FileAction(FileAction {
            union: Some(file_action::Union::Create(FileDirCreate {
                id: job_id,
                path: path.to_string(),
            })),
        })),
    }
}

pub fn build_file_remove_file(job_id: i32, path: &str) -> Message {
    Message {
        union: Some(message::Union::FileAction(FileAction {
            union: Some(file_action::Union::RemoveFile(FileRemoveFile {
                id: job_id,
                path: path.to_string(),
                file_num: 0,
            })),
        })),
    }
}

pub fn build_file_remove_dir(job_id: i32, path: &str, recursive: bool) -> Message {
    Message {
        union: Some(message::Union::FileAction(FileAction {
            union: Some(file_action::Union::RemoveDir(FileRemoveDir {
                id: job_id,
                path: path.to_string(),
                recursive,
            })),
        })),
    }
}

pub fn file_dir_to_json(dir: &proto::FileDirectory) -> serde_json::Value {
    let entries: Vec<serde_json::Value> = dir
        .entries
        .iter()
        .map(|e| {
            let kind = match FileType::try_from(e.entry_type) {
                Ok(FileType::Dir) => "dir",
                Ok(FileType::DirLink) => "dir_link",
                Ok(FileType::DirDrive) => "drive",
                Ok(FileType::File) => "file",
                Ok(FileType::FileLink) => "file_link",
                Err(_) => "file",
            };
            serde_json::json!({
                "name": e.name,
                "type": kind,
                "is_hidden": e.is_hidden,
                "size": e.size,
                "modified_time": e.modified_time,
            })
        })
        .collect();
    serde_json::json!({
        "id": dir.id,
        "path": dir.path,
        "entries": entries,
    })
}

pub fn decompress_zstd(data: &[u8]) -> Result<Vec<u8>> {
    let mut decoder = ruzstd::StreamingDecoder::new(data)?;
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = decoder.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if out.len() + n > MAX_DECOMPRESSED_BYTES {
            bail!("decompressed payload exceeded safety limit");
        }
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

pub fn peer_info_to_json(pi: &proto::PeerInfo) -> serde_json::Value {
    let displays: Vec<serde_json::Value> = pi
        .displays
        .iter()
        .enumerate()
        .map(|(idx, d)| {
            serde_json::json!({
                "index": idx,
                "name": d.name,
                "x": d.x,
                "y": d.y,
                "width": d.width,
                "height": d.height,
                "online": d.online,
                "scale": d.scale,
                "cursor_embedded": d.cursor_embedded,
            })
        })
        .collect();
    serde_json::json!({
        "hostname": pi.hostname,
        "username": pi.username,
        "platform": pi.platform,
        "version": pi.version,
        "current_display": pi.current_display,
        "sas_enabled": pi.sas_enabled,
        "displays": displays,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_event_masks_match_rustdesk_protocol() {
        let mv = build_mouse_event("move", None, 100, 200, &[]).unwrap();
        match mv.union {
            Some(message::Union::MouseEvent(e)) => {
                assert_eq!(e.mask, 0);
                assert_eq!((e.x, e.y), (100, 200));
            }
            _ => panic!("expected MouseEvent"),
        }

        let down = build_mouse_event("down", Some("left"), 50, 60, &[]).unwrap();
        match down.union {
            Some(message::Union::MouseEvent(e)) => assert_eq!(e.mask, 0x09),
            _ => panic!("expected MouseEvent"),
        }

        let up = build_mouse_event("up", Some("right"), 50, 60, &["Shift".into()]).unwrap();
        match up.union {
            Some(message::Union::MouseEvent(e)) => {
                assert_eq!(e.mask, 0x12);
                assert_eq!(e.modifiers, vec![ControlKey::Shift as i32]);
            }
            _ => panic!("expected MouseEvent"),
        }

        let wheel = build_mouse_event("wheel", None, 0, -1, &[]).unwrap();
        match wheel.union {
            Some(message::Union::MouseEvent(e)) => {
                assert_eq!(e.mask, MOUSE_TYPE_WHEEL);
                assert_eq!(e.y, -1);
            }
            _ => panic!("expected MouseEvent"),
        }
    }

    #[test]
    fn key_events_and_actions_map_cleanly() {
        let enter = build_key_event(true, false, Some("Enter"), None, None, &[]).unwrap();
        match enter.union {
            Some(message::Union::KeyEvent(k)) => {
                assert!(k.down);
                assert!(!k.press);
                assert_eq!(k.mode, KeyboardMode::Legacy as i32);
                assert_eq!(
                    k.union,
                    Some(key_event::Union::ControlKey(ControlKey::Return as i32))
                );
            }
            _ => panic!("expected KeyEvent"),
        }

        let cedilla = build_key_event(false, true, None, Some('ç' as u32), None, &[]).unwrap();
        match cedilla.union {
            Some(message::Union::KeyEvent(k)) => {
                assert!(k.down);
                assert!(!k.press);
                assert_eq!(k.mode, KeyboardMode::Legacy as i32);
                assert_eq!(k.union, Some(key_event::Union::Unicode('ç' as u32)));
            }
            _ => panic!("expected KeyEvent"),
        }

        let copy =
            build_key_event(false, true, None, Some('c' as u32), None, &["Control".into()])
                .unwrap();
        match copy.union {
            Some(message::Union::KeyEvent(k)) => {
                assert!(k.press);
                assert_eq!(k.mode, KeyboardMode::Legacy as i32);
                assert_eq!(k.union, Some(key_event::Union::Chr('c' as u32)));
            }
            _ => panic!("expected hotkey KeyEvent"),
        }

        match build_ctrl_alt_del().union {
            Some(message::Union::KeyEvent(k)) => {
                assert!(k.down);
                assert!(!k.press);
                assert_eq!(k.mode, KeyboardMode::Legacy as i32);
                assert_eq!(
                    k.union,
                    Some(key_event::Union::ControlKey(ControlKey::CtrlAltDel as i32))
                );
            }
            _ => panic!("expected CtrlAltDel KeyEvent"),
        }

        match build_lock_screen().union {
            Some(message::Union::KeyEvent(k)) => {
                assert!(k.down);
                assert!(!k.press);
                assert_eq!(k.mode, KeyboardMode::Legacy as i32);
                assert_eq!(
                    k.union,
                    Some(key_event::Union::ControlKey(ControlKey::LockScreen as i32))
                );
            }
            _ => panic!("expected LockScreen KeyEvent"),
        }
    }

    #[test]
    fn clipboard_and_quality_builders_set_fields() {
        match build_clipboard("olá mundo").union {
            Some(message::Union::Clipboard(c)) => {
                assert_eq!(c.format, ClipboardFormat::Text as i32);
                assert_eq!(String::from_utf8(c.content).unwrap(), "olá mundo");
            }
            _ => panic!("expected Clipboard"),
        }

        match build_quality_option(Some("best"), Some(true), Some(true), Some(false), Some(30)).union
        {
            Some(message::Union::Misc(Misc {
                union: Some(misc::Union::Option(o)),
            })) => {
                assert_eq!(o.image_quality, ImageQuality::Best as i32);
                assert_eq!(o.disable_keyboard, BoolOption::Yes as i32);
                assert_eq!(o.show_remote_cursor, BoolOption::Yes as i32);
                assert_eq!(o.disable_clipboard, BoolOption::No as i32);
                assert_eq!(o.custom_fps, 30);
            }
            _ => panic!("expected Misc::Option"),
        }
    }

    #[test]
    fn chat_audio_and_file_builders_encode_expected_variants() {
        match build_chat_message("oi").union {
            Some(message::Union::Misc(Misc {
                union: Some(misc::Union::ChatMessage(c)),
            })) => assert_eq!(c.text, "oi"),
            _ => panic!("expected ChatMessage"),
        }

        match build_audio_option(false).union {
            Some(message::Union::Misc(Misc {
                union: Some(misc::Union::Option(o)),
            })) => assert_eq!(o.disable_audio, BoolOption::No as i32),
            _ => panic!("expected audio OptionMessage"),
        }

        match build_file_send_request(7, "C:\\temp\\a.txt").union {
            Some(message::Union::FileAction(FileAction {
                union: Some(file_action::Union::Send(s)),
            })) => {
                assert_eq!(s.id, 7);
                assert_eq!(s.path, "C:\\temp\\a.txt");
            }
            _ => panic!("expected FileAction::Send"),
        }

        let dir = proto::FileDirectory {
            id: 0,
            path: "C:\\".to_string(),
            entries: vec![proto::FileEntry {
                entry_type: FileType::DirDrive as i32,
                name: "C:".to_string(),
                is_hidden: false,
                size: 0,
                modified_time: 100,
            }],
        };
        let j = file_dir_to_json(&dir);
        assert_eq!(j["entries"][0]["type"], "drive");
        assert_eq!(j["entries"][0]["name"], "C:");
    }

    #[test]
    fn test_delay_builders_preserve_direction_flags() {
        let server_td = TestDelay {
            time: 1234,
            from_client: false,
            last_delay: 42,
            target_bitrate: 1000,
        };
        match build_test_delay_echo(server_td).union {
            Some(message::Union::TestDelay(t)) => {
                assert!(!t.from_client);
                assert_eq!(t.time, 1234);
                assert_eq!(t.last_delay, 42);
                assert_eq!(t.target_bitrate, 1000);
            }
            _ => panic!("expected TestDelay echo"),
        }

        match build_client_test_delay(5678).union {
            Some(message::Union::TestDelay(t)) => {
                assert!(t.from_client);
                assert_eq!(t.time, 5678);
            }
            _ => panic!("expected client TestDelay"),
        }
    }
}
