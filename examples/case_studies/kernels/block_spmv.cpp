// Multiple RHSs reuse the actual upstream-generated matrix in one coefficient pass.
#include "ComputeSPMV_ref.hpp"
#include "GenerateProblem_ref.hpp"
#include "SetupHalo_ref.hpp"
#include <array>
#include <chrono>
#include <cstring>
#include <iostream>
#include <stdexcept>
#include <vector>

using Clock = std::chrono::steady_clock;

template<int RHS>
static void block_spmv_fixed(const SparseMatrix& matrix, const std::vector<double>& x,
                             std::vector<double>& y) {
  for (int row = 0; row < matrix.localNumberOfRows; ++row) {
    std::array<double, RHS> sums{};
    for (int entry = 0; entry < matrix.nonzerosInRow[row]; ++entry) {
      const int col = matrix.mtxIndL[row][entry];
      const double coefficient = matrix.matrixValues[row][entry];
      for (int rhs = 0; rhs < RHS; ++rhs)
        sums[rhs] += coefficient * x[col * RHS + rhs];
    }
    for (int rhs = 0; rhs < RHS; ++rhs) y[row * RHS + rhs] = sums[rhs];
  }
}

static void block_spmv(const SparseMatrix& matrix, const std::vector<double>& x,
                       std::vector<double>& y, int vectors) {
  if (vectors == 1) {
    Vector input{matrix.localNumberOfRows, const_cast<double*>(x.data()), nullptr};
    Vector output{matrix.localNumberOfRows, y.data(), nullptr};
    if (ComputeSPMV_ref(matrix, input, output)) throw std::runtime_error("Reference SpMV failed");
    return;
  }
  if (vectors == 2) { block_spmv_fixed<2>(matrix, x, y); return; }
  if (vectors == 4) { block_spmv_fixed<4>(matrix, x, y); return; }
  if (vectors == 8) { block_spmv_fixed<8>(matrix, x, y); return; }
  for (int row = 0; row < matrix.localNumberOfRows; ++row) {
    for (int rhs = 0; rhs < vectors; ++rhs) y[row * vectors + rhs] = 0.0;
    for (int entry = 0; entry < matrix.nonzerosInRow[row]; ++entry) {
      const int col = matrix.mtxIndL[row][entry];
      const double coefficient = matrix.matrixValues[row][entry];
      for (int rhs = 0; rhs < vectors; ++rhs)
        y[row * vectors + rhs] += coefficient * x[col * vectors + rhs];
    }
  }
}

int main(int argc, char** argv) {
  try {
    if (argc != 6) throw std::runtime_error("usage: block_spmv nx ny nz rhs repeats");
    const int nx = std::stoi(argv[1]), ny = std::stoi(argv[2]), nz = std::stoi(argv[3]);
    const int rhs = std::stoi(argv[4]), repeats = std::stoi(argv[5]);
    if (nx < 1 || ny < 1 || nz < 1 || rhs < 1 || repeats < 1) throw std::runtime_error("Invalid dimensions");
    auto* geom = new Geometry{};
    geom->nx = geom->gnx = nx; geom->ny = geom->gny = ny; geom->nz = geom->gnz = nz;
    geom->size = 1; geom->npx = geom->npy = geom->npz = 1;
    SparseMatrix matrix{};
    InitializeSparseMatrix(matrix, geom);
    GenerateProblem_ref(matrix, nullptr, nullptr, nullptr);
    SetupHalo_ref(matrix);
    const int rows = matrix.localNumberOfRows;
    std::vector<std::vector<double>> inputs(rhs, std::vector<double>(rows));
    std::vector<std::vector<double>> outputs(rhs, std::vector<double>(rows));
    std::vector<double> packed(rows * rhs), result(rows * rhs);
    for (int v = 0; v < rhs; ++v) for (int row = 0; row < rows; ++row)
      inputs[v][row] = static_cast<double>((row * 7 + v * 17) % 257 - 128) / 7.0;
    auto pack = [&]() { for (int row = 0; row < rows; ++row) for (int v = 0; v < rhs; ++v) packed[row * rhs + v] = inputs[v][row]; };
    auto baseline = [&]() {
      for (int v = 0; v < rhs; ++v) {
        Vector x{rows, inputs[v].data(), nullptr}, y{rows, outputs[v].data(), nullptr};
        if (ComputeSPMV_ref(matrix, x, y)) throw std::runtime_error("Reference SpMV failed");
      }
    };
    auto check = [&]() {
      for (int row = 0; row < rows; ++row) for (int v = 0; v < rhs; ++v)
        if (std::memcmp(&result[row * rhs + v], &outputs[v][row], sizeof(double)))
          throw std::runtime_error("Block and reference output bytes differ");
    };
    pack(); baseline(); block_spmv(matrix, packed, result, rhs); check();
    std::vector<double> base_times, block_times, end_to_end;
    auto time = [&](int variant) {
      const auto start = Clock::now();
      if (variant == 0) baseline();
      else { if (variant == 2) pack(); block_spmv(matrix, packed, result, rhs); }
      const double elapsed = std::chrono::duration<double>(Clock::now() - start).count();
      check();
      return elapsed;
    };
    for (int i = 0; i < repeats; ++i) {
      if (i % 2) { block_times.push_back(time(1)); base_times.push_back(time(0)); }
      else { base_times.push_back(time(0)); block_times.push_back(time(1)); }
      end_to_end.push_back(time(2));
    }
    const long long nnz = matrix.localNumberOfNonzeros;
    std::cout << "{\"status\":\"passed\",\"rows\":" << rows << ",\"nnz\":" << nnz
      << ",\"selected_kernel\":\"" << (rhs == 1 ? "upstream single-RHS" : "block SpMV") << "\""
      << ",\"rhs\":" << rhs << ",\"bitwise_equal\":true,\"baseline_matrix_logical_bytes\":" << nnz * 12 * rhs
      << ",\"optimized_matrix_logical_bytes\":" << nnz * 12 << ",\"baseline_seconds\":[";
    for (size_t i = 0; i < base_times.size(); ++i) std::cout << (i ? "," : "") << base_times[i];
    std::cout << "],\"optimized_seconds\":[";
    for (size_t i = 0; i < block_times.size(); ++i) std::cout << (i ? "," : "") << block_times[i];
    std::cout << "],\"pack_and_kernel_seconds\":[";
    for (size_t i = 0; i < end_to_end.size(); ++i) std::cout << (i ? "," : "") << end_to_end[i];
    std::cout << "]}\n";
    DeleteMatrix(matrix);
  } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}
