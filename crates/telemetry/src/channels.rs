use crate::protocol::{AxonTypeId, ChannelSlot};
use mcu_engine::ScalarType;
use mcu_symbols::SymbolIndex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelBindStatus {
    Bound,
    Missing,
    TypeChanged,
    Passive,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryChannel {
    pub id: String,
    pub name: String,
    pub qualified_name: String,
    #[serde(default)]
    pub source_file: Option<String>,
    #[serde(default)]
    pub address: Option<u64>,
    #[serde(default)]
    pub scalar_type: Option<ScalarType>,
    #[serde(default)]
    pub axon_type_id: Option<AxonTypeId>,
    #[serde(default)]
    pub type_name: Option<String>,
    #[serde(default)]
    pub unit: String,
    pub color: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_passive")]
    pub status: ChannelBindStatus,
    #[serde(default)]
    pub note: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_passive() -> ChannelBindStatus {
    ChannelBindStatus::Passive
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChannelTable {
    pub channels: Vec<TelemetryChannel>,
}

impl ChannelTable {
    pub fn set_channels(&mut self, incoming: Vec<TelemetryChannel>) {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(incoming.len());
        for mut ch in incoming {
            let key = if ch.qualified_name.is_empty() {
                ch.name.clone()
            } else {
                ch.qualified_name.clone()
            };
            if seen.insert(key.clone()) {
                if ch.id.is_empty() {
                    ch.id = key.clone();
                }
                if ch.axon_type_id.is_none() {
                    ch.axon_type_id = ch.scalar_type.map(AxonTypeId::from_scalar_type);
                }
                out.push(ch);
            }
        }
        self.channels = out;
    }

    pub fn rebind_with_index(&mut self, idx: &SymbolIndex) -> Vec<TelemetryChannel> {
        for ch in &mut self.channels {
            let prev_type = ch.scalar_type;
            let prev_addr = ch.address;
            // Clear stale binding before re-resolving
            ch.address = None;
            ch.note = None;

            if ch.status == ChannelBindStatus::Passive && ch.qualified_name.is_empty() {
                continue;
            }
            let query = if !ch.qualified_name.is_empty() {
                ch.qualified_name.as_str()
            } else {
                ch.name.as_str()
            };
            match idx.resolve_with_source(query, ch.source_file.as_deref()) {
                Ok(v) => {
                    if v.address.is_none() {
                        ch.status = ChannelBindStatus::Missing;
                        ch.note = Some("变量无固定静态 RAM 地址".to_string());
                        continue;
                    }
                    ch.address = v.address;
                    ch.qualified_name = v.qualified_name;
                    ch.type_name = v.type_name;
                    if let (Some(old_t), Some(new_t)) = (prev_type, v.scalar_type) {
                        if old_t != new_t {
                            ch.status = ChannelBindStatus::TypeChanged;
                            ch.note = Some(format!("类型变更: {old_t:?} -> {new_t:?}"));
                        } else {
                            ch.status = ChannelBindStatus::Bound;
                            if let (Some(oa), Some(na)) = (prev_addr, v.address) {
                                if oa != na {
                                    ch.note = Some(format!(
                                        "地址已更新: 0x{oa:08X} -> 0x{na:08X}"
                                    ));
                                }
                            }
                        }
                    } else {
                        ch.status = ChannelBindStatus::Bound;
                    }
                    ch.scalar_type = v.scalar_type;
                    ch.axon_type_id = v.scalar_type.map(AxonTypeId::from_scalar_type);
                }
                Err(e) => {
                    ch.status = ChannelBindStatus::Missing;
                    ch.note = Some(e.message);
                }
            }
        }
        self.channels.clone()
    }

    pub fn to_axon_slots(&self) -> Result<Vec<ChannelSlot>, String> {
        let mut slots = Vec::new();
        for ch in &self.channels {
            if !ch.enabled {
                continue;
            }
            let addr = ch
                .address
                .ok_or_else(|| format!("Channel '{}' has no resolved address.", ch.name))?;
            if addr > u32::MAX as u64 {
                return Err(format!(
                    "Channel '{}' address 0x{addr:X} exceeds 32-bit range.",
                    ch.name
                ));
            }
            let tid = ch
                .axon_type_id
                .or_else(|| ch.scalar_type.map(AxonTypeId::from_scalar_type))
                .ok_or_else(|| format!("Channel '{}' has unsupported telemetry type.", ch.name))?;
            slots.push(ChannelSlot {
                address: addr as u32,
                type_id: tid,
            });
        }
        Ok(slots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcu_symbols::test_elf::{build_demo_elf, DemoCompiler};

    #[test]
    fn dedup_and_rebind_detects_bound_and_missing() {
        let bytes = build_demo_elf(DemoCompiler::Gcc, [0x22; 16], true);
        let idx = SymbolIndex::from_bytes(&bytes, "demo.elf".into(), "b1", false).unwrap();

        let mut table = ChannelTable::default();
        table.set_channels(vec![
            TelemetryChannel {
                id: "1".into(),
                name: "kp_shadow".into(),
                qualified_name: "kp_shadow".into(),
                source_file: None,
                address: Some(0x2000_0000),
                scalar_type: Some(ScalarType::U32), // intentional mismatch to verify TypeChanged
                axon_type_id: Some(AxonTypeId::U32),
                type_name: None,
                unit: "".into(),
                color: "#4f9cff".into(),
                enabled: true,
                status: ChannelBindStatus::Bound,
                note: None,
            },
            TelemetryChannel {
                id: "dup".into(),
                name: "kp_shadow".into(),
                qualified_name: "kp_shadow".into(),
                source_file: None,
                address: None,
                scalar_type: Some(ScalarType::F32),
                axon_type_id: Some(AxonTypeId::F32),
                type_name: None,
                unit: "".into(),
                color: "#4ec9b0".into(),
                enabled: true,
                status: ChannelBindStatus::Bound,
                note: None,
            },
            TelemetryChannel {
                id: "2".into(),
                name: "non_existent".into(),
                qualified_name: "non_existent".into(),
                source_file: None,
                address: Some(0x2000_0010),
                scalar_type: Some(ScalarType::F32),
                axon_type_id: Some(AxonTypeId::F32),
                type_name: None,
                unit: "".into(),
                color: "#f48771".into(),
                enabled: true,
                status: ChannelBindStatus::Bound,
                note: None,
            },
        ]);
        assert_eq!(table.channels.len(), 2);

        table.rebind_with_index(&idx);
        assert_eq!(table.channels[0].status, ChannelBindStatus::TypeChanged);
        assert_eq!(table.channels[0].scalar_type, Some(ScalarType::F32));
        assert_eq!(table.channels[1].status, ChannelBindStatus::Missing);
        assert!(table.channels[1].address.is_none());
    }
}
