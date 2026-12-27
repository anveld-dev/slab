// Reads Parquet files with Arrow's own C++ library, and writes what it found as Arrow IPC streams for `rerun-native
// shapes-check`, which compares them.
//
//     parquet FROM TO [FROM TO]...
//
// Page checksums are checked. Every table is validated in full. Values go into the stream as Arrow holds them, so all
// their bits are still there. Ends with exit code 1, and why, if any file can't be read.
#include <arrow/api.h>
#include <arrow/io/file.h>
#include <arrow/ipc/writer.h>
#include <parquet/arrow/reader.h>
#include <iostream>

static arrow::Status copy(const char* from, const char* to) {
    parquet::ReaderProperties how;
    how.set_page_checksum_verification(true);
    parquet::arrow::FileReaderBuilder b;
    ARROW_RETURN_NOT_OK(b.OpenFile(from, false, how));
    std::unique_ptr<parquet::arrow::FileReader> r;
    ARROW_RETURN_NOT_OK(b.Build(&r));
    std::shared_ptr<arrow::Table> t;
    ARROW_RETURN_NOT_OK(r->ReadTable(&t));
    ARROW_RETURN_NOT_OK(t->ValidateFull());
    ARROW_ASSIGN_OR_RAISE(auto out, arrow::io::FileOutputStream::Open(to));
    ARROW_ASSIGN_OR_RAISE(auto w, arrow::ipc::MakeStreamWriter(out, t->schema()));
    ARROW_RETURN_NOT_OK(w->WriteTable(*t));
    ARROW_RETURN_NOT_OK(w->Close());
    return out->Close();
}

int main(int n, char** a) {
    if (n < 3 || n % 2 == 0) { std::cerr << "usage: parquet FROM TO [FROM TO]...\n"; return 2; }
    for (int i = 1; i < n; i += 2) {
        arrow::Status s;
        // Parts of the library throw.
        try { s = copy(a[i], a[i + 1]); } catch (const std::exception& e) { s = arrow::Status::IOError(e.what()); }
        if (!s.ok()) { std::cerr << a[i] << ": " << s.ToString() << "\n"; return 1; }
    }
    return 0;
}
