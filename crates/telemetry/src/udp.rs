use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

/// Normalize a user-supplied UDP bind address.
/// Accepts `"9000"` (expanded to `"0.0.0.0:9000"`) or `"IP:PORT"`.
pub fn normalize_bind_addr(raw: &str) -> Result<SocketAddr, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "0.0.0.0:0"
            .parse::<SocketAddr>()
            .map_err(|e| e.to_string());
    }
    if let Ok(port) = trimmed.parse::<u16>() {
        return format!("0.0.0.0:{port}")
            .parse::<SocketAddr>()
            .map_err(|e| format!("Invalid UDP port '{trimmed}': {e}"));
    }
    trimmed
        .parse::<SocketAddr>()
        .map_err(|e| format!("Invalid UDP bind address '{trimmed}': {e}"))
}

pub fn parse_optional_remote(raw: Option<&str>) -> Result<Option<SocketAddr>, String> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let addr = s
        .parse::<SocketAddr>()
        .map_err(|e| format!("Invalid UDP remote address '{s}': {e}"))?;
    Ok(Some(addr))
}

pub struct UdpHandle {
    socket: Arc<UdpSocket>,
    remote_addr: Arc<RwLock<Option<SocketAddr>>>,
    stop_flag: Arc<AtomicBool>,
}

impl UdpHandle {
    pub fn local_addr(&self) -> Result<SocketAddr, String> {
        self.socket
            .local_addr()
            .map_err(|e| format!("Failed to get UDP local addr: {e}"))
    }

    pub fn remote_addr(&self) -> Option<SocketAddr> {
        self.remote_addr.read().ok().and_then(|g| *g)
    }

    pub async fn send_bytes(&self, data: &[u8]) -> Result<(), String> {
        let target = self
            .remote_addr()
            .ok_or_else(|| "No UDP remote address configured or learned yet.".to_string())?;
        self.socket
            .send_to(data, target)
            .await
            .map_err(|e| format!("UDP send to {target} failed: {e}"))?;
        Ok(())
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

/// Open a direct bidirectional UDP socket (no local port forwarding/proxy).
/// Receives JustFloat bytes into `tx` and optionally learns the first sender address
/// when `remote_addr` is not explicitly provided.
pub async fn open_udp(
    bind_addr: &str,
    remote_addr: Option<&str>,
    tx: mpsc::Sender<Vec<u8>>,
    dropped_chunks: Arc<AtomicU64>,
) -> Result<UdpHandle, String> {
    let local = normalize_bind_addr(bind_addr)?;
    let explicit_remote = parse_optional_remote(remote_addr)?;
    let socket = Arc::new(UdpSocket::bind(local).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrNotAvailable {
            format!(
                "无法绑定本机地址 '{local}'（非本机网卡 IP）。请将目标板地址填在「目标地址」，本机监听留 0.0.0.0:0 或本机端口。"
            )
        } else {
            format!("Failed to bind UDP socket '{local}': {e}")
        }
    })?);

    let remote_slot = Arc::new(RwLock::new(explicit_remote));
    let stop_flag = Arc::new(AtomicBool::new(false));

    let rx_socket = socket.clone();
    let rx_remote = remote_slot.clone();
    let rx_stop = stop_flag.clone();
    let learn_peer = explicit_remote.is_none();

    tokio::spawn(async move {
        let mut buf = [0u8; 4096];
        let mut stop_tick = tokio::time::interval(Duration::from_millis(50));
        stop_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = stop_tick.tick() => {
                    if rx_stop.load(Ordering::Relaxed) {
                        break;
                    }
                }
                res = rx_socket.recv_from(&mut buf) => {
                    match res {
                        Ok((n, peer)) if n > 0 => {
                            if learn_peer {
                                if let Ok(mut guard) = rx_remote.write() {
                                    if guard.is_none() {
                                        *guard = Some(peer);
                                    }
                                }
                            }
                            if tx.try_send(buf[..n].to_vec()).is_err() {
                                dropped_chunks.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        Ok(_) => {}
                        Err(_) => {
                            if rx_stop.load(Ordering::Relaxed) {
                                break;
                            }
                        }
                    }
                }
            }
        }
    });

    Ok(UdpHandle {
        socket,
        remote_addr: remote_slot,
        stop_flag,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::justfloat::{encode_justfloat_frame, JustFloatDecoder};
    use crate::protocol::{
        decode_config_frame, encode_config_frame, AxonTypeId, ChannelSlot, AXON_HEADER,
        DEFAULT_MAX_CHANNELS, DEFAULT_RAM_RANGES,
    };

    #[tokio::test]
    async fn udp_loopback_receives_justfloat_and_sends_axon_config() {
        let (tx, mut rx) = mpsc::channel(16);
        let dropped = Arc::new(AtomicU64::new(0));
        let handle = open_udp("127.0.0.1:0", None, tx, dropped)
            .await
            .expect("open receiver udp");
        let recv_addr = handle.local_addr().unwrap();

        let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let peer_addr = peer.local_addr().unwrap();

        let jf = encode_justfloat_frame(&[123.5, -45.25]);
        peer.send_to(&jf, recv_addr).await.unwrap();

        let chunk = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("recv timeout")
            .expect("chunk");
        let mut dec = JustFloatDecoder::new(2).unwrap();
        let frames = dec.feed(&chunk);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0], vec![123.5, -45.25]);

        // Learned remote peer automatically from first incoming packet.
        assert_eq!(handle.remote_addr(), Some(peer_addr));

        // Send Axon config frame back over UDP.
        let slots = vec![ChannelSlot {
            address: 0x2000_0000,
            type_id: AxonTypeId::F32,
        }];
        let cfg = encode_config_frame(
            &slots,
            0xDEAD_BEEF,
            AXON_HEADER,
            DEFAULT_MAX_CHANNELS,
            DEFAULT_RAM_RANGES,
        )
        .unwrap();
        handle.send_bytes(&cfg).await.unwrap();

        let mut reply_buf = [0u8; 128];
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), peer.recv_from(&mut reply_buf))
            .await
            .expect("peer recv timeout")
            .expect("peer recv");
        let (fp, dec_slots) = decode_config_frame(
            &reply_buf[..n],
            AXON_HEADER,
            DEFAULT_MAX_CHANNELS,
            DEFAULT_RAM_RANGES,
        )
        .unwrap();
        assert_eq!(fp, 0xDEAD_BEEF);
        assert_eq!(dec_slots, slots);

        handle.stop();
    }
}
