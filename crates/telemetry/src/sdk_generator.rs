use crate::protocol::DEFAULT_RAM_RANGES;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const VALID_PORTS: &[&str] = &["bare_metal", "freertos", "custom"];
pub const VALID_RING_SIZES: &[usize] = &[128, 256, 512, 1024, 2048];
const PRESERVE_EXISTING_FILES: &[&str] = &["axon_port_user.h"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RamRegionSpec {
    pub name: String,
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SdkOptions {
    #[serde(default = "default_port")]
    pub port: String,
    #[serde(default = "default_header")]
    pub header: String,
    #[serde(default = "default_max_channels")]
    pub max_channels: usize,
    #[serde(default = "default_frame_timeout_ms")]
    pub frame_timeout_ms: u32,
    #[serde(default = "default_rx_ring_size")]
    pub rx_ring_size: usize,
    #[serde(default = "default_ram_regions")]
    pub ram_regions: Vec<RamRegionSpec>,
    #[serde(default = "default_true")]
    pub include_justfloat: bool,
    #[serde(default)]
    pub enable_cmd_reset: bool,
    #[serde(default)]
    pub allow_zero_fingerprint: bool,
    #[serde(default)]
    pub strict_alignment: bool,
}

fn default_port() -> String {
    "bare_metal".to_string()
}
fn default_header() -> String {
    "AA55".to_string()
}
fn default_max_channels() -> usize {
    12
}
fn default_frame_timeout_ms() -> u32 {
    500
}
fn default_rx_ring_size() -> usize {
    256
}
fn default_true() -> bool {
    true
}
pub fn default_ram_regions() -> Vec<RamRegionSpec> {
    DEFAULT_RAM_RANGES
        .iter()
        .enumerate()
        .map(|(i, &(start, end))| RamRegionSpec {
            name: format!("RAM_{i}"),
            start: start as u32,
            end: end as u32,
        })
        .collect()
}

impl Default for SdkOptions {
    fn default() -> Self {
        Self {
            port: default_port(),
            header: default_header(),
            max_channels: default_max_channels(),
            frame_timeout_ms: default_frame_timeout_ms(),
            rx_ring_size: default_rx_ring_size(),
            ram_regions: default_ram_regions(),
            include_justfloat: true,
            enable_cmd_reset: false,
            allow_zero_fingerprint: false,
            strict_alignment: false,
        }
    }
}

fn sanitize_comment(text: &str, fallback: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_control() || c == '\t' || c == '\r' || c == '\n' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().replace("*/", "* /").replace("/*", "/ *");
    let truncated: String = cleaned.chars().take(40).collect();
    if truncated.is_empty() {
        fallback.to_string()
    } else {
        truncated
    }
}

fn format_size(byte_count: u64) -> String {
    if byte_count >= 1024 * 1024 && byte_count % (1024 * 1024) == 0 {
        format!("{} MB", byte_count / (1024 * 1024))
    } else if byte_count >= 1024 && byte_count % 1024 == 0 {
        format!("{} KB", byte_count / 1024)
    } else {
        format!("{byte_count} B")
    }
}

pub fn validate_sdk_options(opts: &SdkOptions) -> Result<SdkOptions, String> {
    if !VALID_PORTS.contains(&opts.port.as_str()) {
        return Err(
            "Unsupported target runtime port (choose bare_metal, freertos, or custom)."
                .to_string(),
        );
    }

    let raw_header: String = opts.header.chars().filter(|c| !c.is_whitespace()).collect();
    if raw_header.len() != 4 || !raw_header.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Frame header must be exactly 2 bytes (4 hex digits, e.g. AA55).".to_string());
    }
    let header = raw_header.to_ascii_uppercase();

    if !(1..=255).contains(&opts.max_channels) {
        return Err("Maximum channels must be an integer between 1 and 255.".to_string());
    }
    if !(50..=10_000).contains(&opts.frame_timeout_ms) {
        return Err("Frame timeout must be an integer between 50 and 10000 ms.".to_string());
    }
    if !VALID_RING_SIZES.contains(&opts.rx_ring_size) {
        return Err("RX ring buffer size must be one of 128, 256, 512, 1024, or 2048.".to_string());
    }
    let min_frame_need = (10 + 5 * opts.max_channels).max(15);
    if opts.rx_ring_size < min_frame_need {
        return Err(format!(
            "RX ring buffer ({} B) must be >= {min_frame_need} B for {} channels.",
            opts.rx_ring_size, opts.max_channels
        ));
    }

    if opts.ram_regions.is_empty() {
        return Err("Provide at least one valid half-open RAM region [start, end).".to_string());
    }

    let mut ram_regions = Vec::with_capacity(opts.ram_regions.len());
    for (idx, r) in opts.ram_regions.iter().enumerate() {
        if r.start >= r.end {
            return Err(format!(
                "Invalid RAM region at row {}: require start (0x{:08X}) < end (0x{:08X}).",
                idx + 1,
                r.start,
                r.end
            ));
        }
        ram_regions.push(RamRegionSpec {
            name: sanitize_comment(&r.name, &format!("RAM_{idx}")),
            start: r.start,
            end: r.end,
        });
    }

    Ok(SdkOptions {
        port: opts.port.clone(),
        header,
        max_channels: opts.max_channels,
        frame_timeout_ms: opts.frame_timeout_ms,
        rx_ring_size: opts.rx_ring_size,
        ram_regions,
        include_justfloat: opts.include_justfloat,
        enable_cmd_reset: opts.enable_cmd_reset,
        allow_zero_fingerprint: opts.allow_zero_fingerprint,
        strict_alignment: opts.strict_alignment,
    })
}

fn port_label(port: &str) -> &'static str {
    match port {
        "freertos" => "FreeRTOS (taskENTER_CRITICAL)",
        "custom" => "自定义 RTOS 临界区宏",
        _ => "裸机 (Bare-metal · PRIMASK)",
    }
}

