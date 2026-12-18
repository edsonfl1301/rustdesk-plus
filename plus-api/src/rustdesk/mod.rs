pub mod client;
pub mod codec;
pub mod crypto;
pub mod input;

#[allow(clippy::all, dead_code)]
pub mod proto {
    include!(concat!(env!("OUT_DIR"), "/hbb.rs"));
}

#[cfg(test)]
mod tests {
    use super::proto;
    use prost::Message as _;

    #[test]
    fn roundtrip_rendezvous_and_message_protos() {
        let rm = proto::RendezvousMessage {
            union: Some(proto::rendezvous_message::Union::PunchHoleRequest(
                proto::PunchHoleRequest {
                    id: "380911074".to_string(),
                    force_relay: true,
                    version: "1.3.9".to_string(),
                    ..Default::default()
                },
            )),
        };
        let encoded = rm.encode_to_vec();
        let decoded = proto::RendezvousMessage::decode(encoded.as_slice()).unwrap();
        match decoded.union {
            Some(proto::rendezvous_message::Union::PunchHoleRequest(req)) => {
                assert_eq!(req.id, "380911074");
                assert!(req.force_relay);
            }
            other => panic!("unexpected rendezvous variant: {other:?}"),
        }

        let msg = proto::Message {
            union: Some(proto::message::Union::LoginRequest(proto::LoginRequest {
                username: "380911074".to_string(),
                my_id: "rdplusweb".to_string(),
                my_name: "Web Test".to_string(),
                ..Default::default()
            })),
        };
        let encoded = msg.encode_to_vec();
        let decoded = proto::Message::decode(encoded.as_slice()).unwrap();
        match decoded.union {
            Some(proto::message::Union::LoginRequest(lr)) => {
                assert_eq!(lr.username, "380911074");
                assert_eq!(lr.my_id, "rdplusweb");
            }
            other => panic!("unexpected message variant: {other:?}"),
        }
    }
}
