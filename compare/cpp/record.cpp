// Rerun's own C++ logging library, writing a flight log to a file. The same as `native/src/record.rs`, which has the notes:
//     record LOG.bin OUT.rrd list|fields|columns REPEATS
#include <arrow/api.h>
#include <sys/resource.h>
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <deque>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <map>
#include <rerun.hpp>
#include <string>
#include <tuple>
#include <vector>

using Clock = std::chrono::steady_clock;
struct Column { uint8_t kind; std::string name; std::vector<uint8_t> data; };
struct Source { std::string path; size_t rows; std::vector<Column> cols; };

static size_t width(uint8_t kind) {
    switch (kind) { case 0: case 1: case 6: return 8; case 2: case 3: case 7: return 4; case 4: case 8: return 2; default: return 1; }
}

static std::vector<Source> parse(const std::vector<uint8_t>& b) {
    size_t at = 4;
    auto number = [&](auto x) { std::memcpy(&x, &b[at], sizeof x); at += sizeof x; return size_t(x); };
    auto text = [&] { size_t n = number(uint16_t{}); std::string s(b.begin() + at, b.begin() + at + n); at += n; return s; };
    std::vector<Source> out(number(uint32_t{}));
    for (auto& s : out) {
        s.cols.resize(number(uint32_t{}));
        s.rows = number(uint32_t{});
        s.path = text();
        for (auto& c : s.cols) { c.kind = b[at++]; c.name = text(); }
        for (auto& c : s.cols) { size_t n = s.rows * width(c.kind); c.data.assign(b.begin() + at, b.begin() + at + n); at += n; }
    }
    return out;
}

// Some rows as an Arrow array of the same type. One copy, no conversion.
static std::shared_ptr<arrow::Array> array(const Column& c, size_t from, size_t to) {
    static const std::shared_ptr<arrow::DataType> types[] = {arrow::int64(), arrow::float64(), arrow::float32(), arrow::int32(), arrow::int16(), arrow::int8(), arrow::uint64(), arrow::uint32(), arrow::uint16(), arrow::uint8()};
    size_t w = width(c.kind), n = to - from;
    if (c.kind == 10) {
        arrow::BooleanBuilder b;
        (void)b.AppendValues(&c.data[from], int64_t(n));
        return b.Finish().ValueOrDie();
    }
    std::shared_ptr<arrow::Buffer> data = arrow::AllocateBuffer(int64_t(n * w)).ValueOrDie();
    std::memcpy(data->mutable_data(), &c.data[from * w], n * w);
    return arrow::MakeArray(arrow::ArrayData::Make(types[c.kind], int64_t(n), {nullptr, data}, 0));
}

static double number(const Column& c, size_t i) {
    auto get = [&](auto x) { std::memcpy(&x, &c.data[i * sizeof x], sizeof x); return double(x); };
    switch (c.kind) {
        case 0: return get(int64_t{}); case 1: return get(double{}); case 2: return get(float{}); case 3: return get(int32_t{});
        case 4: return get(int16_t{}); case 5: return get(int8_t{}); case 6: return get(uint64_t{}); case 7: return get(uint32_t{});
        case 8: return get(uint16_t{}); default: return get(uint8_t{});
    }
}

static double cpu() {
    rusage u; getrusage(RUSAGE_SELF, &u);
    return double(u.ru_utime.tv_sec + u.ru_stime.tv_sec) + double(u.ru_utime.tv_usec + u.ru_stime.tv_usec) / 1e6;
}

