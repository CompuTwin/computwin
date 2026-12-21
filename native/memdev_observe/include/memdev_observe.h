#ifndef MEMDEV_OBSERVE_H
#define MEMDEV_OBSERVE_H

#include <limits.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

#if !defined(__STDC_VERSION__) || __STDC_VERSION__ < 201112L
#error "memdev_observe requires standard C11"
#endif

_Static_assert(CHAR_BIT == 8, "v1 observations require eight-bit bytes");
_Static_assert(sizeof(size_t) <= sizeof(uint64_t), "v1 sizes must fit unsigned 64-bit values");
_Static_assert(sizeof(int8_t) == 1 && sizeof(uint8_t) == 1, "exact 8-bit integers required");
_Static_assert(sizeof(int16_t) == 2 && sizeof(uint16_t) == 2, "exact 16-bit integers required");
_Static_assert(sizeof(int32_t) == 4 && sizeof(uint32_t) == 4, "exact 32-bit integers required");
_Static_assert(sizeof(int64_t) == 8 && sizeof(uint64_t) == 8, "exact 64-bit integers required");
_Static_assert(INT8_MIN == -INT8_MAX - 1 && INT16_MIN == -INT16_MAX - 1 &&
               INT32_MIN == -INT32_MAX - 1 && INT64_MIN == -INT64_MAX - 1,
               "v1 signed exact-width integers require two's complement");

#define MEMDEV_OBSERVE_VERSION "0.1.0"
#define MEMDEV_MAX_FIELDS 1024u
#define MEMDEV_MAX_NAME_BYTES 256u
#define MEMDEV_MAX_PAYLOAD_BYTES 131072u
#define MEMDEV_MAX_SAMPLE_BYTES 65536u

typedef enum memdev_status {
    MEMDEV_OK = 0,
    MEMDEV_INVALID_ARGUMENT,
    MEMDEV_UNSUPPORTED_PLATFORM,
    MEMDEV_INVALID_LAYOUT,
    MEMDEV_INVALID_FIELD,
    MEMDEV_UNSUPPORTED_SCALAR,
    MEMDEV_TOO_MANY_FIELDS,
    MEMDEV_INVALID_SELECTION,
    MEMDEV_OUTPUT_TOO_LARGE,
    MEMDEV_IO_ERROR
} memdev_status;

typedef enum memdev_scalar_kind {
    MEMDEV_SCALAR_UNSUPPORTED = 0,
    MEMDEV_U8, MEMDEV_I8, MEMDEV_U16, MEMDEV_I16,
    MEMDEV_U32, MEMDEV_I32, MEMDEV_U64, MEMDEV_I64
} memdev_scalar_kind;

typedef enum memdev_endianness {
    MEMDEV_ENDIAN_UNSUPPORTED = 0, MEMDEV_LITTLE_ENDIAN, MEMDEV_BIG_ENDIAN
} memdev_endianness;

typedef enum memdev_field_coverage {
    MEMDEV_FIELDS_COMPLETE = 0, MEMDEV_FIELDS_PARTIAL
} memdev_field_coverage;

typedef struct memdev_field {
    const char *name;
    size_t offset;
    size_t byte_width;
    memdev_scalar_kind scalar;
} memdev_field;

typedef struct memdev_layout {
    const char *layout_id;
    const char *struct_name;
    size_t byte_size;
    size_t alignment;
    const memdev_field *fields;
    size_t field_count;
    memdev_field_coverage coverage;
} memdev_layout;

/* Matching pointers preserves member qualifiers: volatile/atomic members, arrays
 * and pointers are unsupported. Neither _Generic nor these sizeof/offsetof
 * expressions evaluates an object. A union tag or bitfield does not compile. */
#define MEMDEV_SCALAR_FOR(tag, member) _Generic(&((struct tag *)0)->member, \
    uint8_t *: MEMDEV_U8, const uint8_t *: MEMDEV_U8, \
    int8_t *: MEMDEV_I8, const int8_t *: MEMDEV_I8, \
    uint16_t *: MEMDEV_U16, const uint16_t *: MEMDEV_U16, \
    int16_t *: MEMDEV_I16, const int16_t *: MEMDEV_I16, \
    uint32_t *: MEMDEV_U32, const uint32_t *: MEMDEV_U32, \
    int32_t *: MEMDEV_I32, const int32_t *: MEMDEV_I32, \
    uint64_t *: MEMDEV_U64, const uint64_t *: MEMDEV_U64, \
    int64_t *: MEMDEV_I64, const int64_t *: MEMDEV_I64, \
    default: MEMDEV_SCALAR_UNSUPPORTED)

#define MEMDEV_STRINGIFY_INNER(value) #value
#define MEMDEV_STRINGIFY(value) MEMDEV_STRINGIFY_INNER(value)
#define MEMDEV_FIELD(tag, member) { MEMDEV_STRINGIFY(member), \
    offsetof(struct tag, member), sizeof(((struct tag *)0)->member), MEMDEV_SCALAR_FOR(tag, member) }
/* fields_array must be an actual array, in compiler offset order. Complete
 * coverage is a caller assertion that every member of the struct is listed. */
#define MEMDEV_LAYOUT(tag, id, fields_array, field_coverage) { \
    (id), MEMDEV_STRINGIFY(tag), sizeof(struct tag), _Alignof(struct tag), \
    (fields_array), sizeof(fields_array) / sizeof((fields_array)[0]), (field_coverage) }

memdev_endianness memdev_native_endianness(void);
size_t memdev_scalar_byte_width(memdev_scalar_kind kind);
bool memdev_scalar_is_signed(memdev_scalar_kind kind);
memdev_status memdev_validate_layout(const memdev_layout *layout);
const char *memdev_status_string(memdev_status status);

/* Write one bounded CLayout JSON payload plus LF. Invalid metadata produces no
 * output. The runner supplies its independently computed binary/build identity
 * and wraps this native payload with source/run/process provenance. */
memdev_status memdev_write_layout(FILE *output, const memdev_layout *layout,
                                  const char *build_fingerprint);

/* Each index selects a whole registered live initialized scalar. Indices must
 * be strictly increasing. The object and descriptor storage must remain valid
 * and stable throughout this synchronous call. No address is read later.
 * All metadata/ranges/output capacity are checked before copying any object byte
 * or writing. Initialization and actual live object extent are caller assertions.
 * object_label uses non-space printable ASCII (at most MEMDEV_MAX_NAME_BYTES).
 * Optional addresses describe only this process's virtual address space. */
memdev_status memdev_write_field_bytes(FILE *output, const memdev_layout *layout,
    const void *object, size_t object_bytes, const size_t *selected_fields,
    size_t selected_count, const char *object_label, bool include_process_address);

#endif
