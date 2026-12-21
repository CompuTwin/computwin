/* Deliberate defects in separate checker-owned processes prove instrumentation
 * is active. This file is never linked into the observation library/demo. */
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    if (strcmp(argv[1], "address") == 0) {
        volatile size_t index = 8;
        volatile unsigned char *bytes = malloc(8);
        if (!bytes) return 2;
        bytes[index] = 42;
        free((void *)bytes);
        return 0;
    }
    if (strcmp(argv[1], "undefined") == 0) {
        volatile int value = INT_MAX;
        printf("%d\n", value + 1);
        return 0;
    }
    return 2;
}
