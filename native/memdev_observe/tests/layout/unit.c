#define _POSIX_C_SOURCE 200809L
#include "memdev_observe.h"

#include <limits.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>

#define CHECK(condition) do { if (!(condition)) { \
    fprintf(stderr, "layout unit failed at line %d: %s\n", __LINE__, #condition); return 1; \
} } while (0)

struct Integers {
    uint8_t u8; int8_t i8; uint16_t u16; int16_t i16;
    uint32_t u32; int32_t i32; uint64_t u64; int64_t i64;
    const uint32_t constant;
};
static const memdev_field all_fields[] = {
    MEMDEV_FIELD(Integers, u8), MEMDEV_FIELD(Integers, i8),
    MEMDEV_FIELD(Integers, u16), MEMDEV_FIELD(Integers, i16),
    MEMDEV_FIELD(Integers, u32), MEMDEV_FIELD(Integers, i32),
    MEMDEV_FIELD(Integers, u64), MEMDEV_FIELD(Integers, i64),
    MEMDEV_FIELD(Integers, constant)
};
static const memdev_layout all_layout = MEMDEV_LAYOUT(Integers, "Integers", all_fields, MEMDEV_FIELDS_COMPLETE);

struct Unsupported { int *pointer; double floating; int array[2]; volatile uint32_t changing; _Atomic uint32_t atomic_value; };
static const memdev_field unsupported_fields[] = {
    MEMDEV_FIELD(Unsupported, pointer), MEMDEV_FIELD(Unsupported, floating),
    MEMDEV_FIELD(Unsupported, array), MEMDEV_FIELD(Unsupported, changing), MEMDEV_FIELD(Unsupported, atomic_value)
};
static const char build[] = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

static int rejected_layouts(void) {
    CHECK(memdev_validate_layout(NULL) == MEMDEV_INVALID_ARGUMENT);
    memdev_layout layout = all_layout;
    layout.fields = NULL; layout.field_count = SIZE_MAX;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_TOO_MANY_FIELDS);
    layout = all_layout; layout.field_count = 0;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    layout = all_layout; layout.fields = NULL;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    layout = all_layout; layout.byte_size = 0;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    layout = all_layout; layout.alignment = 0;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    layout.alignment = 3;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    layout = all_layout; layout.byte_size = all_layout.alignment + 1;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    layout = all_layout; layout.coverage = (memdev_field_coverage)99;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    layout = all_layout; layout.struct_name = "not.a.tag";
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    layout = all_layout; layout.layout_id = "line\nbreak";
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    char too_long[MEMDEV_MAX_NAME_BYTES + 2];
    memset(too_long, 'a', sizeof too_long - 1); too_long[sizeof too_long - 1] = '\0';
    layout.layout_id = too_long;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    return 0;
}

static int rejected_fields(void) {
    memdev_field fields[sizeof all_fields / sizeof all_fields[0]];
    memdev_layout layout = all_layout; layout.fields = fields;
    memcpy(fields, all_fields, sizeof fields);
    fields[0].offset = SIZE_MAX;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_FIELD);
    memcpy(fields, all_fields, sizeof fields); fields[0].byte_width = 0;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_FIELD);
    memcpy(fields, all_fields, sizeof fields); fields[1].offset = fields[0].offset;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_FIELD);
    memcpy(fields, all_fields, sizeof fields); fields[1].name = fields[0].name;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_FIELD);
    memcpy(fields, all_fields, sizeof fields); fields[0].name = NULL;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_FIELD);
    memcpy(fields, all_fields, sizeof fields); fields[0].name = "x[0]";
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_FIELD);
    memcpy(fields, all_fields, sizeof fields); fields[0].scalar = (memdev_scalar_kind)99;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_UNSUPPORTED_SCALAR);
    for (size_t i = 0; i < sizeof unsupported_fields / sizeof unsupported_fields[0]; ++i) {
        CHECK(unsupported_fields[i].scalar == MEMDEV_SCALAR_UNSUPPORTED);
        memdev_layout unsupported = {"Unsupported", "Unsupported", sizeof(struct Unsupported), _Alignof(struct Unsupported), &unsupported_fields[i], 1, MEMDEV_FIELDS_PARTIAL};
        CHECK(memdev_validate_layout(&unsupported) == MEMDEV_UNSUPPORTED_SCALAR);
    }
    layout = all_layout; layout.fields = all_fields + 1; layout.field_count -= 1;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_INVALID_LAYOUT);
    layout.coverage = MEMDEV_FIELDS_PARTIAL;
    CHECK(memdev_validate_layout(&layout) == MEMDEV_OK);
    return 0;
}

