//! RustDesk relay session client (hbbs rendezvous + hbbr relay + NaCl E2E + login).
use anyhow::{anyhow, bail, ensure, Context, Result};
use bytes::BytesMut;
use prost::Message as _;
use std::time::Duration;
use tokio::{net::TcpStream, time::timeout};
use uuid::Uuid;

use super::{
    codec::{read_frame_buffered, write_frame, DEFAULT_MAX_FRAME_SIZE},
    crypto::{
        hash_password, parse_server_pubkey, seal_symmetric_key, verify_nacl_signed, StreamCipher,
        KX_VERSION_LATEST,
    },
    proto::{
        self, login_response, message, punch_hole_response, rendezvous_message,
        supported_decoding::PreferCodec, ConnType, KeyExchange, LoginRequest, OptionMessage,
        PublicKey, PunchHoleRequest, RendezvousMessage, RequestRelay, SupportedDecoding,
    },
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const CLIENT_VERSION: &str = "1.3.9";

pub struct FramedStream {
    stream: TcpStream,
    read_buf: BytesMut,
    cipher: Option<StreamCipher>,
}

impl FramedStream {
    pub async fn connect(addr: &str) -> Result<Self> {
        let stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
            .await
            .with_context(|| format!("TCP connect timeout to {addr}"))?
            .with_context(|| format!("TCP connect failed to {addr}"))?;
        let _ = stream.set_nodelay(true);
        Ok(Self {
            stream,
            read_buf: BytesMut::with_capacity(64 * 1024),
            cipher: None,
        })
    }

    pub fn set_cipher(&mut self, cipher: StreamCipher) {
        self.cipher = Some(cipher);
    }

    pub fn is_secured(&self) -> bool {
        self.cipher.is_some()
    }

    pub async fn send_proto<M: prost::Message>(&mut self, msg: &M) -> Result<()> {
        let raw = msg.encode_to_vec();
        let payload = match self.cipher.as_mut() {
            Some(c) => c.encrypt(&raw)?,
            None => raw,
        };
        write_frame(&mut self.stream, &payload).await
    }

    pub async fn recv_raw(&mut self) -> Result<Option<Vec<u8>>> {
        let Some(frame) =
            read_frame_buffered(&mut self.stream, &mut self.read_buf, DEFAULT_MAX_FRAME_SIZE)
                .await?
        else {
            return Ok(None);
        };
        match self.cipher.as_mut() {
            Some(c) => Ok(Some(c.decrypt(&frame)?)),
            None => Ok(Some(frame)),
        }
    }

    pub async fn recv_rendezvous(&mut self) -> Result<Option<RendezvousMessage>> {
        let Some(bytes) = self.recv_raw().await? else {
            return Ok(None);
        };
        let msg = RendezvousMessage::decode(bytes.as_slice())
            .context("failed to decode RendezvousMessage")?;
        Ok(Some(msg))
    }

    pub async fn recv_message(&mut self) -> Result<Option<proto::Message>> {
        loop {
            let Some(bytes) = self.recv_raw().await? else {
                return Ok(None);
            };
            if bytes.is_empty() {
                continue;
            }
            let msg = proto::Message::decode(bytes.as_slice())
                .context("failed to decode RustDesk Message")?;
            return Ok(Some(msg));
        }
    }
}

pub struct RustDeskSession {
    pub stream: FramedStream,
    pub peer_info: proto::PeerInfo,
    pub secured: bool,
    pub kx_version: u32,
}

impl RustDeskSession {
    pub async fn next_message(&mut self) -> Result<Option<proto::Message>> {
        self.stream.recv_message().await
    }

    pub async fn send_message(&mut self, msg: &proto::Message) -> Result<()> {
        self.stream.send_proto(msg).await
    }

    pub async fn capture_displays(&mut self, set: Vec<i32>) -> Result<()> {
        let msg = proto::Message {
            union: Some(message::Union::Misc(proto::Misc {
                union: Some(proto::misc::Union::CaptureDisplays(
                    proto::CaptureDisplays {
                        add: Vec::new(),
                        sub: Vec::new(),
                        set,
                    },
                )),
            })),
        };
        self.send_message(&msg).await
    }

    pub async fn refresh_video(&mut self, display: Option<i32>) -> Result<()> {
        let inner = match display {
            Some(d) => proto::misc::Union::RefreshVideoDisplay(d),
            None => proto::misc::Union::RefreshVideo(true),
        };
        let msg = proto::Message {
            union: Some(message::Union::Misc(proto::Misc { union: Some(inner) })),
        };
        self.send_message(&msg).await
    }

    pub async fn send_video_received(&mut self) -> Result<()> {
        let msg = proto::Message {
            union: Some(message::Union::Misc(proto::Misc {
                union: Some(proto::misc::Union::VideoReceived(true)),
            })),
        };
        self.send_message(&msg).await
    }
}

/// Performs hbbs `KeyExchange` when the server offers one.
async fn handle_hbbs_key_exchange(
    stream: &mut FramedStream,
    server_pk: &[u8; 32],
    encrypt: bool,
) -> Result<Option<RendezvousMessage>> {
    let first = match timeout(Duration::from_secs(3), stream.recv_rendezvous()).await {
        Ok(Ok(Some(msg))) => msg,
        Ok(Ok(None)) => return Ok(None),
        Ok(Err(e)) => return Err(e),
        Err(_) => return Ok(None),
    };
    let Some(rendezvous_message::Union::KeyExchange(ex)) = first.union else {
        return Ok(Some(first));
    };
    if !encrypt {
        // Plain path (matches RustDesk client.rs when no token is used)
        return Ok(None);
    }
    ensure!(
        !ex.keys.is_empty(),
        "hbbs KeyExchange offer had no signed public key"
    );
    let their_pk_slice = verify_nacl_signed(&ex.keys[0], server_pk)
        .context("hbbs KeyExchange signature verification failed")?;
    let their_pk: [u8; 32] = their_pk_slice
        .try_into()
        .map_err(|_| anyhow!("hbbs KeyExchange pk length invalid: {}", their_pk_slice.len()))?;
    let (our_pk, sealed_key, sym_key) = seal_symmetric_key(their_pk)?;
    let picked = ex.version.min(KX_VERSION_LATEST);
    let resp = RendezvousMessage {
        union: Some(rendezvous_message::Union::KeyExchange(KeyExchange {
            keys: vec![our_pk.clone(), sealed_key],
            version: picked,
            ..Default::default()
        })),
    };
    stream.send_proto(&resp).await?;
    let cipher = if picked == 0 {
        StreamCipher::new_v0(sym_key)
    } else {
        StreamCipher::new_v1(sym_key, true, &our_pk, &their_pk, ex.version, picked)?
    };
    stream.set_cipher(cipher);
    Ok(None)
}

async fn recv_next_non_kx_timeout(
    stream: &mut FramedStream,
    wait: Duration,
    label: &str,
) -> Result<Option<RendezvousMessage>> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        let msg = match timeout(remaining, stream.recv_rendezvous()).await {
            Ok(Ok(Some(m))) => m,
            Ok(Ok(None)) => bail!("hbbs closed connection during {label}"),
            Ok(Err(e)) => return Err(e),
            Err(_) => return Ok(None),
        };
        if matches!(
            msg.union,
            Some(rendezvous_message::Union::KeyExchange(_))
        ) {
            continue;
        }
        return Ok(Some(msg));
    }
}

