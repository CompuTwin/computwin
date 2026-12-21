/* Read configured mappings. Inspection never claims numerical execution,
   device assignment, OS binding or target performance. */
#include <mpi.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "vendor/yyjson/yyjson.h"

typedef yyjson_val Json;

_Noreturn static void die(const char *message) {
  fprintf(stderr, "%s\n", message);
  MPI_Abort(MPI_COMM_WORLD, 1);
  exit(EXIT_FAILURE);
}

static void *array_storage(size_t count, size_t width) {
  if (width && count > SIZE_MAX / width) die("Array size exceeds integer representation");
  if (!count) return NULL;
  void *storage = calloc(count, width);
  if (!storage) die("Could not allocate mapping or numerical storage");
  return storage;
}

static long product(long left, long right) {
  if (left < 0 || right < 0 || (right && left > LONG_MAX / right))
    die("Grid or numerical size exceeds integer representation");
  return left * right;
}

static Json *object_get(Json *object, const char *key) {
  if (!yyjson_is_obj(object)) die("Mapping field must be an object");
  Json *found = NULL, *name, *value;
  size_t index, count, length = strlen(key);
  yyjson_obj_foreach(object, index, count, name, value) {
    if (yyjson_get_len(name) == length && memcmp(yyjson_get_str(name), key, length) == 0) {
      if (found) die("Mapping repeats a required object field");
      found = value;
    }
  }
  if (!found) die("Mapping is missing a required field");
  return found;
}

static long long json_long(Json *value) {
  if (!yyjson_is_int(value)) die("Mapping field must be an integer");
  if (yyjson_is_uint(value) && yyjson_get_uint(value) > LLONG_MAX)
    die("Mapping integer is outside the supported numeric representation");
  return yyjson_get_sint(value);
}

static int json_int(Json *value) {
  long long number = json_long(value);
  if (number < INT_MIN || number > INT_MAX) die("Mapping integer is outside the MPI integer representation");
  return (int)number;
}

static int array_count(Json *array) {
  if (!yyjson_is_arr(array)) die("Mapping field must be an array");
  size_t count = yyjson_arr_size(array);
  if (count > INT_MAX) die("Mapping array is outside the MPI integer representation");
  return (int)count;
}

static void read_ints(Json *array, int *dest, int count) {
  if (array_count(array) != count) die("Mapping array has the wrong length");
  Json *value;
  size_t index, length;
  yyjson_arr_foreach(array, index, length, value) dest[index] = json_int(value);
}

static int *read_peers(Json *array, int ranks, int self, int *count) {
  *count = array_count(array);
  int *values = array_storage((size_t)*count, sizeof(*values));
  unsigned char *seen = array_storage((size_t)ranks, sizeof(*seen));
  read_ints(array, values, *count);
  for (int index = 0; index < *count; index++) {
    int peer = values[index];
    if (peer < 0 || peer >= ranks || peer == self || seen[peer])
      die("Mapping peers must be distinct other mapped ranks");
    seen[peer] = 1;
  }
  free(seen);
  return values;
}

static Json *identity(Json *value) {
  if (!yyjson_is_str(value) || yyjson_get_len(value) == 0)
    die("Configured identity must be a nonempty JSON string");
  return value; /* Borrow the full string, including its length, from the document. */
}

static void print_json(Json *value) {
  size_t length = 0;
  char *text = yyjson_val_write(value, 0, &length);
  if (!text) die("Could not serialize the mapping report");
  if (fwrite(text, 1, length, stdout) != length) die("Could not write the mapping report");
  free(text);
}

static void report_inspection(Json *root, int ranks, int self) {
  if (self != 0) return;
  printf("{\"status\":\"inspected\",\"execution\":\"not_performed\",\"rank_count\":%d,\"mapping_format\":", ranks);
  print_json(object_get(root, "format"));
  printf(",\"ranks\":");
  print_json(object_get(root, "ranks"));
  printf("}\n");
}

typedef struct {
  int *partners, partner_count;
  int *peers, peer_count;
  Json *domain, *socket;
} RankRow;

