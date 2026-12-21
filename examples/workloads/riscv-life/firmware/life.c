/* Functional demo ABI v1. Every cell update is executed as RV32I instructions.
 * SRAM offsets are separate from the chip's host/CPU control register ABI.
 * 0x5000 current tile (64), 0x5100 halo (100), 0x5200 config (16),
 * 0x5400 next tile (64), 0x7000 output (16), stack above 0x7800.
 * Host snapshots/exchanges all halos before launching a generation. */
typedef unsigned int u32;
typedef unsigned char u8;
#define ABI_MAGIC 0x52544c31u
#define BANK_BYTES 32768u
int main(void) {
    u32 id = *(volatile u32 *)0x10000010u;
    u32 base = id << 15;
    volatile u32 *config = (volatile u32 *)(base + 0x5200u);
    volatile u32 *output = (volatile u32 *)(base + 0x7000u);
    volatile u8 *current = (volatile u8 *)(base + 0x5000u);
    volatile u8 *halo = (volatile u8 *)(base + 0x5100u);
    volatile u8 *next = (volatile u8 *)(base + 0x5400u);
    u32 width = config[1], height = config[2], generation = config[3];
    if (config[0] != ABI_MAGIC || !width || width > 8 || !height || height > 8)
        return 1;
    if (!generation || generation != output[1] + 1u ||
        (generation > 1u && output[0] != ABI_MAGIC))
        return 2;
    u32 stride = width + 2u, row = stride;
    u32 index = 0, population = 0;
    for (u32 y = 0; y < height; ++y, row += stride) {
        for (u32 x = 0; x < width; ++x, ++index) {
            u32 p = row + x + 1u;
            u32 sum = halo[p-stride-1] + halo[p-stride] + halo[p-stride+1]
                    + halo[p-1] + halo[p+1]
                    + halo[p+stride-1] + halo[p+stride] + halo[p+stride+1];
            u8 alive = (sum == 3u || (sum == 2u && halo[p] != 0));
            next[index] = alive;
            population += alive;
        }
    }
    for (u32 i = 0; i < index; ++i) current[i] = next[i];
    output[0] = ABI_MAGIC;
    output[1] = generation;
    output[2] = population;
    output[3] = index;
    return 0;
}
