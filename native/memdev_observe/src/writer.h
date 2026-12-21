#ifndef MEMDEV_OBSERVE_WRITER_H
#define MEMDEV_OBSERVE_WRITER_H

/* Private helpers; not part of the installed observation API. */
#include "memdev_observe.h"

typedef struct memdev_json_writer {
    char *bytes;
    size_t capacity;
    size_t used;
    bool failed;
} memdev_json_writer;

bool memdev_valid_name(const char *text, bool c_identifier);
void memdev_json_append(memdev_json_writer *writer, const char *format, ...);
void memdev_json_string(memdev_json_writer *writer, const char *text);
memdev_status memdev_json_finish(FILE *output, const memdev_json_writer *writer);

#endif
