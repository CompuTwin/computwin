#include "memdev_observe.h"
struct Bits { unsigned int value : 3; };
static const memdev_field fields[] = { MEMDEV_FIELD(Bits, value) };
int main(void) { return fields[0].offset != 0; }
