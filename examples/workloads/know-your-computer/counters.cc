// Build via run.py. Both loops do exactly one relaxed increment per operation.
#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <thread>

using Counter = std::atomic<std::uint64_t>;
constexpr std::size_t line = TARGET_LINE_BYTES;
constexpr int workers = 8, rounds = 12;
constexpr std::uint64_t iterations = 1'000'000;
struct Packed { Counter value{0}; };
struct alignas(line) Separate { Counter value{0}; };
static_assert(Counter::is_always_lock_free && sizeof(Packed) == 8);
static_assert(sizeof(Separate) == line && sizeof(Packed) * workers <= line);

template <typename Slot>
double measure() {
    alignas(line) std::array<Slot, workers> slots{};
    std::atomic<int> ready{0}, done{0};
    std::atomic<bool> start{false};
    std::array<std::thread, workers> threads;
    for (int w = 0; w < workers; ++w) {
        threads[w] = std::thread([&, w] {
            ready.fetch_add(1);
            while (!start.load(std::memory_order_acquire)) std::this_thread::yield();
            for (std::uint64_t i = 0; i < iterations; ++i)
                slots[w].value.fetch_add(1, std::memory_order_relaxed);
            done.fetch_add(1);
        });
    }
    while (ready.load() != workers) std::this_thread::yield();
    auto before = std::chrono::steady_clock::now();
    start.store(true, std::memory_order_release);
    while (done.load() != workers) std::this_thread::yield();
    auto after = std::chrono::steady_clock::now();
    for (auto &worker : threads) worker.join();
    for (const auto &slot : slots)
        if (slot.value.load() != iterations) std::abort();
    return std::chrono::duration<double, std::milli>(after - before).count();
}

int main() {
    // One untimed pair for warm-up. Then alternate the order to balance drift.
    measure<Packed>();
    measure<Separate>();
    std::puts("round,first,updates,packed_bytes,separate_bytes,packed_ms,separate_ms");
    for (int r = 0; r < rounds; ++r) {
        double packed, separate;
        if (r % 2 == 0) {
            packed = measure<Packed>();
            separate = measure<Separate>();
        } else {
            separate = measure<Separate>();
            packed = measure<Packed>();
        }
        std::printf("%d,%s,%llu,%zu,%zu,%.6f,%.6f\n", r, r % 2 ? "separate" : "packed",
                    static_cast<unsigned long long>(iterations * workers),
                    workers * sizeof(Packed), workers * sizeof(Separate), packed, separate);
    }
}