pub struct PendingLoginSession {
    pub stream: FramedStream,
    pub hash: proto::Hash,
    pub peer_id: String,
    pub secured: bool,
    pub kx_version: u32,
}

pub enum LoginOutcome {
    Success(RustDeskSession),
    AuthRequired(String),
    Error(String),
}

fn is_auth_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("password")
        || lower.contains("wrong")
        || lower.contains("verification")
        || lower.contains("2fa")
        || lower.contains("senha")
        || lower.contains("empty")
}

impl PendingLoginSession {
    pub async fn attempt_login(
        self,
        password: &str,
        operator_name: &str,
    ) -> Result<(LoginOutcome, Option<PendingLoginSession>)> {
        self.attempt_login_with_mode(password, operator_name, false)
            .await
    }

    pub async fn attempt_login_with_mode(
        mut self,
        password: &str,
        operator_name: &str,
        file_transfer: bool,
    ) -> Result<(LoginOutcome, Option<PendingLoginSession>)> {
        let pw_hash = hash_password(password, &self.hash.salt, &self.hash.challenge);
        let union = if file_transfer {
            Some(proto::login_request::Union::FileTransfer(
                proto::FileTransfer {
                    dir: String::new(),
                    show_hidden: false,
                },
            ))
        } else {
            None
        };
        let option = if file_transfer {
            Some(OptionMessage {
                enable_file_transfer: proto::option_message::BoolOption::Yes.into(),
                ..Default::default()
            })
        } else {
            Some(OptionMessage {
                image_quality: proto::ImageQuality::Balanced.into(),
                disable_audio: proto::option_message::BoolOption::Yes.into(),
                supported_decoding: Some(SupportedDecoding {
                    ability_vp9: 1,
                    ability_vp8: 1,
                    prefer: PreferCodec::Vp9.into(),
                    ..Default::default()
                }),
                ..Default::default()
            })
        };
        let login = proto::Message {
            union: Some(message::Union::LoginRequest(LoginRequest {
                username: self.peer_id.clone(),
                password: pw_hash,
                my_id: "rdplusweb".to_string(),
                my_name: operator_name.to_string(),
                my_platform: "Linux".to_string(),
                version: CLIENT_VERSION.to_string(),
                session_id: rand::random::<u64>(),
                option,
                union,
                ..Default::default()
            })),
        };
        self.stream.send_proto(&login).await?;

        loop {
            let msg = timeout(HANDSHAKE_TIMEOUT, self.stream.recv_message())
                .await
                .context("timed out waiting for LoginResponse")??
                .ok_or_else(|| anyhow!("peer closed connection during login"))?;
            match msg.union {
                Some(message::Union::Hash(new_hash)) => {
                    self.hash = new_hash;
                }
                Some(message::Union::LoginResponse(lr)) => match lr.union {
                    Some(login_response::Union::PeerInfo(pi)) => {
                        let secured = self.secured;
                        let kx_version = self.kx_version;
                        return Ok((
                            LoginOutcome::Success(RustDeskSession {
                                stream: self.stream,
                                peer_info: pi,
                                secured,
                                kx_version,
                            }),
                            None,
                        ));
                    }
                    Some(login_response::Union::Error(e)) => {
                        if is_auth_error(&e) {
                            return Ok((LoginOutcome::AuthRequired(e), Some(self)));
                        }
                        return Ok((LoginOutcome::Error(e), None));
                    }
                    None => {
                        return Ok((
                            LoginOutcome::Error("empty LoginResponse from peer".to_string()),
                            None,
                        ));
                    }
                },
                Some(message::Union::TestDelay(t)) if !t.from_client => {
                    let echo = proto::Message {
                        union: Some(message::Union::TestDelay(t)),
                    };
                    let _ = self.stream.send_proto(&echo).await;
                }
                _ => continue,
            }
        }
    }
}

