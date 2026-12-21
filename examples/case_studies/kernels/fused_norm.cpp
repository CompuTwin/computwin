// Independent fused operation. Upstream HPCG reference routines remain unchanged.
#include "ComputeWAXPBY_ref.hpp"
#include "ComputeDotProduct_ref.hpp"
#include <algorithm>
#include <chrono>
#include <cstring>
#include <iostream>
#include <stdexcept>
#include <vector>

using Clock = std::chrono::steady_clock;

static double fused(double* residual, const double* product, int count,
                    double beta, bool need_norm) {
  double sum = 0.0;
  for (int i = 0; i < count; ++i) {
    const double value = residual[i] + beta * product[i];
    residual[i] = value;
    if (need_norm) sum += value * value;
  }
  return sum;
}

int main(int argc, char** argv) {
  try {
    if (argc != 5) throw std::runtime_error("usage: fused_norm items domains need_norm repeats");
    const int items = std::stoi(argv[1]), domains = std::stoi(argv[2]);
    const bool need_norm = std::stoi(argv[3]) != 0;
    const int repeats = std::stoi(argv[4]);
    if (items < 0 || domains < 1 || repeats < 1) throw std::runtime_error("Invalid shape");
    std::vector<double> initial(items), product(items), residual(items), expected(items);
    for (int i = 0; i < items; ++i) {
      initial[i] = static_cast<double>(i % 127 - 63) / 11.0;
      product[i] = static_cast<double>(i % 61 - 30) / 7.0;
    }
    auto execute = [&](bool combine) {
      double global_norm = 0.0;
      for (int domain = 0; domain < domains; ++domain) {
        const int start = static_cast<long long>(items) * domain / domains;
        const int stop = static_cast<long long>(items) * (domain + 1) / domains;
        const int count = stop - start;
        if (combine && need_norm) {
          global_norm += fused(residual.data() + start, product.data() + start,
                               count, -0.125, need_norm);
        } else {
          Vector r{count, residual.data() + start, nullptr};
          Vector p{count, product.data() + start, nullptr};
          if (ComputeWAXPBY_ref(count, 1.0, r, -0.125, p, r))
            throw std::runtime_error("Reference update failed");
          if (need_norm) {
            double norm = 0.0, allreduce_time = 0.0;
            if (ComputeDotProduct_ref(count, r, r, norm, allreduce_time))
              throw std::runtime_error("Reference norm failed");
            global_norm += norm;
          }
        }
      }
      return global_norm;
    };
    residual = initial;
    const double before = execute(false);
    expected = residual;
    residual = initial;
    const double after = execute(true);
    if (before != after || std::memcmp(expected.data(), residual.data(), items * sizeof(double)))
      throw std::runtime_error("Reference and fused results differ");
    std::vector<double> baseline, optimized;
    auto measure = [&](bool combine) {
      // Reset input outside the measured operation; memory is preallocated.
      residual = initial;
      const auto start = Clock::now();
      const double value = execute(combine);
      const double elapsed = std::chrono::duration<double>(Clock::now() - start).count();
      if (value != before) throw std::runtime_error("Repeated result differs");
      return elapsed;
    };
    measure(false); measure(true);
    for (int i = 0; i < repeats; ++i) {
      if (i % 2) { optimized.push_back(measure(true)); baseline.push_back(measure(false)); }
      else { baseline.push_back(measure(false)); optimized.push_back(measure(true)); }
    }
    std::cout << "{\"status\":\"passed\",\"items\":" << items
      << ",\"domains\":" << domains << ",\"need_norm\":" << (need_norm ? "true" : "false")
      << ",\"bitwise_equal\":true,\"norm\":" << before
      << ",\"baseline_logical_bytes\":" << static_cast<long long>(items) * (need_norm ? 32 : 24)
      << ",\"optimized_logical_bytes\":" << static_cast<long long>(items) * 24
      << ",\"baseline_seconds\":[";
    for (size_t i = 0; i < baseline.size(); ++i) std::cout << (i ? "," : "") << baseline[i];
    std::cout << "],\"optimized_seconds\":[";
    for (size_t i = 0; i < optimized.size(); ++i) std::cout << (i ? "," : "") << optimized[i];
    std::cout << "]}\n";
  } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}
