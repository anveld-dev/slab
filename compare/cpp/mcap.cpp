// MCAP's official C++ library, writing a flight log to a file. The same as `record` in `native/src/others_live.rs`:
//     mcap LOG.bin OUT.mcap z|l|n ROWS_AT_ONCE REPEATS        Zstd, LZ4 or neither
// The library is only headers, `cpp/mcap/include` in https://github.com/foxglove/mcap at releases/cpp/v2.2.0:
//     g++ -std=c++17 -O3 -DNDEBUG -I MCAP/cpp/mcap/include compare/cpp/mcap.cpp -lzstd -llz4 -lpthread -o mcap
// We used Zstd 1.6.0 and LZ4 1.10.0, as the Rust crate does.
#define MCAP_IMPLEMENTATION
#include <mcap/writer.hpp>
#include <sys/resource.h>
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <string>
#include <tuple>
#include <vector>

using Clock = std::chrono::steady_clock;
struct Column { uint8_t kind; std::string name; std::vector<char> data; };
struct Source { std::string path; size_t rows; std::vector<Column> cols; };

static size_t width(uint8_t kind) { switch (kind) { case 0: case 1: case 6: return 8; case 2: case 3: case 7: return 4; case 4: case 8: return 2; default: return 1; } }

/// Reads what `compare/export.py` wrote. The first column is the clock, in nanoseconds.
static std::vector<Source> parse(const char* path) {
  std::vector<char> b(std::filesystem::file_size(path));
  std::ifstream(path, std::ios::binary).read(b.data(), b.size());
  size_t at = 8;
  auto number = [&](size_t p) { uint32_t x; std::memcpy(&x, &b[p], 4); return size_t(x); };
  auto text = [&] { uint16_t n; std::memcpy(&n, &b[at], 2); std::string s(&b[at + 2], n); at += 2 + n; return s; };
  std::vector<Source> out(number(4));
  for (auto& s : out) {
    s.cols.resize(number(at)); s.rows = number(at + 4); at += 8; s.path = text();
    for (auto& c : s.cols) { c.kind = b[at++]; c.name = text(); }
    for (auto& c : s.cols) { size_t n = s.rows * width(c.kind); c.data.assign(b.data() + at, b.data() + at + n); at += n; }
  }
  return out;
}

/// Processor time used by the whole program, and the most memory it has had, in MB.
static std::pair<double, double> used() {
  rusage u; getrusage(RUSAGE_SELF, &u);
  auto s = [](timeval t) { return t.tv_sec + t.tv_usec / 1e6; };
  double peak = 0; std::string l;
  for (std::ifstream f("/proc/self/status"); std::getline(f, l);) if (l.rfind("VmHWM:", 0) == 0) peak = std::stod(l.substr(6)) / 1e3;
  return {s(u.ru_utime) + s(u.ru_stime), peak};
}

int main(int n, char** a) {
  if (n != 6) { std::fprintf(stderr, "mcap LOG.bin OUT.mcap z|l|n ROWS_AT_ONCE REPEATS\n"); return 2; }
  auto src = parse(a[1]); const char how = a[3][0]; const size_t at_once = std::stoul(a[4]), repeats = std::stoul(a[5]);
  auto clock = [&](size_t c, size_t i) { int64_t x; std::memcpy(&x, &src[c].cols[0].data[i * 8], 8); return x; };
  std::vector<std::tuple<int64_t, uint32_t, uint32_t>> order; size_t rows = 0;
  for (size_t c = 0; c < src.size(); c++) { rows += src[c].rows * repeats; for (size_t i = 0; i < src[c].rows; i += at_once) order.emplace_back(at_once == 1 ? clock(c, i) : 0, c, i); }
  if (at_once == 1) std::sort(order.begin(), order.end());
  std::vector<char> row; row.reserve(4096);
  auto [cpu0, mem0] = used();
  auto begun = Clock::now();
  mcap::McapWriterOptions o("");
  o.compression = how == 'z' ? mcap::Compression::Zstd : how == 'l' ? mcap::Compression::Lz4 : mcap::Compression::None;
  mcap::McapWriter w;
  if (!w.open(a[2], o).ok()) return 1;
  std::vector<mcap::ChannelId> ids;
  for (auto& s : src) {
    std::string d;
    for (size_t j = 1; j < s.cols.size(); j++) d += (j > 1 ? "," : "") + s.cols[j].name + ":" + std::to_string(s.cols[j].kind);
    mcap::Schema schema(s.path, "packed", d); w.addSchema(schema);
    mcap::Channel channel(s.path, "packed", schema.id); w.addChannel(channel); ids.push_back(channel.id);
  }
  std::vector<uint32_t> calls; calls.reserve(order.size() * repeats);
  mcap::Message m;
  for (size_t r = 0; r < repeats; r++) {
    const int64_t shift = int64_t(r) * 3'600'000'000'000;
    for (auto& [_, c, from] : order) {
      auto& s = src[c]; const size_t to = std::min(from + at_once, s.rows);
      auto t = Clock::now();
      for (size_t i = from; i < to; i++) {
        row.clear();
        for (size_t j = 1; j < s.cols.size(); j++) { const size_t k = width(s.cols[j].kind); const char* p = &s.cols[j].data[i * k]; row.insert(row.end(), p, p + k); }
        m.channelId = ids[c]; m.sequence = uint32_t(i); m.logTime = m.publishTime = uint64_t(clock(c, i) + shift);
        m.data = reinterpret_cast<const std::byte*>(row.data()); m.dataSize = row.size();
        if (!w.write(m).ok()) return 1;
      }
      calls.push_back(uint32_t(std::chrono::nanoseconds(Clock::now() - t).count()));
    }
  }
  w.close();
  const double all = std::chrono::duration<double>(Clock::now() - begun).count();
  auto [cpu, mem] = used();
  std::sort(calls.begin(), calls.end());
  std::printf("%c\t%zu\t%zu rows\t%.0f rows/s\t%.0f ns of processor time a row\tpeak %.0f MB, %.0f before\t%.2f MB on disk\ta call: half under %u ns, 99%% under %u, worst %u\n",
      how, at_once, rows, rows / all, (cpu - cpu0) * 1e9 / rows, mem, mem0, std::filesystem::file_size(a[2]) / 1e6, calls[calls.size() / 2], calls[calls.size() * 99 / 100], calls.back());
}
