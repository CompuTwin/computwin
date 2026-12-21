// Separate experiment harness. Compile and call the unchanged upstream HPCG SpMV.
#include "ComputeSPMV_ref.hpp"
#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstring>
#include <iostream>
#include <map>
#include <sstream>
#include <stdexcept>
#include <vector>

using Clock = std::chrono::steady_clock;
struct Partition {
  SparseMatrix matrix{};
  std::vector<std::vector<double>> values;
  std::vector<std::vector<local_int_t>> columns;
  std::vector<double*> value_pointers;
  std::vector<local_int_t*> column_pointers;
  std::vector<char> nonzeros;
  std::vector<long long> global_columns;
  std::map<long long, local_int_t> local;
  std::vector<double> x, y;
};

static std::vector<int> mapping(const char* text, int ranks) {
  std::stringstream input(text); std::string item; std::vector<int> result;
  while (std::getline(input,item,',')) result.push_back(std::stoi(item));
  if (static_cast<int>(result.size())!=ranks)
    throw std::runtime_error("Socket mapping length must equal the planned partition count");
  if (std::any_of(result.begin(), result.end(), [](int id){ return id<0; }))
    throw std::runtime_error("Socket ids must be nonnegative");
  return result;
}

int main(int argc, char** argv) {
  try {
    if (argc!=10) throw std::runtime_error("usage: driver nx ny nz px py pz baseline_mapping optimized_mapping repeats");
    const int nx=std::stoi(argv[1]), ny=std::stoi(argv[2]), nz=std::stoi(argv[3]);
    const int px=std::stoi(argv[4]), py=std::stoi(argv[5]), pz=std::stoi(argv[6]), repeats=std::stoi(argv[9]);
    if (nx<1 || ny<1 || nz<1 || px<1 || py<1 || pz<1 || repeats<1) throw std::runtime_error("Positive dimensions/repeats required");
    const int ranks=px*py*pz;
    const auto baseline=mapping(argv[7], ranks), optimized=mapping(argv[8], ranks);
    const int gx=px*nx, gy=py*ny, gz=pz*nz, local_rows=nx*ny*nz;
    const long long total=static_cast<long long>(gx)*gy*gz;
    auto gid=[&](int x,int y,int z){return (static_cast<long long>(z)*gy+y)*gx+x;};
    // Inverse of the planner's rank coordinates: x varies fastest.
    auto owner=[&](long long id){int x=id%gx,y=(id/gx)%gy,z=id/(static_cast<long long>(gx)*gy);return x/nx+px*(y/ny+py*(z/nz));};
    auto owned_index=[&](long long id){int x=id%gx,y=(id/gx)%gy,z=id/(static_cast<long long>(gx)*gy);return ((z%nz)*ny+y%ny)*nx+x%nx;};
    std::vector<Partition> parts(ranks);
    for (int rank=0;rank<ranks;++rank) {
      auto& p=parts[rank];
      for(int z=0;z<nz;++z) for(int y=0;y<ny;++y) for(int x=0;x<nx;++x) {
        auto id=gid((rank%px)*nx+x,((rank/px)%py)*ny+y,(rank/(px*py))*nz+z);
        p.local[id]=p.global_columns.size();p.global_columns.push_back(id);
      }
      p.values.resize(local_rows);p.columns.resize(local_rows);p.nonzeros.resize(local_rows);
      for (int row=0;row<local_rows;++row) {
        const auto id=p.global_columns[row];int x=id%gx,y=(id/gx)%gy,z=id/(static_cast<long long>(gx)*gy);
        for(int dz=-1;dz<=1;++dz) for(int dy=-1;dy<=1;++dy) for(int dx=-1;dx<=1;++dx) {
          if(x+dx<0 || x+dx>=gx || y+dy<0 || y+dy>=gy || z+dz<0 || z+dz>=gz) continue;
          const auto col=gid(x+dx,y+dy,z+dz);
          if(!p.local.count(col)){p.local[col]=p.global_columns.size();p.global_columns.push_back(col);}
          p.columns[row].push_back(p.local.at(col));p.values[row].push_back(col==id?26.0:-1.0);
        }
        p.nonzeros[row]=p.values[row].size();p.value_pointers.push_back(p.values[row].data());p.column_pointers.push_back(p.columns[row].data());
      }
      p.x.resize(p.global_columns.size());p.y.resize(local_rows);
      p.matrix.localNumberOfRows=local_rows;p.matrix.localNumberOfColumns=p.x.size();
      p.matrix.matrixValues=p.value_pointers.data();p.matrix.mtxIndL=p.column_pointers.data();p.matrix.nonzerosInRow=p.nonzeros.data();
    }
    std::vector<std::vector<long long>> traffic(ranks, std::vector<long long>(ranks));
    for(int dst=0;dst<ranks;++dst) for(size_t c=local_rows;c<parts[dst].global_columns.size();++c)
      traffic[owner(parts[dst].global_columns[c])][dst]+=sizeof(double);
    auto cost=[&](const std::vector<int>& assignment){long long bytes=0;for(int s=0;s<ranks;++s)for(int d=0;d<ranks;++d)if(assignment[s]!=assignment[d])bytes+=traffic[s][d];return bytes;};
    auto exchange=[&](){for(auto& p:parts)for(size_t c=local_rows;c<p.global_columns.size();++c){auto id=p.global_columns[c];p.x[c]=parts[owner(id)].x[owned_index(id)];}};
    auto gather=[&](){std::vector<double> result(total);for(auto& p:parts)for(int r=0;r<local_rows;++r)result[p.global_columns[r]]=p.y[r];return result;};
    // Mapping controls worker/domain placement, not the logical matrix. Both
    // schedules are executed in worker-domain order, with identical arithmetic.
    auto schedule=[&](const std::vector<int>& assignment){exchange();const int last=*std::max_element(assignment.begin(), assignment.end());for(int socket=0;socket<=last;++socket)for(int rank=0;rank<ranks;++rank)if(assignment[rank]==socket){auto& p=parts[rank];Vector x{static_cast<int>(p.x.size()),p.x.data(),nullptr},y{local_rows,p.y.data(),nullptr};if(ComputeSPMV_ref(p.matrix,x,y)!=0)throw std::runtime_error("Upstream kernel failed");}};
    for(int test=0;test<3;++test) {
      auto value=[&](long long id){return test==0?1.0:test==1?((id*17+3)%251-125)/8.0:(id==total/2?1.0:0.0);};
      for(auto& p:parts)for(int row=0;row<local_rows;++row)p.x[row]=value(p.global_columns[row]);
      schedule(baseline);const auto before=gather();schedule(optimized);const auto after=gather();
      if(std::memcmp(before.data(),after.data(),total*sizeof(double)))throw std::runtime_error("Before/after outputs differ");
      for(int z=0;z<gz;++z)for(int y=0;y<gy;++y)for(int x=0;x<gx;++x) {
        const auto id=gid(x,y,z);double expected=0;
        for(int dz=-1;dz<=1;++dz)for(int dy=-1;dy<=1;++dy)for(int dx=-1;dx<=1;++dx)
          if(x+dx>=0&&x+dx<gx&&y+dy>=0&&y+dy<gy&&z+dz>=0&&z+dz<gz)
            expected+=(dx==0&&dy==0&&dz==0?26.0:-1.0)*value(gid(x+dx,y+dy,z+dz));
        if(before[id]!=expected)throw std::runtime_error("Upstream result disagrees with independent stencil oracle");
      }
    }
    // Alternating paired order, with warmup; all setup stays outside timings.
    schedule(baseline);schedule(optimized);std::vector<double> bt,ot;
    auto time=[&](const std::vector<int>& assignment){auto start=Clock::now();schedule(assignment);return std::chrono::duration<double>(Clock::now()-start).count();};
    for(int i=0;i<repeats;++i)if(i%2){ot.push_back(time(optimized));bt.push_back(time(baseline));}else{bt.push_back(time(baseline));ot.push_back(time(optimized));}
    long long all=0;for(auto& row:traffic)for(auto bytes:row)all+=bytes;
    std::cout<<"{\"status\":\"passed\",\"rows\":"<<total<<",\"numerical_cases\":3,\"bitwise_equal\":true,\"baseline_cross_socket_bytes\":"<<cost(baseline)
      <<",\"optimized_cross_socket_bytes\":"<<cost(optimized)<<",\"total_halo_bytes\":"<<all<<",\"traffic\":[";
    for(int s=0;s<ranks;++s)for(int d=0;d<ranks;++d)std::cout<<(s||d?",":"")<<traffic[s][d];
    std::cout<<"],\"baseline_seconds\":[";for(size_t i=0;i<bt.size();++i)std::cout<<(i?",":"")<<bt[i];
    std::cout<<"],\"optimized_seconds\":[";for(size_t i=0;i<ot.size();++i)std::cout<<(i?",":"")<<ot[i];
    std::cout<<"],\"execution\":\"serial local harness with explicit halo copies; no physical NUMA binding\"}\n";
  } catch(const std::exception& error){std::cerr<<error.what()<<"\n";return 1;}
}