typedef struct {
  int local[3], grid[3], ranks;
  int *baseline_assignment, *optimized_assignment;
  RankRow *rows;
} StencilMapping;

typedef struct {
  long x0, x1, y0, y1, z0, z1;
} Block;

static void rank_block(int rank, const int grid[3], const int local[3], Block *block) {
  int px = grid[0], py = grid[1];
  int rx = rank % px;
  int ry = (rank / px) % py;
  int rz = rank / (px * py);
  block->x0 = (long)rx * local[0];
  block->x1 = block->x0 + local[0];
  block->y0 = (long)ry * local[1];
  block->y1 = block->y0 + local[1];
  block->z0 = (long)rz * local[2];
  block->z1 = block->z0 + local[2];
}

static int chebyshev_to_block(long x, long y, long z, const Block *block) {
  long dx = x < block->x0 ? block->x0 - x : (x >= block->x1 ? x - (block->x1 - 1) : 0);
  long dy = y < block->y0 ? block->y0 - y : (y >= block->y1 ? y - (block->y1 - 1) : 0);
  long dz = z < block->z0 ? block->z0 - z : (z >= block->z1 ? z - (block->z1 - 1) : 0);
  long distance = dx > dy ? dx : dy;
  if (dz > distance) distance = dz;
  return (int)distance;
}

static int owner_of(long x, long y, long z, const int local[3], const int grid[3]) {
  return (int)(x / local[0]) + grid[0] * ((int)(y / local[1]) + grid[1] * (int)(z / local[2]));
}

static long gindex(long x, long y, long z, long gx, long gy) {
  return x + gx * (y + gy * z);
}

static double field_value(long index, long total, int cse) {
  if (cse == 0) return 1.0;
  if (cse == 1) return (double)((((index % 251) * 17 + 3) % 251) - 125) / 8.0;
  return index == total / 2 ? 1.0 : 0.0;
}

static int contains_sorted(const int *values, int count, int needle) {
  for (int index = 0; index < count; index++) if (values[index] == needle) return 1;
  return 0;
}

static int cmp_long(const void *left, const void *right) {
  long a = *(const long *)left, b = *(const long *)right;
  return (a > b) - (a < b);
}

static long long cross_socket_bytes(const int grid[3], const int local[3], const int *assignment, int ranks) {
  long long bytes = 0;
  for (int sender = 0; sender < ranks; sender++) {
    int sx = sender % grid[0];
    int sy = (sender / grid[0]) % grid[1];
    int sz = sender / (grid[0] * grid[1]);
    for (int receiver = 0; receiver < ranks; receiver++) {
      if (sender == receiver || assignment[sender] == assignment[receiver]) continue;
      int rx = receiver % grid[0];
      int ry = (receiver / grid[0]) % grid[1];
      int rz = receiver / (grid[0] * grid[1]);
      long values = 1;
      int adjacent = 1;
      int origin[3] = {sx, sy, sz}, destination[3] = {rx, ry, rz};
      for (int axis = 0; axis < 3; axis++) {
        int delta = abs(origin[axis] - destination[axis]);
        if (delta > 1) { adjacent = 0; break; }
        if (delta == 0) values = product(values, local[axis]);
      }
      if (adjacent) {
        if (values > LLONG_MAX / 8 || bytes > LLONG_MAX - values * 8)
          die("Halo byte count exceeds integer representation");
        bytes += values * 8;
      }
    }
  }
  return bytes;
}

