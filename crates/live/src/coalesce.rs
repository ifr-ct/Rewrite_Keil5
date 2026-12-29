use mcu_engine::{MemoryRegionKind, VariableRef};

#[derive(Debug, Clone)]
pub struct ReadSpan {
    pub start: u64,
    pub len: usize,
    pub region_kind: MemoryRegionKind,
    pub region_name: Option<String>,
    pub members: Vec<SpanMember>,
}

#[derive(Debug, Clone)]
pub struct SpanMember {
    pub variable: VariableRef,
    pub offset: usize,
    pub width: usize,
}

/// Groups contiguous/adjacent variables within the SAME allowed RAM region.
/// Never merges across region boundaries, Flash, peripherals, unknown zones, or large gaps.
pub fn coalesce_reads(
    vars: &[VariableRef],
    max_transfer_bytes: usize,
    max_gap_bytes: usize,
) -> Vec<ReadSpan> {
    let mut positioned: Vec<(u64, usize, VariableRef)> = vars
        .iter()
        .filter_map(|v| {
            let addr = v.address?;
            let width = v.width.or_else(|| v.scalar_type.map(|t| t.byte_size()))?;
            if matches!(
                v.region_kind,
                MemoryRegionKind::LiveSharedRam | MemoryRegionKind::GeneralRam
            ) {
                Some((addr, width, v.clone()))
            } else {
                None
            }
        })
        .collect();

    positioned.sort_by_key(|(addr, _, _)| *addr);

    let mut spans: Vec<ReadSpan> = Vec::new();
    for (addr, width, var) in positioned {
        let can_merge = if let Some(last) = spans.last() {
            let last_end = last.start + last.len as u64;
            let same_region = last.region_kind == var.region_kind && last.region_name == var.region_name;
            let gap = addr.saturating_sub(last_end);
            let new_end = (addr + width as u64).max(last_end);
            let new_len = (new_end - last.start) as usize;
            same_region && addr >= last.start && gap <= max_gap_bytes as u64 && new_len <= max_transfer_bytes
        } else {
            false
        };

        if can_merge {
            let last = spans.last_mut().unwrap();
            let offset = (addr - last.start) as usize;
            let new_len = (offset + width).max(last.len);
            last.len = new_len;
            last.members.push(SpanMember {
                variable: var,
                offset,
                width,
            });
        } else {
            spans.push(ReadSpan {
                start: addr,
                len: width,
                region_kind: var.region_kind,
                region_name: var.region_name.clone(),
                members: vec![SpanMember {
                    variable: var,
                    offset: 0,
                    width,
                }],
            });
        }
    }
    spans
}
