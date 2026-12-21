#define _POSIX_C_SOURCE 200809L
#include "memdev_observe.h"
#include "packet.h"

#include <limits.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#ifdef MEMDEV_REQUIRE_SANITIZERS
#if !__has_feature(address_sanitizer) || !__has_feature(undefined_behavior_sanitizer)
#error "The sanitizer lane requires both ASan and UBSan instrumentation"
#endif
#endif

#define CHECK(condition) do { if (!(condition)) { \
    fprintf(stderr, "capture unit failed at line %d: %s\n", __LINE__, #condition); return 1; \
} } while (0)

static const memdev_field fields[] = {
#if MEMDEV_REORDERED
    MEMDEV_FIELD(Packet, count), MEMDEV_FIELD(Packet, delta), MEMDEV_FIELD(Packet, tag)
#else
    MEMDEV_FIELD(Packet, tag), MEMDEV_FIELD(Packet, count), MEMDEV_FIELD(Packet, delta)
#endif
};
static const memdev_layout layout = MEMDEV_LAYOUT(Packet, "Packet", fields, MEMDEV_FIELDS_COMPLETE);

static int rejected_before_read(void) {
    const long page_size = sysconf(_SC_PAGESIZE); CHECK(page_size > 0);
    void *object = NULL;
    CHECK(posix_memalign(&object, (size_t)page_size, (size_t)page_size) == 0);
    CHECK(mprotect(object, (size_t)page_size, PROT_NONE) == 0);
    FILE *output = tmpfile(); CHECK(output != NULL);
    const size_t valid[] = {0, 2}, out_of_range[] = {0, 3}, duplicate[] = {0, 0}, reversed[] = {2, 0};
    CHECK(memdev_write_field_bytes(output, &layout, object, sizeof(struct Packet), out_of_range, 2, "packet", false) == MEMDEV_INVALID_SELECTION);
    CHECK(memdev_write_field_bytes(output, &layout, object, sizeof(struct Packet), duplicate, 2, "packet", false) == MEMDEV_INVALID_SELECTION);
    CHECK(memdev_write_field_bytes(output, &layout, object, sizeof(struct Packet), reversed, 2, "packet", false) == MEMDEV_INVALID_SELECTION);
    CHECK(memdev_write_field_bytes(output, &layout, object, sizeof(struct Packet), valid, 0, "packet", false) == MEMDEV_INVALID_SELECTION);
    CHECK(memdev_write_field_bytes(output, &layout, object, sizeof(struct Packet), valid, SIZE_MAX, "packet", false) == MEMDEV_INVALID_SELECTION);
    CHECK(memdev_write_field_bytes(output, &layout, object, sizeof(struct Packet) - 1, valid, 2, "packet", false) == MEMDEV_INVALID_ARGUMENT);
    CHECK(memdev_write_field_bytes(output, &layout, object, sizeof(struct Packet), NULL, 2, "packet", false) == MEMDEV_INVALID_ARGUMENT);
    CHECK(memdev_write_field_bytes(output, &layout, NULL, sizeof(struct Packet), valid, 2, "packet", false) == MEMDEV_INVALID_ARGUMENT);
    CHECK(memdev_write_field_bytes(output, NULL, object, sizeof(struct Packet), valid, 2, "packet", false) == MEMDEV_INVALID_ARGUMENT);
    CHECK(memdev_write_field_bytes(NULL, &layout, object, sizeof(struct Packet), valid, 2, "packet", false) == MEMDEV_INVALID_ARGUMENT);
    CHECK(memdev_write_field_bytes(output, &layout, object, sizeof(struct Packet), valid, 2, "not an identifier", false) == MEMDEV_INVALID_ARGUMENT);
    CHECK(memdev_write_field_bytes(output, &layout, object, sizeof(struct Packet), valid, 2, NULL, false) == MEMDEV_INVALID_ARGUMENT);
    char too_long[MEMDEV_MAX_NAME_BYTES + 2]; memset(too_long, 'x', sizeof too_long - 1); too_long[sizeof too_long - 1] = '\0';
    CHECK(memdev_write_field_bytes(output, &layout, object, sizeof(struct Packet), valid, 2, too_long, false) == MEMDEV_INVALID_ARGUMENT);
    memdev_field bad_fields[3]; memcpy(bad_fields, fields, sizeof fields);
    memdev_layout bad = layout; bad.fields = bad_fields;
    bad_fields[2].offset = SIZE_MAX;
    CHECK(memdev_write_field_bytes(output, &bad, object, SIZE_MAX, valid, 2, "packet", false) == MEMDEV_INVALID_FIELD);
    memcpy(bad_fields, fields, sizeof fields); bad_fields[2].offset = 0;
    CHECK(memdev_write_field_bytes(output, &bad, object, sizeof(struct Packet), valid, 2, "packet", false) == MEMDEV_INVALID_FIELD);
    memcpy(bad_fields, fields, sizeof fields); bad_fields[2].scalar = MEMDEV_SCALAR_UNSUPPORTED;
    CHECK(memdev_write_field_bytes(output, &bad, object, sizeof(struct Packet), valid, 2, "packet", false) == MEMDEV_UNSUPPORTED_SCALAR);
    CHECK(ftell(output) == 0); CHECK(fclose(output) == 0);
    CHECK(mprotect(object, (size_t)page_size, PROT_READ | PROT_WRITE) == 0); free(object);
    return 0;
}