static void report_launch_mapping(Json *root, int self, int size, int inspect) {
  Json *rows = object_get(root, "ranks");
  int count = array_count(rows);
  if (count < 1) die("Launch mapping needs at least one rank");
  typedef struct { int domain, *peers, peer_count; Json *owner, *component; } LaunchRank;
  LaunchRank *table = array_storage((size_t)count, sizeof(*table));
  unsigned char *seen = array_storage((size_t)count, sizeof(*seen));
  Json *row;
  size_t index, length;
  yyjson_arr_foreach(rows, index, length, row) {
    int rank = json_int(object_get(row, "rank"));
    if (rank < 0 || rank >= count || seen[rank]) die("Launch mapping ranks must cover every process");
    seen[rank] = 1;
    table[rank].owner = identity(object_get(row, "owner_path"));
    table[rank].component = identity(object_get(row, "component_id"));
    table[rank].domain = json_int(object_get(row, "nvlink_domain"));
    if (table[rank].domain < 0) die("NVLink domain must be nonnegative");
    table[rank].peers = read_peers(object_get(row, "shares_nvlink_domain_with"), count, rank, &table[rank].peer_count);
    Json *host = object_get(row, "host");
    if (!yyjson_is_null(host)) identity(host);
    Json *ordinal = object_get(row, "cuda_ordinal");
    if (!yyjson_is_null(ordinal) && json_int(ordinal) < 0) die("CUDA ordinal must be nonnegative or null");
  }
  for (int rank = 0; rank < count; rank++) {
    for (int other = 0; other < rank; other++)
      if (yyjson_equals(table[rank].owner, table[other].owner)
          && yyjson_equals(table[rank].component, table[other].component))
        die("Duplicate exact GPU component in launch mapping");
    int expected = 0;
    for (int other = 0; other < count; other++) if (other != rank && table[other].domain == table[rank].domain) {
      if (!contains_sorted(table[rank].peers, table[rank].peer_count, other))
        die("shares_nvlink_domain_with does not match nvlink domains");
      expected++;
    }
    if (expected != table[rank].peer_count) die("shares_nvlink_domain_with does not match nvlink domains");
  }
  for (int rank = 0; rank < count; rank++) free(table[rank].peers);
  free(table); free(seen);
  if (inspect) {
    report_inspection(root, count, self);
    return;
  }
  if (size != count) die("MPI process count must equal the mapped rank count");
  if (self == 0) {
    printf("{\"status\":\"ok\",\"device_assignment\":\"not_performed\",\"target_performance\":\"not_measured\",\"ranks\":");
    print_json(rows);
    printf("}\n");
  }
}

