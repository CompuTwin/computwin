#include "memdev_observe.h"
#include "packet.h"

#include <inttypes.h>
#include <string.h>

#ifndef __clang__
#error "The first memdev C demonstration is verified with Clang"
#endif

static const memdev_field fields[] = {
#if MEMDEV_REORDERED
    MEMDEV_FIELD(Packet, count), MEMDEV_FIELD(Packet, delta), MEMDEV_FIELD(Packet, tag)
#else
    MEMDEV_FIELD(Packet, tag), MEMDEV_FIELD(Packet, count), MEMDEV_FIELD(Packet, delta)
#endif
};
static const memdev_layout layout = MEMDEV_LAYOUT(Packet, "Packet", fields, MEMDEV_FIELDS_COMPLETE);

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "--compiler-info") == 0) {
        puts(__clang_version__);
        return 0;
    }
    if (argc != 2) {
        fputs("usage: capture-demo sha256:BUILD_FINGERPRINT\n", stderr);
        return 2;
    }
    struct Packet packet; /* Padding and count are deliberately not initialized. */
    packet.tag = UINT8_C(165);
    packet.delta = -1234;
#if MEMDEV_REORDERED
    const size_t selected[] = {1, 2};
#else
    const size_t selected[] = {0, 2};
#endif
    const size_t all[] = {0, 1, 2};
    memdev_status status = memdev_write_layout(stdout, &layout, argv[1]);
    if (status == MEMDEV_OK) status = memdev_write_field_bytes(stdout, &layout,
        &packet, sizeof packet, selected, 2, "packet.selected", false);
    packet.count = UINT32_C(305419896);
    if (status == MEMDEV_OK) status = memdev_write_field_bytes(stdout, &layout,
        &packet, sizeof packet, all, 3, "packet.all", true);
    if (status != MEMDEV_OK) {
        fprintf(stderr, "capture-demo: %s\n", memdev_status_string(status));
        return 1;
    }
#if defined(UINTPTR_MAX) && UINTPTR_MAX <= UINT64_MAX
    /* Independent capture-point address for the checker, never a hardware ID. */
    fprintf(stderr, "process_virtual=0x%" PRIxPTR "\n", (uintptr_t)&packet);
#endif
    return 0;
}