fn render_config_h(cfg: &SdkOptions) -> String {
    let h0 = u8::from_str_radix(&cfg.header[..2], 16).unwrap_or(0xAA);
    let h1 = u8::from_str_radix(&cfg.header[2..], 16).unwrap_or(0x55);
    let regions_macro = cfg
        .ram_regions
        .iter()
        .map(|r| {
            let last = r.end - 1;
            let span = format_size((r.end - r.start) as u64);
            format!(
                "    {{ 0x{:08X}UL, 0x{:08X}UL }}, /* {}: [0x{:08X}, 0x{:08X}) ({}) */",
                r.start, last, r.name, r.start, r.end, span
            )
        })
        .collect::<Vec<_>>()
        .join(" \\\n");

    let port_bare = i32::from(cfg.port == "bare_metal");
    let port_freertos = i32::from(cfg.port == "freertos");
    let port_custom = i32::from(cfg.port == "custom");

    format!(
        r#"#ifndef AXON_CONFIG_H
#define AXON_CONFIG_H

#include <stdint.h>

/* Protocol parameters (generated by Rust MCU Studio / Axon SDK Generator) */
#define AXON_FRAME_HEADER_0         0x{h0:02X}U
#define AXON_FRAME_HEADER_1         0x{h1:02X}U
#define AXON_MAX_CHANNELS           {max_ch}U
#define AXON_FRAME_TIMEOUT_MS       {timeout_ms}U
#define AXON_RX_RING_SIZE           {ring_size}U

/* Optional behavior flags */
#define AXON_INCLUDE_JUSTFLOAT      {inc_jf}
#define AXON_ENABLE_CMD_RESET       {cmd_rst}
#define AXON_ALLOW_ZERO_FINGERPRINT {zero_fp}
#define AXON_STRICT_ALIGNMENT       {strict_al}

/* Target concurrency adaptation (exactly one selected) */
#define AXON_PORT_BARE_METAL        {port_bare}
#define AXON_PORT_FREERTOS          {port_freertos}
#define AXON_PORT_CUSTOM            {port_custom}

#if AXON_PORT_FREERTOS
#include "FreeRTOS.h"
#include "task.h"
#define AXON_LOCK_DECLARE() (void)0
#define AXON_LOCK_ENTER()   taskENTER_CRITICAL()
#define AXON_LOCK_EXIT()    taskEXIT_CRITICAL()
#elif AXON_PORT_BARE_METAL
#if defined(__CC_ARM)
static __inline uint32_t axon_read_primask_(void) {{
    register uint32_t reg_primask __asm("primask");
    return reg_primask;
}}
static __inline void axon_write_primask_(uint32_t pri_mask) {{
    register uint32_t reg_primask __asm("primask");
    reg_primask = pri_mask;
}}
#define AXON_LOCK_DECLARE() uint32_t axon_primask_ = 0U
#define AXON_LOCK_ENTER()   do {{ axon_primask_ = axon_read_primask_(); __disable_irq(); __schedule_barrier(); }} while (0)
#define AXON_LOCK_EXIT()    do {{ __schedule_barrier(); axon_write_primask_(axon_primask_); }} while (0)
#elif defined(__ICCARM__)
#include <intrinsics.h>
#define AXON_LOCK_DECLARE() __istate_t axon_primask_ = 0U
#define AXON_LOCK_ENTER()   do {{ axon_primask_ = __get_interrupt_state(); __disable_interrupt(); }} while (0)
#define AXON_LOCK_EXIT()    do {{ __set_interrupt_state(axon_primask_); }} while (0)
#elif (defined(__ARMCC_VERSION) || defined(__GNUC__)) && (defined(__arm__) || defined(__ARM_ARCH))
static __inline uint32_t axon_read_primask_(void) {{
    uint32_t val;
    __asm__ __volatile__("mrs %0, primask" : "=r"(val));
    return val;
}}
#define AXON_LOCK_DECLARE() uint32_t axon_primask_ = 0U
#define AXON_LOCK_ENTER()   do {{ axon_primask_ = axon_read_primask_(); __asm__ __volatile__("cpsid i" ::: "memory"); }} while (0)
#define AXON_LOCK_EXIT()    do {{ __asm__ __volatile__("msr primask, %0" :: "r"(axon_primask_) : "memory"); }} while (0)
#else
/* Host simulation fallback when compiling unit tests outside ARM Cortex-M. */
#define AXON_LOCK_DECLARE() uint32_t axon_primask_ = 0U
#define AXON_LOCK_ENTER()   do {{ (void)axon_primask_; }} while (0)
#define AXON_LOCK_EXIT()    do {{ (void)axon_primask_; }} while (0)
#endif
#elif AXON_PORT_CUSTOM
/* User-owned RTOS lock macros live in axon_port_user.h (preserved on re-export) or compiler -D flags. */
#ifndef AXON_SKIP_PORT_USER_HEADER
#include "axon_port_user.h"
#endif
#if !defined(AXON_LOCK_ENTER) || !defined(AXON_LOCK_EXIT)
#if defined(AXON_ALLOW_UNSAFE_NO_LOCK) && (AXON_ALLOW_UNSAFE_NO_LOCK)
#ifndef AXON_LOCK_DECLARE
#define AXON_LOCK_DECLARE() uint32_t axon_lock_dummy_ = 0U
#endif
#ifndef AXON_LOCK_ENTER
#define AXON_LOCK_ENTER()   do {{ (void)axon_lock_dummy_; }} while (0)
#endif
#ifndef AXON_LOCK_EXIT
#define AXON_LOCK_EXIT()    do {{ (void)axon_lock_dummy_; }} while (0)
#endif
#else
#error "AXON_PORT_CUSTOM requires AXON_LOCK_DECLARE/AXON_LOCK_ENTER/AXON_LOCK_EXIT in axon_port_user.h (or -D flags). Define AXON_ALLOW_UNSAFE_NO_LOCK=1 only for single-threaded host tests."
#endif
#endif
#ifndef AXON_LOCK_DECLARE
#define AXON_LOCK_DECLARE() (void)0
#endif
#endif

#if defined(__CC_ARM)
#define AXON_COMPILER_BARRIER() __schedule_barrier()
#elif defined(__ICCARM__)
#define AXON_COMPILER_BARRIER() __DMB()
#elif defined(__GNUC__) || defined(__ARMCC_VERSION)
#define AXON_COMPILER_BARRIER() __asm__ __volatile__("" ::: "memory")
#else
#define AXON_COMPILER_BARRIER() do {{ }} while (0)
#endif

#ifndef AXON_ADDR_TO_PTR
#define AXON_ADDR_TO_PTR(addr32) ((const void *)(uintptr_t)(addr32))
#endif

typedef struct {{
    uint32_t start;
    uint32_t last; /* Inclusive upper bound (end - 1) to avoid uint32 overflow. */
}} axon_ram_region_t;

/* Auto-detected / user-verified MCU RAM whitelist (must match linker script / .map). */
#define AXON_RAM_REGION_LIST \
{regions_macro}

#endif /* AXON_CONFIG_H */
"#,
        max_ch = cfg.max_channels,
        timeout_ms = cfg.frame_timeout_ms,
        ring_size = cfg.rx_ring_size,
        inc_jf = i32::from(cfg.include_justfloat),
        cmd_rst = i32::from(cfg.enable_cmd_reset),
        zero_fp = i32::from(cfg.allow_zero_fingerprint),
        strict_al = i32::from(cfg.strict_alignment),
    )
}