static StencilMapping read_stencil_mapping(Json *root) {
  StencilMapping mapping = {0};
  read_ints(object_get(root, "local_shape"), mapping.local, 3);
  read_ints(object_get(root, "process_grid"), mapping.grid, 3);
  long rank_count = 1;
  for (int axis = 0; axis < 3; axis++) {
    if (mapping.local[axis] < 1 || mapping.grid[axis] < 1) die("Positive grid dimensions are required");
    rank_count = product(rank_count, mapping.grid[axis]);
  }
  if (rank_count > INT_MAX) die("Process grid exceeds the MPI integer representation");
  int ranks = mapping.ranks = (int)rank_count;
  Json *rows = object_get(root, "ranks");
  if (array_count(rows) != ranks) die("Mapping ranks must cover the process grid");
  mapping.baseline_assignment = array_storage((size_t)ranks, sizeof(int));
  mapping.optimized_assignment = array_storage((size_t)ranks, sizeof(int));
  read_ints(object_get(object_get(root, "baseline"), "socket_assignment"), mapping.baseline_assignment, ranks);
  read_ints(object_get(object_get(root, "optimized"), "socket_assignment"), mapping.optimized_assignment, ranks);
  RankRow *table = mapping.rows = array_storage((size_t)ranks, sizeof(*table));
  unsigned char *seen = array_storage((size_t)ranks, sizeof(*seen));
  Json *row;
  size_t index, length;
  yyjson_arr_foreach(rows, index, length, row) {
    int rank = json_int(object_get(row, "rank"));
    if (rank < 0 || rank >= ranks || seen[rank]) die("Mapping ranks must be unique and cover every partition");
    seen[rank] = 1;
    table[rank].domain = identity(object_get(row, "configured_domain"));
    table[rank].socket = identity(object_get(row, "configured_socket"));
    table[rank].partners = read_peers(object_get(row, "halo_partners"), ranks, rank, &table[rank].partner_count);
    table[rank].peers = read_peers(object_get(row, "shares_socket_with"), ranks, rank, &table[rank].peer_count);
  }
  free(seen);
  for (int rank = 0; rank < ranks; rank++) {
    int peers = 0, partners = 0, baseline_members = 0, optimized_members = 0;
    int group = mapping.optimized_assignment[rank];
    if (group < 0 || mapping.baseline_assignment[rank] < 0) die("Socket assignment must be nonnegative");
    for (int other = 0; other < ranks; other++) {
      int same = yyjson_equals(table[rank].socket, table[other].socket);
      if (same != (group == mapping.optimized_assignment[other]))
        die("Optimized socket assignment disagrees with configured sockets");
      baseline_members += mapping.baseline_assignment[other] == group;
      optimized_members += mapping.optimized_assignment[other] == group;
      if (other == rank) continue;
      if (yyjson_equals(table[rank].domain, table[other].domain)) die("Configured domains must be distinct");
      if (same) {
        if (!contains_sorted(table[rank].peers, table[rank].peer_count, other))
          die("shares_socket_with does not match configured sockets");
        peers++;
      }
      int adjacent = 1, a = rank, b = other;
      for (int axis = 0; axis < 3; axis++) {
        if (abs(a % mapping.grid[axis] - b % mapping.grid[axis]) > 1) adjacent = 0;
        a /= mapping.grid[axis]; b /= mapping.grid[axis];
      }
      if (adjacent) {
        if (!contains_sorted(table[rank].partners, table[rank].partner_count, other))
          die("Halo partners do not match the process grid");
        partners++;
      }
    }
    if (peers != table[rank].peer_count) die("shares_socket_with does not match configured sockets");
    if (partners != table[rank].partner_count) die("Halo partners do not match the process grid");
    if (baseline_members != optimized_members) die("Baseline and optimized socket counts disagree");
  }
  if (cross_socket_bytes(mapping.grid, mapping.local, mapping.baseline_assignment, ranks)
      != json_long(object_get(object_get(root, "baseline"), "cross_socket_bytes"))
      || cross_socket_bytes(mapping.grid, mapping.local, mapping.optimized_assignment, ranks)
      != json_long(object_get(object_get(root, "optimized"), "cross_socket_bytes")))
    die("Computed halo traffic disagrees with the mapping");
  return mapping;
}

static void free_stencil_mapping(StencilMapping *mapping) {
  for (int rank = 0; rank < mapping->ranks; rank++) {
    free(mapping->rows[rank].partners);
    free(mapping->rows[rank].peers);
  }
  free(mapping->rows);
  free(mapping->baseline_assignment);
  free(mapping->optimized_assignment);
}