pub async fn open_relay_and_handshake(
    hbbs_addr: &str,
    hbbr_addr: &str,
    server_key_b64: &str,
    peer_id: &str,
) -> Result<PendingLoginSession> {
    let server_pk = parse_server_pubkey(server_key_b64)?;

    // 1. PunchHoleRequest (force_relay = true) to hbbs with up to 3 attempts
    let mut ph_stream = FramedStream::connect(hbbs_addr).await?;
    let maybe_msg = handle_hbbs_key_exchange(&mut ph_stream, &server_pk, true).await?;
    let ph_req = RendezvousMessage {
        union: Some(rendezvous_message::Union::PunchHoleRequest(
            PunchHoleRequest {
                id: peer_id.to_string(),
                licence_key: server_key_b64.trim().to_string(),
                conn_type: ConnType::DefaultConn.into(),
                version: CLIENT_VERSION.to_string(),
                force_relay: true,
                ..Default::default()
            },
        )),
    };

    let mut ph_msg_opt = match maybe_msg {
        Some(m) if !matches!(m.union, Some(rendezvous_message::Union::KeyExchange(_))) => Some(m),
        _ => None,
    };
    if ph_msg_opt.is_none() {
        for attempt in 1u64..=3 {
            ph_stream.send_proto(&ph_req).await?;
            if let Some(m) = recv_next_non_kx_timeout(
                &mut ph_stream,
                Duration::from_secs(attempt * 3),
                "PunchHoleRequest",
            )
            .await?
            {
                ph_msg_opt = Some(m);
                break;
            }
        }
    }
    let ph_msg =
        ph_msg_opt.ok_or_else(|| anyhow!("PunchHoleRequest timed out waiting for hbbs response"))?;

    let ph = match ph_msg.union {
        Some(rendezvous_message::Union::PunchHoleResponse(ph)) => ph,
        other => bail!("unexpected hbbs response to PunchHoleRequest: {other:?}"),
    };
    if ph.socket_addr.is_empty() {
        if !ph.other_failure.is_empty() {
            bail!("PunchHole failed: {}", ph.other_failure);
        }
        let reason = match punch_hole_response::Failure::try_from(ph.failure) {
            Ok(punch_hole_response::Failure::IdNotExist) => "ID does not exist",
            Ok(punch_hole_response::Failure::Offline) => "Remote desktop is offline",
            Ok(punch_hole_response::Failure::LicenseMismatch) => "Key mismatch",
            Ok(punch_hole_response::Failure::LicenseOveruse) => "Key overuse",
            Err(_) => "Unknown punch hole failure",
        };
        bail!("PunchHole failed: {reason}");
    }
    let signed_id_pk = ph.pk;
    let relay_server = ph.relay_server;
    drop(ph_stream);

    // 2. RequestRelay to hbbs on a fresh TCP socket per attempt (matches official client.rs)
    let mut uuid = String::new();
    let mut rr_msg_opt = None;
    for _attempt in 1..=3 {
        uuid = Uuid::new_v4().to_string();
        let mut rr_stream = FramedStream::connect(hbbs_addr).await?;
        let _ = handle_hbbs_key_exchange(&mut rr_stream, &server_pk, false).await?;
        let rr_req = RendezvousMessage {
            union: Some(rendezvous_message::Union::RequestRelay(RequestRelay {
                id: peer_id.to_string(),
                uuid: uuid.clone(),
                relay_server: relay_server.clone(),
                secure: true,
                ..Default::default()
            })),
        };
        rr_stream.send_proto(&rr_req).await?;
        if let Some(m) =
            recv_next_non_kx_timeout(&mut rr_stream, Duration::from_secs(5), "RequestRelay")
                .await?
        {
            rr_msg_opt = Some(m);
            drop(rr_stream);
            break;
        }
        drop(rr_stream);
    }
    let rr_msg = rr_msg_opt
        .ok_or_else(|| anyhow!("RequestRelay timed out waiting for hbbs RelayResponse"))?;
    let rr = match rr_msg.union {
        Some(rendezvous_message::Union::RelayResponse(r)) => r,
        other => bail!("unexpected hbbs response to RequestRelay: {other:?}"),
    };
    if !rr.refuse_reason.is_empty() {
        bail!("Relay refused: {}", rr.refuse_reason);
    }

    // 3. Pair on hbbr over the internal Docker network
    let mut relay = FramedStream::connect(hbbr_addr).await?;
    let join = RendezvousMessage {
        union: Some(rendezvous_message::Union::RequestRelay(RequestRelay {
            licence_key: server_key_b64.trim().to_string(),
            id: peer_id.to_string(),
            uuid,
            conn_type: ConnType::DefaultConn.into(),
            ..Default::default()
        })),
    };
    relay.send_proto(&join).await?;

    // 4. Verify peer SignedId and negotiate NaCl encryption
    let kx_version = secure_peer_connection(&mut relay, &server_pk, peer_id, &signed_id_pk).await?;

    // 5. Wait for Hash challenge
    let hash = loop {
        let msg = timeout(HANDSHAKE_TIMEOUT, relay.recv_message())
            .await
            .context("timed out waiting for peer Hash challenge")??
            .ok_or_else(|| anyhow!("peer closed connection before Hash"))?;
        match msg.union {
            Some(message::Union::Hash(h)) => break h,
            Some(message::Union::LoginResponse(lr)) => {
                if let Some(login_response::Union::Error(e)) = lr.union {
                    bail!("peer rejected connection before login: {e}");
                }
            }
            Some(message::Union::TestDelay(t)) if !t.from_client => {
                let echo = proto::Message {
                    union: Some(message::Union::TestDelay(t)),
                };
                let _ = relay.send_proto(&echo).await;
            }
            _ => continue,
        }
    };

    let secured = relay.is_secured();
    Ok(PendingLoginSession {
        stream: relay,
        hash,
        peer_id: peer_id.to_string(),
        secured,
        kx_version,
    })
}