fn render_telemetry_h(cfg: &SdkOptions) -> String {
    let justfloat_decl = if cfg.include_justfloat {
        "\n/* Optional VOFA+ JustFloat packer: writes count*4 bytes + 00 00 80 7F tail. */\nsize_t axon_pack_justfloat(const float *values, size_t count, uint8_t *out_buf, size_t out_cap);\n"
    } else {
        ""
    };
    format!(
        r#"#ifndef AXON_TELEMETRY_H
#define AXON_TELEMETRY_H

#include <stddef.h>
#include <stdint.h>

#include "axon_config.h"

#ifdef __cplusplus
extern "C" {{
#endif

#define AXON_CMD_RESET_DEFAULT 0x00U
#define AXON_CMD_SET_SLOTS     0x01U
#define AXON_MAX_FRAME_LEN     (10U + 5U * AXON_MAX_CHANNELS)
#define AXON_RX_GAP_SLOTS      16U

/* Defined in axon_build_stamp.c; mark only that file Always Build in Keil. */
extern const char g_telemetry_build_stamp[];

typedef enum {{
    AXON_TYPE_F32 = 0,
    AXON_TYPE_I32 = 1,
    AXON_TYPE_U32 = 2,
    AXON_TYPE_I16 = 3,
    AXON_TYPE_U16 = 4,
    AXON_TYPE_I8 = 5,
    AXON_TYPE_U8_BOOL = 6
}} axon_type_t;

typedef enum {{
    AXON_ERR_NONE = 0,
    AXON_ERR_HEADER = 1,
    AXON_ERR_CMD = 2,
    AXON_ERR_LEN = 3,
    AXON_ERR_CRC = 4,
    AXON_ERR_FINGERPRINT = 5,
    AXON_ERR_TYPE = 6,
    AXON_ERR_RAM = 7,
    AXON_ERR_ALIGN = 8
}} axon_err_t;

typedef struct {{
    uint32_t address;
    uint8_t type_id;
    uint8_t size;
}} axon_slot_t;

typedef struct {{
    uint32_t rx_bytes;
    uint32_t rx_overflow_bytes;
    uint32_t discarded_bytes;
    uint32_t frames_ok;
    uint32_t err_crc;
    uint32_t err_len;
    uint32_t err_cmd;
    uint32_t err_fingerprint;
    uint32_t err_type;
    uint32_t err_ram;
    uint32_t err_align;
    uint32_t max_gap_ms;
    uint16_t last_chunk_len;
    uint32_t fw_fingerprint;
    uint8_t active_channels;
    uint8_t dynamic_active;
    uint8_t last_error;
}} axon_stats_t;

typedef struct {{
    uint8_t rx_ring[AXON_RX_RING_SIZE];
    volatile uint16_t rx_head;
    volatile uint16_t rx_tail;
    uint16_t rx_gap_pos[AXON_RX_GAP_SLOTS];
    volatile uint8_t rx_gap_head;
    volatile uint8_t rx_gap_tail;
    volatile uint32_t rx_first_push_ms;
    volatile uint32_t rx_last_push_ms;
    volatile uint8_t rx_has_push_time;
    uint8_t frame_buf[AXON_MAX_FRAME_LEN];
    uint16_t frame_len;
    uint32_t frame_timeout_ms;
    uint32_t last_rx_ms;
    uint8_t has_rx_time;
    axon_slot_t active_slots[AXON_MAX_CHANNELS];
    uint8_t active_count;
    uint8_t dynamic_active;
    axon_stats_t stats;
}} axon_ctx_t;

void axon_init(axon_ctx_t *ctx, uint32_t frame_timeout_ms);
size_t axon_rx_push(axon_ctx_t *ctx, const uint8_t *data, size_t len);
size_t axon_rx_push_at(axon_ctx_t *ctx, const uint8_t *data, size_t len, uint32_t rx_ms);
uint16_t axon_poll(axon_ctx_t *ctx, uint32_t now_ms);
axon_err_t axon_apply_frame(axon_ctx_t *ctx, const uint8_t *frame, size_t len);
size_t axon_sample_floats(const axon_ctx_t *ctx, float *out_values, size_t max_count);
size_t axon_snapshot_slots(const axon_ctx_t *ctx, axon_slot_t *out_slots, size_t max_count);
uint16_t axon_crc16_modbus(const uint8_t *data, size_t len);
uint32_t axon_crc32_str(const char *str);
{justfloat_decl}
#ifdef __cplusplus
}}
#endif

#endif /* AXON_TELEMETRY_H */
"#
    )
}

fn render_telemetry_c(cfg: &SdkOptions) -> String {
    let cmd_reset_len_case = if cfg.enable_cmd_reset {
        "    case AXON_CMD_RESET_DEFAULT:\n        return 9U;\n"
    } else {
        ""
    };
    let cmd_reset_apply_branch = if cfg.enable_cmd_reset {
        r#"    if (cmd == AXON_CMD_RESET_DEFAULT) {
        if (len != 9U) {
            ctx->stats.err_len += 1U;
            ctx->stats.last_error = (uint8_t)AXON_ERR_LEN;
            return AXON_ERR_LEN;
        }
        if (axon_read_le16(&frame[7U]) != axon_crc16_modbus(frame, 7U)) {
            ctx->stats.err_crc += 1U;
            ctx->stats.last_error = (uint8_t)AXON_ERR_CRC;
            return AXON_ERR_CRC;
        }
        fp = axon_read_le32(&frame[3U]);
        if (!axon_fingerprint_ok(ctx, fp)) {
            ctx->stats.err_fingerprint += 1U;
            ctx->stats.last_error = (uint8_t)AXON_ERR_FINGERPRINT;
            return AXON_ERR_FINGERPRINT;
        }
        AXON_LOCK_ENTER();
        ctx->active_count = 0U;
        ctx->dynamic_active = 0U;
        AXON_LOCK_EXIT();
        ctx->stats.frames_ok += 1U;
        ctx->stats.active_channels = 0U;
        ctx->stats.dynamic_active = 0U;
        ctx->stats.last_error = (uint8_t)AXON_ERR_NONE;
        return AXON_ERR_NONE;
    }
"#
    } else {
        ""
    };
    let strict_align_check = if cfg.strict_alignment {
        r#"        if ((addr % (uint32_t)width) != 0U) {
            ctx->stats.err_align += 1U;
            ctx->stats.last_error = (uint8_t)AXON_ERR_ALIGN;
            return AXON_ERR_ALIGN;
        }
"#
    } else {
        ""
    };
    let justfloat_impl = if cfg.include_justfloat {
        r#"
size_t axon_pack_justfloat(const float *values, size_t count, uint8_t *out_buf, size_t out_cap)
{
    static const uint8_t tail[4] = { 0x00U, 0x00U, 0x80U, 0x7FU };
    size_t i;
    if (values == NULL || out_buf == NULL || count == 0U) {
        return 0U;
    }
    if (count > (SIZE_MAX - 4U) / 4U || out_cap < (count * 4U + 4U)) {
        return 0U;
    }
    for (i = 0U; i < count; ++i) {
        memcpy(out_buf + i * 4U, &values[i], 4U);
    }
    memcpy(out_buf + count * 4U, tail, 4U);
    return count * 4U + 4U;
}
"#
    } else {
        ""
    };

    format!(
        r#"#include "axon_telemetry.h"

#include <stdbool.h>
#include <string.h>

typedef char axon_check_ring_pow2_[((AXON_RX_RING_SIZE & (AXON_RX_RING_SIZE - 1U)) == 0U) ? 1 : -1];
typedef char axon_check_ring_fit_[(AXON_RX_RING_SIZE >= AXON_MAX_FRAME_LEN) ? 1 : -1];
typedef char axon_check_max_ch_[(AXON_MAX_CHANNELS >= 1U && AXON_MAX_CHANNELS <= 255U) ? 1 : -1];
typedef char axon_check_float_size_[(sizeof(float) == 4U) ? 1 : -1];

static bool axon_channel_count_valid(uint8_t count)
{{
    if (count == 0U) {{
        return false;
    }}
#if AXON_MAX_CHANNELS < 255U
    if (count > AXON_MAX_CHANNELS) {{
        return false;
    }}
#endif
    return true;
}}

#define AXON_INVALID_LEN 0xFFFFU

static const axon_ram_region_t k_ram_regions[] = {{
AXON_RAM_REGION_LIST
}};

static uint16_t axon_read_le16(const uint8_t *p)
{{
    return (uint16_t)((uint16_t)p[0] | ((uint16_t)p[1] << 8U));
}}

static uint32_t axon_read_le32(const uint8_t *p)
{{
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8U) |
           ((uint32_t)p[2] << 16U) | ((uint32_t)p[3] << 24U);
}}