int main(int argc, char **argv) {
  MPI_Init(&argc, &argv);
  int self = 0, size = 0;
  MPI_Comm_rank(MPI_COMM_WORLD, &self);
  MPI_Comm_size(MPI_COMM_WORLD, &size);
  int inspect = argc == 3 && strcmp(argv[1], "--inspect") == 0;
  if ((!inspect && argc != 2)) die("usage: mapping-program [--inspect] mapping.json");
  yyjson_read_err error;
  yyjson_doc *document = yyjson_read_file(argv[inspect ? 2 : 1], 0, NULL, &error);
  if (!document) {
    fprintf(stderr, "Invalid mapping JSON at byte %zu: %s\n", error.pos, error.msg);
    die("Could not read a complete mapping document");
  }
  Json *root = yyjson_doc_get_root(document);
  Json *format = object_get(root, "format");
  if (yyjson_equals_str(format, "computwin-launch-mapping-v1")) {
    report_launch_mapping(root, self, size, inspect);
    yyjson_doc_free(document);
    MPI_Finalize();
    return 0;
  }
  if (!yyjson_equals_str(format, "computwin-stencil-mapping-v1")) {
    fprintf(stderr,
            "unsupported mapping format: found %s, accepted computwin-launch-mapping-v1 or "
            "computwin-stencil-mapping-v1\n",
            yyjson_is_str(format) ? yyjson_get_str(format) : "(none)");
    die("The program reads a stencil or launch mapping");
  }
  StencilMapping mapping = read_stencil_mapping(root);
  int ranks = mapping.ranks;
  int *local = mapping.local, *grid = mapping.grid;
  int *baseline_assignment = mapping.baseline_assignment, *optimized_assignment = mapping.optimized_assignment;
  RankRow *table = mapping.rows;
  if (inspect) {
    report_inspection(root, ranks, self);
    free_stencil_mapping(&mapping);
    yyjson_doc_free(document);
    MPI_Finalize();
    return 0;
  }
  if (size != ranks) die("MPI process count must equal the mapped rank count");

  long gx = product(grid[0], local[0]), gy = product(grid[1], local[1]), gz = product(grid[2], local[2]);
  long total = product(product(gx, gy), gz);
  long values = product(total, 3);
  Block mine;
  rank_block(self, grid, local, &mine);
  long owned = product(product(local[0], local[1]), local[2]);
  if (owned > INT_MAX / 3) die("Partition payload exceeds the MPI integer count representation");
  long *owned_index = array_storage((size_t)owned, sizeof(long));
  long cursor = 0;
  int *needed = array_storage((size_t)ranks, sizeof(*needed));
  for (long z = mine.z0; z < mine.z1; z++)
    for (long y = mine.y0; y < mine.y1; y++)
      for (long x = mine.x0; x < mine.x1; x++) {
        owned_index[cursor++] = gindex(x, y, z, gx, gy);
        for (int dz = -1; dz <= 1; dz++)
          for (int dy = -1; dy <= 1; dy++)
            for (int dx = -1; dx <= 1; dx++) {
              long xx = x + dx, yy = y + dy, zz = z + dz;
              if (xx < 0 || yy < 0 || zz < 0 || xx >= gx || yy >= gy || zz >= gz) continue;
              int owner = owner_of(xx, yy, zz, local, grid);
              if (owner != self) needed[owner] = 1;
            }
      }
  int required = 0;
  for (int rank = 0; rank < ranks; rank++) if (needed[rank]) {
    if (!contains_sorted(table[self].partners, table[self].partner_count, rank))
      die("Halo partner list omits a rank the stencil reaches");
    required++;
  }
  if (required != table[self].partner_count) die("Halo partner list includes a rank the stencil does not reach");

  double *known = array_storage((size_t)values, sizeof(double));
  unsigned char *present = array_storage((size_t)total, 1);
  for (long item = 0; item < owned; item++) {
    present[owned_index[item]] = 1;
    for (int cse = 0; cse < 3; cse++) known[owned_index[item] * 3 + cse] = field_value(owned_index[item], total, cse);
  }

  int *sendcounts = array_storage((size_t)ranks, sizeof(int)), *recvcounts = array_storage((size_t)ranks, sizeof(int));
  int *sdispls = array_storage((size_t)ranks, sizeof(int)), *rdispls = array_storage((size_t)ranks, sizeof(int));
  long **send_index = array_storage((size_t)ranks, sizeof(long *)), **recv_index = array_storage((size_t)ranks, sizeof(long *));
  long *send_n = array_storage((size_t)ranks, sizeof(long)), *recv_n = array_storage((size_t)ranks, sizeof(long));
  int send_total = 0;
  for (int partner = 0; partner < ranks; partner++) {
    if (!contains_sorted(table[self].partners, table[self].partner_count, partner)) continue;
    if (partner == self) die("Halo partner is not another mapped rank");
    Block theirs;
    rank_block(partner, grid, local, &theirs);
    send_index[partner] = array_storage((size_t)owned, sizeof(long));
    long partner_owned = (theirs.x1 - theirs.x0) * (theirs.y1 - theirs.y0) * (theirs.z1 - theirs.z0);
    recv_index[partner] = array_storage((size_t)partner_owned, sizeof(long));
    if (!send_index[partner] || !recv_index[partner]) die("Out of memory");
    for (long z = mine.z0; z < mine.z1; z++)
      for (long y = mine.y0; y < mine.y1; y++)
        for (long x = mine.x0; x < mine.x1; x++)
          if (chebyshev_to_block(x, y, z, &theirs) == 1)
            send_index[partner][send_n[partner]++] = gindex(x, y, z, gx, gy);
    for (long z = theirs.z0; z < theirs.z1; z++)
      for (long y = theirs.y0; y < theirs.y1; y++)
        for (long x = theirs.x0; x < theirs.x1; x++)
          if (chebyshev_to_block(x, y, z, &mine) == 1)
            recv_index[partner][recv_n[partner]++] = gindex(x, y, z, gx, gy);
    qsort(send_index[partner], (size_t)send_n[partner], sizeof(long), cmp_long);
    qsort(recv_index[partner], (size_t)recv_n[partner], sizeof(long), cmp_long);
    sendcounts[partner] = (int)(send_n[partner] * 3);
    sdispls[partner] = send_total;
    if (send_total > INT_MAX - sendcounts[partner]) die("Halo payload exceeds the MPI integer count representation");
    send_total += sendcounts[partner];
  }
  double scratch = 0.0;
  double *outgoing = send_total ? array_storage((size_t)send_total, sizeof(double)) : &scratch;
  if (send_total && !outgoing) die("Out of memory");
  for (int partner = 0; partner < ranks; partner++)
    for (long item = 0; item < send_n[partner]; item++)
      for (int cse = 0; cse < 3; cse++)
        outgoing[sdispls[partner] + item * 3 + cse] = known[send_index[partner][item] * 3 + cse];
  MPI_Alltoall(sendcounts, 1, MPI_INT, recvcounts, 1, MPI_INT, MPI_COMM_WORLD);
  int recv_total = 0;
  for (int partner = 0; partner < ranks; partner++) {
    if ((long)recvcounts[partner] != recv_n[partner] * 3) die("Halo message length disagrees with the mapping");
    rdispls[partner] = recv_total;
    if (recv_total > INT_MAX - recvcounts[partner]) die("Halo payload exceeds the MPI integer count representation");
    recv_total += recvcounts[partner];
  }
  double *incoming = recv_total ? array_storage((size_t)recv_total, sizeof(double)) : &scratch;
  if (recv_total && !incoming) die("Out of memory");
  MPI_Alltoallv(outgoing, sendcounts, sdispls, MPI_DOUBLE, incoming, recvcounts, rdispls, MPI_DOUBLE, MPI_COMM_WORLD);
  for (int partner = 0; partner < ranks; partner++) {
    for (long item = 0; item < recv_n[partner]; item++) {
      present[recv_index[partner][item]] = 1;
      for (int cse = 0; cse < 3; cse++)
        known[recv_index[partner][item] * 3 + cse] = incoming[rdispls[partner] + item * 3 + cse];
    }
    free(send_index[partner]);
    free(recv_index[partner]);
  }
  if (send_total) free(outgoing);
  if (recv_total) free(incoming);

  double *outputs = array_storage((size_t)owned * 3, sizeof(double));
  if (!outputs) die("Out of memory");
  cursor = 0;
  for (long z = mine.z0; z < mine.z1; z++)
    for (long y = mine.y0; y < mine.y1; y++)
      for (long x = mine.x0; x < mine.x1; x++) {
        long index = gindex(x, y, z, gx, gy);
        for (int cse = 0; cse < 3; cse++) {
          double sum = 0.0;
          for (int dz = -1; dz <= 1; dz++)
            for (int dy = -1; dy <= 1; dy++)
              for (int dx = -1; dx <= 1; dx++) {
                long xx = x + dx, yy = y + dy, zz = z + dz;
                if (xx < 0 || yy < 0 || zz < 0 || xx >= gx || yy >= gy || zz >= gz) continue;
                long column = gindex(xx, yy, zz, gx, gy);
                if (!present[column]) die("Halo value missing for a stencil neighbor");
                double coefficient = column == index ? 26.0 : -1.0;
                sum += coefficient * known[column * 3 + cse];
              }
          outputs[cursor * 3 + cse] = sum;
        }
        cursor++;
      }

  long long sum_eighths[3] = {0, 0, 0};
  long long weighted[3] = {0, 0, 0};
  if (self == 0) {
    double *global = array_storage((size_t)values, sizeof(double));
    unsigned char *got = array_storage((size_t)total, 1);
    if (!global || !got) die("Out of memory");
    for (long item = 0; item < owned; item++) {
      got[owned_index[item]] = 1;
      for (int cse = 0; cse < 3; cse++) global[owned_index[item] * 3 + cse] = outputs[item * 3 + cse];
    }
    for (int source = 1; source < size; source++) {
      long count = 0;
      MPI_Recv(&count, 1, MPI_LONG, source, 21, MPI_COMM_WORLD, MPI_STATUS_IGNORE);
      if (count != owned) die("Gathered partition size differs from the mapping");
      long *remote_index = array_storage((size_t)count, sizeof(long));
      double *remote_values = array_storage((size_t)count * 3, sizeof(double));
      if (!remote_index || !remote_values) die("Out of memory");
      MPI_Recv(remote_index, (int)count, MPI_LONG, source, 22, MPI_COMM_WORLD, MPI_STATUS_IGNORE);
      MPI_Recv(remote_values, (int)(count * 3), MPI_DOUBLE, source, 23, MPI_COMM_WORLD, MPI_STATUS_IGNORE);
      for (long item = 0; item < count; item++) {
        got[remote_index[item]] = 1;
        for (int cse = 0; cse < 3; cse++) global[remote_index[item] * 3 + cse] = remote_values[item * 3 + cse];
      }
      free(remote_index); free(remote_values);
    }
    for (long index = 0; index < total; index++) if (!got[index]) die("A partition result was not gathered");
    for (int cse = 0; cse < 3; cse++) {
      double sum = 0.0;
      long long weight = 0;
      for (long index = 0; index < total; index++) {
        double value = global[index * 3 + cse];
        sum += value;
        weight += (index + 1) * (long long)(value * 8.0);
      }
      sum_eighths[cse] = (long long)(sum * 8.0);
      weighted[cse] = weight;
    }
    free(global); free(got);
    long long baseline_bytes = cross_socket_bytes(grid, local, baseline_assignment, ranks);
    long long optimized_bytes = cross_socket_bytes(grid, local, optimized_assignment, ranks);
    if (baseline_bytes != json_long(object_get(object_get(root, "baseline"), "cross_socket_bytes"))
        || optimized_bytes != json_long(object_get(object_get(root, "optimized"), "cross_socket_bytes")))
      die("Computed halo traffic disagrees with the mapping");
    printf("{\"status\":\"ok\",\"device_assignment\":\"not_performed\",\"physical_numa_binding\":\"not_performed\",\"target_performance\":\"not_measured\",\"numerical_cases\":[");
    for (int cse = 0; cse < 3; cse++) {
      if (cse) printf(",");
      printf("{\"case\":%d,\"sum_eighths\":%lld,\"weighted_sum_eighths\":%lld}", cse, sum_eighths[cse], weighted[cse]);
    }
    printf("],\"baseline_cross_socket_bytes\":%lld,\"optimized_cross_socket_bytes\":%lld}\n", baseline_bytes, optimized_bytes);
  } else {
    MPI_Send(&owned, 1, MPI_LONG, 0, 21, MPI_COMM_WORLD);
    MPI_Send(owned_index, (int)owned, MPI_LONG, 0, 22, MPI_COMM_WORLD);
    MPI_Send(outputs, (int)(owned * 3), MPI_DOUBLE, 0, 23, MPI_COMM_WORLD);
  }
  free(owned_index); free(needed); free(known); free(present); free(outputs);
  free(sendcounts); free(recvcounts); free(sdispls); free(rdispls);
  free(send_index); free(recv_index); free(send_n); free(recv_n);
  free_stencil_mapping(&mapping);
  yyjson_doc_free(document);
  MPI_Finalize();
  return 0;
}
