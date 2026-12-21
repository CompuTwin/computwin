#include "writer.h"

#include <stdarg.h>

static bool first_identifier_byte(unsigned char c) {
    return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c == '_';
}

bool memdev_valid_name(const char *text, bool c_identifier) {
    if (!text || !text[0]) return false;
    for (size_t i = 0; i <= MEMDEV_MAX_NAME_BYTES; ++i) {
        const unsigned char c = (unsigned char)text[i];
        if (c == 0) return true;
        if (i == MEMDEV_MAX_NAME_BYTES) return false;
        if (c_identifier) {
            if (!first_identifier_byte(c) && !(i > 0 && c >= '0' && c <= '9')) return false;
        } else if (c < 0x21 || c > 0x7e) return false;
    }
    return false;
}

void memdev_json_append(memdev_json_writer *writer, const char *format, ...) {
    if (writer->failed) return;
    va_list args;
    va_start(args, format);
    const int count = writer->bytes
        ? vsnprintf(writer->bytes + writer->used, writer->capacity - writer->used, format, args)
        : vsnprintf(NULL, 0, format, args);
    va_end(args);
    if (count < 0 || (size_t)count >= writer->capacity - writer->used) writer->failed = true;
    else writer->used += (size_t)count;
}

/* Callers validate bounded ASCII names first. Never use caller text as format. */
void memdev_json_string(memdev_json_writer *writer, const char *text) {
    memdev_json_append(writer, "\"");
    for (const char *p = text; *p; ++p) {
        if (*p == '"' || *p == '\\') memdev_json_append(writer, "\\");
        memdev_json_append(writer, "%c", *p);
    }
    memdev_json_append(writer, "\"");
}

memdev_status memdev_json_finish(FILE *output, const memdev_json_writer *writer) {
    if (writer->failed) return MEMDEV_OUTPUT_TOO_LARGE;
    if (fwrite(writer->bytes, 1, writer->used, output) != writer->used || fflush(output) != 0) return MEMDEV_IO_ERROR;
    return MEMDEV_OK;
}