static int bounded_output(void) {
    FILE *output = tmpfile(); CHECK(output != NULL);
    CHECK(memdev_write_layout(NULL, &all_layout, build) == MEMDEV_INVALID_ARGUMENT);
    CHECK(memdev_write_layout(output, &all_layout, "sha256:short") == MEMDEV_INVALID_ARGUMENT);
    CHECK(memdev_write_layout(output, &all_layout, NULL) == MEMDEV_INVALID_ARGUMENT);
    memdev_layout invalid = all_layout; invalid.byte_size = 1;
    CHECK(memdev_write_layout(output, &invalid, build) == MEMDEV_INVALID_LAYOUT);
    CHECK(ftell(output) == 0);
    CHECK(memdev_write_layout(output, &all_layout, build) == MEMDEV_OK);
    CHECK(ftell(output) > 0 && (size_t)ftell(output) < MEMDEV_MAX_PAYLOAD_BYTES);
    CHECK(fclose(output) == 0);

    output = tmpfile(); CHECK(output != NULL);
    memdev_layout escaped = all_layout; escaped.layout_id = "id\"\\%n";
    CHECK(memdev_write_layout(output, &escaped, build) == MEMDEV_OK);
    rewind(output);
    char prefix[128];
    const size_t length = fread(prefix, 1, sizeof prefix - 1, output);
    CHECK(length > 0 && !ferror(output));
    prefix[length] = '\0';
    CHECK(strstr(prefix, "\"layout_id\":\"id\\\"\\\\%n\"") != NULL);
    CHECK(fclose(output) == 0);

    /* Valid metadata can still exceed the serialized payload ceiling. No
     * object is associated with this synthetic vector and no output is written. */
    static char names[MEMDEV_MAX_FIELDS][MEMDEV_MAX_NAME_BYTES + 1];
    static memdev_field fields[MEMDEV_MAX_FIELDS];
    for (size_t i = 0; i < MEMDEV_MAX_FIELDS; ++i) {
        memset(names[i], 'a', 250);
        CHECK(snprintf(names[i] + 250, 7, "%06zu", i) == 6);
        fields[i] = (memdev_field){names[i], i, 1, MEMDEV_U8};
    }
    memdev_layout large = {"Large", "Large", MEMDEV_MAX_FIELDS, 1, fields, MEMDEV_MAX_FIELDS, MEMDEV_FIELDS_COMPLETE};
    CHECK(memdev_validate_layout(&large) == MEMDEV_OK);
    output = tmpfile(); CHECK(output != NULL);
    CHECK(memdev_write_layout(output, &large, build) == MEMDEV_OUTPUT_TOO_LARGE);
    CHECK(ftell(output) == 0);
    CHECK(fclose(output) == 0);
    return 0;
}

static void *small_stack_layout_worker(void *arg) {
    (void)arg;
    FILE *output = tmpfile();
    if (!output) return (void *)1;
    if (memdev_write_layout(output, &all_layout, build) != MEMDEV_OK) { fclose(output); return (void *)2; }
    if (ftell(output) <= 0 || fclose(output) != 0) return (void *)3;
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
    CHECK(pthread_create(&thread, &attr, small_stack_layout_worker, NULL) == 0);
    void *result = NULL;
    CHECK(pthread_join(thread, &result) == 0);
    CHECK(pthread_attr_destroy(&attr) == 0);
    CHECK(result == NULL);
    return 0;
}

int main(void) {
    CHECK(memdev_validate_layout(&all_layout) == MEMDEV_OK);
    CHECK(memdev_native_endianness() != MEMDEV_ENDIAN_UNSUPPORTED);
    for (size_t i = 0; i < 8; ++i) {
        CHECK(memdev_scalar_byte_width(all_fields[i].scalar) == all_fields[i].byte_width);
        CHECK(memdev_scalar_is_signed(all_fields[i].scalar) == (i % 2 == 1));
    }
    CHECK(memdev_scalar_byte_width(MEMDEV_SCALAR_UNSUPPORTED) == 0);
    CHECK(!memdev_scalar_is_signed(MEMDEV_SCALAR_UNSUPPORTED));
    CHECK(rejected_layouts() == 0);
    CHECK(rejected_fields() == 0);
    CHECK(bounded_output() == 0);
    CHECK(small_thread_stack() == 0);
    puts("PASS: supported integer layouts, descriptor rejection and bounded output");
    return 0;
}