/* Guard real compiler padding and an omitted member with inaccessible pages.
 * Only first/last are initialized; the middle scalar is intentionally omitted. */
struct Guarded {
    _Alignas(65536) uint8_t first;
    _Alignas(65536) uint64_t omitted;
    _Alignas(65536) int16_t last;
};
static const memdev_field guarded_fields[] = {
    MEMDEV_FIELD(Guarded, first), MEMDEV_FIELD(Guarded, omitted), MEMDEV_FIELD(Guarded, last)
};
static const memdev_layout guarded_layout = MEMDEV_LAYOUT(Guarded, "Guarded", guarded_fields, MEMDEV_FIELDS_COMPLETE);

static int selected_only(void) {
    const long page_size = sysconf(_SC_PAGESIZE); CHECK(page_size > 0);
    CHECK(_Alignof(struct Guarded) >= (size_t)page_size && _Alignof(struct Guarded) % (size_t)page_size == 0);
    void *allocation = NULL;
    CHECK(posix_memalign(&allocation, _Alignof(struct Guarded), sizeof(struct Guarded)) == 0);
    struct Guarded *object = allocation;
    object->first = 0xa5; object->last = -1234;
    const size_t gap = offsetof(struct Guarded, last) - (size_t)page_size;
    void *protected = (unsigned char *)allocation + (size_t)page_size;
    CHECK(mprotect(protected, gap, PROT_NONE) == 0);
    const size_t selected[] = {0, 2};
    FILE *output = tmpfile(); CHECK(output != NULL);
    CHECK(memdev_write_field_bytes(output, &guarded_layout, object, sizeof *object, selected, 2, "guarded", false) == MEMDEV_OK);
    rewind(output);
    char json[1024]; const size_t length = fread(json, 1, sizeof json - 1, output); json[length] = '\0';
    CHECK(!ferror(output) && length > 0 && length < sizeof json - 1);
    CHECK(strstr(json, "\"field\":\"first\"") && strstr(json, "\"field\":\"last\""));
    CHECK(!strstr(json, "omitted") && !strstr(json, "process_address"));
    CHECK(fclose(output) == 0);
    CHECK(mprotect(protected, gap, PROT_READ | PROT_WRITE) == 0); free(allocation);
    return 0;
}

static int output_bound_before_read(void) {
    static char names[MEMDEV_MAX_FIELDS][MEMDEV_MAX_NAME_BYTES + 1];
    static memdev_field members[MEMDEV_MAX_FIELDS];
    static size_t selected[MEMDEV_MAX_FIELDS];
    for (size_t i = 0; i < MEMDEV_MAX_FIELDS; ++i) {
        memset(names[i], 'a', 250); CHECK(snprintf(names[i] + 250, 7, "%06zu", i) == 6);
        members[i] = (memdev_field){names[i], i, 1, MEMDEV_U8}; selected[i] = i;
    }
    const memdev_layout large = {"Large", "Large", MEMDEV_MAX_FIELDS, 1, members, MEMDEV_MAX_FIELDS, MEMDEV_FIELDS_COMPLETE};
    const long page_size = sysconf(_SC_PAGESIZE); CHECK(page_size >= MEMDEV_MAX_FIELDS);
    void *object = NULL; CHECK(posix_memalign(&object, (size_t)page_size, (size_t)page_size) == 0);
    CHECK(mprotect(object, (size_t)page_size, PROT_NONE) == 0);
    FILE *output = tmpfile(); CHECK(output != NULL);
    CHECK(memdev_write_field_bytes(output, &large, object, MEMDEV_MAX_FIELDS, selected, MEMDEV_MAX_FIELDS, "large", false) == MEMDEV_OUTPUT_TOO_LARGE);
    CHECK(ftell(output) == 0); CHECK(fclose(output) == 0);
    CHECK(mprotect(object, (size_t)page_size, PROT_READ | PROT_WRITE) == 0); free(object);
    return 0;
}

