/* Independent bytes/value oracle; no observation helper or registration. */
#include "packet.h"
#include <inttypes.h>
#include <stddef.h>
#include <stdio.h>

static void bytes(const void *value, size_t size) {
    const unsigned char *p = value;
    for (size_t i = 0; i < size; ++i) printf("%02x", (unsigned int)p[i]);
}

int main(void) {
    struct Packet packet;
    packet.tag = 165;
    packet.count = UINT32_C(0x12345678);
    packet.delta = -1234;
    printf("{\"byte_size\":%zu,\"alignment\":%zu,\"fields\":[{\"name\":\"tag\",\"offset\":%zu,\"byte_width\":%zu,\"value\":\"%u\",\"hex\":\"",
        sizeof packet, _Alignof(struct Packet), offsetof(struct Packet, tag), sizeof packet.tag, (unsigned int)packet.tag);
    bytes(&packet.tag, sizeof packet.tag);
    printf("\"},{\"name\":\"count\",\"offset\":%zu,\"byte_width\":%zu,\"value\":\"%" PRIu32 "\",\"hex\":\"",
        offsetof(struct Packet, count), sizeof packet.count, packet.count);
    bytes(&packet.count, sizeof packet.count);
    printf("\"},{\"name\":\"delta\",\"offset\":%zu,\"byte_width\":%zu,\"value\":\"%d\",\"hex\":\"",
        offsetof(struct Packet, delta), sizeof packet.delta, (int)packet.delta);
    bytes(&packet.delta, sizeof packet.delta);
    puts("\"}]}");
    return ferror(stdout) ? 1 : 0;
}
