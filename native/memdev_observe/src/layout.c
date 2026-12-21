#include "memdev_observe.h"

#include "writer.h"
#include <stdlib.h>
#include <string.h>

static bool byte_order_matches(const unsigned char *bytes, size_t size, bool little) {
    for (size_t i = 0; i < size; ++i) {
        if (bytes[i] != (unsigned char)(little ? size - i : i + 1)) return false;
    }
    return true;
}

memdev_endianness memdev_native_endianness(void) {
    const uint16_t small = UINT16_C(0x0102);
    const uint32_t medium = UINT32_C(0x01020304);
    const uint64_t large = UINT64_C(0x0102030405060708);
    unsigned char a[sizeof small], b[sizeof medium], c[sizeof large];
    memcpy(a, &small, sizeof a);
    memcpy(b, &medium, sizeof b);
    memcpy(c, &large, sizeof c);
    if (byte_order_matches(a, sizeof a, true) && byte_order_matches(b, sizeof b, true) && byte_order_matches(c, sizeof c, true)) return MEMDEV_LITTLE_ENDIAN;
    if (byte_order_matches(a, sizeof a, false) && byte_order_matches(b, sizeof b, false) && byte_order_matches(c, sizeof c, false)) return MEMDEV_BIG_ENDIAN;
    return MEMDEV_ENDIAN_UNSUPPORTED;
}

size_t memdev_scalar_byte_width(memdev_scalar_kind kind) {
    switch (kind) {
        case MEMDEV_U8: return sizeof(uint8_t);
        case MEMDEV_I8: return sizeof(int8_t);
        case MEMDEV_U16: return sizeof(uint16_t);
        case MEMDEV_I16: return sizeof(int16_t);
        case MEMDEV_U32: return sizeof(uint32_t);
        case MEMDEV_I32: return sizeof(int32_t);
        case MEMDEV_U64: return sizeof(uint64_t);
        case MEMDEV_I64: return sizeof(int64_t);
        default: return 0;
    }
}

bool memdev_scalar_is_signed(memdev_scalar_kind kind) {
    return kind == MEMDEV_I8 || kind == MEMDEV_I16 || kind == MEMDEV_I32 || kind == MEMDEV_I64;
}

memdev_status memdev_validate_layout(const memdev_layout *layout) {
    if (!layout) return MEMDEV_INVALID_ARGUMENT;
    if (layout->field_count > MEMDEV_MAX_FIELDS) return MEMDEV_TOO_MANY_FIELDS;
    if (!layout->fields || layout->field_count == 0 || !memdev_valid_name(layout->layout_id, false) || !memdev_valid_name(layout->struct_name, true)) return MEMDEV_INVALID_LAYOUT;
    if (layout->byte_size == 0 || layout->alignment == 0 || (layout->alignment & (layout->alignment - 1)) != 0 || layout->byte_size % layout->alignment != 0) return MEMDEV_INVALID_LAYOUT;
    if (layout->coverage != MEMDEV_FIELDS_COMPLETE && layout->coverage != MEMDEV_FIELDS_PARTIAL) return MEMDEV_INVALID_LAYOUT;
    if (memdev_native_endianness() == MEMDEV_ENDIAN_UNSUPPORTED) return MEMDEV_UNSUPPORTED_PLATFORM;
    size_t previous_end = 0;
    for (size_t i = 0; i < layout->field_count; ++i) {
        const memdev_field *field = &layout->fields[i];
        const size_t width = memdev_scalar_byte_width(field->scalar);
        if (!width) return MEMDEV_UNSUPPORTED_SCALAR;
        if (!memdev_valid_name(field->name, true) || field->byte_width != width) return MEMDEV_INVALID_FIELD;
        if (field->offset > layout->byte_size || width > layout->byte_size - field->offset || field->offset < previous_end) return MEMDEV_INVALID_FIELD;
        for (size_t j = 0; j < i; ++j) if (strcmp(field->name, layout->fields[j].name) == 0) return MEMDEV_INVALID_FIELD;
        previous_end = field->offset + width;
    }
    if (layout->coverage == MEMDEV_FIELDS_COMPLETE && layout->fields[0].offset != 0) return MEMDEV_INVALID_LAYOUT;
    return MEMDEV_OK;
}