struct Wide { uint64_t wide; int64_t negative; const uint8_t tag; };
static const memdev_field wide_fields[] = {MEMDEV_FIELD(Wide, wide), MEMDEV_FIELD(Wide, negative), MEMDEV_FIELD(Wide, tag)};
static const memdev_layout wide_layout = MEMDEV_LAYOUT(Wide, "Wide", wide_fields, MEMDEV_FIELDS_COMPLETE);

static int exact_values_and_escaping(void) {
    const struct Wide object = {UINT64_MAX, INT64_MIN, 0xa5};
    const size_t selected[] = {0, 1, 2};
    FILE *output = tmpfile(); CHECK(output != NULL);
    CHECK(memdev_write_field_bytes(output, &wide_layout, &object, sizeof object, selected, 3, "wide\"\\%n", true) == MEMDEV_OK);
    rewind(output);
    char json[2048]; const size_t length = fread(json, 1, sizeof json - 1, output); json[length] = '\0';
    CHECK(!ferror(output) && length > 0 && length < sizeof json - 1);
    CHECK(strstr(json, "\"object_label\":\"wide\\\"\\\\%n\""));
    CHECK(strstr(json, "\"hex\":\"ffffffffffffffff\""));
    CHECK(strstr(json, memdev_native_endianness() == MEMDEV_LITTLE_ENDIAN ? "\"hex\":\"0000000000000080\"" : "\"hex\":\"8000000000000000\""));
    CHECK(strstr(json, "\"hex\":\"a5\"") && strstr(json, "\"space\":\"process_virtual\""));
    CHECK(fclose(output) == 0);
    return 0;
}

static void *small_stack_worker(void *arg) {
    (void)arg;
    const struct Wide object = {42u, -7, 0x5a};
    const size_t selected[] = {0, 2};
    static const char build[] = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    FILE *output = tmpfile();
    if (!output) return (void *)1;
    if (memdev_write_layout(output, &wide_layout, build) != MEMDEV_OK) { fclose(output); return (void *)2; }
    if (memdev_write_field_bytes(output, &wide_layout, &object, sizeof object, selected, 2, "smallstack", false) != MEMDEV_OK) {
        fclose(output);
        return (void *)3;
    }
    if (ftell(output) <= 0 || fclose(output) != 0) return (void *)4;
    return NULL;
}

static int small_thread_stack(void) {
    pthread_attr_t attr;
    CHECK(pthread_attr_init(&attr) == 0);
    size_t stack_size = 65536u;
#ifdef PTHREAD_STACK_MIN
    if ((size_t)PTHREAD_STACK_MIN > stack_size) stack_size = (size_t)PTHREAD_STACK_MIN;
#endif
    CHECK(pthread_attr_setstacksize(&attr, stack_size) == 0);
    pthread_t thread;
    CHECK(pthread_create(&thread, &attr, small_stack_worker, NULL) == 0);
    void *result = NULL;
    CHECK(pthread_join(thread, &result) == 0);
    CHECK(pthread_attr_destroy(&attr) == 0);
    CHECK(result == NULL);
    return 0;
}

int main(void) {
    CHECK(rejected_before_read() == 0);
    CHECK(selected_only() == 0);
    CHECK(output_bound_before_read() == 0);
    CHECK(exact_values_and_escaping() == 0);
    CHECK(small_thread_stack() == 0);
    puts("PASS: pre-read rejection, protected omitted fields/padding, output bound, exact 64-bit bytes and escaping");
    return 0;
}