static uint8_t axon_type_width(uint8_t type_id)
{{
    switch (type_id) {{
    case AXON_TYPE_F32:
    case AXON_TYPE_I32:
    case AXON_TYPE_U32:
        return 4U;
    case AXON_TYPE_I16:
    case AXON_TYPE_U16:
        return 2U;
    case AXON_TYPE_I8:
    case AXON_TYPE_U8_BOOL:
        return 1U;
    default:
        return 0U;
    }}
}}

static bool axon_in_ram(uint32_t addr, uint8_t width)
{{
    size_t i;
    uint32_t last_byte;
    size_t count = sizeof(k_ram_regions) / sizeof(k_ram_regions[0]);
    if (width == 0U || addr > (0xFFFFFFFFUL - (uint32_t)(width - 1U))) {{
        return false;
    }}
    last_byte = (uint32_t)(addr + (uint32_t)(width - 1U));
    for (i = 0U; i < count; ++i) {{
        if (addr >= k_ram_regions[i].start && last_byte <= k_ram_regions[i].last) {{
            return true;
        }}
    }}
    return false;
}}

static bool axon_fingerprint_ok(const axon_ctx_t *ctx, uint32_t fp)
{{
#if AXON_ALLOW_ZERO_FINGERPRINT
    if (fp == 0U) {{
        return true;
    }}
#endif
    return fp == ctx->stats.fw_fingerprint;
}}

static void axon_remove_bytes(axon_ctx_t *ctx, uint16_t count)
{{
    if (count >= ctx->frame_len) {{
        ctx->frame_len = 0U;
        return;
    }}
    memmove(ctx->frame_buf, ctx->frame_buf + count, (size_t)(ctx->frame_len - count));
    ctx->frame_len = (uint16_t)(ctx->frame_len - count);
}}

static void axon_discard_bytes(axon_ctx_t *ctx, uint16_t count)
{{
    uint16_t actual = (count > ctx->frame_len) ? ctx->frame_len : count;
    ctx->stats.discarded_bytes += actual;
    axon_remove_bytes(ctx, actual);
}}

static uint16_t axon_expected_len(const uint8_t *buf, uint16_t avail)
{{
    if (avail < 3U) {{
        return 0U;
    }}
    switch (buf[2]) {{
{cmd_reset_len_case}    case AXON_CMD_SET_SLOTS:
        if (avail < 8U) {{
            return 0U;
        }}
        if (!axon_channel_count_valid(buf[7])) {{
            return AXON_INVALID_LEN;
        }}
        return (uint16_t)(10U + 5U * (uint16_t)buf[7]);
    default:
        return AXON_INVALID_LEN;
    }}
}}

static uint16_t axon_drain_frames(axon_ctx_t *ctx)
{{
    uint16_t decoded = 0U;
    for (;;) {{
        uint16_t total;
        axon_err_t err;

        while (ctx->frame_len >= 2U &&
               !(ctx->frame_buf[0] == AXON_FRAME_HEADER_0 &&
                 ctx->frame_buf[1] == AXON_FRAME_HEADER_1)) {{
            axon_discard_bytes(ctx, 1U);
        }}

        if (ctx->frame_len == 1U && ctx->frame_buf[0] != AXON_FRAME_HEADER_0) {{
            axon_discard_bytes(ctx, 1U);
        }}
        if (ctx->frame_len < 2U) {{
            break;
        }}

        total = axon_expected_len(ctx->frame_buf, ctx->frame_len);
        if (total == 0U) {{
            break;
        }}
        if (total == AXON_INVALID_LEN || total > sizeof(ctx->frame_buf)) {{
            if (ctx->frame_len >= 3U &&
                ctx->frame_buf[2] != AXON_CMD_SET_SLOTS
#if AXON_ENABLE_CMD_RESET
                && ctx->frame_buf[2] != AXON_CMD_RESET_DEFAULT
#endif
                ) {{
                ctx->stats.err_cmd += 1U;
                ctx->stats.last_error = (uint8_t)AXON_ERR_CMD;
            }} else {{
                ctx->stats.err_len += 1U;
                ctx->stats.last_error = (uint8_t)AXON_ERR_LEN;
            }}
            axon_discard_bytes(ctx, 1U);
            continue;
        }}
        if (ctx->frame_len < total) {{
            break;
        }}

        err = axon_apply_frame(ctx, ctx->frame_buf, total);
        if (err == AXON_ERR_NONE) {{
            decoded += 1U;
            axon_remove_bytes(ctx, total);
        }} else if (err == AXON_ERR_CRC || err == AXON_ERR_LEN ||
                   err == AXON_ERR_CMD || err == AXON_ERR_HEADER) {{
            axon_discard_bytes(ctx, 1U);
        }} else {{
            axon_discard_bytes(ctx, total);
        }}
    }}
    return decoded;
}}

uint16_t axon_crc16_modbus(const uint8_t *data, size_t len)
{{
    uint16_t crc = 0xFFFFU;
    size_t i;
    uint8_t bit;
    if (data == NULL) {{
        return crc;
    }}
    for (i = 0U; i < len; ++i) {{
        crc ^= data[i];
        for (bit = 0U; bit < 8U; ++bit) {{
            crc = (uint16_t)((crc & 1U) ? ((crc >> 1U) ^ 0xA001U) : (crc >> 1U));
        }}
    }}
    return crc;
}}

uint32_t axon_crc32_str(const char *str)
{{
    uint32_t crc = 0xFFFFFFFFUL;
    uint8_t bit;
    if (str == NULL) {{
        return 0U;
    }}
    while (*str != '\0') {{
        crc ^= (uint8_t)(*str++);
        for (bit = 0U; bit < 8U; ++bit) {{
            crc = (crc & 1U) ? ((crc >> 1U) ^ 0xEDB88320UL) : (crc >> 1U);
        }}
    }}
    return crc ^ 0xFFFFFFFFUL;
}}

void axon_init(axon_ctx_t *ctx, uint32_t frame_timeout_ms)
{{
    if (ctx == NULL) {{
        return;
    }}
    memset(ctx, 0, sizeof(*ctx));
    ctx->frame_timeout_ms = (frame_timeout_ms > 0U) ? frame_timeout_ms : AXON_FRAME_TIMEOUT_MS;
    ctx->stats.fw_fingerprint = axon_crc32_str(g_telemetry_build_stamp);
}}

static uint16_t axon_timeout_resync(axon_ctx_t *ctx, uint16_t stale_bytes)
{{
    uint16_t decoded = 0U;
    while (stale_bytes > 0U && ctx->frame_len > 0U) {{
        uint16_t before = ctx->frame_len;
        uint16_t consumed;
        axon_discard_bytes(ctx, 1U);
        decoded += axon_drain_frames(ctx);
        consumed = (uint16_t)(before - ctx->frame_len);
        if (consumed >= stale_bytes) {{
            stale_bytes = 0U;
        }} else {{
            stale_bytes = (uint16_t)(stale_bytes - consumed);
        }}
    }}
    return decoded;
}}