const char *memdev_status_string(memdev_status status) {
    switch (status) {
        case MEMDEV_OK: return "ok";
        case MEMDEV_INVALID_ARGUMENT: return "invalid argument";
        case MEMDEV_UNSUPPORTED_PLATFORM: return "unsupported integer representation";
        case MEMDEV_INVALID_LAYOUT: return "invalid layout";
        case MEMDEV_INVALID_FIELD: return "invalid field descriptor";
        case MEMDEV_UNSUPPORTED_SCALAR: return "unsupported scalar type";
        case MEMDEV_TOO_MANY_FIELDS: return "too many fields";
        case MEMDEV_INVALID_SELECTION: return "invalid selected fields";
        case MEMDEV_OUTPUT_TOO_LARGE: return "observation payload too large";
        case MEMDEV_IO_ERROR: return "observation output failed";
        default: return "unknown status";
    }
}

static bool valid_fingerprint(const char *text) {
    const char prefix[] = "sha256:";
    if (!text) return false;
    for (size_t i = 0; i < sizeof prefix - 1; ++i) if (text[i] != prefix[i]) return false;
    for (size_t i = sizeof prefix - 1; i < 71; ++i) {
        if (!((text[i] >= '0' && text[i] <= '9') || (text[i] >= 'a' && text[i] <= 'f'))) return false;
    }
    return text[71] == '\0';
}

static void format_layout(memdev_json_writer *writer, const memdev_layout *layout, const char *build_fingerprint) {
    memdev_json_append(writer, "{\"kind\":\"c_layout\",\"version\":1,\"layout_id\":");
    memdev_json_string(writer, layout->layout_id);
    memdev_json_append(writer, ",\"struct_name\":");
    memdev_json_string(writer, layout->struct_name);
    memdev_json_append(writer, ",\"byte_size\":\"%zu\",\"alignment\":\"%zu\",\"char_bit\":%d,\"endianness\":\"%s\",\"build_fingerprint\":\"%s\",\"field_coverage\":\"%s\",\"fields\":[",
        layout->byte_size, layout->alignment, CHAR_BIT,
        memdev_native_endianness() == MEMDEV_LITTLE_ENDIAN ? "little" : "big", build_fingerprint,
        layout->coverage == MEMDEV_FIELDS_COMPLETE ? "complete" : "partial");
    for (size_t i = 0; i < layout->field_count; ++i) {
        const memdev_field *field = &layout->fields[i];
        memdev_json_append(writer, "%s{\"name\":", i ? "," : "");
        memdev_json_string(writer, field->name);
        memdev_json_append(writer, ",\"offset\":\"%zu\",\"byte_width\":\"%zu\",\"scalar\":{\"kind\":\"integer\",\"signedness\":\"%s\",\"bit_width\":%zu}}",
            field->offset, field->byte_width, memdev_scalar_is_signed(field->scalar) ? "signed" : "unsigned", field->byte_width * CHAR_BIT);
    }
    memdev_json_append(writer, "]}\n");
}

memdev_status memdev_write_layout(FILE *output, const memdev_layout *layout, const char *build_fingerprint) {
    if (!output || !valid_fingerprint(build_fingerprint)) return MEMDEV_INVALID_ARGUMENT;
    const memdev_status valid = memdev_validate_layout(layout);
    if (valid != MEMDEV_OK) return valid;
    memdev_json_writer sizing = {NULL, MEMDEV_MAX_PAYLOAD_BYTES, 0, false};
    format_layout(&sizing, layout, build_fingerprint);
    if (sizing.failed) return MEMDEV_OUTPUT_TOO_LARGE;

    const size_t payload_capacity = sizing.used + 1u;
    char *bytes = malloc(payload_capacity);
    if (!bytes) return MEMDEV_IO_ERROR;
    memdev_json_writer writer = {bytes, payload_capacity, 0, false};
    format_layout(&writer, layout, build_fingerprint);
    const memdev_status status = memdev_json_finish(output, &writer);
    free(bytes);
    return status;
}