pub async fn connect_via_relay(
    hbbs_addr: &str,
    hbbr_addr: &str,
    server_key_b64: &str,
    peer_id: &str,
    password: &str,
    operator_name: &str,
) -> Result<RustDeskSession> {
    let pending = open_relay_and_handshake(hbbs_addr, hbbr_addr, server_key_b64, peer_id).await?;
    let (outcome, _) = pending.attempt_login(password, operator_name).await?;
    match outcome {
        LoginOutcome::Success(session) => Ok(session),
        LoginOutcome::AuthRequired(msg) | LoginOutcome::Error(msg) => {
            bail!("Login failed: {msg}")
        }
    }
}

pub async fn login_file_transfer(
    hbbs_addr: &str,
    hbbr_addr: &str,
    server_key_b64: &str,
    peer_id: &str,
    password: &str,
    operator_name: &str,
) -> Result<RustDeskSession> {
    let pending = open_relay_and_handshake(hbbs_addr, hbbr_addr, server_key_b64, peer_id).await?;
    let (outcome, _) = pending
        .attempt_login_with_mode(password, operator_name, true)
        .await?;
    match outcome {
        LoginOutcome::Success(session) => Ok(session),
        LoginOutcome::AuthRequired(msg) | LoginOutcome::Error(msg) => {
            bail!("File transfer login failed: {msg}")
        }
    }
}