static bool axon_elapsed_gt(uint32_t later_ms, uint32_t earlier_ms, uint32_t limit_ms, uint32_t *out_gap)
{{
    uint32_t diff = (uint32_t)(later_ms - earlier_ms);
    if (diff >= 0x80000000UL) {{
        if (out_gap != NULL) {{
            *out_gap = 0U;
        }}
        return false;
    }}
    if (out_gap != NULL) {{
        *out_gap = diff;
    }}
    return diff > limit_ms;
}}

static size_t axon_rx_push_impl(axon_ctx_t *ctx, const uint8_t *data, size_t len, uint32_t rx_ms, uint8_t has_time)
{{
    uint16_t head;
    uint16_t tail;
    uint16_t used;
    uint16_t avail;
    size_t take;
    size_t i;
    const uint16_t mask = (uint16_t)(AXON_RX_RING_SIZE - 1U);

    if (ctx == NULL || data == NULL || len == 0U) {{
        return 0U;
    }}
    ctx->stats.last_chunk_len = (uint16_t)((len > 0xFFFFU) ? 0xFFFFU : len);

    head = ctx->rx_head;
    tail = ctx->rx_tail;
    used = (uint16_t)(head - tail);
    avail = (uint16_t)(AXON_RX_RING_SIZE - used);

    take = (len < (size_t)avail) ? len : (size_t)avail;
    if (take > 0U && has_time != 0U && used > 0U && ctx->rx_has_push_time != 0U &&
        axon_elapsed_gt(rx_ms, ctx->rx_last_push_ms, ctx->frame_timeout_ms, NULL)) {{
        uint8_t gap_used = (uint8_t)(ctx->rx_gap_head - ctx->rx_gap_tail);
        if (gap_used >= AXON_RX_GAP_SLOTS) {{
            ctx->stats.rx_overflow_bytes += (uint32_t)len;
            return 0U;
        }}
        ctx->rx_gap_pos[ctx->rx_gap_head & (AXON_RX_GAP_SLOTS - 1U)] = head;
        AXON_COMPILER_BARRIER();
        ctx->rx_gap_head = (uint8_t)(ctx->rx_gap_head + 1U);
    }}

    for (i = 0U; i < take; ++i) {{
        ctx->rx_ring[(uint16_t)(head + i) & mask] = data[i];
    }}
    ctx->stats.rx_bytes += (uint32_t)take;
    if (len > take) {{
        ctx->stats.rx_overflow_bytes += (uint32_t)(len - take);
    }}
    if (take > 0U) {{
        if (has_time != 0U) {{
            if (used == 0U || ctx->rx_has_push_time == 0U) {{
                ctx->rx_first_push_ms = rx_ms;
            }}
            ctx->rx_last_push_ms = rx_ms;
            ctx->rx_has_push_time = 1U;
        }} else {{
            ctx->rx_has_push_time = 0U;
        }}
    }}

    AXON_COMPILER_BARRIER();
    ctx->rx_head = (uint16_t)(head + (uint16_t)take);
    return take;
}}

size_t axon_rx_push(axon_ctx_t *ctx, const uint8_t *data, size_t len)
{{
    return axon_rx_push_impl(ctx, data, len, 0U, 0U);
}}

size_t axon_rx_push_at(axon_ctx_t *ctx, const uint8_t *data, size_t len, uint32_t rx_ms)
{{
    return axon_rx_push_impl(ctx, data, len, rx_ms, 1U);
}}

uint16_t axon_poll(axon_ctx_t *ctx, uint32_t now_ms)
{{
    uint16_t head;
    uint16_t tail;
    uint16_t pending;
    uint8_t gap_head;
    uint8_t gap_tail;
    uint16_t decoded = 0U;
    uint8_t has_push_time = 0U;
    uint32_t first_push_ms = now_ms;
    uint32_t last_push_ms = now_ms;
    const uint16_t mask = (uint16_t)(AXON_RX_RING_SIZE - 1U);
    const uint8_t gap_mask = (uint8_t)(AXON_RX_GAP_SLOTS - 1U);

    if (ctx == NULL) {{
        return 0U;
    }}

    head = ctx->rx_head;
    tail = ctx->rx_tail;
    AXON_COMPILER_BARRIER();
    gap_head = ctx->rx_gap_head;
    gap_tail = ctx->rx_gap_tail;
    AXON_COMPILER_BARRIER();
    pending = (uint16_t)(head - tail);
    if (pending > 0U) {{
        has_push_time = ctx->rx_has_push_time;
        if (has_push_time != 0U) {{
            first_push_ms = ctx->rx_first_push_ms;
            last_push_ms = ctx->rx_last_push_ms;
        }}
    }}

    if (ctx->frame_len > 0U && ctx->has_rx_time != 0U) {{
        uint32_t gap_ms = 0U;
        uint32_t ref_ms = (pending > 0U && has_push_time != 0U) ? first_push_ms : now_ms;
        bool timed_out = axon_elapsed_gt(ref_ms, ctx->last_rx_ms, ctx->frame_timeout_ms, &gap_ms);
        if (pending > 0U && gap_ms > ctx->stats.max_gap_ms) {{
            ctx->stats.max_gap_ms = gap_ms;
        }}
        if (timed_out) {{
            decoded += axon_timeout_resync(ctx, ctx->frame_len);
            if (ctx->frame_len == 0U) {{
                ctx->has_rx_time = 0U;
            }}
        }}
    }}

    if (pending == 0U) {{
        if (ctx->frame_len == 0U) {{
            ctx->has_rx_time = 0U;
        }}
        return decoded;
    }}

    while (pending > 0U) {{
        uint16_t limit = pending;
        uint16_t room;
        uint16_t take;
        uint16_t i;

        if (gap_tail != gap_head) {{
            uint16_t gap_pos = ctx->rx_gap_pos[gap_tail & gap_mask];
            uint16_t dist = (uint16_t)(gap_pos - tail);
            if (dist == 0U) {{
                gap_tail = (uint8_t)(gap_tail + 1U);
                AXON_COMPILER_BARRIER();
                ctx->rx_gap_tail = gap_tail;
                if (ctx->frame_len > 0U) {{
                    decoded += axon_timeout_resync(ctx, ctx->frame_len);
                }}
                continue;
            }}
            if (dist < limit) {{
                limit = dist;
            }}
        }}

        room = (uint16_t)(sizeof(ctx->frame_buf) - ctx->frame_len);
        if (room == 0U) {{
            decoded += axon_drain_frames(ctx);
            if (ctx->frame_len == sizeof(ctx->frame_buf)) {{
                axon_discard_bytes(ctx, 1U);
            }}
            continue;
        }}

        take = (limit < room) ? limit : room;
        for (i = 0U; i < take; ++i) {{
            ctx->frame_buf[ctx->frame_len + i] = ctx->rx_ring[(uint16_t)(tail + i) & mask];
        }}
        ctx->frame_len = (uint16_t)(ctx->frame_len + take);
        tail = (uint16_t)(tail + take);
        pending = (uint16_t)(pending - take);

        AXON_COMPILER_BARRIER();
        ctx->rx_tail = tail;

        decoded += axon_drain_frames(ctx);
    }}

    if (ctx->frame_len > 0U) {{
        ctx->last_rx_ms = (has_push_time != 0U) ? last_push_ms : now_ms;
        ctx->has_rx_time = 1U;
        if (has_push_time != 0U &&
            axon_elapsed_gt(now_ms, ctx->last_rx_ms, ctx->frame_timeout_ms, NULL)) {{
            decoded += axon_timeout_resync(ctx, ctx->frame_len);
        }}
    }}
    if (ctx->frame_len == 0U) {{
        ctx->has_rx_time = 0U;
    }}

    return decoded;
}}

