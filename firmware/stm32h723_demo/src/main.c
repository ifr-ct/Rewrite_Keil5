#include "live_protocol.h"
#include <math.h>

/* Cache experiment modes (Section 04.4):
 *   0 = D-Cache OFF
 *   1 = D-Cache ON, variables in cacheable RAM (.bss)
 *   2 = D-Cache ON, variables in MPU non-cacheable shared .live section (recommended)
 */
#ifndef CACHE_EXPERIMENT_MODE
#define CACHE_EXPERIMENT_MODE 2
#endif

#if CACHE_EXPERIMENT_MODE == 2
#define LIVE_VAR __attribute__((section(".live"), aligned(4)))
#define LIVE_BUF __attribute__((section(".live"), aligned(32)))
#else
#define LIVE_VAR
#define LIVE_BUF
#endif

/* Firmware build identifier placed in Flash RO (.live_id) */
__attribute__((section(".live_id"), used))
const uint8_t MCU_BUILD_ID[16] = {
    0x4D, 0x43, 0x55, 0x53, 0x54, 0x55, 0x44, 0x49,
    0x4F, 0x5F, 0x56, 0x30, 0x5F, 0x31, 0x00, 0x01
};

/* 8 contiguous 32-bit variables for P0 live watch & sampling acceptance test */
LIVE_VAR volatile uint32_t tick      = 0;
LIVE_VAR volatile float    feedback  = 0.0f;
LIVE_VAR volatile float    output    = 0.0f;
LIVE_VAR volatile float    kp_shadow = 0.20f;
LIVE_VAR volatile float    kp_used   = 0.20f;
LIVE_VAR volatile float    ki_shadow = 0.05f;
LIVE_VAR volatile float    setpoint  = 100.0f;
LIVE_VAR volatile int32_t  err_code  = 0;

/* P1 cooperative parameter staging & firmware ring buffer */
LIVE_BUF LiveCoopBuffer_t coop_buf = {
    .version = LIVE_COOP_VERSION,
    .length  = LIVE_COOP_PAYLOAD_LEN,
};
LIVE_BUF LiveRingBuffer_t ring_buf = {
    .capacity = LIVE_RING_CAPACITY,
};

static uint32_t last_ack_seq = 0;

/* Called every 1 ms (1 kHz) from hardware timer ISR (no actuator attached). */
void control_loop_1khz_isr(void) {
    /* 1. Toggle heartbeat GPIO in software (not hardware PWM!) so debugger halts show on logic analyzer. */
    /* GPIO_HEARTBEAT_ODR ^= GPIO_HEARTBEAT_PIN; */

    tick++;

    /* 2. Handle P1 cooperative parameter group commit at cycle boundary */
    if (coop_buf.commit_seq != last_ack_seq) {
        if (coop_buf.version != LIVE_COOP_VERSION || coop_buf.length != LIVE_COOP_PAYLOAD_LEN) {
            coop_buf.status = 3u;
        } else if (!isfinite(coop_buf.kp_staged) || coop_buf.kp_staged < 0.0f || coop_buf.kp_staged > 2.0f) {
            coop_buf.status = 2u;
        } else {
            kp_shadow = coop_buf.kp_staged;
            ki_shadow = coop_buf.ki_staged;
            kp_used   = coop_buf.kp_staged;
            coop_buf.status = 0u;
            coop_buf.effective_tick = tick;
        }
        last_ack_seq = coop_buf.commit_seq;
        coop_buf.ack_seq = coop_buf.commit_seq;
    } else {
        /* P0 direct RAM mode: firmware re-reads kp_shadow every cycle */
        if (isfinite(kp_shadow)) {
            kp_used = kp_shadow;
        }
    }

    /* 3. Simulated 1 kHz speed loop */
    float err = setpoint - feedback;
    float u = kp_used * err;
    if (u > 100.0f) u = 100.0f;
    if (u < -100.0f) u = -100.0f;
    output = u;
    feedback += 0.05f * (output - 0.1f * feedback);

    /* 4. Record ring buffer entry with sequence counter for tear-free reads */
    ring_buf.seq++;
    uint32_t idx = ring_buf.write_idx % LIVE_RING_CAPACITY;
    ring_buf.entries[idx].tick     = tick;
    ring_buf.entries[idx].feedback = feedback;
    ring_buf.entries[idx].output   = output;
    ring_buf.entries[idx].kp_used  = kp_used;
    ring_buf.write_idx++;
}

int main(void) {
    /* On STM32H723 with CACHE_EXPERIMENT_MODE == 2:
     * Configure MPU region covering 0x30000000 (D2 SRAM1, size 32 KB) as
     * Normal, Non-Cacheable, Shareable, TEX=1, C=0, B=0 before enabling D-Cache.
     */
    while (1) {
        /* Idle loop; control_loop_1khz_isr drives simulation. */
    }
}