async fn secure_peer_connection(
    relay: &mut FramedStream,
    server_pk: &[u8; 32],
    peer_id: &str,
    signed_id_pk: &[u8],
) -> Result<u32> {
    if signed_id_pk.is_empty() {
        relay.send_proto(&proto::Message::default()).await?;
        return Ok(0);
    }
    let id_pk_bytes = verify_nacl_signed(signed_id_pk, server_pk)
        .context("failed to verify peer pk signed by hbbs")?;
    let id_pk =
        proto::IdPk::decode(id_pk_bytes).context("failed to decode IdPk from hbbs response")?;
    ensure!(
        id_pk.id == peer_id,
        "peer ID mismatch from hbbs: expected {peer_id}, got {}",
        id_pk.id
    );
    let peer_sign_pk: [u8; 32] = id_pk
        .pk
        .try_into()
        .map_err(|_| anyhow!("invalid peer Ed25519 public key length"))?;

    let msg = timeout(HANDSHAKE_TIMEOUT, relay.recv_message())
        .await
        .context("timed out waiting for peer SignedId")??
        .ok_or_else(|| anyhow!("peer closed connection before SignedId"))?;
    let si = match msg.union {
        Some(message::Union::SignedId(si)) => si,
        other => bail!("expected SignedId from peer, got: {other:?}"),
    };
    let peer_id_pk_bytes =
        verify_nacl_signed(&si.id, &peer_sign_pk).context("peer SignedId signature invalid")?;
    let peer_id_pk =
        proto::IdPk::decode(peer_id_pk_bytes).context("failed to decode peer SignedId IdPk")?;
    ensure!(
        peer_id_pk.id == peer_id,
        "peer SignedId mismatch: expected {peer_id}, got {}",
        peer_id_pk.id
    );
    let their_pk_b: [u8; 32] = peer_id_pk
        .pk
        .try_into()
        .map_err(|_| anyhow!("invalid peer X25519 public key length"))?;

    let (our_pk, sealed_key, sym_key) = seal_symmetric_key(their_pk_b)?;
    let advertised = peer_id_pk.kx_version;
    let picked = advertised.min(KX_VERSION_LATEST);

    let pk_msg = proto::Message {
        union: Some(message::Union::PublicKey(PublicKey {
            asymmetric_value: our_pk.clone(),
            symmetric_value: sealed_key,
            kx_version: picked,
        })),
    };
    relay.send_proto(&pk_msg).await?;

    let cipher = if picked == 0 {
        StreamCipher::new_v0(sym_key)
    } else {
        StreamCipher::new_v1(sym_key, true, &our_pk, &their_pk_b, advertised, picked)?
    };
    relay.set_cipher(cipher);
    Ok(picked)
}
