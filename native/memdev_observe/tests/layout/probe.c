/* Independent oracle: shares only the ordinary example header, never the
 * observation helper, registration macros, descriptor arrays or JSON writer. */
#include "packet.h"
#include <limits.h>
#include <stddef.h>
#include <stdio.h>

_Static_assert(_Generic(&((struct Packet *)0)->tag, uint8_t *: 1, default: 0), "tag must be uint8_t");
_Static_assert(_Generic(&((struct Packet *)0)->count, uint32_t *: 1, default: 0), "count must be uint32_t");
_Static_assert(_Generic(&((struct Packet *)0)->delta, int16_t *: 1, default: 0), "delta must be int16_t");

int main(void) {
    const uint64_t endian_value = UINT64_C(0x0102030405060708);
    const unsigned char *bytes = (const unsigned char *)&endian_value;
    const char *endian = bytes[0] == 8 && bytes[7] == 1 ? "little" : bytes[0] == 1 && bytes[7] == 8 ? "big" : "unsupported";
    printf("{\"byte_size\":%zu,\"alignment\":%zu,\"char_bit\":%d,\"endianness\":\"%s\",\"fields\":[",
        sizeof(struct Packet), _Alignof(struct Packet), CHAR_BIT, endian);
    printf("{\"name\":\"tag\",\"offset\":%zu,\"byte_width\":%zu,\"signedness\":\"unsigned\",\"bit_width\":%zu},",
        offsetof(struct Packet, tag), sizeof(((struct Packet *)0)->tag), sizeof(((struct Packet *)0)->tag) * CHAR_BIT);
    printf("{\"name\":\"count\",\"offset\":%zu,\"byte_width\":%zu,\"signedness\":\"unsigned\",\"bit_width\":%zu},",
        offsetof(struct Packet, count), sizeof(((struct Packet *)0)->count), sizeof(((struct Packet *)0)->count) * CHAR_BIT);
    printf("{\"name\":\"delta\",\"offset\":%zu,\"byte_width\":%zu,\"signedness\":\"signed\",\"bit_width\":%zu}]}\n",
        offsetof(struct Packet, delta), sizeof(((struct Packet *)0)->delta), sizeof(((struct Packet *)0)->delta) * CHAR_BIT);
    return ferror(stdout) ? 1 : 0;
}
