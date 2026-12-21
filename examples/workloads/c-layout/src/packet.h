#ifndef MEMDEV_EXAMPLE_PACKET_H
#define MEMDEV_EXAMPLE_PACKET_H

#include <stdint.h>

#ifndef MEMDEV_REORDERED
#define MEMDEV_REORDERED 0
#endif
#if MEMDEV_REORDERED != 0 && MEMDEV_REORDERED != 1
#error "MEMDEV_REORDERED must be zero or one"
#endif

/* Same ordinary fields; only their declaration order changes. */
struct Packet {
#if MEMDEV_REORDERED
    uint32_t count;
    int16_t delta;
    uint8_t tag;
#else
    uint8_t tag;
    uint32_t count;
    int16_t delta;
#endif
};

#endif
