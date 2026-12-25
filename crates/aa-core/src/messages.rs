//! The protobuf bodies of the control messages.
//!
//! Responsibilities: the fields of each body that the session reads or writes.
//!
//! Does not own: message IDs and their order (see the engine).
//!
//! Dependencies: `prost`.
//!
//! Constraints: written by hand, so that no build needs `protoc`. Bodies come
//! from the phone and are untrusted.
//!
//! Protocol sources, unverified with a real phone: LIVI at `85a9bd2`
//! (`native/crates/livi-aa-proto/proto/control.proto` and
//! `service_discovery.proto`) and aasdk at `046b3b3`. Based on LIVI by Lasse
//! Heitgres (<https://github.com/f-io/LIVI>).

/// Answer to the phone's service discovery request.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct ServiceDiscoveryResponse {
    /// The services the phone may open.
    #[prost(message, repeated, tag = "1")]
    pub(crate) services: Vec<ServiceEntry>,
    /// Maker of the vehicle.
    #[prost(string, optional, tag = "2")]
    pub(crate) manufacturer: Option<String>,
    /// Model of the vehicle.
    #[prost(string, optional, tag = "3")]
    pub(crate) model: Option<String>,
    /// Model year of the vehicle.
    #[prost(string, optional, tag = "4")]
    pub(crate) model_year: Option<String>,
    /// Identifier of the vehicle.
    #[prost(string, optional, tag = "5")]
    pub(crate) vehicle_id: Option<String>,
    /// 0 for a left, 1 for a right driver seat.
    #[prost(int32, optional, tag = "6")]
    pub(crate) driver_position: Option<i32>,
    /// Maker of the head unit.
    #[prost(string, optional, tag = "7")]
    pub(crate) head_unit_make: Option<String>,
    /// Model of the head unit.
    #[prost(string, optional, tag = "8")]
    pub(crate) head_unit_model: Option<String>,
    /// Build of the head unit software.
    #[prost(string, optional, tag = "9")]
    pub(crate) software_build: Option<String>,
    /// Version of the head unit software.
    #[prost(string, optional, tag = "10")]
    pub(crate) software_version: Option<String>,
    /// Name the phone may show.
    #[prost(string, optional, tag = "14")]
    pub(crate) display_name: Option<String>,
}

/// One advertised service. Its descriptor fields arrive with the services.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct ServiceEntry {
    /// Service ID, also the channel it is opened on.
    #[prost(int32, required, tag = "1")]
    pub(crate) id: i32,
}

/// The phone asks to open a channel.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct ChannelOpenRequest {
    /// Priority of the channel.
    #[prost(sint32, required, tag = "1")]
    pub(crate) priority: i32,
    /// Service to open.
    #[prost(int32, required, tag = "2")]
    pub(crate) service_id: i32,
}

/// Answer to a channel open request.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct ChannelOpenResponse {
    /// 0 for success.
    #[prost(int32, required, tag = "1")]
    pub(crate) status: i32,
}

/// A liveness probe.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct PingRequest {
    /// Time of the sender, in nanoseconds.
    #[prost(int64, required, tag = "1")]
    pub(crate) timestamp_ns: i64,
}

/// Answer to a liveness probe.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct PingResponse {
    /// The timestamp of the request.
    #[prost(int64, required, tag = "1")]
    pub(crate) timestamp_ns: i64,
}

/// A side asks to end the session.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct ByeByeRequest {
    /// Why; 1 is a selection of the user.
    #[prost(int32, required, tag = "1")]
    pub(crate) reason: i32,
}

/// Answer to a goodbye; it has no fields.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct ByeByeResponse {}

/// Settings that follow the status in a version response.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct VersionOptions {
    /// Settings of the connection.
    #[prost(message, optional, tag = "1")]
    pub(crate) connection: Option<ConnectionSettings>,
}

/// Settings of the connection.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct ConnectionSettings {
    /// How the phone wants to be pinged.
    #[prost(message, optional, tag = "1")]
    pub(crate) ping: Option<PingSettings>,
}

/// Ping times that the phone asks for.
#[derive(Clone, PartialEq, prost::Message)]
#[allow(dead_code, reason = "the engine does not use it yet")]
pub(crate) struct PingSettings {
    /// Silence after which the link is lost, in milliseconds.
    #[prost(uint32, optional, tag = "1")]
    pub(crate) timeout_ms: Option<u32>,
    /// Time between pings, in milliseconds.
    #[prost(uint32, optional, tag = "2")]
    pub(crate) interval_ms: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message as _;

    /// Encoded bytes match the wire format.
    ///
    /// Test case: TC-114
    /// Verifies: Q-01
    #[test]
    fn messages_encode_to_their_wire_bytes() {
        let ping = PingRequest { timestamp_ns: 1000 };
        assert_eq!(ping.encode_to_vec(), [0x08, 0xe8, 0x07]);
        // A required field is written even when it is zero.
        let response = ChannelOpenResponse { status: 0 };
        assert_eq!(response.encode_to_vec(), [0x08, 0x00]);
    }

    /// Bodies of the phone are read by field number.
    ///
    /// Test case: TC-115
    /// Verifies: Q-01
    #[test]
    fn messages_decode_from_wire_bytes() {
        let open = ChannelOpenRequest::decode([0x08, 0x00, 0x10, 0x03].as_slice());
        assert_eq!(open.ok().map(|o| (o.priority, o.service_id)), Some((0, 3)));
        // Fields 3 and 4 of the settings are not declared: they show that
        // unknown fields are skipped.
        let options = [
            0x0a, 0x0d, 0x0a, 0x0b, 0x08, 0xc0, 0x3e, 0x10, 0xe8, 0x07, 0x18, 0xc8, 0x01, 0x20,
            0x05,
        ];
        let ping = VersionOptions::decode(options.as_slice())
            .ok()
            .and_then(|o| o.connection)
            .and_then(|c| c.ping)
            .expect("ping settings");
        assert_eq!(
            (ping.timeout_ms, ping.interval_ms),
            (Some(8000), Some(1000))
        );
    }
}
