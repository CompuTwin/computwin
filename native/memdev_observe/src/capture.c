#include "memdev_observe.h"
#include "writer.h"

#include <inttypes.h>
#include <stdlib.h>
#include <string.h>

static void format_field_bytes(memdev_json_writer *writer, const memdev_layout *layout,
    const void *object, const size_t *selected_fields, size_t selected_count,
    const char *object_label, bool include_process_address, size_t *hex_offsets) {
    memdev_json_append(writer, "{\"kind\":\"c_field_bytes\",\"version\":1,\"layout_id\":");
    memdev_json_string(writer, layout->layout_id);
    memdev_json_append(writer, ",\"object_label\":");
    memdev_json_string(writer, object_label);
#if defined(UINTPTR_MAX) && UINTPTR_MAX <= UINT64_MAX
    if (include_process_address) memdev_json_append(writer,
        ",\"process_address\":{\"space\":\"process_virtual\",\"hex\":\"0x%" PRIxPTR "\"}", (uintptr_t)object);
#else
    (void)object;
    (void)include_process_address;
#endif
    memdev_json_append(writer, ",\"ranges\":[");
    for (size_t i = 0; i < selected_count; ++i) {
        const memdev_field *field = &layout->fields[selected_fields[i]];
        memdev_json_append(writer, "%s{\"field\":", i ? "," : "");
        memdev_json_string(writer, field->name);
        memdev_json_append(writer, ",\"offset\":\"%zu\",\"byte_width\":\"%zu\",\"hex\":\"", field->offset, field->byte_width);
        if (hex_offsets) hex_offsets[i] = writer->used;
        for (size_t j = 0; j < field->byte_width; ++j) memdev_json_append(writer, "00");
        memdev_json_append(writer, "\"}");
    }
    memdev_json_append(writer, "]}\n");
}

memdev_status memdev_write_field_bytes(FILE *output, const memdev_layout *layout,
    const void *object, size_t object_bytes, const size_t *selected_fields,
    size_t selected_count, const char *object_label, bool include_process_address) {
    if (!output || !object || !selected_fields || !memdev_valid_name(object_label, false)) return MEMDEV_INVALID_ARGUMENT;
    const memdev_status valid = memdev_validate_layout(layout);
    if (valid != MEMDEV_OK) return valid;
    if (object_bytes < layout->byte_size) return MEMDEV_INVALID_ARGUMENT;
    if (selected_count == 0 || selected_count > layout->field_count) return MEMDEV_INVALID_SELECTION;

    /* Finish validation of the entire selection before accessing any object
     * byte, even if only the last selected index is invalid. */
    size_t total = 0;
    for (size_t i = 0; i < selected_count; ++i) {
        const size_t index = selected_fields[i];
        if (index >= layout->field_count || (i && index <= selected_fields[i - 1])) return MEMDEV_INVALID_SELECTION;
        const memdev_field *field = &layout->fields[index];
        if (field->offset > object_bytes || field->byte_width > object_bytes - field->offset) return MEMDEV_INVALID_FIELD;
        if (field->byte_width > MEMDEV_MAX_SAMPLE_BYTES - total) return MEMDEV_OUTPUT_TOO_LARGE;
        total += field->byte_width;
    }
#if !defined(UINTPTR_MAX) || UINTPTR_MAX > UINT64_MAX
    if (include_process_address) return MEMDEV_UNSUPPORTED_PLATFORM;
#endif

    /* Reserve every hex range in a complete bounded JSON payload first. An
     * output-size rejection therefore also happens before an object read. */
    memdev_json_writer sizing = {NULL, MEMDEV_MAX_PAYLOAD_BYTES, 0, false};
    format_field_bytes(&sizing, layout, object, selected_fields, selected_count, object_label, include_process_address, NULL);
    if (sizing.failed) return MEMDEV_OUTPUT_TOO_LARGE;

    const size_t payload_capacity = sizing.used + 1u;
    const size_t offsets_bytes = selected_count ? selected_count * sizeof(size_t) : 1u;
    char *bytes = malloc(payload_capacity);
    size_t *hex_offsets = malloc(offsets_bytes);
    if (!bytes || !hex_offsets) {
        free(hex_offsets);
        free(bytes);
        return MEMDEV_IO_ERROR;
    }

    memdev_json_writer writer = {bytes, payload_capacity, 0, false};
    format_field_bytes(&writer, layout, object, selected_fields, selected_count, object_label, include_process_address, hex_offsets);
    if (writer.failed) {
        free(hex_offsets);
        free(bytes);
        return MEMDEV_OUTPUT_TOO_LARGE;
    }

    static const char hex[] = "0123456789abcdef";
    for (size_t i = 0; i < selected_count; ++i) {
        const memdev_field *field = &layout->fields[selected_fields[i]];
        unsigned char sample[sizeof(uint64_t)];
        /* Only this whole selected scalar is copied. Never copy sizeof(struct)
         * or a span between selected members: either can include unavailable bytes. */
        memcpy(sample, (const unsigned char *)object + field->offset, field->byte_width);
        for (size_t j = 0; j < field->byte_width; ++j) {
            bytes[hex_offsets[i] + j * 2] = hex[sample[j] >> 4];
            bytes[hex_offsets[i] + j * 2 + 1] = hex[sample[j] & 15u];
        }
    }
    const memdev_status status = memdev_json_finish(output, &writer);
    free(hex_offsets);
    free(bytes);
    return status;
}
