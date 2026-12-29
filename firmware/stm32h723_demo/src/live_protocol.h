#ifndef LIVE_PROTOCOL_H
#define LIVE_PROTOCOL_H

#include <stdint.h>
#include <stddef.h>

#define LIVE_COOP_VERSION     1u
#define LIVE_COOP_PAYLOAD_LEN 8u
#define LIVE_RING_CAPACITY    32u

/* Matches crates/probe/src/sim.rs offsets exactly */
typedef struct {
    volatile uint32_t version;        /* 0x00 */
    volatile uint32_t length;         /* 0x04 */
    volatile float    kp_staged;      /* 0x08 */
    volatile float    ki_staged;      /* 0x0C */
    volatile uint32_t crc32;          /* 0x10 */
    volatile uint32_t commit_seq;     /* 0x14 */
    volatile uint32_t ack_seq;        /* 0x18 */
    volatile uint32_t status;         /* 0x1C: 0=OK, 1=BAD_CRC, 2=OUT_OF_RANGE, 3=BAD_VERSION */
    volatile uint32_t effective_tick; /* 0x20 */
} LiveCoopBuffer_t;

typedef struct {
    uint32_t tick;
    float    feedback;
    float    output;
    float    kp_used;
} LiveRingEntry_t;

typedef struct {
    volatile uint32_t seq;            /* 0x00 */
    volatile uint32_t capacity;       /* 0x04 */
    volatile uint32_t write_idx;      /* 0x08 */
    volatile uint32_t overflow_count; /* 0x0C */
    LiveRingEntry_t   entries[LIVE_RING_CAPACITY]; /* 0x10 */
} LiveRingBuffer_t;

_Static_assert(offsetof(LiveCoopBuffer_t, version) == 0x00, "version offset");
_Static_assert(offsetof(LiveCoopBuffer_t, length) == 0x04, "length offset");
_Static_assert(offsetof(LiveCoopBuffer_t, kp_staged) == 0x08, "kp_staged offset");
_Static_assert(offsetof(LiveCoopBuffer_t, ki_staged) == 0x0C, "ki_staged offset");
_Static_assert(offsetof(LiveCoopBuffer_t, crc32) == 0x10, "crc32 offset");
_Static_assert(offsetof(LiveCoopBuffer_t, commit_seq) == 0x14, "commit_seq offset");
_Static_assert(offsetof(LiveCoopBuffer_t, ack_seq) == 0x18, "ack_seq offset");
_Static_assert(offsetof(LiveCoopBuffer_t, status) == 0x1C, "status offset");
_Static_assert(offsetof(LiveCoopBuffer_t, effective_tick) == 0x20, "effective_tick offset");
_Static_assert(sizeof(LiveRingEntry_t) == 16, "ring entry size");
_Static_assert(offsetof(LiveRingBuffer_t, entries) == 0x10, "ring entries offset");

#endif /* LIVE_PROTOCOL_H */