axon_err_t axon_apply_frame(axon_ctx_t *ctx, const uint8_t *frame, size_t len)
{{
    uint8_t cmd;
    uint8_t count;
    uint32_t fp;
    uint16_t i;
    axon_slot_t staging[AXON_MAX_CHANNELS];
    AXON_LOCK_DECLARE();

    if (ctx == NULL || frame == NULL || len < 3U) {{
        if (ctx != NULL) {{
            ctx->stats.err_len += 1U;
            ctx->stats.last_error = (uint8_t)AXON_ERR_LEN;
        }}
        return AXON_ERR_LEN;
    }}

    if (frame[0] != AXON_FRAME_HEADER_0 || frame[1] != AXON_FRAME_HEADER_1) {{
        ctx->stats.last_error = (uint8_t)AXON_ERR_HEADER;
        return AXON_ERR_HEADER;
    }}

    cmd = frame[2];
{cmd_reset_apply_branch}
    if (cmd != AXON_CMD_SET_SLOTS) {{
        ctx->stats.err_cmd += 1U;
        ctx->stats.last_error = (uint8_t)AXON_ERR_CMD;
        return AXON_ERR_CMD;
    }}

    if (len < 8U) {{
        ctx->stats.err_len += 1U;
        ctx->stats.last_error = (uint8_t)AXON_ERR_LEN;
        return AXON_ERR_LEN;
    }}

    count = frame[7];
    if (!axon_channel_count_valid(count) || len != (size_t)(10U + 5U * (size_t)count)) {{
        ctx->stats.err_len += 1U;
        ctx->stats.last_error = (uint8_t)AXON_ERR_LEN;
        return AXON_ERR_LEN;
    }}

    if (axon_read_le16(&frame[len - 2U]) != axon_crc16_modbus(frame, len - 2U)) {{
        ctx->stats.err_crc += 1U;
        ctx->stats.last_error = (uint8_t)AXON_ERR_CRC;
        return AXON_ERR_CRC;
    }}

    fp = axon_read_le32(&frame[3U]);
    if (!axon_fingerprint_ok(ctx, fp)) {{
        ctx->stats.err_fingerprint += 1U;
        ctx->stats.last_error = (uint8_t)AXON_ERR_FINGERPRINT;
        return AXON_ERR_FINGERPRINT;
    }}

    for (i = 0U; i < (uint16_t)count; ++i) {{
        size_t pos = 8U + (size_t)i * 5U;
        uint32_t addr = axon_read_le32(&frame[pos]);
        uint8_t tid = frame[pos + 4U];
        uint8_t width = axon_type_width(tid);
        if (width == 0U) {{
            ctx->stats.err_type += 1U;
            ctx->stats.last_error = (uint8_t)AXON_ERR_TYPE;
            return AXON_ERR_TYPE;
        }}
        if (!axon_in_ram(addr, width)) {{
            ctx->stats.err_ram += 1U;
            ctx->stats.last_error = (uint8_t)AXON_ERR_RAM;
            return AXON_ERR_RAM;
        }}
{strict_align_check}        staging[i].address = addr;
        staging[i].type_id = tid;
        staging[i].size = width;
    }}

    AXON_LOCK_ENTER();
    for (i = 0U; i < (uint16_t)count; ++i) {{
        ctx->active_slots[i] = staging[i];
    }}
    ctx->active_count = count;
    ctx->dynamic_active = 1U;
    AXON_LOCK_EXIT();

    ctx->stats.frames_ok += 1U;
    ctx->stats.active_channels = count;
    ctx->stats.dynamic_active = 1U;
    ctx->stats.last_error = (uint8_t)AXON_ERR_NONE;
    return AXON_ERR_NONE;
}}

size_t axon_snapshot_slots(const axon_ctx_t *ctx, axon_slot_t *out_slots, size_t max_count)
{{
    uint8_t count;
    uint8_t active;
    uint16_t i;
    AXON_LOCK_DECLARE();

    if (ctx == NULL || out_slots == NULL || max_count == 0U) {{
        return 0U;
    }}

    AXON_LOCK_ENTER();
    active = ctx->dynamic_active;
    count = ctx->active_count;
    if (active != 0U) {{
        if ((size_t)count > max_count) {{
            count = (uint8_t)max_count;
        }}
        for (i = 0U; i < (uint16_t)count; ++i) {{
            out_slots[i] = ctx->active_slots[i];
        }}
    }} else {{
        count = 0U;
    }}
    AXON_LOCK_EXIT();

    return (size_t)count;
}}

size_t axon_sample_floats(const axon_ctx_t *ctx, float *out_values, size_t max_count)
{{
    axon_slot_t slots[AXON_MAX_CHANNELS];
    size_t count;
    size_t i;

    if (ctx == NULL || out_values == NULL || max_count == 0U) {{
        return 0U;
    }}

    count = axon_snapshot_slots(ctx, slots, (max_count < AXON_MAX_CHANNELS) ? max_count : AXON_MAX_CHANNELS);
    for (i = 0U; i < count; ++i) {{
        const void *ptr = AXON_ADDR_TO_PTR(slots[i].address);
        switch (slots[i].type_id) {{
        case AXON_TYPE_F32: {{
            float v = 0.0f;
            memcpy(&v, ptr, 4U);
            out_values[i] = v;
            break;
        }}
        case AXON_TYPE_I32: {{
            int32_t v = 0;
            memcpy(&v, ptr, 4U);
            out_values[i] = (float)v;
            break;
        }}
        case AXON_TYPE_U32: {{
            uint32_t v = 0U;
            memcpy(&v, ptr, 4U);
            out_values[i] = (float)v;
            break;
        }}
        case AXON_TYPE_I16: {{
            int16_t v = 0;
            memcpy(&v, ptr, 2U);
            out_values[i] = (float)v;
            break;
        }}
        case AXON_TYPE_U16: {{
            uint16_t v = 0U;
            memcpy(&v, ptr, 2U);
            out_values[i] = (float)v;
            break;
        }}
        case AXON_TYPE_I8: {{
            int8_t v = 0;
            memcpy(&v, ptr, 1U);
            out_values[i] = (float)v;
            break;
        }}
        case AXON_TYPE_U8_BOOL:
        default: {{
            uint8_t v = 0U;
            memcpy(&v, ptr, 1U);
            out_values[i] = (float)v;
            break;
        }}
        }}
    }}
    return count;
}}
{justfloat_impl}"#
    )
}

