// Reads what an MCAP says about itself with MCAP's official C++ library, for `compare/src/demos_unfinished.blood`:
//     mcap-read FILE.mcap
// It asks for the summary at the end. An unfinished file has none, and then the library scans what there is. Built like
// `mcap.cpp`.
//
// All of MCAP's readers go over the whole of an unfinished file. This way took the fewest bytes of the three we measured:
// the library's other one, `FileStreamReader`, reads a bit more, and MCAP's Python library reads all of it. The Rust crate
// wasn't measured, because it wants the whole file in memory.
#define MCAP_IMPLEMENTATION
#include <mcap/reader.hpp>
#include <cstdio>
#include <memory>
#include <string>

int main(int n, char** a) {
  if (n != 2) { std::fprintf(stderr, "usage: mcap-read FILE.mcap\n"); return 2; }
  std::unique_ptr<std::FILE, int (*)(std::FILE*)> file(std::fopen(a[1], "rb"), std::fclose);
  if (!file) { std::perror(a[1]); return 1; }
  mcap::FileReader from(file.get());
  mcap::McapReader r;
  if (auto s = r.open(from); !s.ok()) { std::fprintf(stderr, "%s\n", s.message.c_str()); return 1; }
  std::string why;
  const bool summary = r.readSummary(mcap::ReadSummaryMethod::NoFallbackScan).ok();
  if (!summary) {
    // What's cut off at the end is an error, but everything before it has been read by then.
    if (auto s = r.readSummary(mcap::ReadSummaryMethod::ForceScan); !s.ok()) why = s.message;
  }
  const auto stats = r.statistics();
  const auto messages = stats ? (unsigned long long)stats->messageCount : 0;
  std::printf("%s\t%zu channels\t%llu messages\t%zu chunks\t%s\n", summary ? "by its summary" : "scanned", r.channels().size(), messages, r.chunkIndexes().size(), why.c_str());
  return r.channels().empty() ? 1 : 0;
}