int main(int argc, char** argv) {
    if (argc != 5) { std::fprintf(stderr, "record LOG.bin OUT.rrd list|fields|columns REPEATS\n"); return 2; }
    std::ifstream f(argv[1], std::ios::binary);
    std::vector<uint8_t> bytes((std::istreambuf_iterator<char>(f)), {});
    const auto src = parse(bytes);
    const std::string how = argv[3];
    const int64_t repeats = std::stoll(argv[4]);
    auto clock = [&](size_t c, size_t i) { int64_t t; std::memcpy(&t, &src[c].cols[0].data[i * 8], 8); return t; };
    std::vector<std::tuple<int64_t, uint32_t, uint32_t>> order;
    for (size_t c = 0; c < src.size(); c++) for (size_t i = 0; i < src[c].rows; i++) order.emplace_back(clock(c, i), c, i);
    std::sort(order.begin(), order.end());
    std::vector<std::vector<rerun::ComponentDescriptor>> names;
    std::deque<std::string> kept;      // descriptors only point at their names
    // Rerun's C++ library (0.47.0) keeps one type for each name in the whole program. A second channel with the same
    // field name and another type is then silently stored wrong, so such a field gets a name of its own here.
    std::map<std::string, uint8_t> kinds;
    for (auto& s : src) {
        names.emplace_back();
        for (size_t k = 1; k < s.cols.size(); k++) {
            std::string n = s.cols[k].name;
            std::replace(n.begin(), n.end(), '[', '_');
            n.erase(std::remove(n.begin(), n.end(), ']'), n.end());
            if (kinds.try_emplace(n, s.cols[k].kind).first->second != s.cols[k].kind) n += "_kind" + std::to_string(s.cols[k].kind);
            names.back().emplace_back(std::string_view(kept.emplace_back(std::move(n))));
        }
    }
    std::vector<uint32_t> calls;
    calls.reserve(order.size() * size_t(repeats));
    auto spent = [](Clock::time_point t) { return uint32_t(std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - t).count()); };
    const double cpu0 = cpu();
    const auto begun = Clock::now();
    {
        const rerun::RecordingStream rec("bench", "bench");
        rec.save(argv[2]).exit_on_failure();
        rec.set_log_time_enabled(false);      // we don't add a clock of our own either
        for (int64_t r = 0; r < repeats; r++) {
            const int64_t shift = r * 3'600'000'000'000;
            if (how == "columns") {
                for (size_t c = 0; c < src.size(); c++) {
                    for (size_t a = 0; a < src[c].rows; a += 1000) {
                        const size_t b = std::min(a + 1000, src[c].rows);
                        const auto t = Clock::now();
                        std::vector<int64_t> times(b - a);
                        for (size_t i = a; i < b; i++) times[i - a] = clock(c, i) + shift;
                        std::vector<rerun::ComponentColumn> cols;
                        cols.reserve(names[c].size());
                        for (size_t k = 0; k < names[c].size(); k++)
                            cols.push_back(rerun::ComponentBatch::from_arrow_array(array(src[c].cols[k + 1], a, b), names[c][k]).value_or_throw().partitioned().value_or_throw());
                        rec.try_send_columns(src[c].path, rerun::TimeColumn::from_duration_nanoseconds("t", std::move(times)), rerun::Collection<rerun::ComponentColumn>(std::move(cols))).exit_on_failure();
                        calls.push_back(spent(t));
                    }
                }
                continue;
            }
            for (auto [when, c, i] : order) {
                const auto t = Clock::now();
                const auto& s = src[c];
                rec.set_time_duration_nanos("t", when + shift);
                if (how == "list") {
                    std::vector<double> v(s.cols.size() - 1);
                    for (size_t k = 0; k < v.size(); k++) v[k] = number(s.cols[k + 1], i);
                    rec.log(s.path, rerun::Scalars(std::move(v)));
                } else {
                    std::vector<rerun::ComponentBatch> v;
                    v.reserve(names[c].size());
                    for (size_t k = 0; k < names[c].size(); k++) v.push_back(rerun::ComponentBatch::from_arrow_array(array(s.cols[k + 1], i, i + 1), names[c][k]).value_or_throw());
                    rec.try_log_serialized_batches(s.path, false, std::move(v)).exit_on_failure();
                }
                calls.push_back(spent(t));
            }
        }
        rec.flush_blocking().exit_on_failure();
    }
    const double all = std::chrono::duration<double>(Clock::now() - begun).count();
    const size_t rows = order.size() * size_t(repeats);
    rusage u; getrusage(RUSAGE_SELF, &u);
    std::sort(calls.begin(), calls.end());
    std::printf("%s\t%zu rows\tall in %.3f s\t%.0f rows/s\t%.0f ns of processor time a row\tpeak %.0f MB\t%.2f MB on disk\ta call: %u ns typical, %u slowest 1%%\t%s\n",
        how.c_str(), rows, all, double(rows) / all, (cpu() - cpu0) * 1e9 / double(rows), double(u.ru_maxrss) / 1e3,
        double(std::filesystem::file_size(argv[2])) / 1e6, calls[calls.size() / 2], calls[calls.size() * 99 / 100], rerun::version_string());
}