fn render_port_user_h() -> String {
    r#"#ifndef AXON_PORT_USER_H
#define AXON_PORT_USER_H

/*
 * User-owned RTOS critical section hooks for AXON_PORT_CUSTOM.
 * Re-exporting the SDK to the same directory will NOT overwrite this file once created.
 *
 * Uncomment ONE RTOS template below (or define your own lock macros):
 *
 * --- RT-Thread ---
 * #include <rthw.h>
 * #define AXON_LOCK_DECLARE() rt_base_t axon_irq_level_ = 0
 * #define AXON_LOCK_ENTER()   do { axon_irq_level_ = rt_hw_interrupt_disable(); } while (0)
 * #define AXON_LOCK_EXIT()    do { rt_hw_interrupt_enable(axon_irq_level_); } while (0)
 *
 * --- ThreadX ---
 * #include "tx_api.h"
 * #define AXON_LOCK_DECLARE() TX_INTERRUPT_SAVE_AREA
 * #define AXON_LOCK_ENTER()   TX_DISABLE
 * #define AXON_LOCK_EXIT()    TX_RESTORE
 *
 * --- CMSIS-RTOS2 ---
 * #include "cmsis_os2.h"
 * #define AXON_LOCK_DECLARE() int32_t axon_lock_state_ = 0
 * #define AXON_LOCK_ENTER()   do { axon_lock_state_ = osKernelLock(); } while (0)
 * #define AXON_LOCK_EXIT()    do { (void)osKernelRestoreLock(axon_lock_state_); } while (0)
 */

#endif /* AXON_PORT_USER_H */
"#
    .to_string()
}

fn render_build_stamp_c() -> String {
    r#"#include "axon_telemetry.h"

/*
 * CRITICAL: Rebuild this file on EVERY firmware link so g_telemetry_build_stamp
 * changes whenever variable addresses may shift. Reusing an old axon_build_stamp.o
 * in an incremental build lets stale frames pass fingerprint validation!
 *
 * - Keil MDK: Right-click axon_build_stamp.c -> Options for File -> check "Always Build".
 * - CMake (Ninja / Make / VS): Use add_custom_command(OUTPUT axon_stamp.force axon_build_stamp_gen.c ...)
 *   and pass axon_build_stamp_gen.c to target_sources() instead of static axon_build_stamp.c.
 * - Makefile / ARM-GCC: Make axon_build_stamp.o depend on a .PHONY FORCE target or pass -DAXON_BUILD_STAMP.
 * - IAR EWARM: Delete axon_build_stamp.o in Pre-build command line before each build.
 */
#ifdef AXON_BUILD_STAMP_HEADER
#include AXON_BUILD_STAMP_HEADER
#endif
#ifndef AXON_BUILD_STAMP
#define AXON_BUILD_STAMP __DATE__ " " __TIME__
#endif

#if defined(__ICCARM__)
__root const char g_telemetry_build_stamp[] = AXON_BUILD_STAMP;
#elif defined(__GNUC__) || defined(__ARMCC_VERSION) || defined(__CC_ARM)
__attribute__((used)) const char g_telemetry_build_stamp[] = AXON_BUILD_STAMP;
#else
const char g_telemetry_build_stamp[] = AXON_BUILD_STAMP;
#endif
"#
    .to_string()
}

fn render_example_freertos_c() -> String {
    r#"/*
 * Reference-only FreeRTOS minimal example (DO NOT compile directly into your target).
 * Copy the init/callback/task snippets into your application files.
 *
 * Assumes STM32 HAL UART with DMA + IDLE receive (huart1).
 */
#include "axon_telemetry.h"
#include "FreeRTOS.h"
#include "task.h"
#include "usart.h"

static axon_ctx_t g_axon;
static uint8_t g_axon_rx_dma[AXON_RX_RING_SIZE];
static uint8_t g_axon_tx_buf[AXON_MAX_CHANNELS * 4U + 4U];

/* 1. Call once before starting scheduler or inside telemetry task init. */
void axon_app_freertos_init(void)
{
    axon_init(&g_axon, 0U); /* 0 = use AXON_FRAME_TIMEOUT_MS */
    HAL_UARTEx_ReceiveToIdle_DMA(&huart1, g_axon_rx_dma, sizeof(g_axon_rx_dma));
    __HAL_DMA_DISABLE_IT(huart1.hdmarx, DMA_IT_HT);
}

/* 2. UART DMA + IDLE callback (ISR context): lock-free SPSC push only. */
void HAL_UARTEx_RxEventCallback(UART_HandleTypeDef *huart, uint16_t Size)
{
    if (huart == &huart1 && Size > 0U) {
        axon_rx_push_at(&g_axon, g_axon_rx_dma, Size, xTaskGetTickCountFromISR());
        HAL_UARTEx_ReceiveToIdle_DMA(&huart1, g_axon_rx_dma, sizeof(g_axon_rx_dma));
        __HAL_DMA_DISABLE_IT(huart1.hdmarx, DMA_IT_HT);
    }
}

/* 3. Dedicated telemetry task (100 Hz default, task context). */
void AxonTelemetryTask(void *argument)
{
    (void)argument;
    float vals[AXON_MAX_CHANNELS];
    TickType_t last_wake = xTaskGetTickCount();
    const TickType_t period = pdMS_TO_TICKS(10U); /* 10 ms = 100 Hz */

    axon_app_freertos_init();

    for (;;) {
        axon_poll(&g_axon, xTaskGetTickCount());
        size_t n = axon_sample_floats(&g_axon, vals, AXON_MAX_CHANNELS);
        if (n > 0U) {
#if AXON_INCLUDE_JUSTFLOAT
            size_t len = axon_pack_justfloat(vals, n, g_axon_tx_buf, sizeof(g_axon_tx_buf));
            if (len > 0U) {
                HAL_UART_Transmit_DMA(&huart1, g_axon_tx_buf, (uint16_t)len);
            }
#endif
        }
        vTaskDelayUntil(&last_wake, period);
    }
}
"#
    .to_string()
}

fn render_example_baremetal_c() -> String {
    r#"/*
 * Reference-only Bare-metal minimal example (DO NOT compile directly into your target).
 * Copy the init/callback/loop snippets into your application files.
 *
 * Assumes STM32 HAL UART with DMA + IDLE receive (huart1).
 */
#include "axon_telemetry.h"
#include "usart.h"

static axon_ctx_t g_axon;
static uint8_t g_axon_rx_dma[AXON_RX_RING_SIZE];
static uint8_t g_axon_tx_buf[AXON_MAX_CHANNELS * 4U + 4U];
static uint32_t g_last_tx_ms = 0U;

/* 1. Call once in main() after MX_USART1_UART_Init(). */
void axon_app_baremetal_init(void)
{
    axon_init(&g_axon, 0U); /* 0 = use AXON_FRAME_TIMEOUT_MS */
    HAL_UARTEx_ReceiveToIdle_DMA(&huart1, g_axon_rx_dma, sizeof(g_axon_rx_dma));
    __HAL_DMA_DISABLE_IT(huart1.hdmarx, DMA_IT_HT);
    g_last_tx_ms = HAL_GetTick();
}

/* 2. UART DMA + IDLE callback (ISR context): lock-free SPSC push only. */
void HAL_UARTEx_RxEventCallback(UART_HandleTypeDef *huart, uint16_t Size)
{
    if (huart == &huart1 && Size > 0U) {
        axon_rx_push_at(&g_axon, g_axon_rx_dma, Size, HAL_GetTick());
        HAL_UARTEx_ReceiveToIdle_DMA(&huart1, g_axon_rx_dma, sizeof(g_axon_rx_dma));
        __HAL_DMA_DISABLE_IT(huart1.hdmarx, DMA_IT_HT);
    }
}

/* 3. Call repeatedly inside while (1) in main(). */
void axon_app_baremetal_step(void)
{
    uint32_t now_ms = HAL_GetTick();
    axon_poll(&g_axon, now_ms);

    if ((uint32_t)(now_ms - g_last_tx_ms) >= 10U) { /* 10 ms = 100 Hz */
        float vals[AXON_MAX_CHANNELS];
        g_last_tx_ms = now_ms;
        size_t n = axon_sample_floats(&g_axon, vals, AXON_MAX_CHANNELS);
        if (n > 0U) {
#if AXON_INCLUDE_JUSTFLOAT
            size_t len = axon_pack_justfloat(vals, n, g_axon_tx_buf, sizeof(g_axon_tx_buf));
            if (len > 0U) {
                HAL_UART_Transmit(&huart1, g_axon_tx_buf, (uint16_t)len, 20U);
            }
#endif
        }
    }
}
"#
    .to_string()
}

