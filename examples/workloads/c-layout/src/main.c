#include "memdev_observe.h"
#include "packet.h"

#include <string.h>

#ifndef __clang__
#error "The first memdev C demonstration is verified with Clang"
#endif

static const memdev_field packet_fields[] = {
#if MEMDEV_REORDERED
    MEMDEV_FIELD(Packet, count),
    MEMDEV_FIELD(Packet, delta),
    MEMDEV_FIELD(Packet, tag),
#else
    MEMDEV_FIELD(Packet, tag),
    MEMDEV_FIELD(Packet, count),
    MEMDEV_FIELD(Packet, delta),
#endif
};
static const memdev_layout packet_layout = MEMDEV_LAYOUT(Packet, "Packet", packet_fields, MEMDEV_FIELDS_COMPLETE);

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "--compiler-info") == 0) {
        puts(__clang_version__);
        return 0;
    }
    if (argc != 2) {
        fputs("usage: layout-demo sha256:BUILD_FINGERPRINT\n", stderr);
        return 2;
    }
    const memdev_status status = memdev_write_layout(stdout, &packet_layout, argv[1]);
    if (status != MEMDEV_OK) {
        fprintf(stderr, "layout-demo: %s\n", memdev_status_string(status));
        return 1;
    }
    return 0;
}
