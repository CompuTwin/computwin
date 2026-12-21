#include "memdev_observe.h"
union Variant { uint32_t value; uint16_t small; };
static const memdev_field fields[] = { MEMDEV_FIELD(Variant, value) };
int main(void) { return fields[0].offset != 0; }