fn render_readme(cfg: &SdkOptions) -> String {
    let regions_table = cfg
        .ram_regions
        .iter()
        .map(|r| {
            format!(
                "| `{}` | `0x{:08X}` | `0x{:08X}` | `{}` |",
                r.name,
                r.start,
                r.end,
                format_size((r.end - r.start) as u64)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        r#"# Axon C99 固件接入库（Rust MCU Studio 自动生成）

- **当前配置模式**：{}
- **帧头 / 最大通道**：`0x{}` / `{}`
- **帧间超时 / RingBuffer**：`{} ms` / `{} B`

## 1. RAM 地址白名单（请对照 `.sct` / `.ld` / `.map` 核对）

| 区域名 | 起始 (包含) | 结束 (不包含) | 容量 |
| --- | --- | --- | --- |
{regions_table}

## 2. 目录结构

- `axon_config.h` — 协议参数、RAM 白名单、临界区适配宏
- `axon_telemetry.h` / `axon_telemetry.c` — 核心协议栈（SPSC 环形缓冲、CRC16/CRC32、通道快照、JustFloat 打包）
- `axon_build_stamp.c` — 固件指纹（**必须勾选 Always Build**，Studio 自动为 Keil `.uvprojx` 配置）
- `examples/axon_example_freertos.c` — FreeRTOS 最小接入参考（**不会加入编译**）
- `examples/axon_example_baremetal.c` — 裸机最小接入参考（**不会加入编译**）

## 3. 最小接入步骤

1. 在初始化阶段调用 `axon_init(&g_axon, 0U)`。
2. 在 UART DMA+IDLE / 中断接收回调中调用 `axon_rx_push_at(&g_axon, buf, len, now_ms)`（ISR 安全）。
3. 在主循环或任务中周期调用 `axon_poll(&g_axon, now_ms)`，再用 `axon_sample_floats` + `axon_pack_justfloat` 发送波形。
"#,
        port_label(&cfg.port),
        cfg.header,
        cfg.max_channels,
        cfg.frame_timeout_ms,
        cfg.rx_ring_size,
    )
}

pub fn generate_sdk_files(opts: &SdkOptions) -> Result<BTreeMap<String, String>, String> {
    let cfg = validate_sdk_options(opts)?;
    let mut files = BTreeMap::new();
    files.insert("axon_config.h".to_string(), render_config_h(&cfg));
    if cfg.port == "custom" {
        files.insert("axon_port_user.h".to_string(), render_port_user_h());
    }
    files.insert("axon_telemetry.h".to_string(), render_telemetry_h(&cfg));
    files.insert("axon_telemetry.c".to_string(), render_telemetry_c(&cfg));
    files.insert("axon_build_stamp.c".to_string(), render_build_stamp_c());
    files.insert("README_AXON.md".to_string(), render_readme(&cfg));
    files.insert(
        "examples/axon_example_freertos.c".to_string(),
        render_example_freertos_c(),
    );
    files.insert(
        "examples/axon_example_baremetal.c".to_string(),
        render_example_baremetal_c(),
    );
    Ok(files)
}

pub fn write_sdk_to_dir(
    files: &BTreeMap<String, String>,
    dest_dir: &Path,
) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Failed to create SDK directory '{}': {e}", dest_dir.display()))?;
    let mut written = Vec::new();
    for (rel, content) in files {
        if rel.is_empty()
            || rel.starts_with('/')
            || rel.starts_with('\\')
            || rel.contains("..")
            || rel.contains(':')
        {
            return Err(format!("Invalid SDK filename: {rel}"));
        }
        let target = dest_dir.join(rel);
        if PRESERVE_EXISTING_FILES.contains(&rel.as_str()) && target.exists() {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create '{}': {e}", parent.display()))?;
        }
        let normalized = content.replace("\r\n", "\n");
        std::fs::write(&target, normalized.as_bytes())
            .map_err(|e| format!("Failed to write '{}': {e}", target.display()))?;
        written.push(rel.clone());
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_sdk_options() {
        let mut opts = SdkOptions::default();
        assert!(validate_sdk_options(&opts).is_ok());

        opts.header = "ZZ55".to_string();
        assert!(validate_sdk_options(&opts).is_err());
        opts.header = "AA55".to_string();

        opts.max_channels = 40;
        opts.rx_ring_size = 128; // too small for 10 + 5*40 = 210
        assert!(validate_sdk_options(&opts).is_err());
        opts.rx_ring_size = 256;
        assert!(validate_sdk_options(&opts).is_ok());
    }

    #[test]
    fn generates_freertos_and_baremetal_examples() {
        let mut opts = SdkOptions::default();
        opts.port = "freertos".to_string();
        let files = generate_sdk_files(&opts).unwrap();
        assert!(files["axon_config.h"].contains("#define AXON_PORT_FREERTOS          1"));
        assert!(files["axon_config.h"].contains("#define AXON_PORT_BARE_METAL        0"));
        assert!(files.contains_key("examples/axon_example_freertos.c"));
        assert!(files.contains_key("examples/axon_example_baremetal.c"));
        assert!(!files.contains_key("axon_port_user.h"));
    }

    #[test]
    fn preserves_existing_port_user_header() {
        let dir = std::env::temp_dir().join(format!(
            "axon_sdk_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut opts = SdkOptions::default();
        opts.port = "custom".to_string();
        let files = generate_sdk_files(&opts).unwrap();
        let first = write_sdk_to_dir(&files, &dir).unwrap();
        assert!(first.contains(&"axon_port_user.h".to_string()));

        let user_hdr = dir.join("axon_port_user.h");
        std::fs::write(&user_hdr, "/* MY CUSTOM RTOS */\n").unwrap();

        let second = write_sdk_to_dir(&files, &dir).unwrap();
        assert!(!second.contains(&"axon_port_user.h".to_string()));
        assert_eq!(
            std::fs::read_to_string(&user_hdr).unwrap(),
            "/* MY CUSTOM RTOS */\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
